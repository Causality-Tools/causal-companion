//! `harness eval` (S092, an early slice): asks an answer key's question several times over one mapped
//! project and scores each answer against the key's rows, so run-to-run variation is a number.
//!
//! **The key's format** is the one `samples/demo-folder.key.md` uses: a Markdown file with
//! - a `## Question` section whose first paragraph is the question;
//! - an `## Expected answer` section, whose names (runs of two or more capitalised words) are looked
//!   for in each answer;
//! - a `## Supporting quotes` section holding a table whose rows are `| sentence | file | verbatim
//!   quote |`, the file in backticks or not. Rows that share a sentence number are alternatives: the
//!   sentence, which is the headline score, is covered when any one of its rows is.
//!
//! A row is covered when some citation in the answer is in the row's file and overlaps the quote's
//! span there. The span is found in the project's parsed text with extraction's own matching rules
//! (exact, then ignoring spacing, case and curly quotes). A row whose file the project did not read, or
//! whose quote its text does not hold, cannot be scored, and the report says so.

use cc_app::AnswerReport;
use cc_store::ProjectStore;
use serde::Serialize;
use std::collections::BTreeMap;

/// One row of the key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyRow {
    pub sentence: String,
    pub file: String,
    pub quote: String,
}

/// An answer key, as read from its Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub question: String,
    pub rows: Vec<KeyRow>,
    pub names: Vec<String>,
}

/// Why a key could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyProblem {
    NoQuestion,
    NoRows,
}

fn section<'a>(md: &'a str, heading: &str) -> Option<&'a str> {
    let start = md
        .lines()
        .position(|l| l.trim().eq_ignore_ascii_case(&format!("## {heading}")))?;
    let lines: Vec<&str> = md.lines().collect();
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.starts_with("## "))
        .map_or(lines.len(), |i| start + 1 + i);
    let first = md
        .lines()
        .take(start + 1)
        .map(|l| l.len() + 1)
        .sum::<usize>();
    let len: usize = lines[start + 1..end].iter().map(|l| l.len() + 1).sum();
    md.get(first..(first + len).min(md.len()))
}

/// Reads a key from its Markdown.
pub fn parse_key(md: &str) -> Result<Key, KeyProblem> {
    let question = section(md, "Question")
        .map(|s| {
            s.split("\n\n")
                .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
                .find(|p| !p.is_empty())
                .unwrap_or_default()
        })
        .filter(|q| !q.is_empty())
        .ok_or(KeyProblem::NoQuestion)?;
    let rows: Vec<KeyRow> = section(md, "Supporting quotes")
        .unwrap_or("")
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let cells: Vec<&str> = l.strip_prefix('|')?.strip_suffix('|')?.split('|').collect();
            if cells.len() < 3 {
                return None;
            }
            let cell = |i: usize| cells[i].trim().trim_matches('`').trim().to_string();
            let (sentence, file, quote) =
                (cell(0), cell(1), cells[2..].join("|").trim().to_string());
            let header = sentence.eq_ignore_ascii_case("sentence");
            let rule = sentence.chars().all(|c| c == '-' || c == ':' || c == ' ');
            (!header && !rule && !file.is_empty() && !quote.is_empty()).then_some(KeyRow {
                sentence,
                file,
                quote,
            })
        })
        .collect();
    if rows.is_empty() {
        return Err(KeyProblem::NoRows);
    }
    let names = names_in(section(md, "Expected answer").unwrap_or(""));
    Ok(Key {
        question,
        rows,
        names,
    })
}

/// Runs of two or more capitalised words, each once, in order of first appearance.
pub fn names_in(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut run: Vec<String> = Vec::new();
    let flush = |run: &mut Vec<String>, names: &mut Vec<String>| {
        // A leading article starts the sentence, not the name: "The Lamp Room" is "Lamp Room".
        while run
            .first()
            .is_some_and(|w| ["The", "A", "An", "This", "That"].contains(&w.as_str()))
        {
            run.remove(0);
        }
        if run.len() >= 2 {
            let name = run.join(" ");
            if !names.contains(&name) {
                names.push(name);
            }
        }
        run.clear();
    };
    for raw in text.split_whitespace() {
        let word = raw.trim_matches(|c: char| !c.is_alphanumeric());
        let word = word
            .strip_suffix("'s")
            .or_else(|| word.strip_suffix("\u{2019}s"))
            .unwrap_or(word);
        let capital = word.chars().next().is_some_and(char::is_uppercase)
            && word.chars().skip(1).any(char::is_lowercase);
        if capital {
            run.push(word.to_string());
        } else {
            flush(&mut run, &mut names);
        }
        // A run ends at punctuation after a word: "Okafor, Director" is two names.
        if raw.ends_with([',', '.', ';', ':', ')', '(']) {
            flush(&mut run, &mut names);
        }
    }
    flush(&mut run, &mut names);
    names
}

/// Where a row's quote sits in the project: its file's document id and the span, or why not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    At {
        doc_id: String,
        start: usize,
        end: usize,
    },
    FileNotRead,
    QuoteNotFound,
}

/// Places each row's quote in the project's parsed text.
pub fn place_rows(store: &ProjectStore, key: &Key) -> Result<Vec<Placed>, cc_app::AppError> {
    let docs: BTreeMap<String, String> = cc_ingest::documents(store)?
        .into_iter()
        .map(|d| (d.path, d.id))
        .collect();
    let mut out = Vec::new();
    for row in &key.rows {
        let Some(id) = docs.get(&row.file) else {
            out.push(Placed::FileNotRead);
            continue;
        };
        let Some(parsed) = cc_ingest::parsed(store, id)? else {
            out.push(Placed::FileNotRead);
            continue;
        };
        out.push(match cc_extract::find_quote(&parsed.text, &row.quote) {
            Some((start, end, _)) => Placed::At {
                doc_id: id.clone(),
                start,
                end,
            },
            None => Placed::QuoteNotFound,
        });
    }
    Ok(out)
}

/// Which rows an answer covers: some citation in the row's file overlapping its quote's span.
pub fn covered(answer: &AnswerReport, placed: &[Placed]) -> Vec<bool> {
    placed
        .iter()
        .map(|p| match p {
            Placed::At { doc_id, start, end } => answer
                .claims
                .iter()
                .flat_map(|c| c.citations.iter())
                .any(|c| &c.doc_id == doc_id && c.start < *end && *start < c.end),
            Placed::FileNotRead | Placed::QuoteNotFound => false,
        })
        .collect()
}

/// The same words once each, in order, with how many times each came: "x" or "x, 3 rows".
pub fn grouped(items: &[String]) -> Vec<String> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for i in items {
        match out.iter_mut().find(|(x, _)| x == i) {
            Some((_, n)) => *n += 1,
            None => out.push((i.clone(), 1)),
        }
    }
    out.into_iter()
        .map(|(x, n)| if n == 1 { x } else { format!("{x} ({n} rows)") })
        .collect()
}

/// The key's sentences that can be scored, and those an answer covers: a sentence is covered when
/// any of its scorable rows is.
pub fn sentences(key: &Key, placed: &[Placed], hits: &[bool]) -> (usize, usize) {
    let mut scoreable: Vec<&str> = Vec::new();
    let mut covered: Vec<&str> = Vec::new();
    for ((row, p), hit) in key.rows.iter().zip(placed).zip(hits) {
        if matches!(p, Placed::At { .. }) {
            if !scoreable.contains(&row.sentence.as_str()) {
                scoreable.push(&row.sentence);
            }
            if *hit && !covered.contains(&row.sentence.as_str()) {
                covered.push(&row.sentence);
            }
        }
    }
    (covered.len(), scoreable.len())
}

/// Which of the key's names the answer's claims mention, ignoring case.
pub fn names_found(answer: &AnswerReport, names: &[String]) -> Vec<String> {
    let text = answer
        .claims
        .iter()
        .map(|c| c.text.to_lowercase())
        .collect::<Vec<_>>()
        .join("\n");
    names
        .iter()
        .filter(|n| text.contains(&n.to_lowercase()))
        .cloned()
        .collect()
}

/// The mean, least, most and standard deviation (over the runs themselves) of some numbers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Spread {
    pub mean: f64,
    pub min: f64,
    pub max: f64,
    pub sd: f64,
}

pub fn spread(values: &[f64]) -> Spread {
    if values.is_empty() {
        return Spread {
            mean: 0.0,
            min: 0.0,
            max: 0.0,
            sd: 0.0,
        };
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
    Spread {
        mean,
        min: values.iter().copied().fold(f64::INFINITY, f64::min),
        max: values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        sd: var.sqrt(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo_key() -> Key {
        let md = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../samples/demo-folder.key.md"),
        )
        .expect("the demo key");
        parse_key(&md).expect("parsed")
    }

    #[test]
    fn the_demo_key_reads_as_its_question_rows_and_names() {
        let key = demo_key();
        assert_eq!(key.question, "What led to the delay, and who decided it?");
        assert_eq!(key.rows.len(), 22);
        assert_eq!(
            key.rows[0],
            KeyRow {
                sentence: "1".into(),
                file: "09-steering-group-minutes.docx".into(),
                quote: "Helen Okafor decided to postpone the opening of Lanterns of the Estuary from Saturday 14 March 2026 to Saturday 16 May 2026.".into(),
            }
        );
        for name in [
            "Helen Okafor",
            "Fen Whitlock",
            "Rupert Vane",
            "Brackwater Cases Ltd",
        ] {
            assert!(
                key.names.contains(&name.to_string()),
                "{name}: {:?}",
                key.names
            );
        }
        assert!(!key.names.iter().any(|n| n.contains("Okafor Director")));
    }

    /// Every quote in the demo key is in its document's parsed text, as extraction finds a quote; only
    /// the three in the unread PDF cannot be scored.
    #[test]
    fn every_quote_in_the_demo_key_is_found_in_the_mapped_folder() {
        let key = demo_key();
        let root = std::env::temp_dir().join(format!("cc-eval-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let kc = cc_keychain::MockKeychain::new();
        let app =
            cc_app::App::open(&root, &kc, cc_app::IfMissing::Create, "the key test").expect("open");
        let folder =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/demo-folder");
        app.new_project("Demo", &folder).expect("project");
        let entry = app.projects().expect("projects").remove(0);
        app.map(&entry, |_| {}).expect("mapped");
        let store = app.open_project(&entry.id).expect("store");
        let placed = place_rows(&store, &key).expect("placed");
        let mut unread = Vec::new();
        for (row, p) in key.rows.iter().zip(&placed) {
            match p {
                Placed::At { .. } => {}
                Placed::FileNotRead => unread.push(row.file.as_str()),
                Placed::QuoteNotFound => panic!("not in {}: {:?}", row.file, row.quote),
            }
        }
        assert_eq!(unread, ["07-fire-safety-inspection.pdf"; 3]);
        let all = vec![true; key.rows.len()];
        assert_eq!(sentences(&key, &placed, &all), (5, 5));
        drop(store);
        drop(app);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_key_without_a_question_or_rows_is_refused() {
        assert_eq!(parse_key("# A key\n"), Err(KeyProblem::NoQuestion));
        assert_eq!(
            parse_key(
                "## Question\n\nWhy?\n\n## Supporting quotes\n\n| Sentence | File | Verbatim quote |\n| --- | --- | --- |\n"
            ),
            Err(KeyProblem::NoRows)
        );
    }

    #[test]
    fn a_sentence_is_covered_when_any_of_its_rows_is() {
        let key = demo_key();
        let mut placed = vec![
            Placed::At {
                doc_id: "d".into(),
                start: 0,
                end: 1
            };
            key.rows.len()
        ];
        placed[5] = Placed::FileNotRead;
        let mut hits = vec![false; key.rows.len()];
        hits[1] = true;
        let (covered, scoreable) = sentences(&key, &placed, &hits);
        assert_eq!((covered, scoreable), (1, 5));
        assert_eq!(
            grouped(&["a".into(), "b".into(), "a".into()]),
            ["a (2 rows)", "b"]
        );
    }

    #[test]
    fn the_spread_of_runs_is_their_mean_range_and_deviation() {
        let s = spread(&[6.0, 8.0, 10.0]);
        assert_eq!((s.mean, s.min, s.max), (8.0, 6.0, 10.0));
        assert!((s.sd - 1.633).abs() < 0.001);
    }
}
