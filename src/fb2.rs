//! Pure-Rust FictionBook 2 (`.fb2` / `.fb2.zip`) parser (zero new crates).
//!
//! Extracts title/author metadata, Base64 cover & inline images, notes body footnotes,
//! styled paragraphs, epigraphs, poems, subtitles, and tables, then runs Folio's shared
//! `reconstruct_chapters` pass so calibre-converted FB2 novels get clean chapter TOCs.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Cursor, Read};
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use crate::book::{
    Book, BookMeta, Chapter, ImageSource, InlineSpan, InlineStyle, TextBlock, local_name,
    plain_text_of_spans, reconstruct_chapters,
};
use crate::txt::decode_txt_bytes;

/// Standard Base64 decoder ignoring ASCII whitespace.
pub fn decode_base64(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &b in input.as_bytes() {
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => continue,
        };
        acc = (acc << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    out
}

pub fn extract_fb2_meta_from_bytes(fallback_title: String, bytes: &[u8]) -> BookMeta {
    let prefix_len = bytes.len().min(32_768);
    let xml = decode_txt_bytes(&bytes[..prefix_len]);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();

    let mut in_title_info = false;
    let mut in_author = false;
    let mut active_tag: Option<&'static str> = None;
    let mut title: Option<String> = None;
    let mut nickname: Option<String> = None;
    let mut first_name: Option<String> = None;
    let mut last_name: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let q = e.name();
                match local_name(q.as_ref()) {
                    b"title-info" => in_title_info = true,
                    b"author" if in_title_info => in_author = true,
                    b"book-title" if in_title_info && title.is_none() => {
                        active_tag = Some("title");
                    }
                    b"nickname" if in_author && nickname.is_none() => {
                        active_tag = Some("nickname");
                    }
                    b"first-name" if in_author && first_name.is_none() => {
                        active_tag = Some("first");
                    }
                    b"last-name" if in_author && last_name.is_none() => {
                        active_tag = Some("last");
                    }
                    b"body" => break,
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let q = e.name();
                match local_name(q.as_ref()) {
                    b"title-info" => break,
                    b"author" => in_author = false,
                    b"book-title" | b"nickname" | b"first-name" | b"last-name" => {
                        active_tag = None;
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(tag) = active_tag
                    && let Ok(s) = std::str::from_utf8(t.as_ref())
                {
                    let v = decode_xml_entities(s).trim().to_string();
                    if !v.is_empty() {
                        match tag {
                            "title" => title = Some(v),
                            "nickname" => nickname = Some(v),
                            "first" => first_name = Some(v),
                            "last" => last_name = Some(v),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
        buf.clear();
    }

    let author = nickname.or_else(|| match (first_name, last_name) {
        (Some(f), Some(l)) => Some(format!("{f} {l}")),
        (Some(f), None) => Some(f),
        (None, Some(l)) => Some(l),
        (None, None) => None,
    });

    BookMeta {
        title: title.unwrap_or(fallback_title),
        author,
        chapters_hint: 1,
        format: "FB2".to_string(),
    }
}

pub fn extract_fb2_meta(path: &Path) -> Option<BookMeta> {
    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("未命名书籍")
        .to_string();
    let lower_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let mut file = File::open(path).ok()?;
    let mut head = [0u8; 4];
    let n = file.read(&mut head).ok()?;
    let mut buf = Vec::with_capacity(32_768);
    if n >= 4 && &head[..4] == b"PK\x03\x04" {
        let zip_file = File::open(path).ok()?;
        let mut archive = ZipArchive::new(zip_file).ok()?;
        let fb2_name = archive.file_names().find_map(|name| {
            name.to_ascii_lowercase()
                .ends_with(".fb2")
                .then(|| name.to_string())
        })?;
        let entry = archive.by_name(&fb2_name).ok()?;
        entry.take(32_768).read_to_end(&mut buf).ok()?;
    } else if lower_name.ends_with(".fb2") || n > 0 {
        let full_file = File::open(path).ok()?;
        full_file.take(32_768).read_to_end(&mut buf).ok()?;
    }
    Some(extract_fb2_meta_from_bytes(fallback_title, &buf))
}

pub fn parse_fb2_zip_bytes(fallback_title: String, bytes: &[u8]) -> io::Result<Book> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid fb2.zip archive: {e}"),
        )
    })?;
    let entry_name = archive
        .file_names()
        .find_map(|n| {
            n.to_ascii_lowercase()
                .ends_with(".fb2")
                .then(|| n.to_string())
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no .fb2 file inside archive"))?;
    let mut inner = Vec::new();
    let mut entry = archive.by_name(&entry_name).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("fb2.zip entry read: {e}"),
        )
    })?;
    entry.read_to_end(&mut inner)?;
    parse_fb2_bytes(fallback_title, &inner)
}

enum PendingImage {
    Chapter {
        chapter_idx: usize,
        block_idx: usize,
        id: String,
    },
}

pub fn parse_fb2_bytes(fallback_title: String, bytes: &[u8]) -> io::Result<Book> {
    let xml = decode_txt_bytes(bytes);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();

    let mut in_title_info = false;
    let mut in_author = false;
    let mut in_coverpage = false;
    let mut meta_tag: Option<&'static str> = None;
    let mut title: Option<String> = None;
    let mut nickname: Option<String> = None;
    let mut first_name: Option<String> = None;
    let mut last_name: Option<String> = None;
    let mut cover_id: Option<String> = None;

    let mut in_body = false;
    let mut in_notes_body = false;
    let mut section_depth = 0usize;
    let mut in_title = false;
    let mut in_subtitle = false;
    let mut in_epigraph = false;
    let mut in_cite = false;
    let mut in_poem = false;
    let mut poem_lines: Vec<String> = Vec::new();
    let mut in_verse = false;
    let mut cur_verse = String::new();

    let mut in_p = false;
    let mut cur_spans: Vec<InlineSpan> = Vec::new();
    let mut style_stack: Vec<InlineStyle> = vec![InlineStyle::default()];
    let mut note_ref_stack: Vec<Option<String>> = vec![None];

    let mut in_table = false;
    let mut table_headers: Vec<String> = Vec::new();
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_row_is_header = false;
    let mut in_cell = false;
    let mut cur_cell = String::new();

    let mut cur_note_id: Option<String> = None;
    let mut cur_note_text = String::new();
    let mut book_footnotes: HashMap<String, String> = HashMap::new();

    let mut cur_binary_id: Option<String> = None;
    let mut cur_binary_is_jpeg = false;
    let mut cur_binary_b64 = String::new();
    let mut binaries: HashMap<String, (Vec<u8>, bool)> = HashMap::new();

    let mut chapters: Vec<Chapter> = Vec::new();
    let mut cur_chapter_title: Option<String> = None;
    let mut cur_chapter_level: u8 = 0;
    let mut cur_blocks: Vec<TextBlock> = Vec::new();
    let mut pending_images: Vec<PendingImage> = Vec::new();

    let flush_chapter = |chapters: &mut Vec<Chapter>,
                         cur_chapter_title: &mut Option<String>,
                         cur_chapter_level: &mut u8,
                         cur_blocks: &mut Vec<TextBlock>| {
        if !cur_blocks.is_empty() {
            let ch_title = cur_chapter_title
                .take()
                .unwrap_or_else(|| format!("第 {} 节", chapters.len() + 1));
            chapters.push(Chapter {
                title: ch_title,
                toc_level: *cur_chapter_level,
                blocks: std::mem::take(cur_blocks),
                footnotes: HashMap::new(),
            });
        } else {
            cur_chapter_title.take();
        }
    };

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let q = e.name();
                let tag = local_name(q.as_ref());
                if !in_body {
                    match tag {
                        b"title-info" => in_title_info = true,
                        b"author" if in_title_info => in_author = true,
                        b"coverpage" if in_title_info => in_coverpage = true,
                        b"book-title" if in_title_info && title.is_none() => {
                            meta_tag = Some("title");
                        }
                        b"nickname" if in_author && nickname.is_none() => {
                            meta_tag = Some("nickname");
                        }
                        b"first-name" if in_author && first_name.is_none() => {
                            meta_tag = Some("first");
                        }
                        b"last-name" if in_author && last_name.is_none() => {
                            meta_tag = Some("last");
                        }
                        b"image" if in_coverpage => {
                            if let Some(id) = attr_href_id(&e) {
                                cover_id = Some(id);
                            }
                        }
                        b"body" => {
                            in_body = true;
                            in_notes_body = attr_value(&e, b"name")
                                .is_some_and(|n| n.eq_ignore_ascii_case("notes"));
                            section_depth = 0;
                        }
                        b"binary" => {
                            cur_binary_id = attr_value(&e, b"id");
                            let ct = attr_value(&e, b"content-type")
                                .unwrap_or_default()
                                .to_ascii_lowercase();
                            cur_binary_is_jpeg = ct.contains("jpeg") || ct.contains("jpg");
                            cur_binary_b64.clear();
                        }
                        _ => {}
                    }
                    buf.clear();
                    continue;
                }

                // Inside <body>
                if in_notes_body {
                    match tag {
                        b"section" => {
                            section_depth += 1;
                            if section_depth == 1 {
                                cur_note_id = attr_value(&e, b"id");
                                cur_note_text.clear();
                            }
                        }
                        b"title" => in_title = true,
                        _ => {}
                    }
                    buf.clear();
                    continue;
                }

                match tag {
                    b"section" => {
                        if !cur_blocks.is_empty() {
                            flush_chapter(
                                &mut chapters,
                                &mut cur_chapter_title,
                                &mut cur_chapter_level,
                                &mut cur_blocks,
                            );
                        }
                        section_depth += 1;
                        cur_chapter_level = section_depth.saturating_sub(1).min(2) as u8;
                    }
                    b"title" => {
                        in_title = true;
                        cur_spans.clear();
                    }
                    b"subtitle" => {
                        in_subtitle = true;
                        cur_spans.clear();
                    }
                    b"epigraph" => in_epigraph = true,
                    b"cite" => in_cite = true,
                    b"poem" => {
                        in_poem = true;
                        poem_lines.clear();
                    }
                    b"v" if in_poem => {
                        in_verse = true;
                        cur_verse.clear();
                    }
                    b"p" => {
                        in_p = true;
                        cur_spans.clear();
                    }
                    b"strong" | b"b" => {
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.bold = true;
                        style_stack.push(st);
                    }
                    b"emphasis" | b"i" => {
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.italic = true;
                        style_stack.push(st);
                    }
                    b"code" => {
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        st.code = true;
                        style_stack.push(st);
                    }
                    b"strikethrough" => {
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
                        let kind = attr_value(&e, b"type").unwrap_or_default();
                        let fn_id = if kind.eq_ignore_ascii_case("note") {
                            attr_href_id(&e)
                        } else {
                            None
                        };
                        let mut st = *style_stack.last().unwrap_or(&InlineStyle::default());
                        if fn_id.is_some() {
                            st.sup = true;
                        }
                        style_stack.push(st);
                        note_ref_stack.push(fn_id);
                    }
                    b"table" => {
                        in_table = true;
                        table_headers.clear();
                        table_rows.clear();
                        cur_row.clear();
                        cur_row_is_header = false;
                        in_cell = false;
                        cur_cell.clear();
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
                        cur_cell.clear();
                    }
                    b"image" => {
                        if let Some(id) = attr_href_id(&e) {
                            let ch_idx = chapters.len();
                            let blk_idx = cur_blocks.len();
                            cur_blocks.push(TextBlock::Image {
                                alt: None,
                                caption: None,
                                source: ImageSource::Embedded(Vec::new()),
                                is_jpeg: false,
                            });
                            pending_images.push(PendingImage::Chapter {
                                chapter_idx: ch_idx,
                                block_idx: blk_idx,
                                id,
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let q = e.name();
                let tag = local_name(q.as_ref());
                if tag == b"image" {
                    if !in_body && in_coverpage {
                        if let Some(id) = attr_href_id(&e) {
                            cover_id = Some(id);
                        }
                    } else if in_body
                        && !in_notes_body
                        && let Some(id) = attr_href_id(&e)
                    {
                        let ch_idx = chapters.len();
                        let blk_idx = cur_blocks.len();
                        cur_blocks.push(TextBlock::Image {
                            alt: None,
                            caption: None,
                            source: ImageSource::Embedded(Vec::new()),
                            is_jpeg: false,
                        });
                        pending_images.push(PendingImage::Chapter {
                            chapter_idx: ch_idx,
                            block_idx: blk_idx,
                            id,
                        });
                    }
                }
            }
            Ok(Event::End(e)) => {
                let q = e.name();
                let tag = local_name(q.as_ref());
                if !in_body {
                    match tag {
                        b"title-info" => in_title_info = false,
                        b"author" => in_author = false,
                        b"coverpage" => in_coverpage = false,
                        b"book-title" | b"nickname" | b"first-name" | b"last-name" => {
                            meta_tag = None;
                        }
                        b"binary" => {
                            if let Some(id) = cur_binary_id.take() {
                                let data = decode_base64(&cur_binary_b64);
                                cur_binary_b64.clear();
                                if !data.is_empty() {
                                    let is_jpeg =
                                        cur_binary_is_jpeg || data.starts_with(&[0xFF, 0xD8, 0xFF]);
                                    binaries.insert(id, (data, is_jpeg));
                                }
                            }
                        }
                        _ => {}
                    }
                    buf.clear();
                    continue;
                }

                if in_notes_body {
                    match tag {
                        b"title" => in_title = false,
                        b"section" => {
                            if section_depth == 1
                                && let Some(id) = cur_note_id.take()
                            {
                                let clean = collapse_ws(&cur_note_text);
                                if !clean.is_empty() {
                                    book_footnotes.insert(id, clean);
                                }
                                cur_note_text.clear();
                            }
                            section_depth = section_depth.saturating_sub(1);
                        }
                        b"body" => {
                            in_body = false;
                            in_notes_body = false;
                        }
                        _ => {}
                    }
                    buf.clear();
                    continue;
                }

                match tag {
                    b"body" => {
                        flush_chapter(
                            &mut chapters,
                            &mut cur_chapter_title,
                            &mut cur_chapter_level,
                            &mut cur_blocks,
                        );
                        in_body = false;
                    }
                    b"section" => {
                        if !cur_blocks.is_empty() {
                            flush_chapter(
                                &mut chapters,
                                &mut cur_chapter_title,
                                &mut cur_chapter_level,
                                &mut cur_blocks,
                            );
                        }
                        section_depth = section_depth.saturating_sub(1);
                        cur_chapter_level = section_depth.saturating_sub(1).min(2) as u8;
                    }
                    b"title" => {
                        in_title = false;
                        let spans = trim_fb2_spans(std::mem::take(&mut cur_spans));
                        if !spans.is_empty() {
                            let plain = plain_text_of_spans(&spans);
                            if cur_chapter_title.is_none() {
                                cur_chapter_title = Some(plain);
                            }
                            cur_blocks.push(TextBlock::Heading { level: 1, spans });
                        }
                    }
                    b"subtitle" => {
                        in_subtitle = false;
                        let spans = trim_fb2_spans(std::mem::take(&mut cur_spans));
                        if !spans.is_empty() {
                            cur_blocks.push(TextBlock::Heading { level: 2, spans });
                        }
                    }
                    b"epigraph" => in_epigraph = false,
                    b"cite" => in_cite = false,
                    b"v" if in_poem => {
                        in_verse = false;
                        let line = collapse_ws(&cur_verse);
                        cur_verse.clear();
                        if !line.is_empty() {
                            poem_lines.push(line);
                        }
                    }
                    b"poem" => {
                        in_poem = false;
                        if !poem_lines.is_empty() {
                            let joined = poem_lines.join("\n");
                            poem_lines.clear();
                            cur_blocks.push(TextBlock::BlockQuote(vec![InlineSpan::plain(joined)]));
                        }
                    }
                    b"p" => {
                        in_p = false;
                        let spans = trim_fb2_spans(std::mem::take(&mut cur_spans));
                        if !spans.is_empty() && !in_title && !in_table {
                            if in_epigraph || in_cite {
                                cur_blocks.push(TextBlock::BlockQuote(spans));
                            } else {
                                cur_blocks.push(TextBlock::Paragraph(spans));
                            }
                        } else if in_title && !spans.is_empty() {
                            let plain = plain_text_of_spans(&spans);
                            if cur_chapter_title.is_none() {
                                cur_chapter_title = Some(plain);
                            }
                            cur_blocks.push(TextBlock::Heading { level: 1, spans });
                        }
                    }
                    b"strong" | b"b" | b"emphasis" | b"i" | b"code" | b"strikethrough" | b"sup"
                    | b"sub" => {
                        if style_stack.len() > 1 {
                            style_stack.pop();
                        }
                    }
                    b"a" => {
                        if style_stack.len() > 1 {
                            style_stack.pop();
                        }
                        if note_ref_stack.len() > 1 {
                            note_ref_stack.pop();
                        }
                    }
                    b"th" | b"td" if in_table && in_cell => {
                        in_cell = false;
                        cur_row.push(collapse_ws(&cur_cell));
                        cur_cell.clear();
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
                        if !table_headers.is_empty() || !table_rows.is_empty() {
                            cur_blocks.push(TextBlock::Table {
                                headers: std::mem::take(&mut table_headers),
                                rows: std::mem::take(&mut table_rows),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => {
                let Ok(raw) = std::str::from_utf8(t.as_ref()) else {
                    buf.clear();
                    continue;
                };
                if cur_binary_id.is_some() {
                    cur_binary_b64.push_str(raw);
                    buf.clear();
                    continue;
                }
                let decoded = decode_xml_entities(raw);
                if !in_body {
                    if let Some(tag) = meta_tag {
                        let v = decoded.trim().to_string();
                        if !v.is_empty() {
                            match tag {
                                "title" => title = Some(v),
                                "nickname" => nickname = Some(v),
                                "first" => first_name = Some(v),
                                "last" => last_name = Some(v),
                                _ => {}
                            }
                        }
                    }
                } else if in_notes_body {
                    if !in_title {
                        cur_note_text.push_str(&decoded);
                    }
                } else if in_table && in_cell {
                    cur_cell.push_str(&decoded);
                } else if in_poem && in_verse {
                    cur_verse.push_str(&decoded);
                } else if in_p || in_title || in_subtitle {
                    let st = *style_stack.last().unwrap_or(&InlineStyle::default());
                    let fn_id = note_ref_stack.last().and_then(|o| o.as_deref());
                    push_fb2_text(&decoded, st, fn_id, &mut cur_spans);
                }
            }
            Ok(Event::Eof) => {
                flush_chapter(
                    &mut chapters,
                    &mut cur_chapter_title,
                    &mut cur_chapter_level,
                    &mut cur_blocks,
                );
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
        buf.clear();
    }

    // Resolve deferred body images against <binary> table.
    for pending in pending_images {
        let PendingImage::Chapter {
            chapter_idx,
            block_idx,
            id,
        } = pending;
        if let Some((data, is_jpeg)) = binaries.get(&id)
            && let Some(ch) = chapters.get_mut(chapter_idx)
            && let Some(TextBlock::Image {
                source,
                is_jpeg: slot_jpeg,
                ..
            }) = ch.blocks.get_mut(block_idx)
        {
            *source = ImageSource::Embedded(data.clone());
            *slot_jpeg = *is_jpeg;
        }
    }
    for ch in &mut chapters {
        ch.blocks.retain(|b| match b {
            TextBlock::Image {
                source: ImageSource::Embedded(data),
                ..
            } => !data.is_empty(),
            _ => true,
        });
    }

    let cover = cover_id
        .and_then(|id| binaries.remove(&id))
        .map(|(data, is_jpeg)| (ImageSource::Embedded(data), is_jpeg));

    let author = nickname.or_else(|| match (first_name, last_name) {
        (Some(f), Some(l)) => Some(format!("{f} {l}")),
        (Some(f), None) => Some(f),
        (None, Some(l)) => Some(l),
        (None, None) => None,
    });

    let reconstructed = reconstruct_chapters(chapters, false);
    if reconstructed.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "FB2 contains no readable content",
        ));
    }

    Ok(Book {
        title: title.unwrap_or(fallback_title),
        author,
        chapters: reconstructed,
        footnotes: book_footnotes,
        cover,
    })
}

fn push_fb2_text(s: &str, style: InlineStyle, fn_id: Option<&str>, spans: &mut Vec<InlineSpan>) {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = false;
    let at_start = spans.is_empty();
    for ch in s.chars() {
        if matches!(ch, ' ' | '\t' | '\r' | '\n') {
            if at_start && out.is_empty() {
                continue;
            }
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else if ch == '\u{3000}' && at_start && out.is_empty() {
            continue;
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.style == style
        && last.footnote_id.as_deref() == fn_id
    {
        if last.text.ends_with(' ') && out.starts_with(' ') {
            last.text.push_str(out.trim_start_matches(' '));
        } else {
            last.text.push_str(&out);
        }
    } else {
        spans.push(InlineSpan {
            text: out,
            style,
            footnote_id: fn_id.map(str::to_string),
        });
    }
}

fn trim_fb2_spans(mut spans: Vec<InlineSpan>) -> Vec<InlineSpan> {
    while let Some(first) = spans.first_mut() {
        let t = first
            .text
            .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{3000}');
        if t.is_empty() {
            spans.remove(0);
        } else {
            first.text = t.to_string();
            break;
        }
    }
    while let Some(last) = spans.last_mut() {
        let t = last
            .text
            .trim_end_matches(|c: char| c.is_whitespace() || c == '\u{3000}');
        if t.is_empty() {
            spans.pop();
        } else {
            last.text = t.to_string();
            break;
        }
    }
    spans
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() || ch == '\u{3000}' {
            if !out.is_empty() && !prev_ws {
                out.push(' ');
            }
            prev_ws = true;
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out.trim().to_string()
}

fn attr_value(e: &BytesStart<'_>, target: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == target {
            return String::from_utf8(attr.value.into_owned()).ok();
        }
    }
    None
}

fn attr_href_id(e: &BytesStart<'_>) -> Option<String> {
    let href = attr_value(e, b"href")?;
    let trimmed = href.trim();
    Some(trimmed.strip_prefix('#').unwrap_or(trimmed).to_string())
}

fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&#160;", " ")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes_padded_and_multiline_payloads() {
        assert_eq!(
            decode_base64("SGVs\nbG8s\r\nIFdvcmxkIQ=="),
            b"Hello, World!"
        );
        assert_eq!(decode_base64("YWJj"), b"abc");
        assert_eq!(decode_base64("YQ=="), b"a");
    }

    #[test]
    fn fb2_parses_metadata_cover_sections_styles_and_notes() {
        let fb2 = r##"<?xml version="1.0" encoding="UTF-8"?>
        <FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
          <description>
            <title-info>
              <book-title>山海志</book-title>
              <author><nickname>青松</nickname></author>
              <coverpage><image l:href="#cover"/></coverpage>
            </title-info>
          </description>
          <body>
            <section>
              <p><strong>第1章 启程</strong></p>
              <p>　　天色微亮，<emphasis>孤舟</emphasis>出发<a type="note" l:href="#n1">[1]</a>。</p>
              <poem><stanza><v>晚来天欲雪，</v><v>能饮一杯无。</v></stanza></poem>
            </section>
          </body>
          <body name="notes">
            <section id="n1"><p>这是第一条注释。</p></section>
          </body>
          <binary id="cover" content-type="image/jpeg">/9j/4AAQ</binary>
        </FictionBook>"##;

        let book = parse_fb2_bytes("fallback".to_string(), fb2.as_bytes()).expect("fb2 parses");
        assert_eq!(book.title, "山海志");
        assert_eq!(book.author.as_deref(), Some("青松"));
        assert!(book.cover.is_some());
        assert_eq!(
            book.footnotes.get("n1").map(String::as_str),
            Some("这是第一条注释。")
        );
        assert_eq!(book.chapters.len(), 1);
        assert_eq!(book.chapters[0].title, "第1章 启程");
        assert!(matches!(
            &book.chapters[0].blocks[0],
            TextBlock::Heading { level: 1, .. }
        ));
        assert!(matches!(
            &book.chapters[0].blocks[2],
            TextBlock::BlockQuote(_)
        ));
    }

    #[test]
    fn fb2_zip_parses_inner_fb2_document() {
        let fb2 = r#"<?xml version="1.0" encoding="UTF-8"?>
        <FictionBook><description><title-info><book-title>压缩书</book-title></title-info></description>
        <body><section><title><p>第一章 雾起</p></title><p>正文。</p></section></body></FictionBook>"#;
        let mut zip_bytes = Vec::new();
        {
            use std::io::Write;
            let mut zip = zip::ZipWriter::new(Cursor::new(&mut zip_bytes));
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("book.fb2", opts).unwrap();
            zip.write_all(fb2.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        let book = parse_fb2_zip_bytes("fallback".to_string(), &zip_bytes).expect("fb2.zip parses");
        assert_eq!(book.title, "压缩书");
        assert_eq!(book.chapters[0].title, "第一章 雾起");
    }

    #[test]
    fn fb2_nested_sections_preserve_multi_level_toc() {
        let fb2 = br#"<?xml version="1.0" encoding="UTF-8"?>
        <FictionBook><description><title-info><book-title>Nested</book-title></title-info></description>
        <body>
          <section><title><p>Volume 1</p></title>
            <section><title><p>Chapter 1</p></title><p>Alpha text.</p></section>
            <section><title><p>Chapter 2</p></title><p>Beta text.</p></section>
          </section>
          <section><title><p>Volume 2</p></title>
            <section><title><p>Chapter 3</p></title><p>Gamma text.</p></section>
          </section>
        </body></FictionBook>"#;
        let book = parse_fb2_bytes("fallback".into(), fb2).expect("nested fb2 parses");
        let summary: Vec<(&str, u8)> = book
            .chapters
            .iter()
            .map(|c| (c.title.as_str(), c.toc_level))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("Volume 1", 0),
                ("Chapter 1", 1),
                ("Chapter 2", 1),
                ("Volume 2", 0),
                ("Chapter 3", 1),
            ]
        );
    }
}
