//! Small XML helpers shared by the writer and the reader: escaping, the characters XML can carry, and
//! the hash of anchored text.

use std::borrow::Cow;

use sha2::{Digest, Sha256};

/// The namespace of the citation map's custom XML part.
pub(crate) const CITATIONS_NS: &str = "urn:causal-companion:citations:1";

/// The WordprocessingML namespace.
pub(crate) const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// Escapes text for an element's content or an attribute's value.
pub(crate) fn esc(s: &str) -> Cow<'_, str> {
    quick_xml::escape::escape(s)
}

/// Whether XML 1.0 can carry the character at all.
fn is_xml_char(c: char) -> bool {
    matches!(c,
        '\t' | '\n' | '\r'
        | '\u{20}'..='\u{D7FF}'
        | '\u{E000}'..='\u{FFFD}'
        | '\u{10000}'..='\u{10FFFF}')
}

/// The text as it goes into the document: carriage returns, and characters XML cannot carry, dropped.
pub(crate) fn writable(text: &str) -> String {
    text.chars()
        .filter(|&c| c != '\r' && is_xml_char(c))
        .collect()
}

/// Whether a value can sit in an attribute and read back the same: no control characters at all.
pub(crate) fn attribute_safe(s: &str) -> bool {
    s.chars().all(|c| is_xml_char(c) && !c.is_control())
}

/// The hash of anchored text: SHA-256, in hex, of the text with white space at its edges trimmed, so a
/// bookmark that Word stretches over the paragraph mark still reads as the same text.
pub(crate) fn text_hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.trim().as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_xml_cannot_carry_is_dropped_and_the_rest_kept() {
        assert_eq!(writable("a\r\nb\u{0}c\u{1F30D}"), "a\nbc\u{1F30D}");
        assert!(attribute_safe("doc-1 café"));
        assert!(!attribute_safe("a\tb"));
    }

    #[test]
    fn the_hash_ignores_white_space_at_the_edges_only() {
        assert_eq!(text_hash("The claim.\n"), text_hash("The claim."));
        assert_ne!(text_hash("The claim."), text_hash("The  claim."));
    }
}
