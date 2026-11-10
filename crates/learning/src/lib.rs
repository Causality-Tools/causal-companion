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
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Harness/Learning.md.

mod adopt;
mod improve;
mod lesson;
mod promote;
mod review;

pub use adopt::{
    Adopted, NewVersion, Version, VersionState, WentBack, Win, edit_sha256, layer_with,
    lost_sources, unsupported_in,
};
pub use promote::{
    Arg, Bound, Call, ClosedForm, Contribution, Harm, PERSON_MIGRATIONS, Promotion, PromotionState,
    Promotions, Rule, STEPS_CAP, Standing, closed_forms, judge_wins, leaked,
};

pub use improve::{
    BUDGET_TIMES, Because, CANDIDATES, Candidate, Chosen, Claim, EDITOR, EDITS_CAP, Editor,
    Entrant, Labelled, Out, Output, Pool, Proposed, Ran, Reason, SELECTOR, Source, Trajectory, Who,
    blind_pool, budget_words, choice_schema, cost_words, editor_prompt, estimate, estimate_words,
    judge_choice, judge_proposal, over, pass_budget, pass_words, proposal_schema, selector_prompt,
    shuffled,
};
pub use lesson::{
    Confidence, Held, LESSONS_CAP, Lesson, Lessons, MIGRATIONS, Untrusted, beside_of, beside_words,
    lesson_id, usage_words, used,
};
pub use review::{
    CUE_CHARS, LESSON_CHARS, Lookup, REVIEW, Step, Trail, Verdict, judge, names_in, numbers_in,
    prompt, schema,
};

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
            LearningError::Store(e) => e.entry(),
        }
    }
}

#[cfg(test)]
mod tests;
