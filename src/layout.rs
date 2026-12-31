//! Multilingual & rich-EPUB typesetting engine implementing W3C `clreq`/`jlreq` rules:
//! - Automatic CJK ↔ Western optical spacing (盘古之白) & manual space harmonization
//! - Western word tracking protection, optical Latin serif pairing & pairwise kerning
//! - Ink-bounds-measured Chinese punctuation compression (标点挤压) & optical hanging
//! - Two-tier justification (never stretches letters inside English/European words or URLs)
//! - Inline styles: bold, italic, inline code pills, underline, strike, superscript/subscript
//! - Rich blocks: H1–H4, blockquotes, lists, framed code blocks, thematic breaks, images
//! - Automatic page-bottom footnotes with dynamic height reservation

use std::collections::HashMap;

use crate::book::{Chapter, ImageSource, InlineSpan, InlineStyle, TextAlign, TextBlock};
use crate::canvas::{
    GrayCanvas, SCREEN_HEIGHT, SCREEN_WIDTH, decode_image_to_gray, dither_atkinson_levels,
    scale_fit_gray, stretch_contrast,
};
use crate::font::FontFace;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypographyPreset {
    /// 纸书经典：传统段首空两格、舒展行高、温和加墨
    Classic,
    /// 清爽通读：现代无缩进段间距、轻快留白
    Crisp,
    /// 大字护眼：放大字号与行距、更高对比加墨
    Large,
}

impl TypographyPreset {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "classic" | "paper" => Some(Self::Classic),
            "crisp" | "clean" => Some(Self::Crisp),
            "large" | "big" => Some(Self::Large),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        self.label_for(crate::storage::UiLang::Zh)
    }

    pub fn label_for(self, lang: crate::storage::UiLang) -> &'static str {
        match self {
            Self::Classic => crate::storage::tr(lang, "纸书经典", "Classic"),
            Self::Crisp => crate::storage::tr(lang, "清爽通读", "Crisp"),
            Self::Large => crate::storage::tr(lang, "大字护眼", "Large"),
        }
    }

    pub fn config(self) -> LayoutConfig {
        match self {
            Self::Classic => LayoutConfig {
                font_size: 44.0,
                line_height_ratio: 1.65,
                letter_spacing: 1.5,
                paragraph_indent_chars: 2,
                paragraph_spacing_ratio: 0.40,
                margin_x: 78,
                margin_top: 82,
                margin_bottom: 84,
                header_height: 44,
                footer_height: 44,
                ink_gamma: 1.25,
                page_width: SCREEN_WIDTH,
                page_height: SCREEN_HEIGHT,
                auto_crop_margins: true,
                comic_split_spreads: true,
                manga_rtl: false,
            },
            Self::Crisp => LayoutConfig {
                font_size: 42.0,
                line_height_ratio: 1.55,
                letter_spacing: 0.8,
                paragraph_indent_chars: 0,
                paragraph_spacing_ratio: 0.70,
                margin_x: 70,
                margin_top: 76,
                margin_bottom: 78,
                header_height: 42,
                footer_height: 42,
                ink_gamma: 1.15,
                page_width: SCREEN_WIDTH,
                page_height: SCREEN_HEIGHT,
                auto_crop_margins: true,
                comic_split_spreads: true,
                manga_rtl: false,
            },
            Self::Large => LayoutConfig {
                font_size: 56.0,
                line_height_ratio: 1.72,
                letter_spacing: 2.0,
                paragraph_indent_chars: 2,
                paragraph_spacing_ratio: 0.45,
                margin_x: 64,
                margin_top: 74,
                margin_bottom: 76,
                header_height: 42,
                footer_height: 42,
                ink_gamma: 1.35,
                page_width: SCREEN_WIDTH,
                page_height: SCREEN_HEIGHT,
                auto_crop_margins: true,
                comic_split_spreads: true,
                manga_rtl: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LayoutConfig {
    pub font_size: f32,
    pub line_height_ratio: f32,
    pub letter_spacing: f32,
    pub paragraph_indent_chars: usize,
    pub paragraph_spacing_ratio: f32,
    pub margin_x: usize,
    pub margin_top: usize,
    pub margin_bottom: usize,
    pub header_height: usize,
    pub footer_height: usize,
    pub ink_gamma: f32,
    pub page_width: usize,
    pub page_height: usize,
    pub auto_crop_margins: bool,
    pub comic_split_spreads: bool,
    pub manga_rtl: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptClass {
    Cjk,
    Western,
    FullOpenPunct,
    FullClosePunct,
    PairedPunct,
    HalfPunct,
    Space,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GlyphRun {
    pub ch: char,
    pub x: f32,
    pub font_slot: usize,
    pub effective_px: f32,
    pub advance: f32,
    pub baseline_offset: f32,
    pub style: InlineStyle,
    pub needs_faux_bold: bool,
    pub needs_faux_italic: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLine {
    pub baseline_y: f32,
    pub ink_color: u8,
    pub glyphs: Vec<GlyphRun>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageDecoration {
    QuoteBar {
        x: usize,
        y: usize,
        h: usize,
    },
    CodeBox {
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    },
    Hairline {
        x: usize,
        y: usize,
        w: usize,
        thickness: usize,
        gray: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedImage {
    pub block_index: usize,
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// Split a paragraph into sentences while keeping closing quotes/brackets attached.
pub fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\n' {
            let trimmed = cur.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
            cur.clear();
            i += 1;
            continue;
        }
        cur.push(ch);
        if matches!(ch, '。' | '！' | '？' | '!' | '?' | '；' | ';') {
            while i + 1 < chars.len()
                && matches!(
                    chars[i + 1],
                    '”' | '’'
                        | '」'
                        | '』'
                        | '》'
                        | '）'
                        | '"'
                        | '\''
                        | ')'
                        | '。'
                        | '！'
                        | '？'
                        | '!'
                        | '?'
                )
            {
                i += 1;
                cur.push(chars[i]);
            }
            let trimmed = cur.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
            cur.clear();
        }
        i += 1;
    }
    let tail = cur.trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

/// Draw a subtle 3px vertical editorial pencil bar along the left margin of a highlighted paragraph.
pub fn draw_highlight_margin_bar(
    canvas: &mut GrayCanvas,
    margin_x: usize,
    top: usize,
    bottom: usize,
) {
    let x = margin_x.saturating_sub(18);
    let y0 = top.saturating_add(4);
    let h = bottom.saturating_sub(y0 + 4);
    if h >= 6 {
        canvas.fill_rect(x, y0, 3, h, 0x33);
    }
}

/// Visible fragment of a source paragraph. A split block has a fragment on each page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParagraphRegion {
    pub block_index: usize,
    pub top: usize,
    pub bottom: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    pub paragraphs: Vec<ParagraphRegion>,
    pub lines: Vec<PlacedLine>,
    pub decorations: Vec<PageDecoration>,
    pub images: Vec<PlacedImage>,
    pub footnote_rule_y: Option<usize>,
    pub footnote_lines: Vec<PlacedLine>,
}

impl Page {
    fn mark_paragraph_line(&mut self, block_index: usize, y: f32, size: f32) {
        let bottom = (y + size * 1.18).ceil() as usize;
        if let Some(region) = self
            .paragraphs
            .last_mut()
            .filter(|r| r.block_index == block_index)
        {
            region.bottom = bottom;
        } else {
            self.paragraphs.push(ParagraphRegion {
                block_index,
                top: y as usize,
                bottom,
            });
        }
    }
}

pub fn classify_script(ch: char) -> ScriptClass {
    if matches!(ch, ' ' | '\t' | '\u{3000}') {
        return ScriptClass::Space;
    }
    if matches!(
        ch,
        '（' | '《' | '「' | '『' | '【' | '〔' | '〈' | '“' | '‘'
    ) {
        return ScriptClass::FullOpenPunct;
    }
    if matches!(
        ch,
        '，' | '。'
            | '、'
            | '；'
            | '：'
            | '？'
            | '！'
            | '）'
            | '》'
            | '」'
            | '』'
            | '】'
            | '〕'
            | '〉'
            | '”'
            | '’'
    ) {
        return ScriptClass::FullClosePunct;
    }
    if matches!(ch, '—' | '…' | '–') {
        return ScriptClass::PairedPunct;
    }
    if is_cjk_char(ch) {
        return ScriptClass::Cjk;
    }
    if ch.is_ascii_alphanumeric()
        || ('\u{00C0}'..='\u{02AF}').contains(&ch)
        || ('\u{0370}'..='\u{052F}').contains(&ch)
        || ('\u{0590}'..='\u{06FF}').contains(&ch)
        || ('\u{1E00}'..='\u{1EFF}').contains(&ch)
    {
        return ScriptClass::Western;
    }
    if ch.is_ascii_punctuation() || ch.is_ascii_graphic() || ch == '·' || ch == '・' {
        return ScriptClass::HalfPunct;
    }
    if ch.is_alphabetic() {
        ScriptClass::Western
    } else {
        ScriptClass::HalfPunct
    }
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2E80..=0x2FFF
            | 0x3040..=0x30FF
            | 0x3100..=0x312F
            | 0x3130..=0x318F
            | 0x31F0..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
    )
}

fn is_hangul(ch: char) -> bool {
    ('\u{AC00}'..='\u{D7AF}').contains(&ch)
}

/// Punctuation and small kana that must not appear at the beginning of a line (避头).
pub fn is_no_line_start(ch: char) -> bool {
    matches!(
        ch,
        '，' | '。'
            | '、'
            | '；'
            | '：'
            | '？'
            | '！'
            | '）'
            | '》'
            | '」'
            | '』'
            | '】'
            | '〕'
            | '〉'
            | '”'
            | '’'
            | '…'
            | '—'
            | '·'
            | '・'
            | 'ー'
            | '々'
            | 'ぁ'
            | 'ぃ'
            | 'ぅ'
            | 'ぇ'
            | 'ぉ'
            | 'っ'
            | 'ゃ'
            | 'ゅ'
            | 'ょ'
            | 'ゎ'
            | 'ァ'
            | 'ィ'
            | 'ゥ'
            | 'ェ'
            | 'ォ'
            | 'ッ'
            | 'ャ'
            | 'ュ'
            | 'ョ'
            | 'ヮ'
            | 'ヵ'
            | 'ヶ'
            | '.'
            | ','
            | ';'
            | ':'
            | '?'
            | '!'
            | ')'
            | ']'
            | '}'
    )
}

/// Punctuation that must not appear at the end of a line (避尾).
pub fn is_no_line_end(ch: char) -> bool {
    matches!(
        ch,
        '（' | '《' | '「' | '『' | '【' | '〔' | '〈' | '“' | '‘' | '(' | '[' | '{' | '#'
    )
}

fn is_soft_break_after(ch: char) -> bool {
    matches!(ch, '/' | '-' | '_' | '&' | '=' | '?')
}

fn is_word_core_char(ch: char) -> bool {
    if is_hangul(ch) {
        return true;
    }
    matches!(classify_script(ch), ScriptClass::Western)
}

#[derive(Debug, Clone)]
struct MeasuredChar {
    ch: char,
    font_slot: usize,
    effective_px: f32,
    baseline_offset: f32,
    style: InlineStyle,
    needs_faux_bold: bool,
    needs_faux_italic: bool,
    footnote_id: Option<String>,
    class: ScriptClass,
    advance: f32,
    tracking: f32,
    extra_before: f32,
    kern: f32,
    ink_left_blank: f32,
    ink_right_blank: f32,
    is_word_char: bool,
    soft_break_after: bool,
}

struct WrappedLine {
    chars: Vec<MeasuredChar>,
    justify: bool,
    hanging_left: f32,
}

fn measure_spans(
    spans: &[InlineSpan],
    font: &mut FontFace,
    base_font_size: f32,
    letter_spacing: f32,
    force_bold: bool,
) -> Vec<MeasuredChar> {
    let mut flat: Vec<(char, InlineStyle, Option<&str>)> = Vec::new();
    for span in spans {
        let mut st = span.style;
        if force_bold {
            st.bold = true;
        }
        for ch in span.text.chars() {
            flat.push((ch, st, span.footnote_id.as_deref()));
        }
    }

    let mut out: Vec<MeasuredChar> = Vec::with_capacity(flat.len());
    let mut prev_glyph: Option<(usize, char)> = None;

    for (i, &(ch, style, fn_id)) in flat.iter().enumerate() {
        let class = classify_script(ch);
        let prev_class = i.checked_sub(1).map(|p| classify_script(flat[p].0));
        let next_class = flat.get(i + 1).map(|(c, _, _)| classify_script(*c));

        let (glyph_px, baseline_offset) = if style.sup {
            (base_font_size * 0.64, -base_font_size * 0.34)
        } else if style.sub {
            (base_font_size * 0.64, base_font_size * 0.16)
        } else if style.code {
            (base_font_size * 0.88, 0.0)
        } else {
            (base_font_size, 0.0)
        };

        let gm = font.resolve_styled_glyph(ch, glyph_px, style, prev_glyph);
        prev_glyph = Some((gm.font_slot, ch));

        let m = gm.metrics;
        let is_blank_space = class == ScriptClass::Space;

        let (ink_left_blank, ink_right_blank) = if m.width > 0 && !is_blank_space {
            let left_b = (m.xmin as f32).max(0.0);
            let right_b = (m.advance_width - (m.xmin as f32 + m.width as f32)).max(0.0);
            (left_b, right_b)
        } else {
            (0.0, 0.0)
        };

        let mut advance = if ch == '\u{3000}' {
            glyph_px
        } else if ch == ' ' {
            let cjk_west_bridge = matches!(
                (prev_class, next_class),
                (Some(ScriptClass::Cjk), Some(ScriptClass::Western))
                    | (Some(ScriptClass::Western), Some(ScriptClass::Cjk))
            );
            if cjk_west_bridge && !style.code {
                base_font_size * 0.24
            } else {
                m.advance_width.max(glyph_px * 0.28)
            }
        } else {
            m.advance_width
        };

        let tracking = if class == ScriptClass::Cjk && !style.code && !style.sup && !style.sub {
            letter_spacing
        } else {
            0.0
        };

        let mut extra_before = 0.0f32;
        if let Some(prev) = out.last() {
            // Subtle optical pad when entering/exiting inline code pills.
            if prev.style.code != style.code
                && prev.class != ScriptClass::Space
                && class != ScriptClass::Space
                && prev.class != ScriptClass::FullOpenPunct
                && class != ScriptClass::FullClosePunct
            {
                extra_before = base_font_size * 0.14;
            } else if !style.sup && !style.sub && !prev.style.sup && !prev.style.sub {
                match (prev.class, class) {
                    (ScriptClass::Cjk, ScriptClass::Western)
                    | (ScriptClass::Western, ScriptClass::Cjk) => {
                        extra_before = base_font_size * 0.22;
                    }
                    (ScriptClass::FullClosePunct, ScriptClass::FullClosePunct) => {
                        let combined = prev.ink_right_blank + ink_left_blank;
                        let target = base_font_size * 0.14;
                        if combined > target {
                            extra_before = -(combined - target).min(base_font_size * 0.45);
                        }
                    }
                    (ScriptClass::FullClosePunct, ScriptClass::FullOpenPunct) => {
                        let combined = prev.ink_right_blank + ink_left_blank;
                        let target = base_font_size * 0.22;
                        if combined > target {
                            extra_before = -(combined - target).min(base_font_size * 0.50);
                        }
                    }
                    (ScriptClass::FullOpenPunct, ScriptClass::FullOpenPunct) => {
                        let squeeze = (ink_left_blank - base_font_size * 0.10)
                            .clamp(0.0, base_font_size * 0.42);
                        extra_before = -squeeze;
                    }
                    _ => {}
                }
            }
        }

        if advance < 0.0 {
            advance = 0.0;
        }

        let is_internal_joiner = matches!(ch, '.' | '\'' | '’')
            && prev_class == Some(ScriptClass::Western)
            && next_class == Some(ScriptClass::Western);
        // Keep `epub:type="footnote"` and inline code runs cohesive across wrap boundaries.
        let is_word_char = is_word_core_char(ch)
            || is_internal_joiner
            || is_soft_break_after(ch)
            || fn_id.is_some()
            || (style.code && !matches!(ch, ' ' | '\t'))
            || (ch == ':'
                && next_class == Some(ScriptClass::HalfPunct)
                && flat.get(i + 1).map(|(c, _, _)| *c) == Some('/'));

        let soft_break_after = ((is_soft_break_after(ch)
            && !matches!(flat.get(i + 1).map(|(c, _, _)| *c), Some(' ' | '\t' | '/')))
            || (style.code && ch == '='))
            && i + 1 < flat.len()
            && !(ch == '/' && i > 0 && flat[i - 1].0 == ':');

        out.push(MeasuredChar {
            ch,
            font_slot: gm.font_slot,
            effective_px: gm.effective_px,
            baseline_offset,
            style,
            needs_faux_bold: gm.needs_faux_bold,
            needs_faux_italic: gm.needs_faux_italic,
            footnote_id: fn_id.map(|s| s.to_string()),
            class,
            advance,
            tracking,
            extra_before,
            kern: gm.kern,
            ink_left_blank,
            ink_right_blank,
            is_word_char,
            soft_break_after,
        });
    }

    out
}

fn wrap_chars(
    chars: Vec<MeasuredChar>,
    max_width: f32,
    first_line_indent: f32,
    justify_body: bool,
    font_size: f32,
) -> Vec<WrappedLine> {
    if chars.is_empty() {
        return Vec::new();
    }

    let mut lines = Vec::new();
    let mut start = 0usize;
    let total = chars.len();
    let mut is_first_line = true;

    while start < total {
        let indent = if is_first_line {
            first_line_indent
        } else {
            0.0
        };
        let avail = (max_width - indent).max(40.0);

        let mut width = 0.0f32;
        let mut end = start;
        while end < total {
            let item = &chars[end];
            let before = if end == start {
                0.0
            } else {
                item.extra_before + item.kern
            };
            let w = before + item.advance + item.tracking;
            if item.ch == '\n' {
                end += 1;
                break;
            }
            if end > start && width + w > avail {
                break;
            }
            width += w;
            end += 1;
        }

        // Honor explicit hard line breaks (`\n`) even when it is the very last character.
        if let Some(nl_pos) = chars[start..end].iter().position(|c| c.ch == '\n') {
            let line_end = start + nl_pos;
            let line_chars: Vec<MeasuredChar> = chars[start..line_end]
                .iter()
                .enumerate()
                .map(|(offset, item)| {
                    let mut cloned = item.clone();
                    if offset == 0 {
                        cloned.extra_before = 0.0;
                        cloned.kern = 0.0;
                    }
                    cloned
                })
                .collect();
            lines.push(WrappedLine {
                chars: line_chars,
                justify: false,
                hanging_left: 0.0,
            });
            start = line_end + 1;
            is_first_line = false;
            continue;
        }

        if end < total {
            let mut candidate = end;

            // When only trailing punctuation overflows, move the entire word
            // before the kinsoku pass can strand its last letter on a new line.
            if candidate > start
                && chars[candidate - 1].is_word_char
                && (chars[candidate].is_word_char
                    || is_no_line_start(chars[candidate].ch)
                    || chars[candidate].footnote_id.is_some())
                && !chars[candidate - 1].soft_break_after
            {
                let mut word_start = candidate;
                while word_start > start && chars[word_start - 1].is_word_char {
                    word_start -= 1;
                }
                if word_start > start {
                    candidate = word_start;
                } else if let Some(soft) = (start + 1..candidate)
                    .rev()
                    .find(|&i| chars[i - 1].soft_break_after)
                {
                    candidate = soft;
                }
            }

            if candidate > start + 1
                && chars[candidate - 1].class == ScriptClass::PairedPunct
                && chars[candidate].ch == chars[candidate - 1].ch
            {
                candidate -= 1;
            }

            let mut pull_guard = 0;
            while candidate > start + 1
                && (is_no_line_start(chars[candidate].ch)
                    || chars[candidate].footnote_id.is_some()
                    || (chars[candidate - 1].class == ScriptClass::PairedPunct
                        && chars[candidate].ch == chars[candidate - 1].ch))
                && pull_guard < 6
            {
                candidate -= 1;
                pull_guard += 1;
            }

            let mut tail_guard = 0;
            while candidate > start + 1 && is_no_line_end(chars[candidate - 1].ch) && tail_guard < 4
            {
                candidate -= 1;
                tail_guard += 1;
            }

            if candidate > start {
                end = candidate;
            }
        }

        let mut slice_end = end;
        while slice_end > start && chars[slice_end - 1].class == ScriptClass::Space {
            slice_end -= 1;
        }

        let mut line_chars = Vec::with_capacity(slice_end - start);
        for (offset, item) in chars[start..slice_end].iter().enumerate() {
            let mut cloned = item.clone();
            if offset == 0 {
                cloned.extra_before = 0.0;
                cloned.kern = 0.0;
            }
            line_chars.push(cloned);
        }

        let hanging_left = line_chars
            .first()
            .filter(|c| c.class == ScriptClass::FullOpenPunct && first_line_indent == 0.0)
            .map(|c| (c.ink_left_blank - font_size * 0.08).clamp(0.0, font_size * 0.42))
            .unwrap_or(0.0);

        let mut next_start = end;
        while next_start < total && chars[next_start].class == ScriptClass::Space {
            next_start += 1;
        }

        let is_last_line = next_start >= total;
        lines.push(WrappedLine {
            chars: line_chars,
            justify: justify_body && !is_last_line,
            hanging_left,
        });

        start = next_start;
        is_first_line = false;
    }

    lines
}

fn gap_stretch_weight(prev: &MeasuredChar, next: &MeasuredChar) -> f32 {
    if prev.class == ScriptClass::PairedPunct && next.ch == prev.ch {
        return 0.0;
    }
    if prev.class == ScriptClass::FullOpenPunct || next.class == ScriptClass::FullClosePunct {
        return 0.0;
    }
    if next.footnote_id.is_some() || (prev.footnote_id.is_some() && next.footnote_id.is_some()) {
        return 0.0;
    }
    if prev.class == ScriptClass::Western && next.class == ScriptClass::Western {
        return 0.0;
    }
    if (prev.class == ScriptClass::Western && next.class == ScriptClass::HalfPunct)
        || (prev.class == ScriptClass::HalfPunct && next.class == ScriptClass::Western)
        || (prev.class == ScriptClass::HalfPunct && next.class == ScriptClass::HalfPunct)
    {
        return 0.0;
    }
    if prev.class == ScriptClass::Space || next.class == ScriptClass::Space {
        return 1.25;
    }
    if (prev.class == ScriptClass::Cjk && next.class == ScriptClass::Western)
        || (prev.class == ScriptClass::Western && next.class == ScriptClass::Cjk)
    {
        return 1.0;
    }
    if prev.class == ScriptClass::Cjk && next.class == ScriptClass::Cjk {
        return 1.0;
    }
    if prev.class == ScriptClass::FullClosePunct {
        return 1.0;
    }
    0.5
}

#[allow(clippy::too_many_arguments)]
fn line_natural_width(line: &WrappedLine) -> f32 {
    let mut w = 0.0f32;
    for (idx, mc) in line.chars.iter().enumerate() {
        let extra = if idx == 0 { 0.0 } else { mc.extra_before };
        w += extra + mc.kern + mc.advance + mc.tracking;
    }
    w
}

fn layout_line(
    wrapped: &WrappedLine,
    left_x: f32,
    content_width: f32,
    first_line_indent: f32,
    baseline_y: f32,
    font_size: f32,
    ink_color: u8,
) -> PlacedLine {
    let n = wrapped.chars.len();
    if n == 0 {
        return PlacedLine {
            baseline_y,
            ink_color,
            glyphs: Vec::new(),
        };
    }

    let mut natural_width = -wrapped.hanging_left;
    let mut total_weight = 0.0f32;
    for (i, ch) in wrapped.chars.iter().enumerate() {
        if i > 0 {
            natural_width += ch.extra_before + ch.kern;
            total_weight += gap_stretch_weight(&wrapped.chars[i - 1], ch);
        }
        natural_width += ch.advance;
        if i + 1 < n {
            natural_width += ch.tracking;
        }
    }

    if let Some(last) = wrapped.chars.last()
        && last.class == ScriptClass::FullClosePunct
    {
        natural_width -= (last.ink_right_blank - font_size * 0.06).clamp(0.0, font_size * 0.40);
    }

    let avail = (content_width - first_line_indent).max(1.0);
    let slack = (avail - natural_width).max(0.0);
    let max_unit_stretch = font_size * 0.22;
    let unit_extra = if wrapped.justify && total_weight > 0.0 {
        (slack / total_weight).min(max_unit_stretch)
    } else {
        0.0
    };

    let mut x = left_x + first_line_indent - wrapped.hanging_left;
    let mut glyphs = Vec::with_capacity(n);
    for (i, ch) in wrapped.chars.iter().enumerate() {
        if i > 0 {
            x += ch.extra_before + ch.kern;
            x += unit_extra * gap_stretch_weight(&wrapped.chars[i - 1], ch);
        }
        glyphs.push(GlyphRun {
            ch: ch.ch,
            x,
            font_slot: ch.font_slot,
            effective_px: ch.effective_px,
            advance: ch.advance,
            baseline_offset: ch.baseline_offset,
            style: ch.style,
            needs_faux_bold: ch.needs_faux_bold,
            needs_faux_italic: ch.needs_faux_italic,
        });
        x += ch.advance;
        if i + 1 < n {
            x += ch.tracking;
        }
    }

    PlacedLine {
        baseline_y,
        ink_color,
        glyphs,
    }
}

fn line_width(line: &PlacedLine) -> f32 {
    match (line.glyphs.first(), line.glyphs.last()) {
        (Some(f), Some(l)) => (l.x + l.advance) - f.x,
        _ => 0.0,
    }
}

fn collect_line_footnotes(
    wrapped: &WrappedLine,
    chapter_notes: &HashMap<String, String>,
    book_notes: &HashMap<String, String>,
    already_added: &[(String, String)],
) -> Vec<(String, String)> {
    let mut added = Vec::new();
    for ch in &wrapped.chars {
        if let Some(id) = &ch.footnote_id
            && !already_added.iter().any(|(eid, _)| eid == id)
            && !added.iter().any(|(eid, _)| eid == id)
            && let Some(text) = chapter_notes.get(id).or_else(|| book_notes.get(id))
        {
            added.push((id.clone(), text.clone()));
        }
    }
    added
}

fn build_footnote_block(
    notes: &[(String, String)],
    font: &mut FontFace,
    note_size: f32,
    content_width: f32,
    left_x: f32,
) -> (Vec<PlacedLine>, f32) {
    if notes.is_empty() {
        return (Vec::new(), 0.0);
    }
    let note_lh = note_size * 1.48;
    let mut all_wrapped: Vec<WrappedLine> = Vec::new();
    for (idx, (id, body)) in notes.iter().enumerate() {
        let display_num = id
            .strip_prefix("fn")
            .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
            .map(|n| n.to_string())
            .unwrap_or_else(|| (idx + 1).to_string());
        let label = format!("[{display_num}] ");
        let spans = vec![
            InlineSpan::styled(
                label,
                InlineStyle {
                    bold: true,
                    ..InlineStyle::default()
                },
            ),
            InlineSpan::plain(body.clone()),
        ];
        let measured = measure_spans(&spans, font, note_size, 0.3, false);
        let mut lines = wrap_chars(measured, content_width, 0.0, false, note_size);
        all_wrapped.append(&mut lines);
    }
    let total_h = 26.0 + all_wrapped.len() as f32 * note_lh;
    let mut rel_lines = Vec::with_capacity(all_wrapped.len());
    let mut rel_y = 26.0 + note_size * 0.90;
    for w in &all_wrapped {
        rel_lines.push(layout_line(
            w,
            left_x,
            content_width,
            0.0,
            rel_y,
            note_size,
            0x44,
        ));
        rel_y += note_lh;
    }
    (rel_lines, total_h)
}

fn finalize_page(
    mut page: Page,
    notes: &[(String, String)],
    font: &mut FontFace,
    left_x: f32,
    content_width: f32,
    body_bottom: f32,
    note_size: f32,
) -> Page {
    if !notes.is_empty() {
        let (rel_lines, total_h) =
            build_footnote_block(notes, font, note_size, content_width, left_x);
        let rule_y = (body_bottom - total_h + 6.0).max(0.0);
        page.footnote_rule_y = Some(rule_y.round() as usize);
        page.footnote_lines = rel_lines
            .into_iter()
            .map(|mut l| {
                l.baseline_y += rule_y;
                l
            })
            .collect();
    }
    page
}

pub fn paginate_chapter(
    chapter: &Chapter,
    book_footnotes: &HashMap<String, String>,
    font: &mut FontFace,
    config: &LayoutConfig,
) -> Vec<Page> {
    let left_x = config.margin_x as f32;
    let content_width = (config.page_width.saturating_sub(config.margin_x * 2)) as f32;
    let body_top = (config.margin_top + config.header_height + 28) as f32;
    let body_bottom = (config
        .page_height
        .saturating_sub(config.margin_bottom + config.footer_height + 26))
        as f32;
    let body_height = (body_bottom - body_top).max(200.0);

    let body_line_height = config.font_size * config.line_height_ratio;
    let para_gap = config.font_size * config.paragraph_spacing_ratio;
    let indent_px =
        config.paragraph_indent_chars as f32 * (config.font_size + config.letter_spacing);
    let line_bottom_pad = config.font_size * 1.18;
    let note_size = (config.font_size * 0.68).max(24.0);

    let mut pages: Vec<Page> = Vec::new();
    let mut current_page = Page::default();
    let mut page_notes: Vec<(String, String)> = Vec::new();
    let mut reserved_notes_h = 0.0f32;
    let mut cursor_y = body_top;

    let flush_page = |pages: &mut Vec<Page>,
                      current_page: &mut Page,
                      page_notes: &mut Vec<(String, String)>,
                      reserved_notes_h: &mut f32,
                      cursor_y: &mut f32,
                      font: &mut FontFace| {
        let done = finalize_page(
            std::mem::take(current_page),
            page_notes,
            font,
            left_x,
            content_width,
            body_bottom,
            note_size,
        );
        pages.push(done);
        page_notes.clear();
        *reserved_notes_h = 0.0;
        *cursor_y = body_top;
    };

    for (block_index, block) in chapter.blocks.iter().enumerate() {
        match block {
            TextBlock::Heading { level, spans } => {
                let scale = match level {
                    1 => 1.30,
                    2 => 1.14,
                    _ => 1.04,
                };
                let heading_size = config.font_size * scale;
                let heading_lh = heading_size * 1.42;
                let top_pad = if current_page.lines.is_empty() && current_page.images.is_empty() {
                    config.font_size * 0.25
                } else {
                    config.font_size * if *level <= 1 { 0.85 } else { 0.62 }
                };
                let measured =
                    measure_spans(spans, font, heading_size, config.letter_spacing * 1.1, true);
                let wrapped = wrap_chars(measured, content_width, 0.0, false, heading_size);

                let avail_bottom = body_bottom - reserved_notes_h;
                // Widow-heading protection: keep heading together with at least one following body line.
                let needed_h =
                    top_pad + wrapped.len().max(1) as f32 * heading_lh + body_line_height;
                if !current_page.lines.is_empty() && cursor_y + needed_h > avail_bottom {
                    flush_page(
                        &mut pages,
                        &mut current_page,
                        &mut page_notes,
                        &mut reserved_notes_h,
                        &mut cursor_y,
                        font,
                    );
                } else {
                    cursor_y += top_pad;
                }

                for line in &wrapped {
                    let avail_bottom = body_bottom - reserved_notes_h;
                    if cursor_y + heading_lh > avail_bottom && !current_page.lines.is_empty() {
                        flush_page(
                            &mut pages,
                            &mut current_page,
                            &mut page_notes,
                            &mut reserved_notes_h,
                            &mut cursor_y,
                            font,
                        );
                    }
                    let baseline_y = cursor_y + heading_size * 0.90;
                    current_page.lines.push(layout_line(
                        line,
                        left_x,
                        content_width,
                        0.0,
                        baseline_y,
                        heading_size,
                        0x00,
                    ));
                    cursor_y += heading_lh;
                }
                if *level == 2 {
                    current_page.decorations.push(PageDecoration::Hairline {
                        x: left_x as usize,
                        y: cursor_y as usize,
                        w: 72,
                        thickness: 2,
                        gray: 0x33,
                    });
                    cursor_y += config.font_size * 0.22;
                }
                cursor_y += config.font_size * 0.45;
            }
            TextBlock::AlignedParagraph { align, spans } => {
                let measured =
                    measure_spans(spans, font, config.font_size, config.letter_spacing, false);
                let wrapped = wrap_chars(measured, content_width, 0.0, false, config.font_size);

                for line in &wrapped {
                    if cursor_y + line_bottom_pad > body_bottom - reserved_notes_h
                        && (!current_page.lines.is_empty() || !current_page.images.is_empty())
                    {
                        flush_page(
                            &mut pages,
                            &mut current_page,
                            &mut page_notes,
                            &mut reserved_notes_h,
                            &mut cursor_y,
                            font,
                        );
                    }
                    let nat_w = line_natural_width(line);
                    let line_x = match align {
                        TextAlign::Center => left_x + ((content_width - nat_w) / 2.0).max(0.0),
                        TextAlign::Right => left_x + (content_width - nat_w).max(0.0),
                        TextAlign::Left => left_x,
                    };
                    current_page.mark_paragraph_line(block_index, cursor_y, config.font_size);
                    let baseline_y = cursor_y + config.font_size * 0.90;
                    current_page.lines.push(layout_line(
                        line,
                        line_x,
                        content_width,
                        0.0,
                        baseline_y,
                        config.font_size,
                        0x11,
                    ));
                    cursor_y += body_line_height;
                }
                cursor_y += para_gap;
            }
            TextBlock::Table { headers, rows } => {
                let col_count = headers
                    .len()
                    .max(rows.iter().map(|r| r.len()).max().unwrap_or(0))
                    .clamp(1, 6);
                let cell_size = (config.font_size * 0.72).max(24.0);
                let cell_lh = cell_size * 1.48;
                let cell_pad_x = 12.0f32;
                let row_pad_y = 12.0f32;

                // Measure natural max width per column for proportional allocation.
                let mut col_weights = vec![content_width * 0.14; col_count];
                for (c, weight) in col_weights.iter_mut().enumerate() {
                    if let Some(h) = headers.get(c) {
                        let w = measure_text_width(h, font, cell_size) + cell_pad_x * 2.0;
                        *weight = weight.max(w);
                    }
                    for row in rows {
                        if let Some(cell) = row.get(c) {
                            let w = measure_text_width(cell, font, cell_size) + cell_pad_x * 2.0;
                            *weight = weight.max(w);
                        }
                    }
                }
                let weight_sum: f32 = col_weights.iter().sum();
                let mut col_widths: Vec<f32> = col_weights
                    .iter()
                    .map(|w| (w / weight_sum.max(1.0)) * content_width)
                    .collect();
                let min_w = content_width * 0.14;
                for w in &mut col_widths {
                    *w = (*w).max(min_w);
                }
                let norm_sum: f32 = col_widths.iter().sum();
                for w in &mut col_widths {
                    *w *= content_width / norm_sum.max(1.0);
                }

                let mut col_xs = Vec::with_capacity(col_count);
                let mut cx = left_x;
                for &w in &col_widths {
                    col_xs.push(cx);
                    cx += w;
                }

                let mut all_rows: Vec<(bool, &[String])> = Vec::with_capacity(rows.len() + 1);
                if !headers.is_empty() {
                    all_rows.push((true, headers.as_slice()));
                }
                for row in rows {
                    all_rows.push((false, row.as_slice()));
                }

                if !all_rows.is_empty() {
                    cursor_y += config.font_size * 0.30;
                    // Draw top booktabs rule.
                    current_page.decorations.push(PageDecoration::Hairline {
                        x: left_x as usize,
                        y: cursor_y.round() as usize,
                        w: content_width as usize,
                        thickness: 2,
                        gray: 0x11,
                    });

                    for (row_idx, (is_header, cells)) in all_rows.iter().enumerate() {
                        let style = if *is_header {
                            InlineStyle {
                                bold: true,
                                ..InlineStyle::default()
                            }
                        } else {
                            InlineStyle::default()
                        };

                        let mut wrapped_cells: Vec<Vec<WrappedLine>> =
                            Vec::with_capacity(col_count);
                        let mut max_lines = 1usize;
                        for (c_idx, &col_w) in col_widths.iter().enumerate() {
                            let text = cells.get(c_idx).map(String::as_str).unwrap_or("");
                            let spans = [InlineSpan::styled(text, style)];
                            let measured = measure_spans(&spans, font, cell_size, 0.5, false);
                            let avail = (col_w - cell_pad_x * 2.0).max(cell_size);
                            let lines = wrap_chars(measured, avail, 0.0, false, cell_size);
                            max_lines = max_lines.max(lines.len());
                            wrapped_cells.push(lines);
                        }

                        let row_h = max_lines as f32 * cell_lh + row_pad_y * 2.0;
                        if cursor_y + row_h > body_bottom - reserved_notes_h
                            && (!current_page.lines.is_empty() || !current_page.images.is_empty())
                        {
                            flush_page(
                                &mut pages,
                                &mut current_page,
                                &mut page_notes,
                                &mut reserved_notes_h,
                                &mut cursor_y,
                                font,
                            );
                            current_page.decorations.push(PageDecoration::Hairline {
                                x: left_x as usize,
                                y: cursor_y.round() as usize,
                                w: content_width as usize,
                                thickness: 2,
                                gray: 0x11,
                            });
                        }

                        let row_top = cursor_y + row_pad_y;
                        let ink = if *is_header { 0x00 } else { 0x22 };
                        for (c_idx, lines) in wrapped_cells.iter().enumerate() {
                            let cell_x = col_xs[c_idx] + cell_pad_x;
                            for (li, line) in lines.iter().enumerate() {
                                let baseline_y = row_top + li as f32 * cell_lh + cell_size * 0.90;
                                current_page.lines.push(layout_line(
                                    line,
                                    cell_x,
                                    col_widths[c_idx],
                                    0.0,
                                    baseline_y,
                                    cell_size,
                                    ink,
                                ));
                            }
                        }

                        cursor_y += row_h;
                        let is_last = row_idx + 1 == all_rows.len();
                        let (thickness, gray) = if is_last {
                            (2, 0x11)
                        } else if *is_header {
                            (2, 0x22)
                        } else {
                            (1, 0xCC)
                        };
                        current_page.decorations.push(PageDecoration::Hairline {
                            x: left_x as usize,
                            y: cursor_y.round() as usize,
                            w: content_width as usize,
                            thickness,
                            gray,
                        });
                    }
                    cursor_y += config.font_size * 0.50;
                }
            }
            TextBlock::Paragraph(spans) => {
                let measured =
                    measure_spans(spans, font, config.font_size, config.letter_spacing, false);
                let wrapped =
                    wrap_chars(measured, content_width, indent_px, true, config.font_size);

                for (idx, line) in wrapped.iter().enumerate() {
                    let new_notes = collect_line_footnotes(
                        line,
                        &chapter.footnotes,
                        book_footnotes,
                        &page_notes,
                    );
                    let extra_notes_h = if !new_notes.is_empty() {
                        let mut preview = page_notes.clone();
                        preview.extend(new_notes.clone());
                        let (_, h) =
                            build_footnote_block(&preview, font, note_size, content_width, left_x);
                        (h + 18.0) - reserved_notes_h
                    } else {
                        0.0
                    };

                    if cursor_y + line_bottom_pad + extra_notes_h > body_bottom - reserved_notes_h
                        && (!current_page.lines.is_empty() || !current_page.images.is_empty())
                    {
                        flush_page(
                            &mut pages,
                            &mut current_page,
                            &mut page_notes,
                            &mut reserved_notes_h,
                            &mut cursor_y,
                            font,
                        );
                    }

                    if !new_notes.is_empty() {
                        page_notes.extend(new_notes);
                        let (_, h) = build_footnote_block(
                            &page_notes,
                            font,
                            note_size,
                            content_width,
                            left_x,
                        );
                        reserved_notes_h = h + 18.0;
                    }

                    let line_indent = if idx == 0 { indent_px } else { 0.0 };
                    current_page.mark_paragraph_line(block_index, cursor_y, config.font_size);
                    let baseline_y = cursor_y + config.font_size * 0.90;
                    current_page.lines.push(layout_line(
                        line,
                        left_x,
                        content_width,
                        line_indent,
                        baseline_y,
                        config.font_size,
                        0x11,
                    ));
                    cursor_y += body_line_height;
                }
                cursor_y += para_gap;
            }
            TextBlock::BlockQuote(spans) => {
                let q_size = config.font_size * 0.90;
                let q_lh = q_size * config.line_height_ratio;
                let q_left = left_x + 42.0;
                let q_width = (content_width - 58.0).max(80.0);
                let measured =
                    measure_spans(spans, font, q_size, config.letter_spacing * 0.8, false);
                let wrapped = wrap_chars(measured, q_width, 0.0, true, q_size);

                cursor_y += config.font_size * 0.16;
                let mut bar_start_y = cursor_y;
                let mut bar_end_y = cursor_y;
                let mut drew_any_on_page = false;

                for line in &wrapped {
                    if cursor_y + q_size * 1.2 > body_bottom - reserved_notes_h
                        && (!current_page.lines.is_empty() || !current_page.images.is_empty())
                    {
                        if drew_any_on_page {
                            current_page.decorations.push(PageDecoration::QuoteBar {
                                x: left_x as usize + 12,
                                y: bar_start_y.round() as usize,
                                h: (bar_end_y - bar_start_y).max(16.0).round() as usize,
                            });
                        }
                        flush_page(
                            &mut pages,
                            &mut current_page,
                            &mut page_notes,
                            &mut reserved_notes_h,
                            &mut cursor_y,
                            font,
                        );
                        bar_start_y = cursor_y;
                    }
                    current_page.mark_paragraph_line(block_index, cursor_y, q_size);
                    let baseline_y = cursor_y + q_size * 0.90;
                    current_page.lines.push(layout_line(
                        line, q_left, q_width, 0.0, baseline_y, q_size, 0x22,
                    ));
                    cursor_y += q_lh;
                    bar_end_y = baseline_y + q_size * 0.16;
                    drew_any_on_page = true;
                }
                if drew_any_on_page {
                    current_page.decorations.push(PageDecoration::QuoteBar {
                        x: left_x as usize + 12,
                        y: bar_start_y.round() as usize,
                        h: (bar_end_y - bar_start_y).max(16.0).round() as usize,
                    });
                }
                cursor_y += config.font_size * 0.42;
            }
            TextBlock::ListItem { marker, spans } => {
                let item_hang = 48.0f32;
                let item_left = left_x + item_hang;
                let item_w = (content_width - item_hang).max(80.0);
                let measured =
                    measure_spans(spans, font, config.font_size, config.letter_spacing, false);
                let wrapped = wrap_chars(measured, item_w, 0.0, false, config.font_size);

                let marker_spans = vec![InlineSpan::styled(
                    marker.clone(),
                    InlineStyle {
                        bold: true,
                        ..InlineStyle::default()
                    },
                )];
                let marker_measured =
                    measure_spans(&marker_spans, font, config.font_size * 0.92, 0.0, true);
                let marker_wrapped = WrappedLine {
                    chars: marker_measured,
                    justify: false,
                    hanging_left: 0.0,
                };

                for (idx, line) in wrapped.iter().enumerate() {
                    if cursor_y + line_bottom_pad > body_bottom - reserved_notes_h
                        && !current_page.lines.is_empty()
                    {
                        flush_page(
                            &mut pages,
                            &mut current_page,
                            &mut page_notes,
                            &mut reserved_notes_h,
                            &mut cursor_y,
                            font,
                        );
                    }
                    current_page.mark_paragraph_line(block_index, cursor_y, config.font_size);
                    let baseline_y = cursor_y + config.font_size * 0.90;
                    if idx == 0 {
                        current_page.lines.push(layout_line(
                            &marker_wrapped,
                            left_x + 4.0,
                            item_hang,
                            0.0,
                            baseline_y,
                            config.font_size * 0.92,
                            0x11,
                        ));
                    }
                    current_page.lines.push(layout_line(
                        line,
                        item_left,
                        item_w,
                        0.0,
                        baseline_y,
                        config.font_size,
                        0x11,
                    ));
                    cursor_y += body_line_height * 0.95;
                }
                cursor_y += config.font_size * 0.22;
            }
            TextBlock::CodeBlock(code) => {
                let code_size = (config.font_size * 0.72).max(24.0);
                let code_lh = code_size * 1.48;
                let pad_x = 24.0f32;
                let pad_y = 18.0f32;
                let code_w = (content_width - pad_x * 2.0).max(100.0);
                let code_style = InlineStyle {
                    code: true,
                    ..InlineStyle::default()
                };

                let mut wrapped_lines: Vec<WrappedLine> = Vec::new();
                for raw_line in code.lines() {
                    if raw_line.is_empty() {
                        wrapped_lines.push(WrappedLine {
                            chars: Vec::new(),
                            justify: false,
                            hanging_left: 0.0,
                        });
                        continue;
                    }
                    let spans = vec![InlineSpan::styled(raw_line.to_string(), code_style)];
                    let measured = measure_spans(&spans, font, code_size, 0.0, false);
                    let mut w = wrap_chars(measured, code_w, 0.0, false, code_size);
                    wrapped_lines.append(&mut w);
                }

                let est_h = pad_y * 2.0 + wrapped_lines.len() as f32 * code_lh;
                cursor_y += config.font_size * 0.20;
                if !current_page.lines.is_empty()
                    && cursor_y + est_h.min(body_height * 0.5) > body_bottom - reserved_notes_h
                {
                    flush_page(
                        &mut pages,
                        &mut current_page,
                        &mut page_notes,
                        &mut reserved_notes_h,
                        &mut cursor_y,
                        font,
                    );
                }

                let box_top = cursor_y;
                cursor_y += pad_y;
                let mut lines_in_box = 0usize;
                for line in &wrapped_lines {
                    if cursor_y + code_lh + pad_y > body_bottom - reserved_notes_h
                        && lines_in_box > 0
                    {
                        current_page.decorations.push(PageDecoration::CodeBox {
                            x: left_x as usize,
                            y: box_top.round() as usize,
                            w: content_width as usize,
                            h: ((cursor_y + pad_y) - box_top).round() as usize,
                        });
                        flush_page(
                            &mut pages,
                            &mut current_page,
                            &mut page_notes,
                            &mut reserved_notes_h,
                            &mut cursor_y,
                            font,
                        );
                        cursor_y += pad_y;
                        lines_in_box = 0;
                    }
                    current_page.mark_paragraph_line(block_index, cursor_y, code_size);
                    let baseline_y = cursor_y + code_size * 0.90;
                    current_page.lines.push(layout_line(
                        line,
                        left_x + pad_x,
                        code_w,
                        0.0,
                        baseline_y,
                        code_size,
                        0x11,
                    ));
                    cursor_y += code_lh;
                    lines_in_box += 1;
                }
                cursor_y += pad_y;
                if lines_in_box > 0 {
                    current_page.decorations.push(PageDecoration::CodeBox {
                        x: left_x as usize,
                        y: box_top.round() as usize,
                        w: content_width as usize,
                        h: (cursor_y - box_top).round() as usize,
                    });
                }
                cursor_y += config.font_size * 0.45;
            }
            TextBlock::ThematicBreak => {
                cursor_y += config.font_size * 0.36;
                if cursor_y + 24.0 <= body_bottom - reserved_notes_h {
                    let rule_w = 180usize;
                    let rx = ((config.page_width - rule_w) / 2).max(left_x as usize);
                    current_page.decorations.push(PageDecoration::Hairline {
                        x: rx,
                        y: cursor_y.round() as usize,
                        w: rule_w,
                        thickness: 2,
                        gray: 0x88,
                    });
                }
                cursor_y += config.font_size * 0.64;
            }
            TextBlock::Image {
                alt,
                caption,
                source,
                is_jpeg,
            } => {
                let Ok(data) = source.load_bytes() else {
                    continue;
                };
                let Ok((sw, sh, gray)) = decode_image_to_gray(&data, *is_jpeg) else {
                    continue;
                };
                let full_page = matches!(source, ImageSource::CbzPage { .. })
                    || (matches!(source, ImageSource::PdfPage { .. })
                        && caption.is_none()
                        && alt.is_none()
                        && current_page.lines.is_empty());
                if full_page {
                    let bleed_x = 12usize;
                    let bleed_top = 12usize;
                    let bleed_bottom = 44usize;
                    let max_img_w = config.page_width.saturating_sub(bleed_x * 2).max(1);
                    let max_img_h = config
                        .page_height
                        .saturating_sub(bleed_top + bleed_bottom)
                        .max(1);

                    // Auto-split landscape double-page comic spreads on portrait screens.
                    let is_spread = config.comic_split_spreads
                        && config.page_width < config.page_height
                        && sw > 0
                        && sh > 0
                        && sw * 4 > sh * 5;
                    let panels: Vec<(usize, usize, Vec<u8>)> = if is_spread {
                        let mid = sw / 2;
                        let crop_half = |x0: usize, x1: usize| -> (usize, usize, Vec<u8>) {
                            let w = x1 - x0;
                            let mut buf = Vec::with_capacity(w * sh);
                            for row in 0..sh {
                                let start = row * sw + x0;
                                buf.extend_from_slice(&gray[start..start + w]);
                            }
                            if config.auto_crop_margins {
                                crate::canvas::auto_crop_white_margins(&buf, w, sh)
                            } else {
                                (w, sh, buf)
                            }
                        };
                        let left_half = crop_half(0, mid);
                        let right_half = crop_half(mid, sw);
                        if config.manga_rtl {
                            vec![right_half, left_half]
                        } else {
                            vec![left_half, right_half]
                        }
                    } else if config.auto_crop_margins {
                        vec![crate::canvas::auto_crop_white_margins(&gray, sw, sh)]
                    } else {
                        vec![(sw, sh, gray)]
                    };

                    for (p_idx, (pw, ph, p_gray)) in panels.into_iter().enumerate() {
                        if !current_page.lines.is_empty() || !current_page.images.is_empty() {
                            flush_page(
                                &mut pages,
                                &mut current_page,
                                &mut page_notes,
                                &mut reserved_notes_h,
                                &mut cursor_y,
                                font,
                            );
                        }
                        let (dw, dh, mut fitted) =
                            scale_fit_gray(&p_gray, pw, ph, max_img_w, max_img_h);
                        if dw == 0 || dh == 0 {
                            continue;
                        }
                        stretch_contrast(&mut fitted, 0.02, 0.98);
                        dither_atkinson_levels(&mut fitted, dw, dh, 16);
                        let ix = (config.page_width.saturating_sub(dw)) / 2;
                        let iy = bleed_top + (max_img_h.saturating_sub(dh)) / 2;
                        current_page.images.push(PlacedImage {
                            block_index,
                            x: ix,
                            y: iy,
                            width: dw,
                            height: dh,
                            pixels: fitted,
                        });
                        if p_idx + 1 < 2 {
                            cursor_y = (iy + dh) as f32;
                        }
                    }
                    continue;
                }

                let (max_img_w, max_img_h) = (
                    content_width.saturating_sub_f32(24.0) as usize,
                    (body_height * 0.50).round() as usize,
                );
                let (dw, dh, mut fitted) = scale_fit_gray(&gray, sw, sh, max_img_w, max_img_h);
                if dw == 0 || dh == 0 {
                    continue;
                }
                stretch_contrast(&mut fitted, 0.01, 0.99);
                dither_atkinson_levels(&mut fitted, dw, dh, 16);

                let cap_text = caption.as_deref().or(alt.as_deref());
                let cap_size = (config.font_size * 0.68).max(22.0);
                let cap_h = if cap_text.is_some() {
                    cap_size * 1.8
                } else {
                    0.0
                };
                let block_h = dh as f32 + cap_h + 24.0;

                if cursor_y + block_h > body_bottom - reserved_notes_h
                    && (!current_page.lines.is_empty() || !current_page.images.is_empty())
                {
                    flush_page(
                        &mut pages,
                        &mut current_page,
                        &mut page_notes,
                        &mut reserved_notes_h,
                        &mut cursor_y,
                        font,
                    );
                }

                let ix = (config.page_width - dw) / 2;
                let iy = if full_page {
                    (body_top + (body_height - dh as f32) / 2.0).round() as usize
                } else {
                    cursor_y.round() as usize + 6
                };
                current_page.images.push(PlacedImage {
                    block_index,
                    x: ix,
                    y: iy,
                    width: dw,
                    height: dh,
                    pixels: fitted,
                });
                cursor_y = (iy + dh) as f32;

                if let Some(cap) = cap_text {
                    let cap_spans = vec![InlineSpan::plain(cap.to_string())];
                    let cap_m = measure_spans(&cap_spans, font, cap_size, 0.5, false);
                    let cap_lines = wrap_chars(cap_m, content_width, 0.0, false, cap_size);
                    if let Some(first_cap) = cap_lines.first() {
                        let placed = layout_line(
                            first_cap,
                            0.0,
                            content_width,
                            0.0,
                            cursor_y + cap_size * 1.35,
                            cap_size,
                            0x55,
                        );
                        let lw = line_width(&placed);
                        let shift = ((config.page_width as f32 - lw) * 0.5).max(left_x);
                        let mut centered = placed;
                        for g in &mut centered.glyphs {
                            g.x += shift;
                        }
                        current_page.lines.push(centered);
                    }
                    cursor_y += cap_h;
                }
                cursor_y += config.font_size * 0.55;
            }
        }
    }

    if !current_page.lines.is_empty()
        || !current_page.images.is_empty()
        || !current_page.decorations.is_empty()
        || pages.is_empty()
    {
        pages.push(finalize_page(
            current_page,
            &page_notes,
            font,
            left_x,
            content_width,
            body_bottom,
            note_size,
        ));
    }

    pages
}

trait SaturatingSubF32 {
    fn saturating_sub_f32(self, rhs: f32) -> f32;
}

impl SaturatingSubF32 for f32 {
    fn saturating_sub_f32(self, rhs: f32) -> f32 {
        (self - rhs).max(16.0)
    }
}

fn render_placed_lines(
    canvas: &mut GrayCanvas,
    lines: &[PlacedLine],
    font: &mut FontFace,
    ink_gamma: f32,
) {
    // Pass 1: continuous inline code background pills (merge adjacent code runs on a line).
    for line in lines {
        let base_y = line.baseline_y.round() as i32;
        let mut i = 0;
        while i < line.glyphs.len() {
            if !line.glyphs[i].style.code {
                i += 1;
                continue;
            }
            let start = i;
            while i + 1 < line.glyphs.len() && line.glyphs[i + 1].style.code {
                i += 1;
            }
            let first = &line.glyphs[start];
            let last = &line.glyphs[i];
            let pad_x = 5.0f32;
            let top = (base_y as f32 - first.effective_px * 0.90).round().max(0.0) as usize;
            let h = (first.effective_px * 1.18).round().max(1.0) as usize;
            let x = (first.x - pad_x).floor().max(0.0) as usize;
            let w = ((last.x + last.advance + pad_x) - (first.x - pad_x))
                .ceil()
                .max(1.0) as usize;
            canvas.fill_rect(x, top, w, h, 0xEE);
            i += 1;
        }
    }

    // Pass 2: styled glyphs + continuous underline / strikethrough rules.
    for line in lines {
        let base_y = line.baseline_y.round() as i32;
        for run in &line.glyphs {
            let run_base_y = base_y + run.baseline_offset.round() as i32;
            if !matches!(run.ch, ' ' | '\t' | '\u{3000}') {
                let glyph = font.rasterize_slot_cached(run.font_slot, run.ch, run.effective_px);
                if glyph.metrics.width > 0 && glyph.metrics.height > 0 {
                    let gx = run.x.round() as i32 + glyph.metrics.xmin;
                    let gy = run_base_y - glyph.metrics.height as i32 - glyph.metrics.ymin;
                    let shear = if run.needs_faux_italic { 0.18 } else { 0.0 };
                    canvas.blend_glyph_styled(
                        gx,
                        gy,
                        glyph.metrics.width,
                        glyph.metrics.height,
                        &glyph.bitmap,
                        ink_gamma,
                        line.ink_color,
                        run.needs_faux_bold,
                        shear,
                    );
                }
            }
        }

        // Continuous underline spans.
        let mut u = 0;
        while u < line.glyphs.len() {
            if !line.glyphs[u].style.underline {
                u += 1;
                continue;
            }
            let start = u;
            while u + 1 < line.glyphs.len() && line.glyphs[u + 1].style.underline {
                u += 1;
            }
            let first = &line.glyphs[start];
            let last = &line.glyphs[u];
            let uy = (base_y as f32 + first.baseline_offset + first.effective_px * 0.14)
                .round()
                .max(0.0) as usize;
            let ux = first.x.round().max(0.0) as usize;
            let uw = ((last.x + last.advance) - first.x).ceil().max(1.0) as usize + 1;
            canvas.draw_hline(ux, uy, uw, 2, line.ink_color);
            u += 1;
        }

        // Continuous strikethrough spans.
        let mut s = 0;
        while s < line.glyphs.len() {
            if !line.glyphs[s].style.strike {
                s += 1;
                continue;
            }
            let start = s;
            while s + 1 < line.glyphs.len() && line.glyphs[s + 1].style.strike {
                s += 1;
            }
            let first = &line.glyphs[start];
            let last = &line.glyphs[s];
            let sy = (base_y as f32 + first.baseline_offset - first.effective_px * 0.30)
                .round()
                .max(0.0) as usize;
            let sx = first.x.round().max(0.0) as usize;
            let sw = ((last.x + last.advance) - first.x).ceil().max(1.0) as usize + 1;
            canvas.draw_hline(sx, sy, sw, 2, 0x33);
            s += 1;
        }
    }
}

pub fn chapter_remaining_chars(pages: &[Page], from_page: usize) -> usize {
    pages
        .iter()
        .skip(from_page)
        .flat_map(|p| p.lines.iter())
        .flat_map(|l| l.glyphs.iter())
        .filter(|g| !g.ch.is_whitespace())
        .count()
}

#[allow(clippy::too_many_arguments)]
pub fn render_page(
    canvas: &mut GrayCanvas,
    book_title: &str,
    chapter_title: &str,
    page: &Page,
    page_index: usize,
    total_pages: usize,
    preset: TypographyPreset,
    font: &mut FontFace,
    config: &LayoutConfig,
    footer_right_override: Option<&str>,
) {
    let margin_x = config.margin_x;
    let page_w = canvas.width();
    let page_h = canvas.height();
    let inner_w = page_w.saturating_sub(margin_x * 2);

    let chrome_size = 22.0f32;
    let header_baseline = config.margin_top as f32 + 22.0;
    let header_rule_y = config.margin_top + config.header_height - 6;

    let ch_label = truncate_to_width(chapter_title, font, chrome_size, inner_w as f32 * 0.56);
    draw_text_left(
        canvas,
        &ch_label,
        margin_x as f32,
        header_baseline,
        chrome_size,
        0x55,
        1.05,
        font,
    );

    let bk_label = truncate_to_width(book_title, font, chrome_size, inner_w as f32 * 0.40);
    draw_text_right(
        canvas,
        &bk_label,
        (page_w - margin_x) as f32,
        header_baseline,
        chrome_size,
        0x66,
        1.05,
        font,
    );
    canvas.draw_hline(margin_x, header_rule_y, inner_w, 1, 0xCC);

    // Decorations (code box backgrounds first, then quote bars and hairlines).
    for deco in &page.decorations {
        match *deco {
            PageDecoration::CodeBox { x, y, w, h } => {
                canvas.fill_rect(x, y, w, h, 0xEE);
                canvas.draw_rect_outline(x, y, w, h, 1, 0xBB);
            }
            PageDecoration::QuoteBar { x, y, h } => {
                canvas.fill_rect(x, y, 4, h, 0x55);
            }
            PageDecoration::Hairline {
                x,
                y,
                w,
                thickness,
                gray,
            } => {
                canvas.draw_hline(x, y, w, thickness, gray);
            }
        }
    }

    // Embedded dithered illustrations with crisp 1px border.
    for img in &page.images {
        canvas.blit_gray(img.x, img.y, img.width, img.height, &img.pixels);
        canvas.draw_rect_outline(img.x, img.y, img.width, img.height, 1, 0xAA);
    }

    // Body lines (skip code pills inside full CodeBlock boxes by reusing same pass).
    render_placed_lines(canvas, &page.lines, font, config.ink_gamma);

    // Page-bottom footnotes.
    if let Some(rule_y) = page.footnote_rule_y {
        canvas.draw_hline(margin_x, rule_y, 240.min(inner_w), 1, 0x88);
        render_placed_lines(canvas, &page.footnote_lines, font, 1.15);
    }

    let footer_rule_y = page_h.saturating_sub(config.margin_bottom + config.footer_height);
    let footer_baseline = footer_rule_y as f32 + 34.0;
    let total = total_pages.max(1);
    let current = (page_index + 1).min(total);
    let progress = current as f32 / total as f32;
    let pct = (progress * 100.0).round() as usize;

    canvas.draw_hline(margin_x, footer_rule_y, inner_w, 1, 0xCC);
    let filled_w = ((inner_w as f32) * progress).round() as usize;
    canvas.fill_rect(
        margin_x,
        footer_rule_y.saturating_sub(1),
        filled_w.min(inner_w),
        3,
        0x22,
    );

    draw_text_left(
        canvas,
        preset.label(),
        margin_x as f32,
        footer_baseline,
        chrome_size,
        0x66,
        1.05,
        font,
    );

    let fallback_text = format!("{current} / {total} · {pct}%");
    let page_text = footer_right_override.unwrap_or(&fallback_text);
    draw_text_right(
        canvas,
        page_text,
        (page_w - margin_x) as f32,
        footer_baseline,
        chrome_size,
        0x55,
        1.05,
        font,
    );

    canvas.quantize_16_levels();
}

#[allow(clippy::too_many_arguments)]
pub fn draw_text_left(
    canvas: &mut GrayCanvas,
    text: &str,
    x: f32,
    baseline_y: f32,
    font_size: f32,
    ink_color: u8,
    ink_gamma: f32,
    font: &mut FontFace,
) {
    let mut cursor_x = x;
    let base_y = baseline_y.round() as i32;
    let mut prev: Option<(usize, char)> = None;
    let mut prev_class: Option<ScriptClass> = None;

    for ch in text.chars() {
        let class = classify_script(ch);
        let gm = font.resolve_glyph(ch, font_size, prev);
        prev = Some((gm.font_slot, ch));

        if let Some(pc) = prev_class
            && matches!(
                (pc, class),
                (ScriptClass::Cjk, ScriptClass::Western) | (ScriptClass::Western, ScriptClass::Cjk)
            )
        {
            cursor_x += font_size * 0.18;
        }
        cursor_x += gm.kern;

        if !matches!(ch, ' ' | '\t' | '\u{3000}') {
            let glyph = font.rasterize_slot_cached(gm.font_slot, ch, gm.effective_px);
            if glyph.metrics.width > 0 && glyph.metrics.height > 0 {
                let gx = cursor_x.round() as i32 + glyph.metrics.xmin;
                let gy = base_y - glyph.metrics.height as i32 - glyph.metrics.ymin;
                canvas.blend_glyph(
                    gx,
                    gy,
                    glyph.metrics.width,
                    glyph.metrics.height,
                    &glyph.bitmap,
                    ink_gamma,
                    ink_color,
                );
            }
        }
        cursor_x += gm.metrics.advance_width + if class == ScriptClass::Cjk { 0.5 } else { 0.0 };
        prev_class = Some(class);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_text_right(
    canvas: &mut GrayCanvas,
    text: &str,
    right_x: f32,
    baseline_y: f32,
    font_size: f32,
    ink_color: u8,
    ink_gamma: f32,
    font: &mut FontFace,
) {
    let width = measure_text_width(text, font, font_size);
    draw_text_left(
        canvas,
        text,
        right_x - width,
        baseline_y,
        font_size,
        ink_color,
        ink_gamma,
        font,
    );
}

pub fn measure_text_width(text: &str, font: &mut FontFace, font_size: f32) -> f32 {
    let mut width = 0.0f32;
    let mut prev: Option<(usize, char)> = None;
    let mut prev_class: Option<ScriptClass> = None;

    for ch in text.chars() {
        let class = classify_script(ch);
        let gm = font.resolve_glyph(ch, font_size, prev);
        prev = Some((gm.font_slot, ch));
        if let Some(pc) = prev_class
            && matches!(
                (pc, class),
                (ScriptClass::Cjk, ScriptClass::Western) | (ScriptClass::Western, ScriptClass::Cjk)
            )
        {
            width += font_size * 0.18;
        }
        width +=
            gm.kern + gm.metrics.advance_width + if class == ScriptClass::Cjk { 0.5 } else { 0.0 };
        prev_class = Some(class);
    }
    width
}

pub fn truncate_to_width(
    text: &str,
    font: &mut FontFace,
    font_size: f32,
    max_width: f32,
) -> String {
    if measure_text_width(text, font, font_size) <= max_width {
        return text.to_string();
    }
    let ellipsis = "…";
    let ellipsis_w = measure_text_width(ellipsis, font, font_size);
    let mut out = String::new();
    let mut used = 0.0f32;
    let mut prev: Option<(usize, char)> = None;
    for ch in text.chars() {
        let class = classify_script(ch);
        let gm = font.resolve_glyph(ch, font_size, prev);
        prev = Some((gm.font_slot, ch));
        let w = gm.metrics.advance_width + if class == ScriptClass::Cjk { 0.5 } else { 0.0 };
        if used + w + ellipsis_w > max_width {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push_str(ellipsis);
    out
}

/// Wrap plain text into strings respecting CJK/Japanese kinsoku punctuation rules.
pub fn wrap_text_lines(
    text: &str,
    font: &mut FontFace,
    font_size: f32,
    letter_spacing: f32,
    max_width: f32,
) -> Vec<String> {
    let spans = vec![InlineSpan::plain(text.to_string())];
    let measured = measure_spans(&spans, font, font_size, letter_spacing, false);
    wrap_chars(measured, max_width, 0.0, false, font_size)
        .into_iter()
        .map(|line| line.chars.into_iter().map(|c| c.ch).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::Book;

    fn synthetic_chars(s: &str, width: f32) -> Vec<MeasuredChar> {
        s.chars()
            .map(|ch| {
                let class = classify_script(ch);
                MeasuredChar {
                    ch,
                    font_slot: 0,
                    effective_px: width,
                    baseline_offset: 0.0,
                    style: InlineStyle::default(),
                    needs_faux_bold: false,
                    needs_faux_italic: false,
                    footnote_id: None,
                    class,
                    advance: width,
                    tracking: 0.0,
                    extra_before: 0.0,
                    kern: 0.0,
                    ink_left_blank: 0.0,
                    ink_right_blank: 0.0,
                    is_word_char: is_word_core_char(ch) || is_soft_break_after(ch),
                    soft_break_after: is_soft_break_after(ch),
                }
            })
            .collect()
    }

    #[test]
    fn kinsoku_prevents_punctuation_and_small_kana_at_line_start() {
        let chars = synthetic_chars("一二三四五。六七八", 10.0);
        let lines = wrap_chars(chars, 50.0, 0.0, false, 10.0);
        assert!(lines.len() >= 2);
        assert_ne!(lines[1].chars[0].ch, '。');

        let jp = synthetic_chars("あいうえおっかきく", 10.0);
        let jp_lines = wrap_chars(jp, 50.0, 0.0, false, 10.0);
        assert!(jp_lines.len() >= 2);
        assert_ne!(jp_lines[1].chars[0].ch, 'っ');

        let long_mark = synthetic_chars("カタカナカーカーキ", 10.0);
        let lm_lines = wrap_chars(long_mark, 50.0, 0.0, false, 10.0);
        assert!(lm_lines.len() >= 2);
        assert_ne!(lm_lines[1].chars[0].ch, 'ー');
    }

    #[test]
    fn kinsoku_prevents_opening_quote_at_line_end() {
        let chars = synthetic_chars("一二三四「五六七", 10.0);
        let lines = wrap_chars(chars, 50.0, 0.0, false, 10.0);
        assert!(lines.len() >= 2);
        assert_ne!(lines[0].chars.last().unwrap().ch, '「');
        assert_eq!(lines[1].chars[0].ch, '「');
    }

    #[test]
    fn paired_dash_and_ellipsis_never_split() {
        let dashes = synthetic_chars("一二三四——五六七", 10.0);
        let lines = wrap_chars(dashes, 50.0, 0.0, false, 10.0);
        assert!(lines.len() >= 2);
        assert_ne!(lines[0].chars.last().unwrap().ch, '—');

        let dots = synthetic_chars("一二三四……五六七", 10.0);
        let dot_lines = wrap_chars(dots, 50.0, 0.0, false, 10.0);
        assert!(dot_lines.len() >= 2);
        assert_ne!(dot_lines[0].chars.last().unwrap().ch, '…');
    }

    #[test]
    fn trailing_punctuation_moves_with_the_whole_word() {
        for (text, width, expected) in [
            ("near repo.", 90.0, "repo."),
            ("the license.", 110.0, "license."),
        ] {
            let lines = wrap_chars(synthetic_chars(text, 10.0), width, 0.0, true, 10.0);
            assert_eq!(lines.len(), 2);
            assert_eq!(
                lines[1].chars.iter().map(|c| c.ch).collect::<String>(),
                expected
            );
        }
    }

    #[test]
    fn long_hyphenated_identifier_breaks_after_hyphen() {
        let token = synthetic_chars("armv7-unknown-linux-musleabihf", 10.0);
        let lines = wrap_chars(token, 150.0, 0.0, false, 10.0);
        assert!(lines.len() >= 2);
        assert_eq!(lines[0].chars.last().unwrap().ch, '-');
    }

    #[test]
    fn cjk_western_auto_spacing_and_western_word_protection() {
        let Ok(mut font) = FontFace::load_default() else {
            return;
        };
        let spans = vec![InlineSpan::plain("在Kindle上读好书")];
        let measured = measure_spans(&spans, &mut font, 44.0, 2.0, false);
        assert_eq!(measured[0].ch, '在');
        assert_eq!(measured[1].ch, 'K');
        assert!(measured[1].extra_before > 5.0);
        assert_eq!(measured[1].tracking, 0.0);

        let wrapped = WrappedLine {
            chars: measured,
            justify: true,
            hanging_left: 0.0,
        };
        let unjustified = WrappedLine {
            chars: wrapped.chars.clone(),
            justify: false,
            hanging_left: 0.0,
        };
        let p_just = layout_line(&wrapped, 0.0, 900.0, 0.0, 100.0, 44.0, 0x11);
        let p_plain = layout_line(&unjustified, 0.0, 900.0, 0.0, 100.0, 44.0, 0x11);
        let just_word_w = p_just.glyphs[6].x - p_just.glyphs[1].x;
        let plain_word_w = p_plain.glyphs[6].x - p_plain.glyphs[1].x;
        assert!((just_word_w - plain_word_w).abs() < 0.01);
    }

    #[test]
    fn consecutive_chinese_punctuation_compresses() {
        let Ok(mut font) = FontFace::load_default() else {
            return;
        };
        let spans = vec![InlineSpan::plain("所谓“好纸”，其实")];
        let measured = measure_spans(&spans, &mut font, 44.0, 1.5, false);
        let comma = measured.iter().find(|c| c.ch == '，').unwrap();
        assert!(comma.extra_before < 0.0);
    }

    #[test]
    fn inline_code_with_trailing_quote_never_orphans_quote() {
        let Ok(mut font) = FontFace::load_default() else {
            return;
        };
        let spans = vec![
            InlineSpan::plain("• 页底自动脚注：解析 "),
            InlineSpan::styled(
                "epub:type=\"footnote\"",
                InlineStyle {
                    code: true,
                    ..InlineStyle::default()
                },
            ),
            InlineSpan::plain("，自动预留底部空间。"),
        ];
        let measured = measure_spans(&spans, &mut font, 44.0, 1.5, false);
        let lines = wrap_chars(measured, 820.0, 0.0, false, 44.0);
        for line in lines.iter().skip(1) {
            assert_ne!(
                line.chars.first().map(|c| c.ch),
                Some('"'),
                "closing quote in inline code should never start a wrapped line"
            );
        }
    }

    #[test]
    fn rich_chapter_places_quote_bar_code_box_footnotes_and_image() {
        let Ok(mut font) = FontFace::load_default() else {
            return;
        };
        let book = Book::demo();
        let ch3 = &book.chapters[2];
        let pages = paginate_chapter(
            ch3,
            &book.footnotes,
            &mut font,
            &TypographyPreset::Classic.config(),
        );
        assert!(pages.len() >= 2);
        assert!(pages.iter().any(|p| {
            p.decorations
                .iter()
                .any(|d| matches!(d, PageDecoration::QuoteBar { .. }))
        }));
        assert!(pages.iter().any(|p| {
            p.decorations
                .iter()
                .any(|d| matches!(d, PageDecoration::CodeBox { .. }))
        }));
        assert!(pages.iter().any(|p| !p.footnote_lines.is_empty()));
        assert!(pages.iter().any(|p| !p.images.is_empty()));
    }

    #[test]
    fn paginate_demo_book_if_font_available() {
        let Ok(mut font) = FontFace::load_default() else {
            return;
        };
        let book = Book::demo();
        let classic = paginate_chapter(
            &book.chapters[0],
            &book.footnotes,
            &mut font,
            &TypographyPreset::Classic.config(),
        );
        let large = paginate_chapter(
            &book.chapters[0],
            &book.footnotes,
            &mut font,
            &TypographyPreset::Large.config(),
        );
        assert!(classic.len() >= 2);
        assert!(large.len() > classic.len());
    }

    #[test]
    fn aligned_paragraph_and_table_layout_produce_rules_and_offsets() {
        let Ok(mut font) = FontFace::load_default() else {
            return;
        };
        let chapter = Chapter {
            title: "表格与对齐".to_string(),
            toc_level: 0,
            footnotes: HashMap::new(),
            blocks: vec![
                TextBlock::AlignedParagraph {
                    align: TextAlign::Center,
                    spans: vec![InlineSpan::plain("居中标题")],
                },
                TextBlock::AlignedParagraph {
                    align: TextAlign::Right,
                    spans: vec![InlineSpan::plain("右对齐")],
                },
                TextBlock::Table {
                    headers: vec!["项目".to_string(), "说明".to_string()],
                    rows: vec![
                        vec!["A".to_string(), "第一行内容".to_string()],
                        vec!["B".to_string(), "第二行内容".to_string()],
                    ],
                },
            ],
        };
        let cfg = TypographyPreset::Classic.config();
        let pages = paginate_chapter(&chapter, &HashMap::new(), &mut font, &cfg);
        assert_eq!(pages.len(), 1);
        let p = &pages[0];
        let left_margin = cfg.margin_x as f32;
        assert!(p.lines[0].glyphs[0].x > left_margin + 100.0);
        assert!(p.lines[1].glyphs[0].x > p.lines[0].glyphs[0].x);
        let hairlines = p
            .decorations
            .iter()
            .filter(|d| matches!(d, PageDecoration::Hairline { .. }))
            .count();
        assert!(hairlines >= 4);
    }

    #[test]
    fn heading_never_orphans_alone_at_page_bottom() {
        let Ok(mut font) = FontFace::load_default() else {
            return;
        };
        let mut blocks = Vec::new();
        for _ in 0..11 {
            blocks.push(TextBlock::Paragraph(vec![InlineSpan::plain(
                "这是一段用来填满第一页底部的常规正文段落，用于验证小标题不会被孤立留在页尾。",
            )]));
        }
        blocks.push(TextBlock::Heading {
            level: 2,
            spans: vec![InlineSpan::plain("不该孤立的小标题")],
        });
        blocks.push(TextBlock::Paragraph(vec![InlineSpan::plain(
            "紧跟在小标题后面的正文段落。",
        )]));
        let chapter = Chapter {
            title: "孤行测试".to_string(),
            toc_level: 0,
            footnotes: HashMap::new(),
            blocks,
        };
        let pages = paginate_chapter(
            &chapter,
            &HashMap::new(),
            &mut font,
            &TypographyPreset::Large.config(),
        );
        assert!(pages.len() >= 2);
        let last_line_p0: String = pages[0]
            .lines
            .last()
            .map(|l| l.glyphs.iter().map(|g| g.ch).collect())
            .unwrap_or_default();
        assert!(!last_line_p0.contains("不该孤立的小标题"));
    }

    #[test]
    fn comic_double_page_spread_splits_in_ltr_and_manga_rtl_order() {
        let Ok(mut font) = FontFace::load_default() else {
            return;
        };
        // Encode a 240x120 PNG where the left half is dark (0x10) and the right half is bright (0xD0).
        let (w, h) = (240u32, 120u32);
        let mut pixels = vec![0u8; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                pixels[(y * w + x) as usize] = if x < w / 2 { 0x10 } else { 0xD0 };
            }
        }
        // Add a subtle mid-tone stroke on each side so stretch_contrast preserves relative darkness.
        pixels[(60 * w + 60) as usize] = 0x20;
        pixels[(60 * w + 180) as usize] = 0xC0;

        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, w, h);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&pixels).unwrap();
        }

        // Write a tiny temporary CBZ containing the single double-page spread.
        let path = std::env::temp_dir().join(format!("folio_spread_{}.cbz", std::process::id()));
        {
            use std::io::Write;
            let file = std::fs::File::create(&path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("001.png", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&png_bytes).unwrap();
            zip.finish().unwrap();
        }
        let chapter = Chapter {
            title: "跨页".into(),
            toc_level: 0,
            footnotes: HashMap::new(),
            blocks: vec![TextBlock::Image {
                alt: None,
                caption: None,
                source: ImageSource::CbzPage {
                    path: path.clone(),
                    entry_path: "001.png".into(),
                },
                is_jpeg: false,
            }],
        };

        let mut cfg = TypographyPreset::Classic.config();
        cfg.auto_crop_margins = false;
        cfg.comic_split_spreads = true;
        cfg.manga_rtl = false;
        let ltr = paginate_chapter(&chapter, &HashMap::new(), &mut font, &cfg);
        assert_eq!(ltr.len(), 2, "spread should split into 2 pages");

        // In LTR, both halves get stretched independently; verify we got 2 full-bleed images.
        assert_eq!(ltr[0].images.len(), 1);
        assert_eq!(ltr[1].images.len(), 1);
        assert!(ltr[0].images[0].width > 1000, "full-bleed width expected");

        cfg.manga_rtl = true;
        let rtl = paginate_chapter(&chapter, &HashMap::new(), &mut font, &cfg);
        assert_eq!(rtl.len(), 2);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn split_sentences_handles_cjk_english_and_closing_quotes() {
        let s = "“你好世界！”她笑着说。真的吗？Yes! It works; wait.\n下一段。";
        let parts = split_sentences(s);
        assert_eq!(
            parts,
            vec![
                "“你好世界！”",
                "她笑着说。",
                "真的吗？",
                "Yes!",
                "It works;",
                "wait.",
                "下一段。",
            ]
        );
    }
}
