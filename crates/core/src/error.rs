//! The core's failures, each with its catalogue entry.

use cc_catalogue::{Catalogued, Entry};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    /// The host fed a turn without the result the core was waiting for.
    #[error("the result of effect {effect} was not handed back")]
    MissingResult { effect: u32 },
    /// The model's delivery could not be read twice running.
    #[error("the delivery could not be read: {words}")]
    DeliveryUnreadable { words: String },
    /// A logged run asked different effects when replayed.
    #[error("the replay differs from the log at turn {turn}")]
    ReplayMismatch { turn: usize },
    /// The run's harness tree was refused whole (S030).
    #[error("the harness was refused: {words}")]
    HarnessRefused { words: String },
    /// A step needed the chat model and none is set up (S411).
    #[error("no chat model to {why}")]
    NoChatModel { why: String },
}

impl Catalogued for CoreError {
    fn entry(&self) -> Entry {
        match self {
            CoreError::MissingResult { .. } => Entry::new(
                "core/missing-result",
                "The run stopped because a step's result never came back.",
                "Ask again. If it keeps happening, report it with the run's log.",
            ),
            CoreError::DeliveryUnreadable { words } => Entry::new(
                "core/delivery-unreadable",
                format!(
                    "The model's final answer did not fit its form twice running, so the run stopped. The check said: {words}"
                ),
                "Ask again, or choose a stronger model for this role.",
            ),
            CoreError::ReplayMismatch { turn } => Entry::new(
                "core/replay-mismatch",
                format!("Replaying this run asked for different steps at turn {turn}."),
                "Something in the harness changed since the run was logged. Compare the two before trusting either.",
            ),
            CoreError::HarnessRefused { words } => Entry::new(
                "core/harness-refused",
                format!("The run did not start, because its harness was refused. {words}"),
                "Ask again on the harness this version ships; if it keeps happening, report it.",
            ),
            CoreError::NoChatModel { why } => Entry::new(
                "core/no-chat-model",
                format!(
                    "No chat model is set up to {why}, so the run ends here and invents nothing."
                ),
                "Add a host with a chat model. A question about something the map names is answered without one.",
            ),
        }
    }
}
