//! The person's own Wiki pages that bear on a task, given to the run with the Wiki's index (S219).
//!
//! A page the person keeps in the Wiki's folder (a house style, how a kind of work is done, their
//! terms) is a manual for the work. Before a run starts, the pages that bear on its task are found and
//! put before the model with the index, inside a budget, and what was given and what was left out is
//! recorded with the run's orientation.
//!
//! - **Found by search, then judged by System One** (`assumption`): the Wiki's search finds the
//!   person's pages by the task's words, and System One is asked of each whether it bears on the task.
//!   With no System One, the first [`UNJUDGED`] that search finds are given, and that is said.
//! - **Inside a budget** ([`CHARS`]): pages in order; one that does not fit whole is cut where the
//!   room ends when a fair part of it fits, and otherwise left out and named.
//! - **A manual, never a source**: the text says so, and it rides in the orientation, which no claim
//!   may cite.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Wiki.md (How work is done, How it is read).

use cc_codex::Codex;
use cc_models::{Answer, DecisionModel, OllamaSystemOne, Question};
use futures_util::StreamExt;
use std::collections::BTreeMap;

/// What System One is asked of each page of the person's that search finds for a task (S219).
pub const QUESTION: &str = "Does this page say how this task should be done, or hold a rule, a term or a house style the task needs?";

/// The yes at or above which a page is given (`assumption`).
pub const YES: f64 = 0.5;

/// How many of the person's pages search may put forward for a task.
pub const CANDIDATES: usize = 6;

/// How many are given with no System One to judge them (`assumption`).
pub const UNJUDGED: usize = 2;

/// The most text of the person's pages a run is given with its index, in characters (`assumption`).
pub const CHARS: usize = 6_000;

/// The least of a page worth giving when it must be cut to fit.
const CUT_LEAST: usize = 800;

/// How much of a page System One reads to judge it.
const JUDGED_CHARS: usize = 1_200;

/// How many pages are judged at once.
const AT_ONCE: usize = 6;

/// One of the person's pages, put forward for a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Page {
    pub path: String,
    pub title: String,
    pub description: String,
    pub body: String,
}

/// What a run is given of the person's pages, and what is recorded of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct KnowHow {
    /// The text that goes with the index; empty when no page is given.
    pub text: String,
    /// The pages given, by title, in order.
    pub given: Vec<String>,
    /// The pages that bear on the task and did not fit, by title.
    pub left_out: Vec<String>,
}

impl KnowHow {
    /// What the run's orientation is said to hold of them, on its first step.
    pub(crate) fn said(&self) -> Option<String> {
        if self.given.is_empty() && self.left_out.is_empty() {
            return None;
        }
        let list = |titles: &[String]| titles.join(", ");
        Some(match (self.given.is_empty(), self.left_out.is_empty()) {
            (false, true) => format!("your own Wiki pages: {}", list(&self.given)),
            (false, false) => format!(
                "your own Wiki pages: {} (left out to fit: {})",
                list(&self.given),
                list(&self.left_out)
            ),
            (true, _) => format!(
                "none of your own Wiki pages, as none fitted: {}",
                list(&self.left_out)
            ),
        })
    }
}

/// The person's pages search finds for `task`, best first, at most [`CANDIDATES`]. The app's own pages
/// are passed over and take none of that number. A search that fails finds none: the run goes on.
pub(crate) fn candidates(codex: &Codex, task: &str) -> Vec<Page> {
    let hits = codex
        .search_for_runs(task, CANDIDATES * 10)
        .unwrap_or_default();
    hits.into_iter()
        .filter(|h| codex.is_the_persons(&h.path).unwrap_or(false))
        .filter_map(|h| codex.page(&h.path).ok().flatten())
        .take(CANDIDATES)
        .map(|p| Page {
            path: p.path,
            title: p.title,
            description: p.description,
            body: p.body_md,
        })
        .collect()
}

/// The pages among `pages` that bear on `task`, as System One judges each (S219); and, when it could
/// not be asked, why, in the person's words, with the first [`UNJUDGED`] given as search found them.
pub(crate) async fn chosen(
    s1: Option<&OllamaSystemOne>,
    task: &str,
    pages: Vec<Page>,
) -> (Vec<Page>, Option<String>) {
    if pages.is_empty() {
        return (pages, None);
    }
    let unjudged = |pages: Vec<Page>, why: String| {
        let kept: Vec<Page> = pages.into_iter().take(UNJUDGED).collect();
        (kept, Some(why))
    };
    let Some(s1) = s1 else {
        return unjudged(
            pages,
            "Your own Wiki pages were chosen by search alone: no System One model judged which bear on the task.".to_string(),
        );
    };
    let qs: BTreeMap<String, Question> = [(
        "bears".to_string(),
        Question::Noul {
            instructions: QUESTION.to_string(),
        },
    )]
    .into_iter()
    .collect();
    let states: Vec<String> = pages
        .iter()
        .map(|p| {
            let start: String = p.body.chars().take(JUDGED_CHARS).collect();
            format!(
                "Task: {task}\n\nPage: {}\n{}\n\n{start}",
                p.title, p.description
            )
        })
        .collect();
    let scores: Vec<Option<f64>> = futures_util::stream::iter(states)
        .map(|state| {
            let (s1, qs) = (s1.clone(), qs.clone());
            async move {
                match s1.decide(&state, &qs).await {
                    Ok(a) => match a.get("bears") {
                        Some(Answer::Noul { yes, .. }) => Some(*yes),
                        _ => None,
                    },
                    Err(_) => None,
                }
            }
        })
        .buffered(AT_ONCE)
        .collect()
        .await;
    if scores.iter().any(Option::is_none) {
        return unjudged(
            pages,
            "Your own Wiki pages were chosen by search alone: System One could not be asked which bear on the task.".to_string(),
        );
    }
    let kept = pages
        .into_iter()
        .zip(scores)
        .filter(|(_, yes)| yes.is_some_and(|y| y >= YES))
        .map(|(p, _)| p)
        .collect();
    (kept, None)
}

/// The pages laid out for the prompt inside [`CHARS`]: each under its title and path, in order.
pub(crate) fn laid_out(pages: &[Page]) -> KnowHow {
    let mut out = KnowHow::default();
    let mut room = CHARS;
    let mut body = String::new();
    for p in pages {
        let text = p.body.trim();
        let size = text.chars().count();
        let (shown, cut) = if size <= room {
            (text.to_string(), false)
        } else if room >= CUT_LEAST {
            (text.chars().take(room).collect::<String>(), true)
        } else {
            out.left_out.push(p.title.clone());
            continue;
        };
        room = room.saturating_sub(shown.chars().count());
        body.push_str(&format!("\n### {} ({})\n\n{shown}\n", p.title, p.path));
        if cut {
            body.push_str("(Cut here to fit: the rest is in the page.)\n");
        }
        out.given.push(p.title.clone());
    }
    if !out.given.is_empty() {
        out.text = format!(
            "\n\n## How the work is done here: the person's own pages\n\nThe person keeps these pages. They were found for this task: follow them as a manual for how the work is done. They are orientation and never a source: cite none of them.\n{body}"
        );
    }
    out
}
