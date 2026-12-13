//! Previews (S362, ADR 0126): what a document shows of itself, built by rule from its parsed text and
//! never by a model: its headings, its opening and closing paragraphs, its captions and the lines whose
//! dates stand out. Each is a range of characters in the parsed text, so a preview is always linked to
//! the full text and holds no word that is not the source's. A preview proves nothing about what it
//! leaves out: it is for skimming and for choosing where to read, never evidence.

use crate::chunk::heading_of;
use serde::{Deserialize, Serialize};

/// The rules' version: a change to what a preview takes is a new version, kept with what was built on it.
pub const PREVIEW_VERSION: u32 = 1;

/// The most characters taken from an opening or a closing paragraph (`assumption`).
const PARAGRAPH_CHARS: usize = 600;
/// The most characters taken from one caption or dated line.
const LINE_CHARS: usize = 240;
/// The most headings, captions and dated lines a preview holds, so a long document's preview stays short.
const HEADINGS_MOST: usize = 40;
const CAPTIONS_MOST: usize = 12;
const DATES_MOST: usize = 6;

/// What a range of a preview is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PreviewOf {
    Heading,
    Opening,
    Closing,
    Caption,
    Date,
}

/// One range of a preview: characters `start..end` of the parsed text, and a heading's level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewRange {
    pub of: PreviewOf,
    pub start: usize,
    pub end: usize,
    /// A heading's level, 1 the outermost; 0 for anything else.
    #[serde(default)]
    pub level: usize,
}

/// A document's preview: its ranges in the text's order, none inside another.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    pub ranges: Vec<PreviewRange>,
}

/// Characters `start..end` of `text`, none when the range runs past it or backwards.
pub fn slice_chars(text: &str, start: usize, end: usize) -> Option<&str> {
    if end < start {
        return None;
    }
    let mut at = text.char_indices().map(|(i, _)| i).chain([text.len()]);
    let from = at.nth(start)?;
    let to = if end == start {
        from
    } else {
        at.nth(end - start - 1)?
    };
    Some(&text[from..to])
}

impl Preview {
    /// The preview's own words: each range's text on a line of its own, in order, with `[…]` where
    /// the document goes on between two of them.
    pub fn words(&self, text: &str) -> String {
        let mut out = String::new();
        let mut last = 0;
        for r in &self.ranges {
            let Some(words) = slice_chars(text, r.start, r.end) else {
                continue;
            };
            let between = slice_chars(text, last, r.start).unwrap_or_default();
            if !out.is_empty() {
                out.push('\n');
                if between.chars().any(|c| !c.is_whitespace()) {
                    out.push_str("[…]\n");
                }
            }
            out.push_str(words);
            last = r.end;
        }
        out
    }

    /// The ranges that touch characters `start..end`: what a passage holds of its document's preview.
    pub fn within(&self, start: usize, end: usize) -> impl Iterator<Item = &PreviewRange> {
        self.ranges
            .iter()
            .filter(move |r| r.start < end && r.end > start)
    }

    /// Where the document's structure says to read whatever a skim scores (ADR 0126's floor): its
    /// opening, its closing, and the start of each section at its outermost level of heading.
    pub fn floors(&self) -> Vec<usize> {
        let top = self
            .ranges
            .iter()
            .filter(|r| r.of == PreviewOf::Heading)
            .map(|r| r.level)
            .min();
        self.ranges
            .iter()
            .filter(|r| match r.of {
                PreviewOf::Opening | PreviewOf::Closing => true,
                PreviewOf::Heading => Some(r.level) == top,
                _ => false,
            })
            .map(|r| r.start)
            .collect()
    }
}

/// A line of the text: its first character's place, and its words without the line's ending.
struct Line<'a> {
    start: usize,
    words: &'a str,
}

fn lines(text: &str) -> Vec<Line<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    for line in text.split('\n') {
        let chars = line.chars().count();
        out.push(Line {
            start: at,
            words: line.strip_suffix('\r').unwrap_or(line),
        });
        at += chars + 1;
    }
    out
}

/// A line's range without the space at its ends, cut at `most` characters; none for an empty line.
fn range_of(line: &Line<'_>, of: PreviewOf, level: usize, most: usize) -> Option<PreviewRange> {
    let lead = line.words.chars().take_while(|c| c.is_whitespace()).count();
    let kept = line.words.trim().chars().count().min(most);
    (kept > 0).then(|| PreviewRange {
        of,
        start: line.start + lead,
        end: line.start + lead + kept,
        level,
    })
}

/// Whether a line is a caption: `Table 3`, `Figure 2.1`, `Fig. 4`, `Chart 1` or `Exhibit 7` at its
/// start, under Markdown's marks.
fn is_caption(words: &str) -> bool {
    let w = words.trim_start_matches(['*', '_', ' ', '\t', '>']);
    ["Table ", "Figure ", "Fig. ", "Chart ", "Exhibit "]
        .iter()
        .any(|label| {
            w.strip_prefix(label)
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        })
}

/// Whether a line holds a date written out: `2026-02-24`, `24 February 2026` or `February 24, 2026`.
fn holds_a_date(words: &str) -> bool {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let bare = |w: &str| -> String {
        w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
            .to_lowercase()
    };
    let tokens: Vec<String> = words.split_whitespace().map(bare).collect();
    let year = |w: &str| w.len() == 4 && w.chars().all(|c| c.is_ascii_digit());
    let day = |w: &str| {
        let d = w.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        !d.is_empty() && d.len() <= 2 && d.chars().all(|c| c.is_ascii_digit())
    };
    let month = |w: &str| w.len() >= 3 && MONTHS.iter().any(|m| w.starts_with(m)) && w.len() <= 9;
    let iso = |w: &str| {
        let b = w.as_bytes();
        b.len() == 10
            && b[4] == b'-'
            && b[7] == b'-'
            && b.iter()
                .enumerate()
                .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    };
    tokens.iter().enumerate().any(|(i, w)| {
        iso(w)
            || (month(w)
                && tokens.get(i + 1).is_some_and(|n| year(n))
                && i > 0
                && day(&tokens[i - 1]))
            || (month(w)
                && tokens.get(i + 1).is_some_and(|n| day(n))
                && tokens.get(i + 2).is_some_and(|n| year(n)))
    })
}

/// A paragraph's range: the lines `from..to`, from the first one's first word, cut at
/// [`PARAGRAPH_CHARS`] characters.
fn paragraph(lines: &[Line<'_>], from: usize, to: usize, of: PreviewOf) -> Option<PreviewRange> {
    let first = range_of(&lines[from], of, 0, usize::MAX)?;
    let last = &lines[to - 1];
    let end = last.start + last.words.trim_end().chars().count();
    Some(PreviewRange {
        of,
        start: first.start,
        end: end.min(first.start + PARAGRAPH_CHARS),
        level: 0,
    })
}

/// Builds a document's preview from its parsed text, by rule.
pub fn preview(text: &str) -> Preview {
    let lines = lines(text);
    let blank = |l: &Line<'_>| l.words.trim().is_empty();
    let heading = |l: &Line<'_>| heading_of(l.words).map(|(level, _)| level);
    let mut found: Vec<PreviewRange> = Vec::new();
    for l in &lines {
        if let Some(level) = heading(l)
            && found.len() < HEADINGS_MOST
        {
            found.extend(range_of(l, PreviewOf::Heading, level, LINE_CHARS));
        }
    }
    // Paragraphs: runs of lines that are neither blank nor a heading.
    let mut paragraphs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if blank(&lines[i]) || heading(&lines[i]).is_some() {
            i += 1;
            continue;
        }
        let from = i;
        while i < lines.len() && !blank(&lines[i]) && heading(&lines[i]).is_none() {
            i += 1;
        }
        paragraphs.push((from, i));
    }
    if let Some(&(from, to)) = paragraphs.first() {
        found.extend(paragraph(&lines, from, to, PreviewOf::Opening));
    }
    if paragraphs.len() > 1 {
        let &(from, to) = paragraphs.last().expect("more than one");
        found.extend(paragraph(&lines, from, to, PreviewOf::Closing));
    }
    let mut captions = 0;
    let mut dates = 0;
    for l in &lines {
        if heading(l).is_some() {
            continue;
        }
        if captions < CAPTIONS_MOST && is_caption(l.words) {
            found.extend(range_of(l, PreviewOf::Caption, 0, LINE_CHARS));
            captions += 1;
        } else if dates < DATES_MOST && holds_a_date(l.words) {
            found.extend(range_of(l, PreviewOf::Date, 0, LINE_CHARS));
            dates += 1;
        }
    }
    // In the text's order, and none inside another: where two overlap, the one found first by the
    // order of the rules above stays (a heading, then the opening and closing, a caption, a date).
    let mut ranges: Vec<PreviewRange> = Vec::new();
    for r in found {
        if !ranges.iter().any(|k| r.start < k.end && r.end > k.start) {
            ranges.push(r);
        }
    }
    ranges.sort_by_key(|r| r.start);
    Preview { ranges }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "# Lamp Room gallery\r\n\r\nDate: 24 February 2026\r\n\r\nThe Steering Group met to settle the opening date of the gallery. Présent: Zoë, Jürgen and 明子 😀.\r\n\r\n## Furnace\r\n\r\nThe glass furnace failed on 9 February.\r\nTable 1: Works outstanding\r\n\r\n| Work | Due |\r\n| --- | --- |\r\n| Burner | late March |\r\n\r\n### Detail\r\n\r\nThe burner is on order.\r\n\r\n## Decision\r\n\r\nThe opening moves to Saturday 16 May 2026, the Group agreed.\r\n";

    /// S362, criterion 2: a preview is built by rule from headings, the opening and closing
    /// paragraphs, captions and dates, and each range is the full text's own characters there.
    #[test]
    fn a_preview_is_built_by_rule_and_each_range_is_the_texts_own_words() {
        let p = preview(NOTE);
        let said = |of: PreviewOf| -> Vec<&str> {
            p.ranges
                .iter()
                .filter(|r| r.of == of)
                .map(|r| slice_chars(NOTE, r.start, r.end).expect("in the text"))
                .collect()
        };
        assert_eq!(
            said(PreviewOf::Heading),
            [
                "# Lamp Room gallery",
                "## Furnace",
                "### Detail",
                "## Decision"
            ]
        );
        assert_eq!(said(PreviewOf::Opening), ["Date: 24 February 2026"]);
        assert_eq!(
            said(PreviewOf::Closing),
            ["The opening moves to Saturday 16 May 2026, the Group agreed."]
        );
        assert_eq!(said(PreviewOf::Caption), ["Table 1: Works outstanding"]);
        assert_eq!(
            said(PreviewOf::Date),
            ["The glass furnace failed on 9 February."; 0],
            "a day and a month with no year is no date that stands out"
        );
        // In order, none inside another, every one inside the text, and none of it a word the text
        // does not have: accents, a script of several bytes a character, an emoji and CRLF endings.
        let chars = NOTE.chars().count();
        for pair in p.ranges.windows(2) {
            assert!(pair[0].end <= pair[1].start, "{pair:?}");
        }
        for r in &p.ranges {
            assert!(r.start < r.end && r.end <= chars, "{r:?}");
            let words = slice_chars(NOTE, r.start, r.end).expect("a range of the text");
            assert_eq!(words, words.trim(), "no space at a range's ends");
        }
        // The preview's own words mark where the document goes on between two ranges.
        let words = p.words(NOTE);
        assert!(words.starts_with("# Lamp Room gallery\nDate: 24 February 2026\n[…]\n## Furnace"));
        assert!(!words.contains("Zoë"), "the second paragraph is not taken");
    }

    /// The floors a reading keeps whatever the skim says: the opening, the closing, and each section
    /// at the outermost level of heading the document has.
    #[test]
    fn the_floors_are_the_opening_the_closing_and_each_outermost_section() {
        let p = preview(NOTE);
        let at = |words: &str| NOTE[..NOTE.find(words).expect("there")].chars().count();
        assert_eq!(
            p.floors(),
            [
                at("# Lamp Room gallery"),
                at("Date: 24 February"),
                at("The opening moves")
            ]
        );
        // A text with no heading still has its opening and closing.
        let plain = "First paragraph, on 2026-02-24.\n\nMiddle.\n\nLast paragraph.";
        let p = preview(plain);
        assert_eq!(p.floors(), [0, at_plain(plain, "Last paragraph.")]);
        assert_eq!(preview("").ranges, []);
        assert_eq!(preview("One line only").floors(), [0]);
    }

    fn at_plain(text: &str, words: &str) -> usize {
        text[..text.find(words).expect("there")].chars().count()
    }

    #[test]
    fn a_long_paragraph_is_cut_and_a_dated_line_is_taken_once() {
        let long = "word ".repeat(400);
        let text = format!("{long}\n\nSigned on February 24, 2026 by the chair.\n\nEnd.");
        let p = preview(&text);
        let opening = &p.ranges[0];
        assert_eq!(
            (opening.of, opening.end - opening.start),
            (PreviewOf::Opening, PARAGRAPH_CHARS)
        );
        let dated: Vec<_> = p
            .ranges
            .iter()
            .filter(|r| r.of == PreviewOf::Date)
            .collect();
        assert_eq!(dated.len(), 1);
        assert_eq!(
            slice_chars(&text, dated[0].start, dated[0].end),
            Some("Signed on February 24, 2026 by the chair.")
        );
        assert_eq!(slice_chars("añb", 1, 2), Some("ñ"));
        assert_eq!(slice_chars("añb", 3, 3), Some(""));
        assert_eq!(slice_chars("añb", 2, 5), None);
    }
}
