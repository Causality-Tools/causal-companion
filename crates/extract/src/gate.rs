//! The System One gate (S127): each chunk asked once, "anything here worth the graph?", its answer kept
//! by model. It runs in shadow until calibrated on labels (S021): every chunk is still extracted, and
//! the report says how many it would skip. A failed answer counts as yes.

use crate::MIGRATIONS;
use cc_catalogue::Entry;
use cc_store::{ProjectStore, Val};

/// What the gate asks of each chunk.
pub const GATE_QUESTION: &str = "Does this passage hold anything worth recording in a map of who and \\
what, what happened and why: people, organisations, events, decisions, causes, dates or figures?";

/// The line below which the gate would skip a chunk, until calibrated (`assumption`).
const LINE: f64 = 0.5;

/// What the gate did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GateReport {
    /// Chunks asked this time.
    pub asked: usize,
    /// Chunks answered before by this model.
    pub already: usize,
    /// Chunks whose answer is below the line: what the gate would skip.
    pub would_skip: usize,
    /// Answers that failed, counted as yes and asked again next time.
    pub failed: usize,
    /// Every chunk the gate has an answer for, or counts as yes.
    pub total: usize,
}

impl GateReport {
    /// In the person's words.
    pub fn words(&self) -> String {
        let share = (self.would_skip * 100 + self.total / 2)
            .checked_div(self.total)
            .unwrap_or(0);
        let mut s = format!(
            "The System One gate, in shadow, read {} passages: it would skip {} ({share}%), but skips none until it is calibrated.",
            self.total, self.would_skip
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

/// Asks `judge` for the probability of yes on each chunk `model` has not answered, asking `stop`
/// before each; keeps each answer, and counts what it would skip across every chunk.
pub async fn gate_chunks(
    store: &ProjectStore,
    model: &str,
    judge: impl AsyncFn(&str) -> Result<f64, Entry>,
    stop: &dyn Fn() -> bool,
) -> Result<GateReport, cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    let todo = store.db().rows(
        "SELECT c.n, c.text FROM chunk c
         WHERE NOT EXISTS (SELECT 1 FROM chunk_gate g WHERE g.chunk_n = c.n AND g.model = ?1)
         ORDER BY c.n",
        &[Val::from(model)],
    )?;
    let mut report = GateReport::default();
    for row in &todo {
        if stop() {
            break;
        }
        match judge(row.text(1)?).await {
            Ok(yes) => {
                store.db().exec(
                    "INSERT OR REPLACE INTO chunk_gate (chunk_n, model, yes) VALUES (?1, ?2, ?3)",
                    &[
                        Val::Int(row.int(0)?),
                        Val::from(model),
                        Val::Real(yes.clamp(0.0, 1.0)),
                    ],
                )?;
                report.asked += 1;
            }
            Err(_) => report.failed += 1,
        }
    }
    let kept = store.db().rows(
        "SELECT count(*), coalesce(sum(CASE WHEN g.yes < ?2 THEN 1 ELSE 0 END), 0)
         FROM chunk_gate g JOIN chunk c ON c.n = g.chunk_n WHERE g.model = ?1",
        &[Val::from(model), Val::Real(LINE)],
    )?;
    let (answered, below) = kept.first().map_or((0, 0), |r| {
        (
            usize::try_from(r.int(0).unwrap_or(0)).unwrap_or(0),
            usize::try_from(r.int(1).unwrap_or(0)).unwrap_or(0),
        )
    });
    report.already = answered.saturating_sub(report.asked);
    report.would_skip = below;
    report.total = answered + report.failed;
    Ok(report)
}

#[cfg(test)]
mod tests;
