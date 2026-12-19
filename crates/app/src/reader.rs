//! The reader in a map (ADR 0126, S362): System One skims each passage of the folders' documents, in
//! one request a passage, and the passage's skim card is kept. This module turns the skim's questions
//! into the decision interface's and its answers back; the skim itself, and the cards, are
//! [`cc_extract::reader`]'s.

use crate::{App, AppError, Result, Routes};
use cc_catalogue::{Catalogued, Entry};
use cc_extract::focus::{FocusAnswer, FocusAsk, FocusKind, FocusSaid};
use cc_extract::reader::locate::{LocateSaid, Located, StateSpan};
use cc_extract::reader::{AskKind, SkimAsk, SkimSaid};
use cc_models::{Answer, DecisionModel, Question};
use cc_store::ProjectEntry;
use std::collections::BTreeMap;

/// How a map reads the folders' passages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderMode {
    /// Every passage is skimmed and its card kept; the closer reading follows the cards' order, the
    /// passages the skim scores low last, and only a reading's caps or a stop leave one for later.
    Order,
    /// The normal reader (S409): the same, and a part the skim scores low throughout is put off and
    /// kept, but for the floors (a document's opening, closing and section starts), a repeatable
    /// sample, the parts a part beside them needs, and a share of each reading kept for what was put
    /// off before. What is put off gets no things, focus or reading in that map.
    #[default]
    Defer,
}

/// How many skim requests are out at once (`assumption`). How often a failed one is tried again is
/// the reading's cap on retries ([`cc_extract::reader::queue::Caps`]).
pub(crate) const SKIM_AT_ONCE: usize = 4;

/// The skim's bundle as the decision interface's questions.
pub(crate) fn questions(asks: &[SkimAsk]) -> BTreeMap<String, Question> {
    asks.iter()
        .map(|a| {
            let q = match &a.kind {
                AskKind::YesNo => Question::Noul {
                    instructions: a.instructions.clone(),
                },
                AskKind::Levels(levels) => Question::Score {
                    instructions: a.instructions.clone(),
                    levels: levels.clone(),
                },
            };
            (a.name.clone(), q)
        })
        .collect()
}

/// The answers as the skim reads them, each from 0 to 1: a yes or no as its probability of yes, a
/// score as its share of the top level. "Too long" for any question is too long for the passage; an
/// answer of another kind than its question is left out, which the skim reads as no card.
pub(crate) fn said(asks: &[SkimAsk], answers: &BTreeMap<String, Answer>) -> SkimSaid {
    let mut out = BTreeMap::new();
    for a in asks {
        match (&a.kind, answers.get(&a.name)) {
            (_, Some(Answer::TooLong)) => return SkimSaid::TooLong,
            (AskKind::YesNo, Some(Answer::Noul { yes, .. })) => {
                out.insert(a.name.clone(), *yes);
            }
            (AskKind::Levels(levels), Some(Answer::Score { score, .. })) => {
                let top = levels.len().saturating_sub(1).max(1) as f64;
                out.insert(a.name.clone(), (score / top).clamp(0.0, 1.0));
            }
            _ => {}
        }
    }
    SkimSaid::Answers(out)
}

/// Asks a decision model one passage's bundle.
pub(crate) async fn ask<M: DecisionModel>(
    model: &M,
    state: &str,
    asks: &[SkimAsk],
) -> std::result::Result<SkimSaid, Entry> {
    let answers = model
        .decide(state, &questions(asks))
        .await
        .map_err(|e| e.entry())?;
    Ok(said(asks, &answers))
}

/// A decision request's failure as a mapping step reads it. One that got no answer at all carries a
/// problem that says so (S445): a host that failed on its own side, with a 5xx, as much as one that
/// could not be reached or sent nothing in time. A step can then tell an outage, which is no try of
/// the passage asked about, from a reply it could not use. The words and what to do are the failure's.
pub(crate) fn decision_failure(e: &cc_models::ModelsError) -> cc_catalogue::Entry {
    let entry = e.entry();
    match e.is_no_answer() && !cc_catalogue::gave_no_answer(entry.problem) {
        true => cc_catalogue::Entry::new(cc_catalogue::NO_ANSWER, entry.message, entry.next_step),
        false => entry,
    }
}

/// Asks a decision model one request of the focus step (S366): the questions about a passage's
/// pairs, or about one pair. A pick comes back with its probability, a yes or no as its yes; an
/// answer of another kind than its question is left out, which the step reads as no answer.
pub(crate) async fn focus_ask<M: DecisionModel>(
    model: &M,
    state: &str,
    asks: &[FocusAsk],
) -> std::result::Result<FocusSaid, Entry> {
    let questions: BTreeMap<String, Question> = asks
        .iter()
        .map(|a| {
            let q = match &a.kind {
                FocusKind::YesNo => Question::Noul {
                    instructions: a.instructions.clone(),
                },
                FocusKind::Pick(options) => Question::Choice {
                    instructions: a.instructions.clone(),
                    criteria: options.clone(),
                },
            };
            (a.name.clone(), q)
        })
        .collect();
    let answers = model
        .decide(state, &questions)
        .await
        .map_err(|e| decision_failure(&e))?;
    let mut out = BTreeMap::new();
    for a in asks {
        match (&a.kind, answers.get(&a.name)) {
            (_, Some(Answer::TooLong)) => return Ok(FocusSaid::TooLong),
            (FocusKind::YesNo, Some(Answer::Noul { yes, .. })) => {
                out.insert(a.name.clone(), FocusAnswer::Yes(*yes));
            }
            (
                FocusKind::Pick(_),
                Some(Answer::Choice {
                    choice,
                    probabilities,
                    confidence,
                }),
            ) => {
                out.insert(
                    a.name.clone(),
                    FocusAnswer::Picked {
                        key: choice.clone(),
                        p: probabilities.get(choice).copied().unwrap_or(*confidence),
                        all: probabilities.clone(),
                    },
                );
            }
            _ => {}
        }
    }
    Ok(FocusSaid::Answers(out))
}

/// The name of the one question a request for spans asks.
const SPAN: &str = "span";

/// Asks a decision model for the spans of `state` that answer `what` (S364): a request of its own,
/// as spans are asked. The spans come back in the state's characters, each already found to be the
/// state's own text at its place, in the unit its host counts in.
pub(crate) async fn locate<M: DecisionModel>(
    model: &M,
    state: &str,
    what: &str,
) -> std::result::Result<LocateSaid, Entry> {
    let questions = BTreeMap::from([(
        SPAN.to_string(),
        Question::Locate {
            instructions: what.to_string(),
        },
    )]);
    let mut answers = model
        .decide(state, &questions)
        .await
        .map_err(|e| e.entry())?;
    Ok(match answers.remove(SPAN) {
        Some(Answer::Locate { spans }) => LocateSaid::Spans(
            spans
                .into_iter()
                .map(|s| StateSpan {
                    start: s.start,
                    end: s.end,
                    text: s.text,
                    score: s.score,
                })
                .collect(),
        ),
        // A checked reply answers the question asked, as its kind or as too long.
        _ => LocateSaid::TooLong,
    })
}

/// The evidence in one passage with `model` as Locate, or with none.
pub(crate) async fn evidence_with<M: DecisionModel>(
    store: &cc_store::ProjectStore,
    ontology: &cc_graph::Ontology,
    chunk_id: &str,
    what: &str,
    model: Option<&M>,
) -> Result<Located> {
    let ask = model.map(|m| async move |state: &str, what: &str| locate(m, state, what).await);
    cc_extract::reader::locate::evidence_in(store, ontology, chunk_id, what, ask)
        .await
        .map_err(|e| AppError::Work(e.entry()))
}

impl App {
    /// The evidence in one passage of a project's documents for `what` (S364), as the source's own
    /// words: found by Locate where a host the project may use serves it, and otherwise taken from
    /// the extraction there is. Either way a span is kept only once code has found it in the source,
    /// inside the passage. The passage is named by its id, and its text is read from the store: no
    /// preview or summary is ever what Locate reads.
    pub async fn evidence_in(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        chunk_id: &str,
        what: &str,
    ) -> Result<Located> {
        let store = self.open_project(&project.id)?;
        let ontology = self.modules().ontology_of(&store)?;
        let model = routes.locate_model(Some(&project.id));
        evidence_with(&store, &ontology, chunk_id, what, model.as_ref()).await
    }
}
