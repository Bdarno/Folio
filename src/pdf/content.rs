//! A small text interpreter. All positions are used as hints for reflow only.

use std::borrow::Cow;
use std::io;
use std::path::Path;
use std::rc::Rc;

use hayro_syntax::Filter;
use hayro_syntax::content::{TypedIter, ops::TypedInstruction as Op};
use hayro_syntax::object::{Dict, Name, Object, ObjectIdentifier, Stream, String as PdfString};
use hayro_syntax::page::{Page, Resources};
use zune_jpeg::JpegDecoder;

use super::fonts::{Font, Fonts, push_pdf_string};
use super::{MAX_STREAM, decode, unsupported};
use crate::book::ImageSource;

#[derive(Default)]
pub(super) struct Line {
    pub text: String,
    pub gaps: Vec<(usize, ObjectIdentifier)>,
    pub bold: bool,
    pub x: f32,
    pub y: f32,
    pub font_size: f32,
}

#[derive(Default)]
pub(super) struct PageContent {
    pub lines: Vec<Line>,
    pub image: Option<ImageSource>,
    pub images: Vec<(ImageSource, bool)>,
    pub page_width: f32,
    pub page_height: f32,
}

pub(super) fn extract(
    page: &Page<'_>,
    fonts: &mut Fonts,
    file: &[u8],
    path: &Path,
) -> io::Result<PageContent> {
    let (page_width, page_height) = page.base_dimensions();
    let mut data = Vec::new();
    match page.raw().get::<Object>("Contents") {
        Some(Object::Stream(stream)) => decode(&stream, &mut data)?,
        Some(Object::Array(parts)) => {
            for stream in parts.filter_iter::<Stream>() {
                decode(&stream, &mut data)?;
                data.push(b' ');
            }
        }
        _ => {
            return Ok(PageContent {
                page_width,
                page_height,
                ..PageContent::default()
            });
        }
    }
    let mut ctx = Context {
        fonts,
        file,
        path,
        output: PageContent {
            page_width,
            page_height,
            ..PageContent::default()
        },
        remaining: 2 * MAX_STREAM,
    };
    ctx.read(&data, page.resources(), 0)?;
    Ok(ctx.output)
}

struct Context<'a> {
    fonts: &'a mut Fonts,
    file: &'a [u8],
    path: &'a Path,
    output: PageContent,
    remaining: usize,
}

impl Context<'_> {
    fn read<'a>(
        &mut self,
        data: &'a [u8],
        resources: &Resources<'a>,
        depth: usize,
    ) -> io::Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(data.len() + 1)
            .ok_or_else(|| unsupported("PDF 页面过于复杂"))?;
        let mut ops = TypedIter::new(data);
        let mut state = TextState::default();
        let mut saved = Vec::new();
        while let Some(op) = ops.next() {
            match op {
                Op::SaveState(_) if saved.len() < 128 => {
                    saved.push((state.font.clone(), state.font_size, state.text_scale_y));
                }
                Op::RestoreState(_) => {
                    if let Some((font, font_size, scale_y)) = saved.pop() {
                        state.font = font;
                        state.font_size = font_size;
                        state.text_scale_y = scale_y;
                    }
                }
                Op::TextFont(f) => {
                    state.font = self.fonts.get(resources, f.0)?;
                    state.font_size = f.1.as_f32().abs();
                }
                Op::BeginText(_) => {
                    state.x = 0.0;
                    state.y = 0.0;
                    state.text_scale_y = 1.0;
                }
                Op::EndText(_) => self.end_line(&mut state)?,
                Op::SetTextMatrix(m) => {
                    let (x, y) = (m.4.as_f32(), m.5.as_f32());
                    let scale_y = m.2.as_f32().hypot(m.3.as_f32());
                    if scale_y > 0.01 {
                        state.text_scale_y = scale_y;
                    }
                    if (y - state.y).abs() > 0.5 || x < state.x - 1.0 {
                        self.end_line(&mut state)?;
                    }
                    state.x = x;
                    state.y = y;
                }
                Op::NextLine(n) => self.move_by(&mut state, n.0.as_f32(), n.1.as_f32())?,
                Op::NextLineAndSetLeading(n) => {
                    self.move_by(&mut state, n.0.as_f32(), n.1.as_f32())?
                }
                Op::NextLineUsingLeading(_) => self.end_line(&mut state)?,
                Op::ShowText(s) => state.show(s.0)?,
                Op::ShowTexts(array) => {
                    for item in array.0.filter_iter::<Object>() {
                        match item {
                            Object::String(s) => state.show(&s)?,
                            Object::Number(n)
                                if n.as_f32() < -180.0
                                    && state.replace_depth == 0
                                    && !state.line.text.ends_with(char::is_whitespace) =>
                            {
                                state.line.text.push(' ');
                            }
                            _ => {}
                        }
                    }
                }
                Op::NextLineAndShowText(s) => {
                    self.end_line(&mut state)?;
                    state.show(s.0)?;
                }
                Op::ShowTextWithParameters(s) => {
                    self.end_line(&mut state)?;
                    state.show(s.2)?;
                }
                Op::BeginMarkedContent(mark) => state.begin_mark(mark.0, None),
                Op::BeginMarkedContentWithProperties(mark) => {
                    let actual = match mark.1 {
                        Object::Dict(d) => d.get::<PdfString>("ActualText"),
                        Object::Name(n) => resources
                            .properties
                            .get::<Dict>(n)
                            .and_then(|d| d.get::<PdfString>("ActualText")),
                        _ => None,
                    };
                    state.begin_mark(mark.0, actual);
                }
                Op::EndMarkedContent(_) => state.end_mark(),
                Op::XObject(name) if state.replace_depth == 0 => {
                    let Some(obj) = resources.get_x_object(name.0) else {
                        continue;
                    };
                    match obj.dict().get::<Name>("Subtype").as_deref() {
                        Some(b"Image") => {
                            if let Some((src, is_figure)) = self.jpeg_page(&obj) {
                                if self.output.image.is_none() {
                                    self.output.image = Some(src.clone());
                                }
                                if is_figure && self.output.images.len() < 4 {
                                    let dup = self.output.images.iter().any(|(existing, _)| {
                                        matches!(
                                            (existing, &src),
                                            (
                                                ImageSource::PdfPage { offset: a, .. },
                                                ImageSource::PdfPage { offset: b, .. }
                                            ) if a == b
                                        )
                                    });
                                    if !dup {
                                        self.output.images.push((src, true));
                                    }
                                }
                            } else if self.output.images.len() < 4
                                && let Some(src) = self.flate_figure(&obj)
                            {
                                self.output.images.push((src, false));
                            }
                        }
                        Some(b"Form") if depth < 6 => {
                            self.end_line(&mut state)?;
                            let local = obj.dict().get::<Dict>("Resources").map(Resources::new);
                            let mut nested = Vec::new();
                            decode(&obj, &mut nested)?;
                            self.read(&nested, local.as_ref().unwrap_or(resources), depth + 1)?;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        self.end_line(&mut state)
    }

    fn end_line(&mut self, state: &mut TextState) -> io::Result<()> {
        let line = std::mem::take(&mut state.line);
        if !line.text.trim().is_empty() {
            self.remaining = self
                .remaining
                .checked_sub(line.text.len() + 64)
                .ok_or_else(|| unsupported("PDF 页面文字过多"))?;
            self.output.lines.push(line);
        }
        Ok(())
    }

    fn move_by(&mut self, state: &mut TextState, x: f32, y: f32) -> io::Result<()> {
        if y.abs() > 0.5 {
            self.end_line(state)?;
        }
        state.x += x;
        state.y += y;
        Ok(())
    }

    fn jpeg_page(&self, image: &Stream<'_>) -> Option<(ImageSource, bool)> {
        if image.filters().as_slice() != [Filter::DctDecode] {
            return None;
        }
        // Only store offsets for an unmodified slice of the original file.
        let Cow::Borrowed(raw) = image.raw_data() else {
            return None;
        };
        let offset = (raw.as_ptr() as usize).checked_sub(self.file.as_ptr() as usize)?;
        if offset.checked_add(raw.len())? > self.file.len() || raw.len() > 16 * 1024 * 1024 {
            return None;
        }
        let mut decoder = JpegDecoder::new(raw);
        decoder.decode_headers().ok()?;
        let info = decoder.info()?;
        if usize::from(info.width) * usize::from(info.height) > 16_000_000 {
            return None;
        }
        let is_figure = info.width >= 80 && info.height >= 80;
        Some((
            ImageSource::PdfPage {
                path: self.path.to_owned(),
                offset: offset as u64,
                len: raw.len(),
            },
            is_figure,
        ))
    }

    fn flate_figure(&self, image: &Stream<'_>) -> Option<ImageSource> {
        if image.filters().as_slice() != [Filter::FlateDecode] {
            return None;
        }
        let dict = image.dict();
        let w: usize = dict.get::<i64>("Width")?.try_into().ok()?;
        let h: usize = dict.get::<i64>("Height")?.try_into().ok()?;
        let bpc = dict.get::<i64>("BitsPerComponent").unwrap_or(8);
        if bpc != 8 || !(80..=2400).contains(&w) || !(80..=2400).contains(&h) || w * h > 4_000_000 {
            return None;
        }
        let channels: usize = match dict.get::<Name>("ColorSpace").as_deref() {
            Some(b"DeviceGray") => 1,
            Some(b"DeviceRGB") => 3,
            _ => return None,
        };
        let mut raw = Vec::new();
        decode(image, &mut raw).ok()?;
        let row_bytes = w.checked_mul(channels)?;
        let predictor = dict
            .get::<Dict>("DecodeParms")
            .and_then(|d| d.get::<i64>("Predictor"))
            .unwrap_or(1);
        let unpredicted = unpredict_bitmap(&raw, w, h, channels, row_bytes, predictor)?;
        let mut gray = Vec::with_capacity(w * h);
        if channels == 1 {
            gray.extend_from_slice(&unpredicted[..w * h]);
        } else {
            for px in unpredicted[..w * h * 3].as_chunks::<3>().0 {
                let lum = (77u32 * px[0] as u32 + 150 * px[1] as u32 + 29 * px[2] as u32) >> 8;
                gray.push(lum as u8);
            }
        }
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, w as u32, h as u32);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().ok()?;
            writer.write_image_data(&gray).ok()?;
        }
        Some(ImageSource::Embedded(png_bytes))
    }
}

fn unpredict_bitmap(
    raw: &[u8],
    _w: usize,
    h: usize,
    channels: usize,
    row_bytes: usize,
    predictor: i64,
) -> Option<Vec<u8>> {
    if predictor <= 1 {
        return (raw.len() >= row_bytes * h).then(|| raw[..row_bytes * h].to_vec());
    }
    if predictor == 2 {
        if raw.len() < row_bytes * h {
            return None;
        }
        let mut out = raw[..row_bytes * h].to_vec();
        for y in 0..h {
            let row = &mut out[y * row_bytes..(y + 1) * row_bytes];
            for x in channels..row_bytes {
                row[x] = row[x].wrapping_add(row[x - channels]);
            }
        }
        return Some(out);
    }
    if (10..=15).contains(&predictor) {
        let stride = row_bytes + 1;
        if raw.len() < stride * h {
            return None;
        }
        let mut out = vec![0u8; row_bytes * h];
        for y in 0..h {
            let filter = raw[y * stride];
            let src = &raw[y * stride + 1..(y + 1) * stride];
            let (prev_slice, cur_slice) = out.split_at_mut(y * row_bytes);
            let prev_row = if y > 0 {
                &prev_slice[(y - 1) * row_bytes..]
            } else {
                &[]
            };
            let dst = &mut cur_slice[..row_bytes];
            for x in 0..row_bytes {
                let left = if x >= channels { dst[x - channels] } else { 0 };
                let up = if !prev_row.is_empty() { prev_row[x] } else { 0 };
                let up_left = if !prev_row.is_empty() && x >= channels {
                    prev_row[x - channels]
                } else {
                    0
                };
                let val = match filter {
                    0 => src[x],
                    1 => src[x].wrapping_add(left),
                    2 => src[x].wrapping_add(up),
                    3 => src[x].wrapping_add(((left as u16 + up as u16) / 2) as u8),
                    4 => src[x].wrapping_add(paeth_predictor(left, up, up_left)),
                    _ => return None,
                };
                dst[x] = val;
            }
        }
        return Some(out);
    }
    None
}

fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    let pa = (p - a as i32).abs();
    let pb = (p - b as i32).abs();
    let pc = (p - c as i32).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

struct TextState<'a> {
    line: Line,
    font: Rc<Font>,
    font_size: f32,
    text_scale_y: f32,
    x: f32,
    y: f32,
    // ActualText replaces the whole marked sequence, even if it has many Tj
    // operators or nested spans. Delay insertion until after positioning.
    replace_depth: usize,
    replacement: Option<PdfString<'a>>,
}

impl Default for TextState<'_> {
    fn default() -> Self {
        Self {
            line: Line::default(),
            font: Rc::default(),
            font_size: 0.0,
            text_scale_y: 1.0,
            x: 0.0,
            y: 0.0,
            replace_depth: 0,
            replacement: None,
        }
    }
}

impl<'a> TextState<'a> {
    fn begin_mark(&mut self, tag: &[u8], actual: Option<PdfString<'a>>) {
        if self.replace_depth > 0 {
            self.replace_depth += 1;
        } else if tag == b"Artifact" {
            self.replace_depth = 1;
        } else if let Some(s) = actual {
            self.replace_depth = 1;
            self.replacement = Some(s);
        }
    }

    fn end_mark(&mut self) {
        self.replace_depth = self.replace_depth.saturating_sub(1);
        if self.replace_depth == 0 {
            self.replacement = None;
        }
    }

    fn show(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.line.text.is_empty() {
            self.line.x = self.x;
            self.line.y = self.y;
            self.line.font_size = self.font_size * self.text_scale_y;
            self.line.bold = self.font.bold;
        }
        if self.replace_depth == 0 {
            self.font.show(bytes, &mut self.line)?;
        } else if let Some(s) = self.replacement.take() {
            push_pdf_string(&mut self.line.text, &s);
        }
        if self.line.text.len() > MAX_STREAM {
            return Err(unsupported("PDF 文本行过长"));
        }
        Ok(())
    }
}
