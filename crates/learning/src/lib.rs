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
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Harness/Learning.md.

mod lesson;
mod review;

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
            LearningError::Store(e) => e.entry(),
        }
    }
}

#[cfg(test)]
mod tests;
