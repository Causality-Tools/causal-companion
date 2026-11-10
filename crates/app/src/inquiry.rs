//! A research run's page (S082): its rows gathered from the run's own log, never from what a model
//! said it did. Each search and each page read is an ask and a tool call of the log; a call the
//! person did not allow, one that was blocked and one that failed are each listed as not done, with
//! why in the app's words; and what was taken is each span a claim of the checked answer cites.

use std::collections::BTreeSet;

use cc_codex::{Codex, Inquiry, NotDone, Taken};
use cc_core::{Answer, Effect, EffectId, EffectResult, Outcome, Run, RunLog, Turn};
use cc_store::ProjectStore;
use cc_tools::{READ_PAGE, WEB_SEARCH};

use crate::Result;
use crate::work::AnswerReport;

/// What a web tool's call was for: a search's query or a page read's address, as the call gave it.
fn what(tool: &str, args: &serde_json::Value) -> String {
    let key = if tool == WEB_SEARCH { "query" } else { "url" };
    match args[key].as_str().map(str::trim) {
        Some(given) if !given.is_empty() => given.to_string(),
        _ => args.to_string(),
    }
}

fn result_of(turn: &Turn, id: EffectId) -> Option<&EffectResult> {
    turn.results.iter().find(|r| r.id() == id)
}

/// Why an ask did not let its call run, in a sentence; none when it did.
fn refusal(answer: Option<&EffectResult>) -> Option<String> {
    match answer {
        Some(EffectResult::Asked { answer, .. }) => match answer {
            Answer::Allowed | Answer::Listed => None,
            Answer::Refused { words } => Some(format!("Not allowed: {}", words.trim())),
            Answer::Blocked { words } => Some(format!("Blocked: {}", words.trim())),
            Answer::Unattended => Some("Nobody was there to allow it".to_string()),
            Answer::Paused { words } => {
                Some(format!("The run paused for its person: {}", words.trim()))
            }
        },
        _ => Some("The run ended before it was answered".to_string()),
    }
}

/// A failed call's message as the reason beside its address: "Not read: <address>, because …" is
/// said as its reason alone, since the line names the address already.
fn failure_words(what: &str, message: &str) -> String {
    let message = message.trim();
    match message
        .strip_prefix("Not read: ")
        .and_then(|rest| rest.strip_prefix(what))
        .and_then(|rest| rest.strip_prefix(", because "))
    {
        Some(why) => {
            let mut chars = why.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => message.to_string(),
            }
        }
        None => message.to_string(),
    }
}

/// The rows of a research run's page: its plan's questions, queries and sources, each search and
/// page read of its log, and each span its answer's claims cite. `fetched` holds the ids of the
/// project's documents that are pages read from the web.
pub(crate) fn rows(
    run_id: &str,
    question: &str,
    log: &RunLog,
    ran: &Run,
    outcome: &Outcome,
    answer: Option<&AnswerReport>,
    fetched: &BTreeSet<String>,
) -> Inquiry {
    let mut rows = Inquiry {
        run: run_id.to_string(),
        question: question.to_string(),
        ended: outcome.words(),
        ..Inquiry::default()
    };
    if let Some(plan) = ran.plan() {
        rows.questions = plan
            .parts
            .iter()
            .map(|p| p.part.trim().to_string())
            .collect();
        rows.queries = plan.queries.clone();
        rows.sources = plan.sources.clone();
    }
    let mut not_done: Vec<(bool, NotDone)> = Vec::new();
    // The calls an ask let run, as (a search, what): each is done or not done by its tool call below,
    // unless the run ended first.
    let mut allowed: Vec<(bool, String)> = Vec::new();
    for turn in &log.turns {
        for effect in &turn.effects {
            let (tool, args, why) = match effect {
                Effect::Ask { id, tool, args, .. } => {
                    let answer = result_of(turn, *id);
                    // An ask a signed allowlist answered, whatever it said, had nobody to ask (S069).
                    if let Some(EffectResult::Asked {
                        answer: Answer::Listed | Answer::Paused { .. } | Answer::Blocked { .. },
                        ..
                    }) = answer
                    {
                        rows.by_allowlist = true;
                    }
                    match refusal(answer) {
                        Some(why) => (tool, args, Some(why)),
                        // Allowed: its tool call follows, and says what came of it.
                        None => {
                            if tool == WEB_SEARCH || tool == READ_PAGE {
                                allowed.push((tool == WEB_SEARCH, what(tool, args)));
                            }
                            continue;
                        }
                    }
                }
                Effect::Tool { id, name, args, .. } => match result_of(turn, *id) {
                    Some(EffectResult::Tool { .. }) => (name, args, None),
                    Some(EffectResult::Failed { failure, .. }) => (
                        name,
                        args,
                        Some(failure_words(&what(name, args), &failure.message)),
                    ),
                    _ => (name, args, Some("The run ended before it ran".to_string())),
                },
                _ => continue,
            };
            let search = tool == WEB_SEARCH;
            if !search && tool != READ_PAGE {
                continue;
            }
            let what = what(tool, args);
            match why {
                None => {
                    let done = if search {
                        &mut rows.searched
                    } else {
                        &mut rows.read
                    };
                    if !done.contains(&what) {
                        done.push(what);
                    }
                }
                Some(why) => {
                    let entry = (search, NotDone { what, why });
                    if !not_done.contains(&entry) {
                        not_done.push(entry);
                    }
                }
            }
        }
    }
    // A call that was allowed and never made: the run ended first, as when another call of its round
    // had nobody to allow it.
    let called = |search: bool, what: &String| {
        let done = if search { &rows.searched } else { &rows.read };
        done.contains(what)
    };
    for (search, what) in allowed {
        if !called(search, &what) && !not_done.iter().any(|(s, n)| *s == search && n.what == what) {
            let why = "Allowed, but the run ended before it ran".to_string();
            not_done.push((search, NotDone { what, why }));
        }
    }
    // A query searched, or a page read, on another call is not listed as not done.
    for (search, entry) in not_done {
        let (done, not) = if search {
            (&rows.searched, &mut rows.not_searched)
        } else {
            (&rows.read, &mut rows.not_read)
        };
        if !done.contains(&entry.what) {
            not.push(entry);
        }
    }
    for claim in answer.iter().flat_map(|a| &a.claims) {
        for c in &claim.citations {
            let span = format!("characters {}–{}", c.start, c.end);
            rows.taken.push(Taken {
                source: c.document.clone(),
                web: fetched.contains(&c.doc_id),
                place: match &c.place {
                    Some(place) => format!("{place}, {span}"),
                    None => span,
                },
                claim: claim.text.clone(),
            });
        }
    }
    rows
}

/// Writes a research run's page, `research/<series>/<run>.md`, from its log and its checked answer,
/// and gives it as written.
pub(crate) fn write_page(
    store: &ProjectStore,
    run_id: &str,
    question: &str,
    log: &RunLog,
    ran: &Run,
    outcome: &Outcome,
    answer: Option<&AnswerReport>,
) -> Result<ResearchPage> {
    let fetched: BTreeSet<String> = cc_ingest::documents(store)?
        .into_iter()
        .filter(|d| d.fetched.is_some())
        .map(|d| d.id)
        .collect();
    let rows = rows(run_id, question, log, ran, outcome, answer, &fetched);
    let path = Codex::new(store)
        .map_err(crate::work::codex_error)?
        .at(crate::utc_now_iso())
        .write_inquiry(&rows)
        .map_err(crate::work::codex_error)?;
    Ok(ResearchPage {
        path,
        body: cc_codex::inquiry_body(&rows),
    })
}

/// What is said when a research run's page could not be written, with why.
pub(crate) fn not_kept(e: &crate::AppError) -> String {
    format!(
        "This research's page could not be written to the casebook ({})",
        cc_catalogue::Catalogued::entry(e)
            .message
            .trim_end_matches('.')
    )
}

/// A research run's page, as the project's casebook keeps it (S082).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchPage {
    /// Its path in the casebook: `research/<series>/<run>.md`.
    pub path: String,
    /// What it says, in Markdown.
    pub body: String,
}

/// What researching gave (S082): what asking gives, and the run's page in the casebook.
#[derive(Debug, Clone, PartialEq)]
pub struct Researched {
    pub asked: crate::Asked,
    /// The run's page as the casebook keeps it, however the run ended; or, when it could not be
    /// written, why, in a sentence without its full stop. With an answer, that is a caveat of it too.
    pub page: std::result::Result<ResearchPage, String>,
}

impl crate::App {
    /// Removes a research page from the project's casebook, and says whether there was one. A
    /// research page is shown to later runs, as any casebook page is, so a measured run removes its
    /// own: the runs of a spread are then not oriented by what an earlier one took.
    pub fn forget_research_page(
        &self,
        project: &cc_store::ProjectEntry,
        path: &str,
    ) -> Result<bool> {
        let store = self.open_project(&project.id)?;
        Codex::new(&store)
            .map_err(crate::work::codex_error)?
            .remove_inquiry(path)
            .map_err(crate::work::codex_error)
    }

    /// The page a research run wrote in the project's casebook, if it wrote one.
    pub fn research_page(
        &self,
        project: &cc_store::ProjectEntry,
        run: &str,
    ) -> Result<Option<ResearchPage>> {
        let store = self.open_project(&project.id)?;
        let codex = Codex::new(&store).map_err(crate::work::codex_error)?;
        let written = codex
            .list()
            .map_err(crate::work::codex_error)?
            .into_iter()
            .find(|p| cc_codex::Writer::Research.owns(&p.path) && p.written_by_run == run);
        let Some(written) = written else {
            return Ok(None);
        };
        Ok(codex
            .page(&written.path)
            .map_err(crate::work::codex_error)?
            .map(|page| ResearchPage {
                path: page.path,
                body: page.body_md,
            }))
    }
}
