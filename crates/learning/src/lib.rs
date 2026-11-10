//! Steps as rows, lessons, the curator and ledger, the improve loop.
//!
//! As built (S099): a lesson and the project's `lesson` table ([`Lessons`]), and the review of a
//! delivered run, which answers with at most one lesson and whose answer is checked with no model
//! before anything keeps it ([`judge`]). The review's call is made by the composition root; nothing here
//! does I/O beyond the project's own file.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Harness/Learning.md.

mod lesson;
mod review;

pub use lesson::{
    Confidence, LESSONS_CAP, Lesson, Lessons, MIGRATIONS, lesson_id, usage_words, used,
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
            LearningError::Store(e) => e.entry(),
        }
    }
}

#[cfg(test)]
mod tests;
