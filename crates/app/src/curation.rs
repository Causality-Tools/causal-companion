//! Curation and rollback (S103; Asking.md, Learning, Curation and rollback): the person's control over what a
//! project remembers.
//!
//! - **Pin** a lesson and the curator leaves it; pinning an archived one brings it back
//!   ([`pin_lesson`]). The curator itself runs before a run reads its project's lessons, in
//!   `App::ask`.
//! - **Every write** to a lesson or to the adopted harness is in the project's ledger with its author
//!   ([`changes_in`]), and **Undo** takes one back on its own ([`App::undo`]).
//! - **Start fresh** archives every lesson and sets the adopted harness aside in one write
//!   ([`App::start_fresh`]); one undo puts all of it back.
//!
//! What is shared across the person's projects follows the wins that stand, so a write that sets a
//! version aside or brings one back is followed by a count: a promotion that rested on a win now set
//! aside rests on the wins left, or is withdrawn, and a win that stands again counts again.

use crate::adopt::without;
use crate::{App, AppError, Result};
use cc_catalogue::Catalogued;
use cc_learning::{Adopted, Ledger, LedgerEntry, Lessons, Listed, Target};
use cc_store::{ProjectEntry, ProjectStore};

fn work_error(e: impl Catalogued) -> AppError {
    AppError::Work(e.entry())
}

/// Why a promotion is withdrawn when a project it was measured in started fresh.
const STARTED_FRESH: &str = "A project it was measured in started fresh, which set its win aside, and the wins left are too few to share it.";
/// Why, when the adoption a win came from was undone.
const UNDONE: &str =
    "A win it was measured on was undone, and the wins left are too few to share it.";

/// Pins a lesson, or unpins it (S103): pinned, the curator leaves it alone, and an archived one comes
/// back as it stood. Nothing changes when it is already so.
pub fn pin_lesson(store: &ProjectStore, id: &str, pinned: bool) -> Result<()> {
    Lessons::new(store)
        .and_then(|l| l.pin(id, pinned))
        .map(|_| ())
        .map_err(work_error)
}

/// The project's ledger (S103), the newest write first: each in a sentence, saying whether it can be
/// undone now.
pub fn changes_in(store: &ProjectStore) -> Result<Vec<Listed>> {
    Ledger::new(store)
        .and_then(|l| l.listed())
        .map_err(work_error)
}

impl App {
    /// Start fresh (S103): every lesson of the project is archived and its adopted harness set aside,
    /// in one write the person can undo. The next run plans as if the project had learned nothing:
    /// it reads no lesson and works by what the project inherits. Its wins count for nothing above
    /// the project from here on. Refused when the project has learned nothing that stands.
    pub fn start_fresh(&self, project: &ProjectEntry) -> Result<LedgerEntry> {
        let entry = {
            let store = self.open_project(&project.id)?;
            Ledger::new(&store)
                .and_then(|l| l.start_fresh())
                .map_err(work_error)?
        };
        without(&self.person, STARTED_FRESH, |w| w.project == project.id)?;
        Ok(entry)
    }

    /// Undoes one write of the project's ledger on its own (S103): what it changed is put back as the
    /// write found it. Refused, with nothing changed, when what it changed has been changed again
    /// since. When the write was to the adopted harness, or Start fresh, the person's wins are counted
    /// again: one set aside by the undo holds nothing up, and one that stands again counts.
    pub fn undo(&self, project: &ProjectEntry, id: &str) -> Result<LedgerEntry> {
        let (entry, standing) = {
            let store = self.open_project(&project.id)?;
            let entry = Ledger::new(&store)
                .and_then(|l| l.undo(id))
                .map_err(work_error)?;
            let standing: Vec<u32> = Adopted::new(&store)
                .and_then(|a| a.standing())
                .map_err(work_error)?
                .iter()
                .map(|v| v.number)
                .collect();
            (entry, standing)
        };
        // A write to a lesson, or to one of the project's own settings (S105), moves no win.
        if matches!(entry.target, Target::Adopted | Target::Learning) {
            without(&self.person, UNDONE, |w| {
                w.project == project.id && !standing.contains(&w.version)
            })?;
            self.promote_wins()?;
        }
        Ok(entry)
    }
}
