//! Every failure state: its problem type, its plain words and the next step. A failure with no entry
//! does not compile: every crate's error enum implements [`Catalogued`], and a variant added without
//! its entry fails the exhaustive `match` in that implementation.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, ADR 0042.

use serde::Serialize;

/// The problem type of a decision service that has stopped answering (S372): a step that meets it
/// pauses, and never hands its work to the chat model in the decision model's place.
pub const DECISION_AWAY: &str = "models/decision-away";

/// What the person sees for one failure: what kind of problem it is, what happened, and what to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// A stable problem type, `crate/kebab-name` (for example `store/wrong-key`). Never shown alone.
    pub problem: &'static str,
    /// What happened, in plain words, in British English.
    pub message: String,
    /// What the person can do next, in plain words.
    pub next_step: String,
}

impl Entry {
    pub fn new(
        problem: &'static str,
        message: impl Into<String>,
        next_step: impl Into<String>,
    ) -> Self {
        Self {
            problem,
            message: message.into(),
            next_step: next_step.into(),
        }
    }

    /// The words the person sees: the message, then the next step.
    pub fn words(&self) -> String {
        format!("{} {}", self.message, self.next_step)
    }
}

/// A failure that has its catalogue entry.
pub trait Catalogued {
    fn entry(&self) -> Entry;
}

#[cfg(test)]
mod tests {
    use super::*;

    enum Planted {
        Missing,
    }

    impl Catalogued for Planted {
        fn entry(&self) -> Entry {
            match self {
                Planted::Missing => Entry::new(
                    "catalogue/planted-missing",
                    "The planted thing is missing.",
                    "Plant it again.",
                ),
            }
        }
    }

    #[test]
    fn an_entry_reads_as_the_message_then_the_next_step() {
        let e = Planted::Missing.entry();
        assert_eq!(e.problem, "catalogue/planted-missing");
        assert_eq!(e.words(), "The planted thing is missing. Plant it again.");
    }
}
