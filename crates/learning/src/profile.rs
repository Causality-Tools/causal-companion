//! The user profile (S104; Asking.md, Learning, The user profile; ADR 0024): how the person likes work done,
//! never the content of their work.
//!
//! - **What it holds.** Typed preferences, each a field with enumerated values ([`Preference`]), so
//!   most of the profile cannot carry a project's content; and a list of free-text ones, capped at
//!   [`NOTES_CAP`] entries of at most [`NOTE_CHARS`] characters, each a sentence of the person's kept
//!   word for word ([`Note`]).
//! - **Who writes it.** Only the person's own words reach the writer ([`PersonWords`]): a turn's
//!   question, an edit, a choice. What was made of a sentence ([`Heard`]) carries no text of its own,
//!   only which of the person's sentences and which enumerated value, so nothing a document, a web
//!   page or a tool said can be written here. A turn in a Private project writes nothing, and nothing
//!   is written while the person has paused learning ([`Profile::set_learning`]).
//! - **Undo.** Each change is kept with what it changed ([`Change`]) and undone on its own while
//!   what it changed still stands ([`Profile::undo`]).
//! - **Taken back whole.** A sentence the person removes, or undoes, is kept nowhere: its change
//!   keeps neither its words nor where it was said. A project marked Private takes back the
//!   sentences its turns taught ([`Profile::project_private`]): one may carry what the project is
//!   about, which a typed value cannot.
//!
//! The decision of what a sentence states is the composition root's to ask, of a decision model
//! ([`state`], [`instructions`], [`options`], [`Heard::from_choice`]); nothing here does I/O beyond the person's
//! own file.

use crate::{LearningError, PERSON_MIGRATIONS, Result};
use cc_store::{PersonStore, Row};

/// The profile's tables in the person's file: a step of [`PERSON_MIGRATIONS`].
pub(crate) const TABLES: &str = "CREATE TABLE profile_field (
        field TEXT PRIMARY KEY CHECK (length(trim(field)) > 0 AND length(field) <= 32),
        value TEXT NOT NULL CHECK (length(trim(value)) > 0 AND length(value) <= 32)
    );
    CREATE TABLE profile_note (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        text TEXT NOT NULL UNIQUE CHECK (length(trim(text)) > 0 AND length(text) <= 300)
    );
    CREATE TABLE profile_change (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        said TEXT NOT NULL CHECK (said IN ('message', 'edit', 'choice')),
        field TEXT,
        before TEXT,
        after TEXT,
        note INTEGER,
        text TEXT,
        project TEXT,
        turn INTEGER,
        undone INTEGER NOT NULL DEFAULT 0 CHECK (undone IN (0, 1)),
        at TEXT NOT NULL DEFAULT (datetime('now')),
        CHECK ((field IS NOT NULL AND after IS NOT NULL AND note IS NULL)
            OR (field IS NULL AND note IS NOT NULL AND (text IS NOT NULL OR undone = 1)))
    );
    CREATE INDEX profile_change_project ON profile_change(project, turn);";

/// The most free-text preferences the profile holds (ADR 0024).
pub const NOTES_CAP: usize = 20;
/// The most characters of one free-text preference (`assumption`).
pub const NOTE_CHARS: usize = 300;
/// The most sentences of one message a decision is asked about, the first ones (`assumption`): a
/// preference is said in a sentence or two, and a long message is mostly the task.
pub const SENTENCES_CAP: usize = 12;
/// A sentence is taken to state a preference when the decision gives its choice at least this much
/// of the probability (`assumption`, unmeasured).
pub const HEARD_LINE: f64 = 0.7;

/// The choice's key for a sentence that states no lasting preference.
pub const NONE_KEY: &str = "none";
/// The choice's key for a lasting preference no typed field covers: kept in the person's words.
pub const OTHER_KEY: &str = "other";
/// What the decision is asked of one of the person's sentences, by its number in the state: the
/// state lists their sentences, numbered from 1, and nothing else.
pub fn instructions(number: usize) -> String {
    format!(
        "Sentence {number} was written by a person to their assistant. Does it state a lasting preference about how answers are written for them from now on, and which?"
    )
}

/// The state the decision reads: the person's sentences, numbered from 1, and nothing else.
pub fn state(words: &PersonWords) -> String {
    words
        .sentences()
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}. {s}", i + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A typed field of the profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Length,
    Tone,
    Lead,
    Dates,
}

impl Field {
    pub const ALL: [Field; 4] = [Field::Length, Field::Tone, Field::Lead, Field::Dates];

    pub fn key(self) -> &'static str {
        match self {
            Field::Length => "length",
            Field::Tone => "tone",
            Field::Lead => "lead",
            Field::Dates => "dates",
        }
    }

    pub fn from_key(key: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|f| f.key() == key)
    }

    /// The field as the person reads it.
    pub fn label(self) -> &'static str {
        match self {
            Field::Length => "Length",
            Field::Tone => "Tone",
            Field::Lead => "What comes first",
            Field::Dates => "Dates",
        }
    }

    /// The values the field may hold.
    pub fn values(self) -> Vec<Preference> {
        Preference::ALL
            .into_iter()
            .filter(|p| p.field() == self)
            .collect()
    }
}

/// A typed preference: one field's value, of an enumerated few.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Preference {
    LengthShort,
    LengthDetailed,
    TonePlain,
    ToneFormal,
    LeadAnswer,
    LeadReasons,
    DatesDayFirst,
    DatesMonthFirst,
    DatesYearFirst,
}

impl Preference {
    pub const ALL: [Preference; 9] = [
        Preference::LengthShort,
        Preference::LengthDetailed,
        Preference::TonePlain,
        Preference::ToneFormal,
        Preference::LeadAnswer,
        Preference::LeadReasons,
        Preference::DatesDayFirst,
        Preference::DatesMonthFirst,
        Preference::DatesYearFirst,
    ];

    pub fn field(self) -> Field {
        match self {
            Preference::LengthShort | Preference::LengthDetailed => Field::Length,
            Preference::TonePlain | Preference::ToneFormal => Field::Tone,
            Preference::LeadAnswer | Preference::LeadReasons => Field::Lead,
            Preference::DatesDayFirst
            | Preference::DatesMonthFirst
            | Preference::DatesYearFirst => Field::Dates,
        }
    }

    /// Its key: what the file keeps, and the decision's option.
    pub fn key(self) -> &'static str {
        match self {
            Preference::LengthShort => "length_short",
            Preference::LengthDetailed => "length_detailed",
            Preference::TonePlain => "tone_plain",
            Preference::ToneFormal => "tone_formal",
            Preference::LeadAnswer => "lead_answer",
            Preference::LeadReasons => "lead_reasons",
            Preference::DatesDayFirst => "dates_day_first",
            Preference::DatesMonthFirst => "dates_month_first",
            Preference::DatesYearFirst => "dates_year_first",
        }
    }

    pub fn from_key(key: &str) -> Option<Preference> {
        Preference::ALL.into_iter().find(|p| p.key() == key)
    }

    /// The value as the person reads it beside its field.
    pub fn label(self) -> &'static str {
        match self {
            Preference::LengthShort => "Short",
            Preference::LengthDetailed => "Detailed",
            Preference::TonePlain => "Plain, everyday words",
            Preference::ToneFormal => "Formal",
            Preference::LeadAnswer => "The answer, then the reasons",
            Preference::LeadReasons => "The reasons, then the answer",
            Preference::DatesDayFirst => "Day first: 5 March 2026",
            Preference::DatesMonthFirst => "Month first: March 5, 2026",
            Preference::DatesYearFirst => "Numbers, year first: 2026-03-05",
        }
    }

    /// What the decision is told the option means.
    pub fn meaning(self) -> &'static str {
        match self {
            Preference::LengthShort => "From now on, answers should be short.",
            Preference::LengthDetailed => "From now on, answers should be detailed.",
            Preference::TonePlain => "From now on, answers should be in plain, everyday words.",
            Preference::ToneFormal => "From now on, answers should be in a formal tone.",
            Preference::LeadAnswer => {
                "From now on, answers should start with the answer and give the reasons after."
            }
            Preference::LeadReasons => {
                "From now on, answers should give the reasons first and the answer after."
            }
            Preference::DatesDayFirst => {
                "From now on, dates should be written day first, as in 5 March 2026."
            }
            Preference::DatesMonthFirst => {
                "From now on, dates should be written month first, as in March 5, 2026."
            }
            Preference::DatesYearFirst => {
                "From now on, dates should be written as numbers, year first, as in 2026-03-05."
            }
        }
    }

    /// What the thread says was remembered, after "Remembered: ".
    pub fn words(self) -> &'static str {
        match self {
            Preference::LengthShort => "you like short answers",
            Preference::LengthDetailed => "you like detailed answers",
            Preference::TonePlain => "you like plain, everyday words",
            Preference::ToneFormal => "you like a formal tone",
            Preference::LeadAnswer => "you like the answer first, then the reasons",
            Preference::LeadReasons => "you like the reasons first, then the answer",
            Preference::DatesDayFirst => "you like dates day first, as in 5 March 2026",
            Preference::DatesMonthFirst => "you like dates month first, as in March 5, 2026",
            Preference::DatesYearFirst => "you like dates as numbers, year first, as in 2026-03-05",
        }
    }

    /// Its line in a run's prompt.
    pub fn line(self) -> &'static str {
        match self {
            Preference::LengthShort => "Keep answers short.",
            Preference::LengthDetailed => "Give detailed answers.",
            Preference::TonePlain => "Write in plain, everyday words.",
            Preference::ToneFormal => "Write in a formal tone.",
            Preference::LeadAnswer => "Start with the answer, then give the reasons.",
            Preference::LeadReasons => "Give the reasons first, then the answer.",
            Preference::DatesDayFirst => "Write dates day first, as in 5 March 2026.",
            Preference::DatesMonthFirst => "Write dates month first, as in March 5, 2026.",
            Preference::DatesYearFirst => "Write dates as numbers, year first, as in 2026-03-05.",
        }
    }
}

/// The decision's options for one sentence, each key with what it means: no preference, each typed
/// value, and a preference no field covers.
pub fn options() -> Vec<(&'static str, &'static str)> {
    std::iter::once((
        NONE_KEY,
        "It states no lasting preference about how answers are written: it is a question, a request about this one task, or anything else.",
    ))
    .chain(Preference::ALL.into_iter().map(|p| (p.key(), p.meaning())))
    .chain(std::iter::once((
        OTHER_KEY,
        "It states another lasting preference about how answers are written for the person, which none of the others covers.",
    )))
    .collect()
}

/// How the person said it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    /// A turn's question, as they typed it.
    Message,
    /// An edit they made themselves.
    Edit,
    /// A choice they made themselves.
    Choice,
}

impl Said {
    fn key(self) -> &'static str {
        match self {
            Said::Message => "message",
            Said::Edit => "edit",
            Said::Choice => "choice",
        }
    }
}

/// The person's own words, sentence by sentence: all the writer is ever given to write from. It is
/// made from a turn's question, an edit or a choice and from nothing else: there is no way to make
/// one from a document, a web page or what a tool returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonWords {
    said: Said,
    sentences: Vec<String>,
}

impl PersonWords {
    /// A turn's question, as the person typed it.
    pub fn message(question: &str) -> Self {
        Self::of(Said::Message, question)
    }

    /// An edit the person made themselves.
    pub fn edit(text: &str) -> Self {
        Self::of(Said::Edit, text)
    }

    /// A choice the person made themselves, in its words.
    pub fn choice(text: &str) -> Self {
        Self::of(Said::Choice, text)
    }

    fn of(said: Said, text: &str) -> Self {
        Self {
            said,
            sentences: sentences(text),
        }
    }

    pub fn said(&self) -> Said {
        self.said
    }

    /// Its sentences, in order, each trimmed: the first [`SENTENCES_CAP`] of them.
    pub fn sentences(&self) -> &[String] {
        &self.sentences
    }
}

/// A text's sentences: cut after `.`, `!` or `?` where a space or the end follows, and at each line's
/// end; trimmed, the empty ones dropped, the first [`SENTENCES_CAP`] kept.
fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut from = 0;
        let mut chars = line.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let ends = matches!(c, '.' | '!' | '?')
                && chars.peek().is_none_or(|(_, next)| next.is_whitespace());
            if ends {
                let upto = at + c.len_utf8();
                out.push(line[from..upto].trim().to_string());
                from = upto;
            }
        }
        out.push(line[from..].trim().to_string());
    }
    out.retain(|s| s.chars().any(char::is_alphanumeric));
    out.truncate(SENTENCES_CAP);
    out
}

/// What a decision made of one sentence of the person's. It carries no text: a typed value is one
/// of an enumerated few, and a free-text preference is the person's sentence itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    /// No lasting preference.
    Nothing,
    Typed(Preference),
    /// A preference no typed field covers, kept in the person's words.
    Free,
}

impl Heard {
    /// The decision's choice read: its key and the share of the probability it was given. Below
    /// [`HEARD_LINE`], or with a key that is none of [`options`], nothing was heard.
    pub fn from_choice(key: &str, probability: f64) -> Heard {
        if probability.is_nan() || probability < HEARD_LINE {
            return Heard::Nothing;
        }
        match Preference::from_key(key) {
            Some(p) => Heard::Typed(p),
            None if key == OTHER_KEY => Heard::Free,
            None => Heard::Nothing,
        }
    }
}

/// Where the person said it: the project and the turn of its chat, and whether the turn is one of a
/// Private project, which writes nothing here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Origin<'a> {
    pub project: &'a str,
    pub turn: Option<u32>,
    pub private: bool,
}

/// A free-text preference, in the person's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: i64,
    pub text: String,
}

impl Note {
    /// Its line in a run's prompt: the person's sentence, marked as theirs.
    pub fn line(&self) -> String {
        format!("In their words: \"{}\"", self.text)
    }
}

/// One change to the profile, as the person's file keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub id: i64,
    /// What was remembered, in words, after "Remembered: ".
    pub words: String,
    /// The turn of the project's chat it was said in, when it was said in one.
    pub turn: Option<u32>,
    pub undone: bool,
}

/// What became of one sentence given to the writer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// Nothing was written: nothing was heard, the profile already says so, the turn is a Private
    /// project's, or learning is paused.
    Nothing,
    Remembered(Change),
    /// A free-text preference was heard and not kept: the list is at its cap.
    Full,
    /// A free-text preference was heard and not kept: the sentence is longer than one may be.
    TooLong,
}

/// The person's profile, over their own file.
pub struct Profile<'p> {
    person: &'p PersonStore,
}

const LEARNING: &str = "profile.learning";
const CHANGE_COLS: &str = "id, field, after, text, turn, undone";

impl<'p> Profile<'p> {
    /// The profile in the person's file. Runs this crate's migrations there.
    pub fn new(person: &'p PersonStore) -> Result<Self> {
        person.migrate(PERSON_MIGRATIONS)?;
        Ok(Self { person })
    }

    /// Whether the profile keeps learning from what the person says: on until they pause it.
    pub fn learning(&self) -> Result<bool> {
        Ok(self.person.setting(LEARNING)?.as_deref() != Some("off"))
    }

    /// Pauses learning, or resumes it. Paused, nothing is written from a turn; what the profile holds
    /// stays, still steers, and can still be changed by the person themselves.
    pub fn set_learning(&self, on: bool) -> Result<()> {
        Ok(self
            .person
            .set_setting(LEARNING, if on { "on" } else { "off" })?)
    }

    /// The typed preferences held, in the fields' order.
    pub fn typed(&self) -> Result<Vec<Preference>> {
        let mut held = Vec::new();
        for r in self
            .person
            .db()
            .rows("SELECT field, value FROM profile_field", &[])?
        {
            let (field, value) = (r.text(0)?, r.text(1)?);
            let p = Preference::from_key(value)
                .filter(|p| p.field().key() == field)
                .ok_or_else(|| {
                    LearningError::Unreadable(format!(
                        "the profile's {field} holds {value}, which is no value of it"
                    ))
                })?;
            held.push(p);
        }
        held.sort();
        Ok(held)
    }

    /// The free-text preferences held, the oldest first.
    pub fn notes(&self) -> Result<Vec<Note>> {
        self.person
            .db()
            .rows("SELECT id, text FROM profile_note ORDER BY id", &[])?
            .iter()
            .map(|r| {
                Ok(Note {
                    id: r.int(0)?,
                    text: r.text(1)?.to_string(),
                })
            })
            .collect()
    }

    /// The profile as a run's prompt carries it, a preference a line: the typed ones, then the
    /// person's own sentences, each marked as theirs.
    pub fn lines(&self) -> Result<Vec<String>> {
        Ok(self
            .typed()?
            .into_iter()
            .map(|p| p.line().to_string())
            .chain(self.notes()?.iter().map(Note::line))
            .collect())
    }

    /// Writes what was heard in one sentence of the person's words, the sentence by its place in
    /// them. A typed value replaces its field's; a free-text preference is that sentence, word for
    /// word. Nothing is written in a Private project's turn, while learning is paused, when the
    /// profile already says it, or when `sentence` is none of theirs.
    pub fn remember(
        &self,
        words: &PersonWords,
        sentence: usize,
        heard: Heard,
        origin: Origin<'_>,
    ) -> Result<Kept> {
        let Some(said) = words.sentences().get(sentence) else {
            return Ok(Kept::Nothing);
        };
        if origin.private || !self.learning()? {
            return Ok(Kept::Nothing);
        }
        let (project, turn): (cc_store::Val, cc_store::Val) =
            (origin.project.into(), origin.turn.map(i64::from).into());
        let how = words.said().key();
        let id = match heard {
            Heard::Nothing => return Ok(Kept::Nothing),
            Heard::Typed(p) => {
                let before = self.value_of(p.field())?;
                if before.as_deref() == Some(p.key()) {
                    return Ok(Kept::Nothing);
                }
                self.person.db().tx(|tx| -> Result<i64> {
                    tx.exec(
                        "INSERT INTO profile_field (field, value) VALUES (?, ?)
                         ON CONFLICT (field) DO UPDATE SET value = excluded.value",
                        &[p.field().key().into(), p.key().into()],
                    )?;
                    tx.exec(
                        "INSERT INTO profile_change (said, field, before, after, project, turn)
                         VALUES (?, ?, ?, ?, ?, ?)",
                        &[
                            how.into(),
                            p.field().key().into(),
                            before.into(),
                            p.key().into(),
                            project,
                            turn,
                        ],
                    )?;
                    last_id(&tx.rows("SELECT last_insert_rowid()", &[])?)
                })?
            }
            Heard::Free => {
                if said.chars().count() > NOTE_CHARS {
                    return Ok(Kept::TooLong);
                }
                let notes = self.notes()?;
                if notes.iter().any(|n| n.text == *said) {
                    return Ok(Kept::Nothing);
                }
                if notes.len() >= NOTES_CAP {
                    return Ok(Kept::Full);
                }
                self.person.db().tx(|tx| -> Result<i64> {
                    tx.exec(
                        "INSERT INTO profile_note (text) VALUES (?)",
                        &[said.as_str().into()],
                    )?;
                    let note = last_id(&tx.rows("SELECT last_insert_rowid()", &[])?)?;
                    tx.exec(
                        "INSERT INTO profile_change (said, note, text, project, turn)
                         VALUES (?, ?, ?, ?, ?)",
                        &[how.into(), note.into(), said.as_str().into(), project, turn],
                    )?;
                    last_id(&tx.rows("SELECT last_insert_rowid()", &[])?)
                })?
            }
        };
        Ok(Kept::Remembered(self.change(id)?))
    }

    /// The person's own choice of a field's value, or of none: set as they say, whether or not
    /// learning is paused.
    pub fn set(&self, field: Field, to: Option<Preference>) -> Result<()> {
        match to {
            Some(p) if p.field() == field => self.person.db().exec(
                "INSERT INTO profile_field (field, value) VALUES (?, ?)
                 ON CONFLICT (field) DO UPDATE SET value = excluded.value",
                &[field.key().into(), p.key().into()],
            )?,
            Some(p) => {
                return Err(LearningError::Unreadable(format!(
                    "{} is no value of {}",
                    p.key(),
                    field.key()
                )));
            }
            None => self.person.db().exec(
                "DELETE FROM profile_field WHERE field = ?",
                &[field.key().into()],
            )?,
        };
        Ok(())
    }

    /// The person's own removal of a free-text preference: the sentence goes, and the change that
    /// wrote it keeps neither its words nor where it was said. One already gone is no error.
    pub fn forget(&self, note: i64) -> Result<()> {
        self.person.db().tx(|tx| -> Result<()> {
            tx.exec("DELETE FROM profile_note WHERE id = ?", &[note.into()])?;
            tx.exec(
                "UPDATE profile_change SET text = NULL, project = NULL, turn = NULL, undone = 1
                 WHERE note = ?",
                &[note.into()],
            )?;
            Ok(())
        })
    }

    /// Undoes one change on its own: a typed field goes back to what it held before, and a free-text
    /// preference is removed. Refused in words when the field has been changed again since; undone
    /// twice, or its note already removed, it stays undone.
    pub fn undo(&self, change: i64) -> Result<Change> {
        let rows = self.person.db().rows(
            "SELECT field, before, after, note, undone FROM profile_change WHERE id = ?",
            &[change.into()],
        )?;
        let Some(r) = rows.first() else {
            return Err(LearningError::NoSuchChange(change));
        };
        if !r.bool(4)? {
            match (r.opt_text(0)?, r.opt_int(3)?) {
                (Some(field), _) => {
                    let (before, after) = (r.opt_text(1)?, r.opt_text(2)?);
                    let field = Field::from_key(field).ok_or_else(|| {
                        LearningError::Unreadable(format!("{field} is no field of the profile"))
                    })?;
                    // Changed again since: by a later change that stands, or by the person's own
                    // choice under About you.
                    let later = !self
                        .person
                        .db()
                        .rows(
                            "SELECT 1 FROM profile_change
                             WHERE field = ? AND undone = 0 AND id > ? LIMIT 1",
                            &[field.key().into(), change.into()],
                        )?
                        .is_empty();
                    if later || self.value_of(field)?.as_deref() != after {
                        return Err(LearningError::ProfileChangedSince(
                            field.label().to_lowercase(),
                        ));
                    }
                    self.set(field, before.and_then(Preference::from_key))?;
                }
                (None, Some(note)) => self.forget(note)?,
                (None, None) => {}
            }
            self.person.db().exec(
                "UPDATE profile_change SET undone = 1 WHERE id = ?",
                &[change.into()],
            )?;
        }
        self.change(change)
    }

    /// The changes said in a project's chat that still stand, the oldest first: what its thread
    /// shows beside each turn, each with its undo. One undone is not among them, nor one whose
    /// sentence the person has removed, nor one whose field has been changed again since.
    pub fn said_in(&self, project: &str) -> Result<Vec<Change>> {
        self.person
            .db()
            .rows(
                &format!(
                    "SELECT {CHANGE_COLS} FROM profile_change c
                     WHERE project = ? AND undone = 0
                       AND ((c.note IS NOT NULL
                             AND EXISTS (SELECT 1 FROM profile_note n WHERE n.id = c.note))
                         OR (c.field IS NOT NULL
                             AND EXISTS (SELECT 1 FROM profile_field f
                                         WHERE f.field = c.field AND f.value = c.after)
                             AND c.id = (SELECT max(x.id) FROM profile_change x
                                         WHERE x.field = c.field AND x.undone = 0)))
                     ORDER BY id"
                ),
                &[project.into()],
            )?
            .iter()
            .map(change_from)
            .collect()
    }

    /// A project is marked Private: the sentences its turns taught the profile are taken back, as
    /// what it gave the person's other projects is, and the changes that wrote them keep neither
    /// their words nor where they were said. A typed value its turns set stays: it is one of an
    /// enumerated few and carries nothing of the project. How many sentences were taken back; again
    /// for the same project, none.
    pub fn project_private(person: &PersonStore, project: &str) -> Result<usize> {
        person.migrate(PERSON_MIGRATIONS)?;
        person.db().tx(|tx| -> Result<usize> {
            let taken = tx.exec(
                "DELETE FROM profile_note WHERE id IN
                   (SELECT note FROM profile_change WHERE project = ? AND note IS NOT NULL)",
                &[project.into()],
            )?;
            tx.exec(
                "UPDATE profile_change SET text = NULL, project = NULL, turn = NULL, undone = 1
                 WHERE project = ? AND note IS NOT NULL",
                &[project.into()],
            )?;
            Ok(taken)
        })
    }

    /// A project was deleted: the changes said in it no longer name it. What they taught the profile
    /// is the person's and stays.
    pub fn project_deleted(person: &PersonStore, project: &str) -> Result<()> {
        person.migrate(PERSON_MIGRATIONS)?;
        person.db().exec(
            "UPDATE profile_change SET project = NULL, turn = NULL WHERE project = ?",
            &[project.into()],
        )?;
        Ok(())
    }

    fn value_of(&self, field: Field) -> Result<Option<String>> {
        Ok(self
            .person
            .db()
            .rows(
                "SELECT value FROM profile_field WHERE field = ?",
                &[field.key().into()],
            )?
            .first()
            .map(|r| r.text(0).map(str::to_string))
            .transpose()?)
    }

    fn change(&self, id: i64) -> Result<Change> {
        self.person
            .db()
            .rows(
                &format!("SELECT {CHANGE_COLS} FROM profile_change WHERE id = ?"),
                &[id.into()],
            )?
            .first()
            .map(change_from)
            .ok_or(LearningError::NoSuchChange(id))?
    }
}

fn last_id(rows: &[Row]) -> Result<i64> {
    Ok(rows.first().map(|r| r.int(0)).transpose()?.unwrap_or(0))
}

fn change_from(r: &Row) -> Result<Change> {
    let words = match (r.opt_text(1)?, r.opt_text(2)?, r.opt_text(3)?) {
        (Some(_), Some(after), _) => Preference::from_key(after)
            .map(|p| p.words().to_string())
            .ok_or_else(|| {
                LearningError::Unreadable(format!("{after} is no value the profile knows"))
            })?,
        (None, _, Some(text)) => format!("\"{text}\""),
        // A sentence since removed, undone or taken back: its words are kept nowhere.
        (None, _, None) => "a preference in your own words, since removed".to_string(),
        _ => {
            return Err(LearningError::Unreadable(
                "a change to the profile names nothing it changed".into(),
            ));
        }
    };
    Ok(Change {
        id: r.int(0)?,
        words,
        turn: r.opt_int(4)?.and_then(|t| u32::try_from(t).ok()),
        undone: r.bool(5)?,
    })
}

#[cfg(test)]
mod tests;
