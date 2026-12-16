//! What the core asks the host to do (effects), what the host hands back (effect results), the frames
//! the window's step list shows and the step records the work graph keeps.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::handle::{Handle, HandleKind};
use crate::run::SubRun;

/// Why the run calls a model (S398). This mirrors the run's part of `cc-models`' `ChatPurpose`, which
/// the core cannot depend on; the composition root maps one to the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelPurpose {
    /// The writer's brief, from everything found.
    Brief,
    /// Earlier turns summarised past the planner's room.
    CompactHistory,
    /// The plan, where the pick cannot act.
    Plan,
    /// One part of a reading too long for the writer.
    ReadPart,
    /// The writer looking further with tools.
    Investigate,
    /// The answer written.
    Write,
    /// A short answer, written at once from what System One judged enough: with no thinking (S434).
    WriteShort,
    /// The answer repaired where the verifier left claims unsupported.
    Repair,
}

/// The model roles. This mirrors `cc-models`' `Role`, which the core cannot depend on; the composition
/// root maps one to the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Planner,
    PartReader,
    Extractor,
    Summariser,
    Checker,
    /// Writes a draft, an edit or a transformation's text (S189): the plan stays the planner's.
    Drafter,
}

/// The operations of a run, in the order they apply (How-It-Works.md, "A run, operation by operation").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Budget,
    Orient,
    Route,
    Plan,
    Read,
    Investigate,
    Act,
    Deliver,
    Verify,
    Record,
}

impl Operation {
    /// The step's name as the step list shows it.
    pub fn words(self) -> &'static str {
        match self {
            Operation::Budget => "Checking the budget",
            Operation::Orient => "Finding its bearings",
            Operation::Route => "Choosing how to work",
            Operation::Plan => "Planning",
            Operation::Read => "Reading",
            Operation::Investigate => "Looking into it",
            Operation::Act => "Acting",
            Operation::Deliver => "Writing the answer",
            Operation::Verify => "Checking every source",
            Operation::Record => "Recording the steps",
        }
    }
}

/// When a tool asks before it runs (ADR 0033). This mirrors `cc-approvals`' `ApprovalClass`, which the
/// core cannot depend on; the host maps one to the other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolClass {
    /// Internal reads: never ask.
    #[default]
    A,
    /// Outbound or with side effects: ask on every call.
    B,
    /// Destructive or irreversible: always ask, in the native dialog.
    C,
}

impl ToolClass {
    pub fn asks(self) -> bool {
        self != ToolClass::A
    }
}

/// A System One question (Models-and-Hosts.md, The interface).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Question {
    /// Pick one option; `criteria` maps each option's key to what it means.
    Choice {
        instructions: String,
        criteria: BTreeMap<String, String>,
    },
}

/// A System One answer. Probabilities and confidence are in thousandths, so a decision is exact and
/// replays byte for byte; confidence is `1 - H(p) / ln N`, how peaked the answer is, not how often it
/// is right.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    Choice {
        choice: String,
        probabilities: BTreeMap<String, u16>,
        confidence: u16,
        /// Who gave it (S389): the model and its host, the fallback named as such, or a mock or a
        /// replay; empty where the host did not say.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        by: String,
    },
    /// The state was longer than the model reads: nothing was cut, and the use takes its slower path.
    TooLong,
    /// No decision model is present.
    Absent,
    /// A decision model is set up only on hosts not trusted with material at the project's level
    /// (S389), its name in words: the step takes its slower way and says why.
    Untrusted { level: String },
    /// The decision model failed, in its words.
    Failed { words: String },
}

/// A probability or confidence from 0 to 1 as thousandths, clamped.
pub fn permille(p: f64) -> u16 {
    if p.is_nan() {
        return 0;
    }
    let t = (p.clamp(0.0, 1.0) * 1000.0).round();
    if t >= 1000.0 { 1000 } else { t as u16 }
}

impl Decision {
    /// A choice from a decision model's answer, its probabilities and confidence taken to thousandths.
    pub fn choice<'a>(
        choice: &str,
        probabilities: impl IntoIterator<Item = (&'a String, &'a f64)>,
        confidence: f64,
    ) -> Decision {
        Decision::Choice {
            choice: choice.to_string(),
            probabilities: probabilities
                .into_iter()
                .map(|(k, p)| (k.clone(), permille(*p)))
                .collect(),
            confidence: permille(confidence),
            by: String::new(),
        }
    }

    /// The same decision, said to be given by `who` (S389) where it is a choice.
    pub fn by(mut self, who: &str) -> Decision {
        if let Decision::Choice { by, .. } = &mut self {
            *by = who.to_string();
        }
        self
    }

    /// The decision in a line of plain words, for the work graph and the step list.
    pub fn words(&self) -> String {
        match self {
            Decision::Choice {
                choice,
                probabilities,
                confidence,
                by,
            } => {
                let probs: Vec<String> = probabilities
                    .iter()
                    .map(|(k, p)| format!("{k} {}", thousandths(*p)))
                    .collect();
                let by = match by.is_empty() {
                    true => String::new(),
                    false => format!(", by {by}"),
                };
                format!(
                    "chose {choice} with confidence {} ({}){by}",
                    thousandths(*confidence),
                    probs.join(", ")
                )
            }
            Decision::TooLong => "the task was too long for the decision model".to_string(),
            Decision::Absent => "no decision model is present".to_string(),
            Decision::Untrusted { level } => {
                format!("no decision model is on a host trusted with {level} material")
            }
            Decision::Failed { words } => format!("the decision model failed: {words}"),
        }
    }
}

pub(crate) fn thousandths(p: u16) -> String {
    format!("{}.{:03}", p / 1000, p % 1000)
}

/// Names one model or tool effect within a run, so its result can be fed back to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EffectId(pub u32);

/// What the core asks the host to do. Effects returned together are independent of one another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum Effect {
    /// A model call: a role, a system prompt, the rendered prompt and, for a typed step, its schema.
    /// A call of a sub-run carries the sub-run and its share of the budget, which the host keeps it to
    /// (S032); the share is not part of the request a model is sent.
    Model {
        id: EffectId,
        role: Role,
        /// Why the model is called, for the trace (S398).
        purpose: ModelPurpose,
        system: String,
        prompt: String,
        schema: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sub_run: Option<SubRun>,
    },
    /// A tool call from the run's closed set, with typed arguments that use handles, never keys.
    /// `approval` names the ask that allowed it, for a tool whose class asks.
    Tool {
        id: EffectId,
        name: String,
        args: Value,
        approval: Option<EffectId>,
    },
    /// A System One question about `state`, answered in the app in milliseconds.
    Decide {
        id: EffectId,
        state: String,
        question: Question,
    },
    /// Asks the person before a tool whose class asks: an approval card, or for class C the native
    /// dialog. The run waits for the answer.
    Ask {
        id: EffectId,
        tool: String,
        args: Value,
        class: ToolClass,
        words: String,
    },
    /// A frame for the window's step list.
    Emit(Frame),
    /// A work-graph step to keep.
    Record(StepRecord),
}

impl Effect {
    /// The id a result must carry, for the effects that have one.
    pub fn id(&self) -> Option<EffectId> {
        match self {
            Effect::Model { id, .. }
            | Effect::Tool { id, .. }
            | Effect::Ask { id, .. }
            | Effect::Decide { id, .. } => Some(*id),
            Effect::Emit(_) | Effect::Record(_) => None,
        }
    }
}

/// What one effect cost, measured by the host.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meter {
    pub calls: u32,
    pub tokens: u64,
    pub millis: u64,
    /// Of `calls`, those answered from the response cache: no model ran, and `tokens` are what the
    /// call spent when it was made (S153).
    #[serde(default)]
    pub cached: u32,
    /// Of `tokens`, those of the calls answered from the response cache (S092).
    #[serde(default)]
    pub cached_tokens: u64,
}

impl Meter {
    pub fn add(&mut self, other: Meter) {
        self.calls = self.calls.saturating_add(other.calls);
        self.tokens = self.tokens.saturating_add(other.tokens);
        self.millis = self.millis.saturating_add(other.millis);
        self.cached = self.cached.saturating_add(other.cached);
        self.cached_tokens = self.cached_tokens.saturating_add(other.cached_tokens);
    }
}

/// A model's reply: its full text and what it cost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelReply {
    pub text: String,
    pub meter: Meter,
    /// Why the call ran on another host than its role's route, in the person's words: that host stopped
    /// answering (S014). The host sends it to the step as [`Frame::Moved`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved: Option<String>,
}

/// One thing a tool output showed, by its key. The core mints its handle and adds it to the ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    pub kind: HandleKind,
    pub key: String,
}

/// A tool's output, compact and paged (20 lines a page). Where the text should name a shown thing it
/// writes `{n}`, the place of that thing in `shown`; `{{` and `}}` are literal braces. The core
/// replaces each `{n}` with the thing's handle, so a raw key never reaches a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOutput {
    pub text: String,
    pub shown: Vec<Shown>,
    pub meter: Meter,
}

/// A failure in the words the person sees: a catalogue entry made owned so it can be logged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub problem: String,
    pub message: String,
    pub next_step: String,
}

impl From<cc_catalogue::Entry> for Failure {
    fn from(e: cc_catalogue::Entry) -> Self {
        Failure {
            problem: e.problem.to_string(),
            message: e.message,
            next_step: e.next_step,
        }
    }
}

/// What the host hands back for a model or tool effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum EffectResult {
    Model {
        id: EffectId,
        reply: ModelReply,
    },
    Tool {
        id: EffectId,
        output: ToolOutput,
    },
    /// The effect failed: the failure in its catalogue words.
    Failed {
        id: EffectId,
        failure: Failure,
    },
    /// The person's answer to an ask.
    Asked {
        id: EffectId,
        answer: Answer,
    },
    /// A decision model's answer.
    Decided {
        id: EffectId,
        decision: Decision,
    },
}

/// The answer to an ask. The signed approval itself stays with the host, which hands it to the tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum Answer {
    Allowed,
    Refused {
        words: String,
    },
    /// Nobody can answer: an unattended run, such as the headless command.
    Unattended,
    /// An unattended run's signed allowlist allowed it (S069).
    Listed,
    /// The call needed no ask, with why (S190): a change to a file the agent itself made, or one on the
    /// list of changes the person allowed for the task.
    NoAskNeeded {
        words: String,
    },
    /// An unattended run's allowlist does not cover it: the run pauses for the person, with why (S069).
    Paused {
        words: String,
    },
    /// An unattended run's allowlist blocks it, with why: it does not run, and the model is told (S069).
    Blocked {
        words: String,
    },
}

impl EffectResult {
    pub fn id(&self) -> EffectId {
        match self {
            EffectResult::Model { id, .. }
            | EffectResult::Tool { id, .. }
            | EffectResult::Failed { id, .. }
            | EffectResult::Asked { id, .. }
            | EffectResult::Decided { id, .. } => *id,
        }
    }

    /// What the effect cost; a failure costs a call and nothing else the core can see.
    pub fn meter(&self) -> Meter {
        match self {
            EffectResult::Model { reply, .. } => reply.meter,
            EffectResult::Tool { output, .. } => output.meter,
            EffectResult::Failed { .. }
            | EffectResult::Asked { .. }
            | EffectResult::Decided { .. } => Meter::default(),
        }
    }
}

/// How a run ended, in one word, for frames and summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    Delivered,
    OverBudget,
    Stopped,
    Failed,
    NeedsApproval,
}

/// One frame of a turn for the window's step list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum Frame {
    StepStarted {
        step: u32,
        operation: Operation,
        role: Option<Role>,
        words: String,
    },
    /// Model tokens as they stream; sent by the host, never asked by the core.
    Token { effect: EffectId, text: String },
    /// What a model thinks before it answers, as it streams; sent by the host, never asked by the
    /// core, and never part of the reply.
    Thinking { effect: EffectId, text: String },
    ToolCalled {
        effect: EffectId,
        name: String,
        summary: String,
    },
    /// A lookup that failed (S238, S251): the call, by its effect, and why in the person's words, with
    /// no tool name, argument name or advice meant for a model. The step list shows the call as one
    /// that could not be made, never also as done.
    ToolFailed {
        effect: EffectId,
        name: String,
        summary: String,
        why: String,
    },
    ApprovalNeeded {
        effect: EffectId,
        tool: String,
        class: ToolClass,
        words: String,
    },
    /// An ask the person was not put after all, as its row says it (S190, S353): no question was
    /// needed, the change being to a file they named in the task, on the list they allowed or to a file
    /// the Companion itself made; or it was not asked, and why. Sent by the host, so the step list shows
    /// no question where none was asked.
    NotAsked { effect: EffectId, words: String },
    Verified {
        verified: bool,
        supported: u32,
        unsupported: u32,
    },
    /// A model call's reply came from the response cache: no model ran (S153). Sent by the host.
    FromCache { effect: EffectId },
    /// A model call ran on another host than its role's route, because that host stopped answering, in
    /// the person's words (S014). Sent by the host.
    Moved { effect: EffectId, words: String },
    /// A word on the step in progress, in the person's words: what was set aside to fit the model's
    /// context (S122), or that what a tool returned was flagged as addressing an AI (S081).
    Noted { words: String },
    /// A tool call changed a file (S070): the change, for the step to show as a diff that can be
    /// undone. Sent by the host, never asked by the core.
    Changed {
        effect: EffectId,
        change: FileChange,
    },
    /// The run's last frame; sent by the host with the outcome.
    Ended { ending: Ending, words: String },
}

/// A change a tool made to one file, as the host keeps it (S070): what the step list shows, and what
/// undoing it is asked by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    /// The change, as the host kept it: what undoing it names.
    pub id: i64,
    /// The file, by its path in the project's folder.
    pub path: String,
    /// The file's SHA-256 before the change; none when the change created it.
    pub before: Option<String>,
    /// The file's SHA-256 after the change; none when the change deleted it.
    pub after: Option<String>,
    /// The change as a unified line diff.
    pub diff: String,
}

/// A work-graph step: what ran, after which step, why, and what it used. The reason is never empty:
/// a step with none is recorded as "no reason given".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRecord {
    pub step: u32,
    pub operation: Operation,
    pub role: Option<Role>,
    /// The step this one came after (a `LED_TO` edge), if any.
    pub after: Option<u32>,
    pub reason: String,
    /// What the step used (`USED` edges): nodes, edges and evidence it was shown or cited.
    pub used: Vec<Handle>,
    /// For a decision step, the System One answer with its probabilities.
    #[serde(default)]
    pub decision: Option<Decision>,
    /// For a route step, whether the decision set the run's kind. It did not when routing only
    /// records what it would have picked, was short of its line, or the task was in the sample.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub routed: bool,
    /// For a route step, whether the task was in the 1 in 20 sample below the line (S385): sure
    /// enough to route, it went to the planner so the line can be checked, and is said as sampled.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sampled: bool,
    /// For a route step, whether System One was asked again after it, between two kinds (S421): the
    /// reading that settled the task's kind is the next route step's, not this one's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked_again: bool,
    /// Whether this is the gate's step (S415): System One judging whether what was found is enough
    /// to write, no reading of the task's kind.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gate: bool,
    /// For a triage of what a tool returned (S081), whether the text was flagged as addressing an AI
    /// with instructions: it is then marked in the prompt, whole. It was not when triage only records
    /// what it would have flagged, was short of its line, or had no answer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flagged: bool,
    /// The tool effect this step asked for, when it is one call of a round: the host ties what the tool
    /// did to this step by it. On a triage, the tool effect whose output it read (S081).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<EffectId>,
    /// On the run's first step, the hash of the harness tree it ran on (S030).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// On the run's first step, the orientation it had, or why it had none (S054).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oriented: Option<Oriented>,
    /// For a step where the run's next actions were picked from what code offered (S373): who
    /// picked, what was taken, why the choice was handed up and why the looking stopped. A log
    /// written before it reads back with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pick: Option<Box<PickRecord>>,
}

/// Who made a choice in a run (ADR 0125): code where a rule settles it, System One where the choices
/// are bounded, the chat model where they are not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Code,
    SystemOne,
    ChatModel,
}

impl Tier {
    /// The tier in the person's words.
    pub const fn words(self) -> &'static str {
        match self {
            Tier::Code => "code",
            Tier::SystemOne => "System One",
            Tier::ChatModel => "the chat model",
        }
    }
}

/// A pick of the run's next actions (S373), as its step records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickRecord {
    /// Who made the pick.
    pub tier: Tier,
    /// The ids of the actions code offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offered: Vec<String>,
    /// The actions taken, each by its id and what it does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub took: Vec<String>,
    /// The picks code refused or left out, each with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<String>,
    /// Why the choice went up to the chat model, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed_up: Option<String>,
    /// Why the looking stopped here, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
}

/// What orientation a run had, or why it had none (S054): kept on its first step and in its log, so
/// every run says whether the Wiki's index oriented it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "had", rename_all = "snake_case")]
pub enum Oriented {
    /// Oriented: what the orientation is made of, as the composition root named it ("the Wiki's index",
    /// "the Wiki's index of <project>"), its characters, how many of them the first prompt shows, and
    /// whether it was cut to fit.
    Given {
        #[serde(default)]
        from: Vec<String>,
        chars: u32,
        shown: u32,
        cut: bool,
    },
    /// None, and why: "switched off for this run", "the project has no index yet".
    #[serde(rename = "none")]
    Without { why: String },
}

/// Why a run had no orientation when nobody said why.
pub const NO_ORIENTATION: &str = "none was given";

impl Oriented {
    /// Whether the run was oriented.
    pub fn given(&self) -> bool {
        matches!(self, Oriented::Given { .. })
    }

    /// In the person's words: "Oriented by the Wiki's index: 2140 characters, shown whole." or "No
    /// orientation: switched off for this run."
    pub fn words(&self) -> String {
        match self {
            Oriented::Given {
                from,
                chars,
                shown,
                cut,
            } => {
                let by = match from.as_slice() {
                    [] => String::new(),
                    [one] => format!(" by {one}"),
                    [rest @ .., last] => format!(" by {} and {last}", rest.join(", ")),
                };
                let size = match cut {
                    true => format!("{chars} characters, cut to the first {shown}"),
                    false => format!("{chars} characters, shown whole"),
                };
                format!("Oriented{by}: {size}.")
            }
            Oriented::Without { why } => format!("No orientation: {}.", why.trim_end_matches('.')),
        }
    }
}

/// The reason recorded when none was given.
pub const NO_REASON: &str = "no reason given";

impl StepRecord {
    pub fn new(step: u32, operation: Operation, role: Option<Role>, reason: &str) -> Self {
        let reason = if reason.trim().is_empty() {
            NO_REASON.to_string()
        } else {
            reason.trim().to_string()
        };
        StepRecord {
            step,
            operation,
            role,
            after: step.checked_sub(1).filter(|s| *s > 0),
            reason,
            used: Vec::new(),
            decision: None,
            routed: false,
            sampled: false,
            asked_again: false,
            gate: false,
            flagged: false,
            call: None,
            harness: None,
            oriented: None,
            pick: None,
        }
    }
}
