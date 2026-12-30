//! Some converters emit CID 0 with ActualText for most CJK characters, but
//! leave one character per font untagged. A printed contents list and headings
//! in a different font can supply independent readings of the same titles.

use hayro_syntax::object::ObjectIdentifier;
use std::collections::{HashMap, HashSet};

use super::content::{Line, PageContent};
use crate::book::count_chapter_markers;

type Glyph = (char, Option<ObjectIdentifier>);

fn glyphs(line: &Line) -> impl Iterator<Item = Glyph> + '_ {
    let mut gaps = line.gaps.iter().peekable();
    line.text.char_indices().filter_map(move |(i, c)| {
        let id = gaps.next_if(|(pos, _)| *pos == i).map(|(_, id)| *id);
        (!c.is_whitespace()).then_some((c, id))
    })
}

fn numbered(entry: &[Glyph]) -> Option<(String, &[Glyph])> {
    let n = entry
        .iter()
        .take(10)
        .position(|(c, _)| "章回节".contains(*c))?;
    if n == 0 || !entry[..n].iter().all(|(c, _)| c.is_ascii_digit()) {
        return None;
    }
    Some((entry[..=n].iter().map(|g| g.0).collect(), &entry[n + 1..]))
}

pub(super) fn restore(pages: &mut [PageContent]) {
    let lines = pages.iter().flat_map(|p| &p.lines);
    if !lines.clone().any(|l| !l.gaps.is_empty()) {
        return;
    }
    let contents: Vec<_> = lines
        .clone()
        .take_while(|l| !(l.bold && l.text.trim().starts_with('第')))
        .filter(|l| count_chapter_markers(&l.text) >= 2)
        .flat_map(glyphs)
        .take(128 * 1024)
        .collect();
    let titles: HashMap<_, _> = contents
        .split(|g| g.0 == '第')
        .skip(1)
        .filter_map(numbered)
        .collect();
    if titles.is_empty() {
        return;
    }

    // Require at least three different chapter numbers, an exact match at
    // every other position, and no conflicting evidence for the font.
    let mut evidence: HashMap<ObjectIdentifier, (char, HashSet<String>)> = HashMap::new();
    for line in lines.filter(|l| l.bold && l.text.trim().starts_with('第') && l.text.len() <= 256)
    {
        let heading: Vec<_> = glyphs(line).skip(1).collect();
        let Some((key, title)) = numbered(&heading) else {
            continue;
        };
        let Some(other) = titles.get(&key) else {
            continue;
        };
        if other.len() != title.len() {
            continue;
        }
        let mut diff = title.iter().zip(other.iter()).filter(|(a, b)| a.0 != b.0);
        let candidate = match (diff.next(), diff.next()) {
            (Some(((_, Some(id)), (c, None)) | ((c, None), (_, Some(id)))), None) => (*id, *c),
            _ => continue,
        };
        let (id, c) = candidate;
        let (value, numbers) = evidence.entry(id).or_insert_with(|| (c, HashSet::new()));
        if *value != c {
            *value = char::REPLACEMENT_CHARACTER;
        }
        numbers.insert(key);
    }

    for line in pages.iter_mut().flat_map(|p| &mut p.lines) {
        for &(pos, id) in line.gaps.iter().rev() {
            if let Some((c @ '\u{3400}'..='\u{9fff}', numbers)) = evidence.get(&id)
                && numbers.len() >= 3
            {
                line.text.replace_range(
                    pos..pos + char::REPLACEMENT_CHARACTER.len_utf8(),
                    c.encode_utf8(&mut [0; 4]),
                );
            }
        }
    }
}
