//! The reader in a map (ADR 0126, S362): System One skims each passage of the folders' documents, in
//! one request a passage, and the passage's skim card is kept. This module turns the skim's questions
//! into the decision interface's and its answers back; the skim itself, and the cards, are
//! [`cc_extract::reader`]'s.

use cc_catalogue::{Catalogued, Entry};
use cc_extract::reader::{AskKind, SkimAsk, SkimSaid};
use cc_models::{Answer, DecisionModel, Question};
use std::collections::BTreeMap;

/// How a map reads the folders' passages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderMode {
    /// As before the reader: the System One gate asks its one question of each passage and, once the
    /// person's labels draw its line, sets passages aside. Kept, and off by default.
    Off,
    /// Every passage is skimmed and its card kept; the closer reading follows the cards' order, the
    /// passages the skim scores low last, and only a reading's caps or a stop leave one for later.
    #[default]
    Order,
    /// The same, and a part the skim scores low throughout is put off and kept, but for the floors
    /// (a document's opening, closing and section starts), a repeatable sample, the parts a part
    /// beside them needs, and a share of each reading kept for what was put off before.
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
) -> Result<SkimSaid, Entry> {
    let answers = model
        .decide(state, &questions(asks))
        .await
        .map_err(|e| e.entry())?;
    Ok(said(asks, &answers))
}
