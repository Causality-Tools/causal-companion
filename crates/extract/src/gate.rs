//! The passage labels (S021, S127): the skim's question "anything here worth the graph?" is answered
//! on each passage and kept by model ([`keep_worth`]), and the person's labels draw a line over those
//! answers (through [`cc_core::calibrate`]): kept, or fine to set aside. Nothing acts on the line at
//! mapping since the labelled gate was removed (S381): the reader skims every passage. Its passages and
//! line are listed for labelling at the command line, a tool of the final phase's calibration.
//!
//! Only the folders' passages are listed. A page read from the web (S080) is cited, never extracted,
//! so its passages are never offered for a label.

use crate::MIGRATIONS;
use cc_core::{Calibration, Label, Saving, Way, calibrate, permille, saving, way};
use cc_store::{ProjectStore, Val};
use sha2::{Digest, Sha256};

/// What the gate asks of each chunk.
pub const GATE_QUESTION: &str = "Does this passage hold anything worth recording in a map of who and \
what, what happened and why: people, organisations, events, decisions, causes, dates or figures?";

/// A passage the gate answered, with the person's label and the way it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatePassage {
    /// What a label names: a hash of the passage's text, so a label holds while the text does.
    pub item: String,
    /// The document it is in, and the chunk.
    pub path: String,
    pub chunk: String,
    /// The gate's probability of yes, in thousandths.
    pub yes: u16,
    pub text: String,
    pub label: Option<Label>,
    pub way: Way,
}

/// The gate for one System One model: its calibration on the person's labels, and its passages, lowest
/// first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateState {
    pub model: String,
    pub calibration: Calibration,
    /// What its line would save across every passage it answered; none without a line.
    pub saving: Option<Saving>,
    pub passages: Vec<GatePassage>,
}

impl GateState {
    /// The passages below its line, listed first for the person's review; a map sets none aside
    /// (S381).
    pub fn set_aside(&self) -> impl Iterator<Item = &GatePassage> {
        self.passages.iter().filter(|p| p.way == Way::SetAside)
    }

    /// The passages below its line that go the slow way as the 1 in 20 sample.
    pub fn sampled(&self) -> usize {
        self.passages
            .iter()
            .filter(|p| p.way == Way::Sampled)
            .count()
    }

    /// The passages to label next, at most `limit`: unlabelled, each text once, what it would set aside
    /// first, then the lowest scored, whose labels draw the line.
    pub fn to_review(&self, limit: usize) -> Vec<&GatePassage> {
        let mut todo: Vec<&GatePassage> =
            self.passages.iter().filter(|p| p.label.is_none()).collect();
        todo.sort_by_key(|p| (p.way != Way::SetAside, p.yes));
        let mut seen = std::collections::BTreeSet::new();
        todo.retain(|p| seen.insert(p.item.as_str()));
        todo.truncate(limit);
        todo
    }

    /// Its state in the person's words, after "... has answered N passages". What is below its line
    /// is listed first for review; nothing is set aside at mapping, where the reader skims every
    /// passage (S381).
    pub fn words(&self) -> String {
        let calibrated = self.calibration.words("passages");
        match self.saving {
            None => format!("; it is {calibrated}. {NONE_ASIDE}"),
            Some(s) => format!(
                "; it is {calibrated}. Below its line are {} passages ({}%), {} of them listed first for your review. {NONE_ASIDE}",
                s.below,
                s.percent(),
                self.set_aside().count(),
            ),
        }
    }
}

/// What the line does at mapping since the labelled gate was removed (S381).
const NONE_ASIDE: &str = "A map sets none aside: the reader skims every passage.";

/// What a label names for a passage of this text.
pub fn passage_item(text: &str) -> String {
    hex::encode(&Sha256::digest(text.as_bytes())[..8])
}

/// The gate for `model`: every passage it answered, with the person's labels, the line they draw and the
/// way each passage goes.
pub fn gate_state(store: &ProjectStore, model: &str) -> Result<GateState, cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    let labels: std::collections::BTreeMap<String, Label> = store
        .db()
        .rows("SELECT item, kept FROM chunk_label", &[])?
        .iter()
        .filter_map(|r| {
            let label = if r.int(1).ok()? == 1 {
                Label::Kept
            } else {
                Label::SetAside
            };
            Some((r.text(0).ok()?.to_string(), label))
        })
        .collect();
    // The folders' passages alone: an answer kept under a number a page read's passage now has is not
    // that passage's.
    let rows = store.db().rows(
        "SELECT d.path, c.id, g.yes, c.text, g.item FROM chunk_gate g
         JOIN chunk c ON c.n = g.chunk_n JOIN document d ON d.id = c.doc_id
         WHERE g.model = ?1 AND d.origin <> ?2 ORDER BY g.yes, d.path, c.seq",
        &[Val::from(model), Val::from(cc_ingest::FETCHED)],
    )?;
    let mut passages = Vec::with_capacity(rows.len());
    for r in &rows {
        let text = r.text(3)?.to_string();
        let item = passage_item(&text);
        // An answer stands for the text it was given on: one kept under a number another text now
        // has (a document read again) is no answer to that text, which is asked at the next map.
        if r.opt_text(4)? != Some(item.as_str()) {
            continue;
        }
        passages.push(GatePassage {
            label: labels.get(&item).copied(),
            path: r.text(0)?.to_string(),
            chunk: r.text(1)?.to_string(),
            yes: permille(r.real(2)?),
            item,
            text,
            way: Way::Shadow,
        });
    }
    // One label is one decision, however many chunks repeat its text: each labelled text counts once,
    // a kept one at its lowest score and a set-aside one at its highest, so a repeat never flatters
    // the line.
    let mut labelled: std::collections::BTreeMap<&str, (u16, Label)> =
        std::collections::BTreeMap::new();
    for p in &passages {
        let Some(label) = p.label else { continue };
        labelled
            .entry(p.item.as_str())
            .and_modify(|(yes, _)| {
                *yes = match label {
                    Label::Kept => (*yes).min(p.yes),
                    Label::SetAside => (*yes).max(p.yes),
                }
            })
            .or_insert((p.yes, label));
    }
    let calibration = calibrate(labelled.into_values());
    let line = calibration.line.as_ref().ok();
    for p in &mut passages {
        p.way = way(line, &format!("chunk gate {}", p.item), p.yes);
    }
    Ok(GateState {
        model: model.to_string(),
        saving: line.map(|l| saving(l, passages.iter().map(|p| p.yes))),
        calibration,
        passages,
    })
}

/// The System One models the gate has answers from, the most answers first.
pub fn gate_models(store: &ProjectStore) -> Result<Vec<(String, usize)>, cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    store
        .db()
        .rows(
            "SELECT model, count(*) FROM chunk_gate GROUP BY model ORDER BY count(*) DESC, model",
            &[],
        )?
        .iter()
        .map(|r| {
            Ok((
                r.text(0)?.to_string(),
                usize::try_from(r.int(1)?).unwrap_or(0),
            ))
        })
        .collect()
}

/// Keeps the person's label on the passage `item` names, replacing an earlier one. False when no
/// passage of the project has that item.
pub fn label_passage(
    store: &ProjectStore,
    item: &str,
    label: Label,
) -> Result<bool, cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    let item = item.trim();
    let known = store
        .db()
        .rows("SELECT text FROM chunk", &[])?
        .iter()
        .any(|r| r.text(0).is_ok_and(|t| passage_item(t) == item));
    if known {
        store.db().exec(
            "INSERT OR REPLACE INTO chunk_label (item, kept, labelled_at) VALUES (?1, ?2, datetime('now'))",
            &[
                Val::from(item),
                Val::Int(i64::from(label == Label::Kept)),
            ],
        )?;
    }
    Ok(known)
}

/// Keeps the skim's answer to the worth question on a passage (ADR 0126): `yes` is its probability, and
/// `item` names the text it was given on ([`passage_item`]), so it stands only while that text does.
/// The store must already be migrated ([`MIGRATIONS`]).
pub fn keep_worth(
    store: &ProjectStore,
    chunk_id: &str,
    model: &str,
    yes: f64,
    item: &str,
) -> Result<(), cc_store::StoreError> {
    store.db().exec(
        "INSERT OR REPLACE INTO chunk_gate (chunk_n, model, yes, item)
         SELECT n, ?2, ?3, ?4 FROM chunk WHERE id = ?1",
        &[
            Val::from(chunk_id),
            Val::from(model),
            Val::Real(yes.clamp(0.0, 1.0)),
            Val::from(item),
        ],
    )?;
    Ok(())
}

/// Clears what the labelled gate set aside in a project mapped before it was removed (S381), so that
/// every passage is read again. Each map does it as it begins.
pub fn gate_not_run(store: &ProjectStore) -> Result<(), cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    store.db().exec("DELETE FROM gate_set_aside", &[])?;
    Ok(())
}

#[cfg(test)]
mod tests;
