//! A research page, `research/<series>/<run>.md` (S082): what one research run searched, the pages it
//! read and those it did not with why, and what its answer took, written from rows alone. The caller
//! gathers the rows from the run's own log and its checked answer; nothing here reads a model's
//! output or a clock, so the same rows give the same bytes.
//!
//! A series is one line of inquiry: the runs of one question share its folder, a page each. The page
//! holds the app's own words, the queries and addresses the run asked for, and the answer's claims;
//! it never holds the words of a page read, which stay in that page's document.

use crate::{Basis, Codex, Page, Result, Writer};

/// The folder research pages sit under.
const RESEARCH_DIR: &str = "research/";

/// The most lines a section of the page lists before it says how many it left out.
const LINES: usize = 100;

/// The most characters of a question, a query, an address, a reason or a claim the page shows before
/// it says the rest is cut.
const TEXT_BUDGET: usize = 400;

/// The most characters of a series' name, as its folder.
const SERIES_CHARS: usize = 60;

/// The rows a research page is written from: one research run of a line of inquiry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inquiry {
    /// The run, which names the page.
    pub run: String,
    /// The question researched, in the person's words. Its series is named from it.
    pub question: String,
    /// How the run ended, in a sentence.
    pub ended: String,
    /// Whether the run had nobody present and a signed allowlist answered its asks (S069): no person
    /// was asked, and the list allowed, paused or blocked each call.
    pub by_allowlist: bool,
    /// The questions the plan set out to answer, its seed queries and the sources it said bear; all
    /// empty when the run made no plan.
    pub questions: Vec<String>,
    pub queries: Vec<String>,
    pub sources: Vec<String>,
    /// The queries searched, in the order they ran.
    pub searched: Vec<String>,
    /// The queries not searched, each with why.
    pub not_searched: Vec<NotDone>,
    /// The addresses of the pages read, in the order they were first read.
    pub read: Vec<String>,
    /// The addresses of the pages not read, each with why.
    pub not_read: Vec<NotDone>,
    /// What the answer took: each span a claim that stood cites.
    pub taken: Vec<Taken>,
}

/// A search not made or a page not read: the query or the address, and why, in the app's words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotDone {
    pub what: String,
    pub why: String,
}

/// A span the answer took: where it is and the claim that rests on it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    /// The source: a web page's address, or a file's path in the project.
    pub source: String,
    /// Whether the source is a page read from the web.
    pub web: bool,
    /// Where in the source, as a person cites it: "characters 120–180", or a page or a section.
    pub place: String,
    /// The claim that cites it.
    pub claim: String,
}

/// A series' name from its question: lowercase letters and digits, its words joined by hyphens, at
/// most 60 characters, cut at a word; "inquiry" for a question with neither a letter nor a digit.
pub fn series_of(question: &str) -> String {
    let mut slug = String::new();
    for word in question
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let word = word.to_lowercase();
        let longer = slug.chars().count() + word.chars().count() + usize::from(!slug.is_empty());
        if longer > SERIES_CHARS {
            if slug.is_empty() {
                slug = word.chars().take(SERIES_CHARS).collect();
            }
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(&word);
    }
    if slug.is_empty() {
        "inquiry".to_string()
    } else {
        slug
    }
}

/// The path of a run's research page: its series' folder, then the run. A run's name is kept to
/// letters, digits, hyphens and underscores, anything else becoming a hyphen.
pub fn inquiry_path(question: &str, run: &str) -> String {
    let run: String = run
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let run = if run.is_empty() { "run" } else { &run };
    format!("{RESEARCH_DIR}{}/{run}.md", series_of(question))
}

/// Free text on one line, within the page's budget; a cut is shown, never silent.
fn flat(text: &str) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= TEXT_BUDGET {
        return one;
    }
    let cut: String = one.chars().take(TEXT_BUDGET).collect();
    format!("{} …", cut.trim_end())
}

/// A section's lines within its budget, saying how many it left out; `none` when there are none.
fn listed(out: &mut String, lines: &[String], none: &str) {
    if lines.is_empty() {
        out.push_str(&format!("{none}\n"));
        return;
    }
    for l in lines.iter().take(LINES) {
        out.push_str(&format!("- {l}\n"));
    }
    if lines.len() > LINES {
        out.push_str(&format!(
            "- … and {} more, not shown.\n",
            lines.len() - LINES
        ));
    }
}

/// A reason as the end of a line: one sentence, closed with a full stop.
fn reason(why: &str) -> String {
    let why = flat(why);
    if why.ends_with(['.', '!', '?', '…']) {
        why
    } else {
        format!("{why}.")
    }
}

fn not_done(items: &[NotDone]) -> Vec<String> {
    items
        .iter()
        .map(|n| format!("{}: {}", flat(&n.what), reason(&n.why)))
        .collect()
}

/// A research page's body, from its rows alone.
pub fn inquiry_body(rows: &Inquiry) -> String {
    let mut out = format!("# Research: {}\n\n", flat(&rows.question));
    // Who answered the run's asks: its person, or with nobody present its signed allowlist.
    let asked = if rows.by_allowlist {
        "Nobody was present to ask: the run's signed allowlist answered for each search and each \
         page read, and its plan approved none of them."
    } else {
        "Each search and each page read asked before it ran; its plan approved none of them."
    };
    out.push_str(&format!(
        "_What run `{}` searched, read and took. {asked} This page is a record, never a source to \
         cite._\n\n",
        rows.run
    ));
    out.push_str(&format!("- Ended: {}\n", reason(&rows.ended)));

    out.push_str("\n## The inquiry\n\n");
    if rows.questions.is_empty() && rows.queries.is_empty() && rows.sources.is_empty() {
        out.push_str("The run made no plan.\n");
    } else {
        let line = |name: &str, items: &[String], none: &str| {
            let items: Vec<String> = items.iter().map(|i| flat(i)).collect();
            match items.is_empty() {
                true => format!("- {name}: {none}.\n"),
                false => format!("- {name}: {}.\n", items.join("; ")),
            }
        };
        out.push_str(&line("Questions to answer", &rows.questions, "none named"));
        out.push_str(&line("Seed queries", &rows.queries, "none"));
        out.push_str(&line("Sources that bear", &rows.sources, "none named"));
    }

    out.push_str("\n## Searches\n\n");
    let mut searches: Vec<String> = rows
        .searched
        .iter()
        .map(|q| format!("\"{}\": searched.", flat(q)))
        .collect();
    searches.extend(
        rows.not_searched
            .iter()
            .map(|n| format!("\"{}\": not searched. {}", flat(&n.what), reason(&n.why))),
    );
    listed(&mut out, &searches, "No search of the web was asked for.");

    out.push_str("\n## Pages read\n\n");
    let read: Vec<String> = rows.read.iter().map(|a| flat(a)).collect();
    listed(&mut out, &read, "No page was read from the web.");

    out.push_str("\n## Pages not read, and why\n\n");
    listed(
        &mut out,
        &not_done(&rows.not_read),
        "None: every page asked for was read.",
    );

    out.push_str("\n## What was taken\n\nEach span a claim of the answer rests on.\n\n");
    let taken = |web: bool| -> Vec<String> {
        rows.taken
            .iter()
            .filter(|t| t.web == web)
            .map(|t| {
                format!(
                    "{}, {}: {}",
                    flat(&t.source),
                    flat(&t.place),
                    reason(&t.claim)
                )
            })
            .collect()
    };
    out.push_str("### From the web\n\n");
    listed(&mut out, &taken(true), "Nothing.");
    out.push_str("\n### From the project's files\n\n");
    listed(&mut out, &taken(false), "Nothing.");
    out
}

impl Codex<'_> {
    /// Writes a research run's page as the research writer and gives its path: its series' folder,
    /// named from the question, then the run. Every other research page is left as it is.
    pub fn write_inquiry(&self, rows: &Inquiry) -> Result<String> {
        let path = inquiry_path(&rows.question, &rows.run);
        self.write(
            Writer::Research,
            &Page {
                path: path.clone(),
                title: format!("Research: {}", flat(&rows.question)),
                description:
                    "What a research run searched, the pages it read and did not read with why, and what its answer took."
                        .into(),
                body_md: inquiry_body(rows),
                written_by_run: rows.run.clone(),
                as_of: rows.run.clone(),
                basis: Basis::None,
                written_at: String::new(),
                stale: None,
                annotations: Vec::new(),
            },
        )?;
        Ok(path)
    }

    /// Removes one research page, as the research writer, and says whether there was one; every other
    /// page is left as it is. A measured run uses it, so a later run of the same question is not
    /// oriented by what an earlier one took: a research page is shown to runs like any casebook page.
    pub fn remove_inquiry(&self, path: &str) -> Result<bool> {
        let keep: Vec<String> = self
            .rows_listed()?
            .into_iter()
            .map(|(p, _)| p.path)
            .filter(|p| p != path)
            .collect();
        Ok(self.clear(Writer::Research, &keep)? > 0)
    }
}
