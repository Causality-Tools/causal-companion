//! Chats: turns with parents (S028, ADR 0038). Editing and resending a message makes a branch, a turn
//! whose parent is not the last one, and both lines stay. A turn's run is seeded with its line's
//! history: the handle book and ledger so far, so every handle shown earlier is still citable, and
//! the earlier turns' claims, or the structured summary that replaced them once the conversation grew
//! past its budget. The ledger is never summarised.
//!
//! Storage is the owning crate's; this is the data and its rules.

use serde::{Deserialize, Serialize};

use crate::delivery::Claim;
use crate::handle::{BookRow, Handle};
use crate::run::{Outcome, Run};

/// An earlier turn, as a later run is shown it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PastTurn {
    pub task: String,
    pub claims: Vec<Claim>,
    pub caveats: Vec<String>,
    /// The question asked before this one that it was read with, where it was a follow-up bound
    /// by code (S413): a follow-up to this turn is bound to both, so the subject is carried on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_to: Option<String>,
}

/// What a run in a chat starts from beyond its task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    /// Every handle minted earlier in this line, so `E12` keeps meaning one connection.
    pub book: Vec<BookRow>,
    /// The ledger so far: every handle this line was shown.
    pub shown: Vec<Handle>,
    /// The structured summary of the turns before `turns`, if the conversation was compacted.
    pub summary: Option<String>,
    /// The line's turns since the summary, oldest first.
    pub turns: Vec<PastTurn>,
}

impl History {
    pub fn is_empty(&self) -> bool {
        self.summary.is_none() && self.turns.is_empty()
    }
}

/// One turn of a chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatTurn {
    pub id: u32,
    pub parent: Option<u32>,
    pub turn: PastTurn,
    /// The run's handle book and ledger when it ended: cumulative along the line.
    pub book: Vec<BookRow>,
    pub shown: Vec<Handle>,
    /// When this turn's run compacted the conversation: the summary of the turns before it.
    pub summary: Option<String>,
}

/// A chat: its turns, in the order they were made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chat {
    pub turns: Vec<ChatTurn>,
}

impl Chat {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn turn(&self, id: u32) -> Option<&ChatTurn> {
        self.turns.iter().find(|t| t.id == id)
    }

    /// The line ending at `tip`, from the chat's first turn.
    pub fn line(&self, tip: u32) -> Vec<&ChatTurn> {
        let mut line = Vec::new();
        let mut at = self.turn(tip);
        while let Some(t) = at {
            if line.iter().any(|seen: &&ChatTurn| seen.id == t.id) {
                break;
            }
            line.push(t);
            at = t.parent.and_then(|p| self.turn(p));
        }
        line.reverse();
        line
    }

    /// The history a run after `tip` starts from; none for a chat's first turn.
    pub fn history(&self, tip: Option<u32>) -> History {
        let Some(tip) = tip else {
            return History::default();
        };
        let line = self.line(tip);
        let Some(last) = line.last() else {
            return History::default();
        };
        let from = line.iter().rposition(|t| t.summary.is_some());
        let summary = from.and_then(|i| line[i].summary.clone());
        History {
            book: last.book.clone(),
            shown: last.shown.clone(),
            summary,
            turns: line[from.unwrap_or(0)..]
                .iter()
                .map(|t| t.turn.clone())
                .collect(),
        }
    }

    /// Keeps a finished run as a turn after `parent` (none for the first turn). A parent that is not
    /// the latest turn of its line makes a branch. Returns the new turn's id.
    pub fn record(&mut self, parent: Option<u32>, run: &Run, outcome: &Outcome) -> u32 {
        let id = self.turns.iter().map(|t| t.id).max().map_or(1, |m| m + 1);
        let (claims, caveats) = match outcome {
            // A chat's reply, or what file work did, is carried into the next turns as its words, with
            // no source (S183).
            Outcome::Delivered {
                delivery: crate::Delivery::Result { done, caveats, .. },
                ..
            } => (
                vec![crate::Claim {
                    text: done.clone(),
                    cites: Vec::new(),
                }],
                caveats.clone(),
            ),
            Outcome::Delivered { delivery, .. } => (
                delivery.claims().into_iter().cloned().collect(),
                delivery.caveats().to_vec(),
            ),
            _ => (Vec::new(), Vec::new()),
        };
        self.turns.push(ChatTurn {
            id,
            parent,
            turn: PastTurn {
                task: run.input().task.text.clone(),
                claims,
                caveats,
                bound_to: match &run.input().follow_up {
                    crate::FollowUp::Bound { to } => Some(to.clone()),
                    _ => None,
                },
            },
            book: run.book().rows(),
            shown: run.ledger().handles().to_vec(),
            summary: run.summary().map(str::to_string),
        });
        id
    }
}
