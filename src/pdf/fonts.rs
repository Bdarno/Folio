//! Decode PDF text strings (metadata and ActualText) separately from glyph codes.

use std::collections::HashMap;
use std::io;
use std::rc::Rc;

use encoding_rs::{BIG5, Encoding, GB18030, MACINTOSH, UTF_16BE, UTF_16LE, WINDOWS_1252};
use hayro_cmap::{BfString, CMap};
use hayro_syntax::object::{Dict, Name, ObjectIdentifier, Stream};
use hayro_syntax::page::Resources;

use super::content::Line;
use super::{MAX_STREAM, decode, unsupported};

pub(super) fn push_pdf_string(text: &mut String, bytes: &[u8]) {
    match bytes {
        // Avoid an extra allocation for a span wrapping a single CJK glyph.
        [0xfe, 0xff, high, low] => {
            if let Some(c) = char::from_u32(u16::from_be_bytes([*high, *low]).into()) {
                text.push(c);
            }
        }
        [0xfe, 0xff, rest @ ..] => text.push_str(&UTF_16BE.decode_without_bom_handling(rest).0),
        [0xff, 0xfe, rest @ ..] => text.push_str(&UTF_16LE.decode_without_bom_handling(rest).0),
        [0xef, 0xbb, 0xbf, rest @ ..] => text.push_str(&String::from_utf8_lossy(rest)),
        _ => {
            if let Ok(s) = std::str::from_utf8(bytes) {
                text.push_str(s);
            } else {
                text.push_str(&WINDOWS_1252.decode_without_bom_handling(bytes).0);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Fonts {
    // An alias like F1 may refer to different fonts on different pages.
    cache: HashMap<ObjectIdentifier, Rc<Font>>,
    map_bytes: usize,
}

impl Fonts {
    pub fn get(&mut self, resources: &Resources<'_>, name: &Name<'_>) -> io::Result<Rc<Font>> {
        let id = resources.fonts.get_ref(name).map(ObjectIdentifier::from);
        if let Some(font) = id.and_then(|k| self.cache.get(&k)) {
            return Ok(font.clone());
        }
        let dict = resources.get_font(name).unwrap_or_default();
        let mut font = Font::from_dict(&dict, id);
        if let Some(stream) = dict.get::<Stream>("ToUnicode") {
            let mut data = Vec::new();
            decode(&stream, &mut data)?;
            if self.map_bytes + data.len() > MAX_STREAM || self.cache.len() >= 256 {
                self.cache.clear();
                self.map_bytes = 0;
            }
            font.map = CMap::parse(&data, |_| None);
            self.map_bytes += data.len();
        }
        let font = Rc::new(font);
        if let Some(key) = id {
            self.cache.insert(key, font.clone());
        }
        Ok(font)
    }
}

pub(super) struct Font {
    pub bold: bool,
    id: Option<ObjectIdentifier>,
    map: Option<CMap>,
    composite: bool,
    fallback: Option<&'static Encoding>,
}

impl Default for Font {
    fn default() -> Self {
        Self {
            bold: false,
            id: None,
            map: None,
            composite: false,
            fallback: Some(WINDOWS_1252),
        }
    }
}

impl Font {
    fn from_dict(dict: &Dict<'_>, id: Option<ObjectIdentifier>) -> Self {
        let bold = dict.get::<Name>("BaseFont").is_some_and(|n| {
            let name = n.as_str().to_ascii_lowercase();
            name.contains("bold") || name.contains("black")
        });
        let composite = dict.get::<Name>("Subtype").as_deref() == Some(b"Type0");
        let encoding = dict
            .get::<Name>("Encoding")
            .or_else(|| dict.get::<Dict>("Encoding")?.get::<Name>("BaseEncoding"));
        let fallback = match encoding.as_ref().map(Name::as_str).unwrap_or("") {
            s if s.starts_with("Uni") && (s.contains("UCS2") || s.contains("UTF16")) => {
                Some(UTF_16BE)
            }
            s if s.starts_with("GB") => Some(GB18030),
            s if s.contains("B5") => Some(BIG5),
            "MacRomanEncoding" => Some(MACINTOSH),
            // Identity-H/V map to glyph IDs. Without ToUnicode they are not Unicode.
            _ if composite => None,
            _ => Some(WINDOWS_1252),
        };
        Self {
            bold,
            id,
            map: None,
            composite,
            fallback,
        }
    }

    pub fn show(&self, mut bytes: &[u8], line: &mut Line) -> io::Result<()> {
        let text = &mut line.text;
        let Some(map) = &self.map else {
            if bytes.starts_with(&[0xfe, 0xff]) {
                push_pdf_string(text, bytes);
            } else if let Some(encoding) = self.fallback {
                text.push_str(&encoding.decode_without_bom_handling(bytes).0);
            }
            return Ok(());
        };
        while !bytes.is_empty() {
            let mut code = 0;
            let mut width = if self.composite { 2 } else { 1 };
            for (i, byte) in bytes.iter().take(4).enumerate() {
                code = code << 8 | u32::from(*byte);
                if map
                    .codespace_ranges()
                    .iter()
                    .any(|r| r.byte_len() as usize == i + 1 && (r.low()..=r.high()).contains(&code))
                {
                    width = i + 1;
                    break;
                }
            }
            let Some((glyph, rest)) = bytes.split_at_checked(width) else {
                break;
            };
            let code = glyph.iter().fold(0u32, |n, b| n << 8 | u32::from(*b));
            match map.lookup_bf_string(code) {
                Some(BfString::Char(c)) => text.push(c),
                Some(BfString::String(s)) => text.push_str(&s),
                None if !self.composite && code < 128 => text.push(code as u8 as char),
                None => {
                    if code == 0
                        && self.composite
                        && let Some(id) = self.id
                        && line.gaps.len() < 256
                    {
                        line.gaps.push((text.len(), id));
                    }
                    text.push(char::REPLACEMENT_CHARACTER);
                }
            }
            if text.len() > MAX_STREAM {
                return Err(unsupported("PDF 文本行过长"));
            }
            bytes = rest;
        }
        Ok(())
    }
}
