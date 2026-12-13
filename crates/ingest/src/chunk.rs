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

/// A line's heading, as its level and its title: `#` to `######`, a space, and a title.
pub(crate) fn heading_of(line: &str) -> Option<(usize, &str)> {
    let level = line.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&level) || !line[level..].starts_with(' ') {
        return None;
    }
    let title = line[level..].trim();
    (!title.is_empty()).then_some((level, title))
}

/// A document's Markdown headings (`#` to `######` and a space at a line's start), each as its first
/// character, its level and its title, in order. Word, sheets and slides are read with these marks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Headings(Vec<(usize, usize, String)>);

impl Headings {
    pub fn of(text: &str) -> Self {
        let mut out = Vec::new();
        let mut at = 0;
        for line in text.split('\n') {
            if let Some((level, title)) = heading_of(line) {
                out.push((at, level, title.to_string()));
            }
            at += line.chars().count() + 1;
        }
        Self(out)
    }

    /// The headings a character is under, outermost first (`2 Requirements > 2.1 Security`); a
    /// heading line belongs to its own heading. None before the first heading.
    pub fn path_at(&self, at: usize) -> Option<String> {
        let mut stack: Vec<(usize, &str)> = Vec::new();
        for (_, level, title) in self.0.iter().take_while(|(s, _, _)| *s <= at) {
            stack.retain(|(l, _)| l < level);
            stack.push((*level, title));
        }
        (!stack.is_empty()).then(|| {
            stack
                .iter()
                .map(|(_, t)| *t)
                .collect::<Vec<_>>()
                .join(" > ")
        })
    }
}

#[cfg(test)]
mod heading_tests {
    use super::*;

    #[test]
    fn a_chunk_ends_at_a_blank_line_else_at_a_sentences_end_never_inside_a_sentence() {
        let sentence = "The courier left the display cases at the wrong museum on the third. ";
        let paragraph = |n: usize| sentence.repeat(n).trim_end().to_string();
        // Paragraphs of about 700 characters: each chunk ends at a blank line.
        let text = [paragraph(10), paragraph(10), paragraph(10)].join("\n\n");
        let chunks = chunk_text(&text);
        let chars: Vec<char> = text.chars().collect();
        assert!(chunks.len() >= 2);
        for (_, end, _) in &chunks[..chunks.len() - 1] {
            assert_eq!(
                &chars[*end..*end + 2],
                &['\n', '\n'],
                "ends at a blank line"
            );
        }
        // One paragraph past a chunk: it ends after a sentence, never inside one.
        let long = paragraph(40);
        for (_, _, body) in &chunk_text(&long) {
            assert!(body.ends_with('.'), "{body:?}");
            assert!(body.chars().count() <= MAX_CHUNK_CHARS);
        }
    }

    #[test]
    fn a_chunk_is_under_the_headings_before_it() {
        let text = "# Invitation\nIntro.\n# 2 Requirements\n## 2.1 Security\nHosted in the UK.\n### 2.1.1 Hosting\nText.\n## 2.2 Pricing\n| a |\n#no space\n";
        let h = Headings::of(text);
        let at = |s: &str| text[..text.find(s).expect(s)].chars().count();
        assert_eq!(h.path_at(0).as_deref(), Some("Invitation"));
        assert_eq!(
            h.path_at(at("Hosted")).as_deref(),
            Some("2 Requirements > 2.1 Security")
        );
        assert_eq!(
            h.path_at(at("### 2.1.1")).as_deref(),
            Some("2 Requirements > 2.1 Security > 2.1.1 Hosting"),
            "a heading line is under itself"
        );
        assert_eq!(
            h.path_at(at("| a |")).as_deref(),
            Some("2 Requirements > 2.2 Pricing")
        );
        assert_eq!(Headings::of("No headings here.").path_at(5), None);
    }
}
