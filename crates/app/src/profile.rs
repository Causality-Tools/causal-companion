//! The user profile (S104; Learning.md, The user profile; ADR 0024): how the person likes work done,
//! kept in their own file and read by every turn of a chat.
//!
//! - **A turn reads it as it stood when the turn began** ([`App::profile_for_turn`]), so what the
//!   turn's own question teaches steers the next turn, never this one. A profile that cannot be read
//!   never costs the person their answer: the turn runs without it and says so.
//! - **What a turn read is kept by its run** ([`keep_given`]), in the project's own file and by
//!   reference alone ([`Given`]: which typed values, which sentences, never their words), so an
//!   improve pass on its answer gives each candidate's run the same ([`App::profile_for_probes`]) and
//!   the pool compares like with like.
//! - **A turn's question is heard after the turn is kept** ([`App::hear`]): System One is asked of
//!   each of its sentences whether it states a lasting preference and which, reading the person's
//!   sentences and nothing else, and what it hears is written by the profile's writer. Each change is
//!   given back to show as "Remembered: …" with its undo ([`App::undo_remembered`]). Nothing is asked
//!   or written in a Private project's turn, while the person has paused learning, with no System
//!   One model, or once the turn was stopped; Stop ends the wait for System One too.
//! - **About you** ([`App::profile`]): the profile as the person reads it, with their own choice of
//!   each typed value, the removal of a sentence of theirs, and the Keep learning switch.

use crate::work::Routes;
use crate::{App, AppError, Result};
use cc_catalogue::Catalogued;
use cc_learning::{
    Field, Heard, Kept, NOTE_CHARS, NOTES_CAP, Note, Origin, PersonWords, Preference, Profile,
};
use cc_models::{Answer, DecisionModel, OllamaSystemOne, Question};
use cc_store::{ProjectEntry, ProjectStore, Val};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The profile each chat turn's run was given, by its run: a step of the project's migrations.
pub(crate) const STEP: &str = "CREATE TABLE run_profile (
    run TEXT PRIMARY KEY CHECK (length(trim(run)) > 0),
    given TEXT NOT NULL CHECK (json_valid(given)),
    saved_at INTEGER NOT NULL
);";

/// What a run was given of the profile, by reference and never in words: each typed value by its
/// key and each of the person's sentences by its id. A sentence's words stay in the person's file
/// alone, so one removed there is kept in no project's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Given {
    typed: Vec<String>,
    notes: Vec<i64>,
}

impl Given {
    fn is_empty(&self) -> bool {
        self.typed.is_empty() && self.notes.is_empty()
    }
}

/// Keeps what a turn's run was given of the profile, by its run. A run given none keeps nothing.
pub(crate) fn keep_given(store: &ProjectStore, run: &str, given: &Given) -> Result<()> {
    if given.is_empty() {
        return Ok(());
    }
    let json = serde_json::to_string(given).unwrap_or_default();
    store.db().exec(
        "INSERT INTO run_profile (run, given, saved_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(run) DO UPDATE SET given = excluded.given, saved_at = excluded.saved_at",
        &[
            Val::from(run.to_string()),
            Val::from(json),
            Val::Int(i64::try_from(crate::work::now_secs()).unwrap_or(0)),
        ],
    )?;
    Ok(())
}

/// What a run was given of the profile; nothing for a run given none.
fn given_to(store: &ProjectStore, run: &str) -> Result<Given> {
    let rows = store.db().rows(
        "SELECT given FROM run_profile WHERE run = ?1",
        &[Val::from(run.to_string())],
    )?;
    Ok(match rows.first() {
        Some(r) => serde_json::from_str(r.text(0)?).unwrap_or_default(),
        None => Given::default(),
    })
}

/// A project is marked Private: the sentences its turns taught the person's profile are taken back
/// ([`Profile::project_private`]).
pub(crate) fn project_private(person: &cc_store::PersonStore, project: &str) -> Result<usize> {
    Profile::project_private(person, project).map_err(work_error)
}

/// Why an improve pass on an answer is not started: a preference the answer was written to has been
/// changed or removed since, so its candidates could not be asked as it was.
pub(crate) const CHANGED_SINCE: &str = "Nothing was started: a preference this answer was written to has been changed or removed since. Ask again with the box ticked. The first result stands.";

fn work_error(e: impl Catalogued) -> AppError {
    AppError::Work(e.entry())
}

/// One thing a turn taught the profile, as its thread shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remembered {
    /// The change, by which it is undone.
    pub id: i64,
    /// What was remembered, in words, after "Remembered: ".
    pub words: String,
}

/// What a turn's question taught the profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taught {
    pub remembered: Vec<Remembered>,
    /// Why something heard was not kept, or why the question could not be heard, in a sentence.
    pub not_kept: Option<String>,
}

/// The profile as About you shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileState {
    /// Whether the profile keeps learning from what the person says in a chat.
    pub learning: bool,
    /// Each typed field with the value it holds, if any.
    pub typed: Vec<(Field, Option<Preference>)>,
    /// The person's own sentences, the oldest first.
    pub notes: Vec<Note>,
}

/// The name of the question asked of the person's sentence at `place`, from 0.
fn question_name(place: usize) -> String {
    format!("said_{}", place + 1)
}

impl App {
    fn user_profile(&self) -> Result<Profile<'_>> {
        Profile::new(&self.person).map_err(work_error)
    }

    /// The profile as a run's prompt carries it, a preference a line, and the same by reference.
    fn profile_read(&self) -> Result<(Vec<String>, Given)> {
        let profile = self.user_profile()?;
        let typed = profile.typed().map_err(work_error)?;
        let notes = profile.notes().map_err(work_error)?;
        Ok((
            typed
                .iter()
                .map(|p| p.line().to_string())
                .chain(notes.iter().map(Note::line))
                .collect(),
            Given {
                typed: typed.iter().map(|p| p.key().to_string()).collect(),
                notes: notes.iter().map(|n| n.id).collect(),
            },
        ))
    }

    /// The profile as a chat turn's run is given it, as it stands when the turn begins, with the
    /// same by reference to keep by its run. One that cannot be read never costs the person their
    /// answer: the turn is given none, and the sentence says so beside the answer.
    pub(crate) fn profile_for_turn(&self) -> (Vec<String>, Given, Option<String>) {
        match self.profile_read() {
            Ok((lines, given)) => (lines, given, None),
            Err(e) => (
                Vec::new(),
                Given::default(),
                Some(format!(
                    "What the app keeps about how you like work done could not be read, so this answer was written without it. {}",
                    e.entry().message
                )),
            ),
        }
    }

    /// The profile each candidate's run of an improve pass is given: what the first answer's run
    /// was given, so the pool compares like with like, and nothing learned since. `Err` with why the
    /// pass is not started: the profile no longer holds one of those preferences (changed, removed,
    /// undone or taken back by a project marked Private), which is then sent to no model again, or
    /// it cannot be read.
    pub(crate) fn profile_for_probes(
        &self,
        store: &ProjectStore,
        run: &str,
    ) -> Result<std::result::Result<Vec<String>, String>> {
        let given = given_to(store, run)?;
        if given.is_empty() {
            return Ok(Ok(Vec::new()));
        }
        let held = self.user_profile().and_then(|p| {
            Ok((
                p.typed().map_err(work_error)?,
                p.notes().map_err(work_error)?,
            ))
        });
        let (typed, notes) = match held {
            Ok(held) => held,
            Err(e) => {
                return Ok(Err(format!(
                    "Nothing was started: this answer was written to what the app keeps about how you like work done, which could not be read. {} The first result stands.",
                    e.entry().message.trim()
                )));
            }
        };
        let lines: Option<Vec<String>> = given
            .typed
            .iter()
            .map(|key| {
                typed
                    .iter()
                    .find(|p| p.key() == key)
                    .map(|p| p.line().to_string())
            })
            .chain(
                given
                    .notes
                    .iter()
                    .map(|id| notes.iter().find(|n| n.id == *id).map(Note::line)),
            )
            .collect();
        Ok(lines.ok_or_else(|| CHANGED_SINCE.to_string()))
    }

    /// The profile as About you shows it.
    pub fn profile(&self) -> Result<ProfileState> {
        let profile = self.user_profile()?;
        let held = profile.typed().map_err(work_error)?;
        Ok(ProfileState {
            learning: profile.learning().map_err(work_error)?,
            typed: Field::ALL
                .into_iter()
                .map(|f| (f, held.iter().copied().find(|p| p.field() == f)))
                .collect(),
            notes: profile.notes().map_err(work_error)?,
        })
    }

    /// The person's own choice of a typed field's value, by their keys, or of none.
    pub fn set_preference(&self, field: &str, value: Option<&str>) -> Result<ProfileState> {
        let no_such = || {
            AppError::Work(cc_catalogue::Entry::new(
                "app/no-such-preference",
                "That is no preference the app keeps about you.",
                "Nothing was changed. Open Memory, About you, and choose again.",
            ))
        };
        let field = Field::from_key(field).ok_or_else(no_such)?;
        let to = match value {
            Some(v) => Some(
                Preference::from_key(v)
                    .filter(|p| p.field() == field)
                    .ok_or_else(no_such)?,
            ),
            None => None,
        };
        self.user_profile()?.set(field, to).map_err(work_error)?;
        self.profile()
    }

    /// The person's own removal of one of their sentences.
    pub fn forget_preference(&self, note: i64) -> Result<ProfileState> {
        self.user_profile()?.forget(note).map_err(work_error)?;
        self.profile()
    }

    /// Keep learning, on or off: off, no turn's question is heard and nothing is written; what the
    /// profile holds stays and still steers.
    pub fn keep_learning(&self, on: bool) -> Result<ProfileState> {
        self.user_profile()?.set_learning(on).map_err(work_error)?;
        self.profile()
    }

    /// Undoes one thing a turn taught the profile, on its own: from the next turn it steers nothing.
    pub fn undo_remembered(&self, change: i64) -> Result<()> {
        self.user_profile()?
            .undo(change)
            .map(|_| ())
            .map_err(work_error)
    }

    /// What the turns of a project's chat taught the profile and still stands, each with its turn.
    pub fn remembered_in(&self, project: &str) -> Result<Vec<(u32, Remembered)>> {
        Ok(self
            .user_profile()?
            .said_in(project)
            .map_err(work_error)?
            .into_iter()
            .filter_map(|c| {
                Some((
                    c.turn?,
                    Remembered {
                        id: c.id,
                        words: c.words,
                    },
                ))
            })
            .collect())
    }

    /// Hears a turn's question for the profile: System One is asked of each sentence of it, in one
    /// call that reads the person's sentences and nothing else, and what it hears at or above the
    /// line is written. Nothing is asked in a Private project's turn, while learning is paused,
    /// with no System One model, or once the turn was stopped: Stop ends the wait for System One,
    /// and nothing is remembered. It never costs the person their answer: a call or a write that
    /// fails is said in a sentence, and nothing is remembered.
    pub(crate) async fn hear(
        &self,
        project: &ProjectEntry,
        turn: u32,
        private: bool,
        question: &str,
        routes: &Routes,
        cancel: &cc_host::Cancel,
    ) -> Taught {
        let not_heard = |why: &str| Taught {
            remembered: Vec::new(),
            not_kept: Some(format!(
                "What you said could not be checked for preferences to remember, so nothing was remembered from it. {why}"
            )),
        };
        if private || cancel.is_cancelled() {
            return Taught::default();
        }
        let profile = match self.user_profile() {
            Ok(p) => p,
            Err(e) => return not_heard(&e.entry().message),
        };
        match profile.learning() {
            Ok(true) => {}
            Ok(false) => return Taught::default(),
            Err(e) => return not_heard(&e.entry().message),
        }
        let words = PersonWords::message(question);
        if words.sentences().is_empty() {
            return Taught::default();
        }
        // System One answers through Ollama's `/v1/systemone`, so its route is always an Ollama host.
        let Some((s1r, s1c)) = routes
            .system_one()
            .and_then(|r| r.client.ollama().map(|c| (r, c)))
        else {
            return Taught::default();
        };
        let s1 = OllamaSystemOne::new(
            s1c.clone().for_project(Some(project.id.clone())),
            s1r.model.clone(),
        );
        let criteria: BTreeMap<String, String> = cc_learning::options()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let questions: BTreeMap<String, Question> = (0..words.sentences().len())
            .map(|i| {
                (
                    question_name(i),
                    Question::Choice {
                        instructions: cc_learning::instructions(i + 1),
                        criteria: criteria.clone(),
                    },
                )
            })
            .collect();
        let answers = match cancel
            .until(s1.decide(&cc_learning::said_state(&words), &questions))
            .await
        {
            Some(Ok(a)) => a,
            Some(Err(e)) => return not_heard(&e.entry().message),
            // Stopped while System One was asked: the person is not kept waiting, nothing is written.
            None => return Taught::default(),
        };
        // The project as it is marked now: one marked Private while its turn ran teaches nothing,
        // and one whose mark cannot be read is taken as Private.
        let private = self
            .person
            .projects()
            .map(|all| all.iter().any(|p| p.id == project.id && p.private))
            .unwrap_or(true);
        let origin = Origin {
            project: &project.id,
            turn: Some(turn),
            private,
        };
        let mut taught = Taught::default();
        for (i, sentence) in words.sentences().iter().enumerate() {
            // A message longer than System One reads is not cut to fit: nothing is heard in it.
            let heard = match answers.get(&question_name(i)) {
                Some(Answer::Choice {
                    choice,
                    probabilities,
                    ..
                }) => Heard::from_choice(choice, probabilities.get(choice).copied().unwrap_or(0.0)),
                _ => Heard::Nothing,
            };
            match profile.remember(&words, i, heard, origin) {
                Ok(Kept::Remembered(_) | Kept::Nothing) => {}
                Ok(Kept::Full) => {
                    taught.not_kept = Some(format!(
                        "Not remembered: \"{sentence}\". The app keeps at most {NOTES_CAP} preferences in your own words; remove one under Memory, About you, to make room."
                    ));
                }
                Ok(Kept::TooLong) => {
                    taught.not_kept = Some(format!(
                        "Not remembered: a preference kept in your own words is at most {NOTE_CHARS} characters, and that sentence is longer. Say it more briefly to have it remembered."
                    ));
                }
                Err(e) => {
                    taught.not_kept = Some(format!(
                        "Not remembered: \"{sentence}\". {}",
                        e.entry().message
                    ));
                }
            }
        }
        // What the turn taught that stands: one sentence overtaken by a later one of the same
        // question is not shown with an undo of its own.
        match self.remembered_in(&project.id) {
            Ok(said) => {
                taught.remembered = said
                    .into_iter()
                    .filter(|(at, _)| *at == turn)
                    .map(|(_, r)| r)
                    .collect();
            }
            Err(e) => {
                taught.not_kept = Some(format!(
                    "What was remembered from this question could not be listed. {}",
                    e.entry().message
                ));
            }
        }
        taught
    }
}
