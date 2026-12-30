//! Turn physical lines into searchable paragraphs and reuse Folio's chapter rules.

use crate::book::{
    Chapter, ImageSource, InlineSpan, TextBlock, count_chapter_markers, reconstruct_chapters,
};
use crate::txt::{detect_heading, split_oversized_chapters};

use super::content::{Line, PageContent};

#[derive(Default)]
pub(super) struct Document {
    pages: Vec<Chapter>,
    cover: Option<ImageSource>,
    image_pages: usize,
    has_indents: bool,
}

impl Document {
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
            self.reflow(page.lines, &mut blocks);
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

    fn reflow(&mut self, lines: Vec<Line>, blocks: &mut Vec<TextBlock>) {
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
            let heading = !dense
                && !indented(&line.text)
                && !text
                    .split(['（', '('])
                    .next()
                    .unwrap_or("")
                    .contains(['，', '。'])
                && (detect_heading(text).is_some_and(|(level, _)| level == 1)
                    || (line.bold && matches!(text, "信息" | "简介")));
            if heading {
                blocks.push(TextBlock::Heading {
                    level: 1,
                    spans: vec![InlineSpan::plain(text)],
                });
            } else {
                // Reassemble a printed table of contents so the shared reconstructor
                // can remove it only if it finds real chapters later in the book.
                let continued = if dense {
                    previous_dense || (i == 1 && previous_width <= 8)
                } else if self.has_indents {
                    !indented(&line.text) && line.x <= left + 1.0
                } else {
                    !previous_dense
                        && line.x <= left + 1.0
                        && previous_width >= 16
                        && previous_width * 5 >= widest * 4
                };
                let previous = if blocks.is_empty() && self.has_indents && !dense {
                    self.pages.last_mut().and_then(|ch| ch.blocks.last_mut())
                } else {
                    blocks.last_mut()
                };
                if continued
                    && let Some(TextBlock::Paragraph(spans)) = previous
                    && let [span] = spans.as_mut_slice()
                    && span.text.len() < 24 * 1024
                {
                    join(&mut span.text, text);
                } else {
                    blocks.push(TextBlock::Paragraph(vec![InlineSpan::plain(text)]));
                }
            }
            previous_width = text.chars().count();
            previous_dense = dense;
        }
    }

    pub fn finish(mut self) -> (Vec<Chapter>, Option<ImageSource>) {
        // Keep the first scan when reading scans. A separate front cover on a
        // text book belongs on the standby screen, not in the chapter list.
        if self.cover.is_some() && self.image_pages == 1 && self.pages.len() > 1 {
            self.pages.remove(0);
            self.image_pages = 0;
        }
        let chapters = if self.image_pages == 0 {
            reconstruct_chapters(self.pages, false)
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
