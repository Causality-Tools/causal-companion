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
    place_in(text, start, end, said, None)
}

/// [`place`] for a host whose unit is known (S364): only that unit is tried. Where the same words
/// come more than once, a span counted in bytes can be another occurrence's place in characters;
/// with the unit known, a repeat stays where its host put it.
pub fn place_in(
    text: &str,
    start: usize,
    end: usize,
    said: &str,
    unit: Option<Unit>,
) -> Option<Placed> {
    if start >= end || said.is_empty() {
        return None;
    }
    let try_in = |unit: Unit| {
        let (s, e) = (to_chars(text, start, unit)?, to_chars(text, end, unit)?);
        (slice(text, s, e)? == said).then_some(Placed {
            start: s,
            end: e,
            unit,
        })
    };
    match unit {
        Some(unit) => try_in(unit),
        None => Unit::ALL.into_iter().find_map(try_in),
    }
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

    /// The offsets of `said`'s occurrence number `nth` in `text`, as a host counting in `unit` gives
    /// them.
    fn at(text: &str, said: &str, nth: usize, unit: Unit) -> (usize, usize) {
        let (byte, _) = text.match_indices(said).nth(nth).expect("it is there");
        let count = |s: &str| match unit {
            Unit::Chars => s.chars().count(),
            Unit::Bytes => s.len(),
            Unit::Utf16 => s.encode_utf16().count(),
        };
        (count(&text[..byte]), count(&text[..byte + said.len()]))
    }

    /// S364: text of several bytes a character. Each script's span is placed from each unit, at the
    /// same characters.
    #[test]
    fn text_of_several_bytes_a_character_is_translated_from_every_unit() {
        let text = "議事録: 田中さんは開館を延期すると決めた。Решение принял Иван. القرار اتخذته ليلى. 👩‍🔬 signed.";
        for said in ["田中さん", "Иван", "ليلى", "👩‍🔬", "signed"] {
            let chars = at(text, said, 0, Unit::Chars);
            for unit in Unit::ALL {
                let (start, end) = at(text, said, 0, unit);
                let p = place_in(text, start, end, said, Some(unit)).expect(said);
                assert_eq!((p.start, p.end), chars, "{said} from {unit:?}");
                assert_eq!(slice(text, p.start, p.end), Some(said));
            }
        }
    }

    /// S364: overlaps. Two spans that share words are each placed where they are, neither moved nor
    /// joined.
    #[test]
    fn spans_that_overlap_are_each_placed_where_they_are() {
        let text = "Zoë decided to postpone the opening because the furnace failed.";
        let whole = "decided to postpone the opening";
        let inner = "postpone the opening because the furnace failed";
        for unit in Unit::ALL {
            let (a, b) = (at(text, whole, 0, unit), at(text, inner, 0, unit));
            let first = place_in(text, a.0, a.1, whole, Some(unit)).unwrap();
            let second = place_in(text, b.0, b.1, inner, Some(unit)).unwrap();
            assert!(second.start < first.end && first.start < second.start);
            assert_eq!(slice(text, first.start, first.end), Some(whole));
            assert_eq!(slice(text, second.start, second.end), Some(inner));
        }
    }

    /// S364: a long input. A span near the end of a long text with accents throughout is placed from
    /// every unit, and an offset one off is refused.
    #[test]
    fn a_span_far_into_a_long_text_is_placed() {
        let mut text = "Café Zoë noted the brackets in bay 12. ".repeat(4_000);
        text.push_str("Then Maria Keller signed.");
        assert!(text.chars().count() > 150_000);
        let chars = at(&text, "Maria Keller", 0, Unit::Chars);
        for unit in Unit::ALL {
            let (start, end) = at(&text, "Maria Keller", 0, unit);
            let p = place_in(&text, start, end, "Maria Keller", Some(unit)).unwrap();
            assert_eq!((p.start, p.end), chars, "{unit:?}");
            assert_eq!(
                place_in(&text, start + 1, end + 1, "Maria Keller", Some(unit)),
                None
            );
        }
    }

    /// S364: a repeat, where the units disagree. A span counted in bytes can be the place, in
    /// characters, of another occurrence of the same words; with the host's unit known the span stays
    /// where its host put it, and with it unknown that is said by the unit returned.
    #[test]
    fn with_the_units_known_a_repeat_is_not_taken_for_another() {
        let text = "ééé ab ab ab";
        // The first "ab" in bytes is 7..9; read as characters, 7..9 is the second "ab".
        assert_eq!(at(text, "ab", 0, Unit::Bytes), (7, 9));
        assert_eq!(at(text, "ab", 1, Unit::Chars), (7, 9));
        let known = place_in(text, 7, 9, "ab", Some(Unit::Bytes)).unwrap();
        assert_eq!((known.start, known.end), at(text, "ab", 0, Unit::Chars));
        let guessed = place(text, 7, 9, "ab").unwrap();
        assert_eq!(
            (guessed.start, guessed.end, guessed.unit),
            (7, 9, Unit::Chars)
        );
    }
}
