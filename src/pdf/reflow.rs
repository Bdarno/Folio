//! Turn physical lines into searchable paragraphs and reuse Folio's chapter rules.
//! Supports academic papers & journals (two-column de-interleaving, running header/footer
//! stripping, title/abstract/section detection, bibliography entry splitting, inline figures,
//! and embedded PDF `/Outlines` bookmarks).

use std::collections::{HashMap, HashSet};

use crate::book::{
    Chapter, ImageSource, InlineSpan, TextBlock, count_chapter_markers, reconstruct_chapters,
};
use crate::txt::{detect_heading, split_oversized_chapters};

use super::PdfOutlineItem;
use super::content::{Line, PageContent};

pub(super) fn build_document(
    mut pages: Vec<PageContent>,
    outlines: &[PdfOutlineItem],
) -> (Vec<Chapter>, Option<ImageSource>) {
    let median_font = compute_median_font_size(&pages);
    let running_margins = collect_running_margins(&pages);
    if !running_margins.is_empty() {
        for page in &mut pages {
            let h = page.page_height.max(1.0);
            page.lines.retain(|l| {
                if !in_margin_band(l.y, h) {
                    return true;
                }
                let norm = normalize_margin_line(&l.text);
                !running_margins.contains(&norm) && !is_bare_page_number(l.text.trim())
            });
        }
    } else {
        for page in &mut pages {
            let h = page.page_height.max(1.0);
            page.lines
                .retain(|l| !in_margin_band(l.y, h) || !is_bare_page_number(l.text.trim()));
        }
    }

    let mut doc = Document::new(median_font);
    for (index, page) in pages.into_iter().enumerate() {
        doc.add_page(index + 1, page);
    }
    doc.finish(outlines)
}

fn in_margin_band(y: f32, page_height: f32) -> bool {
    if page_height <= 10.0 || y <= 0.0 {
        return false;
    }
    y <= page_height * 0.085 || y >= page_height * 0.915
}

fn normalize_margin_line(s: &str) -> String {
    let mut out = String::new();
    for ch in s.trim().chars() {
        if ch.is_ascii_digit() {
            if !out.ends_with('#') {
                out.push('#');
            }
        } else if !ch.is_whitespace() {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

fn is_bare_page_number(t: &str) -> bool {
    let stripped = t.trim().trim_matches(|c: char| {
        matches!(c, '-' | '—' | '–' | '·' | '|' | '[' | ']' | '(' | ')' | ' ')
    });
    if stripped.is_empty() {
        return false;
    }
    if stripped.len() <= 5 && stripped.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let lower = stripped.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("page ")
        && !rest.is_empty()
        && rest.trim().chars().all(|c| c.is_ascii_digit())
    {
        return true;
    }
    if let Some(rest) = stripped.strip_prefix('第')
        && let Some(num) = rest.strip_suffix('页')
        && !num.trim().is_empty()
        && num.trim().chars().all(|c| c.is_ascii_digit())
    {
        return true;
    }
    false
}

fn collect_running_margins(pages: &[PageContent]) -> HashSet<String> {
    if pages.len() < 4 {
        return HashSet::new();
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for page in pages {
        let h = page.page_height.max(1.0);
        let mut seen_this_page = HashSet::new();
        for l in &page.lines {
            if !in_margin_band(l.y, h) {
                continue;
            }
            let norm = normalize_margin_line(&l.text);
            if norm.chars().count() >= 3 && seen_this_page.insert(norm.clone()) {
                *counts.entry(norm).or_default() += 1;
            }
        }
    }
    let threshold = (pages.len() / 2).max(3);
    counts
        .into_iter()
        .filter(|(_, n)| *n >= threshold)
        .map(|(k, _)| k)
        .collect()
}

fn compute_median_font_size(pages: &[PageContent]) -> f32 {
    let mut sizes: Vec<f32> = pages
        .iter()
        .flat_map(|p| p.lines.iter())
        .filter(|l| l.font_size >= 4.0 && l.font_size <= 48.0 && l.text.chars().count() >= 10)
        .map(|l| l.font_size)
        .collect();
    if sizes.is_empty() {
        return 0.0;
    }
    sizes.sort_by(|a, b| a.total_cmp(b));
    sizes[sizes.len() / 2]
}

/// Reorder lines for two-column academic papers:
/// top spanning lines -> left column (top-down) -> right column (top-down) -> bottom spanning lines.
pub(super) fn order_page_lines(lines: Vec<Line>, page_width: f32) -> (Vec<Line>, bool) {
    if lines.len() < 8 || page_width < 200.0 {
        return (lines, false);
    }
    let mid = page_width * 0.5;
    let mut left: Vec<Line> = Vec::new();
    let mut right: Vec<Line> = Vec::new();
    let mut spanning: Vec<Line> = Vec::new();

    for line in lines {
        let est_w = line.text.chars().count() as f32 * line.font_size.max(9.0) * 0.45;
        let line_end = line.x + est_w;
        if line.x < mid - 18.0 && line_end > mid + 28.0 {
            spanning.push(line);
        } else if line.x < mid - 12.0 {
            left.push(line);
        } else {
            right.push(line);
        }
    }

    if left.len() < 4 || right.len() < 4 {
        let mut combined = spanning;
        combined.extend(left);
        combined.extend(right);
        combined.sort_by(|a, b| b.y.total_cmp(&a.y).then_with(|| a.x.total_cmp(&b.x)));
        return (combined, false);
    }

    let (l_min, l_max) = y_bounds(&left);
    let (r_min, r_max) = y_bounds(&right);
    let overlap = l_max.min(r_max) - l_min.max(r_min);
    let min_span = (l_max - l_min).min(r_max - r_min).max(1.0);
    if overlap <= 0.0 || overlap / min_span < 0.35 {
        let mut combined = spanning;
        combined.extend(left);
        combined.extend(right);
        combined.sort_by(|a, b| b.y.total_cmp(&a.y).then_with(|| a.x.total_cmp(&b.x)));
        return (combined, false);
    }

    left.sort_by(|a, b| b.y.total_cmp(&a.y));
    right.sort_by(|a, b| b.y.total_cmp(&a.y));
    let col_top = l_max.max(r_max);
    let mut top_span: Vec<Line> = Vec::new();
    let mut bot_span: Vec<Line> = Vec::new();
    for s in spanning {
        if s.y >= col_top - 4.0 {
            top_span.push(s);
        } else {
            bot_span.push(s);
        }
    }
    top_span.sort_by(|a, b| b.y.total_cmp(&a.y));
    bot_span.sort_by(|a, b| b.y.total_cmp(&a.y));

    let mut ordered =
        Vec::with_capacity(top_span.len() + left.len() + right.len() + bot_span.len());
    ordered.extend(top_span);
    ordered.extend(left);
    ordered.extend(right);
    ordered.extend(bot_span);
    (ordered, true)
}

fn y_bounds(lines: &[Line]) -> (f32, f32) {
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for l in lines {
        min_y = min_y.min(l.y);
        max_y = max_y.max(l.y);
    }
    (min_y, max_y)
}

fn detect_academic_heading(text: &str, bold: bool, font_size: f32, median: f32) -> Option<u8> {
    let t = text.trim();
    let chars = t.chars().count();
    if chars == 0 || chars > 90 {
        return None;
    }
    if t.ends_with(['。', '.', '；', ';', ',']) && !matches!(t, "Abstract." | "ABSTRACT.") {
        return None;
    }
    let lower = t.trim_end_matches('.').to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "abstract"
            | "introduction"
            | "background"
            | "related work"
            | "methodology"
            | "methods"
            | "experiments"
            | "experimental results"
            | "evaluation"
            | "results"
            | "discussion"
            | "conclusion"
            | "conclusions"
            | "references"
            | "bibliography"
            | "acknowledgments"
            | "acknowledgements"
            | "appendix"
            | "摘要"
            | "引言"
            | "绪论"
            | "相关工作"
            | "研究方法"
            | "实验结果"
            | "讨论"
            | "结论"
            | "结语"
            | "总结"
            | "参考文献"
            | "致谢"
            | "附录"
    ) {
        return Some(1);
    }
    let emphasized = bold || (median > 0.0 && font_size >= median * 1.07);
    if !emphasized {
        return None;
    }
    // Level-2 academic numbered subsection: e.g. `2.1 Related Work`, `1.2.3 Setup`, `A. Dataset`.
    if let Some((num, rest)) = t.split_once(' ')
        && !rest.trim().is_empty()
    {
        let num_clean = num.trim_end_matches('.');
        if num_clean.contains('.')
            && num_clean
                .split('.')
                .all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_digit()))
        {
            return Some(2);
        }
        if !num_clean.is_empty()
            && num_clean.chars().all(|c| c.is_ascii_digit())
            && num_clean.len() <= 2
            && rest.chars().next().is_some_and(|c| c.is_uppercase())
        {
            return Some(1);
        }
        if matches!(num, "I." | "II." | "III." | "IV." | "V." | "VI." | "VII.") {
            return Some(1);
        }
        if num.len() == 2
            && num.ends_with('.')
            && num.as_bytes()[0].is_ascii_uppercase()
            && rest.chars().next().is_some_and(|c| c.is_uppercase())
        {
            return Some(2);
        }
    }
    // Chinese academic numbering: `一、引言`, `二、方法`.
    if let Some((_, rest)) = t.split_once('、')
        && !rest.trim().is_empty()
        && chars <= 32
    {
        return Some(1);
    }
    None
}

fn is_bibliography_start(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('[') else {
        return false;
    };
    let Some((num, after)) = rest.split_once(']') else {
        return false;
    };
    !num.is_empty()
        && num.len() <= 4
        && num.chars().all(|c| c.is_ascii_digit())
        && !after.is_empty()
}

fn is_figure_caption(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.starts_with("fig.")
        || lower.starts_with("fig ")
        || lower.starts_with("figure ")
        || text.trim().starts_with("图 ")
        || text.trim().starts_with("图1")
        || text.trim().starts_with("图2")
        || text.trim().starts_with("图3")
        || text.trim().starts_with("图4")
        || text.trim().starts_with("图5")
        || text.trim().starts_with("图6")
        || text.trim().starts_with("图7")
        || text.trim().starts_with("图8")
        || text.trim().starts_with("图9")
}

#[derive(Default)]
pub(super) struct Document {
    pages: Vec<Chapter>,
    cover: Option<ImageSource>,
    image_pages: usize,
    has_indents: bool,
    median_font: f32,
    in_abstract: bool,
}

impl Document {
    pub fn new(median_font: f32) -> Self {
        Self {
            median_font,
            ..Self::default()
        }
    }

    pub fn add_page(&mut self, number: usize, page: PageContent) {
        let mut blocks = Vec::new();
        if page.lines.is_empty() {
            let Some(source) = page.image else { return };
            if number == 1 {
                self.cover = Some(source.clone());
            }
            self.image_pages += 1;
            blocks.push(TextBlock::Image {
                alt: None,
                caption: None,
                source,
                is_jpeg: true,
            });
        } else {
            let (ordered, is_two_col) = order_page_lines(page.lines, page.page_width);
            self.reflow(number, ordered, is_two_col, &mut blocks);
            // Preserve inline JPEG figures extracted from text/paper pages.
            if !page.images.is_empty() {
                let mut fig_captions: Vec<String> = blocks
                    .iter()
                    .filter_map(|b| b.plain_text())
                    .filter(|t| is_figure_caption(t))
                    .collect();
                fig_captions.reverse();
                for (src, is_jpeg) in page.images {
                    blocks.push(TextBlock::Image {
                        alt: None,
                        caption: fig_captions.pop(),
                        source: src,
                        is_jpeg,
                    });
                }
            }
        }
        if !blocks.is_empty() {
            self.pages.push(Chapter {
                title: format!("第 {number} 页"),
                toc_level: 0,
                blocks,
                footnotes: Default::default(),
            });
        }
    }

    fn reflow(
        &mut self,
        page_number: usize,
        lines: Vec<Line>,
        is_two_col: bool,
        blocks: &mut Vec<TextBlock>,
    ) {
        let left = lines.iter().map(|l| l.x).fold(f32::INFINITY, f32::min);
        let widest = lines
            .iter()
            .map(|l| l.text.chars().count())
            .max()
            .unwrap_or(0);
        let mut previous_width = 0;
        let mut previous_dense = false;
        self.has_indents |= lines.iter().any(|l| indented(&l.text));
        for (i, mut line) in lines.into_iter().enumerate() {
            line.text
                .retain(|c| !c.is_control() && !matches!(c, '\u{feff}' | '\u{200b}' | '\u{ad}'));
            let text = line.text.trim();
            if text.is_empty() {
                continue;
            }
            let dense = count_chapter_markers(text) >= 2;
            let is_paper_title = page_number == 1
                && i <= 2
                && self.median_font > 0.0
                && line.font_size >= self.median_font * 1.25
                && text.chars().count() <= 140;
            let acad_level = if !dense && !indented(&line.text) {
                detect_academic_heading(text, line.bold, line.font_size, self.median_font)
            } else {
                None
            };
            let heading_level = if is_paper_title {
                Some(1)
            } else if let Some(lv) = acad_level {
                Some(lv)
            } else if !dense
                && !indented(&line.text)
                && !text
                    .split(['（', '('])
                    .next()
                    .unwrap_or("")
                    .contains(['，', '。'])
                && (detect_heading(text).is_some_and(|(level, _)| level == 1)
                    || (line.bold && matches!(text, "信息" | "简介")))
            {
                Some(1)
            } else {
                None
            };

            if let Some(level) = heading_level {
                let lower = text.trim_end_matches('.').to_ascii_lowercase();
                self.in_abstract = matches!(lower.as_str(), "abstract" | "摘要");
                blocks.push(TextBlock::Heading {
                    level,
                    spans: vec![InlineSpan::plain(text)],
                });
            } else if is_bibliography_start(text) {
                self.in_abstract = false;
                blocks.push(TextBlock::Paragraph(vec![InlineSpan::plain(text)]));
            } else {
                let is_keywords = {
                    let lower = text.to_ascii_lowercase();
                    lower.starts_with("keywords")
                        || lower.starts_with("index terms")
                        || text.starts_with("关键词")
                };
                if is_keywords {
                    self.in_abstract = false;
                }
                // Reassemble a printed table of contents so the shared reconstructor
                // can remove it only if it finds real chapters later in the book.
                let continued = !is_keywords
                    && if dense {
                        previous_dense || (i == 1 && previous_width <= 8)
                    } else if is_two_col {
                        !previous_dense
                            && previous_width >= 18
                            && !matches!(blocks.last(), Some(TextBlock::Heading { .. }))
                    } else if self.has_indents {
                        !indented(&line.text) && line.x <= left + 1.0
                    } else {
                        !previous_dense
                            && line.x <= left + 1.0
                            && previous_width >= 16
                            && previous_width * 5 >= widest * 4
                    };
                let previous = if blocks.is_empty() && self.has_indents && !dense && !is_two_col {
                    self.pages.last_mut().and_then(|ch| ch.blocks.last_mut())
                } else {
                    blocks.last_mut()
                };
                if continued
                    && let Some(TextBlock::Paragraph(spans) | TextBlock::BlockQuote(spans)) =
                        previous
                    && let [span] = spans.as_mut_slice()
                    && span.text.len() < 24 * 1024
                {
                    join(&mut span.text, text);
                } else if self.in_abstract {
                    blocks.push(TextBlock::BlockQuote(vec![InlineSpan::plain(text)]));
                } else {
                    blocks.push(TextBlock::Paragraph(vec![InlineSpan::plain(text)]));
                }
            }
            previous_width = text.chars().count();
            previous_dense = dense;
        }
    }

    pub fn finish(mut self, outlines: &[PdfOutlineItem]) -> (Vec<Chapter>, Option<ImageSource>) {
        // Keep the first scan when reading scans. A separate front cover on a
        // text book belongs on the standby screen, not in the chapter list.
        if self.cover.is_some() && self.image_pages == 1 && self.pages.len() > 1 {
            self.pages.remove(0);
            self.image_pages = 0;
        }
        // Apply embedded PDF /Outlines bookmark tree when valid.
        let mut outlines_applied = false;
        if outlines.len() >= 2 && self.image_pages == 0 {
            let mut by_page: HashMap<usize, &PdfOutlineItem> = HashMap::new();
            for item in outlines {
                if item.page_index < self.pages.len() {
                    by_page.entry(item.page_index).or_insert(item);
                }
            }
            if by_page.len() >= 2 {
                let mut grouped: Vec<Chapter> = Vec::new();
                for (p_idx, ch) in self.pages.drain(..).enumerate() {
                    if let Some(mark) = by_page.get(&p_idx) {
                        grouped.push(Chapter {
                            title: mark.title.clone(),
                            toc_level: mark.level.min(2),
                            blocks: ch.blocks,
                            footnotes: ch.footnotes,
                        });
                    } else if let Some(last) = grouped.last_mut() {
                        last.blocks.extend(ch.blocks);
                    } else {
                        grouped.push(ch);
                    }
                }
                self.pages = grouped;
                outlines_applied = true;
            }
        }

        let chapters = if self.image_pages == 0 {
            reconstruct_chapters(self.pages, outlines_applied)
        } else {
            // One image per chapter keeps the pagination cache bounded.
            self.pages
        };
        (split_oversized_chapters(chapters), self.cover)
    }
}

fn indented(s: &str) -> bool {
    s.starts_with('\u{3000}') || s.starts_with("  ")
}

fn join(paragraph: &mut String, next: &str) {
    if paragraph.ends_with('-') && next.starts_with(|c: char| c.is_ascii_lowercase()) {
        paragraph.pop();
    } else if (paragraph.ends_with(|c: char| c.is_ascii_alphanumeric() || ",.!?:;".contains(c))
        && next.starts_with(|c: char| c.is_ascii_alphanumeric()))
        || (paragraph.ends_with(',') && paragraph.contains(", "))
    {
        paragraph.push(' ');
    }
    paragraph.push_str(next);
}
