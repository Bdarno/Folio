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
}

#[derive(Default)]
pub(super) struct PageContent {
    pub lines: Vec<Line>,
    pub image: Option<ImageSource>,
}

pub(super) fn extract(
    page: &Page<'_>,
    fonts: &mut Fonts,
    file: &[u8],
    path: &Path,
) -> io::Result<PageContent> {
    let mut data = Vec::new();
    match page.raw().get::<Object>("Contents") {
        Some(Object::Stream(stream)) => decode(&stream, &mut data)?,
        Some(Object::Array(parts)) => {
            for stream in parts.filter_iter::<Stream>() {
                decode(&stream, &mut data)?;
                data.push(b' ');
            }
        }
        _ => return Ok(PageContent::default()),
    }
    let mut ctx = Context {
        fonts,
        file,
        path,
        output: PageContent::default(),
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
                Op::SaveState(_) if saved.len() < 128 => saved.push(state.font.clone()),
                Op::RestoreState(_) => {
                    if let Some(font) = saved.pop() {
                        state.font = font;
                    }
                }
                Op::TextFont(f) => state.font = self.fonts.get(resources, f.0)?,
                Op::BeginText(_) => {
                    state.x = 0.0;
                    state.y = 0.0;
                }
                Op::EndText(_) => self.end_line(&mut state)?,
                Op::SetTextMatrix(m) => {
                    let (x, y) = (m.4.as_f32(), m.5.as_f32());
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
                        Some(b"Image") if self.output.image.is_none() => {
                            self.output.image = self.jpeg_page(&obj);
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

    fn jpeg_page(&self, image: &Stream<'_>) -> Option<ImageSource> {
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
        Some(ImageSource::PdfPage {
            path: self.path.to_owned(),
            offset: offset as u64,
            len: raw.len(),
        })
    }
}

#[derive(Default)]
struct TextState<'a> {
    line: Line,
    font: Rc<Font>,
    x: f32,
    y: f32,
    // ActualText replaces the whole marked sequence, even if it has many Tj
    // operators or nested spans. Delay insertion until after positioning.
    replace_depth: usize,
    replacement: Option<PdfString<'a>>,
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
