//! A run: the state machine that asks effects and is fed their results, and its replayable log.
//!
//! This is the minimal machine: a delivery step (one model call with the delivery's schema, one retry
//! with the validator's words), the verifier, and the outcome. Orient, route, plan, read, investigate,
//! act and the repair round come next, behind the same `start`, `next` and `feed`.

use serde::{Deserialize, Serialize};

use cc_catalogue::Catalogued;

use crate::delivery::{Delivery, Verification, final_answer_schema, final_document_schema, verify};
use crate::effect::{
    Effect, EffectId, EffectResult, Failure, Frame, Meter, Operation, Role, StepRecord, ToolOutput,
};
use crate::error::CoreError;
use crate::handle::{HandleBook, HandleKind};
use crate::ledger::Ledger;

const ANSWER_SYSTEM: &str = include_str!("../prompts/answer.md");
const DRAFT_SYSTEM: &str = include_str!("../prompts/draft.md");

/// How many times a delivery may fail its schema before the run fails.
const DELIVERY_ATTEMPTS: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Answer,
    Research,
    Draft,
    General,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub kind: TaskKind,
    pub text: String,
}

/// The run's ceilings. They belong to the host, outside the harness tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    pub calls: u32,
    pub tokens: u64,
    pub millis: u64,
}

impl Default for Budget {
    /// Starting ceilings (an assumption, to be measured): 40 model calls, 400,000 tokens, 30 minutes.
    fn default() -> Self {
        Budget {
            calls: 40,
            tokens: 400_000,
            millis: 30 * 60 * 1000,
        }
    }
}

/// Which ceiling a run reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ceiling {
    Calls,
    Tokens,
    Minutes,
}

impl Budget {
    /// The first ceiling `spent` has reached, if any.
    pub fn reached(&self, spent: &Meter) -> Option<Ceiling> {
        if spent.calls >= self.calls {
            Some(Ceiling::Calls)
        } else if spent.tokens >= self.tokens {
            Some(Ceiling::Tokens)
        } else if spent.millis >= self.millis {
            Some(Ceiling::Minutes)
        } else {
            None
        }
    }

    /// What is left, in words, as every prompt states it.
    pub fn left_in_words(&self, spent: &Meter) -> String {
        let calls = self.calls.saturating_sub(spent.calls);
        let tokens = self.tokens.saturating_sub(spent.tokens);
        let minutes = self.millis.saturating_sub(spent.millis) / 60_000;
        format!("Budget left: {calls} model calls, {tokens} tokens and {minutes} minutes.")
    }
}

/// One piece of material the run is shown at the start, by its key. The core mints its handle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Material {
    pub kind: HandleKind,
    pub key: String,
    pub text: String,
}

/// Everything a run starts from. Nothing else reaches the core except fed results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunInput {
    pub task: Task,
    pub budget: Budget,
    pub material: Vec<Material>,
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    Delivered {
        delivery: Delivery,
        verification: Verification,
    },
    /// A ceiling was reached; no delivery is written.
    OverBudget {
        ceiling: Ceiling,
        spent: Meter,
    },
    /// Cancelled between effects; what was done is kept.
    Stopped {
        effects_done: u32,
    },
    Failed {
        failure: Failure,
    },
}

impl Outcome {
    pub fn ending(&self) -> crate::effect::Ending {
        use crate::effect::Ending;
        match self {
            Outcome::Delivered { .. } => Ending::Delivered,
            Outcome::OverBudget { .. } => Ending::OverBudget,
            Outcome::Stopped { .. } => Ending::Stopped,
            Outcome::Failed { .. } => Ending::Failed,
        }
    }

    /// The outcome in a sentence, for the step list's last line.
    pub fn words(&self) -> String {
        match self {
            Outcome::Delivered { verification, .. } if verification.verified => {
                "Done. Every claim is backed by what was read.".to_string()
            }
            Outcome::Delivered { verification, .. } => format!(
                "Done, but {} of {} claims are not backed by what was read.",
                verification.unsupported(),
                verification.claims.len()
            ),
            Outcome::OverBudget { ceiling, .. } => {
                let which = match ceiling {
                    Ceiling::Calls => "model calls",
                    Ceiling::Tokens => "tokens",
                    Ceiling::Minutes => "time",
                };
                format!(
                    "Stopped: the run used all its {which}. Go on with a bigger budget to finish."
                )
            }
            Outcome::Stopped { .. } => "Stopped, with what was done so far kept.".to_string(),
            Outcome::Failed { failure } => format!("{} {}", failure.message, failure.next_step),
        }
    }
}

/// What the core asks next.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Next {
    Effects(Vec<Effect>),
    Done(Outcome),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Phase {
    Deliver {
        attempt: u8,
        correction: Option<String>,
    },
    Awaiting {
        model: EffectId,
        attempt: u8,
        pending: Vec<Effect>,
    },
    Checked {
        delivery: Delivery,
        verification: Verification,
    },
    Closing {
        outcome: Outcome,
    },
    Finished {
        outcome: Outcome,
    },
}

/// One run of the core. No I/O: it reads only its input and the results fed to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    input: RunInput,
    book: HandleBook,
    ledger: Ledger,
    material: Vec<String>,
    notes: Vec<String>,
    spent: Meter,
    effects: u32,
    step: u32,
    phase: Phase,
}

impl Run {
    /// Starts a run: mints a handle for each piece of material and enters it in the ledger.
    pub fn start(input: RunInput) -> Run {
        let mut book = HandleBook::new();
        let mut ledger = Ledger::new();
        let material = input
            .material
            .iter()
            .map(|m| {
                let h = book.mint(m.kind, &m.key);
                ledger.show(h.clone());
                match m.kind {
                    HandleKind::Page => format!("[{h}] (orientation) {}", m.text),
                    _ => format!("[{h}] {}", m.text),
                }
            })
            .collect();
        Run {
            input,
            book,
            ledger,
            material,
            notes: Vec::new(),
            spent: Meter::default(),
            effects: 0,
            step: 0,
            phase: Phase::Deliver {
                attempt: 1,
                correction: None,
            },
        }
    }

    /// The handle book: the host maps a handle in a tool's arguments back to its key through it.
    pub fn book(&self) -> &HandleBook {
        &self.book
    }

    /// Everything the run has been shown.
    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    /// What the run has spent so far, from the meters fed back.
    pub fn spent(&self) -> Meter {
        self.spent
    }

    pub fn input(&self) -> &RunInput {
        &self.input
    }

    /// The effects needed next, or the outcome. Asking again before feeding asks the same effects.
    #[allow(
        clippy::should_implement_trait,
        reason = "the contract's name: a run is not an iterator, it waits to be fed between steps"
    )]
    pub fn next(&mut self) -> Next {
        match &self.phase {
            Phase::Finished { outcome } => Next::Done(outcome.clone()),
            Phase::Closing { outcome } => {
                let outcome = outcome.clone();
                self.phase = Phase::Finished {
                    outcome: outcome.clone(),
                };
                Next::Done(outcome)
            }
            Phase::Awaiting { pending, .. } => Next::Effects(pending.clone()),
            Phase::Deliver {
                attempt,
                correction,
            } => {
                if let Some(ceiling) = self.input.budget.reached(&self.spent) {
                    let outcome = Outcome::OverBudget {
                        ceiling,
                        spent: self.spent,
                    };
                    self.phase = Phase::Finished {
                        outcome: outcome.clone(),
                    };
                    return Next::Done(outcome);
                }
                let (attempt, correction) = (*attempt, correction.clone());
                let effects = self.delivery_effects(attempt, correction.as_deref());
                let model = effects.iter().find_map(Effect::id).unwrap_or(EffectId(0));
                self.phase = Phase::Awaiting {
                    model,
                    attempt,
                    pending: effects.clone(),
                };
                Next::Effects(effects)
            }
            Phase::Checked {
                delivery,
                verification,
            } => {
                let (delivery, verification) = (delivery.clone(), verification.clone());
                self.step += 1;
                let mut record = StepRecord::new(
                    self.step,
                    Operation::Verify,
                    None,
                    "every claim checked against what the run was shown",
                );
                record.used = delivery
                    .claims()
                    .iter()
                    .zip(&verification.claims)
                    .filter(|(_, check)| check.supported())
                    .flat_map(|(claim, _)| claim.cites.iter().cloned())
                    .collect();
                let effects = vec![
                    Effect::Emit(Frame::StepStarted {
                        step: self.step,
                        operation: Operation::Verify,
                        role: None,
                        words: Operation::Verify.words().to_string(),
                    }),
                    Effect::Emit(Frame::Verified {
                        verified: verification.verified,
                        supported: count(verification.supported()),
                        unsupported: count(verification.unsupported()),
                    }),
                    Effect::Record(record),
                ];
                self.phase = Phase::Closing {
                    outcome: Outcome::Delivered {
                        delivery,
                        verification,
                    },
                };
                Next::Effects(effects)
            }
        }
    }

    /// Feeds the results of the effects last asked. Emit and record effects need no result.
    pub fn feed(&mut self, results: Vec<EffectResult>) {
        for r in &results {
            self.spent.add(r.meter());
            if let EffectResult::Tool { output, .. } = r {
                let text = render_output(&mut self.book, &mut self.ledger, output);
                self.notes.push(text);
            }
        }
        let Phase::Awaiting { model, attempt, .. } = &self.phase else {
            return;
        };
        let (model, attempt) = (*model, *attempt);
        let reply = results.into_iter().find(|r| r.id() == model);
        self.phase = match reply {
            Some(EffectResult::Model { reply, .. }) => match self.parse(&reply.text) {
                Ok(delivery) => {
                    let verification = verify(&delivery, &self.ledger);
                    Phase::Checked {
                        delivery,
                        verification,
                    }
                }
                Err(words) if attempt < DELIVERY_ATTEMPTS => Phase::Deliver {
                    attempt: attempt + 1,
                    correction: Some(words),
                },
                Err(words) => failed(CoreError::DeliveryUnreadable { words }),
            },
            Some(EffectResult::Failed { failure, .. }) => Phase::Finished {
                outcome: Outcome::Failed { failure },
            },
            Some(EffectResult::Tool { .. }) | None => {
                failed(CoreError::MissingResult { effect: model.0 })
            }
        };
    }

    fn parse(&self, text: &str) -> Result<Delivery, String> {
        match self.input.task.kind {
            TaskKind::Draft => Delivery::parse_document(text),
            TaskKind::Answer | TaskKind::Research | TaskKind::General => {
                Delivery::parse_answer(text)
            }
        }
    }

    fn delivery_effects(&mut self, attempt: u8, correction: Option<&str>) -> Vec<Effect> {
        self.step += 1;
        self.effects += 1;
        let id = EffectId(self.effects);
        let (system, schema) = match self.input.task.kind {
            TaskKind::Draft => (DRAFT_SYSTEM, final_document_schema()),
            TaskKind::Answer | TaskKind::Research | TaskKind::General => {
                (ANSWER_SYSTEM, final_answer_schema())
            }
        };
        let reason = if attempt > 1 {
            "the last delivery did not fit its form"
        } else {
            "the material fits one reading"
        };
        vec![
            Effect::Emit(Frame::StepStarted {
                step: self.step,
                operation: Operation::Deliver,
                role: Some(Role::Planner),
                words: Operation::Deliver.words().to_string(),
            }),
            Effect::Record(StepRecord::new(
                self.step,
                Operation::Deliver,
                Some(Role::Planner),
                reason,
            )),
            Effect::Model {
                id,
                role: Role::Planner,
                system: system.to_string(),
                prompt: self.render_prompt(correction),
                schema: Some(schema),
            },
        ]
    }

    /// The prompt, rebuilt from state in a fixed order: the task, the material, notes from tool
    /// outputs, any correction, then the budget in words.
    fn render_prompt(&self, correction: Option<&str>) -> String {
        let mut p = format!("Task: {}\n", self.input.task.text);
        if !self.material.is_empty() {
            p.push_str("\nMaterial, each with its handle in square brackets:\n");
            for m in &self.material {
                p.push_str(m);
                p.push('\n');
            }
        }
        if !self.notes.is_empty() {
            p.push_str("\nFrom the tools:\n");
            for n in &self.notes {
                p.push_str(n);
                p.push('\n');
            }
        }
        if let Some(words) = correction {
            p.push_str(&format!(
                "\nYour last reply did not fit the form. The check said: {words}\nReply again with JSON that fits the schema.\n"
            ));
        }
        p.push('\n');
        p.push_str(&self.input.budget.left_in_words(&self.spent));
        p
    }
}

fn failed(e: CoreError) -> Phase {
    Phase::Finished {
        outcome: Outcome::Failed {
            failure: e.entry().into(),
        },
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Renders a tool's output for a prompt: each `{n}` becomes the handle of `shown[n]`, minted in the
/// book, and every shown thing enters the ledger. `{{` and `}}` are literal braces; a `{n}` past the
/// end of `shown` is left as written.
pub fn render_output(book: &mut HandleBook, ledger: &mut Ledger, output: &ToolOutput) -> String {
    let handles: Vec<_> = output
        .shown
        .iter()
        .map(|s| {
            let h = book.mint(s.kind, &s.key);
            ledger.show(h.clone());
            h
        })
        .collect();
    let mut out = String::with_capacity(output.text.len());
    let mut chars = output.text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let mut digits = String::new();
                while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                    digits.push(*d);
                    chars.next();
                }
                let handle = digits.parse::<usize>().ok().and_then(|i| handles.get(i));
                match (handle, chars.peek()) {
                    (Some(h), Some('}')) => {
                        chars.next();
                        out.push_str(h.as_str());
                    }
                    _ => {
                        out.push('{');
                        out.push_str(&digits);
                    }
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// One turn of a run: the effects asked and the results fed back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub effects: Vec<Effect>,
    pub results: Vec<EffectResult>,
}

/// A run's log: its input, every turn and its outcome. Written as JSON and read back, it replays to
/// the identical outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunLog {
    pub input: RunInput,
    pub turns: Vec<Turn>,
    pub outcome: Option<Outcome>,
}

impl RunLog {
    pub fn new(input: RunInput) -> Self {
        RunLog {
            input,
            turns: Vec::new(),
            outcome: None,
        }
    }
}

/// Replays a logged run through a fresh core: every turn must ask exactly the logged effects, and the
/// run must end in the logged outcome.
pub fn replay(log: &RunLog) -> Result<Outcome, CoreError> {
    let mut run = Run::start(log.input.clone());
    for (i, turn) in log.turns.iter().enumerate() {
        match run.next() {
            Next::Effects(effects) if effects == turn.effects => run.feed(turn.results.clone()),
            _ => return Err(CoreError::ReplayMismatch { turn: i }),
        }
    }
    let end = log.turns.len();
    match (run.next(), &log.outcome) {
        (Next::Done(outcome), logged) if logged.as_ref().is_none_or(|o| *o == outcome) => {
            Ok(outcome)
        }
        // The host ends a run between effects when it is cancelled or out of time.
        (Next::Effects(_), Some(o @ (Outcome::Stopped { .. } | Outcome::OverBudget { .. }))) => {
            Ok(o.clone())
        }
        _ => Err(CoreError::ReplayMismatch { turn: end }),
    }
}
