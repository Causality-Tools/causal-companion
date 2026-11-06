//! `harness eval` (S092, S135): asks an answer key's question several times over one mapped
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
//!
//! **Four more measures** (S135), because overlap credits a line whose claim distorts its source and
//! misses a line said from another page (it agreed with a reading by hand on 62% of line judgements):
//! - **by meaning:** System One asks of each numbered line of the expected answer whether some claim
//!   makes it, and takes the best claim; made at [`MEANING_LINE`], stated at [`MEANING_STATED`];
//! - **figures in a cited passage:** each figure a claim states, found by value in its citations;
//! - **figures in the folder:** found anywhere, so one found nowhere was invented or computed;
//! - **traps hit:** a key's optional `## Trap phrases` table, `| trap | phrase |`.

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
    /// The expected answer's numbered lines, by number, each on one line (S135's meaning check).
    pub lines: Vec<(String, String)>,
    /// The trap phrases: a trap is hit when a claim says one of its phrases, case ignored (S135).
    pub traps: Vec<TrapPhrase>,
}

/// One phrase of a trap the answer must avoid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrapPhrase {
    pub trap: String,
    pub phrase: String,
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
    let expected = section(md, "Expected answer").unwrap_or("");
    let names = names_in(expected);
    Ok(Key {
        question,
        rows,
        names,
        lines: numbered_lines(expected),
        traps: trap_phrases(section(md, "Trap phrases").unwrap_or("")),
    })
}

/// A Markdown numbered list's items, by number, each joined onto one line.
pub fn numbered_lines(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in text.lines() {
        let t = l.trim();
        let number = t.split_once(". ").filter(|(n, _)| {
            !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) && !l.starts_with(' ')
        });
        match (number, out.last_mut()) {
            (Some((n, rest)), _) => out.push((n.to_string(), rest.trim().to_string())),
            (None, Some((_, item))) if !t.is_empty() && l.starts_with(' ') => {
                item.push(' ');
                item.push_str(t);
            }
            _ => {}
        }
    }
    out
}

/// The rows `| trap | phrase |` of a key's `## Trap phrases` table.
fn trap_phrases(text: &str) -> Vec<TrapPhrase> {
    text.lines()
        .filter_map(|l| {
            let cells: Vec<&str> = l
                .trim()
                .strip_prefix('|')?
                .strip_suffix('|')?
                .split('|')
                .map(|c| c.trim().trim_matches('`').trim())
                .collect();
            let [trap, phrase] = cells[..] else {
                return None;
            };
            let rule = trap.chars().all(|c| c == '-' || c == ':' || c == ' ');
            (!rule && !trap.eq_ignore_ascii_case("trap") && !phrase.is_empty()).then(|| {
                TrapPhrase {
                    trap: trap.to_string(),
                    phrase: phrase.to_string(),
                }
            })
        })
        .collect()
}

/// The traps an answer's claims fall into, each once, in the key's order.
pub fn traps_hit(answer: &AnswerReport, traps: &[TrapPhrase]) -> Vec<String> {
    let text = answer
        .claims
        .iter()
        .map(|c| c.text.to_lowercase())
        .collect::<Vec<_>>()
        .join("\n");
    let mut hit: Vec<String> = Vec::new();
    for t in traps {
        if text.contains(&t.phrase.to_lowercase()) && !hit.contains(&t.trap) {
            hit.push(t.trap.clone());
        }
    }
    hit
}

/// One figure in a text: its words, its value (with k, m and bn applied) and whether it is a share.
#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    pub raw: String,
    pub value: f64,
    pub percent: bool,
    /// It carried a currency or a unit, so a bare year or small count is not mistaken for it.
    marked: bool,
}

/// Every figure in a text: digits, with an optional currency before and `%`, `k`, `m`, `bn`,
/// `million` or `billion` after.
pub fn figures(text: &str) -> Vec<Figure> {
    let c: Vec<char> = text.chars().collect();
    let word = |x: char| x.is_alphanumeric() || x == '_';
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let currency =
            matches!(c[i], '£' | '$' | '€') && c.get(i + 1).is_some_and(char::is_ascii_digit);
        let starts =
            (currency || c[i].is_ascii_digit()) && (i == 0 || !(word(c[i - 1]) || c[i - 1] == '.'));
        if !starts {
            i += 1;
            continue;
        }
        let begin = i;
        if currency {
            i += 1;
        }
        let mut digits = String::new();
        while i < c.len() && (c[i].is_ascii_digit() || c[i] == ',') {
            if c[i] != ',' {
                digits.push(c[i]);
            }
            i += 1;
        }
        if i + 1 < c.len() && c[i] == '.' && c[i + 1].is_ascii_digit() {
            digits.push('.');
            i += 1;
            while i < c.len() && c[i].is_ascii_digit() {
                digits.push(c[i]);
                i += 1;
            }
        }
        // A unit right after the digits, or after one space.
        let mut unit = String::new();
        let mut j = if c.get(i).is_some_and(|x| x.is_whitespace()) {
            i + 1
        } else {
            i
        };
        if c.get(j) == Some(&'%') {
            unit.push('%');
            j += 1;
        } else {
            let mut w = String::new();
            let mut k = j;
            while k < c.len() && c[k].is_alphabetic() {
                w.push(c[k].to_ascii_lowercase());
                k += 1;
            }
            if ["k", "m", "bn", "million", "billion"].contains(&w.as_str()) {
                unit = w;
                j = k;
            }
        }
        if !unit.is_empty() {
            i = j;
        }
        let Ok(mut value) = digits.parse::<f64>() else {
            continue;
        };
        value *= match unit.as_str() {
            "k" => 1e3,
            "m" | "million" => 1e6,
            "bn" | "billion" => 1e9,
            _ => 1.0,
        };
        out.push(Figure {
            raw: c[begin..i].iter().collect::<String>().trim().to_string(),
            value,
            percent: unit == "%",
            marked: currency || !unit.is_empty(),
        });
    }
    out
}

/// The figures a claim states that can be checked by value: years and bare numbers under 10 are left
/// out, and so is a leading "Line N" label.
pub fn claim_figures(text: &str) -> Vec<Figure> {
    let t = text.trim_start();
    let t = t
        .strip_prefix("Line ")
        .map(|r| r.trim_start_matches(|c: char| c.is_ascii_digit()))
        .unwrap_or(t);
    figures(t)
        .into_iter()
        .filter(|f| {
            let year = f.raw.len() == 4
                && (f.raw.starts_with("19") || f.raw.starts_with("20"))
                && f.raw.chars().all(|c| c.is_ascii_digit());
            f.marked || !(year || f.value < 10.0)
        })
        .collect()
}

/// Whether a text holds a figure of the same value and kind.
pub fn holds(f: &Figure, text: &str) -> bool {
    figures(text)
        .iter()
        .any(|g| (g.value - f.value).abs() < 1e-6 && g.percent == f.percent)
}

/// The figure check over one answer: how many of its claims' figures a cited passage holds, how many
/// the folder holds anywhere, and those it holds nowhere (invented or computed).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FigureCheck {
    pub figures: usize,
    pub in_cited: usize,
    pub in_folder: usize,
    pub nowhere: Vec<String>,
}

/// Checks each claim's figures against the text of the passages it cites, then against every
/// document's text. `texts` holds each document's parsed text by its id.
pub fn figure_check(answer: &AnswerReport, texts: &BTreeMap<String, String>) -> FigureCheck {
    let folder: Vec<Figure> = texts.values().flat_map(|t| figures(t)).collect();
    let mut out = FigureCheck::default();
    for claim in &answer.claims {
        let cited: String = claim
            .citations
            .iter()
            .filter_map(|c| {
                let t = texts.get(&c.doc_id)?;
                Some(
                    t.chars()
                        .skip(c.start)
                        .take(c.end.saturating_sub(c.start))
                        .collect::<String>(),
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        for f in claim_figures(&claim.text) {
            out.figures += 1;
            if holds(&f, &cited) {
                out.in_cited += 1;
                out.in_folder += 1;
            } else if folder
                .iter()
                .any(|g| (g.value - f.value).abs() < 1e-6 && g.percent == f.percent)
            {
                out.in_folder += 1;
            } else {
                out.nowhere.push(f.raw.clone());
            }
        }
    }
    out
}

/// The meaning check over one answer (S135): each key line's best "yes" over the answer's claims.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Meaning {
    /// The decision model, and its host's address.
    pub model: String,
    pub lines: usize,
    /// Key lines made in part or whole, at [`MEANING_LINE`] or above.
    pub made: usize,
    /// Key lines stated, at [`MEANING_STATED`] or above.
    pub stated: usize,
    /// The key lines not made, by number.
    pub not_made: Vec<String>,
    /// Each key line's best probability over the claims, by number.
    pub best: Vec<(String, f64)>,
}

impl Meaning {
    pub fn from_best(model: String, best: Vec<(String, f64)>) -> Self {
        Self {
            model,
            lines: best.len(),
            made: best.iter().filter(|(_, p)| *p >= MEANING_LINE).count(),
            stated: best.iter().filter(|(_, p)| *p >= MEANING_STATED).count(),
            not_made: best
                .iter()
                .filter(|(_, p)| *p < MEANING_LINE)
                .map(|(n, _)| n.clone())
                .collect(),
            best,
        }
    }
}

/// The meaning check's question to System One, as measured: pplx-decider-flash agreed with a reading by
/// hand on 35 of 40 line judgements at each line below (Arc Q, 6 November 2026).
pub const MEANING_QUESTION: &str =
    "Does the answer line make the key point, in substance if not in the same words?";

/// The state the meaning check shows System One for one key line and one claim.
pub fn meaning_state(key_line: &str, claim: &str) -> String {
    format!("Key point: {key_line}\n\nAnswer line: {claim}")
}

/// At or above this, a key line counts as made in part or whole; at or above [`MEANING_STATED`], as
/// stated (pplx-decider-flash's lines on the investigation's 40 hand labels).
pub const MEANING_LINE: f64 = 0.3;
pub const MEANING_STATED: f64 = 0.7;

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
    fn the_demo_key_reads_its_numbered_lines_and_trap_phrases() {
        let key = demo_key();
        let numbers: Vec<&str> = key.lines.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(numbers, ["1", "2", "3", "4", "5"]);
        assert!(
            key.lines[1]
                .1
                .starts_with("The display cases from Brackwater Cases Ltd")
        );
        assert!(
            key.lines[1]
                .1
                .ends_with("(an earlier promise of 20 February was withdrawn).")
        );
        assert!(!key.lines[0].1.contains("  "), "{:?}", key.lines[0]);
        assert_eq!(
            key.traps,
            [TrapPhrase {
                trap: "The red herring".into(),
                phrase: "Harbour Cafe".into()
            }]
        );
        let mut answer = report(&[("The harbour cafe reopened late.", &[])]);
        assert_eq!(traps_hit(&answer, &key.traps), ["The red herring"]);
        answer.claims.clear();
        assert!(traps_hit(&answer, &key.traps).is_empty());
    }

    /// A claim's text and its citations, each a document id and a span in characters.
    type TestClaim<'a> = (&'a str, &'a [(&'a str, usize, usize)]);

    fn report(claims: &[TestClaim<'_>]) -> AnswerReport {
        AnswerReport {
            run: String::new(),
            question: String::new(),
            claims: claims
                .iter()
                .map(|(text, cites)| cc_app::CitedClaim {
                    text: (*text).to_string(),
                    citations: cites
                        .iter()
                        .enumerate()
                        .map(|(i, (doc, start, end))| cc_app::Citation {
                            number: i + 1,
                            handle: String::new(),
                            doc_id: (*doc).to_string(),
                            document: (*doc).to_string(),
                            start: *start,
                            end: *end,
                            snippet: String::new(),
                        })
                        .collect(),
                })
                .collect(),
            caveats: Vec::new(),
            verified: true,
            supported: 0,
            unsupported: 0,
            verdict: String::new(),
            warnings: Vec::new(),
            reading: String::new(),
            routing: None,
        }
    }

    #[test]
    fn figures_are_read_with_their_currency_and_unit() {
        let f = figures(
            "About £0.66m of our £0.97m, 40% of PA's, £975,000 and £5k a year in 2026; 3 of 260.",
        );
        let got: Vec<(&str, f64, bool)> = f
            .iter()
            .map(|f| (f.raw.as_str(), f.value, f.percent))
            .collect();
        assert_eq!(
            got,
            [
                ("£0.66m", 660_000.0, false),
                ("£0.97m", 970_000.0, false),
                ("40%", 40.0, true),
                ("£975,000", 975_000.0, false),
                ("£5k", 5_000.0, false),
                ("2026", 2026.0, false),
                ("3", 3.0, false),
                ("260", 260.0, false)
            ]
        );
        // A claim's years, bare small numbers and its "Line N" label are not checked by value.
        let c: Vec<String> = claim_figures("Line 7 - In 2026 post 3 times for 20 weeks at £5k")
            .into_iter()
            .map(|f| f.raw)
            .collect();
        assert_eq!(c, ["20", "£5k"]);
        assert!(figures("v2.5 and W-07").iter().all(|f| f.raw != "5"));
        assert!(holds(&figures("£975k").remove(0), "a proposed £975,000"));
        assert!(!holds(&figures("40%").remove(0), "40 people"));
    }

    #[test]
    fn the_figure_check_looks_in_the_cited_passage_then_the_folder() {
        let texts = BTreeMap::from([
            (
                "a".to_string(),
                "Day rates are about 40% of PA's.".to_string(),
            ),
            (
                "b".to_string(),
                "Orders under £250k are not taken.".to_string(),
            ),
        ]);
        let answer = report(&[
            ("Rates are 40% of PA's [1]", &[("a", 0, 32)]),
            ("A £250k floor and 20 touches a week [1]", &[("a", 0, 32)]),
        ]);
        let got = figure_check(&answer, &texts);
        assert_eq!(
            got,
            FigureCheck {
                figures: 3,
                in_cited: 1,
                in_folder: 2,
                nowhere: vec!["20".into()]
            }
        );
        // A citation's span is in characters: a passage outside it is not cited.
        let narrow = report(&[("Rates are 40% [1]", &[("a", 0, 10)])]);
        assert_eq!(figure_check(&narrow, &texts).in_cited, 0);
    }

    #[test]
    fn the_meaning_check_counts_lines_made_and_stated() {
        let m = Meaning::from_best(
            "a model".into(),
            vec![("1".into(), 0.9), ("2".into(), 0.4), ("3".into(), 0.1)],
        );
        assert_eq!((m.lines, m.made, m.stated), (3, 2, 1));
        assert_eq!(m.not_made, ["3"]);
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
