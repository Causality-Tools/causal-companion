//! A run: the state machine that asks effects and is fed their results, and its replayable log.
//!
//! The machine, in the order its operations apply: the budget; model steps that either call read tools
//! (rounds capped, calls per round capped, bad calls answered with a correction) or deliver; the
//! verifier; one repair round naming each dropped claim; and the outcome, where a claim still not
//! backed becomes a caveat. Orient, route, plan and reading in parts come next, behind the same
//! `start`, `next` and `feed`.

use serde::{Deserialize, Serialize};

use cc_catalogue::Catalogued;

use crate::delivery::{Delivery, Dropped, Verification, drop_unsupported, verify};
use crate::effect::{
    Effect, EffectId, EffectResult, Failure, Frame, Meter, Operation, Role, StepRecord, ToolOutput,
};
use crate::error::CoreError;
use crate::handle::{HandleBook, HandleKind};
use crate::ledger::Ledger;
use crate::turn::{
    AskedCall, Reply, ToolOffer, check_call, delivery_step, parse_reply, turn_schema,
};

const ANSWER_SYSTEM: &str = include_str!("../prompts/answer.md");
const DRAFT_SYSTEM: &str = include_str!("../prompts/draft.md");
const REPAIR: &str = include_str!("../prompts/repair.md");

/// How many replies running may fail their schema before the run fails: one retry.
const REPLY_ATTEMPTS: u8 = 2;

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
    /// The run's closed tool set. Empty: the run delivers from its material alone.
    #[serde(default)]
    pub tools: Vec<ToolOffer>,
    #[serde(default)]
    pub limits: Limits,
}

impl RunInput {
    /// A task with the default budget and limits, no material and no tools.
    pub fn new(kind: TaskKind, text: &str) -> Self {
        RunInput {
            task: Task {
                kind,
                text: text.to_string(),
            },
            budget: Budget::default(),
            material: Vec::new(),
            tools: Vec::new(),
            limits: Limits::default(),
        }
    }
}

/// The loop's own caps, part of the pinned core: how many rounds of tool calls, how many calls in one
/// round, and how many rounds the repair may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub tool_rounds: u32,
    pub calls_per_round: u32,
    pub repair_rounds: u32,
}

impl Default for Limits {
    /// Starting values (an assumption, to be measured): 6 rounds of at most 4 calls, 1 repair round.
    fn default() -> Self {
        Limits {
            tool_rounds: 6,
            calls_per_round: 4,
            repair_rounds: 1,
        }
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// The delivery, holding only claims that stand; each claim the verifier dropped is listed in
    /// `dropped` and became a caveat. `cut_short` names the ceiling that stopped the repair round, if
    /// one did: the delivery is then the first one, as checked.
    Delivered {
        delivery: Delivery,
        verification: Verification,
        dropped: Vec<Dropped>,
        cut_short: Option<Ceiling>,
    },
    /// A ceiling was reached before any delivery; none is written.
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

fn ceiling_words(c: Ceiling) -> &'static str {
    match c {
        Ceiling::Calls => "model calls",
        Ceiling::Tokens => "tokens",
        Ceiling::Minutes => "time",
    }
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
            Outcome::Delivered {
                dropped, cut_short, ..
            } => {
                let left_out = match dropped.len() {
                    0 => String::new(),
                    1 => " One claim was left out because nothing read backs it; it is listed as a caveat.".to_string(),
                    n => format!(" {n} claims were left out because nothing read backs them; they are listed as caveats."),
                };
                match cut_short {
                    Some(c) => format!(
                        "Done, but the run used all its {} before it could repair its answer.{left_out}",
                        ceiling_words(*c)
                    ),
                    None if dropped.is_empty() => {
                        "Done. Every claim is backed by what was read.".to_string()
                    }
                    None => format!("Done.{left_out}"),
                }
            }
            Outcome::OverBudget { ceiling, .. } => format!(
                "Stopped: the run used all its {} before it had an answer. Go on with a bigger budget to finish.",
                ceiling_words(*ceiling)
            ),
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
struct Repair {
    first: Delivery,
    verification: Verification,
    brief: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Phase {
    /// The next model step: tool calls or the delivery.
    Think,
    AwaitingModel {
        model: EffectId,
        pending: Vec<Effect>,
    },
    /// Checked calls, ready to go out as tool effects.
    CallTools {
        calls: Vec<AskedCall>,
    },
    AwaitingTools {
        calls: Vec<(EffectId, AskedCall)>,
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
    corrections: Vec<String>,
    spent: Meter,
    effects: u32,
    step: u32,
    model_step: u32,
    rounds: u32,
    unreadable: u8,
    repair: Option<Repair>,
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
            corrections: Vec::new(),
            spent: Meter::default(),
            effects: 0,
            step: 0,
            model_step: 0,
            rounds: 0,
            unreadable: 0,
            repair: None,
            phase: Phase::Think,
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
        match std::mem::replace(&mut self.phase, Phase::Think) {
            Phase::Finished { outcome } => self.finish(outcome),
            Phase::Closing { outcome } => self.finish(outcome),
            phase @ (Phase::AwaitingModel { .. } | Phase::AwaitingTools { .. }) => {
                let pending = match &phase {
                    Phase::AwaitingModel { pending, .. } | Phase::AwaitingTools { pending, .. } => {
                        pending.clone()
                    }
                    _ => Vec::new(),
                };
                self.phase = phase;
                Next::Effects(pending)
            }
            Phase::Think => match self.input.budget.reached(&self.spent) {
                Some(c) => self.over_budget(c),
                None => Next::Effects(self.model_step()),
            },
            Phase::CallTools { calls } => match self.input.budget.reached(&self.spent) {
                Some(c) => self.over_budget(c),
                None => Next::Effects(self.tool_round(calls)),
            },
            Phase::Checked {
                delivery,
                verification,
            } => Next::Effects(self.after_check(delivery, verification)),
        }
    }

    fn finish(&mut self, outcome: Outcome) -> Next {
        self.phase = Phase::Finished {
            outcome: outcome.clone(),
        };
        Next::Done(outcome)
    }

    /// Operation 1, budget: before the first delivery a ceiling ends the run with none; during the
    /// repair it returns the first delivery as checked, saying so.
    fn over_budget(&mut self, ceiling: Ceiling) -> Next {
        let outcome = match self.repair.take() {
            Some(r) => self.delivered(r.first, &r.verification, Some(ceiling)),
            None => Outcome::OverBudget {
                ceiling,
                spent: self.spent,
            },
        };
        self.finish(outcome)
    }

    /// The outcome for a checked delivery: claims that stand stay, the rest become caveats.
    fn delivered(
        &self,
        delivery: Delivery,
        verification: &Verification,
        cut_short: Option<Ceiling>,
    ) -> Outcome {
        let (mut kept, dropped) = drop_unsupported(&delivery, verification);
        if let Some(c) = cut_short {
            kept.caveats_mut().push(format!(
                "The run used all its {} before it could repair this answer, so it is the first answer, as checked.",
                ceiling_words(c)
            ));
        }
        let verification = verify(&kept, &self.ledger);
        Outcome::Delivered {
            delivery: kept,
            verification,
            dropped,
            cut_short,
        }
    }

    fn allowed_rounds(&self) -> u32 {
        match self.repair {
            Some(_) => self.input.limits.repair_rounds,
            None => self.input.limits.tool_rounds,
        }
    }

    fn may_call(&self) -> bool {
        !self.input.tools.is_empty() && self.rounds < self.allowed_rounds()
    }

    fn model_step(&mut self) -> Vec<Effect> {
        self.step += 1;
        self.model_step = self.step;
        self.effects += 1;
        let id = EffectId(self.effects);
        let may_call = self.may_call();
        let (operation, words, reason) = match (&self.repair, may_call) {
            (Some(_), _) => (
                Operation::Investigate,
                "Repairing the claims nothing backed",
                "the verifier left claims unsupported",
            ),
            (None, true) => (
                Operation::Investigate,
                Operation::Investigate.words(),
                if self.rounds == 0 {
                    "the task needs material read first"
                } else {
                    "the tools' results may leave gaps"
                },
            ),
            (None, false) => (
                Operation::Deliver,
                Operation::Deliver.words(),
                "what the task rests on has been read",
            ),
        };
        let system = match self.input.task.kind {
            TaskKind::Draft => DRAFT_SYSTEM,
            TaskKind::Answer | TaskKind::Research | TaskKind::General => ANSWER_SYSTEM,
        };
        let prompt = self.render_prompt(may_call);
        self.corrections.clear();
        let effects = vec![
            Effect::Emit(Frame::StepStarted {
                step: self.step,
                operation,
                role: Some(Role::Planner),
                words: words.to_string(),
            }),
            Effect::Record(StepRecord::new(
                self.step,
                operation,
                Some(Role::Planner),
                reason,
            )),
            Effect::Model {
                id,
                role: Role::Planner,
                system: system.to_string(),
                prompt,
                schema: Some(turn_schema(
                    self.input.task.kind,
                    &self.input.tools,
                    may_call,
                )),
            },
        ];
        self.phase = Phase::AwaitingModel {
            model: id,
            pending: effects.clone(),
        };
        effects
    }

    fn tool_round(&mut self, calls: Vec<AskedCall>) -> Vec<Effect> {
        self.step += 1;
        let names: Vec<&str> = calls.iter().map(|c| c.name.as_str()).collect();
        let mut effects = vec![Effect::Emit(Frame::StepStarted {
            step: self.step,
            operation: Operation::Read,
            role: None,
            words: format!("Using {}", names.join(", ")),
        })];
        let mut asked = Vec::new();
        for call in calls {
            self.effects += 1;
            let id = EffectId(self.effects);
            let mut record = StepRecord::new(self.step, Operation::Read, None, &call.why);
            record.after = Some(self.model_step);
            effects.push(Effect::Record(record));
            effects.push(Effect::Tool {
                id,
                name: call.name.clone(),
                args: call.args.clone(),
            });
            asked.push((id, call));
        }
        self.phase = Phase::AwaitingTools {
            calls: asked,
            pending: effects.clone(),
        };
        effects
    }

    fn after_check(&mut self, delivery: Delivery, verification: Verification) -> Vec<Effect> {
        self.step += 1;
        let mut record = StepRecord::new(
            self.step,
            Operation::Verify,
            None,
            "every claim checked against what the run was shown",
        );
        record.after = Some(self.model_step);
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
        self.phase = if verification.verified || self.repair.is_some() {
            let outcome = self.delivered(delivery, &verification, None);
            self.repair = None;
            Phase::Closing { outcome }
        } else {
            let brief = repair_brief(&delivery, &verification);
            self.repair = Some(Repair {
                first: delivery,
                verification,
                brief,
            });
            self.rounds = 0;
            self.unreadable = 0;
            Phase::Think
        };
        effects
    }

    /// Feeds the results of the effects last asked. Emit and record effects need no result.
    pub fn feed(&mut self, results: Vec<EffectResult>) {
        for r in &results {
            self.spent.add(r.meter());
        }
        match std::mem::replace(&mut self.phase, Phase::Think) {
            Phase::AwaitingModel { model, .. } => {
                let reply = results.into_iter().find(|r| r.id() == model);
                self.phase = match reply {
                    Some(EffectResult::Model { reply, .. }) => self.read_reply(&reply.text),
                    Some(EffectResult::Failed { failure, .. }) => self.failed_step(failure),
                    Some(EffectResult::Tool { .. }) | None => {
                        failed(CoreError::MissingResult { effect: model.0 })
                    }
                };
            }
            Phase::AwaitingTools { calls, .. } => {
                for (id, call) in &calls {
                    let args = call.args.to_string();
                    match results.iter().find(|r| r.id() == *id) {
                        Some(EffectResult::Tool { output, .. }) => {
                            let text = render_output(&mut self.book, &mut self.ledger, output);
                            self.notes.push(format!("{}({args}):\n{text}", call.name));
                        }
                        Some(EffectResult::Failed { failure, .. }) => {
                            self.notes
                                .push(format!("{}({args}) failed: {}", call.name, failure.message));
                        }
                        Some(EffectResult::Model { .. }) | None => {
                            self.phase = failed(CoreError::MissingResult { effect: id.0 });
                            return;
                        }
                    }
                }
                self.phase = Phase::Think;
            }
            other => self.phase = other,
        }
    }

    /// A model step failed: before a delivery the run fails; during the repair, the first delivery
    /// stands, as checked.
    fn failed_step(&mut self, failure: Failure) -> Phase {
        match self.repair.take() {
            Some(r) => Phase::Closing {
                outcome: self.delivered(r.first, &r.verification, None),
            },
            None => Phase::Finished {
                outcome: Outcome::Failed { failure },
            },
        }
    }

    fn read_reply(&mut self, text: &str) -> Phase {
        let may_call = self.may_call();
        match parse_reply(text, self.input.task.kind, may_call) {
            Ok(Reply::Deliver(delivery)) => {
                self.unreadable = 0;
                let verification = verify(&delivery, &self.ledger);
                Phase::Checked {
                    delivery,
                    verification,
                }
            }
            Ok(Reply::Calls(asked)) => {
                self.unreadable = 0;
                self.rounds += 1;
                let cap = usize::try_from(self.input.limits.calls_per_round).unwrap_or(usize::MAX);
                if asked.len() > cap {
                    self.corrections.push(format!(
                        "Only the first {cap} calls ran; ask for the others in the next step if you still need them."
                    ));
                }
                let mut calls = Vec::new();
                for call in asked.into_iter().take(cap) {
                    match check_call(&self.input.tools, &call) {
                        Ok(()) => calls.push(call),
                        Err(words) => self.corrections.push(words),
                    }
                }
                if calls.is_empty() {
                    Phase::Think
                } else {
                    Phase::CallTools { calls }
                }
            }
            Err(words) => {
                self.unreadable += 1;
                if self.unreadable >= REPLY_ATTEMPTS {
                    match self.repair.take() {
                        Some(r) => Phase::Closing {
                            outcome: self.delivered(r.first, &r.verification, None),
                        },
                        None => failed(CoreError::DeliveryUnreadable { words }),
                    }
                } else {
                    self.corrections.push(format!(
                        "Your last reply did not fit the form. The check said: {words}. Reply again with JSON that fits the schema."
                    ));
                    Phase::Think
                }
            }
        }
    }

    /// The prompt, rebuilt from state in a fixed order, from what changes least to what changes most:
    /// the tools, the task, the material, the tools' results, the repair, corrections, then what is
    /// left of the rounds and the budget, in words.
    fn render_prompt(&self, may_call: bool) -> String {
        let mut p = String::new();
        if may_call {
            p.push_str("Tools you may call:\n");
            for t in &self.input.tools {
                p.push_str(&format!(
                    "- {}: {} Arguments: {}\n",
                    t.name, t.description, t.schema
                ));
            }
            p.push('\n');
        }
        p.push_str(&format!("Task: {}\n", self.input.task.text));
        if !self.material.is_empty() {
            p.push_str("\nMaterial, each with its handle in square brackets:\n");
            for m in &self.material {
                p.push_str(m);
                p.push('\n');
            }
        }
        if !self.notes.is_empty() {
            p.push_str("\nWhat the tools showed:\n");
            for n in &self.notes {
                p.push_str(n);
                p.push('\n');
            }
        }
        if let Some(r) = &self.repair {
            p.push('\n');
            p.push_str(&r.brief);
        }
        if !self.corrections.is_empty() {
            p.push('\n');
            for c in &self.corrections {
                p.push_str(c);
                p.push('\n');
            }
        }
        p.push('\n');
        if may_call {
            let left = self.allowed_rounds().saturating_sub(self.rounds);
            p.push_str(&format!(
                "Tool rounds left: {left}, at most {} calls each.\n",
                self.input.limits.calls_per_round
            ));
        } else if !self.input.tools.is_empty() {
            p.push_str(&format!(
                "No more tool calls: write {} now from what you have.\n",
                delivery_step(self.input.task.kind)
            ));
        }
        p.push_str(&self.input.budget.left_in_words(&self.spent));
        p
    }
}

/// The repair round's brief: each claim the verifier dropped, what it cited and why, then the rules.
fn repair_brief(delivery: &Delivery, verification: &Verification) -> String {
    let mut b =
        String::from("Some claims in your last answer are not backed by what you were shown:\n");
    for (claim, check) in delivery.claims().iter().zip(&verification.claims) {
        if check.supported() {
            continue;
        }
        let cited: Vec<&str> = claim.cites.iter().map(|h| h.as_str()).collect();
        let why = check
            .problems
            .first()
            .map(|p| p.why.words())
            .unwrap_or("nothing read backs it");
        let cited = if cited.is_empty() {
            "nothing".to_string()
        } else {
            cited.join(", ")
        };
        b.push_str(&format!(
            "- Claim {}, \"{}\", cited {cited}: {why}.\n",
            check.claim + 1,
            claim.text.trim()
        ));
    }
    b.push_str(REPAIR);
    b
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
