//! Light spans (S449): where each step of a run spent its time, told apart so that a slow step can
//! be found without a benchmark. A span is five counts of milliseconds and, where one was taken, a
//! fallback's reason from a fixed list: it holds no word of a source, a question or a reply, no
//! address and no key. Kept in memory with the run's result; nothing reads one back into a run.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use cc_models::DecisionSpent;
use serde::{Deserialize, Serialize};

/// Why a step went another way than the one set up for it, in words fixed in code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fallback {
    /// Code and the decision model could not choose, so the chat model planned.
    HandedUp,
    /// The decision model did not answer the step.
    DecisionFailed,
    /// The fallback decision model answered, the decision model's own not answering.
    FallbackModel,
}

impl Fallback {
    pub fn words(self) -> &'static str {
        match self {
            Fallback::HandedUp => "the choice was handed up to the chat model",
            Fallback::DecisionFailed => "the decision model did not answer",
            Fallback::FallbackModel => "the fallback decision model answered",
        }
    }
}

/// Where one step of a run spent its time, from where it started to where the next one did: a
/// step says it starts before it asks anything, so every call falls in its own step's span.
/// The times of calls made at once are summed, so the parts can come to more than the whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepSpan {
    /// The step's number in the run; none for the reading before its first step and for the
    /// checks after its last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    /// What the step did: `reading`, a step's operation, or `checking`.
    pub what: String,
    /// From the step's start to the next one's.
    pub wall_ms: u64,
    /// Waiting for a place on the decision model's host.
    pub queue_ms: u64,
    /// In the models: the decision model's host answering, and the chat model's calls, those of
    /// the check of an answer's facts among them.
    pub model_ms: u64,
    /// Looking things up: search, and each look-up that changes nothing, from its start to its
    /// end. So what a look-up asks the decision model (the order of what search found) and what it
    /// reads from the database are in this count and in theirs too.
    pub retrieval_ms: u64,
    /// In the project's own database file.
    pub database_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Fallback>,
}

impl StepSpan {
    /// The span in a line, as `harness ask --trace` prints it.
    pub fn words(&self) -> String {
        let step = match self.step {
            Some(n) => format!("step {n} · {}", self.what),
            None => self.what.clone(),
        };
        let mut s = format!(
            "{step} · {} ms: {} ms waiting for the decision host, {} ms in the models, {} ms looking up, {} ms in the database",
            self.wall_ms, self.queue_ms, self.model_ms, self.retrieval_ms, self.database_ms
        );
        if let Some(f) = self.fallback {
            s.push_str("; ");
            s.push_str(f.words());
        }
        s
    }
}

/// What one call of the chat model was sent (S458): what it was for and how much it was given to
/// read. Counts only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSent {
    /// What the call was for: `plan`, `write`, `repair`, `check` and the like.
    pub what: String,
    /// The characters of its system prompt, its prompt and its schema together.
    pub chars: usize,
    /// Its prompt's tokens by the host's own count; none where the host gave no count, never a
    /// zero standing for one.
    pub tokens: Option<u32>,
}

impl ChatSent {
    /// Whether the call wrote the answer: its writing, or its one repair.
    pub fn wrote(&self) -> bool {
        self.what == "write" || self.what == "repair"
    }
}

/// Where the counts stood when the open span started.
struct Mark {
    at: Instant,
    database: Duration,
    queued: u64,
    answered: u64,
}

/// The span being timed.
struct Open {
    step: Option<u32>,
    what: String,
    fallback: Option<Fallback>,
}

#[derive(Default)]
struct Kept {
    mark: Option<Mark>,
    open: Option<Open>,
    /// Since the mark: the chat model's calls, and look-ups, in milliseconds.
    chat: u64,
    looked_up: u64,
    spans: Vec<StepSpan>,
    /// Every call of the chat model that answered, in the order they did.
    sent: Vec<ChatSent>,
}

/// A run's spans as they are made. Nothing is kept until [`Spans::start`].
#[derive(Default)]
pub(crate) struct Spans(Mutex<Kept>);

/// What adds the time it lived to the open span when it is dropped: held across one call.
pub(crate) struct Timed<'s> {
    spans: &'s Spans,
    began: Instant,
    chat: bool,
}

impl Drop for Timed<'_> {
    fn drop(&mut self) {
        let took = millis(self.began.elapsed());
        let mut kept = self.spans.kept();
        match self.chat {
            true => kept.chat = kept.chat.saturating_add(took),
            false => kept.looked_up = kept.looked_up.saturating_add(took),
        }
    }
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

impl Kept {
    /// Ends the open span here, everything since it started its own, and starts `next`.
    fn turn(&mut self, next: Option<Open>, database: Duration, decisions: &DecisionSpent) {
        let Some(mark) = self.mark.take() else {
            return;
        };
        let now = Mark {
            at: Instant::now(),
            database,
            queued: decisions.queued_ms(),
            answered: decisions.answered_ms(),
        };
        if let Some(open) = self.open.take() {
            self.spans.push(StepSpan {
                step: open.step,
                what: open.what,
                wall_ms: millis(now.at.duration_since(mark.at)),
                queue_ms: now.queued.saturating_sub(mark.queued),
                model_ms: now
                    .answered
                    .saturating_sub(mark.answered)
                    .saturating_add(self.chat),
                retrieval_ms: self.looked_up,
                database_ms: millis(now.database.saturating_sub(mark.database)),
                fallback: open.fallback,
            });
        }
        self.chat = 0;
        self.looked_up = 0;
        self.open = next;
        self.mark = self.open.is_some().then_some(now);
    }
}

impl Spans {
    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Starts the first span from now, the reading before a run's first step, with the counts as
    /// they stand.
    pub(crate) fn start(&self, database: Duration, decisions: &DecisionSpent) {
        let mut kept = self.kept();
        kept.mark = Some(Mark {
            at: Instant::now(),
            database,
            queued: decisions.queued_ms(),
            answered: decisions.answered_ms(),
        });
        kept.open = Some(Open {
            step: None,
            what: "reading".to_string(),
            fallback: None,
        });
    }

    /// A step starts here, and the span before it ends. A step that says twice that it starts
    /// keeps its one span.
    pub(crate) fn step(
        &self,
        step: u32,
        what: &str,
        database: Duration,
        decisions: &DecisionSpent,
    ) {
        let mut kept = self.kept();
        if kept.open.as_ref().is_some_and(|o| o.step == Some(step)) {
            return;
        }
        let next = Open {
            step: Some(step),
            what: what.to_string(),
            fallback: None,
        };
        kept.turn(Some(next), database, decisions);
    }

    /// The run's last step ends here, and the checks after it start.
    pub(crate) fn checking(&self, database: Duration, decisions: &DecisionSpent) {
        let next = Open {
            step: None,
            what: "checking".to_string(),
            fallback: None,
        };
        self.kept().turn(Some(next), database, decisions);
    }

    /// Step `step` went another way than the one set up for it. The first reason a step gives is
    /// the one kept.
    pub(crate) fn fell_back(&self, step: u32, why: Fallback) {
        let mut kept = self.kept();
        if let Some(open) = kept.open.as_mut().filter(|o| o.step == Some(step)) {
            open.fallback.get_or_insert(why);
        } else if let Some(span) = kept.spans.iter_mut().rev().find(|s| s.step == Some(step)) {
            span.fallback.get_or_insert(why);
        }
    }

    /// Times one call of the chat model, until what it returns is dropped.
    pub(crate) fn chat(&self) -> Timed<'_> {
        Timed {
            spans: self,
            began: Instant::now(),
            chat: true,
        }
    }

    /// Keeps what one call of the chat model was sent, once it has answered.
    pub(crate) fn sent(&self, what: &str, chars: usize, usage: &cc_models::Usage) {
        self.kept().sent.push(ChatSent {
            what: what.to_string(),
            chars,
            // A prompt is never no tokens: a host that says 0 gave no count.
            tokens: (usage.tokens_in > 0).then_some(usage.tokens_in),
        });
    }

    /// What every call of the chat model was sent, so far.
    pub(crate) fn all_sent(&self) -> Vec<ChatSent> {
        self.kept().sent.clone()
    }

    /// Times one look-up, until what it returns is dropped.
    pub(crate) fn looking_up(&self) -> Timed<'_> {
        Timed {
            spans: self,
            began: Instant::now(),
            chat: false,
        }
    }

    /// Ends the open span and gives every span made.
    pub(crate) fn made(&self, database: Duration, decisions: &DecisionSpent) -> Vec<StepSpan> {
        let mut kept = self.kept();
        kept.turn(None, database, decisions);
        kept.spans.clone()
    }
}
