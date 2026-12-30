//! Smart heuristic TXT / Markdown parser and typographic cleaner for real-world Chinese e-books.
//!
//! Features:
//! - Automatic UTF-8 (BOM) / UTF-16LE / UTF-16BE / GB18030 decoding & zero-width cleanup
//! - Header metadata extraction (`书名：`, `《书名》`, `作者：`, `简介：`)
//! - Statistical hard-wrap detection & mid-sentence paragraph reflow
//! - Embedded poetry / verse preservation (keeps intentional short line breaks as `BlockQuote`)
//! - Semantic block detection: dividers (`===`/`***`/`---`), rich chapter headings, lists, quotes
//! - Safe CJK punctuation normalization (straight quotes -> `“”`, `...` -> `……`, `--` -> `——`,
//!   half-width `,!?;:` adjacent to CJK -> full-width, preserving URLs/numbers/inline code)
//! - Balanced inline `**bold**` and `` `code` `` parsing
//! - Oversized un-chaptered TXT auto-splitting for fast pagination on Kindle Voyage

use std::collections::HashMap;

use encoding_rs::{GB18030, UTF_16BE, UTF_16LE};

use crate::book::{Book, Chapter, InlineSpan, InlineStyle, TextBlock};

const MAX_CHAPTER_CHARS: usize = 18_000;
const SPLIT_TARGET_CHARS: usize = 12_000;

/// Heuristically detect BOM-less UTF-16 (`Some(true)` = LE, `Some(false)` = BE).
fn detect_bomless_utf16(bytes: &[u8]) -> Option<bool> {
    if bytes.len() < 4 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let sample_len = bytes.len().min(512) & !1;
    let mut le_ws = 0usize;
    let mut be_ws = 0usize;
    let mut odd_zeros = 0usize;
    let mut even_zeros = 0usize;

    for &[b0, b1] in bytes[..sample_len].as_chunks::<2>().0 {
        if b1 == 0 && matches!(b0, b'\n' | b'\r' | b' ' | b'\t') {
            le_ws += 1;
        } else if b0 == 0 && matches!(b1, b'\n' | b'\r' | b' ' | b'\t') {
            be_ws += 1;
        }
        if b1 == 0 && b0 != 0 {
            odd_zeros += 1;
        } else if b0 == 0 && b1 != 0 {
            even_zeros += 1;
        }
    }

    if (le_ws >= 1 && be_ws == 0) || (odd_zeros >= 4 && odd_zeros >= even_zeros.saturating_mul(4)) {
        return Some(true);
    }
    if (be_ws >= 1 && le_ws == 0) || (even_zeros >= 4 && even_zeros >= odd_zeros.saturating_mul(4))
    {
        return Some(false);
    }
    None
}

/// Decode raw TXT/XHTML bytes into clean UTF-8 with normalized LF line endings.
pub fn decode_txt_bytes(bytes: &[u8]) -> String {
    let raw = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF])
        && let Ok(s) = std::str::from_utf8(rest)
    {
        s.to_string()
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        UTF_16LE.decode(rest).0.into_owned()
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        UTF_16BE.decode(rest).0.into_owned()
    } else if let Some(is_le) = detect_bomless_utf16(bytes) {
        if is_le {
            UTF_16LE.decode(bytes).0.into_owned()
        } else {
            UTF_16BE.decode(bytes).0.into_owned()
        }
    } else if let Ok(s) = std::str::from_utf8(bytes) {
        s.to_string()
    } else {
        GB18030.decode(bytes).0.into_owned()
    };

    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\u{FEFF}' | '\u{200B}' | '\u{200C}' | '\u{200D}' => {}
            '\u{00A0}' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

/// Fast header-only metadata probe for TXT/MD files (used by bookshelf cache).
pub fn extract_txt_meta(fallback_title: String, bytes: &[u8]) -> (String, Option<String>) {
    let text = decode_txt_bytes(bytes);
    let mut title = fallback_title;
    let mut author = None;
    let mut seen_non_empty = 0usize;

    for raw in text.lines() {
        let trimmed = trim_cjk_whitespace(raw);
        if trimmed.is_empty() {
            continue;
        }
        seen_non_empty += 1;
        if seen_non_empty > 8 {
            break;
        }
        if let Some(val) = strip_kv_prefix(trimmed, &["书名", "書名"])
            && !val.is_empty()
        {
            title = strip_book_brackets(val).to_string();
            continue;
        }
        if let Some(val) = strip_kv_prefix(trimmed, &["作者", "著"])
            && !val.is_empty()
        {
            author = Some(val.to_string());
            continue;
        }
        if seen_non_empty == 1
            && trimmed.starts_with('《')
            && trimmed.ends_with('》')
            && display_width(trimmed) <= 44
        {
            title = strip_book_brackets(trimmed).to_string();
            continue;
        }
        if strip_kv_prefix(trimmed, &["内容简介", "內容簡介", "简介", "簡介"]).is_some()
        {
            break;
        }
    }

    (title, author)
}

pub fn parse_txt_bytes(fallback_title: String, bytes: &[u8]) -> Book {
    let text = decode_txt_bytes(bytes);
    let raw_lines: Vec<&str> = text.lines().collect();

    let mut title = fallback_title;
    let mut author: Option<String> = None;
    let mut synopsis_lines: Vec<String> = Vec::new();
    let mut body_start = 0usize;

    // Extract optional header metadata from the first 8 non-empty lines.
    let mut seen_non_empty = 0usize;
    let mut in_synopsis = false;
    for (idx, &raw) in raw_lines.iter().enumerate() {
        let trimmed = trim_cjk_whitespace(raw);
        if trimmed.is_empty() {
            if in_synopsis {
                body_start = idx + 1;
                break;
            }
            continue;
        }
        seen_non_empty += 1;
        if seen_non_empty > 8 && !in_synopsis {
            break;
        }

        if let Some(val) = strip_kv_prefix(trimmed, &["书名", "書名"])
            && !val.is_empty()
        {
            title = strip_book_brackets(val).to_string();
            body_start = idx + 1;
            in_synopsis = false;
            continue;
        }
        if let Some(val) = strip_kv_prefix(trimmed, &["作者", "著"])
            && !val.is_empty()
        {
            author = Some(val.to_string());
            body_start = idx + 1;
            in_synopsis = false;
            continue;
        }
        if let Some(val) = strip_kv_prefix(trimmed, &["内容简介", "內容簡介", "简介", "簡介"])
            && !val.is_empty()
        {
            synopsis_lines.push(val.to_string());
            in_synopsis = true;
            body_start = idx + 1;
            continue;
        }
        if seen_non_empty == 1
            && trimmed.starts_with('《')
            && trimmed.ends_with('》')
            && display_width(trimmed) <= 44
        {
            title = strip_book_brackets(trimmed).to_string();
            body_start = idx + 1;
            continue;
        }
        if in_synopsis {
            if detect_heading(trimmed).is_some() || is_divider_line(trimmed) {
                body_start = idx;
                break;
            }
            synopsis_lines.push(trimmed.to_string());
            body_start = idx + 1;
            continue;
        }
        // First unrecognized non-empty line ends metadata probing.
        break;
    }

    let body_lines = &raw_lines[body_start.min(raw_lines.len())..];
    let wrap_width = detect_hard_wrap_width(body_lines);

    let mut chapters: Vec<Chapter> = Vec::new();
    let mut current_title = title.clone();
    let mut current_toc_level = 0u8;
    let mut saw_volume = false;
    let mut current_blocks: Vec<TextBlock> = Vec::new();

    if !synopsis_lines.is_empty() {
        let joined = join_prose_lines(&synopsis_lines);
        let cleaned = normalize_cjk_punctuation(&joined);
        current_blocks.push(TextBlock::BlockQuote(parse_inline_markdown(&cleaned)));
    }

    // Group body lines into runs separated by blank lines, headings, or dividers.
    let mut i = 0usize;
    while i < body_lines.len() {
        let raw = body_lines[i];
        let trimmed = trim_cjk_whitespace(raw);
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        if is_divider_line(trimmed) {
            current_blocks.push(TextBlock::ThematicBreak);
            i += 1;
            continue;
        }

        if let Some((level, heading_text)) = detect_heading(trimmed) {
            let cleaned_heading = normalize_cjk_punctuation(&heading_text);
            if level == 1 {
                if !current_blocks.is_empty() {
                    chapters.push(Chapter {
                        title: current_title,
                        toc_level: current_toc_level,
                        blocks: std::mem::take(&mut current_blocks),
                        footnotes: HashMap::new(),
                    });
                }
                if is_volume_heading(&cleaned_heading) {
                    saw_volume = true;
                    current_toc_level = 0;
                } else {
                    current_toc_level = if saw_volume { 1 } else { 0 };
                }
                current_title = cleaned_heading.clone();
            }
            current_blocks.push(TextBlock::Heading {
                level,
                spans: parse_inline_markdown(&cleaned_heading),
            });
            i += 1;
            continue;
        }

        // Collect contiguous non-blank, non-heading, non-divider lines as one run.
        let run_start = i;
        while i < body_lines.len() {
            let t = trim_cjk_whitespace(body_lines[i]);
            if t.is_empty() || is_divider_line(t) || detect_heading(t).is_some() {
                break;
            }
            i += 1;
        }
        let run = &body_lines[run_start..i];

        if looks_like_poem(run) {
            let poem_text = run
                .iter()
                .map(|line| normalize_cjk_punctuation(trim_cjk_whitespace(line)))
                .collect::<Vec<_>>()
                .join("\n");
            current_blocks.push(TextBlock::BlockQuote(vec![InlineSpan::plain(poem_text)]));
            continue;
        }

        // Process prose / quotes / lists with intelligent hard-wrap reflow.
        let mut pending_prose: Vec<String> = Vec::new();
        let flush_prose = |pending: &mut Vec<String>, blocks: &mut Vec<TextBlock>| {
            if pending.is_empty() {
                return;
            }
            let joined = join_prose_lines(pending);
            pending.clear();
            let cleaned = normalize_cjk_punctuation(&joined);
            if !cleaned.is_empty() {
                blocks.push(TextBlock::Paragraph(parse_inline_markdown(&cleaned)));
            }
        };

        for &line in run {
            let trimmed_line = trim_cjk_whitespace(line);
            if let Some(quote_text) = strip_blockquote_prefix(trimmed_line) {
                flush_prose(&mut pending_prose, &mut current_blocks);
                let cleaned = normalize_cjk_punctuation(quote_text);
                current_blocks.push(TextBlock::BlockQuote(parse_inline_markdown(&cleaned)));
                continue;
            }

            if let Some((marker, item_text)) = parse_list_item(trimmed_line) {
                flush_prose(&mut pending_prose, &mut current_blocks);
                let cleaned = normalize_cjk_punctuation(item_text);
                current_blocks.push(TextBlock::ListItem {
                    marker,
                    spans: parse_inline_markdown(&cleaned),
                });
                continue;
            }

            let indented = starts_with_indent(line);
            let should_merge = if let Some(prev) = pending_prose.last() {
                should_reflow_into_prev(prev, line, indented, wrap_width)
            } else {
                false
            };

            if should_merge {
                pending_prose.push(trimmed_line.to_string());
            } else {
                flush_prose(&mut pending_prose, &mut current_blocks);
                pending_prose.push(trimmed_line.to_string());
            }
        }
        flush_prose(&mut pending_prose, &mut current_blocks);
    }

    if !current_blocks.is_empty() || chapters.is_empty() {
        chapters.push(Chapter {
            title: current_title,
            toc_level: current_toc_level,
            blocks: current_blocks,
            footnotes: HashMap::new(),
        });
    }

    let final_chapters = split_oversized_chapters(chapters);

    Book {
        title,
        author,
        chapters: final_chapters,
        footnotes: HashMap::new(),
        cover: None,
    }
}

fn trim_cjk_whitespace(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{3000}')
}

fn starts_with_indent(raw: &str) -> bool {
    raw.starts_with('\u{3000}') || raw.starts_with('\t') || raw.starts_with("  ")
}

fn strip_book_brackets(s: &str) -> &str {
    s.strip_prefix('《')
        .and_then(|x| x.strip_suffix('》'))
        .unwrap_or(s)
        .trim()
}

fn strip_kv_prefix<'a>(line: &'a str, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(rest) = line.strip_prefix(key) {
            let trimmed = rest.trim_start();
            if let Some(val) = trimmed
                .strip_prefix('：')
                .or_else(|| trimmed.strip_prefix(':'))
            {
                return Some(trim_cjk_whitespace(val));
            }
        }
    }
    None
}

fn strip_blockquote_prefix(line: &str) -> Option<&str> {
    line.strip_prefix("> ")
        .or_else(|| line.strip_prefix("＞ "))
        .map(trim_cjk_whitespace)
}

fn parse_list_item(line: &str) -> Option<(String, &str)> {
    for bullet in ["- ", "* ", "• ", "· ", "▪ ", "— "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            let text = trim_cjk_whitespace(rest);
            if !text.is_empty() {
                return Some(("•".to_string(), text));
            }
        }
    }
    // Ordered list: `1. text` or `1、text` (up to 3 digits).
    let digits_end = line
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_digit())
        .map(|(i, c)| i + c.len_utf8())
        .last()?;
    if digits_end > 3 {
        return None;
    }
    let after_digits = &line[digits_end..];
    let rest = after_digits
        .strip_prefix(". ")
        .or_else(|| after_digits.strip_prefix('、'))?;
    let text = trim_cjk_whitespace(rest);
    if text.is_empty() {
        return None;
    }
    Some((format!("{}.", &line[..digits_end]), text))
}

pub(crate) fn is_volume_heading(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.starts_with("part ") || lower.starts_with("book ") {
        return true;
    }
    if matches!(line, "上卷" | "中卷" | "下卷") {
        return true;
    }
    let mut chars = line.chars();
    match chars.next() {
        Some('第') => {
            let mut saw_num = false;
            for ch in chars {
                if ch.is_ascii_digit() || "零一二三四五六七八九十百千万两〇".contains(ch)
                {
                    saw_num = true;
                    continue;
                }
                return saw_num && "卷部辑".contains(ch);
            }
            false
        }
        Some('卷') => chars
            .next()
            .is_some_and(|c| c.is_ascii_digit() || "一二三四五六七八九十百".contains(c)),
        _ => false,
    }
}

fn is_divider_line(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    let count = compact.chars().count();
    if !(3..=80).contains(&count) {
        return false;
    }
    compact
        .chars()
        .all(|c| matches!(c, '=' | '-' | '*' | '~' | '—' | '─' | '◆' | '◇' | '·' | '_'))
}

pub(crate) fn detect_heading(line: &str) -> Option<(u8, String)> {
    let chars_len = line.chars().count();
    if chars_len == 0 || chars_len > 48 {
        return None;
    }

    // Markdown headings (`#`, `##`, `###`).
    if let Some(rest) = line.strip_prefix("### ") {
        return Some((3, trim_cjk_whitespace(rest).to_string()));
    }
    if let Some(rest) = line.strip_prefix("## ") {
        return Some((2, trim_cjk_whitespace(rest).to_string()));
    }
    if let Some(rest) = line.strip_prefix("# ") {
        return Some((1, trim_cjk_whitespace(rest).to_string()));
    }

    // English structural headings.
    let lower = line.to_ascii_lowercase();
    if lower.starts_with("chapter ")
        || lower.starts_with("part ")
        || lower == "prologue"
        || lower == "epilogue"
    {
        return Some((1, line.to_string()));
    }

    // Common Chinese standalone section titles.
    const EXACT_OR_PREFIX: &[&str] = &[
        "楔子",
        "引子",
        "序言",
        "自序",
        "前言",
        "导读",
        "后记",
        "尾声",
        "终章",
        "大结局",
        "附录",
        "番外",
    ];
    for kw in EXACT_OR_PREFIX {
        if line == *kw {
            return Some((1, line.to_string()));
        }
        if let Some(rest) = line.strip_prefix(kw) {
            let r = rest.trim_start();
            if r.starts_with(' ')
                || r.starts_with('：')
                || r.starts_with(':')
                || r.starts_with(|c: char| {
                    c.is_ascii_digit() || "零一二三四五六七八九十百千万两〇".contains(c)
                })
            {
                return Some((1, line.to_string()));
            }
        }
    }
    if matches!(line, "序" | "跋") {
        return Some((1, line.to_string()));
    }

    // `第X章` / `第X节` / `第X回` / `第X卷` / `第X部` / `第X篇`.
    let mut chars = line.chars();
    if chars.next() == Some('第') {
        let mut saw_num = false;
        for ch in chars {
            if ch.is_ascii_digit() || "零一二三四五六七八九十百千万两〇".contains(ch)
            {
                saw_num = true;
                continue;
            }
            if saw_num && "卷部篇章节回".contains(ch) {
                return Some((1, line.to_string()));
            }
            break;
        }
    }

    // `卷一` / `卷二` (short volume line).
    if line.starts_with('卷') && chars_len <= 18 {
        let second = line.chars().nth(1);
        if second.is_some_and(|c| c.is_ascii_digit() || "一二三四五六七八九十百".contains(c))
        {
            return Some((1, line.to_string()));
        }
    }

    None
}

fn display_width(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// Detect whether a TXT file is hard-wrapped at a fixed display width (e.g. 34–110 cols).
fn detect_hard_wrap_width(lines: &[&str]) -> Option<usize> {
    let mut widths: Vec<usize> = lines
        .iter()
        .map(|l| trim_cjk_whitespace(l))
        .filter(|l| !l.is_empty() && !is_divider_line(l) && detect_heading(l).is_none())
        .map(display_width)
        .filter(|&w| (32..=110).contains(&w))
        .collect();
    if widths.len() < 4 {
        return None;
    }
    widths.sort_unstable();
    // 80th percentile estimates the typical hard-wrap column width.
    let p80 = widths[(widths.len() * 4) / 5];
    let near_wrap = widths
        .iter()
        .filter(|&&w| w + 12 >= p80 && w <= p80 + 4)
        .count();
    let ratio = near_wrap as f32 / widths.len() as f32;
    if ratio >= 0.40 { Some(p80) } else { None }
}

fn ends_with_sentence_terminator(s: &str) -> bool {
    s.chars().last().is_some_and(|c| {
        matches!(
            c,
            '。' | '！'
                | '？'
                | '…'
                | '：'
                | '”'
                | '’'
                | '」'
                | '』'
                | '】'
                | '》'
                | '!'
                | '?'
                | '.'
                | ';'
                | ':'
        )
    })
}

fn starts_with_dialogue_opener(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| matches!(c, '“' | '「' | '『' | '"' | '—'))
}

fn should_reflow_into_prev(
    prev: &str,
    next_raw: &str,
    next_indented: bool,
    wrap_width: Option<usize>,
) -> bool {
    let next = trim_cjk_whitespace(next_raw);
    if next_indented
        || starts_with_dialogue_opener(next)
        || strip_blockquote_prefix(next).is_some()
        || parse_list_item(next).is_some()
    {
        return false;
    }
    if ends_with_sentence_terminator(prev) {
        return false;
    }
    let prev_w = display_width(prev);
    let prev_last = prev.chars().last();
    let prev_ends_mid_clause = prev_last.is_some_and(|c| matches!(c, ',' | '，' | '、'));
    if let Some(target_w) = wrap_width {
        return prev_w * 100 >= target_w * 65 || (prev_ends_mid_clause && prev_w >= 26);
    }
    // Even without global wrap width stats, merge clearly mid-sentence lines.
    (prev_ends_mid_clause && prev_w >= 26)
        || (prev_w >= 46 && prev_last.is_some_and(|c| !c.is_ascii_punctuation()))
}

fn looks_like_poem(run: &[&str]) -> bool {
    if run.len() < 2 || run.len() > 12 {
        return false;
    }
    let mut widths = Vec::with_capacity(run.len());
    for &raw in run {
        let t = trim_cjk_whitespace(raw);
        if t.is_empty() || strip_blockquote_prefix(t).is_some() || parse_list_item(t).is_some() {
            return false;
        }
        let w = display_width(t);
        if !(8..=30).contains(&w) {
            return false;
        }
        widths.push(w);
    }
    let min_w = *widths.iter().min().unwrap();
    let max_w = *widths.iter().max().unwrap();
    // Poems have balanced short line lengths and typically end with CJK punctuation on lines.
    max_w - min_w <= 6
        && run.iter().any(|l| {
            trim_cjk_whitespace(l)
                .chars()
                .last()
                .is_some_and(|c| matches!(c, '，' | '。' | '！' | '？' | '；'))
        })
}

fn join_prose_lines(lines: &[String]) -> String {
    let mut out = String::new();
    for line in lines {
        let t = trim_cjk_whitespace(line);
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() {
            let prev_ascii_word = out
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric());
            let next_ascii_word = t.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
            if prev_ascii_word && next_ascii_word {
                out.push(' ');
            }
        }
        out.push_str(t);
    }
    out
}

fn is_cjk_neighbor(ch: Option<char>) -> bool {
    ch.is_some_and(|c| {
        matches!(
            c as u32,
            0x2E80..=0x2FFF
                | 0x3000..=0x30FF
                | 0x3400..=0x4DBF
                | 0x4E00..=0x9FFF
                | 0xAC00..=0xD7AF
                | 0xFF00..=0xFFEF
        )
    })
}

/// Normalize sloppy CJK punctuation while keeping URLs, numbers, and inline code intact.
pub fn normalize_cjk_punctuation(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_code = false;

    // Pair straight quotes only when total count outside code/URL is even.
    let mut quote_positions = Vec::new();
    {
        let mut tc = false;
        let mut idx = 0;
        while idx < chars.len() {
            if chars[idx] == '`' {
                tc = !tc;
            } else if !tc && chars[idx] == '"' {
                quote_positions.push(idx);
            }
            idx += 1;
        }
    }
    let balanced_quotes = quote_positions.len() >= 2 && quote_positions.len() % 2 == 0;
    let mut next_quote_open = true;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '`' {
            in_code = !in_code;
            out.push(ch);
            i += 1;
            continue;
        }
        if in_code {
            out.push(ch);
            i += 1;
            continue;
        }

        // Preserve `http://...` and `https://...` URLs verbatim.
        let rest: String = chars[i..].iter().take(8).collect();
        if rest.starts_with("http://") || rest.starts_with("https://") {
            while i < chars.len() && !chars[i].is_whitespace() && !is_cjk_neighbor(Some(chars[i])) {
                out.push(chars[i]);
                i += 1;
            }
            continue;
        }

        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1).copied();

        // Ellipsis: `......` / `...` / `。。。` -> `……`
        if ch == '.' && chars.get(i + 1) == Some(&'.') && chars.get(i + 2) == Some(&'.') {
            let mut dot_count = 0;
            while i + dot_count < chars.len() && chars[i + dot_count] == '.' {
                dot_count += 1;
            }
            if is_cjk_neighbor(prev)
                || is_cjk_neighbor(chars.get(i + dot_count).copied())
                || (i + dot_count == chars.len() && dot_count >= 4)
            {
                out.push_str("……");
                i += dot_count;
                continue;
            }
        }
        if ch == '。' && chars.get(i + 1) == Some(&'。') && chars.get(i + 2) == Some(&'。') {
            let mut count = 0;
            while i + count < chars.len() && chars[i + count] == '。' {
                count += 1;
            }
            out.push_str("……");
            i += count;
            continue;
        }

        // Em dash: `--` / `----` adjacent to CJK -> `——`
        if ch == '-' && chars.get(i + 1) == Some(&'-') {
            let mut count = 0;
            while i + count < chars.len() && chars[i + count] == '-' {
                count += 1;
            }
            if is_cjk_neighbor(prev) || is_cjk_neighbor(chars.get(i + count).copied()) {
                out.push_str("——");
                i += count;
                continue;
            }
        }

        // Balanced straight quotes -> curly typographic quotes when touching CJK.
        if ch == '"' && balanced_quotes {
            let touches_cjk = is_cjk_neighbor(prev) || is_cjk_neighbor(next);
            if touches_cjk || !next_quote_open {
                out.push(if next_quote_open { '“' } else { '”' });
                next_quote_open = !next_quote_open;
                i += 1;
                continue;
            }
        }

        // Half-width punctuation adjacent to CJK -> full-width (protecting numbers like 1,000 / 12:30).
        let between_digits =
            prev.is_some_and(|c| c.is_ascii_digit()) && next.is_some_and(|c| c.is_ascii_digit());
        if !between_digits && (is_cjk_neighbor(prev) || is_cjk_neighbor(next)) {
            let mapped = match ch {
                ',' => Some('，'),
                '!' => Some('！'),
                '?' => Some('？'),
                ';' => Some('；'),
                ':' => Some('：'),
                _ => None,
            };
            if let Some(full) = mapped {
                out.push(full);
                i += 1;
                continue;
            }
        }

        out.push(ch);
        i += 1;
    }

    out
}

/// Safely parse balanced `**bold**` and `` `code` `` inline markers; leave unmatched markers plain.
fn parse_inline_markdown(input: &str) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut buf = String::new();
    let mut rest = input;

    let flush_buf = |buf: &mut String, spans: &mut Vec<InlineSpan>| {
        if !buf.is_empty() {
            spans.push(InlineSpan::plain(std::mem::take(buf)));
        }
    };

    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("`")
            && let Some(end) = after.find('`')
            && end > 0
        {
            flush_buf(&mut buf, &mut spans);
            spans.push(InlineSpan::styled(
                after[..end].to_string(),
                InlineStyle {
                    code: true,
                    ..InlineStyle::default()
                },
            ));
            rest = &after[end + 1..];
            continue;
        }

        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            flush_buf(&mut buf, &mut spans);
            spans.push(InlineSpan::styled(
                after[..end].to_string(),
                InlineStyle {
                    bold: true,
                    ..InlineStyle::default()
                },
            ));
            rest = &after[end + 2..];
            continue;
        }

        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            buf.push(ch);
            rest = chars.as_str();
        }
    }

    flush_buf(&mut buf, &mut spans);
    if spans.is_empty() {
        spans.push(InlineSpan::plain(String::new()));
    }
    spans
}

fn block_char_count(block: &TextBlock) -> usize {
    match block {
        TextBlock::Heading { spans, .. }
        | TextBlock::Paragraph(spans)
        | TextBlock::AlignedParagraph { spans, .. }
        | TextBlock::BlockQuote(spans)
        | TextBlock::ListItem { spans, .. } => spans.iter().map(|s| s.text.chars().count()).sum(),
        TextBlock::CodeBlock(c) => c.chars().count(),
        TextBlock::Table { headers, rows } => {
            headers.iter().map(|s| s.chars().count()).sum::<usize>()
                + rows
                    .iter()
                    .flat_map(|r| r.iter())
                    .map(|s| s.chars().count())
                    .sum::<usize>()
        }
        _ => 0,
    }
}

pub(crate) fn split_oversized_chapters(chapters: Vec<Chapter>) -> Vec<Chapter> {
    let mut out = Vec::new();
    for ch in chapters {
        let total_chars: usize = ch.blocks.iter().map(block_char_count).sum();

        if total_chars <= MAX_CHAPTER_CHARS {
            out.push(ch);
            continue;
        }

        let mut chunks: Vec<Vec<TextBlock>> = Vec::new();
        let mut current: Vec<TextBlock> = Vec::new();
        let mut acc = 0usize;
        for blk in ch.blocks {
            let blk_len = block_char_count(&blk);
            if !current.is_empty() && acc + blk_len > SPLIT_TARGET_CHARS {
                chunks.push(std::mem::take(&mut current));
                acc = 0;
            }
            current.push(blk);
            acc += blk_len;
        }
        if !current.is_empty() {
            chunks.push(current);
        }

        let count = chunks.len();
        for (idx, blocks) in chunks.into_iter().enumerate() {
            out.push(Chapter {
                title: format!("{}（{}/{}）", ch.title, idx + 1, count),
                toc_level: ch.toc_level,
                blocks,
                footnotes: HashMap::new(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::plain_text_of_spans;

    #[test]
    fn hard_wrapped_chinese_txt_reflows_paragraphs() {
        let raw = "\
第一章 测试章节
这是一个被强行按固定宽度换行的小说第一行文字很长所以肯定超过四十六列
然后紧接着下一行继续刚才未完成的句子直到这里才画上句号。

\"新的一段开始啦,\"她说,\"不要和上一段粘在一起!\"
";
        let book = parse_txt_bytes("样书".into(), raw.as_bytes());
        assert_eq!(book.chapters.len(), 1);
        assert_eq!(book.chapters[0].title, "第一章 测试章节");
        if let TextBlock::Paragraph(spans) = &book.chapters[0].blocks[1] {
            let text = plain_text_of_spans(spans);
            assert!(text.contains("文字很长所以肯定超过四十六列然后紧接着"));
        } else {
            panic!("expected reflowed paragraph");
        }
        if let TextBlock::Paragraph(spans) = &book.chapters[0].blocks[2] {
            let text = plain_text_of_spans(spans);
            assert_eq!(text, "“新的一段开始啦，”她说，“不要和上一段粘在一起！”");
        } else {
            panic!("expected second dialogue paragraph");
        }
    }

    #[test]
    fn embedded_poem_preserves_line_breaks_as_blockquotes() {
        let raw = "\
楔子

床前明月光，
疑是地上霜。
举头望明月，
低头思故乡。

正文继续写下去。
";
        let book = parse_txt_bytes("诗选".into(), raw.as_bytes());
        let blocks = &book.chapters[0].blocks;
        assert!(matches!(&blocks[0], TextBlock::Heading { level: 1, .. }));
        if let TextBlock::BlockQuote(spans) = &blocks[1] {
            let poem = plain_text_of_spans(spans);
            assert_eq!(poem.lines().count(), 4);
            assert!(poem.contains("床前明月光，\n疑是地上霜。"));
        } else {
            panic!("expected single multi-line poem BlockQuote");
        }
        assert!(matches!(&blocks[2], TextBlock::Paragraph(_)));
    }

    #[test]
    fn extracts_metadata_and_handles_dividers_lists_and_punctuation() {
        let raw = "\
书名：《夜航船》
作者：张岱
简介：一册古人的闲书。

========
第一章 闲话
访问 https://example.com:8080 查看数据，共 1,000 条，时间 12:30，进度 3.14......
- 第一条 **重点** 说明
- 第二条 `code` 示例
";
        let book = parse_txt_bytes("默认名".into(), raw.as_bytes());
        assert_eq!(book.title, "夜航船");
        assert_eq!(book.author.as_deref(), Some("张岱"));
        assert_eq!(book.chapters.len(), 2);
        assert!(matches!(
            &book.chapters[0].blocks[0],
            TextBlock::BlockQuote(_)
        ));
        assert!(matches!(
            &book.chapters[0].blocks[1],
            TextBlock::ThematicBreak
        ));

        let ch1 = &book.chapters[1];
        if let TextBlock::Paragraph(spans) = &ch1.blocks[1] {
            let txt = plain_text_of_spans(spans);
            assert!(txt.contains("https://example.com:8080"));
            assert!(txt.contains("1,000"));
            assert!(txt.contains("12:30"));
            assert!(txt.contains("3.14……"));
        } else {
            panic!("expected paragraph");
        }
        if let TextBlock::ListItem { marker, spans } = &ch1.blocks[2] {
            assert_eq!(marker, "•");
            assert!(spans.iter().any(|s| s.style.bold && s.text == "重点"));
        } else {
            panic!("expected list item");
        }
        if let TextBlock::ListItem { spans, .. } = &ch1.blocks[3] {
            assert!(spans.iter().any(|s| s.style.code && s.text == "code"));
        } else {
            panic!("expected second list item");
        }
    }

    #[test]
    fn oversized_unchaptered_txt_auto_splits() {
        let para =
            "这是一个用来测试超长无章节文本自动切分的段落，保证 Kindle 翻页依然顺滑流畅。\n\n";
        let big = para.repeat(700); // ~26k chars
        let book = parse_txt_bytes("长篇".into(), big.as_bytes());
        assert!(book.chapters.len() >= 2);
        assert!(book.chapters[0].title.contains("（1/"));
    }

    #[test]
    fn bomless_utf16_le_and_be_decode_chinese_cleanly() {
        let sample = "第一卷 山海\n第一章 启程\n正文内容。";
        let le_bytes: Vec<u8> = sample
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        let be_bytes: Vec<u8> = sample
            .encode_utf16()
            .flat_map(|u| u.to_be_bytes())
            .collect();
        assert_eq!(decode_txt_bytes(&le_bytes), sample);
        assert_eq!(decode_txt_bytes(&be_bytes), sample);
    }

    #[test]
    fn volume_and_chapter_headings_build_two_level_toc() {
        let txt = "第一卷 江南\n序幕文字。\n第一章 雨巷\n窗外有雨。\n第二章 晴昼\n云散天晴。\n";
        let book = parse_txt_bytes("测试".to_string(), txt.as_bytes());
        assert_eq!(book.chapters.len(), 3);
        assert_eq!(book.chapters[0].toc_level, 0);
        assert!(book.chapters[0].title.contains("第一卷"));
        assert_eq!(book.chapters[1].toc_level, 1);
        assert_eq!(book.chapters[2].toc_level, 1);
    }
}
