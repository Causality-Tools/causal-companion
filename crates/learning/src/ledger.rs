//! The ledger of every write to what a project has learned (S103; Asking.md, Learning, Curation and rollback).
//!
//! A write is a change to a lesson's row or to the project's adopted harness. Each is one row here, in
//! the project's own file, written in the transaction that makes the change:
//!
//! - **what it changed** ([`Target`]): one lesson, the adopted harness, all of it at once (Start
//!   fresh), or one of the harness's settings as this file tightens it (S105);
//! - **the state before and after**, as text, each with its SHA-256: the write is addressed by its
//!   content, and by the write before it, which its id is hashed over;
//! - **its author** ([`Author`]): the person, a run, the review, the improve pass or the curator.
//!
//! **Any single write is undone on its own** ([`Ledger::undo`]): what it changed is put back as it was
//! before, when it still stands as the write left it, and the undo is refused in words otherwise.
//! An undo is a write too, by the person, so it can be undone. Nothing is deleted: a lesson's writing
//! is undone by archiving it, and an adoption by setting its version aside.
//!
//! **Start fresh** ([`Ledger::start_fresh`]) archives every lesson and sets the adopted harness aside
//! in one write, undone in one step. Its undo is held to what it changed alone, so a lesson written
//! since never stands in its way.

use crate::lesson::{LESSONS_CAP, line_of};
use crate::{LearningError, Result};
use cc_store::{Db, ProjectStore, Row, Tx};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The step that adds the ledger, the record of each lesson's use and what the curator reads to the
/// project's file (see [`crate::MIGRATIONS`]). A lesson's count starts when it was written.
pub(crate) const STEP: &str =
    "ALTER TABLE lesson ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1));
ALTER TABLE lesson ADD COLUMN stale INTEGER NOT NULL DEFAULT 0 CHECK (stale IN (0, 1));
ALTER TABLE lesson ADD COLUMN since INTEGER NOT NULL DEFAULT 0;
UPDATE lesson SET since = CAST(strftime('%s', at) AS INTEGER);
CREATE TABLE lesson_use (
    lesson TEXT NOT NULL REFERENCES lesson(id),
    run TEXT NOT NULL CHECK (length(trim(run)) > 0),
    at INTEGER NOT NULL
);
CREATE INDEX lesson_use_lesson ON lesson_use(lesson, at);
CREATE TABLE ledger (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE CHECK (length(id) = 64),
    target TEXT NOT NULL CHECK (length(trim(target)) > 0),
    action TEXT NOT NULL CHECK (length(trim(action)) > 0),
    author TEXT NOT NULL CHECK (author IN ('person', 'run', 'review', 'improve', 'curator')),
    before_sha256 TEXT NOT NULL CHECK (length(before_sha256) = 64),
    before TEXT NOT NULL CHECK (json_valid(before)),
    after_sha256 TEXT NOT NULL CHECK (length(after_sha256) = 64),
    after TEXT NOT NULL CHECK (json_valid(after)),
    undoes TEXT REFERENCES ledger(id),
    at INTEGER NOT NULL
);";

/// The ledger of the person's own file (S105): the same rows, for each change to one of the harness's
/// settings there (see [`crate::PERSON_MIGRATIONS`]).
pub(crate) const PERSON_LEDGER: &str = "CREATE TABLE ledger (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE CHECK (length(id) = 64),
    target TEXT NOT NULL CHECK (length(trim(target)) > 0),
    action TEXT NOT NULL CHECK (length(trim(action)) > 0),
    author TEXT NOT NULL CHECK (author IN ('person', 'run', 'review', 'improve', 'curator')),
    before_sha256 TEXT NOT NULL CHECK (length(before_sha256) = 64),
    before TEXT NOT NULL CHECK (json_valid(before)),
    after_sha256 TEXT NOT NULL CHECK (length(after_sha256) = 64),
    after TEXT NOT NULL CHECK (json_valid(after)),
    undoes TEXT REFERENCES ledger(id),
    at INTEGER NOT NULL
);";

/// The file's clock, in seconds: when a write was made, and where a lesson's count starts again.
pub(crate) const CLOCK: &str = "CAST(strftime('%s', 'now') AS INTEGER)";

/// Who made a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    /// The person, in Memory: a review's Keep or Discard, a pin, Go back, Start fresh, an undo.
    Person,
    /// A run: a supported delivery planned with a stale lesson makes it fresh again.
    Run,
    /// The review after a delivery, which wrote a lesson.
    Review,
    /// The improve pass, whose win was adopted.
    Improve,
    /// The curator, which marks a lesson stale and archives it.
    Curator,
}

impl Author {
    pub const ALL: [Author; 5] = [
        Author::Person,
        Author::Run,
        Author::Review,
        Author::Improve,
        Author::Curator,
    ];

    /// The author as the table keeps it.
    pub fn key(self) -> &'static str {
        match self {
            Author::Person => "person",
            Author::Run => "run",
            Author::Review => "review",
            Author::Improve => "improve",
            Author::Curator => "curator",
        }
    }
}

/// What a write did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// A lesson was written.
    Written,
    /// A quarantined lesson was kept at review.
    Kept,
    /// A quarantined lesson was discarded at review.
    Discarded,
    Pinned,
    Unpinned,
    /// A lesson went stale.
    Stale,
    /// A stale lesson is fresh again.
    Fresh,
    /// A lesson was archived for want of use.
    Archived,
    /// A win was adopted as the project's next version.
    Adopted,
    /// The person went back from the project's current version.
    WentBack,
    /// Start fresh: every lesson archived and the adopted harness set aside.
    StartedFresh,
    /// An earlier write was undone.
    Undone,
    /// One of the harness's settings was set, or a project's own value of it cleared (S105).
    Set,
}

impl Action {
    const ALL: [Action; 13] = [
        Action::Written,
        Action::Kept,
        Action::Discarded,
        Action::Pinned,
        Action::Unpinned,
        Action::Stale,
        Action::Fresh,
        Action::Archived,
        Action::Adopted,
        Action::WentBack,
        Action::StartedFresh,
        Action::Undone,
        Action::Set,
    ];

    /// The action as the table keeps it.
    pub fn key(self) -> &'static str {
        match self {
            Action::Written => "written",
            Action::Kept => "kept",
            Action::Discarded => "discarded",
            Action::Pinned => "pinned",
            Action::Unpinned => "unpinned",
            Action::Stale => "stale",
            Action::Fresh => "fresh",
            Action::Archived => "archived",
            Action::Adopted => "adopted",
            Action::WentBack => "went_back",
            Action::StartedFresh => "started_fresh",
            Action::Undone => "undone",
            Action::Set => "set",
        }
    }
}

/// What a write changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// One lesson, by its id.
    Lesson(String),
    /// The project's adopted harness: which versions stand, and which one its runs work by.
    Adopted,
    /// Everything the project has learned: every lesson and the adopted harness.
    Learning,
    /// One of the harness's settings, by its key, as this file holds it (S105): the person's own
    /// choice in the person's file, a project's tightening of it in the project's.
    Setting(String),
}

impl Target {
    /// The target as the table keeps it.
    pub fn key(&self) -> String {
        match self {
            Target::Lesson(id) => format!("lesson/{id}"),
            Target::Adopted => "adopted".to_string(),
            Target::Learning => "learning".to_string(),
            Target::Setting(key) => format!("setting/{key}"),
        }
    }

    fn of(key: &str) -> Option<Self> {
        match key {
            "adopted" => Some(Target::Adopted),
            "learning" => Some(Target::Learning),
            other => other
                .strip_prefix("lesson/")
                .map(|id| Target::Lesson(id.to_string()))
                .or_else(|| {
                    other
                        .strip_prefix("setting/")
                        .map(|key| Target::Setting(key.to_string()))
                }),
        }
    }
}

/// A lesson as a write found or left it: what it says, and how it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LessonState {
    pub cue: String,
    pub lesson: String,
    pub evidence: Vec<String>,
    pub confidence: String,
    pub run: String,
    pub outcome: String,
    /// The untrusted text its run had in view, by kind; none when that was not kept.
    pub beside: Option<Vec<String>>,
    pub waiting: bool,
    pub quarantined: bool,
    pub archived: bool,
    pub pinned: bool,
    pub stale: bool,
}

impl LessonState {
    /// Whether the cap counts it: kept, and not archived.
    fn counted(&self) -> bool {
        !self.waiting && !self.archived
    }
}

/// A version of the adopted harness that stands: the one the project's runs work by, or one before it.
/// A version set aside is no part of the state: nothing works by it and Go back restores none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandingVersion {
    pub version: u32,
    /// The SHA-256 of the edit that won, as its version keeps it.
    pub sha256: String,
    /// `current` or `earlier`.
    pub state: String,
}

/// Everything a project has learned, as Start fresh found or left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Learned {
    /// Every lesson held, by id, archived ones among them.
    pub lessons: BTreeMap<String, LessonState>,
    pub adopted: Vec<StandingVersion>,
}

/// One write, as the ledger keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEntry {
    /// The SHA-256 of the write before it and of this write's target, action, author and states.
    pub id: String,
    pub target: Target,
    pub action: Action,
    pub author: Author,
    /// The SHA-256 of `before`.
    pub before_sha256: String,
    /// The target's state before the write, as text: `null` for a lesson not yet written.
    pub before: String,
    /// The SHA-256 of `after`.
    pub after_sha256: String,
    /// The target's state after the write, as text.
    pub after: String,
    /// The write this one undid, by its id.
    pub undoes: Option<String>,
    /// When it was made, in seconds, as the file's clock wrote it.
    pub at: i64,
    /// The day it was made, such as `2026-11-10`.
    pub day: String,
}

impl LedgerEntry {
    fn lesson_words(&self) -> String {
        let state = |text: &str| serde_json::from_str::<Option<LessonState>>(text).ok()?;
        state(&self.after)
            .or_else(|| state(&self.before))
            .map_or_else(
                || "one this project no longer reads".to_string(),
                |s| format!("when {}: {}", s.cue, s.lesson),
            )
    }

    fn was_archived(&self) -> bool {
        serde_json::from_str::<Option<LessonState>>(&self.before)
            .ok()
            .flatten()
            .is_some_and(|s| s.archived)
    }

    fn current(text: &str) -> Option<u32> {
        let standing: Vec<StandingVersion> = serde_json::from_str(text).ok()?;
        standing
            .iter()
            .find(|s| s.state == "current")
            .map(|s| s.version)
    }

    /// What the write did, in a sentence. An undo says only that it was one: the ledger says what it
    /// undid ([`Ledger::listed`]).
    pub fn words(&self) -> String {
        let lesson = || self.lesson_words();
        match self.action {
            Action::Written => format!("The review wrote a lesson: {}", lesson()),
            Action::Kept => format!("You kept a lesson: {}", lesson()),
            Action::Discarded => format!("You discarded a lesson: {}", lesson()),
            Action::Pinned if self.was_archived() => {
                format!("You pinned a lesson, which brought it back: {}", lesson())
            }
            Action::Pinned => format!("You pinned a lesson: {}", lesson()),
            Action::Unpinned => format!("You unpinned a lesson: {}", lesson()),
            Action::Stale => format!("The curator marked a lesson stale: {}", lesson()),
            Action::Fresh if self.author == Author::Run => format!(
                "A supported answer was planned with a stale lesson, which is fresh again: {}",
                lesson()
            ),
            Action::Fresh => format!("The curator marked a lesson fresh again: {}", lesson()),
            Action::Archived => format!("The curator archived a lesson: {}", lesson()),
            Action::Adopted => match Self::current(&self.after) {
                Some(n) => format!(
                    "An improve pass's win was adopted as version {n} of this project's harness."
                ),
                None => "An improve pass's win was adopted for this project.".to_string(),
            },
            Action::WentBack => match Self::current(&self.before) {
                Some(n) => format!("You went back from version {n} of this project's harness."),
                None => "You went back from this project's adopted harness.".to_string(),
            },
            Action::StartedFresh => {
                let learned = |text: &str| serde_json::from_str::<Learned>(text).ok();
                let (Some(before), Some(after)) = (learned(&self.before), learned(&self.after))
                else {
                    return "You started this project fresh.".to_string();
                };
                let archived = after
                    .lessons
                    .iter()
                    .filter(|(id, s)| {
                        s.archived && before.lessons.get(*id).is_some_and(|b| !b.archived)
                    })
                    .count();
                let lessons = match archived {
                    1 => "1 lesson archived".to_string(),
                    n => format!("{n} lessons archived"),
                };
                match before.adopted.is_empty() {
                    true => format!("You started this project fresh: {lessons}."),
                    false => format!(
                        "You started this project fresh: {lessons}, and its adopted harness set aside."
                    ),
                }
            }
            Action::Undone => "You undid an earlier change.".to_string(),
            Action::Set => {
                let Target::Setting(key) = &self.target else {
                    return "You changed a setting of the harness.".to_string();
                };
                let value = |text: &str| serde_json::from_str::<Option<String>>(text).ok()?;
                crate::settings::change_words(key, value(&self.after).as_deref())
            }
        }
    }
}

/// A write as Memory lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub entry: LedgerEntry,
    /// What it did, in a sentence; an undo says what it undid.
    pub words: String,
    /// Whether it can be undone now: what it changed still stands as it left it.
    pub can_undo: bool,
}

pub(crate) fn sha256_of(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn unreadable(e: serde_json::Error) -> LearningError {
    LearningError::Unreadable(e.to_string())
}

const STATE_COLS: &str = "id, cue, lesson, evidence, confidence, run, outcome, beside, waiting, quarantined, archived, pinned, stale";

fn lesson_state_from(r: &Row) -> Result<(String, LessonState)> {
    Ok((
        r.text(0)?.to_string(),
        LessonState {
            cue: r.text(1)?.to_string(),
            lesson: r.text(2)?.to_string(),
            evidence: serde_json::from_str(r.text(3)?).map_err(unreadable)?,
            confidence: r.text(4)?.to_string(),
            run: r.text(5)?.to_string(),
            outcome: r.text(6)?.to_string(),
            beside: r
                .opt_text(7)?
                .map(serde_json::from_str)
                .transpose()
                .map_err(unreadable)?,
            waiting: r.bool(8)?,
            quarantined: r.bool(9)?,
            archived: r.bool(10)?,
            pinned: r.bool(11)?,
            stale: r.bool(12)?,
        },
    ))
}

pub(crate) fn lesson_state(tx: &Tx<'_>, id: &str) -> Result<Option<LessonState>> {
    Ok(tx
        .rows(
            &format!("SELECT {STATE_COLS} FROM lesson WHERE id = ?"),
            &[id.into()],
        )?
        .first()
        .map(lesson_state_from)
        .transpose()?
        .map(|(_, state)| state))
}

fn lessons_state(tx: &Tx<'_>) -> Result<BTreeMap<String, LessonState>> {
    tx.rows(&format!("SELECT {STATE_COLS} FROM lesson"), &[])?
        .iter()
        .map(lesson_state_from)
        .collect()
}

fn adopted_state(tx: &Tx<'_>) -> Result<Vec<StandingVersion>> {
    tx.rows(
        "SELECT version, sha256, state FROM adopted WHERE state != 'set_aside' ORDER BY version",
        &[],
    )?
    .iter()
    .map(|r| {
        let n = r.int(0)?;
        Ok(StandingVersion {
            version: u32::try_from(n)
                .map_err(|_| LearningError::Unreadable(format!("the version {n} is none")))?,
            sha256: r.text(1)?.to_string(),
            state: r.text(2)?.to_string(),
        })
    })
    .collect()
}

/// One of the harness's settings as this file holds it: the value kept, or none.
fn setting_state(tx: &Tx<'_>, key: &str) -> Result<Option<String>> {
    Ok(tx
        .rows(
            "SELECT value FROM harness_setting WHERE key = ?",
            &[key.into()],
        )?
        .first()
        .map(|r| r.text(0).map(str::to_string))
        .transpose()?)
}

/// Keeps one of the harness's settings in this file, or forgets it when there is no value.
pub(crate) fn put_setting(tx: &Tx<'_>, key: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(value) => tx.exec(
            "INSERT INTO harness_setting (key, value) VALUES (?, ?)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            &[key.into(), value.into()],
        )?,
        None => tx.exec("DELETE FROM harness_setting WHERE key = ?", &[key.into()])?,
    };
    Ok(())
}

/// The target's state now, as the text a write keeps.
fn state_text(tx: &Tx<'_>, target: &Target) -> Result<String> {
    match target {
        Target::Setting(key) => serde_json::to_string(&setting_state(tx, key)?),
        Target::Lesson(id) => serde_json::to_string(&lesson_state(tx, id)?),
        Target::Adopted => serde_json::to_string(&adopted_state(tx)?),
        Target::Learning => serde_json::to_string(&Learned {
            lessons: lessons_state(tx)?,
            adopted: adopted_state(tx)?,
        }),
    }
    .map_err(unreadable)
}

const ENTRY_COLS: &str = "id, target, action, author, before_sha256, before, after_sha256, after, undoes, at, date(at, 'unixepoch')";

fn entry_from(r: &Row) -> Result<LedgerEntry> {
    let none = |what: &str, key: &str| {
        LearningError::Unreadable(format!("the {what} {key} is none it knows"))
    };
    let (target, action, author) = (r.text(1)?, r.text(2)?, r.text(3)?);
    Ok(LedgerEntry {
        id: r.text(0)?.to_string(),
        target: Target::of(target).ok_or_else(|| none("target", target))?,
        action: Action::ALL
            .into_iter()
            .find(|a| a.key() == action)
            .ok_or_else(|| none("action", action))?,
        author: Author::ALL
            .into_iter()
            .find(|a| a.key() == author)
            .ok_or_else(|| none("author", author))?,
        before_sha256: r.text(4)?.to_string(),
        before: r.text(5)?.to_string(),
        after_sha256: r.text(6)?.to_string(),
        after: r.text(7)?.to_string(),
        undoes: r.opt_text(8)?.map(str::to_string),
        at: r.int(9)?,
        day: r.text(10)?.to_string(),
    })
}

fn entry_in(tx: &Tx<'_>, id: &str) -> Result<Option<LedgerEntry>> {
    tx.rows(
        &format!("SELECT {ENTRY_COLS} FROM ledger WHERE id = ?"),
        &[id.into()],
    )?
    .first()
    .map(entry_from)
    .transpose()
}

/// Keeps one write: its id is hashed over the write before it, so the ledger's order is addressed too
/// and the same change made twice is two writes.
fn record(
    tx: &Tx<'_>,
    target: &Target,
    action: Action,
    author: Author,
    before: &str,
    after: &str,
    undoes: Option<&str>,
) -> Result<LedgerEntry> {
    let last = tx
        .rows("SELECT id FROM ledger ORDER BY seq DESC LIMIT 1", &[])?
        .first()
        .map(|r| r.text(0).map(str::to_string))
        .transpose()?
        .unwrap_or_default();
    let (before_sha256, after_sha256) = (sha256_of(before), sha256_of(after));
    let target = target.key();
    let mut h = Sha256::new();
    for part in [
        last.as_str(),
        target.as_str(),
        action.key(),
        author.key(),
        before_sha256.as_str(),
        after_sha256.as_str(),
        undoes.unwrap_or_default(),
    ] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    let id = hex::encode(h.finalize());
    tx.exec(
        &format!(
            "INSERT INTO ledger
                (id, target, action, author, before_sha256, before, after_sha256, after, undoes, at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, {CLOCK})"
        ),
        &[
            id.as_str().into(),
            target.as_str().into(),
            action.key().into(),
            author.key().into(),
            before_sha256.as_str().into(),
            before.into(),
            after_sha256.as_str().into(),
            after.into(),
            undoes.into(),
        ],
    )?;
    entry_in(tx, &id)?
        .ok_or_else(|| LearningError::Unreadable("the write made was not kept".to_string()))
}

/// Makes one change to a target and keeps it in the ledger, in one transaction: both happen or
/// neither. A change that leaves the target as it was is no write, and keeps none.
pub(crate) fn write<T>(
    store: &ProjectStore,
    target: &Target,
    action: Action,
    author: Author,
    change: impl FnOnce(&Tx<'_>) -> Result<T>,
) -> Result<(T, Option<LedgerEntry>)> {
    write_in(store.db(), target, action, author, change)
}

/// [`write`], in whichever file holds the ledger: a project's, or the person's own for the harness's
/// settings (S105).
pub(crate) fn write_in<T>(
    db: Db<'_>,
    target: &Target,
    action: Action,
    author: Author,
    change: impl FnOnce(&Tx<'_>) -> Result<T>,
) -> Result<(T, Option<LedgerEntry>)> {
    db.tx(|tx| {
        let before = state_text(tx, target)?;
        let out = change(tx)?;
        let after = state_text(tx, target)?;
        let entry = match before == after {
            true => None,
            false => Some(record(tx, target, action, author, &before, &after, None)?),
        };
        Ok((out, entry))
    })
}

/// The characters the lessons the cap counts take, as [`crate::used`] counts them.
pub(crate) fn used_in(tx: &Tx<'_>) -> Result<usize> {
    let lines: Vec<usize> = tx
        .rows(
            "SELECT cue, lesson FROM lesson WHERE waiting = 0 AND archived = 0",
            &[],
        )?
        .iter()
        .map(|r| Ok(line_of(r.text(0)?, r.text(1)?).chars().count()))
        .collect::<Result<_>>()?;
    Ok(lines.iter().sum::<usize>() + lines.len().saturating_sub(1))
}

/// Whether a lesson the cap does not count now would take the project's lessons past it.
pub(crate) fn past_cap_with(tx: &Tx<'_>, state: &LessonState) -> Result<bool> {
    let used = used_in(tx)?;
    let line = line_of(&state.cue, &state.lesson).chars().count();
    Ok(used + line + usize::from(used > 0) > LESSONS_CAP)
}

fn put_lesson_back(tx: &Tx<'_>, id: &str, before: &Option<LessonState>) -> Result<()> {
    let Some(before) = before else {
        // It was not yet written: nothing is deleted, so its writing is undone by archiving it.
        tx.exec(
            "UPDATE lesson SET archived = 1, pinned = 0 WHERE id = ?",
            &[id.into()],
        )?;
        return Ok(());
    };
    let now = lesson_state(tx, id)?.ok_or_else(|| LearningError::NoSuchLesson(id.to_string()))?;
    if before.counted() && !now.counted() && past_cap_with(tx, before)? {
        return Err(LearningError::NoRoom(line_of(&before.cue, &before.lesson)));
    }
    set_standing(tx, id, before)
}

/// Sets how a lesson stands, and starts its count again: it was put back by the person.
fn set_standing(tx: &Tx<'_>, id: &str, state: &LessonState) -> Result<()> {
    tx.exec(
        &format!(
            "UPDATE lesson SET waiting = ?, quarantined = ?, archived = ?, pinned = ?, stale = ?,
                since = {CLOCK}
             WHERE id = ?"
        ),
        &[
            state.waiting.into(),
            state.quarantined.into(),
            state.archived.into(),
            state.pinned.into(),
            state.stale.into(),
            id.into(),
        ],
    )?;
    Ok(())
}

fn put_adopted_back(tx: &Tx<'_>, before: &[StandingVersion]) -> Result<()> {
    tx.exec(
        "UPDATE adopted SET state = 'set_aside' WHERE state != 'set_aside'",
        &[],
    )?;
    // Those before the current one first: the file holds one current version at a time.
    let mut order: Vec<&StandingVersion> = before.iter().collect();
    order.sort_by_key(|s| s.state == "current");
    for s in order {
        let changed = tx.exec(
            "UPDATE adopted SET state = ? WHERE version = ? AND sha256 = ?",
            &[
                s.state.as_str().into(),
                i64::from(s.version).into(),
                s.sha256.as_str().into(),
            ],
        )?;
        if changed != 1 {
            return Err(LearningError::Unreadable(format!(
                "the version {} to put back is not held",
                s.version
            )));
        }
    }
    Ok(())
}

/// The ids of the lessons a write over everything changed: those it left other than it found them.
fn changed_lessons<'a>(
    before: &'a Learned,
    after: &'a Learned,
) -> impl Iterator<Item = &'a String> {
    after
        .lessons
        .iter()
        .filter(|(id, left)| before.lessons.get(*id) != Some(*left))
        .map(|(id, _)| id)
}

/// Puts back what a write over everything changed, and nothing else: each lesson it changed as it
/// found it, and the adopted harness when it changed that. A lesson written since is left as it is.
///
/// A lesson put back among those the cap counts must fit beside what was learned since. One that
/// does not comes back waiting past the cap, the earliest written first to the room there is: nothing
/// is cut for it, and the undo is never refused for want of room.
fn put_learned_back(tx: &Tx<'_>, before: &Learned, after: &Learned) -> Result<()> {
    let changed: Vec<&String> = changed_lessons(before, after).collect();
    let written = tx.rows("SELECT id FROM lesson ORDER BY rowid", &[])?;
    for r in &written {
        let id = r.text(0)?;
        let Some(found) = before.lessons.get(id) else {
            continue;
        };
        if !changed.iter().any(|c| c.as_str() == id) {
            continue;
        }
        let now =
            lesson_state(tx, id)?.ok_or_else(|| LearningError::NoSuchLesson(id.to_string()))?;
        let mut back = found.clone();
        if back.counted() && !now.counted() && past_cap_with(tx, &back)? {
            back.waiting = true;
        }
        set_standing(tx, id, &back)?;
    }
    if before.adopted != after.adopted {
        put_adopted_back(tx, &before.adopted)?;
    }
    Ok(())
}

/// Puts back what a write changed, as the write found it.
fn put_back(tx: &Tx<'_>, entry: &LedgerEntry) -> Result<()> {
    match &entry.target {
        Target::Lesson(id) => put_lesson_back(
            tx,
            id,
            &serde_json::from_str(&entry.before).map_err(unreadable)?,
        ),
        Target::Adopted => {
            let before: Vec<StandingVersion> =
                serde_json::from_str(&entry.before).map_err(unreadable)?;
            put_adopted_back(tx, &before)
        }
        Target::Learning => {
            let before: Learned = serde_json::from_str(&entry.before).map_err(unreadable)?;
            let after: Learned = serde_json::from_str(&entry.after).map_err(unreadable)?;
            put_learned_back(tx, &before, &after)
        }
        // A project's own value of a setting is put back as it was: a value it held is never
        // looser than the person's was then, and a run takes the tighter of the two whatever
        // the person has chosen since ([`crate::HarnessSettings::tightened_by`]).
        Target::Setting(key) => {
            let before: Option<String> = serde_json::from_str(&entry.before).map_err(unreadable)?;
            put_setting(tx, key, before.as_deref())
        }
    }
}

/// What the project has learned now, read once however many writes are held to it.
struct Now<'t, 'c> {
    tx: &'t Tx<'c>,
    hashes: BTreeMap<String, String>,
    learned: Option<Learned>,
}

impl<'t, 'c> Now<'t, 'c> {
    fn of(tx: &'t Tx<'c>) -> Self {
        Now {
            tx,
            hashes: BTreeMap::new(),
            learned: None,
        }
    }

    /// Whether what a write changed still stands as the write left it, so that undoing it loses no
    /// later write.
    ///
    /// - A write to one lesson, or to the adopted harness, is held to all of its target.
    /// - A write over everything (Start fresh, or its undo) is held to what it changed alone: each
    ///   lesson it changed, and the adopted harness when it changed that. A lesson written since, or
    ///   one it found archived and left so, is no part of it, and its undo touches neither.
    fn stands(&mut self, entry: &LedgerEntry) -> Result<bool> {
        if entry.target != Target::Learning {
            let key = entry.target.key();
            if !self.hashes.contains_key(&key) {
                let hash = sha256_of(&state_text(self.tx, &entry.target)?);
                self.hashes.insert(key.clone(), hash);
            }
            return Ok(self.hashes.get(&key) == Some(&entry.after_sha256));
        }
        let before: Learned = serde_json::from_str(&entry.before).map_err(unreadable)?;
        let after: Learned = serde_json::from_str(&entry.after).map_err(unreadable)?;
        let now = match &mut self.learned {
            Some(now) => now,
            none => none.insert(Learned {
                lessons: lessons_state(self.tx)?,
                adopted: adopted_state(self.tx)?,
            }),
        };
        Ok(
            changed_lessons(&before, &after).all(|id| now.lessons.get(id) == after.lessons.get(id))
                && (before.adopted == after.adopted || now.adopted == after.adopted),
        )
    }
}

/// Every write to one of the harness's settings in this file's ledger, the newest first (S105).
pub(crate) fn setting_entries(db: Db<'_>) -> Result<Vec<LedgerEntry>> {
    db.rows(
        &format!("SELECT {ENTRY_COLS} FROM ledger WHERE target LIKE 'setting/%' ORDER BY seq DESC"),
        &[],
    )?
    .iter()
    .map(entry_from)
    .collect()
}

/// A project's ledger, over its own store.
pub struct Ledger<'s> {
    store: &'s ProjectStore,
}

impl<'s> Ledger<'s> {
    /// The ledger of a project's store. Runs this crate's migrations, so the store must be open to
    /// write.
    pub fn new(store: &'s ProjectStore) -> Result<Self> {
        store.migrate(crate::MIGRATIONS)?;
        Ok(Self { store })
    }

    /// Every write, the newest first.
    pub fn entries(&self) -> Result<Vec<LedgerEntry>> {
        self.store
            .db()
            .rows(
                &format!("SELECT {ENTRY_COLS} FROM ledger ORDER BY seq DESC"),
                &[],
            )?
            .iter()
            .map(entry_from)
            .collect()
    }

    /// Every write, the newest first, each in a sentence and saying whether it can be undone now.
    pub fn listed(&self) -> Result<Vec<Listed>> {
        let entries = self.entries()?;
        let stands: Vec<bool> = self.store.db().tx(|tx| -> Result<_> {
            let mut now = Now::of(tx);
            entries.iter().map(|e| now.stands(e)).collect()
        })?;
        Ok(entries
            .iter()
            .zip(stands)
            .map(|(e, can_undo)| {
                let undid = e
                    .undoes
                    .as_ref()
                    .and_then(|id| entries.iter().find(|u| &u.id == id));
                Listed {
                    words: match undid {
                        Some(undid) if undid.action == Action::Undone => {
                            "You undid an undo.".to_string()
                        }
                        Some(undid) => format!("You undid this: {}", undid.words()),
                        None => e.words(),
                    },
                    can_undo,
                    entry: e.clone(),
                }
            })
            .collect())
    }

    /// Undoes one write on its own: what it changed is put back as the write found it, and the undo
    /// is kept as a write by the person, which can be undone in turn.
    ///
    /// - Refused when what it changed no longer stands as the write left it: a later write would be
    ///   lost. Nothing changes, and the later write, undone first, makes way. Start fresh is held to
    ///   the lessons and the adopted harness it changed, never to a lesson written since.
    /// - Nothing is deleted. A lesson's writing is undone by archiving it; an adoption by setting its
    ///   version aside, the one before it the project's again.
    /// - A lesson put back among those the cap counts must fit: refused when it would not. Start
    ///   fresh's undo is not refused for it: a lesson that no longer fits comes back waiting past the
    ///   cap.
    /// - A lesson put back starts its count again, so the curator does not archive it at once.
    pub fn undo(&self, id: &str) -> Result<LedgerEntry> {
        self.store.db().tx(|tx| {
            let entry =
                entry_in(tx, id)?.ok_or_else(|| LearningError::NoSuchWrite(id.to_string()))?;
            if !Now::of(tx).stands(&entry)? {
                return Err(LearningError::ChangedSince(entry.words()));
            }
            let now = state_text(tx, &entry.target)?;
            put_back(tx, &entry)?;
            let after = state_text(tx, &entry.target)?;
            record(
                tx,
                &entry.target,
                Action::Undone,
                Author::Person,
                &now,
                &after,
                Some(id),
            )
        })
    }

    /// Start fresh: every lesson is archived, a pinned one too, and the adopted harness set aside, in
    /// one write by the person. Nothing is deleted, and one undo puts all of it back, whatever was
    /// learned since. Refused when the project has learned nothing that stands.
    pub fn start_fresh(&self) -> Result<LedgerEntry> {
        let (_, entry) = write(
            self.store,
            &Target::Learning,
            Action::StartedFresh,
            Author::Person,
            |tx| {
                tx.exec(
                    "UPDATE lesson SET archived = 1, pinned = 0 WHERE archived = 0 OR pinned = 1",
                    &[],
                )?;
                tx.exec(
                    "UPDATE adopted SET state = 'set_aside' WHERE state != 'set_aside'",
                    &[],
                )?;
                Ok(())
            },
        )?;
        entry.ok_or(LearningError::NothingLearned)
    }
}

#[cfg(test)]
mod tests;
