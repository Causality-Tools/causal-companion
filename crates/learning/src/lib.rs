//! Steps as rows, lessons, the curator and ledger, the improve loop.
//!
//! As built (S099): a lesson and the project's `lesson` table ([`Lessons`]), and the review of a
//! delivered run, which answers with at most one lesson and whose answer is checked with no model
//! before anything keeps it ([`judge`]). The review's call is made by the composition root; nothing here
//! does I/O beyond the project's own file.
//!
//! Quarantine (S100): a lesson whose run had untrusted text in its context ([`Untrusted`]) is held in
//! quarantine, and a run reads only the lessons of [`Lessons::for_run`], so it steers nothing until the
//! person keeps it at review ([`Lessons::review`]).
//!
//! The improve pass (S101): what it would cost and may spend, the two editors' input and their
//! proposals checked ([`judge_proposal`]), the blind pool ([`blind_pool`]) and the selector's choice
//! checked ([`judge_choice`]). The composition root makes the calls and runs each candidate.
//!
//! Where a win goes (S102): a chosen candidate is adopted for its project as a version of the project's
//! adopted harness, with its evidence, and Go back restores the one before ([`Adopted`]). Above the
//! project only a closed form travels ([`ClosedForm`]), promoted to the person's learned layer once it
//! is measured across projects ([`judge_wins`], [`Promotions`]), refused when it carries a project's
//! node id or label ([`leaked`]), and reverted on the first unsupported claim in a later run.
//!
//! Curation and rollback (S103): every write to a lesson or to the adopted harness is kept in the
//! project's ledger, content-addressed before and after, with its author, and undone on its own
//! ([`Ledger`]). The curator marks a lesson stale after 30 days without use and archives it at 60, a
//! pinned one exempt, with the time given by its caller ([`Curator`], [`Lessons::curate`]). Start
//! fresh archives every lesson and sets the adopted harness aside in one write ([`Ledger::start_fresh`]).
//!
//! The user profile (S104): how the person likes work done, typed preferences and a capped list of
//! their own sentences, in the person's file ([`Profile`]). Its writer is given the person's own words
//! and nothing else ([`PersonWords`]), and what was made of them carries no text ([`Heard`]); each
//! change is undone on its own ([`Profile::undo`]), and the person can pause it.
//!
//! The harness's settings (S105): every gate on what is learned and promoted, typed, with its default
//! ([`HarnessSettings`], [`Gate`]). The person's choice is kept in their own file and a project's
//! tightening of it in the project's ([`Tightened`]), a loosening refused in words; each change is a
//! write of that file's ledger by the person.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Harness/Learning.md.

mod adopt;
mod curator;
mod improve;
mod ledger;
mod lesson;
mod profile;
mod promote;
mod review;
mod settings;

pub use adopt::{
    Adopted, NewVersion, Version, VersionState, WentBack, Win, edit_sha256, layer_with,
    lost_sources, unsupported_in,
};
pub use curator::{Age, Curator, DAY};
pub use ledger::{
    Action, Author, Learned, Ledger, LedgerEntry, LessonState, Listed, StandingVersion, Target,
};
pub use profile::{
    Change, Field, HEARD_LINE, Heard, Kept, NONE_KEY, NOTE_CHARS, NOTES_CAP, Note, OTHER_KEY,
    Origin, PersonWords, Preference, Profile, SENTENCES_CAP, Said, instructions, options,
    state as said_state,
};
pub use promote::{
    Arg, Bound, Call, ClosedForm, Contribution, Harm, PERSON_MIGRATIONS, Promotion, PromotionState,
    Promotions, Rule, STEPS_CAP, Standing, closed_forms, judge_wins, leaked,
};

pub use improve::{
    BUDGET_TIMES, Because, CANDIDATES, Candidate, Chosen, Claim, EDITOR, EDITS_CAP, Editor,
    Entrant, Labelled, Out, Output, Pool, Proposed, Ran, Reason, SELECTOR, Source, Trajectory, Who,
    blind_pool, budget_words, choice_schema, cost_words, editor_prompt, estimate, estimate_words,
    judge_choice, judge_proposal, over, pass_budget, pass_budget_times, pass_words,
    proposal_schema, selector_prompt, shuffled,
};
pub use lesson::{
    Confidence, Held, LESSONS_CAP, Lesson, Lessons, MIGRATIONS, Untrusted, beside_of, beside_words,
    lesson_id, usage_words, used,
};
pub use review::{
    CUE_CHARS, LESSON_CHARS, Lookup, REVIEW, Step, Trail, Verdict, judge, names_in, numbers_in,
    prompt, schema,
};
pub use settings::{Gate, HarnessSettings, PromotionMode, Shadowing, Shape, Tightened};

use cc_catalogue::{Catalogued, Entry};
use cc_store::StoreError;

/// Why a project's lessons could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum LearningError {
    #[error("a lesson's row could not be read: {0}")]
    Unreadable(String),
    #[error("the project holds no lesson {0}")]
    NoSuchLesson(String),
    #[error("the lesson is not in quarantine: {0}")]
    NotQuarantined(String),
    #[error("the project has adopted no harness to go back from")]
    NothingAdopted,
    #[error("the promotion {0} is not promoted")]
    NotPromoted(i64),
    #[error("the ledger holds no write {0}")]
    NoSuchWrite(String),
    #[error("what the write changed has changed since: {0}")]
    ChangedSince(String),
    #[error("the project has learned nothing that stands")]
    NothingLearned,
    #[error("the lesson would take the project past its cap: {0}")]
    NoRoom(String),
    #[error("the profile holds no change {0}")]
    NoSuchChange(i64),
    #[error("the profile's {0} has changed since")]
    ProfileChangedSince(String),
    #[error("the harness has no setting {0}")]
    NoSuchSetting(String),
    #[error("the setting was refused: {0}")]
    SettingRefused(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

pub type Result<T> = std::result::Result<T, LearningError>;

impl Catalogued for LearningError {
    fn entry(&self) -> Entry {
        match self {
            LearningError::Unreadable(why) => Entry::new(
                "learning/unreadable",
                format!("One of this project's lessons could not be read ({why})."),
                "Nothing was changed. Report it with the steps that led to it.",
            ),
            LearningError::NoSuchLesson(_) => Entry::new(
                "learning/no-such-lesson",
                "This project holds no such lesson to review.",
                "Open Memory again to see the lessons it holds now.",
            ),
            LearningError::NotQuarantined(_) => Entry::new(
                "learning/not-in-quarantine",
                "That lesson is not waiting for your review.",
                "Nothing was changed. Open Memory again to see the lessons that wait.",
            ),
            LearningError::NothingAdopted => Entry::new(
                "learning/nothing-adopted",
                "This project has adopted no harness to go back from.",
                "Nothing was changed. It runs on what it inherits.",
            ),
            LearningError::NotPromoted(_) => Entry::new(
                "learning/not-promoted",
                "That win is not among those shared with your projects now.",
                "Nothing was changed. Open Memory again to see how it stands.",
            ),
            LearningError::NoSuchWrite(_) => Entry::new(
                "learning/no-such-write",
                "This project's ledger holds no such change.",
                "Open Memory again to see the changes it holds now.",
            ),
            LearningError::ChangedSince(_) => Entry::new(
                "learning/changed-since",
                "That change cannot be undone on its own: what it changed has been changed again since.",
                "Nothing was changed. Undo the later change to it first, under Changes in Memory.",
            ),
            LearningError::NothingLearned => Entry::new(
                "learning/nothing-learned",
                "This project has learned nothing to start fresh from.",
                "Nothing was changed. It holds no lesson that is not archived, and has adopted no harness.",
            ),
            LearningError::NoRoom(_) => Entry::new(
                "learning/no-room",
                "Undoing that would take this project's lessons past their cap.",
                "Nothing was changed. Pin the lesson instead: it comes back and waits for room.",
            ),
            LearningError::NoSuchChange(_) => Entry::new(
                "learning/no-such-profile-change",
                "Nothing remembered about you matches that.",
                "Nothing was changed. Open Memory, About you, to see what is remembered now.",
            ),
            LearningError::ProfileChangedSince(field) => Entry::new(
                "learning/profile-changed-since",
                format!(
                    "That cannot be undone on its own: your preference for {field} has been changed again since."
                ),
                "Nothing was changed. Set it as you like under Memory, About you.",
            ),
            LearningError::NoSuchSetting(_) => Entry::new(
                "learning/no-such-setting",
                "The harness has no such setting.",
                "Nothing was changed. Open Settings, then Harness, to see the settings it has.",
            ),
            LearningError::SettingRefused(why) => Entry::new(
                "learning/setting-refused",
                why.clone(),
                "Nothing was changed.",
            ),
            LearningError::Store(e) => e.entry(),
        }
    }
}

#[cfg(test)]
mod tests;
