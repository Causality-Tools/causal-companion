//! A lesson and where a project keeps its lessons (S099).
//!
//! A lesson is a procedure, never a fact: a cue (when it applies), the rule with one clause of why, the
//! steps of the run that showed it, and a confidence. It lives in its project's own file, in this
//! crate's `lesson` table, so deleting the project erases it with everything else. The table holds at
//! most one lesson for a run, and the same cue and rule are the same lesson. A run is known by the row
//! it ended in, its outcome's: a run's id is the second it started, which two runs can share.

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
        );"],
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

fn thousands(n: usize) -> String {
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

/// A project's lessons, over its own store.
pub struct Lessons<'s> {
    store: &'s ProjectStore,
}

const COLS: &str = "id, cue, lesson, evidence, confidence, run, outcome";

impl<'s> Lessons<'s> {
    /// The lessons of a project's store. Runs this crate's migrations, so the store must be open to
    /// write.
    pub fn new(store: &'s ProjectStore) -> Result<Self> {
        store.migrate(MIGRATIONS)?;
        Ok(Self { store })
    }

    /// The lessons kept, in the order kept.
    pub fn kept(&self) -> Result<Vec<Lesson>> {
        self.list(false)
    }

    /// The lessons waiting past the cap, in the order written: none was kept by cutting another.
    pub fn waiting(&self) -> Result<Vec<Lesson>> {
        self.list(true)
    }

    fn list(&self, waiting: bool) -> Result<Vec<Lesson>> {
        self.store
            .db()
            .rows(
                &format!("SELECT {COLS} FROM lesson WHERE waiting = ? ORDER BY rowid"),
                &[waiting.into()],
            )?
            .iter()
            .map(lesson_from)
            .collect()
    }

    /// Whether a lesson with this id is kept or waiting.
    pub fn holds(&self, id: &str) -> Result<bool> {
        Ok(!self
            .store
            .db()
            .rows("SELECT 1 FROM lesson WHERE id = ?", &[id.into()])?
            .is_empty())
    }

    /// The lessons written by the reviews of the runs recorded under this id, kept or waiting, in the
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

    /// Writes a lesson, kept or waiting past the cap. The table refuses a second lesson for its run
    /// (the row the run ended in), the same lesson twice, and one that cites no step.
    pub fn add(&self, lesson: &Lesson, waiting: bool) -> Result<()> {
        let evidence = serde_json::to_string(&lesson.evidence)
            .map_err(|e| LearningError::Unreadable(e.to_string()))?;
        self.store.db().exec(
            "INSERT INTO lesson (id, cue, lesson, evidence, confidence, run, outcome, waiting)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                lesson.id.as_str().into(),
                lesson.cue.as_str().into(),
                lesson.lesson.as_str().into(),
                evidence.into(),
                lesson.confidence.key().into(),
                lesson.run.as_str().into(),
                lesson.outcome.as_str().into(),
                waiting.into(),
            ],
        )?;
        Ok(())
    }
}

fn lesson_from(r: &Row) -> Result<Lesson> {
    let confidence = r.text(4)?;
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
    })
}
