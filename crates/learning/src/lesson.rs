//! A lesson and where a project keeps its lessons (S099).
//!
//! A lesson is a procedure, never a fact: a cue (when it applies), the rule with one clause of why, the
//! steps of the run that showed it, and a confidence. It lives in its project's own file, in this
//! crate's `lesson` table, so deleting the project erases it with everything else. The table holds at
//! most one lesson for a run, and the same cue and rule are the same lesson. A run is known by the row
//! it ended in, its outcome's: a run's id is the second it started, which two runs can share.
//!
//! A lesson learned while untrusted text was in its run's context is quarantined (S100): it is held,
//! and counted against the cap, but no run reads it until the person keeps it at review
//! ([`Lessons::for_run`] is the one query a run's lessons come from). One the person discards is
//! archived: held, never read, and never written again.
//!
//! Every write to a lesson is kept in the project's ledger with its author, and undone on its own
//! (S103, [`crate::Ledger`]); the curator retires a lesson no supported delivery is planned with, and
//! a pinned one is exempt ([`crate::Curator`]).

use crate::ledger::{self, Action, Author, CLOCK, Target};
use crate::{LearningError, Result};
use cc_store::{Migrations, ProjectStore, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The tables this crate owns in each project's file. Append a step; never edit one.
pub const MIGRATIONS: Migrations = (
    "learning",
    &["CREATE TABLE lesson (
            id TEXT PRIMARY KEY CHECK (length(id) = 12),
            cue TEXT NOT NULL CHECK (length(trim(cue)) > 0),
            lesson TEXT NOT NULL CHECK (length(trim(lesson)) > 0),
            evidence TEXT NOT NULL CHECK (json_valid(evidence) AND json_array_length(evidence) > 0),
            confidence TEXT NOT NULL CHECK (confidence IN ('low', 'medium', 'high')),
            run TEXT NOT NULL CHECK (length(trim(run)) > 0),
            outcome TEXT NOT NULL UNIQUE CHECK (length(trim(outcome)) > 0),
            waiting INTEGER NOT NULL DEFAULT 0 CHECK (waiting IN (0, 1)),
            at TEXT NOT NULL DEFAULT (datetime('now'))
        );",
        // Quarantine (S100). A lesson written before its run's context was kept has none (`beside`
        // is null) and is held in quarantine: nothing says it was drawn from the person's words
        // alone, before the person keeps it or after.
        "ALTER TABLE lesson ADD COLUMN beside TEXT CHECK (beside IS NULL OR json_valid(beside));
        ALTER TABLE lesson ADD COLUMN quarantined INTEGER NOT NULL DEFAULT 1 CHECK (quarantined IN (0, 1));
        ALTER TABLE lesson ADD COLUMN archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1));",
        // The project's adopted harness, version by version (S102).
        crate::adopt::STEP,
        // The ledger of every write, each lesson's uses, and what the curator reads (S103).
        crate::ledger::STEP,
        // The project's own values of the harness's settings (S105).
        crate::settings::TABLE,
    ],
);

/// The characters a project's lessons may take, each as its line ([`Lesson::line`]) (`assumption`).
pub const LESSONS_CAP: usize = 2_200;

/// How sure the review was of a lesson.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    #[default]
    Low,
    Medium,
    High,
}

impl Confidence {
    pub const ALL: [Confidence; 3] = [Confidence::Low, Confidence::Medium, Confidence::High];

    /// The confidence as the table and the review's reply keep it.
    pub fn key(self) -> &'static str {
        match self {
            Confidence::Low => "low",
            Confidence::Medium => "medium",
            Confidence::High => "high",
        }
    }

    pub(crate) fn of(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }
}

/// Untrusted text a run had in its context (S100): what a lesson learned beside it is quarantined
/// for. Anything but the person's own words and the product's is one of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Untrusted {
    /// A document of the project, or what was made from one: a summary, the map, the Wiki's index, an
    /// earlier answer.
    Document,
    /// A web page.
    Web,
    /// The output of a tool or an add-on.
    Tool,
}

impl Untrusted {
    pub const ALL: [Untrusted; 3] = [Untrusted::Document, Untrusted::Web, Untrusted::Tool];

    /// The kind as the table keeps it.
    pub fn key(self) -> &'static str {
        match self {
            Untrusted::Document => "document",
            Untrusted::Web => "web",
            Untrusted::Tool => "tool",
        }
    }

    pub(crate) fn of(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|u| u.key() == key)
    }

    /// The kind in words: "a project document".
    pub fn words(self) -> &'static str {
        match self {
            Untrusted::Document => "a project document",
            Untrusted::Web => "a web page",
            Untrusted::Tool => "a tool's output",
        }
    }
}

/// The kinds in a list, each once, in their fixed order: how a lesson keeps them.
pub fn beside_of(kinds: impl IntoIterator<Item = Untrusted>) -> Vec<Untrusted> {
    let mut kinds: Vec<Untrusted> = kinds.into_iter().collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

/// One lesson: `cue · lesson · evidence · confidence`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lesson {
    /// Its content hash ([`lesson_id`]): the same cue and rule are the same lesson.
    pub id: String,
    /// When it applies: the kind of question, in a few words.
    pub cue: String,
    /// The rule, with one clause of why.
    pub lesson: String,
    /// The steps behind it, by the ids their rows carry, such as `w12`. Never empty.
    pub evidence: Vec<String>,
    pub confidence: Confidence,
    /// The run whose review wrote it, by its id.
    pub run: String,
    /// The id of the row that run ended in, its outcome's, such as `w57`: what tells the run from
    /// another recorded under the same id. A run has at most one lesson.
    pub outcome: String,
    /// The untrusted text its run had in context, each kind once, in order. Empty: the run read only
    /// the person's own words.
    pub beside: Vec<Untrusted>,
    /// Whether it waits for the person's review (S100): it steers no run until they keep it.
    pub quarantined: bool,
    /// Whether what its run had in view was never kept, as for a lesson written before runs kept it:
    /// `beside` is then empty and says nothing of where the lesson was drawn from, kept at review or
    /// not.
    #[serde(default)]
    pub unrecorded: bool,
}

impl Lesson {
    /// The lesson in its form, `cue · lesson · evidence · confidence`.
    pub fn words(&self) -> String {
        format!(
            "{} · {} · {} of {} · {}",
            self.cue,
            self.lesson,
            self.evidence.join(", "),
            self.run,
            self.confidence.key()
        )
    }

    /// The lesson as a run would read it, and as the cap counts it.
    pub fn line(&self) -> String {
        line_of(&self.cue, &self.lesson)
    }

    /// Where the lesson was drawn from, in words: the person's own words alone, the untrusted text
    /// its run had in view, or that this was not kept, which keeping the lesson at review does not
    /// change.
    pub fn source_words(&self) -> String {
        if self.unrecorded {
            return "what its run had in view was not kept".to_string();
        }
        beside_words(&self.beside).map_or_else(
            || "drawn only from your own words".to_string(),
            |beside| format!("learned with {beside} in view"),
        )
    }
}

/// The kinds in words, "a project document and a web page"; none when there are none.
pub fn beside_words(beside: &[Untrusted]) -> Option<String> {
    let words: Vec<&str> = beside.iter().map(|u| u.words()).collect();
    Some(match words.as_slice() {
        [] => return None,
        [one] => (*one).to_string(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    })
}

pub(crate) fn line_of(cue: &str, lesson: &str) -> String {
    format!("- When {cue}: {lesson}")
}

/// A lesson's id: the first 12 hex characters of the SHA-256 of its cue and its rule.
pub fn lesson_id(cue: &str, lesson: &str) -> String {
    let mut h = Sha256::new();
    h.update(cue.as_bytes());
    h.update([0]);
    h.update(lesson.as_bytes());
    hex::encode(h.finalize())[..12].to_string()
}

/// The characters these lessons take, each as its line, a line break between them.
pub fn used(lessons: &[Lesson]) -> usize {
    let lines: usize = lessons.iter().map(|l| l.line().chars().count()).sum();
    lines + lessons.len().saturating_sub(1)
}

/// The lessons' use of their cap in words: "67 %: 1,474 of 2,200 characters".
pub fn usage_words(used: usize) -> String {
    let percent = (used * 100 + LESSONS_CAP / 2) / LESSONS_CAP;
    format!(
        "{percent} %: {} of {} characters",
        thousands(used),
        thousands(LESSONS_CAP)
    )
}

pub(crate) fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A lesson the project holds, with where it stands against the cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub lesson: Lesson,
    /// Whether it waits past the cap.
    pub waiting: bool,
    /// Whether the person pinned it (S103): the curator leaves it alone.
    pub pinned: bool,
    /// Whether no supported delivery was planned with it for long enough that it is stale (S103). It
    /// still steers.
    pub stale: bool,
}

/// A project's lessons, over its own store.
pub struct Lessons<'s> {
    pub(crate) store: &'s ProjectStore,
}

const COLS: &str = "id, cue, lesson, evidence, confidence, run, outcome, beside, quarantined";

impl<'s> Lessons<'s> {
    /// The lessons of a project's store. Runs this crate's migrations, so the store must be open to
    /// write.
    pub fn new(store: &'s ProjectStore) -> Result<Self> {
        store.migrate(MIGRATIONS)?;
        Ok(Self { store })
    }

    /// The lessons kept, in the order kept: those the cap counts, a quarantined one among them, since
    /// the person keeping it must take it past no cap.
    pub fn kept(&self) -> Result<Vec<Lesson>> {
        self.list("waiting = 0 AND archived = 0")
    }

    /// The lessons waiting past the cap, in the order written: none was kept by cutting another.
    pub fn waiting(&self) -> Result<Vec<Lesson>> {
        self.list("waiting = 1 AND archived = 0")
    }

    /// The lessons a run may read (S100), in the order kept: kept, not waiting past the cap, not in
    /// quarantine and not archived. Every run's lessons come from here, an unattended run's as any
    /// other's: a quarantined lesson steers nothing.
    pub fn for_run(&self) -> Result<Vec<Lesson>> {
        self.list("waiting = 0 AND quarantined = 0 AND archived = 0")
    }

    /// The lessons archived, in the order written: discarded at review, retired by the curator or set
    /// aside by Start fresh. Held, read by no run, and never written again.
    pub fn archived(&self) -> Result<Vec<Lesson>> {
        self.list("archived = 1")
    }

    /// The archived lessons as the person sees them (S103), in the order written: pinning one brings
    /// it back.
    pub fn set_aside(&self) -> Result<Vec<Held>> {
        self.held_where("archived = 1", "rowid")
    }

    /// Every lesson held and not archived, those in quarantine first, each group in the order
    /// written: what the person's review lists.
    pub fn held(&self) -> Result<Vec<Held>> {
        self.held_where("archived = 0", "quarantined DESC, rowid")
    }

    fn held_where(&self, state: &str, order: &str) -> Result<Vec<Held>> {
        self.store
            .db()
            .rows(
                &format!(
                    "SELECT {COLS}, waiting, pinned, stale FROM lesson WHERE {state}
                     ORDER BY {order}"
                ),
                &[],
            )?
            .iter()
            .map(|r| {
                Ok(Held {
                    lesson: lesson_from(r)?,
                    waiting: r.bool(9)?,
                    pinned: r.bool(10)?,
                    stale: r.bool(11)?,
                })
            })
            .collect()
    }

    fn list(&self, state: &str) -> Result<Vec<Lesson>> {
        self.store
            .db()
            .rows(
                &format!("SELECT {COLS} FROM lesson WHERE {state} ORDER BY rowid"),
                &[],
            )?
            .iter()
            .map(lesson_from)
            .collect()
    }

    /// Whether a lesson with this id is held, in any state.
    pub fn holds(&self, id: &str) -> Result<bool> {
        Ok(!self
            .store
            .db()
            .rows("SELECT 1 FROM lesson WHERE id = ?", &[id.into()])?
            .is_empty())
    }

    /// The lessons written by the reviews of the runs recorded under this id, in any state, in the
    /// order written: at most one, unless two runs share the id.
    pub fn of_run(&self, run: &str) -> Result<Vec<Lesson>> {
        self.store
            .db()
            .rows(
                &format!("SELECT {COLS} FROM lesson WHERE run = ? ORDER BY rowid"),
                &[run.into()],
            )?
            .iter()
            .map(lesson_from)
            .collect()
    }

    /// Writes a lesson, kept or waiting past the cap, in quarantine or not as it says. The table
    /// refuses a second lesson for its run (the row the run ended in), the same lesson twice, and one
    /// that cites no step. The ledger keeps it as the review's write.
    pub fn add(&self, lesson: &Lesson, waiting: bool) -> Result<()> {
        let evidence = serde_json::to_string(&lesson.evidence)
            .map_err(|e| LearningError::Unreadable(e.to_string()))?;
        let beside = match lesson.unrecorded {
            true => None,
            false => {
                let beside: Vec<&str> = lesson.beside.iter().map(|u| u.key()).collect();
                Some(
                    serde_json::to_string(&beside)
                        .map_err(|e| LearningError::Unreadable(e.to_string()))?,
                )
            }
        };
        ledger::write(
            self.store,
            &Target::Lesson(lesson.id.clone()),
            Action::Written,
            Author::Review,
            |tx| {
                tx.exec(
                    &format!(
                        "INSERT INTO lesson
                            (id, cue, lesson, evidence, confidence, run, outcome, waiting, beside,
                             quarantined, since)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, {CLOCK})"
                    ),
                    &[
                        lesson.id.as_str().into(),
                        lesson.cue.as_str().into(),
                        lesson.lesson.as_str().into(),
                        evidence.into(),
                        lesson.confidence.key().into(),
                        lesson.run.as_str().into(),
                        lesson.outcome.as_str().into(),
                        waiting.into(),
                        beside.into(),
                        lesson.quarantined.into(),
                    ],
                )?;
                Ok(())
            },
        )?;
        Ok(())
    }

    /// The person's review of a quarantined lesson (S100): kept, it leaves quarantine and the next
    /// run may read it; discarded, it is archived, read by no run and never written again. Gives the
    /// lesson as it now stands. A lesson that is not in quarantine is not the review's to change. Kept,
    /// its count for the curator starts: until then no run could have used it. The ledger keeps the
    /// review as the person's write.
    pub fn review(&self, id: &str, keep: bool) -> Result<Lesson> {
        let found = self
            .store
            .db()
            .rows(
                &format!("SELECT {COLS} FROM lesson WHERE id = ? AND archived = 0"),
                &[id.into()],
            )?
            .first()
            .map(lesson_from)
            .transpose()?;
        let Some(mut lesson) = found else {
            return Err(LearningError::NoSuchLesson(id.to_string()));
        };
        if !lesson.quarantined {
            return Err(LearningError::NotQuarantined(lesson.line()));
        }
        let (action, change) = match keep {
            true => (
                Action::Kept,
                format!("UPDATE lesson SET quarantined = 0, since = {CLOCK} WHERE id = ?"),
            ),
            false => (
                Action::Discarded,
                "UPDATE lesson SET archived = 1, pinned = 0 WHERE id = ?".to_string(),
            ),
        };
        ledger::write(
            self.store,
            &Target::Lesson(id.to_string()),
            action,
            Author::Person,
            |tx| Ok(tx.exec(&change, &[id.into()])?),
        )?;
        lesson.quarantined = !keep;
        Ok(lesson)
    }
}

fn lesson_from(r: &Row) -> Result<Lesson> {
    let confidence = r.text(4)?;
    let beside = r.opt_text(7)?;
    Ok(Lesson {
        id: r.text(0)?.to_string(),
        cue: r.text(1)?.to_string(),
        lesson: r.text(2)?.to_string(),
        evidence: serde_json::from_str(r.text(3)?)
            .map_err(|e| LearningError::Unreadable(e.to_string()))?,
        confidence: Confidence::of(confidence).ok_or_else(|| {
            LearningError::Unreadable(format!("the confidence {confidence} is none it knows"))
        })?,
        run: r.text(5)?.to_string(),
        outcome: r.text(6)?.to_string(),
        beside: serde_json::from_str::<Vec<String>>(beside.unwrap_or("[]"))
            .map_err(|e| LearningError::Unreadable(e.to_string()))?
            .iter()
            .map(|key| {
                Untrusted::of(key).ok_or_else(|| {
                    LearningError::Unreadable(format!("the source {key} is none it knows"))
                })
            })
            .collect::<Result<_>>()?,
        quarantined: r.bool(8)?,
        unrecorded: beside.is_none(),
    })
}
