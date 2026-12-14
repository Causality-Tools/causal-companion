//! The evidence packet (S367, ADR 0125): what the look-ups found, laid out for the writer by what it
//! says and not by which call found it.
//!
//! A rendering of the lines found, nothing more: no line is rewritten and no handle is lost. The same
//! span found by two look-ups is shown once. The same words twice in one document are shown once, the
//! second's handles named beside the first so each stays citable. The same words in two documents
//! are never folded: they are shown together as documents that say it each on their own. Words that
//! differ at all, by a figure, a date or a "not", are different statements and stay apart: folding
//! is by exact match once case, spacing and punctuation are set aside, never by likeness.

use std::collections::BTreeSet;

/// One line the look-ups found, with what code knows of it from the run's book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    /// The look-up it came from, counted in the order they ran.
    pub note: usize,
    /// The look-up's own line: what was called.
    pub heading: bool,
    pub text: String,
    /// The quote handles the line names, each with its document where its key says which.
    pub quotes: Vec<(String, Option<String>)>,
    /// Whether the line names a thing or a link of the map, or a page of the Wiki.
    pub map: bool,
}

/// The packet as text, and what was folded to make it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Packet {
    pub text: String,
    /// The lines shown once that were found more than once.
    pub folded: usize,
    /// The statements two or more documents make each on their own.
    pub agreeing: usize,
}

/// How the packet opens, in the writer's prompt.
pub(crate) const OPENS: &str = "What the look-ups found, as an evidence packet. Under Evidence each entry is one statement with the handles of the quotes that say it: cite those handles.";

/// Marks that change what a figure says, each kept as a word of its own (S386): a sign, a currency
/// or a percent, so "5%" and "5", or "£5m" and "$5m", are different statements.
const KEPT_MARKS: &[char] = &['-', '−', '+', '%', '‰', '£', '$', '€', '¥'];

/// A line's statement: its quoted words where it quotes, else its own words without its handles;
/// lower case, letters, digits and the marks that change a figure only, one space between words.
fn statement(line: &Found) -> String {
    let text = line.text.as_str();
    let quoted = match (text.find('"'), text.rfind('"')) {
        (Some(a), Some(b)) if b > a + 1 => Some(&text[a + 1..b]),
        _ => None,
    };
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let push = |word: &mut String, words: &mut Vec<String>| {
        if !word.is_empty()
            && !(quoted.is_none() && line.quotes.iter().any(|(h, _)| h == word.as_str()))
        {
            words.push(word.to_lowercase());
        }
        word.clear();
    };
    for c in quoted.unwrap_or(text).chars() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            push(&mut word, &mut words);
            if KEPT_MARKS.contains(&c) {
                words.push(c.to_string());
            }
        }
    }
    push(&mut word, &mut words);
    words.join(" ")
}

/// The one document every quote of a line is from, when their keys say so.
fn document(line: &Found) -> Option<&str> {
    let mut docs = line.quotes.iter().map(|(_, d)| d.as_deref());
    let first = docs.next()??;
    docs.all(|d| d == Some(first)).then_some(first)
}

struct Entry<'a> {
    lines: Vec<&'a Found>,
    statement: String,
    /// Handles of quotes folded into the first line: the same words again in the same document.
    also: Vec<String>,
}

/// Lays the lines found out as a packet. Lines of a look-up into the map or the Wiki keep their
/// order under their call, so a link stays with the quotes behind it; quotes found by the other
/// look-ups are entries under Evidence, folded and grouped as the module says; a look-up that
/// showed no handle at all is listed last, as what was not found or not read.
pub(crate) fn packet(found: &[Found]) -> Packet {
    let notes: BTreeSet<usize> = found.iter().map(|l| l.note).collect();
    let of = |note: usize| found.iter().filter(move |l| l.note == note);
    let is_map = |note: usize| of(note).any(|l| l.map);
    let has_quotes = |note: usize| of(note).any(|l| !l.quotes.is_empty());
    let mut entries: Vec<Entry<'_>> = Vec::new();
    let mut folded = 0;
    for line in found
        .iter()
        .filter(|l| !l.heading && !is_map(l.note) && has_quotes(l.note))
    {
        if line.quotes.is_empty() {
            entries.push(Entry {
                lines: vec![line],
                statement: String::new(),
                also: Vec::new(),
            });
            continue;
        }
        let handles: BTreeSet<&str> = line.quotes.iter().map(|(h, _)| h.as_str()).collect();
        // The same span again: every quote the line names is already shown.
        let shown = entries.iter().any(|e| {
            e.lines
                .iter()
                .any(|l| handles.iter().all(|h| l.quotes.iter().any(|(q, _)| q == h)))
                || handles.iter().all(|h| e.also.iter().any(|a| a == h))
        });
        if shown {
            folded += 1;
            continue;
        }
        let says = statement(line);
        let same = entries
            .iter_mut()
            .find(|e| !says.is_empty() && e.statement == says);
        match same {
            Some(entry) => {
                // The same words: once more in a document already there, they are folded and their
                // handles named; in another document, or one that cannot be told, they stand beside.
                let doc = document(line);
                let twin = entry
                    .lines
                    .iter()
                    .any(|l| doc.is_some() && document(l) == doc);
                if twin {
                    entry.also.extend(handles.iter().map(|h| h.to_string()));
                    folded += 1;
                } else {
                    entry.lines.push(line);
                }
            }
            None => entries.push(Entry {
                lines: vec![line],
                statement: says,
                also: Vec::new(),
            }),
        }
    }
    let mut text = String::new();
    let mut agreeing = 0;
    if !entries.is_empty() {
        text.push_str("Evidence:\n");
    }
    for entry in &entries {
        let also = match entry.also.as_slice() {
            [] => String::new(),
            more => format!(" (the same words again at {})", more.join(", ")),
        };
        match entry.lines.as_slice() {
            [one] => {
                text.push_str(one.text.trim_end());
                text.push_str(&also);
                text.push('\n');
            }
            many => {
                agreeing += 1;
                text.push_str(&format!(
                    "Said in the same words by {} sources, each on its own:\n",
                    many.len()
                ));
                for (i, line) in many.iter().enumerate() {
                    text.push_str("  ");
                    text.push_str(line.text.trim());
                    if i == 0 {
                        text.push_str(&also);
                    }
                    text.push('\n');
                }
            }
        }
    }
    let block = |text: &mut String, title: &str, keep: &dyn Fn(usize) -> bool| {
        let mut any = false;
        for note in notes.iter().copied().filter(|n| keep(*n)) {
            if !any {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(title);
                text.push('\n');
                any = true;
            }
            for line in of(note) {
                text.push_str(line.text.trim_end());
                text.push('\n');
            }
        }
    };
    block(
        &mut text,
        "The map and the Wiki, as the look-ups showed them:",
        &is_map,
    );
    block(&mut text, "Not found, or not read:", &|n| {
        !is_map(n) && !has_quotes(n)
    });
    Packet {
        text: text.trim_end().to_string(),
        folded,
        agreeing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heading(note: usize, text: &str) -> Found {
        Found {
            note,
            heading: true,
            text: text.into(),
            quotes: Vec::new(),
            map: false,
        }
    }

    fn quote(note: usize, handle: &str, doc: Option<&str>, text: &str) -> Found {
        Found {
            note,
            heading: false,
            text: format!("{handle} {text}"),
            quotes: vec![(handle.into(), doc.map(str::to_string))],
            map: false,
        }
    }

    /// Criterion 3: the same span found twice is shown once; the same words twice in one document
    /// are shown once with both handles named; the same words in two documents are never folded,
    /// and are shown as two sources that say it each on their own.
    #[test]
    fn repeats_are_folded_and_a_source_that_agrees_on_its_own_never_is() {
        let found = [
            heading(0, "search_project({\"query\":\"furnace\"}):"),
            quote(
                0,
                "ev_1",
                Some("d1"),
                "log.md: \"The furnace failed on 3 March.\"",
            ),
            quote(
                0,
                "ev_2",
                Some("d1"),
                "log.md p.2: \"the furnace failed on 3 March\"",
            ),
            quote(
                0,
                "ev_3",
                Some("d2"),
                "minutes.docx: \"The furnace failed on 3 March.\"",
            ),
            heading(1, "read_document({\"path\":\"log.md\"}):"),
            quote(1, "ev_1", Some("d1"), "The furnace failed on 3 March."),
        ];
        let p = packet(&found);
        assert_eq!(
            p.text,
            "Evidence:\n\
             Said in the same words by 2 sources, each on its own:\n  \
             ev_1 log.md: \"The furnace failed on 3 March.\" (the same words again at ev_2)\n  \
             ev_3 minutes.docx: \"The furnace failed on 3 March.\""
        );
        assert_eq!((p.folded, p.agreeing), (2, 1));
        // Every handle found is still named, so each stays citable.
        for handle in ["ev_1", "ev_2", "ev_3"] {
            assert!(p.text.contains(handle), "{handle}: {}", p.text);
        }
    }

    /// Criterion 3: a source that disagrees is never folded, however alike its words: one word,
    /// one figure or one date apart is another statement.
    #[test]
    fn words_that_differ_by_a_not_a_figure_or_a_date_stay_apart() {
        let found = [
            heading(0, "search_project({\"query\":\"plan\"}):"),
            quote(0, "ev_1", Some("d1"), "a.md: \"The plan was approved.\""),
            quote(
                0,
                "ev_2",
                Some("d1"),
                "a.md: \"The plan was not approved.\"",
            ),
            quote(
                0,
                "ev_3",
                Some("d2"),
                "b.md: \"The cost was 4,000 pounds.\"",
            ),
            quote(
                0,
                "ev_4",
                Some("d3"),
                "c.md: \"The cost was 14,000 pounds.\"",
            ),
            quote(0, "ev_5", Some("d2"), "b.md: \"It opened on 3 March.\""),
            quote(0, "ev_6", Some("d3"), "c.md: \"It opened on 5 March.\""),
        ];
        let p = packet(&found);
        assert_eq!((p.folded, p.agreeing), (0, 0));
        assert_eq!(p.text.lines().count(), 7, "{}", p.text);
        // S386: a sign, a currency or a percent apart is another statement too.
        for (a, b) in [
            ("The cost rose 5%.", "The cost rose 5."),
            ("The cost was £5m.", "The cost was $5m."),
            ("The change was -3.", "The change was 3."),
        ] {
            let pair = [
                heading(0, "search_project({\"query\":\"cost\"}):"),
                quote(0, "ev_1", Some("d1"), &format!("a.md: \"{a}\"")),
                quote(0, "ev_2", Some("d1"), &format!("a.md: \"{b}\"")),
            ];
            assert_eq!(packet(&pair).folded, 0, "{a} | {b}");
        }
        // The same words where the document cannot be told are not folded either.
        let unknown = [
            heading(0, "evidence({\"of\":[\"E1\"]}):"),
            quote(0, "ev_1", None, "a.md: \"The plan was approved.\""),
            quote(0, "ev_2", None, "a.md: \"The plan was approved.\""),
        ];
        let p = packet(&unknown);
        assert_eq!(p.folded, 0);
        assert!(
            p.text.contains("ev_1") && p.text.contains("ev_2"),
            "{}",
            p.text
        );
    }

    /// A look-up into the map keeps its lines in order under its call, so a link stays with the
    /// quotes behind it; a look-up that showed nothing is listed as not found.
    #[test]
    fn a_link_stays_with_the_quotes_behind_it_and_what_was_not_found_is_listed() {
        let mut link = quote(
            1,
            "ev_9",
            None,
            "  log.md: \"the storm delayed the opening\"",
        );
        link.text = "  ev_9 log.md: \"the storm delayed the opening\"".into();
        let found = [
            heading(0, "search_project({\"query\":\"storm\"}):"),
            quote(
                0,
                "ev_1",
                Some("d1"),
                "log.md: \"A storm closed the harbour.\"",
            ),
            heading(1, "evidence({\"of\":[\"E2\"]}):"),
            Found {
                note: 1,
                heading: false,
                text: "E2 N1 \"storm\" -DELAYED-> N2 \"opening\":".into(),
                quotes: Vec::new(),
                map: true,
            },
            link,
            heading(
                2,
                "codex({\"op\":\"search\",\"query\":\"storm\"}) failed: no page matches",
            ),
        ];
        let p = packet(&found);
        assert_eq!(
            p.text,
            "Evidence:\n\
             ev_1 log.md: \"A storm closed the harbour.\"\n\
             \n\
             The map and the Wiki, as the look-ups showed them:\n\
             evidence({\"of\":[\"E2\"]}):\n\
             E2 N1 \"storm\" -DELAYED-> N2 \"opening\":\n  \
             ev_9 log.md: \"the storm delayed the opening\"\n\
             \n\
             Not found, or not read:\n\
             codex({\"op\":\"search\",\"query\":\"storm\"}) failed: no page matches"
        );
    }
}
