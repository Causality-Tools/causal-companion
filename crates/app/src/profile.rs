//! The user profile (S104; Learning.md, The user profile; ADR 0024): how the person likes work done,
//! kept in their own file and read by every turn of a chat.
//!
//! - **A turn reads it as it stood when the turn began** ([`App::profile_lines`]), so what the turn's
//!   own question teaches steers the next turn, never this one.
//! - **A turn's question is heard after the turn is kept** ([`App::hear`]): System One is asked of
//!   each of its sentences whether it states a lasting preference and which, reading the person's
//!   sentences and nothing else, and what it hears is written by the profile's writer. Each change is
//!   given back to show as "Remembered: …" with its undo ([`App::undo_remembered`]). Nothing is asked
//!   or written in a Private project's turn, while the person has paused learning, or with no System
//!   One model.
//! - **About you** ([`App::profile`]): the profile as the person reads it, with their own choice of
//!   each typed value, the removal of a sentence of theirs, and the Keep learning switch.

use crate::work::Routes;
use crate::{App, AppError, Result};
use cc_catalogue::Catalogued;
use cc_learning::{
    Field, Heard, Kept, NOTE_CHARS, NOTES_CAP, Note, Origin, PersonWords, Preference, Profile,
};
use cc_models::{Answer, DecisionModel, OllamaSystemOne, Question};
use cc_store::ProjectEntry;
use std::collections::BTreeMap;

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

    /// The profile as a run's prompt carries it, a preference a line.
    pub(crate) fn profile_lines(&self) -> Result<Vec<String>> {
        self.user_profile()?.lines().map_err(work_error)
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
    /// line is written. Nothing is asked in a Private project's turn, while learning is paused, or
    /// with no System One model. It never costs the person their answer: a call or a write that
    /// fails is said in a sentence, and nothing is remembered.
    pub(crate) async fn hear(
        &self,
        project: &ProjectEntry,
        turn: u32,
        private: bool,
        question: &str,
        routes: &Routes,
    ) -> Taught {
        let not_heard = |why: &str| Taught {
            remembered: Vec::new(),
            not_kept: Some(format!(
                "What you said could not be checked for preferences to remember, so nothing was remembered from it. {why}"
            )),
        };
        if private {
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
        let answers = match s1
            .decide(&cc_learning::said_state(&words), &questions)
            .await
        {
            Ok(a) => a,
            Err(e) => return not_heard(&e.entry().message),
        };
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
