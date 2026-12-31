//! Reflow text PDFs into ordinary Folio chapters. Image-only JPEG pages stay on disk.
//! Only the syntax layer and embedded CMaps are needed, no rasterizer or bundled fonts.

mod content;
mod fonts;
mod gaps;
mod reflow;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use flate2::read::ZlibDecoder;
use hayro_syntax::object::{Array, Dict, Object, ObjectIdentifier, Stream, String as PdfString};
use hayro_syntax::reader::{Reader, ReaderExt};
use hayro_syntax::{Filter, LoadPdfError, Pdf};

#[derive(Debug, Clone)]
pub(super) struct PdfOutlineItem {
    pub title: String,
    pub level: u8,
    pub page_index: usize,
}

use crate::book::{Book, BookMeta};

const MAX_FILE: u64 = 128 * 1024 * 1024;
const MAX_STREAM: usize = 8 * 1024 * 1024;
const MAX_TEXT: usize = 32 * 1024 * 1024;

fn unsupported(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, PdfIssue(message))
}

#[derive(Debug)]
struct PdfIssue(&'static str);

impl std::fmt::Display for PdfIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for PdfIssue {}

pub(super) fn shelf_message(error: &io::Error) -> Option<&'static str> {
    error
        .get_ref()?
        .downcast_ref::<PdfIssue>()
        .map(|issue| issue.0)
}

fn field(bytes: &[u8]) -> Option<String> {
    let mut text = String::new();
    fonts::push_pdf_string(&mut text, bytes);
    let value = text.trim();
    (!value.is_empty()).then(|| value.chars().take(512).collect())
}

// Probe just the ends of the file for direct Info strings. Many generators put the
// Info dictionary near the header or just before the xref. Resolve the full Info
// dictionary on open, including indirect references and compressed objects.
pub(super) fn extract_meta(path: &Path, fallback: String, head: &[u8]) -> BookMeta {
    fn find(data: &[u8], key: &[u8]) -> Option<String> {
        let pos = data.windows(key.len()).position(|s| s == key)?;
        let mut r = Reader::new(&data[pos + key.len()..]);
        r.skip_white_spaces_and_comments();
        field(&r.read_without_context::<PdfString>()?)
    }

    let mut title = find(head, b"/Title");
    let mut author = find(head, b"/Author");
    if (title.is_none() || author.is_none())
        && let Ok(mut file) = File::open(path)
        && let Ok(meta) = file.metadata()
    {
        let mut tail = Vec::new();
        if file
            .seek(SeekFrom::Start(meta.len().saturating_sub(16 * 1024)))
            .is_ok()
            && file.take(16 * 1024).read_to_end(&mut tail).is_ok()
        {
            title = title.or_else(|| find(&tail, b"/Title"));
            author = author.or_else(|| find(&tail, b"/Author"));
        }
    }
    BookMeta {
        title: title.unwrap_or(fallback),
        author,
        chapters_hint: 1,
        format: "PDF".to_owned(),
    }
}

pub(super) fn open(mut file: File, path: &Path, fallback: String) -> io::Result<Book> {
    let size = file.metadata()?.len();
    if size > MAX_FILE {
        return Err(unsupported("PDF 超过 128 MiB"));
    }
    file.rewind()?;
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    parse(bytes, path, fallback)
}

pub(super) fn parse(bytes: Vec<u8>, path: &Path, fallback: String) -> io::Result<Book> {
    if bytes.len() as u64 > MAX_FILE {
        return Err(unsupported("PDF 超过 128 MiB"));
    }
    if !bytes.starts_with(b"%PDF-") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "无效的 PDF 文件头",
        ));
    }
    let pdf = Pdf::new(bytes).map_err(|e| match e {
        LoadPdfError::Decryption(_) => unsupported("无法打开需要密码的 PDF"),
        LoadPdfError::Invalid => io::Error::new(io::ErrorKind::InvalidData, "无法解析 PDF"),
    })?;
    let info = pdf.metadata();
    let title = info.title.as_deref().and_then(field).unwrap_or(fallback);
    let author = info.author.as_deref().and_then(field);
    let outlines = extract_outlines(&pdf);
    let mut pages = Vec::new();
    let mut fonts = fonts::Fonts::default();
    let mut remaining = MAX_TEXT;
    for page in pdf.pages().iter() {
        let page = content::extract(page, &mut fonts, pdf.data().as_ref(), path)?;
        for line in &page.lines {
            // Include per-line overhead for PDFs made up of millions of tiny strings.
            remaining = remaining
                .checked_sub(line.text.len() + 64 + line.gaps.len() * 16)
                .ok_or_else(|| unsupported("PDF 文字过多"))?;
        }
        pages.push(page);
    }
    drop(pdf);
    drop(fonts);
    gaps::restore(&mut pages);
    let (chapters, cover) = reflow::build_document(pages, &outlines);
    if chapters.is_empty() {
        return Err(unsupported("PDF 没有可读取的文字或 JPEG 页面"));
    }
    Ok(Book {
        title,
        author,
        chapters,
        cover: cover.map(|image| (image, true)),
        footnotes: Default::default(),
    })
}

fn extract_outlines(pdf: &Pdf) -> Vec<PdfOutlineItem> {
    const MAX_OUTLINES: usize = 512;
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) else {
        return Vec::new();
    };
    let Some(outlines_dict) = root.get::<Dict<'_>>("Outlines") else {
        return Vec::new();
    };
    let mut page_map: HashMap<ObjectIdentifier, usize> = HashMap::new();
    for (idx, page) in pdf.pages().iter().enumerate() {
        if let Some(id) = page.raw().obj_id() {
            page_map.insert(id, idx);
        }
    }
    let mut visited: HashSet<ObjectIdentifier> = HashSet::new();
    let mut items: Vec<PdfOutlineItem> = Vec::new();

    fn walk(
        dict: &Dict<'_>,
        level: u8,
        page_map: &HashMap<ObjectIdentifier, usize>,
        visited: &mut HashSet<ObjectIdentifier>,
        out: &mut Vec<PdfOutlineItem>,
    ) {
        let mut current = dict.get::<Dict<'_>>("First");
        while let Some(node) = current {
            if out.len() >= MAX_OUTLINES {
                break;
            }
            if let Some(id) = node.obj_id()
                && !visited.insert(id)
            {
                break;
            }
            let title = node
                .get::<PdfString>("Title")
                .and_then(|s| field(&s))
                .unwrap_or_default();
            let dest_array = node.get::<Array<'_>>("Dest").or_else(|| {
                node.get::<Dict<'_>>("A")
                    .and_then(|a| a.get::<Array<'_>>("D"))
            });
            let page_index = dest_array.and_then(|arr| {
                use hayro_syntax::object::MaybeRef;
                let first = arr.raw_iter().next()?;
                match first {
                    MaybeRef::Ref(r) => page_map.get(&r.into()).copied(),
                    MaybeRef::NotRef(Object::Dict(d)) => page_map.get(&d.obj_id()?).copied(),
                    _ => None,
                }
            });
            if let Some(pi) = page_index
                && !title.is_empty()
            {
                out.push(PdfOutlineItem {
                    title,
                    level: level.min(2),
                    page_index: pi,
                });
            }
            if level < 2 {
                walk(&node, level + 1, page_map, visited, out);
            }
            current = node.get::<Dict<'_>>("Next");
        }
    }

    walk(&outlines_dict, 0, &page_map, &mut visited, &mut items);
    items
}

// Page::page_stream caches decoded data for the lifetime of the PDF. On long
// books this can exceed Voyage RAM. Decode into one short-lived buffer per page.
fn decode(stream: &Stream<'_>, out: &mut Vec<u8>) -> io::Result<()> {
    let room = MAX_STREAM.saturating_sub(out.len());
    let data = stream.raw_data();
    match stream.filters().as_slice() {
        [] if data.len() <= room => out.extend_from_slice(&data),
        [Filter::FlateDecode] => {
            ZlibDecoder::new(data.as_ref())
                .take(room as u64 + 1)
                .read_to_end(out)?;
        }
        [
            Filter::Ascii85Decode | Filter::AsciiHexDecode,
            Filter::FlateDecode,
        ]
        | [Filter::Ascii85Decode | Filter::AsciiHexDecode | Filter::LzwDecode]
            if data.len() <= room =>
        {
            let decoded = stream
                .decoded_data()
                .map_err(|_| unsupported("无法解码 PDF 内容流"))?;
            if decoded.len() > room {
                return Err(unsupported("PDF 内容流过大"));
            }
            out.extend_from_slice(&decoded);
        }
        _ => return Err(unsupported("PDF 内容流过大或编码不受支持")),
    }
    if out.len() > MAX_STREAM {
        return Err(unsupported("PDF 内容流过大"));
    }
    Ok(())
}
