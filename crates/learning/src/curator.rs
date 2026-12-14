//! The curator (S103; Asking.md, Learning, Curation and rollback): deterministic, with the time given by its
//! caller.
//!
//! A lesson no supported delivery was planned with for 30 days is stale, and archived at 60. A stale
//! lesson still steers; an archived one does not. Nothing is deleted. A pinned lesson is exempt, and
//! pinning an archived one brings it back.
//!
//! - **The count** runs from the lesson's last use ([`Lessons::used_by`]), or from when it was written
//!   or last put back by the person (kept at review, unpinned, restored by an undo), whichever is
//!   later.
//! - **A lesson no run can read is not counted**: in quarantine or waiting past the cap, it has had no
//!   chance to be used.
//! - **Every change is a write in the ledger** by the curator, undone on its own.
//! - **What the count runs from is no part of a lesson's state**: a use, and where the count starts,
//!   are the record the curator reads, not a write to the lesson. A fresh lesson's use keeps no row
//!   in the ledger and no undo takes it back; a lesson an undo puts back starts its count again.

use crate::ledger::{self, Action, Author, CLOCK, LedgerEntry, Target};
use crate::lesson::Lessons;
use crate::{LearningError, Result};

/// The seconds in a day.
pub const DAY: i64 = 86_400;

/// When the curator retires a lesson, in days without use (`assumption`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Curator {
    pub stale_days: u32,
    pub archive_days: u32,
}

impl Default for Curator {
    fn default() -> Self {
        Curator {
            stale_days: 30,
            archive_days: 60,
        }
    }
}

/// How a lesson stands by its use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Age {
    Fresh,
    /// It still steers.
    Stale,
    /// It steers nothing.
    Archive,
}

impl Curator {
    /// How a lesson stands after this many seconds without use.
    pub fn age(&self, unused: i64) -> Age {
        if unused >= i64::from(self.archive_days) * DAY {
            Age::Archive
        } else if unused >= i64::from(self.stale_days) * DAY {
            Age::Stale
        } else {
            Age::Fresh
        }
    }
}

impl Lessons<'_> {
    /// Curates the project's lessons as of `now`, in seconds: each one a run can read, and that is
    /// not pinned, is marked stale, archived, or fresh again, as its days without use say. Gives the
    /// writes it made, in the order made; the same lessons at the same time give none again.
    pub fn curate(&self, now: i64, curator: &Curator) -> Result<Vec<LedgerEntry>> {
        let counted = self.store.db().rows(
            "SELECT id, stale,
                    max(since, coalesce((SELECT max(at) FROM lesson_use u WHERE u.lesson = lesson.id), 0))
             FROM lesson
             WHERE archived = 0 AND pinned = 0 AND quarantined = 0 AND waiting = 0
             ORDER BY rowid",
            &[],
        )?;
        let mut made = Vec::new();
        for r in &counted {
            let (id, stale, last) = (r.text(0)?, r.bool(1)?, r.int(2)?);
            let (action, change) = match (curator.age(now - last), stale) {
                (Age::Archive, _) => (
                    Action::Archived,
                    "UPDATE lesson SET stale = 1, archived = 1 WHERE id = ?",
                ),
                (Age::Stale, false) => (Action::Stale, "UPDATE lesson SET stale = 1 WHERE id = ?"),
                (Age::Fresh, true) => (Action::Fresh, "UPDATE lesson SET stale = 0 WHERE id = ?"),
                (Age::Stale, true) | (Age::Fresh, false) => continue,
            };
            let (_, entry) = ledger::write(
                self.store,
                &Target::Lesson(id.to_string()),
                action,
                Author::Curator,
                |tx| Ok(tx.exec(change, &[id.into()])?),
            )?;
            made.extend(entry);
        }
        Ok(made)
    }

    /// Records that a supported delivery was planned with these lessons, at `at`, in seconds: each
    /// one's count starts again, and a stale one is fresh again, a write by the run. Gives those
    /// writes. A lesson the project does not hold is passed over.
    pub fn used_by(&self, run: &str, lessons: &[String], at: i64) -> Result<Vec<LedgerEntry>> {
        let mut made = Vec::new();
        for id in lessons {
            if !self.holds(id)? {
                continue;
            }
            let (_, entry) = ledger::write(
                self.store,
                &Target::Lesson(id.clone()),
                Action::Fresh,
                Author::Run,
                |tx| {
                    tx.exec(
                        "INSERT INTO lesson_use (lesson, run, at) VALUES (?, ?, ?)",
                        &[id.as_str().into(), run.into(), at.into()],
                    )?;
                    tx.exec(
                        "UPDATE lesson SET stale = 0 WHERE id = ? AND archived = 0",
                        &[id.as_str().into()],
                    )?;
                    Ok(())
                },
            )?;
            made.extend(entry);
        }
        Ok(made)
    }

    /// When a supported delivery was last planned with this lesson, in seconds; none when none was.
    pub fn last_used(&self, id: &str) -> Result<Option<i64>> {
        Ok(self
            .store
            .db()
            .rows(
                "SELECT max(at) FROM lesson_use WHERE lesson = ?",
                &[id.into()],
            )?
            .first()
            .map(|r| r.opt_int(0))
            .transpose()?
            .flatten())
    }

    /// Pins a lesson, or unpins it. A pinned lesson is exempt from the curator, and is not stale.
    /// Pinning an archived one brings it back as it stood, waiting for the person's review if it was
    /// discarded there, and waiting past the cap when it no longer fits: nothing is cut for it.
    /// Unpinned, its count starts again. Gives the write, none when it was already so.
    pub fn pin(&self, id: &str, pinned: bool) -> Result<Option<LedgerEntry>> {
        let action = match pinned {
            true => Action::Pinned,
            false => Action::Unpinned,
        };
        let (_, entry) = ledger::write(
            self.store,
            &Target::Lesson(id.to_string()),
            action,
            Author::Person,
            |tx| {
                let Some(state) = ledger::lesson_state(tx, id)? else {
                    return Err(LearningError::NoSuchLesson(id.to_string()));
                };
                if state.pinned == pinned {
                    return Ok(());
                }
                if !pinned {
                    tx.exec(
                        &format!("UPDATE lesson SET pinned = 0, since = {CLOCK} WHERE id = ?"),
                        &[id.into()],
                    )?;
                    return Ok(());
                }
                let waiting = match state.archived {
                    true => ledger::past_cap_with(tx, &state)?,
                    false => state.waiting,
                };
                tx.exec(
                    &format!(
                        "UPDATE lesson SET pinned = 1, stale = 0, archived = 0, waiting = ?,
                            since = {CLOCK}
                         WHERE id = ?"
                    ),
                    &[waiting.into(), id.into()],
                )?;
                Ok(())
            },
        )?;
        Ok(entry)
    }
}

#[cfg(test)]
pub(crate) mod tests;
