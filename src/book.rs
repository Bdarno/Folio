//! Book model and pure-Rust parsers for TXT (UTF-8 / UTF-16 / GB18030), FB2 / FB2.zip,
//! PDF, DRM-free MOBI / AZW3 (KF8), and rich EPUB (bold/italic/code/underline/strike/sup/sub,
//! H1-H4, blockquotes, lists, code blocks, thematic breaks, footnotes, and illustrations).

use std::collections::HashMap;
use std::fs;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

/// Lazy-loadable image source so illustrated EPUBs stay well within Kindle Voyage's 512 MB RAM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    Embedded(Vec<u8>),
    MobiRecord {
        path: PathBuf,
        offset: u64,
        len: usize,
    },
    PdfPage {
        path: PathBuf,
        offset: u64,
        len: usize,
    },
    EpubEntry {
        epub_path: PathBuf,
        entry_path: String,
    },
    CbzPage {
        path: PathBuf,
        entry_path: String,
    },
}

impl ImageSource {
    pub fn load_bytes(&self) -> io::Result<Vec<u8>> {
        match self {
            Self::Embedded(data) => Ok(data.clone()),
            Self::MobiRecord { path, offset, len } | Self::PdfPage { path, offset, len } => {
                let mut file = fs::File::open(path)?;
                file.seek(SeekFrom::Start(*offset))?;
                let mut data = vec![0; *len];
                file.read_exact(&mut data)?;
                Ok(data)
            }
            Self::EpubEntry {
                epub_path,
                entry_path,
            }
            | Self::CbzPage {
                path: epub_path,
                entry_path,
            } => {
                let file = fs::File::open(epub_path)?;
                let mut archive = ZipArchive::new(file).map_err(|e| {
                    io::Error::new(io::ErrorKind::InvalidData, format!("epub zip reopen: {e}"))
                })?;
                let mut entry = archive.by_name(entry_path).map_err(|e| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("missing epub image '{entry_path}': {e}"),
                    )
                })?;
                let mut buf = Vec::new();
                entry.read_to_end(&mut buf)?;
                Ok(buf)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    pub title: String,
    pub author: Option<String>,
    pub chapters: Vec<Chapter>,
    /// Cross-file footnotes collected across the whole book (keyed by anchor id).
    pub footnotes: HashMap<String, String>,
    /// Optional book cover `(source, is_jpeg)`.
    pub cover: Option<(ImageSource, bool)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    pub title: String,
    pub toc_level: u8,
    pub blocks: Vec<TextBlock>,
    /// Chapter-local footnotes keyed by anchor id.
    pub footnotes: HashMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub underline: bool,
    pub strike: bool,
    pub sup: bool,
    pub sub: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSpan {
    pub text: String,
    pub style: InlineStyle,
    pub footnote_id: Option<String>,
}

impl InlineSpan {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: InlineStyle::default(),
            footnote_id: None,
        }
    }

    pub fn styled(text: impl Into<String>, style: InlineStyle) -> Self {
        Self {
            text: text.into(),
            style,
            footnote_id: None,
        }
    }

    pub fn footnote_ref(label: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            text: label.into(),
            style: InlineStyle {
                sup: true,
                ..InlineStyle::default()
            },
            footnote_id: Some(id.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextBlock {
    Heading {
        level: u8,
        spans: Vec<InlineSpan>,
    },
    Paragraph(Vec<InlineSpan>),
    AlignedParagraph {
        align: TextAlign,
        spans: Vec<InlineSpan>,
    },
    BlockQuote(Vec<InlineSpan>),
    ListItem {
        marker: String,
        spans: Vec<InlineSpan>,
    },
    CodeBlock(String),
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Image {
        alt: Option<String>,
        caption: Option<String>,
        source: ImageSource,
        is_jpeg: bool,
    },
    ThematicBreak,
}

impl TextBlock {
    pub fn plain_text(&self) -> Option<String> {
        Some(match self {
            TextBlock::Heading { spans, .. }
            | TextBlock::Paragraph(spans)
            | TextBlock::AlignedParagraph { spans, .. }
            | TextBlock::BlockQuote(spans)
            | TextBlock::ListItem { spans, .. } => plain_text_of_spans(spans),
            TextBlock::CodeBlock(code) => code.clone(),
            TextBlock::Table { headers, rows } => {
                let mut parts: Vec<String> = Vec::new();
                if !headers.is_empty() {
                    parts.push(headers.join(" · "));
                }
                for row in rows {
                    parts.push(row.join(" · "));
                }
                parts.join(" ")
            }
            TextBlock::Image { .. } | TextBlock::ThematicBreak => return None,
        })
    }
}

pub fn plain_text_of_spans(spans: &[InlineSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        out.push_str(&s.text);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookMeta {
    pub title: String,
    pub author: Option<String>,
    pub chapters_hint: usize,
    pub format: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SearchHit {
    pub chapter_index: usize,
    pub chapter_title: String,
    pub block_index: usize,
    pub snippet: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookFormat {
    Epub,
    Pdf,
    Cbz,
    Fb2,
    Fb2Zip,
    Mobi,
    Txt,
}

fn is_cbz_image_entry(name: &str) -> bool {
    if name.ends_with('/') || name.starts_with("__MACOSX/") {
        return false;
    }
    let base = name.rsplit('/').next().unwrap_or(name);
    if base.starts_with('.') {
        return false;
    }
    let lower = base.to_ascii_lowercase();
    lower.ends_with(".jpg") || lower.ends_with(".jpeg") || lower.ends_with(".png")
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.bytes().peekable();
    let mut ib = b.bytes().peekable();
    loop {
        match (ia.peek().copied(), ib.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut sa = Vec::new();
                while let Some(&c) = ia.peek() {
                    if c.is_ascii_digit() {
                        sa.push(c);
                        ia.next();
                    } else {
                        break;
                    }
                }
                let mut sb = Vec::new();
                while let Some(&c) = ib.peek() {
                    if c.is_ascii_digit() {
                        sb.push(c);
                        ib.next();
                    } else {
                        break;
                    }
                }
                let ta = sa
                    .iter()
                    .position(|&c| c != b'0')
                    .map_or(&[][..], |i| &sa[i..]);
                let tb = sb
                    .iter()
                    .position(|&c| c != b'0')
                    .map_or(&[][..], |i| &sb[i..]);
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(ca), Some(cb)) => {
                let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                ia.next();
                ib.next();
            }
        }
    }
}

/// Detect real e-book format from file header magic bytes (falling back to extension).
pub fn detect_format(bytes: &[u8], path: Option<&Path>) -> BookFormat {
    if bytes.starts_with(b"%PDF-") {
        return BookFormat::Pdf;
    }
    if bytes.len() >= 4 && &bytes[..4] == b"PK\x03\x04" {
        if let Ok(archive) = ZipArchive::new(Cursor::new(bytes)) {
            let mut has_fb2 = false;
            let mut has_img = false;
            for name in archive.file_names() {
                if name.eq_ignore_ascii_case("META-INF/container.xml") {
                    return BookFormat::Epub;
                }
                if name.to_ascii_lowercase().ends_with(".fb2") {
                    has_fb2 = true;
                } else if is_cbz_image_entry(name) {
                    has_img = true;
                }
            }
            if has_fb2 {
                return BookFormat::Fb2Zip;
            }
            if has_img {
                return BookFormat::Cbz;
            }
        }
        if let Some(p) = path {
            let lower = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if lower.ends_with(".fb2.zip") {
                return BookFormat::Fb2Zip;
            }
            if lower.ends_with(".epub") {
                return BookFormat::Epub;
            }
            if lower.ends_with(".cbz") {
                return BookFormat::Cbz;
            }
        }
    }

    if bytes.len() >= 68 && (&bytes[60..68] == b"BOOKMOBI" || &bytes[60..68] == b"TEXtREAd") {
        return BookFormat::Mobi;
    }

    let probe_len = bytes.len().min(2048);
    let prefix = String::from_utf8_lossy(&bytes[..probe_len]).to_ascii_lowercase();
    if prefix.contains("<fictionbook") {
        return BookFormat::Fb2;
    }

    if let Some(p) = path {
        let lower = p
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if lower.ends_with(".fb2") {
            return BookFormat::Fb2;
        }
        if lower.ends_with(".fb2.zip") {
            return BookFormat::Fb2Zip;
        }
        if lower.ends_with(".epub") {
            return BookFormat::Epub;
        }
        if lower.ends_with(".pdf") {
            return BookFormat::Pdf;
        }
        if lower.ends_with(".cbz") {
            return BookFormat::Cbz;
        }
        if lower.ends_with(".mobi") || lower.ends_with(".azw3") || lower.ends_with(".azw") {
            return BookFormat::Mobi;
        }
    }

    BookFormat::Txt
}

/// Fast metadata extractor for bookshelf caching (sniffs magic bytes; avoids loading whole books).
pub fn extract_book_meta(path: &Path) -> BookMeta {
    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("未命名书籍")
        .to_string();
    let format = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_uppercase())
        .unwrap_or_else(|| "TXT".to_string());

    let fallback = || BookMeta {
        title: fallback_title.clone(),
        author: None,
        chapters_hint: 1,
        format: format.clone(),
    };

    let Ok(file) = fs::File::open(path) else {
        return fallback();
    };
    let mut head = Vec::with_capacity(2048);
    if file.take(2048).read_to_end(&mut head).is_err() {
        return fallback();
    }

    if head.starts_with(b"%PDF-") || format == "PDF" {
        return crate::pdf::extract_meta(path, fallback_title, &head);
    }

    let is_zip = head.len() >= 4 && &head[..4] == b"PK\x03\x04";
    if is_zip {
        if let Ok(zip_file) = fs::File::open(path)
            && let Ok(mut archive) = ZipArchive::new(zip_file)
        {
            if let Ok(container_xml) = read_zip_text(&mut archive, "META-INF/container.xml")
                && let Ok(opf_path) = parse_container_xml(&container_xml)
                && let Ok(opf_xml) = read_zip_text(&mut archive, &opf_path)
                && let Ok(opf) = parse_opf(&opf_xml)
            {
                return BookMeta {
                    title: opf.title.unwrap_or(fallback_title),
                    author: opf.author,
                    chapters_hint: opf.spine.len().max(1),
                    format: "EPUB".to_string(),
                };
            }
            if let Some(meta) = crate::fb2::extract_fb2_meta(path) {
                return meta;
            }
            let img_count = archive
                .file_names()
                .filter(|n| is_cbz_image_entry(n))
                .count();
            if img_count > 0 || format == "CBZ" {
                return BookMeta {
                    title: fallback_title,
                    author: None,
                    chapters_hint: img_count.max(1),
                    format: "CBZ".to_string(),
                };
            }
        }
        return fallback();
    }

    if head.len() >= 68 && (&head[60..68] == b"BOOKMOBI" || &head[60..68] == b"TEXtREAd") {
        return crate::mobi::extract_mobi_meta(path).unwrap_or_else(fallback);
    }

    let prefix_lower = String::from_utf8_lossy(&head).to_ascii_lowercase();
    if prefix_lower.contains("<fictionbook") {
        return crate::fb2::extract_fb2_meta(path).unwrap_or_else(fallback);
    }

    let Ok(file) = fs::File::open(path) else {
        return fallback();
    };
    let mut buf = Vec::with_capacity(8192);
    if file.take(8192).read_to_end(&mut buf).is_err() {
        return fallback();
    }
    let (title, author) = crate::txt::extract_txt_meta(fallback_title, &buf);
    BookMeta {
        title,
        author,
        chapters_hint: 1,
        format,
    }
}

impl Book {
    #[allow(dead_code)]
    pub fn search(&self, query: &str, max_hits: usize) -> Vec<SearchHit> {
        let trimmed = query.trim();
        if trimmed.is_empty() || max_hits == 0 {
            return Vec::new();
        }
        let needle = trimmed.to_lowercase();
        let needle_chars = needle.chars().count();
        let mut hits = Vec::new();

        'outer: for (ch_idx, chapter) in self.chapters.iter().enumerate() {
            for (blk_idx, block) in chapter.blocks.iter().enumerate() {
                let Some(text) = block.plain_text() else {
                    continue;
                };
                if text.is_empty() {
                    continue;
                }
                let lower = text.to_lowercase();
                let Some(byte_pos) = lower.find(&needle) else {
                    continue;
                };
                let match_char_start = lower[..byte_pos].chars().count();
                let match_char_end = match_char_start + needle_chars;
                let chars: Vec<char> = text.chars().collect();
                let win_start = match_char_start.saturating_sub(18).min(chars.len());
                let win_end = (match_char_end + 32).min(chars.len());

                let mut snippet = String::new();
                if win_start > 0 {
                    snippet.push('…');
                }
                for &ch in &chars[win_start..win_end] {
                    snippet.push(if ch == '\n' { ' ' } else { ch });
                }
                if win_end < chars.len() {
                    snippet.push('…');
                }

                hits.push(SearchHit {
                    chapter_index: ch_idx,
                    chapter_title: chapter.title.clone(),
                    block_index: blk_idx,
                    snippet,
                });
                if hits.len() >= max_hits {
                    break 'outer;
                }
            }
        }

        hits
    }

    pub fn from_file(path: &Path) -> io::Result<Self> {
        let fallback_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("未命名书籍")
            .to_string();
        // Keep large image resources on disk and enforce the PDF size limit before reading.
        let mut file = fs::File::open(path)?;
        let mut head = [0; 68];
        if file.read_exact(&mut head).is_ok() && detect_format(&head, None) == BookFormat::Mobi {
            return crate::mobi::parse_mobi_file(fallback_title, file, path);
        }
        if detect_format(&head, Some(path)) == BookFormat::Pdf {
            return crate::pdf::open(file, path, fallback_title);
        }
        file.rewind()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        match detect_format(&bytes, Some(path)) {
            BookFormat::Pdf => crate::pdf::parse(bytes, path, fallback_title),
            BookFormat::Epub => Self::from_epub_with_source(&bytes, Some(path)),
            BookFormat::Cbz => Self::from_cbz_with_source(&bytes, Some(path), fallback_title),
            BookFormat::Fb2 => crate::fb2::parse_fb2_bytes(fallback_title, &bytes),
            BookFormat::Fb2Zip => crate::fb2::parse_fb2_zip_bytes(fallback_title, &bytes),
            BookFormat::Mobi => crate::mobi::parse_mobi_bytes(fallback_title, &bytes),
            BookFormat::Txt => Ok(Self::from_txt_bytes(fallback_title, &bytes)),
        }
    }

    fn from_cbz_with_source(
        bytes: &[u8],
        cbz_path: Option<&Path>,
        title: String,
    ) -> io::Result<Self> {
        const MAX_CBZ_PAGES: usize = 2000;
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| {
            io::Error::new(io::ErrorKind::InvalidData, format!("invalid cbz zip: {e}"))
        })?;
        let mut entries: Vec<String> = archive
            .file_names()
            .filter(|n| is_cbz_image_entry(n))
            .map(str::to_string)
            .collect();
        entries.sort_by(|a, b| natural_cmp(a, b));
        entries.truncate(MAX_CBZ_PAGES);
        if entries.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "CBZ archive contains no PNG/JPEG images",
            ));
        }

        let mut chapters = Vec::with_capacity(entries.len());
        let mut cover = None;
        for (idx, entry_path) in entries.into_iter().enumerate() {
            let is_jpeg = {
                let lower = entry_path.to_ascii_lowercase();
                lower.ends_with(".jpg") || lower.ends_with(".jpeg")
            };
            let source = match cbz_path {
                Some(p) => ImageSource::CbzPage {
                    path: p.to_path_buf(),
                    entry_path: entry_path.clone(),
                },
                None => {
                    let mut entry = archive.by_name(&entry_path).map_err(|e| {
                        io::Error::new(io::ErrorKind::InvalidData, format!("cbz entry read: {e}"))
                    })?;
                    let mut data = Vec::new();
                    entry.read_to_end(&mut data)?;
                    ImageSource::Embedded(data)
                }
            };
            if idx == 0 {
                cover = Some((source.clone(), is_jpeg));
            }
            chapters.push(Chapter {
                title: format!("第 {} 页", idx + 1),
                toc_level: 0,
                blocks: vec![TextBlock::Image {
                    alt: None,
                    caption: None,
                    source,
                    is_jpeg,
                }],
                footnotes: HashMap::new(),
            });
        }

        Ok(Self {
            title,
            author: None,
            chapters,
            footnotes: HashMap::new(),
            cover,
        })
    }

    pub fn from_txt_bytes(title: String, bytes: &[u8]) -> Self {
        crate::txt::parse_txt_bytes(title, bytes)
    }

    #[allow(dead_code)]
    pub fn from_epub_bytes(bytes: &[u8]) -> io::Result<Self> {
        Self::from_epub_with_source(bytes, None)
    }

    fn from_epub_with_source(bytes: &[u8], epub_path: Option<&Path>) -> io::Result<Self> {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| {
            io::Error::new(io::ErrorKind::InvalidData, format!("invalid epub zip: {e}"))
        })?;

        let container_xml = read_zip_text(&mut archive, "META-INF/container.xml")?;
        let opf_path = parse_container_xml(&container_xml)?;
        let opf_dir = dir_of(&opf_path);

        let opf_xml = read_zip_text(&mut archive, &opf_path)?;
        let opf = parse_opf(&opf_xml)?;

        // Parse official TOC from EPUB 3 `nav.xhtml` or EPUB 2 `toc.ncx`.
        let mut toc_map: HashMap<String, String> = HashMap::new();
        if let Some(nav_id) = &opf.nav_id
            && let Some(href) = opf.manifest.get(nav_id)
        {
            let nav_path = resolve_relative_path(opf_dir, href);
            let nav_dir = dir_of(&nav_path);
            if let Ok(nav_xml) = read_zip_text(&mut archive, &nav_path) {
                toc_map = parse_nav_toc(&nav_xml, nav_dir);
            }
        }
        if toc_map.is_empty()
            && let Some(ncx_id) = &opf.ncx_id
            && let Some(href) = opf.manifest.get(ncx_id)
        {
            let ncx_path = resolve_relative_path(opf_dir, href);
            let ncx_dir = dir_of(&ncx_path);
            if let Ok(ncx_xml) = read_zip_text(&mut archive, &ncx_path) {
                toc_map = parse_ncx_toc(&ncx_xml, ncx_dir);
            }
        }

        // Extract cover image (EPUB 3 `cover-image` property, then EPUB 2 `<meta name="cover">`).
        let mut cover: Option<(ImageSource, bool)> = None;
        let cover_id = opf
            .cover_image_id
            .as_deref()
            .or(opf.meta_cover_id.as_deref());
        if let Some(cid) = cover_id
            && let Some(href) = opf.manifest.get(cid)
        {
            let lower = href.to_ascii_lowercase();
            let is_jpeg = lower.ends_with(".jpg") || lower.ends_with(".jpeg");
            let is_png = lower.ends_with(".png");
            if is_jpeg || is_png {
                let entry_path = resolve_relative_path(opf_dir, href);
                if let Some(src) = make_image_source(epub_path, &entry_path, &mut archive) {
                    cover = Some((src, is_jpeg));
                }
            }
        }

        let mut chapters = Vec::new();
        let mut book_footnotes: HashMap<String, String> = HashMap::new();

        for (idx, idref) in opf.spine.iter().enumerate() {
            let Some(href) = opf.manifest.get(idref) else {
                continue;
            };
            let entry_path = resolve_relative_path(opf_dir, href);
            let entry_dir = dir_of(&entry_path);
            let Ok(xhtml) = read_zip_text(&mut archive, &entry_path) else {
                continue;
            };
            let parsed = parse_xhtml_chapter(&xhtml, entry_dir, epub_path, &mut archive);
            for (k, v) in &parsed.footnotes {
                book_footnotes.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in &parsed.id_texts {
                book_footnotes.entry(k.clone()).or_insert_with(|| v.clone());
            }
            if parsed.blocks.is_empty() {
                continue;
            }
            let chapter_title = toc_map
                .get(&entry_path)
                .cloned()
                .or(parsed.first_heading)
                .unwrap_or_else(|| format!("第 {} 节", idx + 1));
            let mut ch_notes = parsed.footnotes;
            for (k, v) in parsed.id_texts {
                ch_notes.entry(k).or_insert(v);
            }
            chapters.push(Chapter {
                title: chapter_title,
                toc_level: 0,
                blocks: parsed.blocks,
                footnotes: ch_notes,
            });
        }

        // Fallback cover: if chapter 0 is image-only, borrow that image as cover thumbnail.
        if cover.is_none()
            && let Some(first_ch) = chapters.first()
            && first_ch.blocks.len() == 1
            && let TextBlock::Image {
                source, is_jpeg, ..
            } = &first_ch.blocks[0]
        {
            cover = Some((source.clone(), *is_jpeg));
        }

        let toc_is_trustworthy = !toc_map.is_empty() && toc_map.len() * 2 >= chapters.len();
        let chapters = reconstruct_chapters(chapters, toc_is_trustworthy);

        if chapters.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "epub contains no readable text chapters",
            ));
        }

        Ok(Self {
            title: opf.title.unwrap_or_else(|| "未命名书籍".to_string()),
            author: opf.author,
            chapters,
            footnotes: book_footnotes,
            cover,
        })
    }

    /// Built-in 3-chapter Chinese literary & typography showcase.
    pub fn demo() -> Self {
        let bold = InlineStyle {
            bold: true,
            ..InlineStyle::default()
        };
        let italic = InlineStyle {
            italic: true,
            ..InlineStyle::default()
        };
        let code = InlineStyle {
            code: true,
            ..InlineStyle::default()
        };
        let underline = InlineStyle {
            underline: true,
            ..InlineStyle::default()
        };
        let strike = InlineStyle {
            strike: true,
            ..InlineStyle::default()
        };
        let sup = InlineStyle {
            sup: true,
            ..InlineStyle::default()
        };
        let sub = InlineStyle {
            sub: true,
            ..InlineStyle::default()
        };

        let mut ch3_notes = HashMap::new();
        ch3_notes.insert(
            "fn1".to_string(),
            "Kindle Voyage（2014）配备 6 英寸 300 ppi Carta 电子墨水屏，原生支持 16 级灰阶显示。"
                .to_string(),
        );
        ch3_notes.insert(
            "fn2".to_string(),
            "Atkinson 误差扩散抖动仅向邻域传播 6/8 量化误差，在保留高光纸感的同时维持锐利轮廓。"
                .to_string(),
        );

        let demo_png = build_demo_illustration_png();
        let demo_cover = build_demo_cover_png();

        Self {
            title: "素笺 · 试读样章".to_string(),
            author: Some("Folio 排版引擎".to_string()),
            footnotes: ch3_notes.clone(),
            cover: Some((ImageSource::Embedded(demo_cover), false)),
            chapters: vec![
                Chapter {
                    title: "第一章 纸与光".to_string(),
                    toc_level: 0,
                    footnotes: HashMap::new(),
                    blocks: vec![
                        TextBlock::Heading {
                            level: 1,
                            spans: vec![InlineSpan::plain("第一章 纸与光")],
                        },
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "秋夜的窗台很静，台灯拧到最暗，光只落在一本书的边角上。所谓“好纸”，其实并不是越白越亮，而是让视线愿意停下来，一字一句读完一段漫长的句子。屏幕也是如此——当多余的阴影、渐变和动画全部退场，只剩下纯白纸面、细黑分割线与恰到好处的留白，一台旧机器也就重新拥有了书的温度。",
                        )]),
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "Kindle Voyage 至今仍有一块难得的好屏幕：300 ppi 纯平微蚀刻玻璃，阳光下不反光，夜里前光匀净。更让人念念不忘的，是左右对称的 PagePress 压敏翻页键。指尖轻轻一压，机身给出一次干脆利落的短震，“咔嗒”一声，下一页便悄无声息地展开。没有黑闪，没有卡顿，只有阅读本身。",
                        )]),
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "「为什么还要费心做一套排版引擎呢？」朋友在茶歇时问我。答案很简单：中文标点讲究避头尾，逗号、句号、分号、问号不该孤零零地掉在行首；前引号、前括号与书名号《》，也不该尴尬地挂在行尾。段首空两格，行高舒展，字重微加墨——这些细枝末节合起来，才叫「像一页好纸」。",
                        )]),
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "Folio 的核心程序编译为单个 ARMv7 静态二进制文件，不破坏原厂分区，随时拷入即可运行，也随时可以无痛卸载。日常阅读完全停留在轻量的原生 Linux 层，耗电克制，响应极快；等到想看正版书城或追更微信读书时，再按需切入 Readom 容器。",
                        )]),
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "待机时的屏幕也不必闲着。一张经过居中裁剪、对比度增强与抖动处理的黑白插画，或者由几十字节 JSON 实时渲染的「极简日历 + 每日书摘 + 阅读进度」，都能让这台十多年前的阅读器安安静静地摆在书桌上，像一本随时准备翻开的画报。",
                        )]),
                    ],
                },
                Chapter {
                    title: "第二章 多语混排与细节".to_string(),
                    toc_level: 0,
                    footnotes: HashMap::new(),
                    blocks: vec![
                        TextBlock::Heading {
                            level: 1,
                            spans: vec![InlineSpan::plain("第二章 多语混排与细节")],
                        },
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "在Kindle Voyage上运行Rust程序，编译为armv7-unknown-linux-musleabihf静态二进制，体积不到1MB，支持300 ppi、16级灰阶与100%纯静态链接。无论正文里是否手动敲下空格，中西文之间都会自动补齐约四分之一字宽的呼吸感，英文单词内部则保持紧致字距与字偶微调。",
                        )]),
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "「“好纸”的秘密，在于《素笺》的每一处细节！」（见W3C clreq第3.2节）。连续出现的全角标点会自动度量真实墨迹边界并适度挤压，既不松散露白，也不重叠碰撞；行首遇到前引号时还会略微左齐，让版心边缘像铅字排印一样笔直。",
                        )]),
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "纸书的呼吸感——细腻、克制……令人沉静。遇到双破折号或省略号时，排版引擎会把它们视为不可拆分的整体，绝不让一半留在行尾、一半掉到下一行。",
                        )]),
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "在café里翻阅naïve或München游记，偶尔也会遇见日本語のひらがな・カタカナ、한국어 문장、希腊字母 αβγ，甚至一句俄文 Привет。字体回退链按需懒加载，保证启动飞快、内存克制，同时告别方框缺字。",
                        )]),
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "项目双轨容器参考 https://github.com/hbyxabc/readom 社区方案，遇到超长链接或标识符时，会在 /、-、_ 等自然分隔符处优雅折行。",
                        )]),
                    ],
                },
                Chapter {
                    title: "第三章 富文本、脚注与插图".to_string(),
                    toc_level: 0,
                    footnotes: ch3_notes,
                    blocks: vec![
                        TextBlock::Heading {
                            level: 1,
                            spans: vec![InlineSpan::plain("第三章 富文本、脚注与插图")],
                        },
                        TextBlock::Paragraph(vec![
                            InlineSpan::plain("一本耐看的电子书，不仅有正文，还应精准呈现"),
                            InlineSpan::styled("粗体强调", bold),
                            InlineSpan::plain("、"),
                            InlineSpan::styled("优雅斜体", italic),
                            InlineSpan::plain("（如 "),
                            InlineSpan::styled("The Elements of Typographic Style", italic),
                            InlineSpan::plain("）、"),
                            InlineSpan::styled("行内代码", code),
                            InlineSpan::plain("、"),
                            InlineSpan::styled("下划线", underline),
                            InlineSpan::plain("与"),
                            InlineSpan::styled("修订删除线", strike),
                            InlineSpan::plain("，以及化学式 H"),
                            InlineSpan::styled("2", sub),
                            InlineSpan::plain("O 与公式 E = mc"),
                            InlineSpan::styled("2", sup),
                            InlineSpan::plain("。"),
                            InlineSpan::footnote_ref("[1]", "fn1"),
                        ]),
                        TextBlock::BlockQuote(vec![
                            InlineSpan::plain("“好的排版应当像一只晶莹剔透的酒杯，人们只记住其中的美酒，而不会留意杯壁的存在。”—— "),
                            InlineSpan::styled("Beatrice Warde", italic),
                        ]),
                        TextBlock::Heading {
                            level: 2,
                            spans: vec![InlineSpan::plain("排版元素清单")],
                        },
                        TextBlock::ListItem {
                            marker: "•".to_string(),
                            spans: vec![
                                InlineSpan::styled("原生粗斜体字槽", bold),
                                InlineSpan::plain("：自动匹配宋体/苹方粗体与 Palatino 斜体，缺失时启用墨水屏仿粗/仿斜。"),
                            ],
                        },
                        TextBlock::ListItem {
                            marker: "•".to_string(),
                            spans: vec![
                                InlineSpan::styled("页底自动脚注", bold),
                                InlineSpan::plain("：解析 "),
                                InlineSpan::styled("epub:type=\"footnote\"", code),
                                InlineSpan::plain("，为当前页引用的注脚自动预留底部空间。"),
                            ],
                        },
                        TextBlock::ListItem {
                            marker: "1.".to_string(),
                            spans: vec![InlineSpan::plain("有序列表与无序列表均采用清晰悬挂缩进，阅读层次一目了然。")],
                        },
                        TextBlock::ListItem {
                            marker: "2.".to_string(),
                            spans: vec![InlineSpan::plain("代码块保留原始等宽缩进，并配有克制的浅灰底框。")],
                        },
                        TextBlock::CodeBlock(
                            "fn refresh_page(mode: RefreshMode) {\n    // Flashless REAGL update on i.MX6SL\n    epdc.send_update(region, mode);\n}".to_string(),
                        ),
                        TextBlock::ThematicBreak,
                        TextBlock::Paragraph(vec![
                            InlineSpan::plain("对于技术书、游记与绘本，内嵌插图会自动等比缩放，并经由 16 级灰阶 Atkinson 抖动渲染。"),
                            InlineSpan::footnote_ref("[2]", "fn2"),
                        ]),
                        TextBlock::Image {
                            alt: Some("远山与明月墨水屏插图".to_string()),
                            caption: Some("图 1 · 16 级灰阶 Atkinson 抖动插图示例".to_string()),
                            source: ImageSource::Embedded(demo_png),
                            is_jpeg: false,
                        },
                        TextBlock::Table {
                            headers: vec![
                                "预设".to_string(),
                                "字号 / 行距".to_string(),
                                "适用场景".to_string(),
                            ],
                            rows: vec![
                                vec![
                                    "纸书经典".to_string(),
                                    "44px · 1.65×".to_string(),
                                    "长篇小说、散文沉浸阅读".to_string(),
                                ],
                                vec![
                                    "清爽通读".to_string(),
                                    "42px · 1.55×".to_string(),
                                    "技术书、随笔与混排文档".to_string(),
                                ],
                                vec![
                                    "大字护眼".to_string(),
                                    "56px · 1.72×".to_string(),
                                    "夜间昏暗光线放松浏览".to_string(),
                                ],
                            ],
                        },
                        TextBlock::AlignedParagraph {
                            align: TextAlign::Right,
                            spans: vec![InlineSpan::styled(
                                "—— 素笺排版引擎 · Kindle Voyage",
                                InlineStyle {
                                    italic: true,
                                    ..InlineStyle::default()
                                },
                            )],
                        },
                    ],
                },
            ],
        }
    }
}

/// Generate a serene procedural ink-wash mountain & moon PNG illustration for Chapter 3.
fn build_demo_illustration_png() -> Vec<u8> {
    let w = 640usize;
    let h = 280usize;
    let mut pixels = vec![0u8; w * h];

    let moon_cx = 470.0f32;
    let moon_cy = 82.0f32;
    let moon_r = 34.0f32;

    for y in 0..h {
        let yf = y as f32;
        // Soft paper-sky vertical wash.
        let sky = 238.0 - (yf / h as f32) * 34.0;
        let ridge1 = 164.0 + (y as f32 * 0.0).min(0.0); // placeholder replaced below per x
        let _ = ridge1;
        for x in 0..w {
            let xf = x as f32;
            let far_ridge =
                156.0 - 38.0 * ((xf * 0.0085 + 0.6).sin()) - 18.0 * ((xf * 0.021).cos());
            let mid_ridge = 194.0 - 28.0 * ((xf * 0.011 + 2.4).sin()) - 12.0 * ((xf * 0.029).sin());
            let near_ridge =
                228.0 - 20.0 * ((xf * 0.014 + 4.1).sin()) - 10.0 * ((xf * 0.036).cos());

            let dist_moon = ((xf - moon_cx).powi(2) + (yf - moon_cy).powi(2)).sqrt();
            let mut val = sky;
            if dist_moon < moon_r {
                val = 252.0;
            } else if dist_moon < moon_r + 28.0 {
                let halo = 1.0 - (dist_moon - moon_r) / 28.0;
                val = (val + halo * 22.0).min(250.0);
            }

            if yf >= far_ridge {
                let depth = ((yf - far_ridge) / 70.0).clamp(0.0, 1.0);
                val = 152.0 + depth * 32.0;
            }
            if yf >= mid_ridge {
                let depth = ((yf - mid_ridge) / 60.0).clamp(0.0, 1.0);
                val = 96.0 + depth * 28.0;
            }
            if yf >= near_ridge {
                let depth = ((yf - near_ridge) / 50.0).clamp(0.0, 1.0);
                val = 42.0 + depth * 22.0;
            }

            pixels[y * w + x] = val.round().clamp(0.0, 255.0) as u8;
        }
    }

    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w as u32, h as u32);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    if let Ok(mut writer) = encoder.write_header() {
        let _ = writer.write_image_data(&pixels);
    }
    out
}

/// Generate a minimalist ink-wash book cover PNG for the built-in demo book.
fn build_demo_cover_png() -> Vec<u8> {
    let w = 272usize;
    let h = 384usize;
    let mut pixels = vec![246u8; w * h];

    for y in 0..h {
        let yf = y as f32;
        for x in 0..w {
            let xf = x as f32;
            let on_border = x == 12 || x == w - 13 || y == 12 || y == h - 13;
            let on_inner = x == 20 || x == w - 21 || y == 20 || y == h - 21;
            let ridge1 = 272.0 - 24.0 * (xf * 0.022).sin() - 10.0 * (xf * 0.05).cos();
            let ridge2 = 318.0 - 18.0 * (xf * 0.03 + 1.5).sin();
            let dist_sun = ((xf - 196.0).powi(2) + (yf - 98.0).powi(2)).sqrt();

            let mut v = 248.0 - (yf / h as f32) * 18.0;
            if dist_sun < 26.0 {
                v = 186.0;
            } else if dist_sun < 28.0 {
                v = 120.0;
            }
            if yf >= ridge1 {
                v = 132.0 + ((yf - ridge1) / 50.0).clamp(0.0, 1.0) * 28.0;
            }
            if yf >= ridge2 {
                v = 48.0 + ((yf - ridge2) / 40.0).clamp(0.0, 1.0) * 24.0;
            }
            if on_border {
                v = 24.0;
            } else if on_inner {
                v = 160.0;
            }
            pixels[y * w + x] = v.round().clamp(0.0, 255.0) as u8;
        }
    }

    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w as u32, h as u32);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    if let Ok(mut writer) = encoder.write_header() {
        let _ = writer.write_image_data(&pixels);
    }
    out
}

fn make_image_source(
    epub_path: Option<&Path>,
    entry_path: &str,
    archive: &mut ZipArchive<Cursor<&[u8]>>,
) -> Option<ImageSource> {
    if let Some(path) = epub_path {
        if archive.by_name(entry_path).is_ok() {
            return Some(ImageSource::EpubEntry {
                epub_path: path.to_path_buf(),
                entry_path: entry_path.to_string(),
            });
        }
        return None;
    }
    let data = read_zip_bytes(archive, entry_path).ok()?;
    Some(ImageSource::Embedded(data))
}

fn parse_ncx_toc(xml: &str, base_dir: &str) -> HashMap<String, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut map = HashMap::new();
    let mut in_text = false;
    let mut current_label: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"text" => in_text = true,
                    b"content" => {
                        if let Some(src) = attr_value(&e, b"src")
                            && let Some(label) = current_label.take()
                        {
                            let path = resolve_relative_path(base_dir, &src);
                            map.entry(path).or_insert(label);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == b"content"
                    && let Some(src) = attr_value(&e, b"src")
                    && let Some(label) = current_label.take()
                {
                    let path = resolve_relative_path(base_dir, &src);
                    map.entry(path).or_insert(label);
                }
            }
            Ok(Event::Text(t)) if in_text => {
                let raw = std::str::from_utf8(t.as_ref()).unwrap_or("");
                let label = normalize_whitespace_full(&decode_entities(raw));
                if !label.is_empty() {
                    current_label = Some(label);
                }
            }
            Ok(Event::End(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == b"text" {
                    in_text = false;
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }
    map
}

fn parse_nav_toc(xhtml: &str, base_dir: &str) -> HashMap<String, String> {
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut map = HashMap::new();
    let mut in_nav = false;
    let mut current_href: Option<String> = None;
    let mut current_text = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"nav" => {
                        let nav_type = attr_value(&e, b"type").unwrap_or_default();
                        if nav_type.is_empty() || nav_type.contains("toc") {
                            in_nav = true;
                        }
                    }
                    b"a" if in_nav => {
                        current_href = attr_value(&e, b"href");
                        current_text.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if current_href.is_some() => {
                let raw = std::str::from_utf8(t.as_ref()).unwrap_or("");
                current_text.push_str(&decode_entities(raw));
            }
            Ok(Event::End(e)) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"a" => {
                        if let Some(href) = current_href.take() {
                            let label = normalize_whitespace_full(&current_text);
                            if !label.is_empty() {
                                let path = resolve_relative_path(base_dir, &href);
                                map.entry(path).or_insert(label);
                            }
                        }
                        current_text.clear();
                    }
                    b"nav" => in_nav = false,
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }
    map
}

fn dir_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(pos) => &path[..=pos],
        None => "",
    }
}

fn read_zip_bytes<R: Read + io::Seek>(
    archive: &mut ZipArchive<R>,
    path: &str,
) -> io::Result<Vec<u8>> {
    let mut file = archive.by_name(path).map_err(|e| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("missing zip entry {path}: {e}"),
        )
    })?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

fn read_zip_text<R: Read + io::Seek>(
    archive: &mut ZipArchive<R>,
    path: &str,
) -> io::Result<String> {
    let buf = read_zip_bytes(archive, path)?;
    Ok(crate::txt::decode_txt_bytes(&buf))
}

fn parse_container_xml(xml: &str) -> io::Result<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(e)) | Ok(Event::Start(e))
                if local_name(e.name().as_ref()) == b"rootfile" =>
            {
                if let Some(full_path) = attr_value(&e, b"full-path") {
                    return Ok(full_path);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("container.xml parse error: {e}"),
                ));
            }
        }
        buf.clear();
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "container.xml missing rootfile full-path",
    ))
}

struct OpfData {
    title: Option<String>,
    author: Option<String>,
    manifest: HashMap<String, String>,
    spine: Vec<String>,
    ncx_id: Option<String>,
    nav_id: Option<String>,
    cover_image_id: Option<String>,
    meta_cover_id: Option<String>,
}

fn parse_opf(xml: &str) -> io::Result<OpfData> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut title = None;
    let mut author = None;
    let mut manifest = HashMap::new();
    let mut spine = Vec::new();
    let mut ncx_id = None;
    let mut nav_id = None;
    let mut cover_image_id = None;
    let mut meta_cover_id = None;
    let mut active_meta: Option<&'static str> = None;

    let record_item = |e: &BytesStart<'_>,
                       manifest: &mut HashMap<String, String>,
                       nav_id: &mut Option<String>,
                       cover_image_id: &mut Option<String>,
                       ncx_id: &mut Option<String>| {
        if let (Some(id), Some(href)) = (attr_value(e, b"id"), attr_value(e, b"href")) {
            let props = attr_value(e, b"properties").unwrap_or_default();
            let media = attr_value(e, b"media-type").unwrap_or_default();
            if props.split_whitespace().any(|p| p == "nav") && nav_id.is_none() {
                *nav_id = Some(id.clone());
            }
            if props.split_whitespace().any(|p| p == "cover-image") && cover_image_id.is_none() {
                *cover_image_id = Some(id.clone());
            }
            if media == "application/x-dtbncx+xml" && ncx_id.is_none() {
                *ncx_id = Some(id.clone());
            }
            manifest.insert(id, href);
        }
    };

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());
                match name {
                    b"title" if title.is_none() => active_meta = Some("title"),
                    b"creator" if author.is_none() => active_meta = Some("creator"),
                    b"spine" => {
                        if let Some(toc) = attr_value(&e, b"toc") {
                            ncx_id = Some(toc);
                        }
                    }
                    b"meta" => {
                        if attr_value(&e, b"name").as_deref() == Some("cover")
                            && let Some(content) = attr_value(&e, b"content")
                        {
                            meta_cover_id = Some(content);
                        }
                    }
                    b"item" => record_item(
                        &e,
                        &mut manifest,
                        &mut nav_id,
                        &mut cover_image_id,
                        &mut ncx_id,
                    ),
                    b"itemref" => {
                        if let Some(idref) = attr_value(&e, b"idref") {
                            spine.push(idref);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => match local_name(e.name().as_ref()) {
                b"meta" => {
                    if attr_value(&e, b"name").as_deref() == Some("cover")
                        && let Some(content) = attr_value(&e, b"content")
                    {
                        meta_cover_id = Some(content);
                    }
                }
                b"item" => record_item(
                    &e,
                    &mut manifest,
                    &mut nav_id,
                    &mut cover_image_id,
                    &mut ncx_id,
                ),
                b"itemref" => {
                    if let Some(idref) = attr_value(&e, b"idref") {
                        spine.push(idref);
                    }
                }
                _ => {}
            },
            Ok(Event::Text(t)) => {
                if let Some(field) = active_meta {
                    let text = decode_entities(&t.unescape().unwrap_or_default());
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        if field == "title" && title.is_none() {
                            title = Some(trimmed.to_string());
                        } else if field == "creator" && author.is_none() {
                            author = Some(trimmed.to_string());
                        }
                    }
                }
            }
            Ok(Event::End(e)) => match local_name(e.name().as_ref()) {
                b"title" | b"creator" => active_meta = None,
                _ => {}
            },
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("opf parse error: {e}"),
                ));
            }
        }
        buf.clear();
    }

    Ok(OpfData {
        title,
        author,
        manifest,
        spine,
        ncx_id,
        nav_id,
        cover_image_id,
        meta_cover_id,
    })
}

struct ParsedChapter {
    first_heading: Option<String>,
    blocks: Vec<TextBlock>,
    footnotes: HashMap<String, String>,
    id_texts: HashMap<String, String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Paragraph,
    Heading(u8),
    BlockQuote,
    ListItem,
}

#[derive(Clone, Copy)]
enum ListKind {
    Unordered,
    Ordered(usize),
}

fn parse_xhtml_chapter(
    xhtml: &str,
    entry_dir: &str,
    epub_path: Option<&Path>,
    archive: &mut ZipArchive<Cursor<&[u8]>>,
) -> ParsedChapter {
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();

    let mut blocks: Vec<TextBlock> = Vec::new();
    let mut first_heading: Option<String> = None;
    let mut footnotes: HashMap<String, String> = HashMap::new();
    let mut id_texts: HashMap<String, String> = HashMap::new();

    let mut skip_depth: usize = 0;
    let mut aside_depth: usize = 0;
    let mut current_aside_id: Option<String> = None;
    let mut current_aside_text = String::new();

    let mut pre_depth: usize = 0;
    let mut current_code_text = String::new();

    let mut style_stack: Vec<InlineStyle> = vec![InlineStyle::default()];
    let mut footnote_ref_stack: Vec<Option<String>> = vec![None];
    let mut list_stack: Vec<ListKind> = Vec::new();
    let mut pending_list_marker: Option<String> = None;

    let mut active_block: Option<BlockKind> = None;
    let mut active_block_id: Option<String> = None;
    let mut active_align = TextAlign::Left;
    let mut current_spans: Vec<InlineSpan> = Vec::new();

    let mut in_table = false;
    let mut table_headers: Vec<String> = Vec::new();
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_row_is_header = false;
    let mut in_cell = false;
    let mut cur_cell_text = String::new();

    let mut in_figcaption = false;
    let mut current_caption = String::new();
    let mut pending_image_idx: Option<usize> = None;

    let flush_block = |blocks: &mut Vec<TextBlock>,
                       first_heading: &mut Option<String>,
                       id_texts: &mut HashMap<String, String>,
                       active_block: &mut Option<BlockKind>,
                       active_block_id: &mut Option<String>,
                       active_align: &mut TextAlign,
                       pending_marker: &mut Option<String>,
                       spans: &mut Vec<InlineSpan>| {
        let trimmed = trim_spans(std::mem::take(spans));
        let kind = active_block.take().unwrap_or(BlockKind::Paragraph);
        let blk_id = active_block_id.take();
        let align = std::mem::take(active_align);
        if trimmed.is_empty() {
            return;
        }
        if let Some(id) = blk_id {
            let txt = plain_text_of_spans(&trimmed);
            if !txt.is_empty() {
                id_texts.insert(id, txt);
            }
        }
        match kind {
            BlockKind::Heading(level) => {
                if first_heading.is_none() {
                    *first_heading = Some(plain_text_of_spans(&trimmed));
                }
                blocks.push(TextBlock::Heading {
                    level,
                    spans: trimmed,
                });
            }
            BlockKind::BlockQuote => blocks.push(TextBlock::BlockQuote(trimmed)),
            BlockKind::ListItem => {
                let marker = pending_marker.take().unwrap_or_else(|| "•".to_string());
                blocks.push(TextBlock::ListItem {
                    marker,
                    spans: trimmed,
                });
            }
            BlockKind::Paragraph => {
                if align == TextAlign::Left {
                    blocks.push(TextBlock::Paragraph(trimmed));
                } else {
                    blocks.push(TextBlock::AlignedParagraph {
                        align,
                        spans: trimmed,
                    });
                }
            }
        }
    };

    let push_text =
        |text: &str, style: InlineStyle, fn_id: Option<&str>, spans: &mut Vec<InlineSpan>| {
            let normalized = normalize_inline_fragment(text, spans.is_empty());
            if normalized.is_empty() {
                return;
            }
            if let Some(last) = spans.last_mut()
                && last.style == style
                && last.footnote_id.as_deref() == fn_id
            {
                if last.text.ends_with(' ') && normalized.starts_with(' ') {
                    last.text.push_str(normalized.trim_start_matches(' '));
                } else {
                    last.text.push_str(&normalized);
                }
            } else {
                let mut s = normalized;
                if spans.last().is_some_and(|l| l.text.ends_with(' ')) && s.starts_with(' ') {
                    s = s.trim_start_matches(' ').to_string();
                }
                if !s.is_empty() {
                    spans.push(InlineSpan {
                        text: s,
                        style,
                        footnote_id: fn_id.map(|id| id.to_string()),
                    });
                }
            }
        };

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let tag = local_name(qname.as_ref());

                if tag == b"head" || tag == b"script" || tag == b"style" {
                    skip_depth += 1;
                    buf.clear();
                    continue;
                }
                if skip_depth > 0 {
                    buf.clear();
                    continue;
                }

                // Footnote / endnote `<aside epub:type="footnote" id="fn1">`.
                if aside_depth > 0 {
                    aside_depth += 1;
                    buf.clear();
                    continue;
                }
                if tag == b"aside" && is_footnote_element(&e) {
                    aside_depth = 1;
                    current_aside_id = attr_value(&e, b"id");
                    current_aside_text.clear();
                    buf.clear();
                    continue;
                }

                match tag {
                    b"h1" | b"h2" | b"h3" | b"h4" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        let level = tag[1] - b'0';
                        active_block = Some(BlockKind::Heading(level));
                        active_block_id = attr_value(&e, b"id");
                    }
                    b"p" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        active_block = Some(BlockKind::Paragraph);
                        active_block_id = attr_value(&e, b"id");
                        active_align = detect_text_align(&e);
                    }
                    b"table" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        in_table = true;
                        table_headers.clear();
                        table_rows.clear();
                        cur_row.clear();
                        cur_row_is_header = false;
                        in_cell = false;
                        cur_cell_text.clear();
                    }
                    b"tr" if in_table => {
                        cur_row.clear();
                        cur_row_is_header = false;
                    }
                    b"th" | b"td" if in_table => {
                        if tag == b"th" {
                            cur_row_is_header = true;
                        }
                        in_cell = true;
                        cur_cell_text.clear();
                    }
                    b"blockquote" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        active_block = Some(BlockKind::BlockQuote);
                        active_block_id = attr_value(&e, b"id");
                    }
                    b"dt" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        active_block = Some(BlockKind::Paragraph);
                        active_block_id = attr_value(&e, b"id");
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.bold = true;
                        style_stack.push(st);
                    }
                    b"dd" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        active_block = Some(BlockKind::BlockQuote);
                        active_block_id = attr_value(&e, b"id");
                    }
                    b"ul" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        list_stack.push(ListKind::Unordered);
                    }
                    b"ol" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        list_stack.push(ListKind::Ordered(1));
                    }
                    b"li" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        let marker = match list_stack.last_mut() {
                            Some(ListKind::Ordered(n)) => {
                                let m = format!("{n}.");
                                *n += 1;
                                m
                            }
                            _ => "•".to_string(),
                        };
                        pending_list_marker = Some(marker);
                        active_block = Some(BlockKind::ListItem);
                        active_block_id = attr_value(&e, b"id");
                    }
                    b"pre" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        pre_depth = 1;
                        current_code_text.clear();
                    }
                    b"div" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        active_block_id = attr_value(&e, b"id");
                    }
                    b"figcaption" => {
                        in_figcaption = true;
                        current_caption.clear();
                    }
                    b"img" | b"image" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        if let Some(img_block) = load_image_block(&e, entry_dir, epub_path, archive)
                        {
                            blocks.push(img_block);
                            pending_image_idx = Some(blocks.len() - 1);
                        }
                    }
                    b"b" | b"strong" => {
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.bold = true;
                        style_stack.push(st);
                    }
                    b"i" | b"em" | b"cite" => {
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.italic = true;
                        style_stack.push(st);
                    }
                    b"code" | b"tt" | b"kbd" if pre_depth == 0 => {
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.code = true;
                        style_stack.push(st);
                    }
                    b"u" | b"ins" => {
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.underline = true;
                        style_stack.push(st);
                    }
                    b"s" | b"del" | b"strike" => {
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.strike = true;
                        style_stack.push(st);
                    }
                    b"sup" => {
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.sup = true;
                        style_stack.push(st);
                    }
                    b"sub" => {
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.sub = true;
                        style_stack.push(st);
                    }
                    b"a" => {
                        let parent_st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        let fn_id = detect_footnote_ref(&e, parent_st.sup);
                        footnote_ref_stack.push(fn_id.clone());
                        let mut st = parent_st;
                        if fn_id.is_some() {
                            st.sup = true;
                        }
                        style_stack.push(st);
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if skip_depth > 0 || aside_depth > 0 {
                    buf.clear();
                    continue;
                }
                let qname = e.name();
                match local_name(qname.as_ref()) {
                    b"br" => {
                        if pre_depth > 0 {
                            current_code_text.push('\n');
                        } else {
                            flush_block(
                                &mut blocks,
                                &mut first_heading,
                                &mut id_texts,
                                &mut active_block,
                                &mut active_block_id,
                                &mut active_align,
                                &mut pending_list_marker,
                                &mut current_spans,
                            );
                        }
                    }
                    b"hr" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        blocks.push(TextBlock::ThematicBreak);
                    }
                    b"img" | b"image" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        if let Some(img_block) = load_image_block(&e, entry_dir, epub_path, archive)
                        {
                            blocks.push(img_block);
                            pending_image_idx = Some(blocks.len() - 1);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let tag = local_name(qname.as_ref());

                if tag == b"head" || tag == b"script" || tag == b"style" {
                    skip_depth = skip_depth.saturating_sub(1);
                    buf.clear();
                    continue;
                }
                if skip_depth > 0 {
                    buf.clear();
                    continue;
                }
                if aside_depth > 0 {
                    aside_depth -= 1;
                    if aside_depth == 0
                        && let Some(id) = current_aside_id.take()
                    {
                        let txt = normalize_whitespace_full(&current_aside_text);
                        if !txt.is_empty() {
                            footnotes.insert(id, txt);
                        }
                        current_aside_text.clear();
                    }
                    buf.clear();
                    continue;
                }

                match tag {
                    b"pre" => {
                        pre_depth = 0;
                        let code_trimmed = current_code_text.trim_matches('\n').to_string();
                        current_code_text.clear();
                        if !code_trimmed.is_empty() {
                            blocks.push(TextBlock::CodeBlock(code_trimmed));
                        }
                    }
                    b"th" | b"td" if in_table && in_cell => {
                        in_cell = false;
                        let txt = normalize_whitespace_full(&cur_cell_text);
                        cur_cell_text.clear();
                        cur_row.push(txt);
                    }
                    b"tr" if in_table => {
                        if !cur_row.is_empty() {
                            let row = std::mem::take(&mut cur_row);
                            if cur_row_is_header && table_headers.is_empty() {
                                table_headers = row;
                            } else {
                                table_rows.push(row);
                            }
                        }
                        cur_row_is_header = false;
                    }
                    b"table" if in_table => {
                        in_table = false;
                        in_cell = false;
                        cur_cell_text.clear();
                        if !cur_row.is_empty() {
                            table_rows.push(std::mem::take(&mut cur_row));
                        }
                        if !table_headers.is_empty() || !table_rows.is_empty() {
                            blocks.push(TextBlock::Table {
                                headers: std::mem::take(&mut table_headers),
                                rows: std::mem::take(&mut table_rows),
                            });
                        }
                    }
                    b"h1" | b"h2" | b"h3" | b"h4" | b"p" | b"blockquote" | b"li" | b"dd" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                    }
                    b"dt" => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                        if style_stack.len() > 1 {
                            style_stack.pop();
                        }
                    }
                    b"ul" | b"ol" => {
                        list_stack.pop();
                    }
                    b"div" if active_block.is_none() => {
                        flush_block(
                            &mut blocks,
                            &mut first_heading,
                            &mut id_texts,
                            &mut active_block,
                            &mut active_block_id,
                            &mut active_align,
                            &mut pending_list_marker,
                            &mut current_spans,
                        );
                    }
                    b"figcaption" => {
                        in_figcaption = false;
                        let cap = normalize_whitespace_full(&current_caption);
                        current_caption.clear();
                        if !cap.is_empty()
                            && let Some(idx) = pending_image_idx
                            && let Some(TextBlock::Image { caption, .. }) = blocks.get_mut(idx)
                        {
                            *caption = Some(cap);
                        }
                    }
                    b"figure" => {
                        pending_image_idx = None;
                    }
                    b"b" | b"strong" | b"i" | b"em" | b"cite" | b"u" | b"ins" | b"s" | b"del"
                    | b"strike" | b"sup" | b"sub" => {
                        if style_stack.len() > 1 {
                            style_stack.pop();
                        }
                    }
                    b"code" | b"tt" | b"kbd" if pre_depth == 0 => {
                        if style_stack.len() > 1 {
                            style_stack.pop();
                        }
                    }
                    b"a" => {
                        if style_stack.len() > 1 {
                            style_stack.pop();
                        }
                        if footnote_ref_stack.len() > 1 {
                            footnote_ref_stack.pop();
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if skip_depth == 0 => {
                let raw = std::str::from_utf8(t.as_ref()).unwrap_or("");
                let decoded = decode_entities(raw);
                if aside_depth > 0 {
                    current_aside_text.push_str(&decoded);
                } else if in_table && in_cell {
                    cur_cell_text.push_str(&decoded);
                } else if in_table {
                    // ignore whitespace outside cells
                } else if pre_depth > 0 {
                    current_code_text.push_str(&decoded);
                } else if in_figcaption {
                    current_caption.push_str(&decoded);
                } else {
                    let st = *style_stack.last().unwrap_or(&InlineStyle::default());
                    let fn_id = footnote_ref_stack.last().and_then(|o| o.as_deref());
                    push_text(&decoded, st, fn_id, &mut current_spans);
                }
            }
            Ok(Event::CData(c)) if skip_depth == 0 => {
                if let Ok(s) = std::str::from_utf8(c.as_ref()) {
                    if pre_depth > 0 {
                        current_code_text.push_str(s);
                    } else if aside_depth > 0 {
                        current_aside_text.push_str(s);
                    } else {
                        let st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        let fn_id = footnote_ref_stack.last().and_then(|o| o.as_deref());
                        push_text(s, st, fn_id, &mut current_spans);
                    }
                }
            }
            Ok(Event::Eof) => {
                flush_block(
                    &mut blocks,
                    &mut first_heading,
                    &mut id_texts,
                    &mut active_block,
                    &mut active_block_id,
                    &mut active_align,
                    &mut pending_list_marker,
                    &mut current_spans,
                );
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }

    ParsedChapter {
        first_heading,
        blocks,
        footnotes,
        id_texts,
    }
}

fn is_footnote_element(e: &BytesStart<'_>) -> bool {
    let epub_type = attr_value(e, b"type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let class = attr_value(e, b"class")
        .unwrap_or_default()
        .to_ascii_lowercase();
    epub_type.contains("footnote")
        || epub_type.contains("endnote")
        || epub_type.contains("note")
        || class.contains("footnote")
}

fn detect_footnote_ref(e: &BytesStart<'_>, inside_sup: bool) -> Option<String> {
    let href = attr_value(e, b"href")?;
    let anchor = href.split('#').nth(1)?.trim();
    if anchor.is_empty() {
        return None;
    }
    let epub_type = attr_value(e, b"type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let class = attr_value(e, b"class")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if inside_sup
        || epub_type.contains("noteref")
        || class.contains("note")
        || class.contains("footnote")
    {
        Some(anchor.to_string())
    } else {
        None
    }
}

fn load_image_block(
    e: &BytesStart<'_>,
    entry_dir: &str,
    epub_path: Option<&Path>,
    archive: &mut ZipArchive<Cursor<&[u8]>>,
) -> Option<TextBlock> {
    let src = attr_value(e, b"src").or_else(|| attr_value(e, b"href"))?;
    let lower = src.to_ascii_lowercase();
    let is_jpeg = lower.ends_with(".jpg") || lower.ends_with(".jpeg");
    let is_png = lower.ends_with(".png");
    if !is_jpeg && !is_png {
        return None;
    }
    let resolved = resolve_relative_path(entry_dir, &src);
    let source = make_image_source(epub_path, &resolved, archive)?;
    let alt = attr_value(e, b"alt").filter(|s| !s.trim().is_empty());
    Some(TextBlock::Image {
        alt,
        caption: None,
        source,
        is_jpeg,
    })
}

fn trim_spans(mut spans: Vec<InlineSpan>) -> Vec<InlineSpan> {
    while let Some(first) = spans.first_mut() {
        let trimmed = first
            .text
            .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{3000}');
        if trimmed.is_empty() {
            spans.remove(0);
        } else {
            first.text = trimmed.to_string();
            break;
        }
    }
    while let Some(last) = spans.last_mut() {
        let trimmed = last
            .text
            .trim_end_matches(|c: char| c.is_whitespace() || c == '\u{3000}');
        if trimmed.is_empty() {
            spans.pop();
        } else {
            last.text = trimmed.to_string();
            break;
        }
    }
    spans
}

fn normalize_inline_fragment(s: &str, at_block_start: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = false;
    for ch in s.chars() {
        let is_ws = ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n';
        if is_ws {
            if at_block_start && out.is_empty() {
                continue;
            }
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else if ch == '\u{3000}' && at_block_start && out.is_empty() {
            continue;
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

fn normalize_whitespace_full(s: &str) -> String {
    normalize_inline_fragment(s, true)
        .trim_end_matches(|c: char| c.is_whitespace() || c == '\u{3000}')
        .to_string()
}

fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        if let Some(semi) = after_amp.find(';') {
            let ent = &after_amp[..semi];
            if let Some(decoded) = resolve_entity(ent) {
                out.push_str(&decoded);
                rest = &after_amp[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn resolve_entity(entity: &str) -> Option<String> {
    if let Some(num) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        let code = u32::from_str_radix(num, 16).ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    if let Some(num) = entity.strip_prefix('#') {
        let code = num.parse::<u32>().ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    let s = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        "ldquo" => "“",
        "rdquo" => "”",
        "lsquo" => "‘",
        "rsquo" => "’",
        "middot" => "·",
        _ => return None,
    };
    Some(s.to_string())
}

pub(crate) fn local_name(raw: &[u8]) -> &[u8] {
    match raw.iter().rposition(|&b| b == b':') {
        Some(pos) => &raw[pos + 1..],
        None => raw,
    }
}

fn detect_text_align(e: &BytesStart<'_>) -> TextAlign {
    if let Some(align) = attr_value(e, b"align") {
        let lower = align.trim().to_ascii_lowercase();
        if lower == "center" {
            return TextAlign::Center;
        }
        if lower == "right" {
            return TextAlign::Right;
        }
    }
    if let Some(style) = attr_value(e, b"style") {
        let compact: String = style
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        if compact.contains("text-align:center") {
            return TextAlign::Center;
        }
        if compact.contains("text-align:right") {
            return TextAlign::Right;
        }
    }
    if let Some(cls) = attr_value(e, b"class") {
        for tok in cls.split_whitespace() {
            let l = tok.to_ascii_lowercase();
            if matches!(l.as_str(), "center" | "text-center" | "align-center") {
                return TextAlign::Center;
            }
            if matches!(
                l.as_str(),
                "right" | "text-right" | "align-right" | "signature"
            ) {
                return TextAlign::Right;
            }
        }
    }
    TextAlign::Left
}

fn attr_value(e: &BytesStart<'_>, target_key: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == target_key {
            return String::from_utf8(attr.value.into_owned()).ok();
        }
    }
    None
}

fn resolve_relative_path(base_dir: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or(href);
    let decoded = percent_decode(href);
    let combined = format!("{base_dir}{decoded}");
    let mut parts: Vec<&str> = Vec::new();
    for seg in combined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn count_chapter_markers(text: &str) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut count = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '第' {
            let mut j = i + 1;
            let mut saw_num = false;
            while j < chars.len()
                && (chars[j].is_ascii_digit()
                    || "零一二三四五六七八九十百千万两〇".contains(chars[j]))
            {
                saw_num = true;
                j += 1;
            }
            if saw_num && j < chars.len() && "章节回卷部篇".contains(chars[j]) {
                count += 1;
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    if count < 6 {
        let lower = text.to_ascii_lowercase();
        count = count.max(lower.matches("chapter ").count());
    }
    count
}

fn is_toc_dump_paragraph(block: &TextBlock) -> bool {
    let spans = match block {
        TextBlock::Paragraph(s) | TextBlock::AlignedParagraph { spans: s, .. } => s,
        _ => return false,
    };
    let text = plain_text_of_spans(spans);
    count_chapter_markers(&text) >= 6
}

fn extract_heading_candidate(block: &TextBlock) -> Option<String> {
    match block {
        TextBlock::Heading { level: 1, spans } => {
            let t = plain_text_of_spans(spans);
            let trimmed = t.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        TextBlock::Paragraph(spans) | TextBlock::AlignedParagraph { spans, .. } => {
            let text = plain_text_of_spans(spans);
            let trimmed = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{3000}');
            if trimmed.is_empty() || trimmed.contains('\n') || trimmed.chars().count() > 48 {
                return None;
            }
            let all_bold = spans
                .iter()
                .filter(|s| {
                    !s.text
                        .trim_matches(|c: char| c.is_whitespace() || c == '\u{3000}')
                        .is_empty()
                })
                .all(|s| s.style.bold);
            if all_bold {
                if let Some((1, cleaned)) = crate::txt::detect_heading(trimmed) {
                    return Some(cleaned);
                }
                if matches!(
                    trimmed,
                    "信息" | "简介" | "序" | "楔子" | "引子" | "尾声" | "后记" | "番外"
                ) {
                    return Some(trimmed.to_string());
                }
            }
            None
        }
        _ => None,
    }
}

/// Cross-format smart chapter & TOC reconstruction.
///
/// Cleans up calibre-converted EPUBs/FB2s whose TOC only says `Start` or jams dozens of
/// chapters into a single file using `<p><strong>第X章…</strong></p>`, removes redundant
/// plain-text `目录` dump paragraphs, promotes bold chapter titles to H1 headings, and
/// assigns 2-level volume/chapter `toc_level` hints.
pub(crate) fn reconstruct_chapters(
    chapters: Vec<Chapter>,
    toc_is_trustworthy: bool,
) -> Vec<Chapter> {
    if chapters.is_empty() {
        return chapters;
    }

    // Check whether the book has real chapters beyond any raw-text TOC dump.
    let total_candidates: usize = chapters
        .iter()
        .flat_map(|ch| ch.blocks.iter())
        .filter(|b| extract_heading_candidate(b).is_some())
        .count();
    let has_multi_heading_chapter = chapters.iter().any(|ch| {
        ch.blocks
            .iter()
            .filter(|b| extract_heading_candidate(b).is_some())
            .count()
            >= 2
    });

    // Helper to strip raw-text TOC dump paragraphs and an immediately preceding "目录" heading.
    let clean_blocks = |blocks: Vec<TextBlock>| -> Vec<TextBlock> {
        if total_candidates < 2 {
            return blocks;
        }
        let mut out: Vec<TextBlock> = Vec::with_capacity(blocks.len());
        for blk in blocks {
            if is_toc_dump_paragraph(&blk) {
                if let Some(prev) = out.last() {
                    let prev_txt = match prev {
                        TextBlock::Heading { spans, .. }
                        | TextBlock::Paragraph(spans)
                        | TextBlock::AlignedParagraph { spans, .. } => plain_text_of_spans(spans),
                        _ => String::new(),
                    };
                    if prev_txt.trim() == "目录" || prev_txt.trim().eq_ignore_ascii_case("contents")
                    {
                        out.pop();
                    }
                }
                continue;
            }
            out.push(blk);
        }
        out
    };

    let should_resplit = !toc_is_trustworthy || has_multi_heading_chapter;
    let mut rebuilt: Vec<Chapter> = if should_resplit && total_candidates >= 1 {
        let mut out = Vec::new();
        let mut cur_title: Option<String> = None;
        let mut first_block_title: Option<String> = None;
        let mut cur_blocks: Vec<TextBlock> = Vec::new();
        let mut cur_notes: HashMap<String, String> = HashMap::new();

        for ch in chapters {
            let cleaned = clean_blocks(ch.blocks);
            for (k, v) in ch.footnotes {
                cur_notes.entry(k).or_insert(v);
            }
            let fallback_ch_title = ch.title;
            for blk in cleaned {
                if let Some(new_title) = extract_heading_candidate(&blk) {
                    let has_real_content = cur_blocks
                        .iter()
                        .any(|b| !matches!(b, TextBlock::ThematicBreak));
                    if has_real_content {
                        out.push(Chapter {
                            title: cur_title
                                .take()
                                .or_else(|| first_block_title.take())
                                .unwrap_or_else(|| fallback_ch_title.clone()),
                            toc_level: 0,
                            blocks: std::mem::take(&mut cur_blocks),
                            footnotes: std::mem::take(&mut cur_notes),
                        });
                    } else {
                        cur_blocks.clear();
                        first_block_title = None;
                    }
                    cur_title = Some(new_title.clone());
                    cur_blocks.push(TextBlock::Heading {
                        level: 1,
                        spans: vec![InlineSpan::plain(new_title)],
                    });
                } else {
                    if cur_title.is_none()
                        && first_block_title.is_none()
                        && !matches!(blk, TextBlock::ThematicBreak)
                    {
                        first_block_title = Some(fallback_ch_title.clone());
                    }
                    cur_blocks.push(blk);
                }
            }
        }
        let has_real_content = cur_blocks
            .iter()
            .any(|b| !matches!(b, TextBlock::ThematicBreak));
        if has_real_content {
            out.push(Chapter {
                title: cur_title
                    .or(first_block_title)
                    .unwrap_or_else(|| "正文".to_string()),
                toc_level: 0,
                blocks: cur_blocks,
                footnotes: cur_notes,
            });
        }
        out
    } else {
        let mut out = Vec::with_capacity(chapters.len());
        for mut ch in chapters {
            ch.blocks = clean_blocks(ch.blocks);
            if ch.blocks.is_empty() {
                continue;
            }
            if let Some(title) = extract_heading_candidate(&ch.blocks[0]) {
                if matches!(
                    &ch.blocks[0],
                    TextBlock::Paragraph(_) | TextBlock::AlignedParagraph { .. }
                ) {
                    ch.blocks[0] = TextBlock::Heading {
                        level: 1,
                        spans: vec![InlineSpan::plain(&title)],
                    };
                }
                if ch.title.starts_with("第 ") && ch.title.ends_with(" 节") {
                    ch.title = title;
                }
            }
            out.push(ch);
        }
        out
    };

    if rebuilt.is_empty() {
        return rebuilt;
    }

    // Drop a stray leading divider/cover-only placeholder chapter when real chapters follow.
    if rebuilt.len() > 1 {
        let first = &rebuilt[0];
        let is_placeholder_title = first.title.eq_ignore_ascii_case("start")
            || first.title.eq_ignore_ascii_case("cover")
            || first.title.eq_ignore_ascii_case("titlepage")
            || (first.title.starts_with("第 ") && first.title.ends_with(" 节"));
        let only_cover_or_rule = first
            .blocks
            .iter()
            .all(|b| matches!(b, TextBlock::Image { .. } | TextBlock::ThematicBreak));
        if is_placeholder_title && only_cover_or_rule {
            rebuilt.remove(0);
        }
    }

    // Assign 2-level volume/chapter TOC hierarchy when volumes are present.
    let has_volume = rebuilt
        .iter()
        .any(|c| crate::txt::is_volume_heading(&c.title));
    if has_volume {
        let mut saw_vol = false;
        for ch in &mut rebuilt {
            if crate::txt::is_volume_heading(&ch.title) {
                saw_vol = true;
                ch.toc_level = 0;
            } else {
                ch.toc_level = if saw_vol { 1 } else { 0 };
            }
        }
    }

    rebuilt
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::GB18030;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn txt_utf8_splits_chapters() {
        let content =
            "序言第一段。\n\n第一章 初见\n　　山雨欲来风满楼。\n\n第二章 重逢\n月色正好。";
        let book = Book::from_txt_bytes("测试书".into(), content.as_bytes());
        assert_eq!(book.chapters.len(), 3);
        assert_eq!(book.chapters[0].title, "测试书");
        assert_eq!(book.chapters[1].title, "第一章 初见");
        assert_eq!(
            book.chapters[1].blocks,
            vec![
                TextBlock::Heading {
                    level: 1,
                    spans: vec![InlineSpan::plain("第一章 初见")],
                },
                TextBlock::Paragraph(vec![InlineSpan::plain("山雨欲来风满楼。")]),
            ]
        );
        assert_eq!(book.chapters[2].title, "第二章 重逢");
    }

    #[test]
    fn txt_gb18030_decodes_chinese() {
        let text = "第一章 烟雨\n一蓑烟雨任平生。";
        let (encoded, _, had_errors) = GB18030.encode(text);
        assert!(!had_errors);
        let book = Book::from_txt_bytes("东坡".into(), &encoded);
        assert_eq!(book.chapters.len(), 1);
        assert_eq!(book.chapters[0].title, "第一章 烟雨");
        assert_eq!(
            book.chapters[0].blocks[1],
            TextBlock::Paragraph(vec![InlineSpan::plain("一蓑烟雨任平生。")])
        );
    }

    #[test]
    fn epub_parses_rich_styles_footnotes_and_images() {
        let mut img_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut img_bytes, 4, 4);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[180u8; 16]).unwrap();
        }

        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();

            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0"?>
                <container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
                  <rootfiles>
                    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
                  </rootfiles>
                </container>"#,
            )
            .unwrap();

            zip.start_file("OEBPS/content.opf", opts).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="utf-8"?>
                <package xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
                  <metadata>
                    <dc:title>素笺富文本</dc:title>
                    <dc:creator>无名氏</dc:creator>
                  </metadata>
                  <manifest>
                    <item id="c1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
                    <item id="pic" href="images/pic.png" media-type="image/png"/>
                  </manifest>
                  <spine>
                    <itemref idref="c1"/>
                  </spine>
                </package>"#
                    .as_bytes(),
            )
            .unwrap();

            zip.start_file("OEBPS/images/pic.png", opts).unwrap();
            zip.write_all(&img_bytes).unwrap();

            zip.start_file("OEBPS/text/ch1.xhtml", opts).unwrap();
            zip.write_all(
                r##"<html xmlns:epub="http://www.idpf.org/2007/ops">
                <body>
                  <h1>第一章</h1>
                  <p>这是<b>粗体</b>和<i>斜体</i>以及<code>fn()</code><a epub:type="noteref" href="#fn1">[1]</a>。</p>
                  <blockquote>引用一段话</blockquote>
                  <ul><li>项目甲</li></ul>
                  <ol><li>步骤一</li></ol>
                  <pre><code>let x = 1;</code></pre>
                  <hr/>
                  <figure>
                    <img src="../images/pic.png" alt="示例图"/>
                    <figcaption>插图说明</figcaption>
                  </figure>
                  <aside epub:type="footnote" id="fn1">这里是注脚正文。</aside>
                </body></html>"##
                    .as_bytes(),
            )
            .unwrap();

            zip.finish().unwrap();
        }

        let book = Book::from_epub_bytes(buf.get_ref()).expect("rich epub parse should succeed");
        assert_eq!(book.title, "素笺富文本");
        assert_eq!(book.author.as_deref(), Some("无名氏"));
        let ch = &book.chapters[0];
        assert_eq!(
            ch.footnotes.get("fn1").map(String::as_str),
            Some("这里是注脚正文。")
        );
        assert!(matches!(&ch.blocks[0], TextBlock::Heading { level: 1, .. }));
        if let TextBlock::Paragraph(spans) = &ch.blocks[1] {
            assert!(spans.iter().any(|s| s.style.bold && s.text == "粗体"));
            assert!(spans.iter().any(|s| s.style.italic && s.text == "斜体"));
            assert!(spans.iter().any(|s| s.style.code && s.text == "fn()"));
            assert!(
                spans
                    .iter()
                    .any(|s| s.footnote_id.as_deref() == Some("fn1") && s.style.sup)
            );
        } else {
            panic!("expected paragraph");
        }
        assert!(matches!(&ch.blocks[2], TextBlock::BlockQuote(_)));
        assert!(matches!(&ch.blocks[3], TextBlock::ListItem { marker, .. } if marker == "•"));
        assert!(matches!(&ch.blocks[4], TextBlock::ListItem { marker, .. } if marker == "1."));
        assert!(matches!(&ch.blocks[5], TextBlock::CodeBlock(code) if code == "let x = 1;"));
        assert!(matches!(&ch.blocks[6], TextBlock::ThematicBreak));
        assert!(matches!(
            &ch.blocks[7],
            TextBlock::Image { caption: Some(cap), source: ImageSource::Embedded(data), .. } if cap == "插图说明" && !data.is_empty()
        ));
    }

    #[test]
    fn epub_ncx_toc_cover_and_lazy_image_loading() {
        let mut img_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut img_bytes, 4, 4);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[210u8; 16]).unwrap();
        }

        let dir = std::env::temp_dir().join(format!("folio_epub_lazy_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let epub_path = dir.join("sample.epub");
        {
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = SimpleFileOptions::default();

            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0"?>
                <container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
                  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
                </container>"#,
            )
            .unwrap();

            zip.start_file("OEBPS/content.opf", opts).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="utf-8"?>
                <package xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
                  <metadata>
                    <dc:title>目录与封面测试</dc:title>
                    <meta name="cover" content="cover-img"/>
                  </metadata>
                  <manifest>
                    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
                    <item id="cover-img" href="images/cover.png" media-type="image/png"/>
                    <item id="c1" href="text/c1.xhtml" media-type="application/xhtml+xml"/>
                  </manifest>
                  <spine toc="ncx"><itemref idref="c1"/></spine>
                </package>"#
                    .as_bytes(),
            )
            .unwrap();

            zip.start_file("OEBPS/toc.ncx", opts).unwrap();
            zip.write_all(
                r#"<?xml version="1.0" encoding="utf-8"?>
                <ncx xmlns="http://www.daisy.org/z3986/2005/ncx/">
                  <navMap>
                    <navPoint id="np1" playOrder="1">
                      <navLabel><text>官方目录标题</text></navLabel>
                      <content src="text/c1.xhtml"/>
                    </navPoint>
                  </navMap>
                </ncx>"#
                    .as_bytes(),
            )
            .unwrap();

            zip.start_file("OEBPS/images/cover.png", opts).unwrap();
            zip.write_all(&img_bytes).unwrap();

            zip.start_file("OEBPS/text/c1.xhtml", opts).unwrap();
            zip.write_all(
                r#"<html><body><p>正文内容</p><img src="../images/cover.png"/></body></html>"#
                    .as_bytes(),
            )
            .unwrap();

            zip.finish().unwrap();
        }

        let book = Book::from_file(&epub_path).expect("should open temp epub lazily");
        assert_eq!(book.chapters[0].title, "官方目录标题");
        let (cover_src, is_jpeg) = book.cover.expect("cover should be extracted");
        assert!(!is_jpeg);
        assert!(matches!(cover_src, ImageSource::EpubEntry { .. }));
        assert_eq!(cover_src.load_bytes().unwrap(), img_bytes);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_relative_path_normalizes_parent_and_percent() {
        assert_eq!(
            resolve_relative_path("OEBPS/opf/", "../text/my%20chapter.xhtml#p1"),
            "OEBPS/text/my chapter.xhtml"
        );
    }

    #[test]
    fn extract_book_meta_reads_epub_and_txt_headers() {
        let dir = std::env::temp_dir().join(format!(
            "folio_meta_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();

        let txt_path = dir.join("fallback.txt");
        fs::write(&txt_path, "《远行笔记》\n作者：苏迟\n\n第一章 出发\n正文。").unwrap();
        let txt_meta = extract_book_meta(&txt_path);
        assert_eq!(txt_meta.title, "远行笔记");
        assert_eq!(txt_meta.author.as_deref(), Some("苏迟"));
        assert_eq!(txt_meta.format, "TXT");

        let epub_path = dir.join("sample.epub");
        {
            use std::io::Write;
            let file = fs::File::create(&epub_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(
                br#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#,
            )
            .unwrap();
            zip.start_file("content.opf", opts).unwrap();
            zip.write_all(
                r#"<package xmlns:dc="http://purl.org/dc/elements/1.1/">
                  <metadata><dc:title>电子书测试</dc:title><dc:creator>甲乙</dc:creator></metadata>
                  <manifest><item id="c1" href="c1.xhtml"/><item id="c2" href="c2.xhtml"/></manifest>
                  <spine><itemref idref="c1"/><itemref idref="c2"/></spine>
                </package>"#
                    .as_bytes(),
            )
            .unwrap();
            zip.finish().unwrap();
        }
        let epub_meta = extract_book_meta(&epub_path);
        assert_eq!(epub_meta.title, "电子书测试");
        assert_eq!(epub_meta.author.as_deref(), Some("甲乙"));
        assert_eq!(epub_meta.chapters_hint, 2);
        assert_eq!(epub_meta.format, "EPUB");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn book_search_finds_contextual_snippets() {
        let book = Book::demo();
        let hits = book.search("Kindle", 10);
        assert!(!hits.is_empty());
        assert!(hits[0].snippet.contains("Kindle"));
        assert!(book.search("", 5).is_empty());
    }

    #[test]
    fn epub_parses_tables_and_text_alignment() {
        let xhtml = r#"<html><body>
            <p style="text-align: center">居中题记</p>
            <p class="signature">右对齐落款</p>
            <table>
                <tr><th>列一</th><th>列二</th></tr>
                <tr><td>甲</td><td>乙</td></tr>
            </table>
        </body></html>"#;

        let mut epub_buf = Vec::new();
        {
            use std::io::Write;
            let mut zip = zip::ZipWriter::new(Cursor::new(&mut epub_buf));
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(
                br#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#,
            )
            .unwrap();
            zip.start_file("content.opf", opts).unwrap();
            zip.write_all(
                r#"<package xmlns:dc="http://purl.org/dc/elements/1.1/">
                    <metadata><dc:title>表格测试</dc:title></metadata>
                    <manifest><item id="c1" href="c1.xhtml"/></manifest>
                    <spine><itemref idref="c1"/></spine>
                </package>"#
                    .as_bytes(),
            )
            .unwrap();
            zip.start_file("c1.xhtml", opts).unwrap();
            zip.write_all(xhtml.as_bytes()).unwrap();
            zip.finish().unwrap();
        }

        let book = Book::from_epub_bytes(&epub_buf).expect("epub should parse");
        let blocks = &book.chapters[0].blocks;
        assert!(matches!(
            &blocks[0],
            TextBlock::AlignedParagraph {
                align: TextAlign::Center,
                ..
            }
        ));
        assert!(matches!(
            &blocks[1],
            TextBlock::AlignedParagraph {
                align: TextAlign::Right,
                ..
            }
        ));
        assert!(matches!(
            &blocks[2],
            TextBlock::Table { headers, rows }
            if headers == &vec!["列一".to_string(), "列二".to_string()]
                && rows == &vec![vec!["甲".to_string(), "乙".to_string()]]
        ));
    }

    #[test]
    fn epub_parses_definition_lists() {
        let xhtml =
            r#"<html><body><dl><dt>素笺</dt><dd>轻盈克制的墨水屏阅读器。</dd></dl></body></html>"#;
        let mut epub_buf = Vec::new();
        {
            use std::io::Write;
            let mut zip = zip::ZipWriter::new(Cursor::new(&mut epub_buf));
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("META-INF/container.xml", opts).unwrap();
            zip.write_all(
                br#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#,
            )
            .unwrap();
            zip.start_file("content.opf", opts).unwrap();
            zip.write_all(
                r#"<package xmlns:dc="http://purl.org/dc/elements/1.1/">
                    <metadata><dc:title>定义列表</dc:title></metadata>
                    <manifest><item id="c1" href="c1.xhtml"/></manifest>
                    <spine><itemref idref="c1"/></spine>
                </package>"#
                    .as_bytes(),
            )
            .unwrap();
            zip.start_file("c1.xhtml", opts).unwrap();
            zip.write_all(xhtml.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        let book = Book::from_epub_bytes(&epub_buf).expect("epub should parse");
        let blocks = &book.chapters[0].blocks;
        assert_eq!(blocks.len(), 2);
        match &blocks[0] {
            TextBlock::Paragraph(spans) => {
                assert!(spans[0].style.bold);
                assert_eq!(spans[0].text, "素笺");
            }
            _ => panic!("expected bold paragraph for <dt>"),
        }
        assert!(matches!(&blocks[1], TextBlock::BlockQuote(_)));
    }

    #[test]
    fn detect_format_sniffs_magic_bytes_without_extension() {
        let fb2 = b"<?xml version=\"1.0\"?><FictionBook><body></body></FictionBook>";
        assert_eq!(detect_format(fb2, None), BookFormat::Fb2);
        let mut mobi = vec![0u8; 72];
        mobi[60..68].copy_from_slice(b"BOOKMOBI");
        assert_eq!(detect_format(&mobi, None), BookFormat::Mobi);
        assert_eq!(detect_format(b"hello world", None), BookFormat::Txt);
    }

    #[test]
    fn reconstruct_chapters_splits_calibre_epub_and_drops_text_toc_dump() {
        let bold = InlineStyle {
            bold: true,
            ..InlineStyle::default()
        };
        let raw = vec![Chapter {
            title: "第 2 节".to_string(),
            toc_level: 0,
            footnotes: HashMap::new(),
            blocks: vec![
                TextBlock::ThematicBreak,
                TextBlock::Paragraph(vec![InlineSpan::styled("目录", bold)]),
                TextBlock::Paragraph(vec![InlineSpan::plain(
                    "第1章 甲 第2章 乙 第3章 丙 第4章 丁 第5章 戊 第6章 己",
                )]),
                TextBlock::Paragraph(vec![InlineSpan::styled("第1章 甲", bold)]),
                TextBlock::Paragraph(vec![InlineSpan::plain("第一章正文。")]),
                TextBlock::Paragraph(vec![InlineSpan::styled("第2章 乙", bold)]),
                TextBlock::Paragraph(vec![InlineSpan::plain("第二章正文。")]),
            ],
        }];
        let rebuilt = reconstruct_chapters(raw, false);
        assert_eq!(rebuilt.len(), 2);
        assert_eq!(rebuilt[0].title, "第1章 甲");
        assert_eq!(rebuilt[1].title, "第2章 乙");
        assert!(matches!(
            &rebuilt[0].blocks[0],
            TextBlock::Heading { level: 1, .. }
        ));
    }

    #[test]
    fn cbz_archive_naturally_sorts_pages_and_loads_lazily() {
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 4, 4);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(&[200u8; 16])
                .unwrap();
        }
        let dir = std::env::temp_dir().join(format!("folio_cbz_test_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let cbz_path = dir.join("comic.cbz");
        {
            let file = fs::File::create(&cbz_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = SimpleFileOptions::default();
            for name in ["p10.png", "p2.png", "p1.png", "__MACOSX/._p1.png"] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(&png_bytes).unwrap();
            }
            zip.finish().unwrap();
        }

        let meta = extract_book_meta(&cbz_path);
        assert_eq!(meta.format, "CBZ");
        assert_eq!(meta.chapters_hint, 3);
        let book = Book::from_file(&cbz_path).unwrap();
        assert_eq!(book.chapters.len(), 3);
        assert!(book.cover.is_some());
        let order: Vec<&str> = book
            .chapters
            .iter()
            .map(|ch| match &ch.blocks[0] {
                TextBlock::Image {
                    source: ImageSource::CbzPage { entry_path, .. },
                    ..
                } => entry_path.as_str(),
                _ => panic!("expected lazy CbzPage"),
            })
            .collect();
        assert_eq!(order, ["p1.png", "p2.png", "p10.png"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
