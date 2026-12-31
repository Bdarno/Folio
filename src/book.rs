//! Book model and pure-Rust parsers for TXT (UTF-8 / UTF-16 / GB18030), FB2 / FB2.zip,
//! PDF, DRM-free MOBI / AZW3 (KF8), and rich EPUB (bold/italic/code/underline/strike/sup/sub,
//! H1-H4, blockquotes, lists, code blocks, thematic breaks, footnotes, and illustrations).

use std::collections::HashMap;
use std::fs;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

/// Lazy-loadable image source so illustrated EPUBs stay well within Kindle Voyage's 512 MB RAM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub title: String,
    pub author: Option<String>,
    pub chapters: Vec<Chapter>,
    /// Cross-file footnotes collected across the whole book (keyed by anchor id).
    pub footnotes: HashMap<String, String>,
    /// Optional book cover `(source, is_jpeg)`.
    pub cover: Option<(ImageSource, bool)>,
}

impl Book {
    pub fn has_toc_hierarchy(&self) -> bool {
        (0..self.chapters.len()).any(|i| self.toc_child_count(i) > 0)
    }

    pub fn toc_parent_of(&self, ch_idx: usize) -> Option<usize> {
        let cur_level = self.chapters.get(ch_idx)?.toc_level;
        if cur_level == 0 {
            return None;
        }
        (0..ch_idx)
            .rev()
            .find(|&i| self.chapters[i].toc_level < cur_level)
    }

    pub fn toc_root_of(&self, ch_idx: usize) -> Option<usize> {
        let cur_level = self.chapters.get(ch_idx)?.toc_level;
        if cur_level == 0 {
            return None;
        }
        (0..ch_idx).rev().find(|&i| self.chapters[i].toc_level == 0)
    }

    pub fn toc_child_count(&self, ch_idx: usize) -> usize {
        let Some(cur_level) = self.chapters.get(ch_idx).map(|c| c.toc_level) else {
            return 0;
        };
        self.chapters[ch_idx + 1..]
            .iter()
            .take_while(|c| c.toc_level > cur_level)
            .count()
    }

    pub fn toc_section_indices(&self) -> Vec<usize> {
        (0..self.chapters.len())
            .filter(|&i| self.toc_child_count(i) > 0)
            .collect()
    }

    pub fn toc_section_contains(&self, section_idx: usize, ch_idx: usize) -> bool {
        let count = self.toc_child_count(section_idx);
        ch_idx >= section_idx && ch_idx <= section_idx + count
    }

    pub fn toc_has_auxiliary_rows(&self) -> bool {
        (0..self.chapters.len()).any(|i| {
            self.toc_child_count(i) == 0 && is_auxiliary_matter_title(&self.chapters[i].title)
        })
    }

    pub fn display_chapter_title(&self, ch_idx: usize) -> String {
        let Some(ch) = self.chapters.get(ch_idx) else {
            return String::new();
        };
        let ch_title = ch.title.trim();
        let mut parts: Vec<&str> = Vec::new();
        if let Some(root_idx) = self.toc_root_of(ch_idx) {
            let root_title = self.chapters[root_idx].title.trim();
            if !root_title.is_empty() && !ch_title.starts_with(root_title) {
                parts.push(root_title);
            }
            if let Some(parent_idx) = self.toc_parent_of(ch_idx)
                && parent_idx != root_idx
            {
                let parent_title = self.chapters[parent_idx].title.trim();
                if !parent_title.is_empty()
                    && !parts.contains(&parent_title)
                    && !ch_title.starts_with(parent_title)
                {
                    parts.push(parent_title);
                }
            }
        }
        if parts.is_empty() {
            ch.title.clone()
        } else {
            parts.push(ch_title);
            parts.join(" · ")
        }
    }

    /// Extract smart search keyword chips from chapter titles and recurring body terms.
    pub fn extract_search_keywords(&self, max_terms: usize) -> Vec<String> {
        if max_terms == 0 {
            return Vec::new();
        }
        let mut out: Vec<String> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut push_term = |raw: &str, out: &mut Vec<String>| {
            let t = raw.trim().trim_matches(|c: char| {
                matches!(
                    c,
                    '·' | '：' | ':' | '、' | '，' | '。' | '《' | '》' | '"' | '\'' | '“' | '”'
                )
            });
            let chars = t.chars().count();
            if !(2..=8).contains(&chars) {
                return;
            }
            if is_auxiliary_matter_title(t) || is_bare_or_generic_title(t) {
                return;
            }
            let key = t.to_ascii_lowercase();
            if seen.insert(key) && out.len() < max_terms {
                out.push(t.to_string());
            }
        };

        // Prefer meaningful book/section/chapter titles first.
        for ch in &self.chapters {
            if out.len() > max_terms / 2 {
                break;
            }
            if ch.toc_level == 0 {
                push_term(&ch.title, &mut out);
            }
        }

        // Mine recurring CJK 2-3 char phrases/names AND Latin technical terms.
        let mut cjk_2: HashMap<String, usize> = HashMap::new();
        let mut cjk_3: HashMap<String, usize> = HashMap::new();
        let mut freq: HashMap<String, usize> = HashMap::new();
        let step = (self.chapters.len() / 24).max(1);
        let is_cjk_stop = |c: char| -> bool {
            matches!(
                c,
                '的' | '了'
                    | '在'
                    | '是'
                    | '我'
                    | '你'
                    | '他'
                    | '她'
                    | '它'
                    | '们'
                    | '这'
                    | '那'
                    | '有'
                    | '和'
                    | '与'
                    | '着'
                    | '过'
                    | '也'
                    | '就'
                    | '都'
                    | '而'
                    | '及'
                    | '对'
                    | '从'
                    | '向'
                    | '被'
                    | '把'
                    | '给'
                    | '让'
                    | '于'
                    | '为'
                    | '但'
                    | '又'
                    | '很'
                    | '说'
                    | '去'
                    | '来'
                    | '上'
                    | '下'
                    | '中'
                    | '里'
                    | '后'
                    | '前'
                    | '不'
                    | '没'
                    | '会'
                    | '要'
                    | '能'
                    | '只'
                    | '还'
                    | '再'
                    | '已'
                    | '因'
                    | '以'
                    | '之'
                    | '其'
                    | '个'
                    | '一'
                    | '两'
                    | '三'
                    | '多'
                    | '少'
                    | '大'
                    | '小'
                    | '好'
                    | '可'
                    | '如'
            )
        };
        let is_cjk_ideograph = |c: char| ('\u{4E00}'..='\u{9FFF}').contains(&c) && !is_cjk_stop(c);

        for ch in self.chapters.iter().step_by(step) {
            for blk in ch.blocks.iter().take(8) {
                let Some(text) = blk.plain_text() else {
                    continue;
                };
                let chars: Vec<char> = text.chars().take(240).collect();
                for win in chars.windows(2) {
                    if is_cjk_ideograph(win[0]) && is_cjk_ideograph(win[1]) {
                        let s: String = win.iter().collect();
                        *cjk_2.entry(s).or_default() += 1;
                    }
                }
                for win in chars.windows(3) {
                    if is_cjk_ideograph(win[0])
                        && is_cjk_ideograph(win[1])
                        && is_cjk_ideograph(win[2])
                    {
                        let s: String = win.iter().collect();
                        *cjk_3.entry(s).or_default() += 1;
                    }
                }
                for token in text.split(|c: char| !c.is_ascii_alphanumeric()) {
                    if token.len() >= 4
                        && token.len() <= 14
                        && token
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic())
                    {
                        let lower = token.to_ascii_lowercase();
                        if matches!(
                            lower.as_str(),
                            "that"
                                | "this"
                                | "with"
                                | "from"
                                | "have"
                                | "will"
                                | "were"
                                | "been"
                                | "they"
                                | "them"
                                | "their"
                                | "there"
                                | "which"
                                | "when"
                                | "what"
                                | "about"
                                | "would"
                                | "could"
                                | "should"
                                | "into"
                                | "also"
                                | "than"
                                | "then"
                                | "more"
                        ) {
                            continue;
                        }
                        *freq.entry(token.to_string()).or_default() += 1;
                    }
                }
            }
        }
        if self.extract_figures_and_tables(2).len() >= 2 {
            out.insert(0, "图表".to_string());
        }
        let mut ranked_cjk3: Vec<(String, usize)> =
            cjk_3.into_iter().filter(|(_, n)| *n >= 3).collect();
        ranked_cjk3.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let top_cjk3: Vec<String> = ranked_cjk3.iter().take(4).map(|(t, _)| t.clone()).collect();
        for (term, _) in ranked_cjk3 {
            if out.len() >= max_terms {
                break;
            }
            push_term(&term, &mut out);
        }
        let mut ranked_cjk2: Vec<(String, usize)> = cjk_2
            .into_iter()
            .filter(|(t, n)| *n >= 3 && !top_cjk3.iter().any(|p| p.contains(t.as_str())))
            .collect();
        ranked_cjk2.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (term, _) in ranked_cjk2 {
            if out.len() >= max_terms {
                break;
            }
            push_term(&term, &mut out);
        }
        let mut ranked: Vec<(String, usize)> = freq.into_iter().filter(|(_, n)| *n >= 2).collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (term, _) in ranked {
            if out.len() >= max_terms {
                break;
            }
            push_term(&term, &mut out);
        }

        // Fill remaining slots with short distinctive chapter titles.
        for ch in &self.chapters {
            if out.len() >= max_terms {
                break;
            }
            let cleaned = ch
                .title
                .split([' ', '　', '·', ':'])
                .next_back()
                .unwrap_or(&ch.title);
            push_term(cleaned, &mut out);
        }
        out
    }

    /// Secondary preview subtitle for TOC rows so bare/numeric chapters (e.g. `一`, `二`, `1`,
    /// `第 5 节`) and generic volume wrappers (e.g. `第一辑`, `上卷`) stay recognizable at a glance.
    pub fn toc_row_subtitle(&self, ch_idx: usize) -> Option<String> {
        let ch = self.chapters.get(ch_idx)?;
        let child_count = self.toc_child_count(ch_idx);
        if child_count > 0 {
            if !is_generic_section_title(&ch.title) && !is_bare_or_generic_title(&ch.title) {
                return None;
            }
            let mut names: Vec<&str> = Vec::new();
            for child in &self.chapters[ch_idx + 1..ch_idx + 1 + child_count] {
                let t = child.title.trim();
                if is_any_frontmatter_title(t) || is_bare_or_generic_title(t) {
                    continue;
                }
                names.push(t);
                if names.len() >= 3 {
                    break;
                }
            }
            if names.is_empty() {
                return None;
            }
            return Some(format!("含：{}", names.join(" · ")));
        }

        if !is_bare_or_generic_title(&ch.title) {
            return None;
        }
        let ch_title_norm = normalize_whitespace_full(&ch.title);

        // Prefer a descriptive heading inside the chapter body before falling back to prose.
        for blk in ch.blocks.iter().take(4) {
            if let TextBlock::Heading { spans, .. } = blk {
                let t = normalize_whitespace_full(&plain_text_of_spans(spans));
                if !t.is_empty()
                    && t != ch_title_norm
                    && !is_bare_or_generic_title(&t)
                    && !is_any_frontmatter_title(&t)
                {
                    return Some(t);
                }
            }
        }

        for blk in &ch.blocks {
            let txt = match blk {
                TextBlock::Paragraph(spans)
                | TextBlock::AlignedParagraph { spans, .. }
                | TextBlock::BlockQuote(spans) => {
                    normalize_whitespace_full(&plain_text_of_spans(spans))
                }
                _ => continue,
            };
            if txt.is_empty()
                || txt == ch_title_norm
                || txt.chars().count() < 4
                || is_any_frontmatter_title(&txt)
            {
                continue;
            }
            let snippet: String = txt.chars().take(44).collect();
            return Some(snippet);
        }

        // Pure divider chapter (e.g. `第四章`, `第六章`, `上部` with only a heading inside):
        // peek at the immediately following sibling chapters in the same section.
        let mut names: Vec<&str> = Vec::new();
        for sib in self.chapters.iter().skip(ch_idx + 1).take(4) {
            if sib.toc_level == 0 && ch.toc_level > 0 {
                break;
            }
            let t = sib.title.trim();
            if is_any_frontmatter_title(t) || is_bare_or_generic_title(t) {
                continue;
            }
            names.push(t);
            if names.len() >= 3 {
                break;
            }
        }
        if !names.is_empty() {
            return Some(format!("含：{}", names.join(" · ")));
        }

        // If followed purely by bare numeric chapters (e.g. `第六章` -> `1`, `2`, `3`),
        // report the count and preview the first non-empty prose opening.
        let mut bare_count = 0usize;
        let mut first_snippet: Option<String> = None;
        for sib in self.chapters.iter().skip(ch_idx + 1) {
            if sib.toc_level == 0 && ch.toc_level > 0 {
                break;
            }
            let t = sib.title.trim();
            if is_any_frontmatter_title(t) {
                continue;
            }
            if is_bare_or_generic_title(t) {
                // Stop counting if we hit another named section divider like `第七章`
                // after already counting bare children.
                if bare_count > 0 && is_generic_section_title(t) {
                    break;
                }
                if first_snippet.is_none() {
                    let sib_norm = normalize_whitespace_full(t);
                    for blk in &sib.blocks {
                        let txt = match blk {
                            TextBlock::Paragraph(spans)
                            | TextBlock::AlignedParagraph { spans, .. }
                            | TextBlock::BlockQuote(spans) => {
                                normalize_whitespace_full(&plain_text_of_spans(spans))
                            }
                            _ => continue,
                        };
                        if !txt.is_empty()
                            && txt != sib_norm
                            && txt.chars().count() >= 4
                            && !is_any_frontmatter_title(&txt)
                        {
                            first_snippet = Some(txt.chars().take(36).collect());
                            break;
                        }
                    }
                }
                bare_count += 1;
            } else {
                break;
            }
        }
        if bare_count >= 1 {
            return match first_snippet {
                Some(snip) => Some(format!("含 {bare_count} 节 · {snip}")),
                None => Some(format!("含 {bare_count} 节")),
            };
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TocItem {
    path: String,
    fragment: Option<String>,
    title: String,
    level: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub toc_level: u8,
    pub blocks: Vec<TextBlock>,
    /// Chapter-local footnotes keyed by anchor id.
    pub footnotes: HashMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub underline: bool,
    pub strike: bool,
    pub sup: bool,
    pub sub: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    Markdown,
    Html,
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
    if prefix.contains("<!doctype html") || prefix.contains("<html") {
        return BookFormat::Html;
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
        if lower.ends_with(".md") || lower.ends_with(".markdown") {
            return BookFormat::Markdown;
        }
        if lower.ends_with(".html") || lower.ends_with(".htm") {
            return BookFormat::Html;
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

    /// Extract academic figure & table entries (`Fig.`, `Figure`, `Table`, `图`, `表`, image captions).
    pub fn extract_figures_and_tables(&self, max_items: usize) -> Vec<SearchHit> {
        if max_items == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        'outer: for (ch_idx, chapter) in self.chapters.iter().enumerate() {
            for (blk_idx, block) in chapter.blocks.iter().enumerate() {
                let snippet = match block {
                    TextBlock::Image {
                        caption: Some(c), ..
                    } if !c.trim().is_empty() => c.trim().chars().take(52).collect::<String>(),
                    TextBlock::Image { alt: Some(a), .. } if !a.trim().is_empty() => {
                        a.trim().chars().take(52).collect::<String>()
                    }
                    TextBlock::Table { headers, .. } if !headers.is_empty() => {
                        format!("表格：{}", headers.join(" | "))
                            .chars()
                            .take(52)
                            .collect()
                    }
                    _ => {
                        let Some(text) = block.plain_text() else {
                            continue;
                        };
                        let t = text.trim();
                        let lower = t.to_ascii_lowercase();
                        let is_cap = lower.starts_with("fig.")
                            || lower.starts_with("fig ")
                            || lower.starts_with("figure ")
                            || lower.starts_with("table ")
                            || t.starts_with("图 ")
                            || t.starts_with("图1")
                            || t.starts_with("图2")
                            || t.starts_with("图3")
                            || t.starts_with("图4")
                            || t.starts_with("图5")
                            || t.starts_with("表 ")
                            || t.starts_with("表1")
                            || t.starts_with("表2")
                            || t.starts_with("表3")
                            || t.starts_with("表4")
                            || t.starts_with("表5");
                        if !is_cap {
                            continue;
                        }
                        t.chars().take(52).collect()
                    }
                };
                out.push(SearchHit {
                    chapter_index: ch_idx,
                    chapter_title: self.display_chapter_title(ch_idx),
                    block_index: blk_idx,
                    snippet,
                });
                if out.len() >= max_items {
                    break 'outer;
                }
            }
        }
        out
    }

    /// Open a book using a gzipped JSON index cache for large files (`>= 512 KiB`)
    /// so repeat opens of big anthologies (e.g. 11 MB MOBI) return nearly instantaneously.
    pub fn from_file_cached(path: &Path, cache_dir: &Path) -> io::Result<Self> {
        const CACHE_SCHEMA: u64 = 1;
        const MIN_CACHE_BYTES: u64 = 512 * 1024;
        const MAX_CACHE_FILES: usize = 8;

        let Ok(meta) = fs::metadata(path) else {
            return Self::from_file(path);
        };
        let len = meta.len();
        if len < MIN_CACHE_BYTES {
            return Self::from_file(path);
        }
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let key = fnv1a_cache_key(CACHE_SCHEMA, &path.to_string_lossy(), len, mtime_secs);
        let cache_path = cache_dir.join(format!("{key:016x}.json.gz"));

        if let Ok(file) = fs::File::open(&cache_path) {
            let dec = flate2::read::GzDecoder::new(file);
            if let Ok(book) = serde_json::from_reader::<_, Self>(dec)
                && !book.chapters.is_empty()
            {
                return Ok(book);
            }
        }

        let book = Self::from_file(path)?;
        if book.estimated_embedded_bytes() <= MIN_CACHE_BYTES
            && fs::create_dir_all(cache_dir).is_ok()
        {
            let tmp_path = cache_path.with_extension("gz.tmp");
            if let Ok(file) = fs::File::create(&tmp_path) {
                let mut enc = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
                let ok = serde_json::to_writer(&mut enc, &book).is_ok() && enc.finish().is_ok();
                if ok {
                    let _ = fs::rename(&tmp_path, &cache_path);
                    prune_book_cache(cache_dir, MAX_CACHE_FILES);
                } else {
                    let _ = fs::remove_file(&tmp_path);
                }
            }
        }
        Ok(book)
    }

    fn estimated_embedded_bytes(&self) -> u64 {
        let mut total = 0u64;
        if let Some((ImageSource::Embedded(b), _)) = &self.cover {
            total = total.saturating_add(b.len() as u64);
        }
        for ch in &self.chapters {
            for blk in &ch.blocks {
                if let TextBlock::Image {
                    source: ImageSource::Embedded(b),
                    ..
                } = blk
                {
                    total = total.saturating_add(b.len() as u64);
                }
            }
        }
        total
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
            BookFormat::Markdown => Ok(Self::from_markdown_bytes(fallback_title, &bytes)),
            BookFormat::Html => Ok(Self::from_html_bytes(fallback_title, &bytes)),
            BookFormat::Txt => Ok(Self::from_txt_bytes(fallback_title, &bytes)),
        }
    }

    pub fn from_html_bytes(fallback_title: String, bytes: &[u8]) -> Self {
        let html = String::from_utf8_lossy(bytes).into_owned();
        let (parsed_title, raw_chapters, trustworthy) = crate::mobi::parse_standalone_html(&html);
        let chapters = reconstruct_chapters(raw_chapters, trustworthy);
        let chapters = if chapters.is_empty() {
            vec![Chapter {
                title: fallback_title.clone(),
                toc_level: 0,
                blocks: vec![TextBlock::Paragraph(vec![InlineSpan::plain("（空文档）")])],
                footnotes: HashMap::new(),
            }]
        } else {
            chapters
        };
        Self {
            title: parsed_title.unwrap_or(fallback_title),
            author: None,
            chapters,
            footnotes: HashMap::new(),
            cover: None,
        }
    }

    pub fn from_markdown_bytes(fallback_title: String, bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut chapters: Vec<Chapter> = Vec::new();
        let mut cur_title: Option<String> = None;
        let mut cur_level: u8 = 0;
        let mut cur_blocks: Vec<TextBlock> = Vec::new();
        let mut in_code = false;
        let mut code_buf: Vec<String> = Vec::new();
        let mut table_headers: Vec<String> = Vec::new();
        let mut table_rows: Vec<Vec<String>> = Vec::new();
        let mut doc_title: Option<String> = None;

        let flush_table = |blocks: &mut Vec<TextBlock>,
                           headers: &mut Vec<String>,
                           rows: &mut Vec<Vec<String>>| {
            if !headers.is_empty() || !rows.is_empty() {
                blocks.push(TextBlock::Table {
                    headers: std::mem::take(headers),
                    rows: std::mem::take(rows),
                });
            }
        };
        let flush_chapter = |chapters: &mut Vec<Chapter>,
                             cur_title: &mut Option<String>,
                             cur_level: u8,
                             cur_blocks: &mut Vec<TextBlock>,
                             fallback: &str| {
            if !cur_blocks.is_empty() || cur_title.is_some() {
                chapters.push(Chapter {
                    title: cur_title.take().unwrap_or_else(|| fallback.to_string()),
                    toc_level: cur_level,
                    blocks: std::mem::take(cur_blocks),
                    footnotes: HashMap::new(),
                });
            }
        };

        for raw_line in text.lines() {
            let line = raw_line.trim_end_matches('\r');
            let trimmed = line.trim();
            if trimmed.starts_with("```") {
                flush_table(&mut cur_blocks, &mut table_headers, &mut table_rows);
                if in_code {
                    cur_blocks.push(TextBlock::CodeBlock(code_buf.join("\n")));
                    code_buf.clear();
                    in_code = false;
                } else {
                    in_code = true;
                }
                continue;
            }
            if in_code {
                code_buf.push(line.to_string());
                continue;
            }
            if trimmed.is_empty() {
                flush_table(&mut cur_blocks, &mut table_headers, &mut table_rows);
                continue;
            }
            // Markdown pipe table.
            if trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.len() >= 3 {
                let cells: Vec<String> = trimmed[1..trimmed.len() - 1]
                    .split('|')
                    .map(|c| c.trim().to_string())
                    .collect();
                let is_sep = cells.iter().all(|c| {
                    !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' ')
                });
                if is_sep {
                    continue;
                }
                if table_headers.is_empty() && table_rows.is_empty() {
                    table_headers = cells;
                } else {
                    table_rows.push(cells);
                }
                continue;
            }
            flush_table(&mut cur_blocks, &mut table_headers, &mut table_rows);

            // ATX Headings: #, ##, ###
            if let Some(rest) = trimmed.strip_prefix("### ") {
                let h = rest.trim().to_string();
                flush_chapter(
                    &mut chapters,
                    &mut cur_title,
                    cur_level,
                    &mut cur_blocks,
                    &fallback_title,
                );
                cur_title = Some(h.clone());
                cur_level = 2;
                cur_blocks.push(TextBlock::Heading {
                    level: 3,
                    spans: parse_md_inline(&h),
                });
            } else if let Some(rest) = trimmed.strip_prefix("## ") {
                let h = rest.trim().to_string();
                flush_chapter(
                    &mut chapters,
                    &mut cur_title,
                    cur_level,
                    &mut cur_blocks,
                    &fallback_title,
                );
                cur_title = Some(h.clone());
                cur_level = 1;
                cur_blocks.push(TextBlock::Heading {
                    level: 2,
                    spans: parse_md_inline(&h),
                });
            } else if let Some(rest) = trimmed.strip_prefix("# ") {
                let h = rest.trim().to_string();
                if doc_title.is_none() {
                    doc_title = Some(h.clone());
                }
                flush_chapter(
                    &mut chapters,
                    &mut cur_title,
                    cur_level,
                    &mut cur_blocks,
                    &fallback_title,
                );
                cur_title = Some(h.clone());
                cur_level = 0;
                cur_blocks.push(TextBlock::Heading {
                    level: 1,
                    spans: parse_md_inline(&h),
                });
            } else if trimmed == "---" || trimmed == "***" || trimmed == "___" {
                cur_blocks.push(TextBlock::ThematicBreak);
            } else if let Some(q) = trimmed.strip_prefix("> ") {
                cur_blocks.push(TextBlock::BlockQuote(parse_md_inline(q)));
            } else if let Some(item) = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
            {
                cur_blocks.push(TextBlock::ListItem {
                    marker: "•".to_string(),
                    spans: parse_md_inline(item),
                });
            } else if let Some((num, item)) = trimmed.split_once(". ")
                && !num.is_empty()
                && num.chars().all(|c| c.is_ascii_digit())
            {
                cur_blocks.push(TextBlock::ListItem {
                    marker: format!("{num}."),
                    spans: parse_md_inline(item),
                });
            } else {
                cur_blocks.push(TextBlock::Paragraph(parse_md_inline(trimmed)));
            }
        }
        flush_table(&mut cur_blocks, &mut table_headers, &mut table_rows);
        if in_code && !code_buf.is_empty() {
            cur_blocks.push(TextBlock::CodeBlock(code_buf.join("\n")));
        }
        flush_chapter(
            &mut chapters,
            &mut cur_title,
            cur_level,
            &mut cur_blocks,
            &fallback_title,
        );
        if chapters.is_empty() {
            chapters.push(Chapter {
                title: fallback_title.clone(),
                toc_level: 0,
                blocks: vec![TextBlock::Paragraph(vec![InlineSpan::plain("（空文档）")])],
                footnotes: HashMap::new(),
            });
        }
        Self {
            title: doc_title.unwrap_or(fallback_title),
            author: None,
            chapters,
            footnotes: HashMap::new(),
            cover: None,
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

        let folders: std::collections::HashSet<&str> = entries
            .iter()
            .filter_map(|e| e.rsplit_once('/').map(|(d, _)| d))
            .filter(|d| !d.is_empty())
            .collect();
        let has_volume_folders = folders.len() >= 2;
        let mut last_folder: Option<String> = None;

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
            let (title, toc_level) = if has_volume_folders {
                let folder = entry_path
                    .rsplit_once('/')
                    .map(|(d, _)| d.rsplit('/').next().unwrap_or(d))
                    .unwrap_or("")
                    .to_string();
                if !folder.is_empty() && last_folder.as_deref() != Some(folder.as_str()) {
                    last_folder = Some(folder.clone());
                    (folder, 0)
                } else {
                    (
                        format!("第 {} 页", idx + 1),
                        if folder.is_empty() { 0 } else { 1 },
                    )
                }
            } else {
                (format!("第 {} 页", idx + 1), 0)
            };
            chapters.push(Chapter {
                title,
                toc_level,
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

        // Parse official TOC from EPUB 3 `nav.xhtml` or EPUB 2 `toc.ncx` preserving order,
        // `#fragment` anchors, and nesting levels.
        let mut toc_items: Vec<TocItem> = Vec::new();
        if let Some(nav_id) = &opf.nav_id
            && let Some(href) = opf.manifest.get(nav_id)
        {
            let nav_path = resolve_relative_path(opf_dir, href);
            let nav_dir = dir_of(&nav_path);
            if let Ok(nav_xml) = read_zip_text(&mut archive, &nav_path) {
                toc_items = parse_nav_toc(&nav_xml, nav_dir);
            }
        }
        if toc_items.is_empty()
            && let Some(ncx_id) = &opf.ncx_id
            && let Some(href) = opf.manifest.get(ncx_id)
        {
            let ncx_path = resolve_relative_path(opf_dir, href);
            let ncx_dir = dir_of(&ncx_path);
            if let Ok(ncx_xml) = read_zip_text(&mut archive, &ncx_path) {
                toc_items = parse_ncx_toc(&ncx_xml, ncx_dir);
            }
        }
        let toc_has_nesting = toc_items.iter().any(|e| e.level > 0);
        let mut toc_by_path: HashMap<String, Vec<&TocItem>> = HashMap::new();
        for item in &toc_items {
            toc_by_path.entry(item.path.clone()).or_default().push(item);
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

        let book_title_norm = opf
            .title
            .as_deref()
            .map(normalize_whitespace_full)
            .unwrap_or_default();
        let mut chapters = Vec::new();
        let mut book_footnotes: HashMap<String, String> = HashMap::new();
        let mut entered_root_section = false;
        let mut toc_matched_count = 0usize;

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
            let mut ch_notes = parsed.footnotes;
            for (k, v) in parsed.id_texts {
                ch_notes.entry(k).or_insert(v);
            }

            if let Some(items) = toc_by_path.get(&entry_path)
                && items.len() >= 2
            {
                let mut resolved: Vec<(&TocItem, usize)> = Vec::new();
                for (ii, item) in items.iter().enumerate() {
                    let pos = match item.fragment.as_deref() {
                        Some(frag) => parsed.anchor_positions.get(frag).copied(),
                        None if ii == 0 => Some(0),
                        None => None,
                    };
                    if let Some(p) = pos {
                        resolved.push((item, p.min(parsed.blocks.len())));
                    }
                }
                if resolved.len() >= 2 {
                    resolved.sort_by_key(|&(_, p)| p);
                    let mut emitted_any = false;
                    for (ri, &(item, start_pos)) in resolved.iter().enumerate() {
                        let end_pos = resolved
                            .get(ri + 1)
                            .map(|&(_, next_p)| next_p)
                            .unwrap_or(parsed.blocks.len());
                        if item.level == 0 {
                            entered_root_section = true;
                        }
                        if ri == 0 && start_pos > 0 {
                            let prelude_blocks = parsed.blocks[..start_pos].to_vec();
                            if !prelude_blocks.is_empty() {
                                let fallback_title = parsed
                                    .doc_title
                                    .clone()
                                    .filter(|t| t != &book_title_norm)
                                    .or_else(|| parsed.first_heading.clone())
                                    .unwrap_or_else(|| format!("第 {} 节", idx + 1));
                                chapters.push(Chapter {
                                    title: fallback_title,
                                    toc_level: if toc_has_nesting && entered_root_section {
                                        1
                                    } else {
                                        0
                                    },
                                    blocks: prelude_blocks,
                                    footnotes: ch_notes.clone(),
                                });
                            }
                        }
                        let mut slice = if end_pos > start_pos {
                            parsed.blocks[start_pos..end_pos].to_vec()
                        } else {
                            Vec::new()
                        };
                        if slice.is_empty() {
                            // Keep a section header entry even when its anchor shares a block
                            // with its first child chapter (e.g. <div id="s1"><h1 id="c1">).
                            if ri + 1 < resolved.len() && resolved[ri + 1].0.level > item.level {
                                slice.push(TextBlock::Heading {
                                    level: 1,
                                    spans: vec![InlineSpan::plain(&item.title)],
                                });
                            } else {
                                continue;
                            }
                        }
                        chapters.push(Chapter {
                            title: item.title.clone(),
                            toc_level: item.level,
                            blocks: slice,
                            footnotes: ch_notes.clone(),
                        });
                        toc_matched_count += 1;
                        emitted_any = true;
                    }
                    if emitted_any {
                        continue;
                    }
                }
            }

            let (chapter_title, toc_level) = if let Some(items) = toc_by_path.get(&entry_path)
                && let Some(first) = items.first()
            {
                if first.level == 0 {
                    entered_root_section = true;
                }
                toc_matched_count += 1;
                (first.title.clone(), first.level)
            } else {
                let fallback_level = if toc_has_nesting && entered_root_section {
                    1
                } else {
                    0
                };
                let title = parsed
                    .first_heading
                    .or_else(|| parsed.doc_title.filter(|t| t != &book_title_norm))
                    .or_else(|| fallback_opening_title(&parsed.blocks))
                    .unwrap_or_else(|| format!("第 {} 节", idx + 1));
                (title, fallback_level)
            };
            chapters.push(Chapter {
                title: chapter_title,
                toc_level,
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

        let toc_is_trustworthy =
            !toc_items.is_empty() && (toc_matched_count * 2 >= chapters.len() || toc_has_nesting);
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

    /// Built-in sample book in the requested UI language.
    #[allow(dead_code)]
    pub fn demo_lang(lang: crate::storage::UiLang) -> Self {
        match lang {
            crate::storage::UiLang::Zh => Self::demo(),
            crate::storage::UiLang::En => Self {
                title: "Folio · Sample Book".to_string(),
                author: Some("Folio Typesetting Demo".to_string()),
                cover: None,
                footnotes: HashMap::new(),
                chapters: vec![
                    Chapter {
                        title: "Chapter 1 · Paper and Light".to_string(),
                        toc_level: 0,
                        footnotes: HashMap::new(),
                        blocks: vec![
                            TextBlock::Heading {
                                level: 1,
                                spans: vec![InlineSpan::plain("Chapter 1 · Paper and Light")],
                            },
                            TextBlock::Paragraph(vec![InlineSpan::plain(
                                "The desk is quiet tonight, the lamp turned low. A good book is never about chasing page counts, but pausing where a sentence feels warm and clear on matte paper.",
                            )]),
                            TextBlock::BlockQuote(vec![InlineSpan::plain(
                                "Kindle Voyage pairs a 300 ppi flush glass panel with tactile PagePress zones and crisp DRV2667 piezo haptics.",
                            )]),
                            TextBlock::Paragraph(vec![InlineSpan::plain(
                                "Tap the center of the screen to open the quick menu. Switch between Classic, Crisp, and Large presets, adjust the frontlight slider, or toggle Eco Mode in one tap.",
                            )]),
                        ],
                    },
                    Chapter {
                        title: "Chapter 2 · Everyday Shortcuts".to_string(),
                        toc_level: 0,
                        footnotes: HashMap::new(),
                        blocks: vec![
                            TextBlock::Heading {
                                level: 1,
                                spans: vec![InlineSpan::plain("Chapter 2 · Everyday Shortcuts")],
                            },
                            TextBlock::ListItem {
                                marker: "•".to_string(),
                                spans: vec![InlineSpan::plain(
                                    "Tap the top-right corner to fold a dog-ear bookmark.",
                                )],
                            },
                            TextBlock::ListItem {
                                marker: "•".to_string(),
                                spans: vec![InlineSpan::plain(
                                    "Tap any inline figure or chart to inspect it full-screen (with 90° rotation).",
                                )],
                            },
                            TextBlock::ListItem {
                                marker: "•".to_string(),
                                spans: vec![InlineSpan::plain(
                                    "Highlighted paragraphs carry a subtle pencil bar in the left margin.",
                                )],
                            },
                            TextBlock::ListItem {
                                marker: "•".to_string(),
                                spans: vec![InlineSpan::plain(
                                    "Use System → Wi-Fi Networks to join a new router directly on device.",
                                )],
                            },
                        ],
                    },
                ],
            },
        }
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

fn parse_ncx_toc(xml: &str, base_dir: &str) -> Vec<TocItem> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut items: Vec<TocItem> = Vec::new();
    let mut nav_depth: usize = 0;
    let mut in_text = false;
    let mut label_stack: Vec<Option<String>> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"navPoint" => {
                        nav_depth += 1;
                        label_stack.push(None);
                    }
                    b"text" => in_text = true,
                    b"content" if nav_depth > 0 => {
                        if let Some(src) = attr_value(&e, b"src")
                            && let Some(label) = label_stack.last_mut().and_then(Option::take)
                        {
                            let (path, fragment) = resolve_relative_href(base_dir, &src);
                            let level = nav_depth.saturating_sub(1).min(2) as u8;
                            items.push(TocItem {
                                path,
                                fragment,
                                title: label,
                                level,
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qn = e.name();
                if local_name(qn.as_ref()) == b"content"
                    && nav_depth > 0
                    && let Some(src) = attr_value(&e, b"src")
                    && let Some(label) = label_stack.last_mut().and_then(Option::take)
                {
                    let (path, fragment) = resolve_relative_href(base_dir, &src);
                    let level = nav_depth.saturating_sub(1).min(2) as u8;
                    items.push(TocItem {
                        path,
                        fragment,
                        title: label,
                        level,
                    });
                }
            }
            Ok(Event::Text(t)) if in_text && nav_depth > 0 => {
                let raw = std::str::from_utf8(t.as_ref()).unwrap_or("");
                let label = normalize_whitespace_full(&decode_entities(raw));
                if !label.is_empty()
                    && let Some(slot) = label_stack.last_mut()
                {
                    *slot = Some(label);
                }
            }
            Ok(Event::End(e)) => {
                let qn = e.name();
                match local_name(qn.as_ref()) {
                    b"text" => in_text = false,
                    b"navPoint" => {
                        nav_depth = nav_depth.saturating_sub(1);
                        label_stack.pop();
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }
    items
}

fn parse_nav_toc(xhtml: &str, base_dir: &str) -> Vec<TocItem> {
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut items: Vec<TocItem> = Vec::new();
    let mut in_nav = false;
    let mut ol_depth: usize = 0;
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
                            ol_depth = 0;
                        }
                    }
                    b"ol" if in_nav => ol_depth += 1,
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
                                let (path, fragment) = resolve_relative_href(base_dir, &href);
                                let level = ol_depth.saturating_sub(1).min(2) as u8;
                                items.push(TocItem {
                                    path,
                                    fragment,
                                    title: label,
                                    level,
                                });
                            }
                        }
                        current_text.clear();
                    }
                    b"ol" if in_nav => ol_depth = ol_depth.saturating_sub(1),
                    b"nav" => {
                        in_nav = false;
                        ol_depth = 0;
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }
    items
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
    doc_title: Option<String>,
    anchor_positions: HashMap<String, usize>,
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
    let mut doc_title: Option<String> = None;
    let mut in_head_title = false;
    let mut head_title_buf = String::new();
    let mut anchor_positions: HashMap<String, usize> = HashMap::new();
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
                    if tag == b"title" {
                        in_head_title = true;
                        head_title_buf.clear();
                    }
                    buf.clear();
                    continue;
                }

                // Record element anchor positions for multi-story / `#fragment` TOC splitting.
                if let Some(id) = attr_value(&e, b"id").or_else(|| {
                    if tag == b"a" {
                        attr_value(&e, b"name")
                    } else {
                        None
                    }
                }) {
                    let pos = blocks.len();
                    anchor_positions.entry(id).or_insert(pos);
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
                let tag = local_name(qname.as_ref());
                if let Some(id) = attr_value(&e, b"id").or_else(|| {
                    if tag == b"a" {
                        attr_value(&e, b"name")
                    } else {
                        None
                    }
                }) {
                    let pos = blocks.len();
                    anchor_positions.entry(id).or_insert(pos);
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
                    if tag == b"title" && in_head_title {
                        in_head_title = false;
                        let cand = normalize_whitespace_full(&decode_entities(&head_title_buf));
                        if !cand.is_empty() && !is_generic_doc_title(&cand) && doc_title.is_none() {
                            doc_title = Some(cand);
                        }
                        head_title_buf.clear();
                    }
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
            Ok(Event::Text(t)) if in_head_title => {
                if let Ok(raw) = std::str::from_utf8(t.as_ref()) {
                    head_title_buf.push_str(raw);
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
        doc_title,
        anchor_positions,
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

fn resolve_relative_href(base_dir: &str, href: &str) -> (String, Option<String>) {
    let (raw_path, raw_frag) = match href.split_once('#') {
        Some((p, f)) => (p, Some(percent_decode(f)).filter(|s| !s.is_empty())),
        None => (href, None),
    };
    let decoded = percent_decode(raw_path);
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
    (parts.join("/"), raw_frag)
}

fn resolve_relative_path(base_dir: &str, href: &str) -> String {
    resolve_relative_href(base_dir, href).0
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

    let should_resplit =
        !toc_is_trustworthy && (total_candidates >= 1 || has_multi_heading_chapter);
    let mut rebuilt: Vec<Chapter> = if should_resplit && total_candidates >= 1 {
        let mut out = Vec::new();
        let mut cur_title: Option<String> = None;
        let mut cur_level: u8 = 0;
        let mut first_block_title: Option<String> = None;
        let mut cur_blocks: Vec<TextBlock> = Vec::new();
        let mut cur_notes: HashMap<String, String> = HashMap::new();

        for ch in chapters {
            let src_level = ch.toc_level;
            let mut emitted_from_src = 0usize;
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
                            toc_level: cur_level,
                            blocks: std::mem::take(&mut cur_blocks),
                            footnotes: std::mem::take(&mut cur_notes),
                        });
                    } else {
                        cur_blocks.clear();
                        first_block_title = None;
                    }
                    cur_title = Some(new_title.clone());
                    cur_level = if emitted_from_src == 0 {
                        src_level
                    } else if src_level > 0 {
                        src_level.max(1)
                    } else {
                        0
                    };
                    emitted_from_src += 1;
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
                        cur_level = src_level;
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
                toc_level: cur_level,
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

    // Preserve explicit nesting from EPUB NCX/Nav when already present.
    let has_explicit_nesting = rebuilt.iter().any(|c| c.toc_level > 0);
    if !has_explicit_nesting {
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
        } else {
            infer_anthology_hierarchy(&mut rebuilt);
        }
    }

    // Upgrade 2-level anthology trees into 3-level trees when sub-books contain
    // explicit volume/part dividers (e.g. `第一卷 造园` -> `1 桃林`, `上部` -> `一`).
    infer_sub_volume_hierarchy(&mut rebuilt);

    rebuilt
}

fn is_sub_volume_divider_title(title: &str) -> bool {
    let t = title.trim();
    if t.is_empty() || t.chars().count() > 28 {
        return false;
    }
    if matches!(
        t,
        "上部" | "中部" | "下部" | "上卷" | "中卷" | "下卷" | "上篇" | "中篇" | "下篇"
    ) {
        return true;
    }
    if crate::txt::is_volume_heading(t) {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    lower.starts_with("part ") || lower.starts_with("book ") || lower.starts_with("volume ")
}

fn infer_sub_volume_hierarchy(chapters: &mut [Chapter]) {
    if chapters.iter().any(|c| c.toc_level >= 2) || !chapters.iter().any(|c| c.toc_level == 1) {
        return;
    }
    let mut i = 0usize;
    while i < chapters.len() {
        if chapters[i].toc_level != 0 {
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut end = start;
        while end < chapters.len() && chapters[end].toc_level >= 1 {
            end += 1;
        }
        let slice = &mut chapters[start..end];
        let mut dividers: Vec<usize> = Vec::new();
        for (idx, ch) in slice.iter().enumerate() {
            if is_sub_volume_divider_title(&ch.title) {
                dividers.push(idx);
            }
        }
        let should_promote = if dividers.len() >= 2 {
            true
        } else if dividers.len() == 1 {
            slice.len().saturating_sub(dividers[0] + 1) >= 3
        } else {
            false
        };
        if should_promote {
            let mut active = false;
            for ch in slice.iter_mut() {
                if is_sub_volume_divider_title(&ch.title) {
                    active = true;
                    ch.toc_level = 1;
                } else if active && !is_auxiliary_matter_title(&ch.title) {
                    ch.toc_level = 2;
                } else {
                    if is_auxiliary_matter_title(&ch.title) {
                        active = false;
                    }
                    ch.toc_level = 1;
                }
            }
        }
        i = end;
    }
}

fn parse_md_inline(input: &str) -> Vec<InlineSpan> {
    let mut spans: Vec<InlineSpan> = Vec::new();
    let mut buf = String::new();
    let mut bold = false;
    let mut italic = false;
    let mut strike = false;
    let mut code = false;
    let bytes = input.as_bytes();
    let mut i = 0usize;

    let flush = |buf: &mut String,
                 spans: &mut Vec<InlineSpan>,
                 bold: bool,
                 italic: bool,
                 strike: bool,
                 code: bool| {
        if !buf.is_empty() {
            spans.push(InlineSpan::styled(
                std::mem::take(buf),
                InlineStyle {
                    bold,
                    italic,
                    strike,
                    code,
                    ..InlineStyle::default()
                },
            ));
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'`' {
            flush(&mut buf, &mut spans, bold, italic, strike, code);
            code = !code;
            i += 1;
            continue;
        }
        if !code && i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'*' {
            flush(&mut buf, &mut spans, bold, italic, strike, code);
            bold = !bold;
            i += 2;
            continue;
        }
        if !code && i + 1 < bytes.len() && bytes[i] == b'~' && bytes[i + 1] == b'~' {
            flush(&mut buf, &mut spans, bold, italic, strike, code);
            strike = !strike;
            i += 2;
            continue;
        }
        if !code && bytes[i] == b'*' {
            flush(&mut buf, &mut spans, bold, italic, strike, code);
            italic = !italic;
            i += 1;
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut buf, &mut spans, bold, italic, strike, code);
    spans
}

fn is_collection_global_title(title: &str) -> bool {
    let t = title.trim();
    t == "总目录" || t == "总序" || t == "合集目录" || t == "全书目录" || t == "书目"
}

fn is_strong_frontmatter_title(title: &str) -> bool {
    let t = title.trim();
    let lower = t.to_ascii_lowercase();
    matches!(
        t,
        "版权信息" | "版权页" | "目录" | "内容简介" | "图书在版编目" | "出版说明" | "作者简介"
    ) || lower == "copyright"
        || lower == "contents"
        || lower == "table of contents"
}

/// Front-matter, back-matter, and publishing boilerplate titles that should be visually
/// de-emphasized in TOC trees and excluded from sibling chapter summaries.
pub(crate) fn is_auxiliary_matter_title(title: &str) -> bool {
    let t = title.trim();
    let lower = t.to_ascii_lowercase();
    is_strong_frontmatter_title(t)
        || is_collection_global_title(t)
        || matches!(
            t,
            "封面"
                | "扉页"
                | "前折页"
                | "后折页"
                | "书名页"
                | "封底"
                | "勒口"
                | "出版信息"
                | "编者按"
                | "编辑推荐"
                | "内容提要"
                | "致谢"
                | "献辞"
                | "附录"
        )
        || matches!(
            lower.as_str(),
            "cover" | "title page" | "colophon" | "back cover" | "frontmatter" | "backmatter"
        )
}

fn is_any_frontmatter_title(title: &str) -> bool {
    let t = title.trim();
    let lower = t.to_ascii_lowercase();
    is_auxiliary_matter_title(t)
        || matches!(
            t,
            "序" | "序言" | "前言" | "引子" | "楔子" | "后记" | "尾声" | "译序"
        )
        || lower == "preface"
        || lower == "prologue"
        || lower == "epilogue"
}

fn is_generic_doc_title(title: &str) -> bool {
    let t = title.trim();
    let lower = t.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "unknown" | "index" | "cover" | "titlepage" | "untitled" | "toc" | "contents"
    ) || lower.ends_with(".xhtml")
        || lower.ends_with(".html")
        || lower.ends_with(".htm")
}

fn fallback_opening_title(blocks: &[TextBlock]) -> Option<String> {
    for blk in blocks.iter().take(3) {
        let (spans, centered) = match blk {
            TextBlock::AlignedParagraph {
                align: TextAlign::Center,
                spans,
            } => (spans, true),
            TextBlock::Paragraph(spans) => (spans, false),
            _ => continue,
        };
        let txt = normalize_whitespace_full(&plain_text_of_spans(spans));
        if txt.is_empty() || txt.chars().count() > 36 || txt.contains('。') {
            continue;
        }
        let all_bold = spans
            .iter()
            .filter(|s| !s.text.trim().is_empty())
            .all(|s| s.style.bold);
        if centered || all_bold {
            return Some(txt);
        }
    }
    None
}

fn is_generic_section_title(title: &str) -> bool {
    let t = title.trim();
    if t.is_empty() {
        return true;
    }
    crate::txt::is_volume_heading(t) && t.chars().count() <= 8
}

pub fn is_bare_or_generic_title(title: &str) -> bool {
    let t = title.trim();
    if t.is_empty() {
        return true;
    }
    if t.starts_with("第 ") && t.ends_with(" 节") {
        return true;
    }
    let stripped = t.trim_matches(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '(' | ')'
                    | '（'
                    | '）'
                    | '['
                    | ']'
                    | '【'
                    | '】'
                    | '〔'
                    | '〕'
                    | '❀'
                    | '✿'
                    | '✦'
                    | '·'
                    | '.'
                    | '、'
                    | ':'
                    | '：'
                    | '-'
                    | '—'
            )
    });
    if stripped.is_empty() {
        return true;
    }
    if stripped.len() <= 5 && stripped.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if parse_simple_cn_numeral(stripped).is_some() {
        return true;
    }
    if parse_roman_numeral(stripped).is_some() {
        return true;
    }
    if let Some(rest) = stripped.strip_prefix('第') {
        for unit in ['章', '回', '节', '篇', '幕', '辑', '卷'] {
            if let Some(body) = rest.strip_suffix(unit) {
                let b = body.trim();
                if b.bytes().all(|c| c.is_ascii_digit()) || parse_simple_cn_numeral(b).is_some() {
                    return true;
                }
            }
        }
        if let Some(body) = rest.strip_suffix("部分") {
            let b = body.trim();
            if b.bytes().all(|c| c.is_ascii_digit()) || parse_simple_cn_numeral(b).is_some() {
                return true;
            }
        }
    }
    let lower = stripped.to_ascii_lowercase();
    for prefix in ["chapter ", "section ", "part ", "ch."] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let r = rest.trim();
            if !r.is_empty()
                && (r.bytes().all(|c| c.is_ascii_digit()) || parse_roman_numeral(r).is_some())
            {
                return true;
            }
        }
    }
    false
}

fn parse_roman_numeral(s: &str) -> Option<usize> {
    match s.trim().to_ascii_uppercase().as_str() {
        "I" => Some(1),
        "II" => Some(2),
        "III" => Some(3),
        "IV" => Some(4),
        "V" => Some(5),
        "VI" => Some(6),
        "VII" => Some(7),
        "VIII" => Some(8),
        "IX" => Some(9),
        "X" => Some(10),
        "XI" => Some(11),
        "XII" => Some(12),
        "XIII" => Some(13),
        "XIV" => Some(14),
        "XV" => Some(15),
        "XVI" => Some(16),
        "XVII" => Some(17),
        "XVIII" => Some(18),
        "XIX" => Some(19),
        "XX" => Some(20),
        _ => None,
    }
}

fn parse_chapter_ordinal(title: &str) -> Option<usize> {
    let raw = title.trim();
    let t = raw.trim_matches(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '(' | ')' | '（' | '）' | '[' | ']' | '【' | '】' | '〔' | '〕' | '❀' | '✿' | '✦'
            )
    });
    if t.is_empty() {
        return None;
    }
    if t.len() <= 5 && t.bytes().all(|b| b.is_ascii_digit()) {
        return t.parse::<usize>().ok().filter(|&n| n > 0);
    }
    if let Some(n) = parse_simple_cn_numeral(t) {
        return Some(n);
    }
    if let Some(n) = parse_roman_numeral(t) {
        return Some(n);
    }
    // Leading numeral followed by punctuation/space (e.g. "一、弄堂", "1. 序", "2 归途").
    if let Some(sep_pos) = t.find(['、', '.', '．', ' ', '　', ':', '：']) {
        let head = t[..sep_pos].trim();
        if !head.is_empty() && head.len() <= 4 && head.bytes().all(|b| b.is_ascii_digit()) {
            return head.parse::<usize>().ok().filter(|&n| n > 0);
        }
        if let Some(n) = parse_simple_cn_numeral(head) {
            return Some(n);
        }
    }
    let lower = t.to_ascii_lowercase();
    for prefix in ["chapter ", "section ", "part "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                return digits.parse::<usize>().ok().filter(|&n| n > 0);
            }
            let token: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            if let Some(n) = parse_roman_numeral(&token) {
                return Some(n);
            }
        }
    }
    if let Some(rest) = t.strip_prefix('第') {
        let body: String = rest
            .chars()
            .take_while(|c| !matches!(c, '章' | '回' | '节' | '篇' | '幕'))
            .collect();
        let next = rest.chars().nth(body.chars().count());
        if matches!(next, Some('章' | '回' | '节' | '篇' | '幕')) && !body.is_empty() {
            if let Ok(n) = body.trim().parse::<usize>()
                && n > 0
            {
                return Some(n);
            }
            return parse_simple_cn_numeral(body.trim());
        }
    }
    None
}

fn parse_simple_cn_numeral(s: &str) -> Option<usize> {
    let digit = |c: char| -> Option<usize> {
        match c {
            '一' => Some(1),
            '二' | '两' => Some(2),
            '三' => Some(3),
            '四' => Some(4),
            '五' => Some(5),
            '六' => Some(6),
            '七' => Some(7),
            '八' => Some(8),
            '九' => Some(9),
            _ => None,
        }
    };
    if s.chars().count() == 1 {
        let c = s.chars().next()?;
        if c == '十' {
            return Some(10);
        }
        return digit(c);
    }
    if let Some(rest) = s.strip_prefix('十')
        && rest.chars().count() == 1
    {
        return Some(10 + digit(rest.chars().next()?)?);
    }
    if let Some((a, b)) = s.split_once('十') {
        let tens = digit(a.chars().next()?)?;
        let ones = if b.is_empty() {
            0
        } else {
            digit(b.chars().next()?)?
        };
        return Some(tens * 10 + ones);
    }
    None
}

fn is_plausible_book_root_title(title: &str) -> bool {
    let t = title.trim();
    if t.is_empty() || t.chars().count() > 40 {
        return false;
    }
    if is_any_frontmatter_title(t) || parse_chapter_ordinal(t).is_some() {
        return false;
    }
    true
}

/// Infer 2-level book -> chapter hierarchy for flat anthologies (e.g. calibre/WeLib omnibus EPUBs).
fn infer_anthology_hierarchy(chapters: &mut [Chapter]) {
    if chapters.len() < 6 {
        return;
    }

    // Pass A: Repeated front-matter clusters (e.g. 版权信息 / 目录 repeating per sub-book).
    let mut clusters: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < chapters.len() {
        if is_strong_frontmatter_title(&chapters[i].title) {
            let start = i;
            while i < chapters.len() && is_any_frontmatter_title(&chapters[i].title) {
                i += 1;
            }
            if clusters.last().is_none_or(|&prev| start >= prev + 3) {
                clusters.push(start);
            }
        } else {
            i += 1;
        }
    }

    let mut roots: Vec<usize> = Vec::new();
    if clusters.len() >= 2 {
        for c in clusters {
            let root = if c > 0 && is_plausible_book_root_title(&chapters[c - 1].title) {
                c - 1
            } else {
                c
            };
            if roots.last().is_none_or(|&prev| root >= prev + 2) {
                roots.push(root);
            }
        }
    }

    // Pass B: Heading-level contrast (<h1> story titles vs <h2>/<h3> sub-chapters).
    if roots.len() < 2 {
        roots.clear();
        let levels: Vec<Option<u8>> = chapters
            .iter()
            .map(|ch| {
                ch.blocks.iter().take(3).find_map(|b| match b {
                    TextBlock::Heading { level, .. } => Some(*level),
                    _ => None,
                })
            })
            .collect();
        let mut h1_indices = Vec::new();
        let mut h1_with_sub = 0usize;
        for (idx, lv) in levels.iter().enumerate() {
            if *lv == Some(1) {
                h1_indices.push(idx);
            }
        }
        if h1_indices.len() >= 2 {
            for (hi, &start) in h1_indices.iter().enumerate() {
                let end = h1_indices.get(hi + 1).copied().unwrap_or(chapters.len());
                if levels[start + 1..end]
                    .iter()
                    .any(|l| matches!(l, Some(2 | 3)))
                {
                    h1_with_sub += 1;
                }
            }
            if h1_with_sub >= 2 {
                roots = h1_indices;
            }
        }
    }

    // Pass C: Repeated chapter numbering resets back to 1 (Arabic, Chinese 一/二/三, Roman).
    if roots.len() < 2 {
        roots.clear();
        let mut max_seen = 0usize;
        let mut first_one: Option<usize> = None;
        let mut resets: Vec<usize> = Vec::new();
        for (idx, ch) in chapters.iter().enumerate() {
            if let Some(ord) = parse_chapter_ordinal(&ch.title) {
                if ord == 1 && first_one.is_none() {
                    first_one = Some(idx);
                    max_seen = 1;
                } else if ord == 1 && max_seen >= 2 {
                    resets.push(idx);
                    max_seen = 1;
                } else if ord > max_seen {
                    max_seen = ord;
                }
            }
        }
        let enough_resets = resets.len() >= 2 || (resets.len() == 1 && max_seen >= 2);
        let mut candidate_roots = Vec::new();
        if enough_resets && let Some(first) = first_one {
            let mut starts = vec![first];
            starts.extend(resets);
            for s in starts {
                let lo = s.saturating_sub(3);
                let mut picked = None;
                for back in (lo..s).rev() {
                    if is_plausible_book_root_title(&chapters[back].title) {
                        picked = Some(back);
                        break;
                    }
                }
                if let Some(p) = picked
                    && candidate_roots.last().is_none_or(|&prev| p >= prev + 2)
                {
                    candidate_roots.push(p);
                }
            }
        }
        if candidate_roots.len() >= 2 {
            roots = candidate_roots;
        }
    }

    if roots.len() < 2 {
        return;
    }

    for ch in chapters.iter_mut() {
        ch.toc_level = 0;
    }
    for (ri, &root) in roots.iter().enumerate() {
        let end = roots.get(ri + 1).copied().unwrap_or(chapters.len());
        chapters[root].toc_level = 0;
        for ch in &mut chapters[root + 1..end] {
            ch.toc_level = 1;
        }
    }
}

fn fnv1a_cache_key(schema: u64, path: &str, len: u64, mtime_secs: u64) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    feed(&schema.to_le_bytes());
    feed(path.as_bytes());
    feed(&len.to_le_bytes());
    feed(&mtime_secs.to_le_bytes());
    hash
}

fn prune_book_cache(cache_dir: &Path, max_files: usize) {
    let Ok(read_dir) = fs::read_dir(cache_dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = read_dir
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("gz") {
                return None;
            }
            let modified = e.metadata().ok()?.modified().ok()?;
            Some((modified, p))
        })
        .collect();
    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, old_path) in files.into_iter().skip(max_files) {
        let _ = fs::remove_file(old_path);
    }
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

    #[test]
    fn parse_ncx_and_nav_toc_preserve_nested_levels() {
        let ncx = r#"
        <ncx><navMap>
          <navPoint id="b1" playOrder="1">
            <navLabel><text>秘密</text></navLabel>
            <content src="Text/b1.xhtml"/>
            <navPoint id="b1c1" playOrder="2">
              <navLabel><text>1</text></navLabel>
              <content src="Text/b1_1.xhtml"/>
            </navPoint>
          </navPoint>
        </navMap></ncx>"#;
        let items = parse_ncx_toc(ncx, "OEBPS/");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].path, "OEBPS/Text/b1.xhtml");
        assert_eq!(items[0].title, "秘密");
        assert_eq!(items[0].level, 0);
        assert_eq!(items[1].path, "OEBPS/Text/b1_1.xhtml");
        assert_eq!(items[1].title, "1");
        assert_eq!(items[1].level, 1);

        let nav = r#"
        <html><body><nav epub:type="toc"><ol>
          <li><a href="b1.xhtml">白夜行</a>
            <ol><li><a href="b1_1.xhtml">第一章</a></li></ol>
          </li>
        </ol></nav></body></html>"#;
        let nitems = parse_nav_toc(nav, "");
        assert_eq!(nitems.len(), 2);
        assert_eq!(nitems[0].path, "b1.xhtml");
        assert_eq!(nitems[0].level, 0);
        assert_eq!(nitems[1].path, "b1_1.xhtml");
        assert_eq!(nitems[1].level, 1);
    }

    #[test]
    fn epub_fragment_toc_splits_single_file_anthology_and_generates_previews() {
        let dir = std::env::temp_dir().join(format!("folio_frag_toc_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let epub_path = dir.join("wang_anyi.epub");
        let file = fs::File::create(&epub_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default();

        zip.start_file("mimetype", opts).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();
        zip.start_file("META-INF/container.xml", opts).unwrap();
        zip.write_all(
            br#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#,
        )
        .unwrap();
        zip.start_file("OEBPS/content.opf", opts).unwrap();
        zip.write_all(
            r#"<package><metadata><dc:title>王安忆中篇精选</dc:title></metadata>
            <manifest>
              <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
              <item id="all" href="all.xhtml" media-type="application/xhtml+xml"/>
            </manifest>
            <spine toc="ncx"><itemref idref="all"/></spine></package>"#
                .as_bytes(),
        )
        .unwrap();
        zip.start_file("OEBPS/toc.ncx", opts).unwrap();
        zip.write_all(
            r#"<ncx><navMap>
              <navPoint id="s1"><navLabel><text>小鲍庄</text></navLabel><content src="all.xhtml#s1"/>
                <navPoint id="s1c1"><navLabel><text>一</text></navLabel><content src="all.xhtml#s1c1"/></navPoint>
                <navPoint id="s1c2"><navLabel><text>二</text></navLabel><content src="all.xhtml#s1c2"/></navPoint>
              </navPoint>
              <navPoint id="s2"><navLabel><text>叔叔的故事</text></navLabel><content src="all.xhtml#s2"/>
                <navPoint id="s2c1"><navLabel><text>一</text></navLabel><content src="all.xhtml#s2c1"/></navPoint>
                <navPoint id="s2c2"><navLabel><text>二</text></navLabel><content src="all.xhtml#s2c2"/></navPoint>
              </navPoint>
            </navMap></ncx>"#
                .as_bytes(),
        )
        .unwrap();
        zip.start_file("OEBPS/all.xhtml", opts).unwrap();
        zip.write_all(
            r#"<html><body>
              <div id="s1"><h1 id="s1c1">一</h1><p>这天清晨，小鲍庄下了一场好雨。</p></div>
              <h2 id="s1c2">二</h2><p>捞渣在河边捡回一只漂来的木匣子。</p>
              <h1 id="s2">叔叔的故事</h1><p>那是八十年代初的一个秋夜。</p>
              <h2 id="s2c1">一</h2><p>叔叔从乡下回城的那天没有下雨。</p>
              <h2 id="s2c2">二</h2><p>弄堂里的煤炉升起了淡蓝色烟雾。</p>
            </body></html>"#
                .as_bytes(),
        )
        .unwrap();
        zip.finish().unwrap();

        let book = Book::from_file(&epub_path).unwrap();
        let _ = fs::remove_dir_all(&dir);
        let titles: Vec<&str> = book.chapters.iter().map(|c| c.title.as_str()).collect();
        let levels: Vec<u8> = book.chapters.iter().map(|c| c.toc_level).collect();
        assert_eq!(titles, vec!["小鲍庄", "一", "二", "叔叔的故事", "一", "二"]);
        assert_eq!(levels, vec![0, 1, 1, 0, 1, 1]);
        assert_eq!(book.display_chapter_title(1), "小鲍庄 · 一");
        assert!(
            book.toc_row_subtitle(1)
                .unwrap()
                .contains("这天清晨，小鲍庄")
        );
        assert!(book.toc_row_subtitle(4).unwrap().contains("叔叔从乡下回城"));
    }

    #[test]
    fn infer_anthology_hierarchy_supports_chinese_numerals_and_h1_h2_contrast() {
        let mk = |title: &str, hlevel: Option<u8>, body: &str| Chapter {
            title: title.to_string(),
            toc_level: 0,
            blocks: {
                let mut v = Vec::new();
                if let Some(l) = hlevel {
                    v.push(TextBlock::Heading {
                        level: l,
                        spans: vec![InlineSpan::plain(title)],
                    });
                }
                v.push(TextBlock::Paragraph(vec![InlineSpan::plain(body)]));
                v
            },
            footnotes: HashMap::new(),
        };

        // Chinese numeral resets (Wang Anyi style: 一、二、三).
        let mut lit = vec![
            mk("小鲍庄", None, "导语"),
            mk("一", None, "清晨下雨。"),
            mk("二", None, "河边木匣。"),
            mk("三", None, "村里集会。"),
            mk("叔叔的故事", None, "引言"),
            mk("一", None, "秋夜回城。"),
            mk("二", None, "弄堂煤炉。"),
            mk("三", None, "书桌旧信。"),
        ];
        infer_anthology_hierarchy(&mut lit);
        assert_eq!(
            lit.iter().map(|c| c.toc_level).collect::<Vec<_>>(),
            vec![0, 1, 1, 1, 0, 1, 1, 1]
        );

        // H1 vs H2 heading-level contrast without numeric resets.
        let mut h_anth = vec![
            mk("逐鹿中街", Some(1), "正文甲"),
            mk("初遇", Some(2), "正文乙"),
            mk("重逢", Some(2), "正文丙"),
            mk("长恨歌", Some(1), "正文丁"),
            mk("弄堂", Some(2), "正文戊"),
            mk("闺阁", Some(2), "正文己"),
        ];
        infer_anthology_hierarchy(&mut h_anth);
        assert_eq!(
            h_anth.iter().map(|c| c.toc_level).collect::<Vec<_>>(),
            vec![0, 1, 1, 0, 1, 1]
        );
    }

    #[test]
    fn trustworthy_toc_is_not_clobbered_by_multi_h1_chapter() {
        let ch = vec![Chapter {
            title: "小鲍庄".into(),
            toc_level: 0,
            blocks: vec![
                TextBlock::Heading {
                    level: 1,
                    spans: vec![InlineSpan::plain("一")],
                },
                TextBlock::Paragraph(vec![InlineSpan::plain("第一段")]),
                TextBlock::Heading {
                    level: 1,
                    spans: vec![InlineSpan::plain("二")],
                },
                TextBlock::Paragraph(vec![InlineSpan::plain("第二段")]),
            ],
            footnotes: HashMap::new(),
        }];
        let rebuilt = reconstruct_chapters(ch, true);
        assert_eq!(rebuilt.len(), 1);
        assert_eq!(rebuilt[0].title, "小鲍庄");
    }

    #[test]
    fn infer_anthology_hierarchy_detects_frontmatter_and_ordinal_resets() {
        let mk = |title: &str| Chapter {
            title: title.to_string(),
            toc_level: 0,
            blocks: vec![TextBlock::Paragraph(vec![InlineSpan::plain("正文")])],
            footnotes: HashMap::new(),
        };

        // Pass A: repeated 版权信息 / 目录 per book inside flat anthology.
        let mut anth_a = vec![
            mk("总目录"),
            mk("秘密"),
            mk("版权信息"),
            mk("目录"),
            mk("1"),
            mk("2"),
            mk("白夜行"),
            mk("版权信息"),
            mk("目录"),
            mk("1"),
            mk("2"),
        ];
        infer_anthology_hierarchy(&mut anth_a);
        let levels_a: Vec<u8> = anth_a.iter().map(|c| c.toc_level).collect();
        assert_eq!(levels_a, vec![0, 0, 1, 1, 1, 1, 0, 1, 1, 1, 1]);

        let book_a = Book {
            title: "合集".into(),
            author: None,
            chapters: anth_a,
            footnotes: HashMap::new(),
            cover: None,
        };
        assert!(book_a.has_toc_hierarchy());
        assert_eq!(book_a.toc_section_indices(), vec![1, 6]);
        assert_eq!(book_a.toc_child_count(1), 4);
        assert_eq!(book_a.display_chapter_title(4), "秘密 · 1");

        // Pass B: repeated chapter ordinal resets back to 1 without 版权信息.
        let mut anth_b = vec![
            mk("书甲"),
            mk("1"),
            mk("2"),
            mk("3"),
            mk("书乙"),
            mk("1"),
            mk("2"),
            mk("3"),
        ];
        infer_anthology_hierarchy(&mut anth_b);
        let levels_b: Vec<u8> = anth_b.iter().map(|c| c.toc_level).collect();
        assert_eq!(levels_b, vec![0, 1, 1, 1, 0, 1, 1, 1]);

        // Flat single novel stays flat.
        let mut single = vec![mk("第一章"), mk("第二章"), mk("第三章"), mk("第四章")];
        infer_anthology_hierarchy(&mut single);
        assert!(single.iter().all(|c| c.toc_level == 0));
    }

    #[test]
    fn toc_row_subtitle_excludes_auxiliary_matter_and_summarizes_bare_dividers() {
        let mk_ch = |title: &str, toc_level: u8, body: Option<&str>| Chapter {
            title: title.to_string(),
            toc_level,
            blocks: match body {
                Some(txt) => vec![TextBlock::Paragraph(vec![InlineSpan::plain(txt)])],
                None => vec![TextBlock::Heading {
                    level: 2,
                    spans: vec![InlineSpan::plain(title)],
                }],
            },
            footnotes: HashMap::new(),
        };
        let book = Book {
            title: "测试合集".into(),
            author: None,
            chapters: vec![
                mk_ch("长恨歌", 0, None),
                mk_ch("第四章", 1, None),
                mk_ch("12.祸起萧墙", 1, Some("弄堂里起了风，灯影摇晃。")),
                mk_ch("13.碧落黄泉", 1, Some("那年冬天来得格外的早。")),
                mk_ch("后折页", 1, Some("作者简介与出版信息。")),
                mk_ch("谁杀了她", 0, None),
                mk_ch("第六章", 1, None),
                mk_ch("1", 1, Some("沉默的时光总是显得漫长而不安。")),
                mk_ch("2", 1, Some("二十分钟后，门铃急促地响了起来。")),
                mk_ch("3", 1, Some("他盯着窗外的雨幕没有说话。")),
            ],
            footnotes: HashMap::new(),
            cover: None,
        };
        assert!(is_auxiliary_matter_title("后折页"));
        assert!(is_auxiliary_matter_title("前折页"));
        assert!(is_auxiliary_matter_title("书名页"));
        assert!(is_auxiliary_matter_title("封底"));
        assert_eq!(
            book.toc_row_subtitle(1).as_deref(),
            Some("含：12.祸起萧墙 · 13.碧落黄泉")
        );
        assert_eq!(
            book.toc_row_subtitle(6).as_deref(),
            Some("含 3 节 · 沉默的时光总是显得漫长而不安。")
        );
    }

    #[test]
    fn three_level_hierarchy_and_sub_volume_promotion_work() {
        let mk = |title: &str, toc_level: u8| Chapter {
            title: title.to_string(),
            toc_level,
            blocks: vec![TextBlock::Paragraph(vec![InlineSpan::plain("正文。")])],
            footnotes: HashMap::new(),
        };
        let mut chapters = vec![
            mk("天香", 0),
            mk("版权页", 1),
            mk("第一卷 造园", 1),
            mk("1 桃林", 1),
            mk("2 喜盈门", 1),
            mk("第二卷 绣画", 1),
            mk("15 希昭", 1),
            mk("16 议婚", 1),
            mk("后折页", 1),
        ];
        infer_sub_volume_hierarchy(&mut chapters);
        let levels: Vec<u8> = chapters.iter().map(|c| c.toc_level).collect();
        assert_eq!(levels, vec![0, 1, 1, 2, 2, 1, 2, 2, 1]);

        let book = Book {
            title: "王安忆合集".into(),
            author: None,
            chapters,
            footnotes: HashMap::new(),
            cover: None,
        };
        assert_eq!(book.toc_root_of(3), Some(0));
        assert_eq!(book.toc_parent_of(3), Some(2));
        assert_eq!(book.toc_child_count(0), 8);
        assert_eq!(book.toc_child_count(2), 2);
        assert!(book.toc_section_contains(0, 4));
        assert!(book.toc_section_contains(2, 4));
        assert_eq!(book.display_chapter_title(3), "天香 · 第一卷 造园 · 1 桃林");
        assert!(book.toc_has_auxiliary_rows());
    }

    #[test]
    fn markdown_html_keywords_and_cbz_volume_folders_parse_cleanly() {
        let md = b"# Folio Guide\n\nIntro paragraph with **bold**, *italic*, `code`, and ~~strike~~.\n\n## Architecture\n\n> Simple pure Rust reader.\n\n- Fast\n- Lightweight\n\n| Key | Val |\n| --- | --- |\n| Target | Kindle |\n\n### Layout\n\n```rust\nlet x = 1;\n```\n\nRust Kindle reader Rust Kindle.\n";
        assert_eq!(
            detect_format(md, Some(Path::new("guide.md"))),
            BookFormat::Markdown
        );
        let md_book = Book::from_markdown_bytes("fallback".into(), md);
        assert_eq!(md_book.title, "Folio Guide");
        assert_eq!(md_book.chapters.len(), 3);
        assert_eq!(
            md_book
                .chapters
                .iter()
                .map(|c| c.toc_level)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(
            md_book.chapters[1]
                .blocks
                .iter()
                .any(|b| matches!(b, TextBlock::Table { .. }))
        );
        assert!(
            md_book.chapters[2]
                .blocks
                .iter()
                .any(|b| matches!(b, TextBlock::CodeBlock(_)))
        );

        let kws = md_book.extract_search_keywords(6);
        assert!(!kws.is_empty());
        assert!(!kws.iter().any(|k| is_auxiliary_matter_title(k)));

        let html = b"<!DOCTYPE html><html><head><title>Paper Note</title></head><body>\
            <p><a href=\"#s1\">Section One</a></p><p><a href=\"#s2\">Section Two</a></p>\
            <div id=\"s1\"><p>First section body.</p></div>\
            <div id=\"s2\"><p>Second section body.</p></div></body></html>";
        assert_eq!(detect_format(html, None), BookFormat::Html);
        let html_book = Book::from_html_bytes("fallback".into(), html);
        assert_eq!(html_book.title, "Paper Note");
        assert!(html_book.chapters.len() >= 2);

        // Multi-folder CBZ produces collapsible volume TOC roots.
        let mut zip_bytes = Vec::new();
        {
            use std::io::Write;
            let mut zip = zip::ZipWriter::new(Cursor::new(&mut zip_bytes));
            let opts = zip::write::SimpleFileOptions::default();
            for name in ["Vol01/001.jpg", "Vol01/002.jpg", "Vol02/001.jpg"] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(b"\xff\xd8\xff\xd9").unwrap();
            }
            zip.finish().unwrap();
        }
        let cbz = Book::from_cbz_with_source(&zip_bytes, None, "Manga".into()).unwrap();
        assert_eq!(cbz.chapters.len(), 3);
        assert_eq!(cbz.chapters[0].title, "Vol01");
        assert_eq!(cbz.chapters[0].toc_level, 0);
        assert_eq!(cbz.chapters[1].toc_level, 1);
        assert_eq!(cbz.chapters[2].title, "Vol02");
        assert_eq!(cbz.chapters[2].toc_level, 0);
        assert!(cbz.has_toc_hierarchy());
    }

    #[test]
    fn cjk_keyword_mining_figure_index_and_gzipped_book_cache_work() {
        let mk_ch = |title: &str, blocks: Vec<TextBlock>| Chapter {
            title: title.into(),
            toc_level: 0,
            blocks,
            footnotes: HashMap::new(),
        };
        let book = Book {
            title: "长篇测试".into(),
            author: None,
            chapters: vec![
                mk_ch(
                    "一",
                    vec![
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "林黛玉走进庭院，林黛玉望着远处的竹影。林黛玉轻轻叹息。王熙凤笑着迎了上来。",
                        )]),
                        TextBlock::Paragraph(vec![InlineSpan::plain(
                            "Fig. 1 Main system pipeline.",
                        )]),
                        TextBlock::Table {
                            headers: vec!["Method".into(), "Score".into()],
                            rows: vec![vec!["Folio".into(), "99".into()]],
                        },
                    ],
                ),
                mk_ch(
                    "二",
                    vec![TextBlock::Paragraph(vec![InlineSpan::plain(
                        "林黛玉翻开诗稿，林黛玉默默念起旧句。王熙凤点头称赞。王熙凤转身离去。",
                    )])],
                ),
            ],
            footnotes: HashMap::new(),
            cover: None,
        };
        let figs = book.extract_figures_and_tables(10);
        assert_eq!(figs.len(), 2);
        let kws = book.extract_search_keywords(8);
        assert!(kws.contains(&"图表".to_string()), "got {kws:?}");
        assert!(
            kws.iter().any(|k| k == "林黛玉" || k == "王熙凤"),
            "expected CJK entity in keywords: {kws:?}"
        );

        // Large-book gzipped cache round-trip (>512 KiB TXT).
        let dir = std::env::temp_dir().join(format!("folio_cache_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let book_path = dir.join("big.txt");
        let cache_dir = dir.join("cache");
        let big_text =
            "第一章 启程\n\n".to_string() + &"夜色漫过窗台，风轻轻吹动书页。\n\n".repeat(12_000);
        fs::write(&book_path, &big_text).unwrap();
        assert!(fs::metadata(&book_path).unwrap().len() >= 512 * 1024);

        let b1 = Book::from_file_cached(&book_path, &cache_dir).unwrap();
        assert!(
            fs::read_dir(&cache_dir).unwrap().count() == 1,
            "cache file should be created"
        );
        let b2 = Book::from_file_cached(&book_path, &cache_dir).unwrap();
        assert_eq!(b1.chapters.len(), b2.chapters.len());
        assert_eq!(b1.title, b2.title);
        let _ = fs::remove_dir_all(&dir);
    }
}
