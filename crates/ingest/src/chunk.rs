//! Chunking: verbatim slices of the parsed text with their character offsets. A chunk ends at a
//! paragraph break where it can, else at a sentence's end, else at a space; never inside a word unless a
//! word is longer than a chunk. causality-tools' chunker is ported over this with Track D.

/// The most characters a chunk holds.
pub const MAX_CHUNK_CHARS: usize = 1_600;
/// A chunk is not cut shorter than this when a better break lies further on.
const MIN_CHUNK_CHARS: usize = 400;

/// Splits text into `(start, end, text)` chunks, offsets counting characters. Whitespace between
/// chunks belongs to none; every other character is in exactly one chunk.
pub fn chunk_text(text: &str) -> Vec<(usize, usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut out = Vec::new();
    let mut start = 0;
    loop {
        while start < len && chars[start].is_whitespace() {
            start += 1;
        }
        if start >= len {
            break;
        }
        let hard = (start + MAX_CHUNK_CHARS).min(len);
        let mut end = if hard == len {
            len
        } else {
            best_break(&chars, start + MIN_CHUNK_CHARS, hard).unwrap_or(hard)
        };
        while end > start && chars[end - 1].is_whitespace() {
            end -= 1;
        }
        out.push((start, end, chars[start..end].iter().collect()));
        start = end;
    }
    out
}

/// The best place to end a chunk in `from..=to`: after a blank line, else after a sentence, else at a space.
fn best_break(chars: &[char], from: usize, to: usize) -> Option<usize> {
    let window = from..to;
    let paragraph = window
        .clone()
        .rev()
        .find(|&i| i > 0 && chars[i] == '\n' && chars[i - 1] == '\n');
    let sentence = || {
        window.clone().rev().find(|&i| {
            i > 0 && chars[i].is_whitespace() && matches!(chars[i - 1], '.' | '!' | '?' | ':' | ';')
        })
    };
    let space = || window.clone().rev().find(|&i| chars[i].is_whitespace());
    paragraph.or_else(sentence).or_else(space)
}
