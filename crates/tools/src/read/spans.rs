//! Text spans a tool shows, so what `read_document` and `search_project` find can be cited: each is an
//! evidence handle whose key is `span:<doc_id>:<start>:<end>`, the offsets counting characters in the
//! document's parsed text, as everywhere else. The key slices back to exactly the text shown.

/// The most characters a search hit's span holds when its sentence is longer.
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

/// The span to show for a search hit in `chars` (a chunk's text): the sentence holding the first
/// match of any term, or, when that sentence is long, a window of at most [`WINDOW`] characters around
/// the match cut at spaces. Offsets are into `chars`; `None` when it holds no text.
pub(crate) fn hit_span(chars: &[char], terms: &[String]) -> Option<(usize, usize)> {
    let lower: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let found = terms
        .iter()
        .filter_map(|t| {
            let t: Vec<char> = t.chars().flat_map(char::to_lowercase).collect();
            (!t.is_empty())
                .then(|| lower.windows(t.len()).position(|w| w == t.as_slice()))
                .flatten()
        })
        .min();
    let m = found.unwrap_or_else(|| chars.iter().position(|c| !c.is_whitespace()).unwrap_or(0));
    let line_start = chars
        .get(..m)
        .and_then(|before| before.iter().rposition(|c| *c == '\n'))
        .map_or(0, |p| p + 1);
    let line_end = chars
        .get(m..)
        .and_then(|after| after.iter().position(|c| *c == '\n'))
        .map_or(chars.len(), |p| m + p);
    let line = chars.get(line_start..line_end)?;
    let rel = m - line_start;
    let (s, e) = sentences(line)
        .into_iter()
        .find(|(s, e)| *s <= rel && rel < *e)
        .or_else(|| sentences(line).into_iter().next())?;
    if e - s <= WINDOW {
        return Some((line_start + s, line_start + e));
    }
    let space = |i: usize| line.get(i).is_some_and(|c| c.is_whitespace());
    let mut ws = rel.saturating_sub(WINDOW / 3).max(s);
    if ws > s {
        while ws < rel && !space(ws) {
            ws += 1;
        }
        while ws < rel && space(ws) {
            ws += 1;
        }
    }
    let mut we = (ws + WINDOW).min(e);
    if we < e {
        while we > ws + WINDOW / 2 && !space(we) {
            we -= 1;
        }
    }
    while we > ws && space(we - 1) {
        we -= 1;
    }
    (ws < we).then_some((line_start + ws, line_start + we))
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
    fn a_hit_shows_its_sentence_or_a_window_cut_at_spaces() {
        let text =
            "# Memo\n\nAda Byron decided. The parts arrived late from the supplier. Then more.";
        let chars: Vec<char> = text.chars().collect();
        let span = hit_span(&chars, &["SUPPLIER".into()]).expect("span");
        assert_eq!(
            cut(text, &[span]),
            ["The parts arrived late from the supplier."]
        );
        let none = hit_span(&chars, &["zeppelin".into()]).expect("first line");
        assert_eq!(cut(text, &[none]), ["# Memo"]);

        let long = format!("{} needle {}.", "word ".repeat(80), "more ".repeat(80));
        let chars: Vec<char> = long.chars().collect();
        let (s, e) = hit_span(&chars, &["needle".into()]).expect("window");
        let shown = &cut(&long, &[(s, e)])[0];
        assert!(e - s <= WINDOW, "{}", e - s);
        assert!(shown.contains("needle"));
        assert!(
            shown.starts_with("word") && shown.ends_with("more"),
            "{shown}"
        );
    }
}
