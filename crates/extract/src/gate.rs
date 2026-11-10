//! The System One gate (S127): each chunk asked once, "anything here worth the graph?", its answer kept
//! by model. Its line is drawn from the person's labels on its passages (S021, through
//! [`cc_core::calibrate`]): kept, or fine to set aside. Until it has one it is learning from the
//! person's decisions and sets nothing aside; with one, a passage below it is set aside, but for the
//! 1 in 20 sampled, and is listed for review: extraction reads only the passages that pass. A failed
//! answer counts as yes, and an answer stands only for the text it was given on.
//!
//! The gate reads the folders' passages, the ones extraction reads. A page read from the web (S080) is
//! cited, never extracted, so its passages are not asked and are never among those offered for a label.

use crate::MIGRATIONS;
use cc_catalogue::Entry;
use cc_core::{Calibration, Label, Saving, Way, calibrate, permille, saving, way};
use cc_store::{ProjectStore, Val};
use sha2::{Digest, Sha256};

/// What the gate asks of each chunk.
pub const GATE_QUESTION: &str = "Does this passage hold anything worth recording in a map of who and \
what, what happened and why: people, organisations, events, decisions, causes, dates or figures?";

/// What the gate did.
#[derive(Debug, Clone, PartialEq)]
pub struct GateReport {
    /// Chunks asked this time.
    pub asked: usize,
    /// Chunks answered before by this model.
    pub already: usize,
    /// Answers that failed, counted as yes and asked again next time.
    pub failed: usize,
    /// Every chunk the gate has an answer for, or counts as yes.
    pub total: usize,
    /// What the person's labels make of the gate, and the way each answered passage goes.
    pub state: GateState,
}

impl GateReport {
    /// In the person's words.
    pub fn words(&self) -> String {
        let mut s = format!(
            "The System One gate read {} passages{}",
            self.total,
            self.state.words()
        );
        if self.failed > 0 {
            s.push_str(&format!(
                " {} answers failed and counted as yes.",
                self.failed
            ));
        }
        s
    }
}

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
    /// The passages it sets aside when it next runs, for the person's review.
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

    /// Its state in the person's words, after "The System One gate read N passages", as a map says
    /// it once its gate has run: what it names as set aside is what was just kept for extraction.
    pub fn words(&self) -> String {
        self.said(" and set none aside", "it sets aside")
    }

    /// Its state in the person's words between maps, after "... has answered N passages". The labels
    /// as they stand draw the line here, while extraction leaves unread what the gate kept when it
    /// last ran: so this says what the next map sets aside, never that it is set aside already.
    pub fn words_before_a_map(&self) -> String {
        self.said("; the next map sets none aside", "the next map sets aside")
    }

    fn said(&self, none: &str, sets_aside: &str) -> String {
        let calibrated = self.calibration.words("passages");
        match self.saving {
            None => format!("{none}, as it is {calibrated}."),
            Some(s) => format!(
                "; it is {calibrated}. Below its line are {} passages ({}%): {sets_aside} {}, listed for your review, and sends {} the slow way as the 1 in 20 sample. Extraction reads only the passages that pass; a document already read in full stays as read until it has to be read again.",
                s.below,
                s.percent(),
                self.set_aside().count(),
                self.sampled()
            ),
        }
    }
}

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

/// A passage the gate set aside when it last ran: extraction leaves it unread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAside {
    /// The chunk, and the document it is in.
    pub chunk: String,
    pub doc_id: String,
    /// What a label names for its text ([`passage_item`]).
    pub item: String,
    /// The model that answered, its probability of yes and the line it was under, in thousandths.
    pub model: String,
    pub yes: u16,
    pub line: u16,
}

/// Keeps what the gate sets aside as it now stands, in place of what it set aside before: only under
/// a line calibration drew ([`cc_core::Calibrated`]), and only the passages [`way`] sets aside, so
/// with no line nothing is kept and every passage is read, and the 1 in 20 sample is read still.
fn keep_set_aside(store: &ProjectStore, state: &GateState) -> Result<(), cc_store::StoreError> {
    store.db().tx(|tx| {
        tx.exec("DELETE FROM gate_set_aside", &[])?;
        let Ok(line) = &state.calibration.line else {
            return Ok(());
        };
        for p in &state.passages {
            if way(Some(line), &format!("chunk gate {}", p.item), p.yes) != Way::SetAside {
                continue;
            }
            tx.exec(
                "INSERT OR REPLACE INTO gate_set_aside (chunk_id, item, model, yes, line)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                &[
                    Val::from(p.chunk.as_str()),
                    Val::from(p.item.as_str()),
                    Val::from(state.model.as_str()),
                    Val::Int(i64::from(p.yes)),
                    Val::Int(i64::from(line.line())),
                ],
            )?;
        }
        Ok(())
    })
}

/// The gate did not run (no System One model on a host that answers): nothing is set aside any more,
/// so every passage is read. A document read without its passages set aside is then read again in
/// full, and stays read in full when the gate next acts ([`crate::estimate`] counts it).
pub fn gate_not_run(store: &ProjectStore) -> Result<(), cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    store.db().exec("DELETE FROM gate_set_aside", &[])?;
    Ok(())
}

/// The passages the gate set aside when it last ran, of one document or of every one, by document and
/// place. One whose text has changed since is not among them: it was not asked.
pub fn set_aside(
    store: &ProjectStore,
    doc_id: Option<&str>,
) -> Result<Vec<SetAside>, cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT c.id, c.doc_id, s.item, s.model, s.yes, s.line, c.text FROM gate_set_aside s
         JOIN chunk c ON c.id = s.chunk_id
         WHERE ?1 IS NULL OR c.doc_id = ?1 ORDER BY c.doc_id, c.seq",
        &[doc_id.map_or(Val::Null, Val::from)],
    )?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let item = r.text(2)?;
        if passage_item(r.text(6)?) != item {
            continue;
        }
        let thousandths = |i: usize| -> Result<u16, cc_store::StoreError> {
            Ok(u16::try_from(r.int(i)?).unwrap_or(1000).min(1000))
        };
        out.push(SetAside {
            chunk: r.text(0)?.to_string(),
            doc_id: r.text(1)?.to_string(),
            item: item.to_string(),
            model: r.text(3)?.to_string(),
            yes: thousandths(4)?,
            line: thousandths(5)?,
        });
    }
    Ok(out)
}

/// Asks `judge` for the probability of yes on each chunk of the folders' documents `model` has not
/// answered on its text, asking `stop` before each; keeps each answer, then says what the person's
/// labels make of the gate and keeps what it sets aside, for extraction to leave unread. A page read
/// from the web is none of the folders': no passage of one is asked (S080).
pub async fn gate_chunks(
    store: &ProjectStore,
    model: &str,
    judge: impl AsyncFn(&str) -> Result<f64, Entry>,
    stop: &dyn Fn() -> bool,
) -> Result<GateReport, cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    let chunks = store.db().rows(
        "SELECT c.n, c.text, g.item FROM chunk c JOIN document d ON d.id = c.doc_id
         LEFT JOIN chunk_gate g ON g.chunk_n = c.n AND g.model = ?1
         WHERE d.origin <> ?2 ORDER BY c.n",
        &[Val::from(model), Val::from(cc_ingest::FETCHED)],
    )?;
    let (mut asked, mut failed) = (0, 0);
    for row in &chunks {
        // Answered before, on this text: never asked again.
        let item = passage_item(row.text(1)?);
        if row.opt_text(2)? == Some(item.as_str()) {
            continue;
        }
        if stop() {
            break;
        }
        match judge(row.text(1)?).await {
            Ok(yes) => {
                store.db().exec(
                    "INSERT OR REPLACE INTO chunk_gate (chunk_n, model, yes, item) VALUES (?1, ?2, ?3, ?4)",
                    &[
                        Val::Int(row.int(0)?),
                        Val::from(model),
                        Val::Real(yes.clamp(0.0, 1.0)),
                        Val::from(item.as_str()),
                    ],
                )?;
                asked += 1;
            }
            Err(_) => failed += 1,
        }
    }
    let state = gate_state(store, model)?;
    keep_set_aside(store, &state)?;
    let answered = state.passages.len();
    Ok(GateReport {
        asked,
        already: answered.saturating_sub(asked),
        failed,
        total: answered + failed,
        state,
    })
}

#[cfg(test)]
mod tests;
