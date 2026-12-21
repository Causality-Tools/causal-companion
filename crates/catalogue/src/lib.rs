//! Every failure state: its problem type, its plain words and the next step. A failure with no entry
//! does not compile: every crate's error enum implements [`Catalogued`], and a variant added without
//! its entry fails the exhaustive `match` in that implementation.
//!
//! Specified on the Causal Companion wiki: Architecture.md, ADR 0042.

use serde::Serialize;

/// The problem type of a decision service that has stopped answering (S372): a step that meets it
/// pauses, and never hands its work to the chat model in the decision model's place.
pub const DECISION_AWAY: &str = "models/decision-away";

/// The problem type of a decision request given up unsent: no place came back on its host's queue
/// for so long that every place was held by a request nobody was finishing, a fault in the app.
pub const QUEUE_JAMMED: &str = "models/queue-jammed";

/// Whether a failure with this `problem` ends a step's asking: its decision model has stopped
/// answering, or no request to its host can be sent. Nothing more is asked in that step, and what
/// is left waits for the next, counted as no try.
pub fn ends_asking(problem: &str) -> bool {
    matches!(problem, DECISION_AWAY | QUEUE_JAMMED)
}

/// The problem of a failure whose own type covers more than one case, where the service is known to
/// have given no answer: a host that failed on its own side is told apart from one that read the
/// request and refused it (S445). Its message and what to do are the failure's own.
pub const NO_ANSWER: &str = "models/no-answer";

/// Whether a failure with this `problem` says the service gave no answer at all: it could not be
/// reached, sent nothing in time, or its connection broke with the request in hand. Nothing was
/// judged, so what was asked about waits; whether it also counts against the thing asked about is
/// for the step to say, by whether anything else was answered meanwhile (S445). A reply that was
/// read and refused, or that fails its checks, is an answer.
pub fn gave_no_answer(problem: &str) -> bool {
    matches!(
        problem,
        DECISION_AWAY
            | QUEUE_JAMMED
            | NO_ANSWER
            | "models/host-unreachable"
            | "models/host-not-found"
            | "models/timed-out"
            | "egress/unreachable"
            | "egress/timed-out"
            | "egress/transfer"
            | "egress/tailnet-offline"
            | "egress/tailnet-unreachable"
    )
}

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

/// The words without the commands they name beside a control: "(`harness host key gpu-box` does the same)"
/// is for the command line, and the window has the control itself (S423).
pub fn without_commands(words: &str) -> String {
    let mut kept = String::with_capacity(words.len());
    let mut rest = words;
    while let Some((before, named)) = rest.split_once(" (`harness ") {
        kept.push_str(before);
        match named.split_once(')') {
            Some((_, after)) => rest = after,
            None => return words.to_string(),
        }
    }
    kept + rest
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

    /// S423: a command named beside a control is left out, the words round it whole; anything else stays.
    #[test]
    fn the_window_is_told_no_commands() {
        for (said, shown) in [
            (
                "Set it in Settings, Models (`harness host key h1` does the same).",
                "Set it in Settings, Models.",
            ),
            (
                "Measure it (`harness a` and `harness b` do the same). Then ask (`harness c` does the same), again.",
                "Measure it. Then ask, again.",
            ),
            ("Nothing (to take) out.", "Nothing (to take) out."),
            ("Never closed (`harness a", "Never closed (`harness a"),
        ] {
            assert_eq!(without_commands(said), shown);
        }
    }
}
