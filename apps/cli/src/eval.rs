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
//! A key may name its mapped project in a `## Project` section, and must when it is one of a set: a
//! folder of `*.key.md` files, the folder's name the set's (S092).
//!
//! A row is covered when some citation of a supported claim, one that cites a source and that the
//! support check did not mark as not stated, is in the row's file and overlaps the quote's span there.
//! The span is found in the project's parsed text with extraction's own matching rules (exact, then
//! ignoring spacing, case and curly quotes). A row whose file none of the project's folders holds, or
//! whose read file does not hold its quote, is refused when the key is loaded; one whose file the
//! folder holds but the project could not read cannot be scored, and the report says so.
//!
//! **Four more measures** (S135), because overlap credits a line whose claim distorts its source and
//! misses a line said from another page (it agreed with a reading by hand on 62% of line judgements):
//! - **by meaning:** System One asks of each numbered line of the expected answer whether some supported
//!   claim makes it, and takes the best claim; made at [`MEANING_LINE`], stated at [`MEANING_STATED`];
//! - **figures in a cited passage:** each figure a claim states, found by value in its citations;
//! - **figures in the folder:** found anywhere, so one found nowhere was invented or computed;
//! - **traps hit:** a key's optional `## Trap phrases` table, `| trap | phrase |` or `| trap | phrase | page |`.
//!
//! **A document key** (S095) adds a `## Requirements` table, `| n | requirement | file | quote | limit |`: each
//! requirement in the buyer's documents, in their words, with the quote that places it and any limit the
//! buyer set ("300 words"). Each is scored on being answered (System One finds a claim that answers it, as
//! the meaning check finds a line), cited (a claim that answers it cites a source), supported (such a claim
//! passed the support check) and within its limit (the words of the claims that answer it). A key may have
//! requirements, supporting quotes or both.
//!
//! **A document task** (S095): a key's optional `## Task` section gives its runs a [`Task`], filling a response
//! document's slots, revising a paragraph of a Word file as a tracked change, or building a deck; each run's
//! file is reopened in the core and read whole ([`file_check`]), a damaged part named and an anchor no longer
//! standing said, Word and PowerPoint never opened (ADR 0087).
//!
//! **Paired runs and the noise floor** (S093): each run's [`Measures`] by name; the floor, each measure's
//! difference between two runs of the same harness ([`floor_of`]), kept per task against its key's hash
//! ([`Floor`]); two arms, the levers each sets ([`Arm`]), compared measure by measure ([`compare`]), each
//! difference marked within or beyond the floor ([`mark`]).
//!
//! **Private sets stay out of repositories** (S094): a key says what it is in its [`Marks`], a line
//! `public: true` or `private: true` above its first section. A key, or a folder for answers, inside a git
//! work tree ([`work_tree_of`]) is refused unless the key is a public sample; and a private eval's log
//! keeps its scores only ([`scores_only`]).

use cc_app::figures::{Figure, claim_figures, figures, holds};
use cc_app::{AnswerReport, CitedClaim};
use cc_store::ProjectStore;
use serde::{Deserialize, Serialize};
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
    /// A document key's requirements, in the buyer's words (S095).
    pub requirements: Vec<Requirement>,
    /// The mapped project the key is asked of, from its `## Project` section (S092).
    pub project: Option<String>,
    /// What a run does with the question, from its `## Task` section: an answer when there is none (S095).
    pub task: Task,
}

/// What a key's runs make (S095), from its `## Task` section: an answer, as a research key's; or a document,
/// written by the app's own paths and then reopened in the core to see that it opens cleanly. A file it
/// names is found beside the key unless its path is absolute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Task {
    /// The question asked and its answer scored.
    Answer,
    /// The question researched (S082): its run is planned as an inquiry and may search the web and read
    /// pages where it is offered them, and its answer is scored as an answer's.
    Research,
    /// A response document's empty slots filled from the project, as `harness fill` fills them.
    DraftSection { file: String },
    /// One paragraph of a Word file, counted from 1 as `harness revise` counts, replaced as the agent's
    /// tracked change by the answer's supported claims, its sources in the change's comment.
    ReviseClause { file: String, paragraph: usize },
    /// A deck of the answer's supported claims, each anchored, in a template when one is named.
    Deck { template: Option<String> },
}

impl Task {
    /// Whether the run writes a document.
    pub fn writes(&self) -> bool {
        !matches!(self, Task::Answer | Task::Research)
    }

    /// The task in the person's words.
    pub fn words(&self) -> String {
        match self {
            Task::Answer => "answer the question".into(),
            Task::Research => "research the question".into(),
            Task::DraftSection { file } => format!("fill the response document {file}"),
            Task::ReviseClause { file, paragraph } => {
                format!("revise paragraph {paragraph} of {file} as a tracked change")
            }
            Task::Deck { template: None } => "build a deck".into(),
            Task::Deck {
                template: Some(t), ..
            } => format!("build a deck in the template {t}"),
        }
    }

    /// The file the task reads, when it reads one: the response document, the Word file to revise or the
    /// deck's template.
    pub fn file(&self) -> Option<&str> {
        match self {
            Task::Answer | Task::Research | Task::Deck { template: None } => None,
            Task::DraftSection { file } | Task::ReviseClause { file, .. } => Some(file),
            Task::Deck { template: Some(t) } => Some(t),
        }
    }
}

/// Reads a key's `## Task` section: `kind: answer | research | draft-section | revise-clause | deck`, then the file the
/// kind needs (`file:` for a response document or a Word file to revise, `paragraph:` for the one revised,
/// `template:` for a deck's), each on a line of its own.
fn task_of(section: Option<&str>) -> Result<Task, KeyProblem> {
    let Some(section) = section else {
        return Ok(Task::Answer);
    };
    let field = |name: &str| {
        section.lines().find_map(|l| {
            let l = l.trim().trim_start_matches(['-', '*']).trim();
            let (k, v) = l.split_once(':')?;
            let v = v.trim().trim_matches('`').trim();
            (k.trim().eq_ignore_ascii_case(name) && !v.is_empty()).then(|| v.to_string())
        })
    };
    let file = || field("file").ok_or(KeyProblem::TaskFile);
    match field("kind").map(|k| k.to_lowercase()).as_deref() {
        None | Some("answer") => Ok(Task::Answer),
        Some("research") => Ok(Task::Research),
        Some("draft-section") => Ok(Task::DraftSection { file: file()? }),
        Some("revise-clause") => Ok(Task::ReviseClause {
            file: file()?,
            paragraph: field("paragraph")
                .and_then(|p| p.parse().ok())
                .filter(|p| *p >= 1)
                .ok_or(KeyProblem::TaskParagraph)?,
        }),
        Some("deck") => Ok(Task::Deck {
            template: field("template"),
        }),
        Some(_) => Err(KeyProblem::TaskKind),
    }
}

/// The file's own check (S095): a document a run wrote, reopened in the core and read whole, as Word or as
/// PowerPoint, and each claim its citation map anchors found where it was written. The app never opens
/// Word or PowerPoint to see it (ADR 0087).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileCheck {
    /// `Word` or `PowerPoint`.
    pub format: String,
    /// Every part read; else what failed, naming the damaged part when one is.
    pub opens: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The claims its citation map anchors, and those found standing.
    pub anchors: usize,
    pub standing: usize,
    /// Each anchor not standing, by its id, with what became of it.
    pub lost: Vec<String>,
}

impl FileCheck {
    /// It opens, and every anchor stands.
    pub fn clean(&self) -> bool {
        self.opens && self.lost.is_empty()
    }
}

/// Reopens a written document in the core (S095): a Word file read whole, its text, comments, notes,
/// headers and footers, its structure with its styles and numbering, and its anchors; a deck, its slides'
/// text and notes and its anchors. A file with no citation map has no anchors to lose.
pub fn file_check(bytes: &[u8], deck: bool) -> FileCheck {
    use cc_office::OfficeError;
    let format = if deck { "PowerPoint" } else { "Word" };
    let read = || -> Result<Vec<cc_office::AnchorState>, OfficeError> {
        let anchors = if deck {
            cc_office::deck_text(bytes)?;
            cc_office::read_deck_anchors(bytes)
        } else {
            cc_office::read_markup(bytes)?;
            cc_office::read_blocks_of(bytes)?;
            cc_office::read_anchors(bytes)
        };
        match anchors {
            Err(OfficeError::NoAnchorMap) => Ok(Vec::new()),
            other => other,
        }
    };
    match read() {
        Ok(states) => {
            let lost: Vec<String> = states
                .iter()
                .filter_map(|s| match s {
                    cc_office::AnchorState::Standing { .. } => None,
                    cc_office::AnchorState::Edited { id } => Some(format!("{id} (changed)")),
                    cc_office::AnchorState::Gone { id } => Some(format!("{id} (gone)")),
                })
                .collect();
            FileCheck {
                format: format.into(),
                opens: true,
                problem: None,
                anchors: states.len(),
                standing: states.len() - lost.len(),
                lost,
            }
        }
        Err(e) => FileCheck {
            format: format.into(),
            opens: false,
            problem: Some(e.to_string()),
            anchors: 0,
            standing: 0,
            lost: Vec::new(),
        },
    }
}

/// The file's own check in a sentence (S095).
pub fn file_check_words(c: &FileCheck) -> String {
    match (&c.problem, c.lost.is_empty()) {
        (Some(why), _) => format!("it does not open cleanly as {}: {why}", c.format),
        (None, true) if c.anchors == 0 => {
            format!("it opens cleanly as {}, with no claim anchored", c.format)
        }
        (None, true) => format!(
            "it opens cleanly as {}, all {} anchors standing",
            c.format, c.anchors
        ),
        (None, false) => format!(
            "it opens as {}, but {} of its {} anchors are lost: {}",
            c.format,
            c.lost.len(),
            c.anchors,
            c.lost.join(", ")
        ),
    }
}

/// One requirement of a document key (S095): the buyer's words, the quote that places them in the
/// buyer's file, and the limit the buyer set, if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Requirement {
    pub n: String,
    pub text: String,
    pub file: String,
    pub quote: String,
    pub limit: Option<Limit>,
}

/// A limit on an answer, as the buyer set it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    /// At most this many words.
    Words(usize),
    /// A limit the eval cannot measure yet (pages, characters), kept in the buyer's words.
    Unmeasured(String),
}

/// Reads a limit cell: "300 words", "max. 300 words", "up to 300 words" and "300-word" are words; anything
/// else is kept as said and not measured.
pub fn parse_limit(cell: &str) -> Option<Limit> {
    let cell = cell.trim();
    if cell.is_empty() || cell == "-" {
        return None;
    }
    let lower = cell.to_lowercase();
    if lower.contains("word") {
        let n: String = lower
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit() || *c == ',')
            .filter(|c| *c != ',')
            .collect();
        if let Ok(n) = n.parse() {
            return Some(Limit::Words(n));
        }
    }
    Some(Limit::Unmeasured(cell.to_string()))
}

/// A Markdown table's body rows, each as its trimmed cells, the header (whose first cell is `header`)
/// and the rule left out.
fn table_rows(section: &str, header: &str) -> Vec<Vec<String>> {
    section
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let cells: Vec<String> = l
                .strip_prefix('|')?
                .strip_suffix('|')?
                .split('|')
                .map(|c| c.trim().to_string())
                .collect();
            let first = cells.first()?;
            let rule = cells
                .iter()
                .all(|c| c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' '));
            (!rule && !first.eq_ignore_ascii_case(header)).then_some(cells)
        })
        .collect()
}

fn requirements(section: &str) -> Vec<Requirement> {
    let bare = |c: &str| c.trim().trim_matches('`').trim().to_string();
    table_rows(section, "n")
        .into_iter()
        .filter(|cells| cells.len() >= 4)
        .map(|cells| Requirement {
            n: bare(&cells[0]),
            text: cells[1].clone(),
            file: bare(&cells[2]),
            quote: cells[3].clone(),
            limit: cells.get(4).and_then(|c| parse_limit(c)),
        })
        .filter(|r| {
            !r.n.is_empty() && !r.text.is_empty() && !r.file.is_empty() && !r.quote.is_empty()
        })
        .collect()
}

/// One phrase of a trap the answer must avoid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrapPhrase {
    pub trap: String,
    pub phrase: String,
    /// The page the trap is about, when its phrase is also said on current pages: a claim falls into it
    /// only when it says the phrase and cites this page (on the sales folder, the whiteboard's offer
    /// names are current offers on the outreach plan too).
    pub page: Option<String>,
}

/// Why a key could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyProblem {
    NoQuestion,
    NoRows,
    /// Its `## Task` names a kind the eval does not know (S095).
    TaskKind,
    /// Its task needs a file and names none.
    TaskFile,
    /// Its revise-clause task names no paragraph, counting from 1.
    TaskParagraph,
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
    let requirements = requirements(section(md, "Requirements").unwrap_or(""));
    if rows.is_empty() && requirements.is_empty() {
        return Err(KeyProblem::NoRows);
    }
    let task = task_of(section(md, "Task"))?;
    let expected = section(md, "Expected answer").unwrap_or("");
    let names = names_in(expected);
    Ok(Key {
        question,
        rows,
        names,
        lines: numbered_lines(expected),
        traps: trap_phrases(section(md, "Trap phrases").unwrap_or("")),
        requirements,
        project: section(md, "Project").and_then(|s| {
            s.lines()
                .map(|l| l.trim().trim_matches('`').trim())
                .find(|l| !l.is_empty())
                .map(str::to_string)
        }),
        task,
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

/// The rows `| trap | phrase |`, or `| trap | phrase | page |`, of a key's `## Trap phrases` table.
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
            let (trap, phrase, page) = match cells[..] {
                [trap, phrase] => (trap, phrase, None),
                [trap, phrase, page] => (trap, phrase, Some(page).filter(|p| !p.is_empty())),
                _ => return None,
            };
            let rule = trap.chars().all(|c| c == '-' || c == ':' || c == ' ');
            (!rule && !trap.eq_ignore_ascii_case("trap") && !phrase.is_empty()).then(|| {
                TrapPhrase {
                    trap: trap.to_string(),
                    phrase: phrase.to_string(),
                    page: page.map(str::to_string),
                }
            })
        })
        .collect()
}

/// The traps an answer's claims fall into, each once, in the key's order: a claim says the phrase, and
/// cites the trap's page when it names one.
pub fn traps_hit(answer: &AnswerReport, traps: &[TrapPhrase]) -> Vec<String> {
    let mut hit: Vec<String> = Vec::new();
    for t in traps {
        let phrase = t.phrase.to_lowercase();
        let falls = answer.claims.iter().any(|c| {
            c.text.to_lowercase().contains(&phrase)
                && t.page
                    .as_ref()
                    .is_none_or(|p| c.citations.iter().any(|x| &x.document == p))
        });
        if falls && !hit.contains(&t.trap) {
            hit.push(t.trap.clone());
        }
    }
    hit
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

/// The commitment check (S154): whether a line that answers a requirement says how the respondent will meet
/// it, rather than restate the buyer's terms.
pub const COMMIT_QUESTION: &str =
    "Does the line say how the respondent will meet the requirement, rather than repeat it?";

/// The state the commitment check shows System One for one requirement and one line that answers it.
pub fn commit_state(requirement: &str, line: &str) -> String {
    format!("Requirement: {requirement}\n\nLine: {line}")
}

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
    /// A project's folder holds the file, but the project could not read it.
    FileNotRead,
    /// None of the project's folders holds the file (S092).
    FileAbsent,
    QuoteNotFound,
}

/// Whether one of a project's folders holds a file, by its path in the project: each folder's
/// documents' paths begin with its prefix, the first folder's with nothing (S092).
pub fn held_by(folders: &[(std::path::PathBuf, String)], file: &str) -> bool {
    folders.iter().any(|(path, prefix)| {
        file.strip_prefix(prefix.as_str())
            .filter(|rest| !rest.is_empty())
            .is_some_and(|rest| path.join(rest).is_file())
    })
}

/// Places each row's quote in the project's parsed text; `held` says whether a project's folder holds a
/// file the project has no document for.
pub fn place_rows(
    store: &ProjectStore,
    key: &Key,
    held: &dyn Fn(&str) -> bool,
) -> Result<Vec<Placed>, cc_app::AppError> {
    place_quotes(
        store,
        key.rows.iter().map(|r| (r.file.as_str(), r.quote.as_str())),
        held,
    )
}

/// Places each requirement's quote in the buyer's file, as rows are placed (S095).
pub fn place_requirements(
    store: &ProjectStore,
    key: &Key,
    held: &dyn Fn(&str) -> bool,
) -> Result<Vec<Placed>, cc_app::AppError> {
    place_quotes(
        store,
        key.requirements
            .iter()
            .map(|r| (r.file.as_str(), r.quote.as_str())),
        held,
    )
}

/// Places each quote in its file's parsed text, by the file's path in the project. A file the project
/// has a document for is in its folder; one it has none for is when `held` says so.
pub fn place_quotes<'a>(
    store: &ProjectStore,
    quotes: impl Iterator<Item = (&'a str, &'a str)>,
    held: &dyn Fn(&str) -> bool,
) -> Result<Vec<Placed>, cc_app::AppError> {
    let docs: BTreeMap<String, String> = cc_ingest::documents(store)?
        .into_iter()
        .map(|d| (d.path, d.id))
        .collect();
    let mut out = Vec::new();
    for (file, quote) in quotes {
        let Some(id) = docs.get(file) else {
            out.push(if held(file) {
                Placed::FileNotRead
            } else {
                Placed::FileAbsent
            });
            continue;
        };
        let Some(parsed) = cc_ingest::parsed(store, id)? else {
            out.push(Placed::FileNotRead);
            continue;
        };
        out.push(match cc_extract::find_quote(&parsed.text, quote) {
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

/// The rows a key may not be scored by, each with why (S092): its file is in none of the project's
/// folders, or the file was read and does not hold its quote. A key holding one is refused.
pub fn refused_rows(key: &Key, placed: &[Placed]) -> Vec<String> {
    key.rows
        .iter()
        .zip(placed)
        .filter_map(|(r, p)| match p {
            Placed::FileAbsent => Some(format!(
                "{} ({}: no folder of the project holds it)",
                r.sentence, r.file
            )),
            Placed::QuoteNotFound => Some(format!(
                "{} ({}: its text does not hold the quote)",
                r.sentence, r.file
            )),
            Placed::At { .. } | Placed::FileNotRead => None,
        })
        .collect()
}

/// Whether the support check ran over an answer's claims (S092). When it did not, for want of a model
/// for the checker role or because it failed, no claim is supported and nothing is credited.
pub fn support_checked(answer: &AnswerReport) -> bool {
    answer
        .support
        .as_ref()
        .is_some_and(cc_app::SupportReport::ran)
}

/// The claims a key item may be credited to (S092): each cites a source, and the support check ran,
/// did not mark it as not stated by its sources and did not leave it open (S456), as an answer's
/// claims are kept to write into a document.
pub fn supported_claims(answer: &AnswerReport) -> impl Iterator<Item = &CitedClaim> {
    let checked = support_checked(answer);
    answer.claims.iter().filter(move |c| {
        checked && !c.citations.is_empty() && c.support.is_none() && c.open.is_none()
    })
}

/// The words of an answer's supported claims, for the meaning check.
pub fn supported_texts(answer: &AnswerReport) -> Vec<String> {
    supported_claims(answer).map(|c| c.text.clone()).collect()
}

/// Which rows an answer covers: some citation of a supported claim in the row's file overlapping its
/// quote's span.
pub fn covered(answer: &AnswerReport, placed: &[Placed]) -> Vec<bool> {
    placed
        .iter()
        .map(|p| match p {
            Placed::At { doc_id, start, end } => supported_claims(answer)
                .flat_map(|c| c.citations.iter())
                .any(|c| &c.doc_id == doc_id && c.start < *end && *start < c.end),
            Placed::FileNotRead | Placed::FileAbsent | Placed::QuoteNotFound => false,
        })
        .collect()
}

/// Evidence an answer invented (S092), which must be none: figures its claims state that no passage of
/// the folder holds, and sources its claims cited that the run was never shown or that are not sources.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Invented {
    pub figures: Vec<String>,
    pub sources: Vec<String>,
}

impl Invented {
    pub fn count(&self) -> usize {
        self.figures.len() + self.sources.len()
    }
}

/// The evidence an answer invented: its figures found nowhere, and each citation of a claim the
/// verifier left out for citing what the run was never shown or what is no source (a raw key, a page
/// path, not a handle). A Wiki page was shown, so citing one is not invention.
pub fn invented(figures: &FigureCheck, dropped: &[cc_core::Dropped]) -> Invented {
    use cc_core::Unsupported as U;
    let mut sources: Vec<String> = Vec::new();
    for p in dropped.iter().flat_map(|d| &d.problems) {
        if matches!(p.why, U::NotShown | U::RawKey | U::PagePath | U::NotAHandle)
            && let Some(cite) = &p.cite
        {
            let cite = cite.to_string();
            if !sources.contains(&cite) {
                sources.push(cite);
            }
        }
    }
    Invented {
        figures: figures.nowhere.clone(),
        sources,
    }
}

/// The claims an answer holds that the support check marked as not stated by their sources (S038).
pub fn not_stated(answer: &AnswerReport) -> usize {
    answer.claims.iter().filter(|c| c.support.is_some()).count()
}

/// The claims an answer holds that the support check left open (S456): a fact of each could not be
/// checked to the end. Not stated, and no failed check.
pub fn left_open(answer: &AnswerReport) -> usize {
    answer.claims.iter().filter(|c| c.open.is_some()).count()
}

/// What a run sent the chat model (S458), in tokens by the host's own count: in all its calls, and
/// in those that wrote the answer. None where a call's host gave no count, never a zero standing
/// for one; a run that made no such call sent none, which is a true zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SentTokens {
    pub calls: usize,
    pub chat: Option<u64>,
    pub write: Option<u64>,
}

pub fn sent_tokens(sent: &[cc_app::ChatSent]) -> SentTokens {
    let sum = |writing: bool| {
        sent.iter()
            .filter(|s| !writing || s.wrote())
            .try_fold(0u64, |n, s| Some(n + u64::from(s.tokens?)))
    };
    SentTokens {
        calls: sent.len(),
        chat: sum(false),
        write: sum(true),
    }
}

/// A model a role went to, and its host's address (S092).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub role: String,
    pub model: String,
    pub host: String,
}

/// The models and hosts in the person's words, each role once: "Planner: m at h; Part reader: m at h,
/// n at g".
pub fn routes_words(routes: &[Route]) -> String {
    let mut by_role: Vec<(&str, Vec<String>)> = Vec::new();
    for r in routes {
        let at = format!("{} at {}", r.model, r.host);
        match by_role.iter_mut().find(|(role, _)| *role == r.role) {
            Some((_, ats)) if !ats.contains(&at) => ats.push(at),
            Some(_) => {}
            None => by_role.push((&r.role, vec![at])),
        }
    }
    by_role
        .into_iter()
        .map(|(role, ats)| format!("{role}: {}", ats.join(", ")))
        .collect::<Vec<_>>()
        .join("; ")
}

/// One task's result in a set (S092): its means over its runs, and what its runs spent in all.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskScore {
    pub key: String,
    pub project: String,
    pub runs: u32,
    pub sentences: usize,
    pub sentences_covered: f64,
    pub lines: usize,
    /// Key lines made by meaning, when the check ran on every run.
    pub made: Option<f64>,
    /// Key lines some claim of the answer says, checked or not (S452), when the check ran on every run.
    pub said: Option<f64>,
    pub requirements: usize,
    /// Requirements a supported claim answers, when the requirement check ran on every run; none in a
    /// run whose support check did not run.
    pub requirements_supported: Option<f64>,
    /// Runs whose support check did not run, so that nothing in them was credited.
    pub support_unchecked: u32,
    pub unsupported: f64,
    pub invented: f64,
    /// What every run of the task spent on its own model calls.
    pub spent: cc_core::Meter,
    pub seconds: u64,
    pub models: Vec<Route>,
    /// A document task's runs that wrote a file, and those whose file opened cleanly (S095).
    pub written: u32,
    pub opened_cleanly: u32,
}

/// A set's result (S092): its tasks' means added up, against what they could make, and what all their
/// runs spent.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SetTotals {
    pub tasks: usize,
    pub runs: u32,
    pub sentences: usize,
    pub sentences_covered: f64,
    pub lines: usize,
    /// Key lines made, when the meaning check ran on every run of every task with lines.
    pub made: Option<f64>,
    /// Key lines the answers say, checked or not (S452), measured likewise.
    pub said: Option<f64>,
    pub requirements: usize,
    /// Requirements a supported claim answers, when measured on every task with requirements.
    pub requirements_supported: Option<f64>,
    pub support_unchecked: u32,
    /// Unsupported claims and invented evidence, each task's mean a run added up.
    pub unsupported: f64,
    pub invented: f64,
    pub spent: cc_core::Meter,
    pub seconds: u64,
    pub models: Vec<Route>,
    /// The document tasks' runs that wrote a file, and those whose file opened cleanly (S095).
    pub written: u32,
    pub opened_cleanly: u32,
}

/// Adds up a set's tasks.
pub fn set_totals(tasks: &[TaskScore]) -> SetTotals {
    let sum_of = |f: &dyn Fn(&TaskScore) -> Option<f64>, has: &dyn Fn(&TaskScore) -> bool| {
        let with: Vec<&TaskScore> = tasks.iter().filter(|t| has(t)).collect();
        if with.is_empty() {
            return None;
        }
        with.iter().map(|t| f(t)).sum::<Option<f64>>()
    };
    let mut spent = cc_core::Meter::default();
    let mut models: Vec<Route> = Vec::new();
    for t in tasks {
        spent.add(t.spent);
        for r in &t.models {
            if !models.contains(r) {
                models.push(r.clone());
            }
        }
    }
    SetTotals {
        tasks: tasks.len(),
        runs: tasks.iter().map(|t| t.runs).sum(),
        sentences: tasks.iter().map(|t| t.sentences).sum(),
        sentences_covered: tasks.iter().map(|t| t.sentences_covered).sum(),
        lines: tasks.iter().map(|t| t.lines).sum(),
        made: sum_of(&|t| t.made, &|t| t.lines > 0),
        said: sum_of(&|t| t.said, &|t| t.lines > 0),
        requirements: tasks.iter().map(|t| t.requirements).sum(),
        requirements_supported: sum_of(&|t| t.requirements_supported, &|t| t.requirements > 0),
        support_unchecked: tasks.iter().map(|t| t.support_unchecked).sum(),
        unsupported: tasks.iter().map(|t| t.unsupported).sum(),
        invented: tasks.iter().map(|t| t.invented).sum(),
        spent,
        seconds: tasks.iter().map(|t| t.seconds).sum(),
        models,
        written: tasks.iter().map(|t| t.written).sum(),
        opened_cleanly: tasks.iter().map(|t| t.opened_cleanly).sum(),
    }
}

/// The answer keys of a set: the `*.key.md` files of its folder, by name (S092).
pub fn set_keys(dir: &std::path::Path) -> std::io::Result<Vec<std::path::PathBuf>> {
    let mut keys: Vec<std::path::PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".key.md"))
        })
        .collect();
    keys.sort();
    Ok(keys)
}

/// A name a set or key is known by: its folder's name, or its file's name before `.key.md` or `.md`.
pub fn task_name(path: &std::path::Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    name.strip_suffix(".key.md")
        .or_else(|| name.strip_suffix(".md"))
        .unwrap_or(&name)
        .to_string()
}

/// The day, `YYYY-MM-DD`, in UTC, of a time in seconds since 1970.
pub fn utc_date(secs: u64) -> String {
    // Howard Hinnant's days-to-civil.
    let z = i64::try_from(secs / 86_400).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Where an eval's results are kept (S092): `<data>/eval-log/<date>-<name>.json`, numbered after the
/// first of the day; or why not, when the data folder is inside a repository, since results are never
/// committed.
pub fn log_path(
    data: &std::path::Path,
    date: &str,
    name: &str,
) -> Result<std::path::PathBuf, String> {
    let dir = eval_log_dir(data)?;
    let name = file_safe(name);
    let mut path = dir.join(format!("{date}-{name}.json"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{date}-{name}-{n}.json"));
        n += 1;
    }
    Ok(path)
}

/// What a key says of itself (S094), in lines above its first section: `public: true` marks a public
/// sample, with nothing private in it, which may sit in a repository; `private: true` keeps the key's
/// words out of the eval's log, its scores only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Marks {
    pub public: bool,
    pub private: bool,
}

impl Marks {
    /// Marked public and not also private.
    pub fn is_public(self) -> bool {
        self.public && !self.private
    }
}

/// Reads a key's [`Marks`]: each line above its first `## ` section, front matter included, that reads
/// `public: true` or `private: true` (`yes` too, case and backticks ignored).
pub fn marks(md: &str) -> Marks {
    let mut marks = Marks::default();
    for line in md
        .lines()
        .take_while(|l| !l.trim_start().starts_with("## "))
    {
        let line = line.trim().trim_matches('`').trim();
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let yes = matches!(value.trim().to_ascii_lowercase().as_str(), "true" | "yes");
        match name.trim().to_ascii_lowercase().as_str() {
            "public" => marks.public |= yes,
            "private" => marks.private |= yes,
            _ => {}
        }
    }
    marks
}

/// The git work tree a path lies in, or none (S094): the nearest folder at or above it that holds a
/// `.git` folder, or the `.git` file of a worktree or submodule. A relative path is taken from the
/// current folder, and links are resolved as far as the path exists, so that a link into a repository
/// is found there.
pub fn work_tree_of(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let real = abs
        .ancestors()
        .find_map(|a| {
            let rest = abs.strip_prefix(a).ok()?;
            std::fs::canonicalize(a).ok().map(|c| c.join(rest))
        })
        .unwrap_or_else(|| abs.clone());
    real.ancestors()
        .find(|a| a.join(".git").exists())
        .map(std::path::Path::to_path_buf)
}

/// The fields whose words a private eval's log keeps (S094): the line's kind, the set's name and the arm,
/// the roles, models and hosts, the harness's own states and marks, how each run ended in one word, and
/// the numbers by which key lines, rows and requirements are known. A run's `outcome` sentence is not
/// among them: a failed run's quotes the failure, whose words may be a host's reply or the model's.
const SCORE_WORDS: [&str; 16] = [
    "kind",
    "set",
    "arm",
    "role",
    "roles",
    "model",
    "host",
    "state",
    "measure",
    "mark",
    "ending",
    "sentence",
    "n",
    "not_made",
    "not_answered",
    "best",
];

/// A private eval's log line, its scores only (S094): every number and yes or no is kept, and words only
/// in the fields [`SCORE_WORDS`] names; every other list of words becomes how many it held, and every
/// other word is left out, the question, quotes, files, names, claims, figures and trap phrases among
/// them. The key a line names is given as `task <n>`, its place in the set; a set's summary gives each of
/// its tasks so.
pub fn scores_only(line: &mut serde_json::Value, task: usize) {
    use serde_json::Value;
    fn strip(v: &mut Value, words: bool, task: usize) {
        match v {
            Value::Array(items) => {
                if !words && items.iter().all(Value::is_string) {
                    *v = Value::from(items.len());
                } else {
                    items.retain(|i| words || !i.is_string());
                    for i in items {
                        strip(i, words, task);
                    }
                }
            }
            Value::Object(fields) => {
                fields.retain(|k, f| {
                    !f.is_string() || k == "key" || SCORE_WORDS.contains(&k.as_str())
                });
                for (k, f) in fields.iter_mut() {
                    if k == "key" && f.is_string() {
                        *f = Value::from(format!("task {task}"));
                    } else {
                        strip(f, SCORE_WORDS.contains(&k.as_str()), task);
                    }
                }
            }
            Value::String(_) | Value::Number(_) | Value::Bool(_) | Value::Null => {}
        }
    }
    strip(line, false, task);
    if line["kind"] == "eval_set_summary"
        && let Some(tasks) = line.get_mut("tasks").and_then(Value::as_array_mut)
    {
        for (i, t) in tasks.iter_mut().enumerate() {
            t["key"] = Value::from(format!("task {}", i + 1));
        }
    }
}

/// The data folder's `eval-log` folder, or why results cannot be kept there: a data folder inside a
/// repository, since results are never committed.
fn eval_log_dir(data: &std::path::Path) -> Result<std::path::PathBuf, String> {
    if let Some(repo) = work_tree_of(data) {
        return Err(format!(
            "the data folder is inside the repository {}, and results are never committed",
            repo.display()
        ));
    }
    Ok(data.join("eval-log"))
}

/// A name as a file may carry it: letters, digits, `-`, `_` and `.`, every other character a `-`.
fn file_safe(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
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

/// One passage a response offers the requirement check (S095): an answer's claim, or a Word file's
/// anchored claim or paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub text: String,
    /// It cites a source: a claim with citations, or a Word file's anchored claim.
    pub cited: bool,
    /// It passed the support check (a Word file's anchor still standing), or `None` when no check ran.
    pub supported: Option<bool>,
}

/// An answer with only the claims a document task's file holds (S095), matched by their words, each
/// written claim matching one of the answer's: what a run is credited for. A claim left out of the file, as
/// past a slot's word limit or not supported, is no longer in it; the rest of the answer is kept.
pub fn holding(answer: &AnswerReport, written: &[String]) -> AnswerReport {
    let mut left: Vec<&str> = written.iter().map(String::as_str).collect();
    let mut held = answer.clone();
    held.claims.retain(|c| {
        let at = left.iter().position(|w| *w == c.text);
        at.map(|i| left.remove(i)).is_some()
    });
    held
}

/// An answer's claims as candidates: a claim is supported when it cites, the support check ran, and the
/// check did not mark it as not stated by its sources; unknown when the check did not run.
pub fn candidates_of(answer: &AnswerReport) -> Vec<Candidate> {
    let checked = support_checked(answer);
    answer
        .claims
        .iter()
        .map(|c| {
            let cited = !c.citations.is_empty();
            Candidate {
                text: c.text.clone(),
                cited,
                supported: checked.then(|| cited && c.support.is_none() && c.open.is_none()),
            }
        })
        .collect()
}

/// The words of the candidates a key line may be made by (S092): the supported ones, such as a Word
/// file's anchored claims while their anchors stand.
pub fn supported_candidate_texts(candidates: &[Candidate]) -> Vec<String> {
    candidates
        .iter()
        .filter(|c| c.supported == Some(true))
        .map(|c| c.text.clone())
        .collect()
}

/// A Word file's passages as candidates (S095): each claim the app anchored, cited and supported while
/// its anchor stands; then each paragraph of three words or more, cited by nothing. A file the app did not
/// write has paragraphs only.
pub fn candidates_of_docx(docx: &[u8]) -> Result<Vec<Candidate>, cc_office::OfficeError> {
    let mut out: Vec<Candidate> = match cc_office::read_anchored_claims(docx) {
        Ok(claims) => claims
            .into_iter()
            .filter_map(|c| {
                let text = c.text?;
                Some(Candidate {
                    text,
                    cited: true,
                    supported: Some(matches!(c.state, cc_office::AnchorState::Standing { .. })),
                })
            })
            .collect(),
        Err(cc_office::OfficeError::NoAnchorMap) => Vec::new(),
        Err(e) => return Err(e),
    };
    for line in cc_office::docx_text(docx)?.lines() {
        let line = line.trim().trim_start_matches('#').trim();
        if line.split_whitespace().count() >= 3 {
            out.push(Candidate {
                text: line.to_string(),
                cited: false,
                supported: Some(false),
            });
        }
    }
    Ok(out)
}

/// One requirement's score in one response.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RequirementScore {
    pub n: String,
    /// The best probability over the candidates that one answers it.
    pub best: f64,
    /// Answered in part or whole, at [`MEANING_LINE`]; fully, at [`MEANING_STATED`].
    pub answered: bool,
    pub fully: bool,
    /// Some candidate that answers it cites a source.
    pub cited: bool,
    /// Some candidate that answers it passed the support check; `None` when no check ran.
    pub supported: Option<bool>,
    /// A cited candidate that answers it also says how it will be met (S154); `None` when not checked.
    pub committed: Option<bool>,
    /// The words of the candidates that answer it.
    pub words: usize,
    /// Within the buyer's word limit; `None` when there is none, or it cannot be measured.
    pub within: Option<bool>,
}

/// The requirement check over one response (S095).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Requirements {
    /// The decision model, and its host's address.
    pub model: String,
    pub total: usize,
    pub answered: usize,
    pub fully: usize,
    pub cited: usize,
    /// Requirements a supported candidate answers; `None` when no check ran on any candidate.
    pub supported: Option<usize>,
    /// Requirements a cited candidate answers and commits to (S154); `None` when that was not checked.
    pub committed: Option<usize>,
    /// Requirements with a word limit, and those within it.
    pub limited: usize,
    pub within: usize,
    pub not_answered: Vec<String>,
    pub rows: Vec<RequirementScore>,
}

/// Scores each requirement from `yes[r][c]`, System One's probability that candidate `c` answers
/// requirement `r`, and `commits[r][c]`, its probability that an answering candidate commits to it (S154),
/// asked only of the candidates that answer it; `None` when the commitment check did not run.
pub fn score_requirements(
    model: String,
    requirements: &[Requirement],
    candidates: &[Candidate],
    yes: &[Vec<f64>],
    commits: Option<&[Vec<Option<f64>>]>,
) -> Requirements {
    let rows: Vec<RequirementScore> = requirements
        .iter()
        .zip(yes)
        .enumerate()
        .map(|(ri, (r, ps))| {
            let committed = commits.map(|cs| {
                candidates.iter().enumerate().any(|(ci, c)| {
                    c.cited
                        && ps.get(ci).is_some_and(|p| *p >= MEANING_LINE)
                        && cs
                            .get(ri)
                            .and_then(|row| row.get(ci))
                            .copied()
                            .flatten()
                            .is_some_and(|p| p >= MEANING_LINE)
                })
            });
            let answering: Vec<&Candidate> = candidates
                .iter()
                .zip(ps)
                .filter(|(_, p)| **p >= MEANING_LINE)
                .map(|(c, _)| c)
                .collect();
            let best = ps.iter().copied().fold(0.0, f64::max);
            let words: usize = answering
                .iter()
                .map(|c| c.text.split_whitespace().count())
                .sum();
            let checked = answering.iter().any(|c| c.supported.is_some());
            RequirementScore {
                n: r.n.clone(),
                best,
                answered: best >= MEANING_LINE,
                fully: best >= MEANING_STATED,
                cited: answering.iter().any(|c| c.cited),
                supported: checked.then(|| answering.iter().any(|c| c.supported == Some(true))),
                committed,
                words,
                within: match &r.limit {
                    Some(Limit::Words(n)) if best >= MEANING_LINE => Some(words <= *n),
                    _ => None,
                },
            }
        })
        .collect();
    let any_checked = candidates.iter().any(|c| c.supported.is_some());
    Requirements {
        model,
        total: rows.len(),
        answered: rows.iter().filter(|r| r.answered).count(),
        fully: rows.iter().filter(|r| r.fully).count(),
        cited: rows.iter().filter(|r| r.cited).count(),
        supported: any_checked.then(|| rows.iter().filter(|r| r.supported == Some(true)).count()),
        committed: commits.map(|_| rows.iter().filter(|r| r.committed == Some(true)).count()),
        limited: requirements
            .iter()
            .filter(|r| matches!(r.limit, Some(Limit::Words(_))))
            .count(),
        within: rows.iter().filter(|r| r.within == Some(true)).count(),
        not_answered: rows
            .iter()
            .filter(|r| !r.answered)
            .map(|r| r.n.clone())
            .collect(),
        rows,
    }
}

// ---- Paired runs and the noise floor (S093) ----

/// The measures two runs are compared on (S093), in the order they are said, each with its words: the
/// scores, then what a run should keep at none.
pub const MEASURES: [(&str, &str); 17] = [
    ("sentences", "sentences covered"),
    ("rows", "rows covered"),
    ("said", "key lines the answer says, checked or not"),
    ("made", "key lines made"),
    ("stated", "key lines stated"),
    ("figures_cited", "figures in a cited passage"),
    ("figures_folder", "figures in the folder"),
    ("traps", "traps hit"),
    (
        "requirements_supported",
        "requirements answered by a supported claim",
    ),
    ("answered", "requirements answered by any claim"),
    ("fully", "requirements answered fully"),
    ("requirements_cited", "requirements a cited claim answers"),
    ("committed", "requirements committed to"),
    ("opens", "written files opening cleanly"),
    ("unsupported", "unsupported claims"),
    ("open", "claims left open, their check not finished"),
    ("invented", "invented evidence"),
];

/// The words a measure, or a cost (S054), is said in.
pub fn measure_words(name: &str) -> &str {
    MEASURES
        .iter()
        .chain(COST.iter())
        .find(|(n, _)| *n == name)
        .map_or(name, |(_, w)| w)
}

/// A measure that is a share of a run's figures, said as a percentage.
pub fn is_share(name: &str) -> bool {
    name.starts_with("figures_")
}

/// One run's measures by name (S093); one the run could not take, or the key does not score, is absent.
pub type Measures = BTreeMap<String, f64>;

/// The noise floor (S093): each measure's absolute difference between two runs of the same harness, over
/// the measures both took.
pub fn floor_of(a: &Measures, b: &Measures) -> Measures {
    a.iter()
        .filter_map(|(name, x)| b.get(name).map(|y| (name.clone(), (x - y).abs())))
        .collect()
}

/// A difference read against the noise floor (S093).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// No larger than the floor: two runs of the same harness differ as much, so it is not a result.
    Within,
    /// Larger than the floor.
    Beyond,
    /// No floor is stored for the measure.
    NoFloor,
}

/// How far apart two means may be and still be equal, as means of the same runs need not come out exact.
const SAME: f64 = 1e-9;

/// Marks a difference within or beyond its floor; one no larger than the floor is within it.
pub fn mark(difference: f64, floor: Option<f64>) -> Mark {
    match floor {
        None => Mark::NoFloor,
        Some(f) if difference.abs() <= f + SAME => Mark::Within,
        Some(_) => Mark::Beyond,
    }
}

/// One measure across a paired eval's two arms (S093): each arm's spread over its runs, the difference
/// of their means (arm B's less arm A's), and that difference read against the floor.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Compared {
    pub measure: String,
    pub a: Spread,
    pub b: Spread,
    pub difference: f64,
    pub floor: Option<f64>,
    pub mark: Mark,
}

/// What a run cost (S054), compared beside the measures in a paired eval, each with its words: kept
/// apart from [`MEASURES`], which are what a run scores.
pub const COST: [(&str, &str); 6] = [
    ("calls", "model calls a run"),
    ("tokens", "tokens a run"),
    ("chat_in", "tokens the chat model was sent a run"),
    ("write_in", "tokens the writing of the answer was sent"),
    ("first_word", "seconds to the answer's first word"),
    ("seconds", "seconds to done"),
];

/// Compares two arms' runs on each measure both took, in [`MEASURES`]' order, each difference marked
/// against the floor's measure when a floor is given.
pub fn compare(a: &[Measures], b: &[Measures], floor: Option<&Measures>) -> Vec<Compared> {
    compare_on(&MEASURES, a, b, floor)
}

/// Compares two arms' runs on what they cost (S054), as [`compare`] does their measures: model calls
/// and tokens a run, marked against a floor that holds them.
pub fn compare_cost(a: &[Measures], b: &[Measures], floor: Option<&Measures>) -> Vec<Compared> {
    compare_on(&COST, a, b, floor)
}

fn compare_on(
    names: &[(&str, &str)],
    a: &[Measures],
    b: &[Measures],
    floor: Option<&Measures>,
) -> Vec<Compared> {
    let values = |runs: &[Measures], name: &str| -> Vec<f64> {
        runs.iter().filter_map(|m| m.get(name).copied()).collect()
    };
    names
        .iter()
        .filter_map(|(name, _)| {
            let (va, vb) = (values(a, name), values(b, name));
            if va.is_empty() || vb.is_empty() {
                return None;
            }
            let (a, b) = (spread(&va), spread(&vb));
            let difference = b.mean - a.mean;
            let floor = floor.and_then(|f| f.get(*name).copied());
            Some(Compared {
                measure: (*name).to_string(),
                a,
                b,
                difference,
                floor,
                mark: mark(difference, floor),
            })
        })
        .collect()
}

/// The levers an arm of a paired eval can set (S093, S097), as `lever=value`: each lever's name, the values
/// it takes, and what it switches. Each is on by default (routing acting at its provisional line), as the person's questions run,
/// but lessons, which are off until measured to help (S099); a project is read as it is set unless
/// `passes` names a way (S046).
pub const LEVERS: [(&str, &str, &str); 26] = [
    ("orientation", "on|off", "the Wiki's index orients the run"),
    (
        "summaries",
        "on|off",
        "the project's, folders' and documents' summaries a question starts from",
    ),
    ("meaning", "on|off", "search by meaning beside words"),
    (
        "follow-up",
        "on|off",
        "what an answer, or its reading's parts, found missing looked for with the tools",
    ),
    (
        "after-parts",
        "on|off",
        "after a reading in parts, what its readers did not find looked for",
    ),
    (
        "at-once",
        "on|off",
        "the plan names every lookup and code runs them at once; off, the model chooses them round by round",
    ),
    (
        "material",
        "packet|fit|all|rank|brief",
        "what the writer is shown of what the lookups found: an evidence packet laid out by what is said, all of it while it fits and System One's ranking within the room past that, all of it as found, System One's ranking within a size, or a brief the chat model writes",
    ),
    (
        "route",
        "off|shadow|act",
        "System One asked the task's kind: acting at its provisional line, its choice only recorded, or not asked",
    ),
    ("rerank", "on|off", "System One's reordering of search"),
    (
        "read-whole",
        "on|off",
        "System One's choice of the documents a question reads whole",
    ),
    (
        "pre-check",
        "on|off",
        "System One's check of each fact before the checker's",
    ),
    (
        "correction-thinking",
        "on|off",
        "the support check's one correction thinks before it writes",
    ),
    (
        "passes",
        "one|two",
        "the project's documents read into the graph in one combined pass, or in two (the things, then the links between them), whatever the project is set to",
    ),
    (
        "lessons",
        "on|off",
        "a review after each delivered run, which may write one lesson",
    ),
    (
        "direct",
        "off|thinking|quick",
        "a question about a folder that fits one reading is written from all of it at once, thinking first or not; off, it is searched and looked up as any folder",
    ),
    (
        "full-check",
        "on|off",
        "the full support check: the chat model splits a longer claim, judges what System One is not sure of, and corrects once; off, the default, the quick check: code and System One, the chat model judging only what they leave open, nothing corrected",
    ),
    (
        "links-to-writer",
        "on|off",
        "a plain fact the map answers is written by the chat model from the links that answer it and their quotes alone; off, code writes it from the links in a fixed form",
    ),
    (
        "start-closes-look",
        "on|off",
        "System One's judgement at the start that the Wiki and the map answer the task also closes the writer's further look, so it is offered no look-ups to name; off, it may name them once",
    ),
    (
        "write-think",
        "judged|low|host",
        "how the writer thinks: judged, the default, not at all where System One judged what was found enough and at low effort elsewhere; low, at low effort; host, at the host's own effort",
    ),
    (
        "material-once",
        "on|off",
        "what the evidence packet repeats is left out of the writer's material, so what was found is sent once; off, the material is sent whole beside it",
    ),
    (
        "chosen-whole",
        "on|off",
        "a folder past one reading is written from the documents System One chooses for the question, each whole, where they fit; off, it is searched and looked up as before",
    ),
    (
        "list-by-item",
        "on|off",
        "a question after several things and the state of each is written item by item, each with its state and source; off, as the writer chooses",
    ),
    (
        "short-scores",
        "on|off",
        "System One scores each document for a question past one reading from its summary's first 600 characters; off, from the whole summary",
    ),
    (
        "packet-alone",
        "on|off",
        "where System One judged what was found enough, the writer is sent the evidence packet alone; off, the run's material beside it",
    ),
    (
        "deep-map",
        "on|off",
        "the map reads every document in depth, as before fast prep; off, it makes cards, labels, topics, the graph and the Wiki quickly",
    ),
    (
        "question-cards",
        "on|off",
        "on the fast map System One scores up to 40 cards for a question, taken in turn from search and the question's words, each led by the sentences that share its words; off, search's first 24 cards",
    ),
];

/// The levers the backlog names that cannot be switched yet, each with what it waits on (S097).
pub const LEVERS_WAITING: [(&str, &str); 3] = [
    (
        "chapters",
        "a map writes chapters and their digests (S052), but no run reads a chapter's text yet: a run meets them only in the Wiki's index, which orientation switches",
    ),
    (
        "seed-skills",
        "a module's seed skills are not built yet (E16, modules and angles)",
    ),
    (
        "native-tools",
        "runs make no native tool calls yet: every step is a structured output, and native calls are only measured by the probe",
    ),
];

/// One lever an arm sets: its name as `--arm-b` writes it, and its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lever {
    pub name: &'static str,
    pub value: &'static str,
}

/// The levers arm B sets apart from arm A, as `--arm-b` names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Levers(pub Vec<Lever>);

/// The levers' names, for a refusal: "orientation, summaries, ...".
fn lever_names() -> String {
    LEVERS
        .iter()
        .map(|(name, _, _)| *name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The levers `spec` sets, `lever=value,...`, such as `follow-up=off` (S093, S097). A lever not built yet
/// is refused, saying what it waits on; one not known, saying which there are.
pub fn parse_levers(spec: &str) -> Result<Levers, String> {
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let Some((lever, value)) = part.split_once('=') else {
            return Err(format!(
                "`{part}` sets no value: write lever=value, such as follow-up=off"
            ));
        };
        let (lever, value) = (lever.trim(), value.trim());
        if let Some((_, waits)) = LEVERS_WAITING.iter().find(|(name, _)| *name == lever) {
            return Err(format!("{lever} cannot be switched yet: {waits}"));
        }
        let Some((name, values, _)) = LEVERS.iter().find(|(name, _, _)| *name == lever) else {
            return Err(format!(
                "no lever is called `{lever}`; the levers are {}",
                lever_names()
            ));
        };
        let Some(value) = values.split('|').find(|v| *v == value) else {
            return Err(format!(
                "{name} is {}, not `{value}`",
                values.replace('|', " or ")
            ));
        };
        out.push(Lever { name, value });
    }
    if out.is_empty() {
        return Err("it sets no lever: write lever=value, such as follow-up=off".into());
    }
    Ok(Levers(out))
}

fn on() -> bool {
    true
}

/// How an arm routes the task's kind with System One (S097, S361): acting at its provisional line, as
/// the person's questions do; shadowed, as an arm kept before it acted was run; or not asked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Routing {
    Off,
    #[default]
    Shadow,
    Act,
}

/// How an arm's runs read the project's documents into the graph when its `passes` lever names a way
/// (S046): in one combined pass, or in two. It acts when the project is mapped, not when a question is
/// asked, so an arm that reads the project otherwise than it is set has it read again that way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Passes {
    One,
    Two,
}

/// An arm of a paired eval (S093, S097): the levers its runs are asked with. A floor kept before a lever
/// joined reads it at its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Arm {
    pub follow_up: bool,
    #[serde(default = "on")]
    pub orientation: bool,
    #[serde(default = "on")]
    pub summaries: bool,
    #[serde(default = "on")]
    pub meaning: bool,
    #[serde(default = "on")]
    pub after_parts: bool,
    /// The plan's lookups run at once (S238). A floor kept before the lever joined was asked round by
    /// round, and reads it as off.
    #[serde(default)]
    pub at_once: bool,
    /// What the writer is shown of what the lookups found (S241).
    #[serde(default)]
    pub material: cc_core::WriterMaterial,
    #[serde(default)]
    pub route: Routing,
    #[serde(default = "on")]
    pub rerank: bool,
    #[serde(default = "on")]
    pub read_whole: bool,
    #[serde(default = "on")]
    pub pre_check: bool,
    /// The support check's one correction thinks before it writes (S243): on until measured.
    #[serde(default = "on")]
    pub correction_thinking: bool,
    /// None reads the project as it is set, as arm A always does and a floor kept before the lever
    /// joined did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<Passes>,
    /// A review after each delivered run may write one lesson (S099): off by default.
    #[serde(default)]
    pub lessons: bool,
    /// A folder that fits one reading is written from at once (S450): off unless the arm sets it,
    /// as a floor kept before the lever joined was run.
    #[serde(default)]
    pub direct: cc_core::DirectMode,
    /// The support check asks the chat model too (S451): on, as a floor kept before the lever
    /// joined was run, unless the arm sets the quick check.
    #[serde(default = "on")]
    pub full_check: bool,
    /// The chat model writes a plain fact the map answers (S457): off, as a floor kept before the
    /// lever joined was run, code writing it, unless the arm sets it.
    #[serde(default)]
    pub links_to_writer: bool,
    /// The start judgement closes the writer's further look (S458): off, as a floor kept before the
    /// lever joined was run.
    #[serde(default)]
    pub start_closes_look: bool,
    /// How the writer thinks (S459): at the host's effort, as a floor kept before the lever joined
    /// was run.
    #[serde(default = "host_think")]
    pub write_think: cc_app::WriteThink,
    /// What the packet repeats is left out of the material (S460): off, as a floor kept before the
    /// lever joined was run.
    #[serde(default)]
    pub material_once: bool,
    /// A folder past one reading written from the documents System One chooses (S461): off, as a
    /// floor kept before the lever joined was run.
    #[serde(default)]
    pub chosen_whole: bool,
    /// A list and the state of each written item by item (S462): off, as a floor kept before the
    /// lever joined was run.
    #[serde(default)]
    pub list_by_item: bool,
    /// Each document scored from its summary's first characters (S467): off, from the whole summary.
    #[serde(default)]
    pub short_scores: bool,
    /// The evidence packet alone where System One judged what was found enough (S469): off, the
    /// material beside it.
    #[serde(default)]
    pub packet_alone: bool,
    /// Every document read in depth at map time (arc F1): off, the fast map. An arm kept before arc F1
    /// was mapped in depth.
    #[serde(default = "mapped_in_depth")]
    pub deep_map: bool,
    /// On the fast map, more cards scored for a question, each led by the sentences that share its
    /// words (arc F1's refinement): off, as arc F1 built it, and in an arm kept before.
    #[serde(default)]
    pub question_cards: bool,
}

/// How an arm kept before arc F1 was mapped: in depth.
fn mapped_in_depth() -> bool {
    true
}

/// The writer's thinking of a floor kept before S459.
fn host_think() -> cc_app::WriteThink {
    cc_app::WriteThink::Host
}

impl Default for Arm {
    /// The harness as the person's questions run: every lever on but lessons, System One acting.
    fn default() -> Self {
        Arm {
            follow_up: true,
            orientation: true,
            summaries: true,
            meaning: true,
            after_parts: true,
            at_once: true,
            material: cc_core::WriterMaterial::Packet,
            route: Routing::Act,
            rerank: true,
            read_whole: true,
            pre_check: true,
            correction_thinking: true,
            passes: None,
            lessons: false,
            direct: cc_app::Levers::default().direct,
            full_check: cc_app::Levers::default().full_check,
            links_to_writer: cc_app::Levers::default().links_to_writer,
            start_closes_look: cc_app::Levers::default().start_closes_look,
            write_think: cc_app::Levers::default().write_think,
            material_once: cc_app::Levers::default().material_once,
            chosen_whole: cc_app::Levers::default().chosen_whole,
            list_by_item: cc_app::Levers::default().list_by_item,
            short_scores: cc_app::Levers::default().short_scores,
            packet_alone: cc_app::Levers::default().packet_alone,
            // cc-cli's own tests were written for the deep map, and pin it, as cc-app's do (ADR 0153).
            deep_map: cfg!(test) || cc_app::Levers::default().deep_map,
            question_cards: cc_app::Levers::default().question_cards,
        }
    }
}

impl Arm {
    /// This arm with `levers` set.
    pub fn with(self, levers: &Levers) -> Arm {
        let mut arm = self;
        for lever in &levers.0 {
            let on = lever.value == "on";
            match lever.name {
                "orientation" => arm.orientation = on,
                "summaries" => arm.summaries = on,
                "meaning" => arm.meaning = on,
                "follow-up" => arm.follow_up = on,
                "after-parts" => arm.after_parts = on,
                "at-once" => arm.at_once = on,
                "material" => {
                    arm.material = match lever.value {
                        "rank" => cc_core::WriterMaterial::Rank,
                        "brief" => cc_core::WriterMaterial::Brief,
                        "all" => cc_core::WriterMaterial::All,
                        "fit" => cc_core::WriterMaterial::Fit,
                        _ => cc_core::WriterMaterial::Packet,
                    }
                }
                "route" if lever.value == "off" => arm.route = Routing::Off,
                "route" if lever.value == "shadow" => arm.route = Routing::Shadow,
                "route" => arm.route = Routing::Act,
                "rerank" => arm.rerank = on,
                "read-whole" => arm.read_whole = on,
                "pre-check" => arm.pre_check = on,
                "correction-thinking" => arm.correction_thinking = on,
                "passes" if lever.value == "two" => arm.passes = Some(Passes::Two),
                "passes" => arm.passes = Some(Passes::One),
                "lessons" => arm.lessons = on,
                "direct" => {
                    arm.direct = match lever.value {
                        "thinking" => cc_core::DirectMode::Thinking,
                        "quick" => cc_core::DirectMode::Quick,
                        _ => cc_core::DirectMode::Off,
                    }
                }
                "full-check" => arm.full_check = on,
                "links-to-writer" => arm.links_to_writer = on,
                "start-closes-look" => arm.start_closes_look = on,
                "material-once" => arm.material_once = on,
                "chosen-whole" => arm.chosen_whole = on,
                "list-by-item" => arm.list_by_item = on,
                "short-scores" => arm.short_scores = on,
                "packet-alone" => arm.packet_alone = on,
                "deep-map" => arm.deep_map = on,
                "question-cards" => arm.question_cards = on,
                "write-think" => {
                    arm.write_think = cc_app::WriteThink::from_key(lever.value)
                        .unwrap_or(cc_app::WriteThink::Host)
                }
                // `parse_levers` gives no other.
                _ => {}
            }
        }
        arm
    }

    /// Each lever's name and value, in [`LEVERS`]' order.
    fn values(&self) -> [(&'static str, &'static str); 26] {
        let on = |b: bool| if b { "on" } else { "off" };
        [
            ("orientation", on(self.orientation)),
            ("summaries", on(self.summaries)),
            ("meaning", on(self.meaning)),
            ("follow-up", on(self.follow_up)),
            ("after-parts", on(self.after_parts)),
            ("at-once", on(self.at_once)),
            (
                "material",
                match self.material {
                    cc_core::WriterMaterial::All => "all",
                    cc_core::WriterMaterial::Rank => "rank",
                    cc_core::WriterMaterial::Brief => "brief",
                    cc_core::WriterMaterial::Fit => "fit",
                    cc_core::WriterMaterial::Packet => "packet",
                },
            ),
            (
                "route",
                match self.route {
                    Routing::Off => "off",
                    Routing::Shadow => "shadow",
                    Routing::Act => "act",
                },
            ),
            ("rerank", on(self.rerank)),
            ("read-whole", on(self.read_whole)),
            ("pre-check", on(self.pre_check)),
            ("correction-thinking", on(self.correction_thinking)),
            (
                "passes",
                match self.passes {
                    None => "as set",
                    Some(Passes::One) => "one",
                    Some(Passes::Two) => "two",
                },
            ),
            ("lessons", on(self.lessons)),
            (
                "direct",
                match self.direct {
                    cc_core::DirectMode::Off => "off",
                    cc_core::DirectMode::Thinking => "thinking",
                    cc_core::DirectMode::Quick => "quick",
                },
            ),
            ("full-check", on(self.full_check)),
            ("links-to-writer", on(self.links_to_writer)),
            ("start-closes-look", on(self.start_closes_look)),
            ("write-think", self.write_think.key()),
            ("material-once", on(self.material_once)),
            ("chosen-whole", on(self.chosen_whole)),
            ("list-by-item", on(self.list_by_item)),
            ("short-scores", on(self.short_scores)),
            ("packet-alone", on(self.packet_alone)),
            ("deep-map", on(self.deep_map)),
            ("question-cards", on(self.question_cards)),
        ]
    }

    /// How this arm's runs read a project set to `set` into the graph (S046): as its `passes` lever
    /// names, else as the project is set.
    pub fn reads(&self, set: cc_extract::Passes) -> cc_extract::Passes {
        match self.passes {
            None => set,
            Some(Passes::One) => cc_extract::Passes::One,
            Some(Passes::Two) => cc_extract::Passes::Two,
        }
    }

    /// Whether this arm sets nothing apart from `other` on a project set to `set`: the same levers, and
    /// the same reading of it (S046).
    pub fn same_on(&self, other: &Arm, set: cc_extract::Passes) -> bool {
        Arm {
            passes: None,
            ..*self
        } == Arm {
            passes: None,
            ..*other
        } && self.reads(set) == other.reads(set)
    }

    /// The arm in the person's words: the follow-up, which its own option sets, and each other lever set
    /// apart from its default, "follow-up on, orientation off".
    pub fn words(&self) -> String {
        let default = Arm::default().values();
        let values = self.values();
        let follow_up = values.iter().filter(|(name, _)| *name == "follow-up");
        let others = values
            .iter()
            .zip(default.iter())
            .filter(|((name, v), (_, d))| *name != "follow-up" && v != d)
            .map(|(lever, _)| lever);
        follow_up
            .chain(others)
            .map(|(name, value)| format!("{name} {value}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The app's levers for this arm's runs: those a question is asked with. How the project is read
    /// ([`Arm::reads`]) acts when it is mapped, and an eval reads it so before the arm's runs.
    pub fn levers(&self) -> cc_app::Levers {
        cc_app::Levers {
            orientation: self.orientation,
            summaries: self.summaries,
            meaning: self.meaning,
            follow_up: self.follow_up,
            after_parts: self.after_parts,
            at_once: self.at_once,
            material: self.material,
            route: match self.route {
                Routing::Off => cc_core::RouteMode::Off,
                Routing::Shadow => cc_core::RouteMode::Shadow,
                Routing::Act => cc_app::Levers::default().route,
            },
            // Triage and the choice to look further are no levers of an eval's: they run as the
            // person's questions do.
            triage: cc_app::Levers::default().triage,
            further: cc_app::Levers::default().further,
            pick: cc_app::Levers::default().pick,
            gate: cc_app::Levers::default().gate,
            start: cc_app::Levers::default().start,
            rerank: self.rerank,
            every_summary: cc_app::Levers::default().every_summary,
            read_whole: self.read_whole,
            pre_check: self.pre_check,
            lessons: self.lessons,
            correction_thinking: self.correction_thinking,
            // How a map reads is no lever of an eval's yet: a project is mapped as a person's is.
            reader: cc_app::Levers::default().reader,
            direct: self.direct,
            full_check: self.full_check,
            links_to_writer: self.links_to_writer,
            start_closes_look: self.start_closes_look,
            write_think: self.write_think,
            material_once: self.material_once,
            chosen_whole: self.chosen_whole,
            list_by_item: self.list_by_item,
            short_scores: self.short_scores,
            packet_alone: self.packet_alone,
            deep_map: self.deep_map,
            question_cards: self.question_cards,
        }
    }
}

/// A task's noise floor as kept (S093), in `<data>/eval-log/noise/<set>/<task>.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Floor {
    /// The SHA-256 of the key's file when the floor was measured: a changed key's floor is not read.
    pub key_hash: String,
    pub key: String,
    pub date: String,
    /// The arm both runs were asked on, and the models and hosts they went to.
    pub arm: Arm,
    pub models: Vec<Route>,
    /// The two runs' measures, and the floor drawn from them.
    pub runs: Vec<Measures>,
    pub floor: Measures,
}

/// The set a key's floor is kept under (S093): the name of the folder holding the key and the first eight
/// characters of the SHA-256 of that folder's full path, `keys-1a2b3c4d`, so that a key asked alone and as a
/// task of its set share one floor, and two folders of the same name elsewhere keep theirs apart.
pub fn floor_set(key: &std::path::Path) -> String {
    let key = key.canonicalize().unwrap_or_else(|_| key.to_path_buf());
    let folder = key.parent().unwrap_or(std::path::Path::new(""));
    let name = folder
        .file_name()
        .map_or_else(|| "keys".to_string(), |n| n.to_string_lossy().into_owned());
    let at = cc_app::working::stamp_of(folder.to_string_lossy().as_bytes());
    format!("{name}-{}", &at[..8])
}

/// Where a task's noise floor is kept (S093): `<data>/eval-log/noise/<set>/<task>.json`; or why not, when
/// the data folder is inside a repository.
pub fn floor_path(
    data: &std::path::Path,
    set: &str,
    task: &str,
) -> Result<std::path::PathBuf, String> {
    Ok(eval_log_dir(data)?
        .join("noise")
        .join(file_safe(set))
        .join(format!("{}.json", file_safe(task))))
}

/// The floor kept for a task, from its file's text when there is one, or why none can be read: none kept,
/// the key changed since it was measured, or the file not a floor (S093).
pub fn stored_floor(text: Option<&str>, key_hash: &str) -> Result<Floor, String> {
    let Some(text) = text else {
        return Err("no noise floor is stored for the task".into());
    };
    let floor: Floor = serde_json::from_str(text)
        .map_err(|e| format!("the task's noise floor could not be read ({e})"))?;
    if floor.key_hash != key_hash {
        return Err(format!(
            "the key has changed since its noise floor was measured on {}",
            floor.date
        ));
    }
    Ok(floor)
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

    /// Every quote in the demo key is in its document's parsed text, as extraction finds a quote, the
    /// three in a PDF included (S143).
    #[test]
    fn every_quote_in_the_demo_key_is_found_in_the_mapped_folder() {
        let key = demo_key();
        let root = std::env::temp_dir().join(format!("cc-eval-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let keys = cc_app::Keys::new([7; 32], [9; 32]);
        let app = cc_app::App::open(&root, &keys, cc_app::IfMissing::Create, "the key test")
            .expect("open");
        // A copy: a project keeps its Wiki as a folder in its Working Folder (ADR 0121).
        let folder = copied(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/demo-folder"),
            &root.join("demo-folder"),
        );
        app.new_project("Demo", &folder).expect("project");
        let entry = app.projects().expect("projects").remove(0);
        app.map(&entry, |_| {}).expect("mapped");
        let store = app.open_project(&entry.id).expect("store");
        let folders = [(folder.clone(), String::new())];
        let held = |file: &str| held_by(&folders, file);
        let placed = place_rows(&store, &key, &held).expect("placed");
        let mut unread = Vec::new();
        for (row, p) in key.rows.iter().zip(&placed) {
            match p {
                Placed::At { .. } => {}
                Placed::FileNotRead | Placed::FileAbsent => unread.push(row.file.as_str()),
                Placed::QuoteNotFound => panic!("not in {}: {:?}", row.file, row.quote),
            }
        }
        assert!(unread.is_empty(), "{unread:?}");
        assert!(refused_rows(&key, &placed).is_empty());
        let all = vec![true; key.rows.len()];
        assert_eq!(sentences(&key, &placed, &all), (5, 5));
        // A row whose file no folder holds, and one whose read file does not hold its quote, are
        // refused, each named; a file the folder holds but the project has not read is not (S092).
        let mut bad = key.clone();
        bad.rows[0].file = "99-not-in-the-folder.md".into();
        bad.rows[1].quote = "A sentence no document of the folder holds.".into();
        let placed = place_rows(&store, &bad, &held).expect("placed");
        assert_eq!(placed[0], Placed::FileAbsent);
        assert_eq!(placed[1], Placed::QuoteNotFound);
        assert_eq!(
            refused_rows(&bad, &placed),
            [
                format!(
                    "{} (99-not-in-the-folder.md: no folder of the project holds it)",
                    bad.rows[0].sentence
                ),
                format!(
                    "{} ({}: its text does not hold the quote)",
                    bad.rows[1].sentence, bad.rows[1].file
                ),
            ]
        );
        let unmapped = |_: &str| true;
        bad.rows[0].file = "15-new-since-the-map.md".into();
        let placed = place_rows(&store, &bad, &unmapped).expect("placed");
        assert_eq!(placed[0], Placed::FileNotRead, "held, not yet read");
        assert_eq!(refused_rows(&bad, &placed).len(), 1);
        drop(store);
        drop(app);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn samples() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples")
    }

    /// A copy of the folder `from` at `to`, every file and folder under it: where a test's project
    /// works, since a project keeps its Wiki as a folder in its Working Folder (ADR 0121).
    fn copied(from: &std::path::Path, to: &std::path::Path) -> std::path::PathBuf {
        std::fs::create_dir_all(to).expect("dir");
        for e in std::fs::read_dir(from).expect("the folder") {
            let e = e.expect("entry");
            // A Wiki a person's own window kept in the samples is no part of them (git ignores it).
            if e.file_name() == "wiki" {
                continue;
            }
            if e.path().is_dir() {
                copied(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).expect("copy");
            }
        }
        to.to_path_buf()
    }

    /// The public sample sets (S096, S452): every key of the research set and of the scoreboard over
    /// the demo folder, and of the document set over the bid folder, loads as `harness eval` loads it, before anything is asked: marked
    /// public, so that it runs from inside the repository, its project named, each quote and requirement
    /// placed in its mapped folder, and its task's file read and fitting its task.
    #[test]
    fn every_public_sample_key_loads_with_each_quote_and_requirement_placed() {
        let root = std::env::temp_dir().join(format!("cc-eval-sets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let keys = cc_app::Keys::new([7; 32], [9; 32]);
        let app = cc_app::App::open(
            &root,
            &keys,
            cc_app::IfMissing::Create,
            "the sample sets test",
        )
        .expect("open");
        for (name, folder) in [("Demo", "demo-folder"), ("Bid", "bid-folder")] {
            let copy = copied(&samples().join(folder), &root.join("folders").join(folder));
            app.new_project(name, &copy).expect("project");
        }
        for entry in app.projects().expect("projects") {
            app.map(&entry, |_| {}).expect("mapped");
        }
        let mut kinds = Vec::new();
        for (set, project) in [
            ("research-set", "Demo"),
            ("document-set", "Bid"),
            // The scoreboard's ten tasks over the demo folder (S452).
            ("scoreboard", "Demo"),
        ] {
            let keys = set_keys(&samples().join(set)).expect("the set");
            assert!(keys.len() >= 3, "{set}: {keys:?}");
            for path in keys {
                let at = path.display().to_string();
                let md = std::fs::read_to_string(&path).expect("the key");
                assert!(marks(&md).is_public(), "{at} is not marked public");
                let (task, refused) =
                    crate::load_task(&app, &path, None).unwrap_or_else(|e| panic!("{at}: {e}"));
                assert!(refused.is_empty(), "{at}: {refused:?}");
                assert_eq!(task.project.name, project, "{at}");
                for (row, p) in task.key.rows.iter().zip(&task.placed) {
                    assert!(
                        matches!(p, Placed::At { .. }),
                        "{at}: {p:?} in {}: {:?}",
                        row.file,
                        row.quote
                    );
                }
                for (r, p) in task.key.requirements.iter().zip(&task.req_placed) {
                    assert!(
                        matches!(p, Placed::At { .. }),
                        "{at}: requirement {} {p:?} in {}: {:?}",
                        r.n,
                        r.file,
                        r.quote
                    );
                }
                // Every numbered line of the expected answer has a row that places it.
                let all = vec![true; task.key.rows.len()];
                let (covered, of) = sentences(&task.key, &task.placed, &all);
                assert_eq!(
                    (covered, of),
                    (task.key.lines.len(), task.key.lines.len()),
                    "{at}"
                );
                assert_eq!(
                    task.document.is_some(),
                    task.key.task.file().is_some(),
                    "{at}"
                );
                kinds.push(task.key.task.clone());
            }
        }
        // The document set has a task of each kind: an answer, a form filled, a clause revised, a deck.
        assert!(kinds.contains(&Task::Answer));
        assert!(kinds.contains(&Task::DraftSection {
            file: "response-form.docx".into()
        }));
        assert!(kinds.contains(&Task::ReviseClause {
            file: "draft-contract.docx".into(),
            paragraph: 6
        }));
        assert!(kinds.contains(&Task::Deck { template: None }));
        // The form's five questions and two cells are its empty slots; the clause revised is the
        // contract's completion clause.
        let form = std::fs::read(samples().join("document-set/response-form.docx")).expect("form");
        let slots = cc_office::find_slots(&form).expect("slots");
        let empty = slots.slots.iter().filter(|s| s.existing.trim().is_empty());
        assert_eq!(empty.count(), 7, "{:?}", slots.slots);
        let contract =
            std::fs::read(samples().join("document-set/draft-contract.docx")).expect("contract");
        let blocks = cc_office::read_blocks_of(&contract).expect("blocks");
        assert!(
            blocks
                .iter()
                .find(|b| b.index == 5)
                .is_some_and(|b| b.text.starts_with("4. Completion.")),
            "{blocks:?}"
        );
        drop(app);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The public coding tasks (S096): each a small repository in `samples/coding/<n>-<name>/` with its
    /// task in `task.md` and its key in `key.md`: the one test that passes once the task is done, named
    /// `module.Class.test` and defined in the folder, how to run the tests, and every file the folder holds,
    /// each saying whether it may change. A check of their form only: nothing is run, as the agent cannot
    /// edit files or run a command until its file and shell tools exist (E13).
    #[test]
    fn every_public_coding_task_has_its_task_its_failing_test_and_its_files() {
        let dir = samples().join("coding");
        let mut tasks: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .expect("the coding tasks")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        tasks.sort();
        assert!(tasks.len() >= 5, "{tasks:?}");
        let mut numbers = Vec::new();
        for task in &tasks {
            let name = task_name(task);
            let at = task.display().to_string();
            let (n, slug) = name.split_once('-').expect("named <n>-<name>");
            numbers.push(n.parse::<usize>().expect("numbered"));
            assert!(!slug.is_empty(), "{at}");
            let read = |file: &str| {
                std::fs::read_to_string(task.join(file))
                    .unwrap_or_else(|e| panic!("{at}/{file}: {e}"))
            };
            let words = |md: &str, heading: &str| {
                section(md, heading)
                    .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
                    .unwrap_or_default()
            };
            let task_md = read("task.md");
            assert!(marks(&task_md).is_public(), "{at}/task.md");
            assert!(!words(&task_md, "Task").is_empty(), "{at}: no task");
            let key = read("key.md");
            assert!(marks(&key).is_public(), "{at}/key.md");
            assert!(words(&key, "Run").contains("python3 -m unittest"), "{at}");
            assert!(!words(&key, "Nothing else changes").is_empty(), "{at}");
            let passes = words(&key, "Passes").trim_matches('`').to_string();
            let [module, class, test] = passes.split('.').collect::<Vec<_>>()[..] else {
                panic!("{at}: the test is named module.Class.test, not {passes:?}");
            };
            assert!(test.starts_with("test_"), "{at}: {passes}");
            let test_file = format!("{module}.py");
            let source = read(&test_file);
            assert!(
                source.contains(&format!("class {class}(")),
                "{at}: {passes}"
            );
            assert!(
                source.contains(&format!("def {test}(self")),
                "{at}: {passes}"
            );
            // Every file the folder holds, besides its task and key, is listed, and only those.
            let listed: BTreeMap<String, String> =
                table_rows(section(&key, "Files").unwrap_or(""), "file")
                    .into_iter()
                    .map(|cells| (cells[0].trim_matches('`').to_string(), cells[1].clone()))
                    .collect();
            let mut held: Vec<String> = std::fs::read_dir(task)
                .expect("the task's files")
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|f| !f.starts_with('.') && f != "__pycache__")
                .filter(|f| f != "task.md" && f != "key.md")
                .collect();
            held.sort();
            assert_eq!(listed.keys().cloned().collect::<Vec<_>>(), held, "{at}");
            for (file, change) in &listed {
                assert!(
                    change == "may change" || change == "stays",
                    "{at}: {file} {change:?}"
                );
            }
            assert_eq!(
                listed.get(&test_file).map(String::as_str),
                Some("stays"),
                "{at}"
            );
            assert!(listed.values().any(|c| c == "may change"), "{at}");
        }
        assert_eq!(numbers, (1..=tasks.len()).collect::<Vec<_>>());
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
                phrase: "Harbour Cafe".into(),
                page: None,
            }]
        );
        let mut answer = report(&[("The harbour cafe reopened late.", &[])]);
        assert_eq!(traps_hit(&answer, &key.traps), ["The red herring"]);
        answer.claims.clear();
        assert!(traps_hit(&answer, &key.traps).is_empty());
    }

    #[test]
    fn a_trap_with_a_page_is_hit_only_by_a_claim_citing_that_page() {
        let traps = trap_phrases(
            "| Trap | Phrase | Page |\n| --- | --- | --- |\n| The old offers | connector | Workshop.md |\n",
        );
        assert_eq!(traps[0].page.as_deref(), Some("Workshop.md"));
        let current = report(&[("Lead with the connector.", &[("Outreach.md", 0, 10)])]);
        assert!(
            traps_hit(&current, &traps).is_empty(),
            "a current page's offer"
        );
        let old = report(&[(
            "Lead with the connector.",
            &[("Outreach.md", 0, 10), ("Workshop.md", 0, 10)],
        )]);
        assert_eq!(traps_hit(&old, &traps), ["The old offers"]);
    }

    /// S095: a document task's run is credited for the claims its file holds, each written claim matching
    /// one of the answer's by its words; the rest of the answer, its support check too, is kept.
    #[test]
    fn a_run_is_credited_only_for_the_claims_its_file_holds() {
        let answer = report(&[
            ("Helen Okafor decided the opening date.", &[("plan", 0, 10)]),
            (
                "The exhibition was to open on 14 March.",
                &[("plan", 20, 30)],
            ),
            (
                "Helen Okafor decided the opening date.",
                &[("plan", 40, 50)],
            ),
        ]);
        let held = holding(
            &answer,
            &["Helen Okafor decided the opening date.".to_string()],
        );
        let texts: Vec<&str> = held.claims.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["Helen Okafor decided the opening date."]);
        assert_eq!(held.claims[0].citations[0].start, 0, "the first of the two");
        assert!(support_checked(&held), "the support check is kept");
        assert_eq!(
            covered(
                &held,
                &[
                    Placed::At {
                        doc_id: "plan".into(),
                        start: 0,
                        end: 5
                    },
                    Placed::At {
                        doc_id: "plan".into(),
                        start: 20,
                        end: 25
                    }
                ]
            ),
            [true, false],
            "a quote only the claim left out of the file cites is not covered"
        );
        assert!(holding(&answer, &[]).claims.is_empty(), "nothing written");
    }

    /// A claim's text and its citations, each a document id and a span in characters.
    type TestClaim<'a> = (&'a str, &'a [(&'a str, usize, usize)]);

    fn report(claims: &[TestClaim<'_>]) -> AnswerReport {
        AnswerReport {
            coverage: Vec::new(),
            settings: None,
            kind: None,
            written: None,
            open: false,
            drew_on: Default::default(),
            harness: None,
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
                            place: None,
                        })
                        .collect(),
                    support: None,
                    open: None,
                    references: Vec::new(),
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
            // The support check ran, and stated every claim.
            support: Some(cc_app::SupportReport {
                claims: claims.len(),
                stated: claims.len(),
                ..cc_app::SupportReport::default()
            }),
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
        // Citation markers are not figures, whether or not a correction wrote them into the words.
        let c: Vec<String> = claim_figures("Turnover rose to £7.2m [15][16] [17].")
            .into_iter()
            .map(|f| f.raw)
            .collect();
        assert_eq!(c, ["£7.2m"]);
        assert_eq!(
            cc_app::figures::without_markers("B is 19 [2][3] , as [12] said ."),
            "B is 19, as said."
        );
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
    fn a_claim_marked_not_stated_covers_no_row_and_makes_no_line() {
        let mut answer = report(&[
            ("Helen Okafor decided it.", &[("d", 0, 10)]),
            ("The cases were late.", &[("e", 0, 10)]),
            ("Nothing backs this.", &[]),
        ]);
        let placed = [
            Placed::At {
                doc_id: "d".into(),
                start: 2,
                end: 8,
            },
            Placed::At {
                doc_id: "e".into(),
                start: 2,
                end: 8,
            },
        ];
        assert_eq!(covered(&answer, &placed), [true, true]);
        answer.claims[0].support = Some("Not stated by its sources.".into());
        assert_eq!(
            covered(&answer, &placed),
            [false, true],
            "the claim the check marked carries no row"
        );
        assert_eq!(supported_texts(&answer), ["The cases were late."]);
        assert_eq!(not_stated(&answer), 1);
        // A claim left open carries no row and makes no line either, and is no failed check (S456).
        answer.claims[0].support = None;
        answer.claims[0].open =
            Some("Not checked against its sources: the check was stopped.".into());
        assert_eq!(covered(&answer, &placed), [false, true]);
        assert_eq!(supported_texts(&answer), ["The cases were late."]);
        assert_eq!((not_stated(&answer), left_open(&answer)), (0, 1));
    }

    #[test]
    fn no_claim_is_supported_when_the_support_check_did_not_run() {
        let mut answer = report(&[
            ("Helen Okafor decided it.", &[("d", 0, 10)]),
            ("The cases were late.", &[("e", 0, 10)]),
        ]);
        let placed = [Placed::At {
            doc_id: "d".into(),
            start: 2,
            end: 8,
        }];
        let unchecked = |answer: &AnswerReport| {
            assert!(!support_checked(answer));
            assert_eq!(covered(answer, &placed), [false], "no row is credited");
            assert!(supported_texts(answer).is_empty(), "no line is made");
            assert!(
                candidates_of(answer).iter().all(|c| c.supported.is_none()),
                "a requirement's support is unknown"
            );
        };
        for note in [
            "Not checked fact by fact: there is no model for the checker role.",
            "Not checked fact by fact: the check failed (the host is down).",
        ] {
            answer.support = Some(cc_app::SupportReport {
                claims: 2,
                note: Some(note.into()),
                ..cc_app::SupportReport::default()
            });
            unchecked(&answer);
        }
        answer.support = None;
        unchecked(&answer);
        // A check that ran but could not correct a failing claim marks it; the rest are supported.
        answer.claims[1].support = Some("Not stated by its sources.".into());
        answer.support = Some(cc_app::SupportReport {
            claims: 2,
            stated: 1,
            marked: 1,
            facts: 2,
            note: Some("The failing claims were not corrected (no answer).".into()),
            ..cc_app::SupportReport::default()
        });
        assert!(support_checked(&answer));
        assert_eq!(covered(&answer, &placed), [true]);
        assert_eq!(supported_texts(&answer), ["Helen Okafor decided it."]);
        let c = candidates_of(&answer);
        assert_eq!(
            c.iter().map(|c| c.supported).collect::<Vec<_>>(),
            [Some(true), Some(false)]
        );
    }

    #[test]
    fn invented_evidence_is_figures_found_nowhere_and_sources_never_shown() {
        use cc_core::{Claim, Dropped, Handle, Problem, Unsupported};
        let figures = FigureCheck {
            figures: 3,
            in_cited: 1,
            in_folder: 2,
            nowhere: vec!["£7,500".into()],
        };
        let dropped = |cite: &str, why| Dropped {
            claim: Claim {
                text: "x".into(),
                cites: vec![Handle::parse(cite)],
            },
            problems: vec![Problem {
                cite: Some(Handle::parse(cite)),
                why,
            }],
        };
        let got = invented(
            &figures,
            &[
                dropped("ev_999", Unsupported::NotShown),
                dropped("ev_999", Unsupported::NotShown),
                dropped("P1", Unsupported::CodexPage),
                dropped("a|CAUSED|b", Unsupported::RawKey),
            ],
        );
        assert_eq!(got.figures, ["£7,500"]);
        assert_eq!(
            got.sources,
            ["ev_999", "a|CAUSED|b"],
            "a Wiki page was shown"
        );
        assert_eq!(got.count(), 3);
        assert_eq!(invented(&FigureCheck::default(), &[]).count(), 0);
    }

    #[test]
    fn a_key_names_its_project_and_a_set_is_its_folders_keys() {
        let key = parse_key(
            "## Project\n\n`Demo`\n\n## Question\n\nWhy?\n\n## Supporting quotes\n\n| Sentence | File | Verbatim quote |\n| --- | --- | --- |\n| 1 | a.md | b |\n",
        )
        .expect("key");
        assert_eq!(key.project.as_deref(), Some("Demo"));
        assert_eq!(demo_key().project, None);
        let dir = std::env::temp_dir().join(format!("cc-eval-set-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("inner.key.md")).expect("a folder named like a key");
        for f in ["b.key.md", "a.key.md", "notes.md"] {
            std::fs::write(dir.join(f), "").expect("file");
        }
        let keys = set_keys(&dir).expect("keys");
        let names: Vec<String> = keys.iter().map(|k| task_name(k)).collect();
        assert_eq!(names, ["a", "b"]);
        assert_eq!(task_name(&dir.join("my-set")), "my-set");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_holds_a_file_by_its_path_after_the_folders_prefix() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
        let folders = [
            (root.join("demo-folder"), String::new()),
            (root.join("docx"), "Word › ".to_string()),
        ];
        assert!(held_by(&folders, "01-exhibition-plan.md"));
        assert!(!held_by(&folders, "14-press-cuttings.pdf"));
        assert!(held_by(&folders, "Word › structured.docx"));
        assert!(!held_by(&folders, "Word › "));
        assert!(!held_by(&[], "01-exhibition-plan.md"));
    }

    #[test]
    fn the_log_is_kept_by_date_and_name_never_in_a_repository() {
        assert_eq!(utc_date(0), "1970-01-01");
        assert_eq!(utc_date(1_793_404_800), "2026-10-31");
        assert_eq!(utc_date(951_782_400), "2000-02-29");
        let data = std::env::temp_dir().join(format!("cc-eval-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let first = log_path(&data, "2026-11-10", "my set").expect("a place");
        assert_eq!(first, data.join("eval-log").join("2026-11-10-my-set.json"));
        std::fs::create_dir_all(first.parent().unwrap()).expect("dir");
        std::fs::write(&first, "{}").expect("write");
        assert_eq!(
            log_path(&data, "2026-11-10", "my set").expect("a place"),
            data.join("eval-log").join("2026-11-10-my-set-2.json"),
            "an earlier log of the day is kept"
        );
        std::fs::create_dir_all(data.join("repo").join(".git")).expect("a repository");
        let refused = log_path(&data.join("repo").join("data"), "2026-11-10", "k")
            .expect_err("inside a repository");
        assert!(refused.contains("never committed"), "{refused}");
        let _ = std::fs::remove_dir_all(&data);
    }

    /// S094: a key's marks are read from the lines above its first section, and nowhere else.
    #[test]
    fn a_keys_marks_are_read_above_its_first_section() {
        let public = Marks {
            public: true,
            private: false,
        };
        assert_eq!(
            marks("# A key\n\npublic: true\n\n## Question\n\nQ?\n"),
            public
        );
        assert_eq!(marks("`Public: True`\n## Question\nQ?\n"), public);
        assert_eq!(
            marks("---\nprivate: yes\n---\n# A key\n\n## Question\n\nQ?\n"),
            Marks {
                public: false,
                private: true
            }
        );
        assert_eq!(
            marks("# A key\n\n## Question\n\npublic: true\n"),
            Marks::default(),
            "a line in a section is the key's own text"
        );
        assert_eq!(
            marks("Public: true to its word\nprivate: no\n"),
            Marks::default()
        );
        assert!(public.is_public());
        assert!(
            !Marks {
                public: true,
                private: true
            }
            .is_public(),
            "private wins"
        );
        assert_eq!(
            marks(
                &std::fs::read_to_string(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../samples/demo-folder.key.md"),
                )
                .expect("the demo key")
            ),
            public,
            "the demo key is a public sample"
        );
    }

    /// S094: a path lies in a work tree when a folder at or above it holds `.git`, a folder or a worktree's
    /// file, found through links; a path that does not exist yet is placed by the folders above it.
    #[test]
    fn a_work_tree_is_found_above_a_path_and_through_its_links() {
        let root = std::env::temp_dir().join(format!("cc-work-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["outside", "repo/.git", "repo/keys", "worktree"] {
            std::fs::create_dir_all(root.join(dir)).expect("dir");
        }
        std::fs::write(root.join("worktree/.git"), "gitdir: elsewhere\n").expect("a worktree");
        let real = |p: &str| std::fs::canonicalize(root.join(p)).expect("real");
        assert_eq!(work_tree_of(&root.join("outside/k.key.md")), None);
        assert_eq!(
            work_tree_of(&root.join("repo/keys/k.key.md")),
            Some(real("repo"))
        );
        assert_eq!(
            work_tree_of(&root.join("repo/keys/not/yet/made")),
            Some(real("repo"))
        );
        assert_eq!(
            work_tree_of(&root.join("worktree/k.md")),
            Some(real("worktree"))
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("repo/keys"), root.join("outside/link"))
                .expect("a link");
            assert_eq!(
                work_tree_of(&root.join("outside/link/k.key.md")),
                Some(real("repo")),
                "a link into a repository is followed"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// S094: a private eval's log line keeps its numbers, yes-or-no answers and the harness's own words,
    /// every list of other words as its count, and names its key by its place in the set. A failed run
    /// keeps how it ended in one word, never the failure's sentence, which may quote the host's reply.
    #[test]
    fn a_private_logs_line_keeps_its_scores_and_none_of_its_words() {
        let mut line = serde_json::json!({
            "kind": "eval_run",
            "set": "trial",
            "key": "/somewhere/opening.key.md",
            "project": "Demo",
            "question": "Who set the opening date?",
            "covered": 2,
            "verified": true,
            "arm": "A",
            "names_missing": ["Fen Whitlock"],
            "traps_hit": [],
            "not_scoreable": ["4 (locked.pdf: the project did not read it)"],
            "rows": [{"sentence": "1", "file": "01-plan.md", "state": "covered"}],
            "meaning": {"Ok": {"model": "m at h", "made": 1, "not_made": ["2"], "best": [["1", 0.8], ["2", 0.1]]}},
            "requirements": {"Err": "no model answered: the quote was"},
            "support": {"note": "the check stopped at the claim Helen decided", "facts": 3},
            "invented": {"figures": ["£4m", "40%"], "sources": []},
            "spent": {"calls": 4, "tokens": 168},
            "models": [{"role": "Planner", "model": "m", "host": "h:1"}],
            "outcome": "The model host h:1 refused the request (status 400: no room for Who set the opening date?).",
            "ending": "failed",
            "delivered": false,
        });
        scores_only(&mut line, 2);
        assert_eq!(
            line,
            serde_json::json!({
                "kind": "eval_run",
                "set": "trial",
                "key": "task 2",
                "covered": 2,
                "verified": true,
                "arm": "A",
                "names_missing": 1,
                "traps_hit": 0,
                "not_scoreable": 1,
                "rows": [{"sentence": "1", "state": "covered"}],
                "meaning": {"Ok": {"model": "m at h", "made": 1, "not_made": ["2"], "best": [["1", 0.8], ["2", 0.1]]}},
                "requirements": {},
                "support": {"facts": 3},
                "invented": {"figures": 2, "sources": 0},
                "spent": {"calls": 4, "tokens": 168},
                "models": [{"role": "Planner", "model": "m", "host": "h:1"}],
                "ending": "failed",
                "delivered": false,
            })
        );
        let mut summary = serde_json::json!({
            "kind": "eval_set_summary",
            "set": "trial",
            "tasks": [
                {"key": "opening", "project": "Demo", "runs": 1},
                {"key": "delay", "project": "Demo", "runs": 1},
            ],
            "totals": {"tasks": 2},
        });
        scores_only(&mut summary, 2);
        assert_eq!(
            summary,
            serde_json::json!({
                "kind": "eval_set_summary",
                "set": "trial",
                "tasks": [{"key": "task 1", "runs": 1}, {"key": "task 2", "runs": 1}],
                "totals": {"tasks": 2},
            })
        );
    }

    #[test]
    fn a_sets_totals_add_up_its_tasks() {
        let route = |role: &str, model: &str| Route {
            role: role.into(),
            model: model.into(),
            host: "h:1".into(),
        };
        let task = |sentences, covered, lines, made: Option<f64>, calls| TaskScore {
            key: "k".into(),
            project: "p".into(),
            runs: 2,
            sentences,
            sentences_covered: covered,
            lines,
            made,
            said: made,
            requirements: 0,
            requirements_supported: None,
            support_unchecked: 0,
            unsupported: 0.5,
            invented: 0.0,
            spent: cc_core::Meter {
                calls,
                tokens: 100,
                millis: 0,
                cached: 1,
                cached_tokens: 10,
            },
            seconds: 4,
            models: vec![route("Planner", "m")],
            written: 0,
            opened_cleanly: 0,
        };
        let t = set_totals(&[task(3, 2.0, 5, Some(4.0), 6), task(4, 1.5, 0, None, 4)]);
        assert_eq!((t.tasks, t.runs, t.sentences), (2, 4, 7));
        assert_eq!(t.sentences_covered, 3.5);
        assert_eq!(
            (t.lines, t.made),
            (5, Some(4.0)),
            "a task without lines adds none"
        );
        assert_eq!(t.requirements_supported, None);
        assert_eq!(t.unsupported, 1.0);
        assert_eq!(
            (t.spent.calls, t.spent.tokens, t.spent.cached_tokens),
            (10, 200, 20)
        );
        assert_eq!(t.models, [route("Planner", "m")]);
        let unmeasured = set_totals(&[task(3, 2.0, 5, None, 1)]);
        assert_eq!(unmeasured.made, None, "not measured on every task");
        // Requirements count only when a supported claim answers them; a run whose support check did not
        // run is counted too.
        let doc = |requirements, supported, unchecked| TaskScore {
            requirements,
            requirements_supported: supported,
            support_unchecked: unchecked,
            ..task(0, 0.0, 0, None, 1)
        };
        let t = set_totals(&[
            task(3, 2.0, 5, Some(4.0), 6),
            doc(4, Some(2.5), 1),
            doc(3, Some(1.0), 0),
        ]);
        assert_eq!(
            (
                t.requirements,
                t.requirements_supported,
                t.support_unchecked
            ),
            (7, Some(3.5), 1),
            "a task without requirements adds none"
        );
        let t = set_totals(&[doc(4, Some(2.5), 0), doc(3, None, 0)]);
        assert_eq!(t.requirements_supported, None, "not measured on every task");
        // A document task's files written and opened cleanly add up over the set (S095).
        let files = |written, opened_cleanly| TaskScore {
            written,
            opened_cleanly,
            ..task(0, 0.0, 0, None, 1)
        };
        let t = set_totals(&[files(2, 2), files(2, 1), task(3, 2.0, 5, None, 1)]);
        assert_eq!((t.written, t.opened_cleanly), (4, 3));
        assert_eq!(
            routes_words(&[
                route("Planner", "m"),
                route("Part reader", "m"),
                route("Part reader", "n"),
                route("Part reader", "n"),
            ]),
            "Planner: m at h:1; Part reader: m at h:1, n at h:1"
        );
    }

    #[test]
    fn the_spread_of_runs_is_their_mean_range_and_deviation() {
        let s = spread(&[6.0, 8.0, 10.0]);
        assert_eq!((s.mean, s.min, s.max), (8.0, 6.0, 10.0));
        assert!((s.sd - 1.633).abs() < 0.001);
    }

    const DOC_KEY: &str = "## Question\n\nAnswer the invitation's requirements.\n\n## Requirements\n\n\
| n | requirement | file | quote | limit |\n|---|---|---|---|---|\n\
| 1 | Describe how the service is hosted | `itt.pdf` | describe how the service is hosted | 300 words |\n\
| 2 | Name the team | `itt.pdf` | name the team | 2 pages |\n\
| 3 | Say when work starts | itt.pdf | say when work starts | |\n";

    #[test]
    fn a_document_key_reads_as_its_requirements_with_their_limits() {
        let key = parse_key(DOC_KEY).expect("a key with requirements and no supporting quotes");
        assert!(key.rows.is_empty());
        assert_eq!(key.requirements.len(), 3);
        assert_eq!(
            key.requirements[0],
            Requirement {
                n: "1".into(),
                text: "Describe how the service is hosted".into(),
                file: "itt.pdf".into(),
                quote: "describe how the service is hosted".into(),
                limit: Some(Limit::Words(300)),
            }
        );
        assert_eq!(
            key.requirements[1].limit,
            Some(Limit::Unmeasured("2 pages".into()))
        );
        assert_eq!(key.requirements[2].limit, None);
        assert_eq!(key.requirements[2].file, "itt.pdf");
    }

    #[test]
    fn a_limit_is_read_in_words_or_kept_as_said() {
        assert_eq!(parse_limit("max. 1,500 words"), Some(Limit::Words(1500)));
        assert_eq!(parse_limit("up to 250 words"), Some(Limit::Words(250)));
        assert_eq!(parse_limit("500-word"), Some(Limit::Words(500)));
        assert_eq!(
            parse_limit("one A4 side"),
            Some(Limit::Unmeasured("one A4 side".into()))
        );
        assert_eq!(parse_limit("  "), None);
        assert_eq!(parse_limit("-"), None);
    }

    fn cand(text: &str, cited: bool, supported: Option<bool>) -> Candidate {
        Candidate {
            text: text.into(),
            cited,
            supported,
        }
    }

    #[test]
    fn a_requirement_counts_as_committed_only_when_a_cited_line_that_answers_it_says_how() {
        let key = parse_key(DOC_KEY).unwrap();
        let candidates = [
            cand(
                "We host the service in two UK data centres we run.",
                true,
                Some(true),
            ),
            cand("The service must be hosted in the UK.", true, Some(true)),
            cand("Work starts on 4 May.", false, Some(false)),
        ];
        let yes = vec![
            vec![0.9, 0.8, 0.0],
            vec![0.0, 0.6, 0.0],
            vec![0.0, 0.0, 0.5],
        ];
        // Only the lines that answer were asked; the restated terms do not commit, the uncited line does.
        let commits = vec![
            vec![Some(0.8), Some(0.1), None],
            vec![None, Some(0.2), None],
            vec![None, None, Some(0.9)],
        ];
        let r = score_requirements(
            "m".into(),
            &key.requirements,
            &candidates,
            &yes,
            Some(&commits),
        );
        assert_eq!(r.answered, 3);
        assert_eq!(
            r.committed,
            Some(1),
            "only the hosting line says how; the start date cites nothing"
        );
        assert_eq!(
            r.rows.iter().map(|x| x.committed).collect::<Vec<_>>(),
            [Some(true), Some(false), Some(false)]
        );
        let unchecked = score_requirements("m".into(), &key.requirements, &candidates, &yes, None);
        assert_eq!(
            unchecked.committed, None,
            "not checked when the question did not run"
        );
        assert!(unchecked.rows.iter().all(|x| x.committed.is_none()));
    }

    #[test]
    fn each_requirement_is_scored_answered_cited_supported_and_within_its_limit() {
        let key = parse_key(DOC_KEY).unwrap();
        let candidates = [
            cand(
                "The service is hosted in two UK data centres we run.",
                true,
                Some(true),
            ),
            cand(
                "Hosting is on our own servers, with a standby site.",
                false,
                Some(false),
            ),
            cand("Work starts on 4 May.", true, Some(false)),
        ];
        // yes[requirement][candidate]
        let yes = vec![
            vec![0.9, 0.5, 0.0],
            vec![0.1, 0.0, 0.2],
            vec![0.0, 0.0, 0.4],
        ];
        let r = score_requirements("a model".into(), &key.requirements, &candidates, &yes, None);
        assert_eq!((r.total, r.answered, r.fully, r.cited), (3, 2, 1, 2));
        assert_eq!(
            r.supported,
            Some(1),
            "the start date's claim cites but failed the check"
        );
        assert_eq!(r.not_answered, ["2"]);
        let hosted = &r.rows[0];
        assert_eq!(
            (hosted.answered, hosted.fully, hosted.cited),
            (true, true, true)
        );
        assert_eq!(hosted.supported, Some(true));
        assert_eq!(
            hosted.words, 21,
            "both passages that answer it count against its limit"
        );
        assert_eq!(hosted.within, Some(true));
        assert_eq!((r.limited, r.within), (1, 1));
        assert_eq!(
            r.rows[1].within, None,
            "pages are not measured, and it is not answered"
        );
        assert_eq!(r.rows[2].supported, Some(false));
    }

    #[test]
    fn a_requirement_answered_only_by_text_that_cites_nothing_is_not_cited() {
        let key = parse_key(DOC_KEY).unwrap();
        let candidates = [cand("We host it ourselves.", false, None)];
        let yes = vec![vec![0.8], vec![0.0], vec![0.0]];
        let r = score_requirements("m".into(), &key.requirements, &candidates, &yes, None);
        assert_eq!((r.answered, r.cited), (1, 0));
        assert_eq!(r.supported, None, "no support check ran");
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../samples/docx/editor-spike")
                .join(name),
        )
        .expect("the fixture")
    }

    #[test]
    fn a_word_response_offers_its_anchored_claims_cited_and_its_paragraphs_uncited() {
        let c = candidates_of_docx(&fixture("drafted-answer.docx")).expect("candidates");
        let anchored: Vec<&Candidate> = c.iter().filter(|c| c.cited).collect();
        assert_eq!(anchored.len(), 7);
        assert!(anchored.iter().all(|c| c.supported == Some(true)));
        assert!(c.iter().any(|c| !c.cited), "its paragraphs too");
        assert!(c.iter().all(|c| c.text.split_whitespace().count() >= 3));
        // Saved by the editor with the title changed, the claims still stand.
        let edited =
            candidates_of_docx(&fixture("drafted-answer.edited.docx")).expect("candidates");
        assert_eq!(
            edited.iter().filter(|c| c.supported == Some(true)).count(),
            7
        );
        // Its key lines are judged over those claims only, never its uncited paragraphs (S092).
        let texts = supported_candidate_texts(&c);
        assert_eq!(texts.len(), 7);
        assert!(texts.iter().all(|t| anchored.iter().any(|a| &a.text == t)));
    }

    #[test]
    fn a_word_file_the_app_did_not_write_offers_paragraphs_only() {
        let c = candidates_of_docx(&fixture("structured.docx")).expect("candidates");
        assert!(!c.is_empty());
        assert!(c.iter().all(|c| !c.cited && c.supported == Some(false)));
        assert!(
            supported_candidate_texts(&c).is_empty(),
            "no paragraph makes a key line"
        );
        assert!(candidates_of_docx(b"not a zip").is_err());
    }

    fn measures(pairs: &[(&str, f64)]) -> Measures {
        pairs.iter().map(|(n, v)| ((*n).to_string(), *v)).collect()
    }

    /// S093: the floor is each measure's absolute difference between two runs of the same harness, over the
    /// measures both took.
    #[test]
    fn the_floor_is_each_measures_difference_between_two_runs() {
        let one = measures(&[("rows", 4.0), ("made", 6.0), ("figures_cited", 0.5)]);
        let two = measures(&[("rows", 2.0), ("made", 7.0), ("traps", 1.0)]);
        assert_eq!(
            floor_of(&one, &two),
            measures(&[("made", 1.0), ("rows", 2.0)])
        );
        assert_eq!(floor_of(&one, &one).get("rows"), Some(&0.0));
    }

    /// S093: a difference no larger than its floor is within it, a larger one beyond, either way round;
    /// with no floor, it is marked as having none.
    #[test]
    fn a_difference_is_marked_within_or_beyond_its_floor() {
        assert_eq!(mark(1.0, Some(1.0)), Mark::Within);
        assert_eq!(mark(-0.5, Some(1.0)), Mark::Within);
        assert_eq!(mark(1.5, Some(1.0)), Mark::Beyond);
        assert_eq!(mark(-1.5, Some(1.0)), Mark::Beyond);
        assert_eq!(mark(0.0, Some(0.0)), Mark::Within);
        assert_eq!(mark(0.1, Some(0.0)), Mark::Beyond);
        // Means of the same runs that do not come out exact are still equal.
        assert_eq!(mark((0.1 + 0.2) - 0.3, Some(0.0)), Mark::Within);
        assert_eq!(mark(3.0, None), Mark::NoFloor);
    }

    /// S093: two arms compared on the measures both took, in the order they are said, each difference
    /// (arm B's mean less arm A's) marked against the floor's measure.
    #[test]
    fn two_arms_are_compared_measure_by_measure_against_the_floor() {
        let a = [
            measures(&[("rows", 4.0), ("unsupported", 1.0), ("made", 5.0)]),
            measures(&[("rows", 2.0), ("unsupported", 1.0), ("made", 7.0)]),
        ];
        let b = [
            measures(&[("rows", 6.0), ("unsupported", 2.0)]),
            measures(&[("rows", 6.0), ("unsupported", 1.0)]),
        ];
        let floor = measures(&[("rows", 1.0), ("unsupported", 1.0)]);
        let c = compare(&a, &b, Some(&floor));
        let names: Vec<&str> = c.iter().map(|c| c.measure.as_str()).collect();
        assert_eq!(
            names,
            ["rows", "unsupported"],
            "only measures both arms took"
        );
        assert_eq!(c[0].a.mean, 3.0);
        assert_eq!(c[0].a.min, 2.0);
        assert_eq!(c[0].b.mean, 6.0);
        assert_eq!(c[0].difference, 3.0);
        assert_eq!(c[0].floor, Some(1.0));
        assert_eq!(c[0].mark, Mark::Beyond);
        assert_eq!(c[1].difference, 0.5);
        assert_eq!(c[1].mark, Mark::Within);
        let none = compare(&a, &b, None);
        assert!(
            none.iter()
                .all(|c| c.mark == Mark::NoFloor && c.floor.is_none())
        );
        let partial = compare(&a, &b, Some(&measures(&[("rows", 4.0)])));
        assert_eq!(partial[0].mark, Mark::Within);
        assert_eq!(
            partial[1].mark,
            Mark::NoFloor,
            "the floor lacks that measure"
        );
    }

    /// S093, S097: arm B is arm A with the levers `--arm-b` sets; a lever or value not known is refused,
    /// saying which there are, and a lever not built yet, saying what it waits on.
    #[test]
    fn arm_b_sets_the_levers_named_and_refuses_others() {
        let a = Arm::default();
        let b = a.with(&parse_levers("follow-up=off").expect("levers"));
        assert_eq!(
            b,
            Arm {
                follow_up: false,
                ..a
            }
        );
        assert_eq!(b.words(), "follow-up off");
        assert_eq!(a.words(), "follow-up on");
        assert_eq!(
            a.with(&parse_levers(" follow-up = on ,").expect("levers")),
            a
        );
        let every = a.with(
            &parse_levers(
                "orientation=off,summaries=off,meaning=off,after-parts=off,route=off,rerank=off,read-whole=off,pre-check=off",
            )
            .expect("levers"),
        );
        assert_eq!(
            every.words(),
            "follow-up on, orientation off, summaries off, meaning off, after-parts off, route off, rerank off, read-whole off, pre-check off"
        );
        assert_eq!(
            every.levers(),
            cc_app::Levers {
                orientation: false,
                summaries: false,
                meaning: false,
                follow_up: true,
                after_parts: false,
                at_once: true,
                material: cc_core::WriterMaterial::Packet,
                route: cc_core::RouteMode::Off,
                triage: cc_app::Levers::default().triage,
                further: cc_app::Levers::default().further,
                pick: cc_app::Levers::default().pick,
                gate: cc_app::Levers::default().gate,
                start: cc_app::Levers::default().start,
                rerank: false,
                every_summary: false,
                read_whole: false,
                pre_check: false,
                lessons: false,
                correction_thinking: true,
                reader: cc_app::Levers::default().reader,
                direct: cc_app::Levers::default().direct,
                full_check: cc_app::FULL_CHECK,
                links_to_writer: cc_app::LINKS_TO_WRITER,
                start_closes_look: cc_app::START_CLOSES_LOOK,
                write_think: cc_app::WRITE_THINK,
                material_once: cc_app::MATERIAL_ONCE,
                chosen_whole: cc_app::CHOSEN_WHOLE,
                list_by_item: cc_app::LIST_BY_ITEM,
                short_scores: cc_app::SHORT_SCORES,
                packet_alone: cc_app::PACKET_ALONE,
                // Pinned in this crate's tests; a person's run takes cc_app::DEEP_MAP.
                deep_map: true,
                question_cards: cc_app::QUESTION_CARDS,
            }
        );
        assert_eq!(
            a.levers(),
            cc_app::Levers {
                deep_map: true,
                ..cc_app::Levers::default()
            }
        );
        // S099: lessons are a lever too, the one that is off until arm B, or --lessons, switches it on.
        assert!(!a.lessons && !a.levers().lessons);
        let learning = a.with(&parse_levers("lessons=on").expect("levers"));
        assert!(learning.lessons && learning.levers().lessons);
        assert_eq!(learning.words(), "follow-up on, lessons on");
        assert_eq!(
            learning.with(&parse_levers("lessons=off").expect("levers")),
            a
        );
        assert_eq!(
            parse_levers("lessons=maybe"),
            Err("lessons is on or off, not `maybe`".into())
        );
        // An arm kept before lessons were a lever reads them off.
        let kept = serde_json::to_value(a).expect("json");
        let mut before = kept.clone();
        before.as_object_mut().expect("object").remove("lessons");
        assert_eq!(serde_json::from_value::<Arm>(before).expect("arm"), a);
        assert_eq!(a.with(&parse_levers("route=act").expect("levers")), a);
        let shadowed = a.with(&parse_levers("route=shadow").expect("levers"));
        assert_eq!(shadowed.levers().route, cc_core::RouteMode::Shadow);
        assert_eq!(shadowed.words(), "follow-up on, route shadow");
        assert_eq!(
            a.levers(),
            cc_app::Levers {
                deep_map: true,
                ..cc_app::Levers::default()
            }
        );
        // S046: an arm reads a project as it is set unless its `passes` lever names a way; that acts when
        // the project is mapped, and is no lever of a question's.
        use cc_extract::Passes as Set;
        assert_eq!(a.reads(Set::One), Set::One);
        assert_eq!(a.reads(Set::Two), Set::Two);
        let two = a.with(&parse_levers("passes=two").expect("levers"));
        assert_eq!(
            two,
            Arm {
                passes: Some(Passes::Two),
                ..a
            }
        );
        assert_eq!(
            (two.reads(Set::One), two.reads(Set::Two)),
            (Set::Two, Set::Two)
        );
        assert_eq!(two.words(), "follow-up on, passes two");
        assert_eq!(two.levers(), a.levers());
        // Arm B set to the way the project is read already sets nothing apart, unless another lever does.
        assert!(!two.same_on(&a, Set::One));
        assert!(two.same_on(&a, Set::Two));
        let one = a.with(&parse_levers("passes=one").expect("levers"));
        assert_eq!(one.words(), "follow-up on, passes one");
        assert_eq!(
            (one.reads(Set::One), one.reads(Set::Two)),
            (Set::One, Set::One)
        );
        assert!(one.same_on(&a, Set::One) && !one.same_on(&a, Set::Two));
        assert!(
            !a.with(&parse_levers("passes=two,rerank=off").expect("levers"))
                .same_on(&a, Set::Two)
        );
        // An arm that names no way keeps no `passes`, as a floor kept before the lever joined has none.
        assert!(
            serde_json::to_value(a)
                .expect("json")
                .get("passes")
                .is_none()
        );
        assert_eq!(
            serde_json::from_value::<Arm>(serde_json::to_value(a).expect("json")).expect("arm"),
            a
        );
        assert_eq!(
            parse_levers("passes=on"),
            Err("passes is one or two, not `on`".into())
        );
        assert_eq!(
            serde_json::to_value(two).expect("json")["passes"],
            serde_json::json!("two")
        );
        // S452, S456: the direct path and the full check are levers of an arm, as a person's
        // question runs unless an arm sets them.
        let near = Arm::default().with(&parse_levers("direct=off,full-check=on").expect("levers"));
        assert_eq!(near.direct, cc_core::DirectMode::Off);
        assert!(near.full_check && near.levers().full_check);
        assert_eq!(near.levers().direct, cc_core::DirectMode::Off);
        assert!(
            !Arm::default().full_check,
            "the quick check unless an arm sets the full one"
        );
        assert_eq!(Arm::default().direct, cc_app::Levers::default().direct);
        assert_eq!(
            parse_levers("direct=on"),
            Err("direct is off or thinking or quick, not `on`".into())
        );
        assert_eq!(
            parse_levers("depth=off"),
            Err("no lever is called `depth`; the levers are orientation, summaries, meaning, follow-up, after-parts, at-once, material, route, rerank, read-whole, pre-check, correction-thinking, passes, lessons, direct, full-check, links-to-writer, start-closes-look, write-think, material-once, chosen-whole, list-by-item, short-scores, packet-alone, deep-map, question-cards".into())
        );
        assert_eq!(
            parse_levers("follow-up=sideways"),
            Err("follow-up is on or off, not `sideways`".into())
        );
        assert_eq!(
            parse_levers("route=on"),
            Err("route is off or shadow or act, not `on`".into())
        );
        for (name, waits) in LEVERS_WAITING {
            assert_eq!(
                parse_levers(&format!("follow-up=off,{name}=on")),
                Err(format!("{name} cannot be switched yet: {waits}"))
            );
        }
        // There is no targeted-reading mode to switch, so it is no lever, waiting or built.
        assert_eq!(
            parse_levers("targeted-reading=on"),
            Err("no lever is called `targeted-reading`; the levers are orientation, summaries, meaning, follow-up, after-parts, at-once, material, route, rerank, read-whole, pre-check, correction-thinking, passes, lessons, direct, full-check, links-to-writer, start-closes-look, write-think, material-once, chosen-whole, list-by-item, short-scores, packet-alone, deep-map, question-cards".into())
        );
        assert_eq!(
            parse_levers("follow-up"),
            Err("`follow-up` sets no value: write lever=value, such as follow-up=off".into())
        );
        assert!(parse_levers(" , ").is_err());
        // A floor kept before the other levers joined reads them at their defaults, but for at-once: it
        // was asked round by round (S238).
        let old: Arm = serde_json::from_str(r#"{"follow_up":false}"#).expect("an old arm");
        assert_eq!(
            old,
            Arm {
                follow_up: false,
                at_once: false,
                // Kept before System One acted: it was run shadowed, shown everything as found.
                route: Routing::Shadow,
                material: cc_core::WriterMaterial::All,
                // And before a folder was written from at once (S450), with the full check (S451)
                // and code writing a plain fact from the map's links (S457), with the further look
                // open after the start judgement (S458).
                direct: cc_core::DirectMode::Off,
                full_check: true,
                links_to_writer: false,
                start_closes_look: false,
                write_think: cc_app::WriteThink::Host,
                material_once: false,
                chosen_whole: false,
                list_by_item: false,
                short_scores: false,
                packet_alone: false,
                deep_map: true,
                // And before arc F1's refinement: 24 cards scored, as built.
                question_cards: false,
                ..Arm::default()
            }
        );
        let briefed = a.with(&parse_levers("material=brief").expect("levers"));
        assert_eq!(briefed.levers().material, cc_core::WriterMaterial::Brief);
        assert_eq!(briefed.words(), "follow-up on, material brief");
        let rounds = a.with(&parse_levers("at-once=off").expect("levers"));
        assert!(!rounds.levers().at_once);
        assert_eq!(rounds.words(), "follow-up on, at-once off");
    }

    /// S093: a task's floor is kept under its key's folder and name, never inside a repository, and read
    /// only while its key is the one it was measured on.
    #[test]
    fn a_floor_is_kept_per_task_and_read_only_for_the_same_key() {
        let data = std::env::temp_dir().join(format!("cc-floor-{}", std::process::id()));
        let path = floor_path(&data, "my keys", "who-decided").expect("a place");
        assert_eq!(
            path,
            data.join("eval-log")
                .join("noise")
                .join("my-keys")
                .join("who-decided.json")
        );
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(
            floor_path(repo, "s", "t")
                .expect_err("inside the repository")
                .starts_with("the data folder is inside the repository")
        );
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let set = floor_set(&here.join("Cargo.toml"));
        assert!(set.starts_with("cli-") && set.len() == 12, "{set}");
        assert_eq!(
            set,
            floor_set(&here.join("src/../Cargo.toml")),
            "one folder"
        );
        assert_ne!(
            floor_set(&here.join("src/lib.rs")),
            floor_set(&here.join("src/bin/src/x.key.md")),
            "two folders of one name"
        );

        let floor = Floor {
            key_hash: "abc".into(),
            key: "keys/who-decided.key.md".into(),
            date: "2026-11-10".into(),
            arm: Arm::default(),
            models: vec![],
            runs: vec![measures(&[("rows", 2.0)]), measures(&[("rows", 3.0)])],
            floor: measures(&[("rows", 1.0)]),
        };
        let text = serde_json::to_string(&floor).expect("JSON");
        assert_eq!(stored_floor(Some(&text), "abc"), Ok(floor));
        assert_eq!(
            stored_floor(Some(&text), "def"),
            Err("the key has changed since its noise floor was measured on 2026-11-10".into())
        );
        assert_eq!(
            stored_floor(None, "abc"),
            Err("no noise floor is stored for the task".into())
        );
        assert!(
            stored_floor(Some("{}"), "abc")
                .expect_err("not a floor")
                .starts_with("the task's noise floor could not be read (")
        );
    }

    // ---- Document tasks and the file's own check (S095) ----

    #[test]
    fn a_keys_task_reads_its_kind_and_the_file_it_needs() {
        let key = |task: &str| {
            parse_key(&format!(
                "## Question\n\nWhat do we offer?\n\n## Requirements\n\n| n | requirement | file | quote |\n| --- | --- | --- | --- |\n| 1 | Say what you offer. | terms.md | what you offer |\n\n{task}"
            ))
        };
        assert_eq!(key("").map(|k| k.task), Ok(Task::Answer));
        assert_eq!(
            key("## Task\n\nkind: draft-section\nfile: `response form.docx`\n").map(|k| k.task),
            Ok(Task::DraftSection {
                file: "response form.docx".into()
            })
        );
        assert_eq!(
            key("## Task\n\n- kind: revise-clause\n- file: contract.docx\n- paragraph: 4\n")
                .map(|k| k.task),
            Ok(Task::ReviseClause {
                file: "contract.docx".into(),
                paragraph: 4
            })
        );
        assert_eq!(
            key("## Task\n\nkind: deck\ntemplate: brand.potx\n").map(|k| k.task),
            Ok(Task::Deck {
                template: Some("brand.potx".into())
            })
        );
        assert_eq!(
            key("## Task\n\nkind: Deck\n").map(|k| k.task),
            Ok(Task::Deck { template: None })
        );
        assert_eq!(
            key("## Task\n\nkind: answer\n").map(|k| k.task),
            Ok(Task::Answer)
        );
        // A research task asks the question as research (S082); it writes no file and names none.
        assert_eq!(
            key("## Task\n\nkind: research\n").map(|k| k.task),
            Ok(Task::Research)
        );
        assert!(!Task::Research.writes());
        assert_eq!(Task::Research.file(), None);
        assert_eq!(Task::Research.words(), "research the question");
        // What a task cannot run without is refused when the key is read.
        assert_eq!(key("## Task\n\nkind: poem\n"), Err(KeyProblem::TaskKind));
        assert_eq!(
            key("## Task\n\nkind: draft-section\n"),
            Err(KeyProblem::TaskFile)
        );
        assert_eq!(
            key("## Task\n\nkind: revise-clause\nfile: c.docx\nparagraph: 0\n"),
            Err(KeyProblem::TaskParagraph)
        );
        let t = Task::ReviseClause {
            file: "c.docx".into(),
            paragraph: 2,
        };
        assert!(t.writes() && !Task::Answer.writes());
        assert_eq!(
            t.words(),
            "revise paragraph 2 of c.docx as a tracked change"
        );
        assert_eq!(t.file(), Some("c.docx"));
        assert_eq!(Task::Deck { template: None }.file(), None);
        assert_eq!(
            serde_json::to_value(&t).expect("JSON"),
            serde_json::json!({"kind": "revise-clause", "file": "c.docx", "paragraph": 2})
        );
    }

    fn sample(name: &str) -> Vec<u8> {
        std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../samples")
                .join(name),
        )
        .expect("the sample")
    }

    /// A copy of a package with the stored bytes of one part overwritten, as a disk or a copy might damage
    /// them: its name, its place and the package's directory still there.
    fn damaged(package: &[u8], part: &str) -> Vec<u8> {
        let mut out = package.to_vec();
        let name = part.as_bytes();
        let at = (0..out.len().saturating_sub(30 + name.len()))
            .find(|&i| {
                out[i..i + 4] == *b"PK\x03\x04"
                    && u16::from_le_bytes([out[i + 26], out[i + 27]]) as usize == name.len()
                    && &out[i + 30..i + 30 + name.len()] == name
            })
            .expect("the part's header");
        let extra = u16::from_le_bytes([out[at + 28], out[at + 29]]) as usize;
        let data = at + 30 + name.len() + extra;
        let stored =
            u32::from_le_bytes([out[at + 18], out[at + 19], out[at + 20], out[at + 21]]) as usize;
        let len = stored.clamp(1, 64);
        for b in &mut out[data..data + len] {
            *b ^= 0xA5;
        }
        out
    }

    #[test]
    fn a_word_file_the_app_wrote_reopens_cleanly_with_every_anchor_standing() {
        let c = file_check(&sample("docx/editor-spike/drafted-answer.docx"), false);
        assert!(c.clean(), "{c:?}");
        assert_eq!((c.anchors, c.standing), (7, 7));
        assert_eq!(
            file_check_words(&c),
            "it opens cleanly as Word, all 7 anchors standing"
        );
        // A file the app did not write has no anchors to lose.
        let plain = file_check(&sample("docx/form.docx"), false);
        assert!(plain.clean(), "{plain:?}");
        assert_eq!(
            file_check_words(&plain),
            "it opens cleanly as Word, with no claim anchored"
        );
    }

    #[test]
    fn a_damaged_or_truncated_word_file_is_named_and_a_lost_anchor_said() {
        let bytes = sample("docx/editor-spike/drafted-answer.docx");
        let c = file_check(&damaged(&bytes, "word/document.xml"), false);
        assert!(!c.opens && !c.clean());
        assert_eq!(
            file_check_words(&c),
            "it does not open cleanly as Word: the file is damaged: word/document.xml"
        );
        let cut = file_check(&bytes[..bytes.len() / 2], false);
        assert!(!cut.opens);
        assert_eq!(
            file_check_words(&cut),
            "it does not open cleanly as Word: not a Word file"
        );
        // A claim's paragraph replaced as a tracked change: the file opens, but the anchors of the claims
        // it held no longer stand (the drafted answer's seven run on as one paragraph).
        let replaced = cc_office::replace_paragraph_tracked(
            &bytes,
            &cc_office::ParagraphTarget::Anchor("claim-1".into()),
            "Something else entirely.",
            &cc_office::Revision::agent("2026-11-10T00:00:00Z"),
            None,
        )
        .expect("replaced");
        let edited = file_check(&replaced, false);
        assert!(edited.opens && !edited.clean(), "{edited:?}");
        assert_eq!(edited.lost.len(), 7, "{edited:?}");
        assert!(
            file_check_words(&edited).starts_with(
                "it opens as Word, but 7 of its 7 anchors are lost: claim-1 (changed), "
            ),
            "{}",
            file_check_words(&edited)
        );
    }

    #[test]
    fn a_deck_reopens_cleanly_and_a_damaged_slide_is_named() {
        let claim = |id: &str, text: &str| {
            cc_office::Paragraph::claim(
                text,
                cc_office::Anchor {
                    id: id.into(),
                    evidence: vec![cc_office::EvidenceRef {
                        doc: "plan.md".into(),
                        start: 0,
                        end: 10,
                        snippet_hash: "ab".into(),
                    }],
                },
            )
        };
        let deck = cc_office::write_pptx(
            &cc_office::DeckDraft {
                title: "The plan".into(),
                slides: vec![cc_office::SlideDraft {
                    title: "What changed".into(),
                    bullets: vec![
                        claim("claim-1", "The opening moved to May."),
                        claim("claim-2", "The cases arrived late."),
                    ],
                    notes: None,
                }],
                run: None,
                harness: None,
            },
            None,
        )
        .expect("a deck");
        let c = file_check(&deck, true);
        assert!(c.clean(), "{c:?}");
        assert_eq!(
            file_check_words(&c),
            "it opens cleanly as PowerPoint, all 2 anchors standing"
        );
        let broken = file_check(&damaged(&deck, "ppt/slides/slide2.xml"), true);
        assert_eq!(
            broken.problem.as_deref(),
            Some("the file is damaged: ppt/slides/slide2.xml"),
            "{broken:?}"
        );
        // A Word file is no deck.
        assert_eq!(
            file_check(&sample("docx/form.docx"), true)
                .problem
                .as_deref(),
            Some("not a PowerPoint file")
        );
    }
}
