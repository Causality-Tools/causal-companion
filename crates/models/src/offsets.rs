//! Where a span a model gave sits in the text, in the project's own unit (S359, Product/Models/System-One.md,
//! The interface). The project counts characters (a span of evidence is `start_char..end_char`); a host may
//! count characters, UTF-8 bytes or UTF-16 units. Offsets are translated here and nowhere else.
//!
//! A span is placed only where the text at its offsets, read in one of those units, equals the text the
//! model gave. It is never searched for elsewhere in the text: a span that is not where it says it is, in
//! any unit, is refused.

/// The unit a host counted a span's offsets in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unit {
    /// Unicode characters: the project's own unit, and the maker's reference's.
    Chars,
    /// UTF-8 bytes.
    Bytes,
    /// UTF-16 code units.
    Utf16,
}

impl Unit {
    /// Tried in this order: where the units agree (plain ASCII) the first is named.
    pub const ALL: [Unit; 3] = [Unit::Chars, Unit::Bytes, Unit::Utf16];

    pub fn words(self) -> &'static str {
        match self {
            Unit::Chars => "characters",
            Unit::Bytes => "UTF-8 bytes",
            Unit::Utf16 => "UTF-16 units",
        }
    }
}

/// A span placed in the text: its characters, and the unit its host counted in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub start: usize,
    pub end: usize,
    pub unit: Unit,
}

/// The character at which `unit` offset `at` falls, if it falls on a character's edge within the text.
fn to_chars(text: &str, at: usize, unit: Unit) -> Option<usize> {
    match unit {
        Unit::Chars => (at <= text.chars().count()).then_some(at),
        Unit::Bytes => text
            .is_char_boundary(at)
            .then(|| text[..at].chars().count()),
        Unit::Utf16 => {
            let mut units = 0;
            for (i, c) in text.chars().enumerate() {
                if units == at {
                    return Some(i);
                }
                if units > at {
                    return None;
                }
                units += c.len_utf16();
            }
            (units == at).then(|| text.chars().count())
        }
    }
}

/// The text's characters `start..end`.
pub fn slice(text: &str, start: usize, end: usize) -> Option<&str> {
    if start > end {
        return None;
    }
    let mut edges = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()));
    let from = edges.clone().nth(start)?;
    let to = edges.nth(end)?;
    text.get(from..to)
}

/// Places a span the model gave as `start..end` holding `said`: in the first unit in which the text there
/// equals `said`. None when it is empty, outside the text, or not the text's own words there in any unit.
pub fn place(text: &str, start: usize, end: usize, said: &str) -> Option<Placed> {
    if start >= end || said.is_empty() {
        return None;
    }
    Unit::ALL.into_iter().find_map(|unit| {
        let (s, e) = (to_chars(text, start, unit)?, to_chars(text, end, unit)?);
        (slice(text, s, e)? == said).then_some(Placed {
            start: s,
            end: e,
            unit,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_placed_in_characters() {
        let text = "Maria Keller signed for it.";
        let p = place(text, 0, 12, "Maria Keller").unwrap();
        assert_eq!((p.start, p.end, p.unit), (0, 12, Unit::Chars));
        assert_eq!(slice(text, p.start, p.end), Some("Maria Keller"));
    }

    /// S359: accents. "é" is one character, two bytes; a host counting bytes is translated.
    #[test]
    fn accents_are_translated_from_bytes() {
        let text = "Café Zoë paid José.";
        // In characters "José" is 14..18; in bytes 16..21.
        let chars = place(text, 14, 18, "José").unwrap();
        assert_eq!((chars.start, chars.end, chars.unit), (14, 18, Unit::Chars));
        let bytes = place(text, 16, 21, "José").unwrap();
        assert_eq!((bytes.start, bytes.end, bytes.unit), (14, 18, Unit::Bytes));
        assert_eq!(slice(text, 14, 18), Some("José"));
    }

    /// S359: emoji. One character, four bytes, two UTF-16 units.
    #[test]
    fn emoji_are_translated_from_bytes_and_utf16() {
        let text = "Paid 👍 by Ana.";
        // "Ana" is characters 10..13, bytes 13..16, UTF-16 units 11..14.
        for (start, end, unit) in [
            (10, 13, Unit::Chars),
            (13, 16, Unit::Bytes),
            (11, 14, Unit::Utf16),
        ] {
            let p = place(text, start, end, "Ana").unwrap();
            assert_eq!((p.start, p.end, p.unit), (10, 13, unit), "{unit:?}");
        }
        // An offset inside the emoji is on no character's edge.
        assert_eq!(to_chars(text, 6, Unit::Bytes), None);
        assert_eq!(to_chars(text, 6, Unit::Utf16), None);
    }

    /// S359: line endings. A carriage return and a line feed are two characters, and both count.
    #[test]
    fn line_endings_count_as_they_are() {
        let text = "Total\r\n£40\r\nPaid";
        let p = place(text, 7, 10, "£40").unwrap();
        assert_eq!((p.start, p.end), (7, 10));
        let across = place(text, 0, 10, "Total\r\n£40").unwrap();
        assert_eq!((across.start, across.end), (0, 10));
        // A host that dropped the carriage returns gives offsets that do not hold the text.
        assert_eq!(place(text, 6, 9, "£40"), None);
    }

    /// S359: repeats. The span stays where the model put it, never moved to another copy of the words.
    #[test]
    fn a_repeat_stays_where_it_was_put() {
        let text = "Ana paid. Ana left. Ana returned.";
        let second = place(text, 10, 13, "Ana").unwrap();
        assert_eq!((second.start, second.end), (10, 13));
        let third = place(text, 20, 23, "Ana").unwrap();
        assert_eq!((third.start, third.end), (20, 23));
    }

    /// S359: no match. Words that are in the text, but not at the offsets given, are refused; so are an
    /// empty span, one past the end and one that runs backwards.
    #[test]
    fn a_span_that_is_not_the_text_there_is_refused() {
        let text = "Ana paid. Ben left.";
        assert_eq!(place(text, 1, 4, "Ana"), None, "the words are elsewhere");
        assert_eq!(place(text, 0, 3, "Ann"), None, "not the text's words");
        assert_eq!(place(text, 3, 3, ""), None, "empty");
        assert_eq!(place(text, 4, 2, "na"), None, "backwards");
        assert_eq!(place(text, 16, 40, "left."), None, "past the end");
    }
}
