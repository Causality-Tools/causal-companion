//! Text spans a tool shows, so what `read_document` and `search_project` find can be cited: each is an
//! evidence handle whose key is `span:<doc_id>:<start>:<end>`, the offsets counting characters in the
//! document's parsed text, as everywhere else. The key slices back to exactly the text shown.

/// The most characters a segment holds, and about the most a shown line of a document holds.
pub(crate) const WINDOW: usize = 200;

/// A text span's key.
pub(crate) fn span_key(doc_id: &str, start: usize, end: usize) -> String {
    format!("span:{doc_id}:{start}:{end}")
}

/// A text span key's document and offsets, if it is one.
pub(crate) fn parse_span_key(key: &str) -> Option<(&str, usize, usize)> {
    let rest = key.strip_prefix("span:")?;
    let mut parts = rest.rsplitn(3, ':');
    let end = parts.next()?.parse().ok()?;
    let start = parts.next()?.parse().ok()?;
    let doc = parts.next().filter(|d| !d.is_empty())?;
    (start < end).then_some((doc, start, end))
}

fn starts_sentence(c: char) -> bool {
    c.is_uppercase()
        || c.is_ascii_digit()
        || matches!(c, '"' | '\'' | '(' | '[' | '“' | '‘' | '-' | '•' | '*')
}

/// The sentences of one line, as `(start, end)` offsets into `chars`, trimmed and never empty. A
/// sentence ends at `.`, `!`, `?` or `…` (with any closing quote or bracket) followed by a space and
/// something that can start a sentence, so "e.g. this" stays whole.
pub(crate) fn sentences(chars: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let push = |out: &mut Vec<(usize, usize)>, mut s: usize, mut e: usize| {
        while s < e && chars.get(s).is_some_and(|c| c.is_whitespace()) {
            s += 1;
        }
        while e > s && chars.get(e - 1).is_some_and(|c| c.is_whitespace()) {
            e -= 1;
        }
        if s < e {
            out.push((s, e));
        }
    };
    let at = |i: usize| chars.get(i).copied();
    let mut start = 0;
    let mut i = 0;
    while i < chars.len() {
        if at(i).is_some_and(|c| matches!(c, '.' | '!' | '?' | '…')) {
            let mut j = i + 1;
            while at(j).is_some_and(|c| matches!(c, '"' | '\'' | ')' | ']' | '”' | '’')) {
                j += 1;
            }
            let mut k = j;
            while at(k).is_some_and(char::is_whitespace) {
                k += 1;
            }
            if k > j && at(k).is_some_and(starts_sentence) {
                push(&mut out, start, j);
                start = k;
                i = k;
                continue;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    push(&mut out, start, chars.len());
    out
}

/// Whether a segment is only a list marker: `5.`, `12)`, `a)`, `iv.`, `(b)`, `•`, `-`, `*`, `–`.
pub(crate) fn is_marker(seg: &[char]) -> bool {
    let s: String = seg.iter().collect();
    let s = s.trim();
    if matches!(s, "•" | "-" | "*" | "–" | "—" | "·" | "◦" | "▪") {
        return true;
    }
    let inner = s.strip_prefix('(').unwrap_or(s);
    let Some(body) = inner.strip_suffix(['.', ')']) else {
        return false;
    };
    let digits = !body.is_empty() && body.len() <= 3 && body.bytes().all(|b| b.is_ascii_digit());
    let letter = body.chars().count() == 1 && body.chars().all(|c| c.is_alphabetic());
    let roman = !body.is_empty()
        && body.len() <= 5
        && body
            .chars()
            .all(|c| matches!(c.to_ascii_lowercase(), 'i' | 'v' | 'x'));
    digits || letter || roman
}

/// A segment shorter than this joins its neighbour on the same line.
pub(crate) const MIN_SEGMENT: usize = 12;

/// The citable segments of one line, as `(start, end)` offsets into `chars`: its sentences, with a
/// list marker joined to the sentence after it, a fragment under [`MIN_SEGMENT`] characters joined to
/// its neighbour, and a sentence over [`WINDOW`] characters cut at spaces into pieces that fit.
pub(crate) fn segment_line(chars: &[char]) -> Vec<(usize, usize)> {
    let mut segs = sentences(chars);
    let len = |seg: (usize, usize)| seg.1 - seg.0;
    let text = |seg: (usize, usize)| chars.get(seg.0..seg.1).unwrap_or_default();
    // A marker belongs to the sentence after it.
    let mut i = 0;
    while i + 1 < segs.len() {
        if let (Some(&a), Some(&b)) = (segs.get(i), segs.get(i + 1))
            && is_marker(text(a))
        {
            segs.splice(i..i + 2, [(a.0, b.1)]);
        } else {
            i += 1;
        }
    }
    // A short fragment joins the next segment on the line, or the one before when it is last.
    let mut i = 0;
    while segs.len() > 1 && i < segs.len() {
        let Some(&a) = segs.get(i) else { break };
        if len(a) >= MIN_SEGMENT {
            i += 1;
        } else if let Some(&b) = segs.get(i + 1) {
            segs.splice(i..i + 2, [(a.0, b.1)]);
        } else if let Some(&p) = i.checked_sub(1).and_then(|k| segs.get(k)) {
            segs.splice(i - 1..i + 1, [(p.0, a.1)]);
            i -= 1;
        } else {
            i += 1;
        }
    }
    // A sentence too long to quote whole is cut at spaces, always at the same places.
    let space = |i: usize| chars.get(i).is_some_and(|c| c.is_whitespace());
    let mut out = Vec::new();
    for (s, e) in segs {
        let mut at = s;
        while at < e {
            let mut cut = (at + WINDOW).min(e);
            if cut < e
                && let Some(k) = (at + WINDOW / 2..cut).rev().find(|k| space(*k))
            {
                cut = k;
            }
            let mut end = cut;
            while end > at && space(end - 1) {
                end -= 1;
            }
            if at < end {
                out.push((at, end));
            }
            at = cut;
            while at < e && space(at) {
                at += 1;
            }
        }
    }
    out
}

/// A document's text laid out for reading: its citable segments in order, and its shown lines, each
/// a run of whole segments from one line of the text, at most about [`WINDOW`] characters, or a blank.
/// `read_document` shows these lines and `search_project` these segments, so one sentence always has
/// one key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Layout {
    /// Every segment, `(start, end)` in characters of the whole text.
    pub segments: Vec<(usize, usize)>,
    /// Each shown line: where it starts, and the indices of its segments (none for a blank line).
    pub lines: Vec<(usize, Vec<usize>)>,
}

impl Layout {
    pub(crate) fn of(chars: &[char]) -> Self {
        let mut layout = Layout::default();
        let mut at = 0;
        for raw in chars.split(|c| *c == '\n') {
            let line = raw.strip_suffix(&['\r']).unwrap_or(raw);
            let segs = segment_line(line);
            if segs.is_empty() {
                layout.lines.push((at, Vec::new()));
            }
            let mut current: Vec<usize> = Vec::new();
            let mut width = 0;
            for (s, e) in segs {
                if !current.is_empty() && width + 1 + (e - s) > WINDOW {
                    let start = current
                        .first()
                        .and_then(|i| layout.segments.get(*i))
                        .map_or(at, |seg| seg.0);
                    layout.lines.push((start, std::mem::take(&mut current)));
                    width = 0;
                }
                width += if current.is_empty() { 0 } else { 1 } + (e - s);
                current.push(layout.segments.len());
                layout.segments.push((at + s, at + e));
            }
            if let Some(start) = current
                .first()
                .and_then(|i| layout.segments.get(*i))
                .map(|seg| seg.0)
            {
                layout.lines.push((start, current));
            }
            at += raw.len() + 1;
        }
        while layout.lines.last().is_some_and(|(_, segs)| segs.is_empty()) {
            layout.lines.pop();
        }
        layout
    }

    /// Where each shown line starts.
    pub(crate) fn starts(&self) -> Vec<usize> {
        self.lines.iter().map(|(s, _)| *s).collect()
    }

    /// The segment holding a character offset, or the next one after it.
    pub(crate) fn segment_at(&self, at: usize) -> Option<(usize, usize)> {
        let i = self.segments.partition_point(|(_, e)| *e <= at);
        self.segments.get(i).copied()
    }
}

/// Where the first of `terms` appears in `chars`, ignoring case.
pub(crate) fn first_match(chars: &[char], terms: &[String]) -> Option<usize> {
    let lower: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    terms
        .iter()
        .filter_map(|t| {
            let t: Vec<char> = t.chars().flat_map(char::to_lowercase).collect();
            (!t.is_empty())
                .then(|| lower.windows(t.len()).position(|w| w == t.as_slice()))
                .flatten()
        })
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str, spans: &[(usize, usize)]) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        spans
            .iter()
            .map(|(s, e)| chars[*s..*e].iter().collect())
            .collect()
    }

    #[test]
    fn a_span_key_reads_back_and_a_bad_one_is_refused() {
        let key = span_key("doc_ab12", 8, 46);
        assert_eq!(key, "span:doc_ab12:8:46");
        assert_eq!(parse_span_key(&key), Some(("doc_ab12", 8, 46)));
        for bad in [
            "span:doc:9:9",
            "span::1:2",
            "span:doc:a:2",
            "doc:1:2",
            "span:doc:3",
        ] {
            assert_eq!(parse_span_key(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_line_splits_into_sentences_that_read_as_quotes() {
        let line =
            "Ada decided. The parts (from Leeds) were late! Was it e.g. the rail? \"Yes.\" 3 days";
        let chars: Vec<char> = line.chars().collect();
        assert_eq!(
            cut(line, &sentences(&chars)),
            [
                "Ada decided.",
                "The parts (from Leeds) were late!",
                "Was it e.g. the rail?",
                "\"Yes.\"",
                "3 days"
            ]
        );
        assert!(sentences(&[' ', ' ']).is_empty());
    }

    #[test]
    fn a_list_marker_or_a_short_fragment_joins_its_sentence() {
        let line =
            "5. The storm of 9 February damaged the circuit. It rained. Then the lights failed.";
        let chars: Vec<char> = line.chars().collect();
        assert_eq!(
            cut(line, &segment_line(&chars)),
            [
                "5. The storm of 9 February damaged the circuit.",
                "It rained. Then the lights failed."
            ]
        );
        for marker in ["5.", "12)", "a)", "(b)", "iv.", "•", "-", "–"] {
            let chars: Vec<char> = marker.chars().collect();
            assert!(is_marker(&chars), "{marker}");
        }
        for not in ["Mr.", "2026.", "ok", "Yes."] {
            let chars: Vec<char> = not.chars().collect();
            assert!(!is_marker(&chars), "{not}");
        }
        let line = "Done. Short one.";
        let chars: Vec<char> = line.chars().collect();
        assert_eq!(cut(line, &segment_line(&chars)), ["Done. Short one."]);
    }

    #[test]
    fn a_long_sentence_is_cut_at_spaces_and_a_line_packs_whole_segments() {
        let long = format!("{}end.", "word ".repeat(100));
        let chars: Vec<char> = long.chars().collect();
        let segs = segment_line(&chars);
        assert!(segs.len() >= 3);
        assert!(segs.iter().all(|(s, e)| e - s <= WINDOW));
        assert!(
            cut(&long, &segs)
                .iter()
                .all(|t| t.starts_with("word") || t == "end.")
        );

        let text = "Title\n\nThe first sentence is here. The second one follows it.\n";
        let chars: Vec<char> = text.chars().collect();
        let layout = Layout::of(&chars);
        assert_eq!(
            cut(text, &layout.segments),
            [
                "Title",
                "The first sentence is here.",
                "The second one follows it."
            ]
        );
        assert_eq!(layout.lines, [(0, vec![0]), (6, vec![]), (7, vec![1, 2])]);
        assert_eq!(layout.segment_at(10), Some((7, 34)));
        assert_eq!(
            layout.segment_at(5),
            Some((7, 34)),
            "a gap opens the next segment"
        );
        assert_eq!(first_match(&chars, &["SECOND".into()]), Some(39));
    }
}
