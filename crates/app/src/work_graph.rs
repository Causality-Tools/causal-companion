//! The host's side of the work graph (S029, ADR 0056): as a run's effects are performed, its steps,
//! actions, approvals, decisions and outcome are written as work-graph nodes, with the edges that say why,
//! into the asking project's own file. A project drawn on is open only to read and is never written, and
//! nothing here reads another project's work graph.
//!
//! Every node and edge carries the reason the run gave (the plan's words, the tool call's stated purpose)
//! or "no reason given": a reason is never invented. A tool whose class asks is an action; the file its
//! arguments name (`path`, `file` or `document`) is hashed before and after it runs, and a change is a
//! `CHANGED` edge. Two kinds of document the app writes itself are actions too, through [`wrote`]: an
//! answer written as Word into the outputs folder, and a tracked change; each under the person's yes
//! only when they were asked. The files written by `harness draft`, `harness fill` and an eval are not
//! recorded yet.
//!
//! What the project's harness page is written from is kept here too (S098): each lookup's tool and
//! arguments on its step with `USED` to what it showed, whether System One's reading of the task set
//! its kind, and on the outcome the kind of task given, the claims the verifier dropped and the names
//! no cited source mentions. [`harness_rows`] reads them back.
//!
//! The review after a delivery reads a run's own rows the same way ([`review_trail`], S099), and what it
//! came to is kept as a step after the run's outcome ([`reviewed`]): a step of the review, never of a run.
//! The outcome keeps what the run began with beside the person's question, so the rows say whether a
//! lesson was learned beside untrusted text (S100).

use cc_approvals::{Approval, ApprovalClass};
use cc_codex::{DroppedClaim, HarnessRows, ReadBehind};
use cc_core::{
    Decision, EffectId, Failure, HandleBook, HandleKind, Meter, Operation, Outcome, Shown,
    StepRecord, TaskKind,
};
use cc_graph::{Reason, WorkEdge, WorkGraph, WorkId, WorkKind, WorkLink, WorkNode, WorkTarget};
use cc_host::{AskRequest, Asked};
use cc_store::ProjectStore;
use cc_tools::{ToolCall, ToolResult};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The arguments a tool names the file it changes by, in the order they are looked for.
pub(crate) const FILE_ARGS: &[&str] = &["path", "file", "document"];

/// Writes one run's work graph as its effects are performed. Holds what ties a later effect to the step
/// it belongs to: the step each tool call was asked in, the step each role's model calls are for, and the
/// approval each allowed call ran under.
#[derive(Default)]
pub(crate) struct Recorder {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The first node of each step number, which later steps come after.
    steps: BTreeMap<u32, WorkId>,
    /// The newest step written.
    last: Option<WorkId>,
    /// The step each role's model calls are for, by the role's key, with its particulars so far.
    open: BTreeMap<String, Open>,
    /// The step each tool call was asked in, by its effect.
    calls: BTreeMap<EffectId, WorkId>,
    /// The approval node for each call the person allowed, by the call's hash.
    approvals: BTreeMap<String, WorkId>,
    /// A write that failed outside a step's record, handed to the next one, which ends the run with it.
    failure: Option<Failure>,
    /// The change each `write_file` call made, by its effect, until the host takes it for the step
    /// list (S070).
    changes: BTreeMap<EffectId, cc_core::FileChange>,
    /// What the run's first prompt held beside the person's question ([`Recorder::began`]).
    began: Option<Value>,
}

struct Open {
    node: WorkId,
    props: Value,
    meter: Meter,
}

/// What a changing tool's file was before it ran.
pub(crate) struct Before {
    path: Option<PathBuf>,
    hash: Option<String>,
}

impl Before {
    /// The file at `path`, which the tool is about to change, as it is now; with no path, the tool
    /// names no file that can be read, and nothing is hashed.
    pub(crate) fn at(path: Option<PathBuf>) -> Before {
        let hash = path.as_deref().and_then(hash_of);
        Before { path, hash }
    }
}

/// The person's yes that a document the app wrote ran under.
pub(crate) struct Approved<'a> {
    /// The approval class: `b`, or `c` for the native dialog's destructive kind.
    pub class: &'static str,
    /// What exactly was allowed, in the words the person was shown.
    pub allowed: &'a str,
}

impl Recorder {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A write that failed earlier, if any: the run ends with it at its next record, so nothing is lost
    /// silently.
    pub(crate) fn take_failure(&self) -> Option<Failure> {
        self.lock().failure.take()
    }

    fn keep(&self, written: cc_graph::Result<()>) {
        if let Err(e) = written {
            let mut st = self.lock();
            st.failure
                .get_or_insert_with(|| Failure::from(cc_catalogue::Catalogued::entry(&e)));
        }
    }

    /// A file the tool call `call` changed (S070), kept until the host takes it for the step list.
    pub(crate) fn changed(&self, call: EffectId, change: cc_core::FileChange) {
        self.lock().changes.insert(call, change);
    }

    /// The change the tool call `call` made, handed over once.
    pub(crate) fn take_change(&self, call: EffectId) -> Option<cc_core::FileChange> {
        self.lock().changes.remove(&call)
    }

    /// What the run began with beside the person's question (S100): how many items of material, and
    /// whether it was given the Wiki's index and a chat's earlier turns. All of it is made from the
    /// project's documents. The run's outcome keeps it, so whether a lesson was learned beside
    /// untrusted text is read from the run's own rows.
    pub(crate) fn began(&self, material: usize, orientation: bool, history: bool) {
        self.lock().began = Some(json!({
            "material": material,
            "orientation": orientation,
            "history": history,
        }));
    }

    /// A step: its node, `LED_TO` from the step it came after, `USED` to what it was shown or cited,
    /// and for a route, the decision it came from (`DECIDED_BY`).
    pub(crate) fn step(
        &self,
        store: &ProjectStore,
        run: &str,
        step: &StepRecord,
        book: &HandleBook,
    ) -> cc_graph::Result<()> {
        let w = WorkGraph::new(store)?;
        let mut st = self.lock();
        let reason = Reason::or_none(&step.reason);
        // A triage of what a call returned (S081) is kept on the step that made the call: whether its
        // text was flagged, and the decision that said so (`DECIDED_BY`).
        let triage = step.operation == Operation::Read && step.decision.is_some();
        let read = step.call.and_then(|c| st.calls.get(&c).copied());
        if triage
            && let Some(d) = &step.decision
            && let Some(node) = read.map(|id| w.node(id)).transpose()?.flatten()
        {
            let mut props = match node.props {
                Value::Object(_) => node.props,
                _ => json!({}),
            };
            // A long text is triaged in parts: one part flagged flags what the call returned.
            props["flagged"] = json!(step.flagged || props["flagged"] == true);
            w.set_props(node.id, &props)?;
            let decided = w.add(
                run,
                WorkKind::Decision,
                &capitalised(reason.as_str()),
                &reason,
                &triage_props(d, step.flagged),
            )?;
            w.link(
                node.id,
                WorkLink::DecidedBy,
                &WorkTarget::Work(decided),
                &reason,
            )?;
            return Ok(());
        }
        let role = step.role.map(|r| key_of(&r));
        let mut props = json!({
            "step": step.step,
            "operation": key_of(&step.operation),
            "role": role,
        });
        // The run's first step carries the hash of the harness tree it ran on (S030).
        if let Some(h) = &step.harness {
            props["harness"] = json!(h);
        }
        // And the orientation it had, or why it had none (S054).
        if let Some(o) = &step.oriented {
            props["oriented"] = json!(o);
        }
        // A pick of the run's next actions (S373): who picked, what was taken, why it was handed up
        // and why the looking stopped.
        if let Some(p) = &step.pick {
            props["pick"] = json!(p);
        }
        let words = format!("{} (step {})", step.operation.words(), step.step);
        let id = w.add(run, WorkKind::Step, &words, &reason, &props)?;
        if let Some(after) = step.after.and_then(|a| st.steps.get(&a).copied()) {
            w.link(after, WorkLink::LedTo, &WorkTarget::Work(id), &reason)?;
        }
        st.steps.entry(step.step).or_insert(id);
        for h in &step.used {
            if let Some(to) = book.resolve(h).and_then(|(kind, key)| target(kind, key)) {
                w.link(id, WorkLink::Used, &to, &reason)?;
            }
        }
        let decided = match &step.decision {
            // A triage whose call kept no step of its own.
            Some(d) if triage => {
                Some((capitalised(reason.as_str()), triage_props(d, step.flagged)))
            }
            // System One's choice between a further look and stopping (S361): no reading of the task.
            Some(d) if step.operation == Operation::Investigate => Some((
                capitalised(reason.as_str()),
                json!({"by": "System One", "use": FURTHER, "decision": d}),
            )),
            // System One's judgement of whether what was found is enough to write (S415): no
            // reading of the task either.
            Some(d) if step.gate => Some((
                capitalised(reason.as_str()),
                json!({"by": "System One", "use": GATE, "decision": d}),
            )),
            // System One's pick among the actions code offered (S373): how to go about the task,
            // not which kind of task it is.
            Some(d) if step.pick.is_some() => Some((
                capitalised(reason.as_str()),
                json!({"by": "System One", "use": PICK, "decision": d}),
            )),
            // With whether the decision set the run's kind, or was only recorded (S098); or was
            // followed by the narrower question that settled it (S421).
            Some(d) if step.asked_again => Some((
                decision_words(d),
                json!({"by": "System One", "decision": d, "routed": false, "asked_again": true}),
            )),
            Some(d) => Some((
                decision_words(d),
                json!({"by": "System One", "decision": d, "routed": step.routed}),
            )),
            // The planner's own choice of the task's kind.
            None if step.operation == Operation::Route && step.role.is_some() => {
                Some((capitalised(reason.as_str()), json!({"by": "the planner"})))
            }
            None => None,
        };
        if let Some((words, props)) = decided {
            let d = w.add(run, WorkKind::Decision, &words, &reason, &props)?;
            w.link(id, WorkLink::DecidedBy, &WorkTarget::Work(d), &reason)?;
        }
        if let Some(role) = role {
            st.open.insert(
                role,
                Open {
                    node: id,
                    props,
                    meter: Meter::default(),
                },
            );
        }
        if let Some(call) = step.call {
            st.calls.insert(call, id);
        }
        st.last = Some(id);
        Ok(())
    }

    /// A model call done for `role`: its model, host and meter on the step it is for.
    pub(crate) fn model(
        &self,
        store: &ProjectStore,
        role: cc_core::Role,
        model: &str,
        host: &str,
        meter: Meter,
    ) {
        let written = (|| {
            let w = WorkGraph::new(store)?;
            let mut st = self.lock();
            let Some(open) = st.open.get_mut(&key_of(&role)) else {
                return Ok(());
            };
            open.meter.add(meter);
            open.props["model"] = json!(model);
            open.props["host"] = json!(host);
            open.props["meter"] = json!({
                "calls": open.meter.calls,
                "tokens": open.meter.tokens,
                "millis": open.meter.millis,
                "cached": open.meter.cached,
            });
            w.set_props(open.node, &open.props)
        })();
        self.keep(written);
    }

    /// What a tool call gave (S098): its tool and arguments on the step that asked for it, and `USED`
    /// from that step to each thing its output showed, so which lookups ended behind a supported claim
    /// is a count over rows. A call that failed keeps its tool and arguments and shows nothing.
    pub(crate) fn yielded(
        &self,
        store: &ProjectStore,
        call: &ToolCall,
        result: &std::result::Result<ToolResult, Failure>,
    ) {
        let written = (|| {
            let w = WorkGraph::new(store)?;
            let step = self.lock().calls.get(&call.id).copied();
            let Some(node) = step.map(|s| w.node(s)).transpose()?.flatten() else {
                return Ok(());
            };
            let mut props = match node.props {
                Value::Object(_) => node.props,
                _ => json!({}),
            };
            props["tool"] = json!(call.name);
            props["args"] = kept_args(&call.name, &call.args);
            props["ran"] = json!(result.is_ok());
            w.set_props(node.id, &props)?;
            for Shown { kind, key } in result.iter().flat_map(|r| &r.shown) {
                // A blank key names nothing, and the tables refuse it.
                if let Some(to) = target(*kind, key).filter(|_| !key.trim().is_empty()) {
                    w.link(node.id, WorkLink::Used, &to, &node.reason)?;
                }
            }
            Ok(())
        })();
        self.keep(written);
    }

    /// The person's answer to an ask: an approval node, led to by the step that asked, with its class,
    /// who answered and exactly what it allowed.
    pub(crate) fn asked(
        &self,
        store: &ProjectStore,
        run: &str,
        request: &AskRequest,
        answer: &Asked,
    ) {
        let written = (|| {
            let w = WorkGraph::new(store)?;
            let mut st = self.lock();
            // A write's text is not kept again here: the ask is kept with the text's length and hash.
            let args = kept_args(&request.tool, &request.args);
            let allowed = match args == request.args {
                true => request.words.clone(),
                false => request
                    .words
                    .replace(&request.args.to_string(), &args.to_string()),
            };
            let call = format!("{}({args})", request.tool);
            let (words, said, by) = match answer {
                Asked::Allowed(_) => (
                    format!("The person allowed {call}"),
                    "allowed",
                    json!("the person"),
                ),
                Asked::Refused(why) => (
                    format!("The person refused {call}: {}", why.trim()),
                    "refused",
                    json!("the person"),
                ),
                Asked::NoApprover => (
                    format!("Nobody was there to answer for {call}"),
                    "unattended",
                    Value::Null,
                ),
                // A run with nobody present answered from its signed allowlist (S069).
                Asked::Listed(_) => (
                    format!("The run's signed allowlist allowed {call}"),
                    "allowed",
                    json!("the allowlist"),
                ),
                // A call that needed no ask (S190): the agent's own file, or a change on the list allowed.
                Asked::NoAskNeeded(_, why) => (
                    format!("{call} needed no ask: {}", why.trim()),
                    "allowed",
                    json!("the app's rules"),
                ),
                Asked::Paused(why) => (
                    format!(
                        "The run paused for the person before {call}: {}",
                        why.trim()
                    ),
                    "paused",
                    json!("the allowlist"),
                ),
                Asked::Blocked(why) => (
                    format!("The run's allowlist blocked {call}: {}", why.trim()),
                    "blocked",
                    json!("the allowlist"),
                ),
            };
            let props = json!({
                "class": class_key(request.class),
                "tool": request.tool,
                "args": args,
                "answer": said,
                "by": by,
                "allowed": allowed,
                "call": request.call.as_str(),
            });
            let reason = Reason::or_none(&allowed);
            let id = w.add(run, WorkKind::Approval, &words, &reason, &props)?;
            if let Some(last) = st.last {
                w.link(last, WorkLink::LedTo, &WorkTarget::Work(id), &reason)?;
            }
            if matches!(
                answer,
                Asked::Allowed(_) | Asked::Listed(_) | Asked::NoAskNeeded(..)
            ) {
                st.approvals.insert(request.call.as_str().to_string(), id);
            }
            Ok(())
        })();
        self.keep(written);
    }

    /// The file a changing tool's arguments name, and its hash, before it runs.
    pub(crate) fn before(store: &ProjectStore, call: &ToolCall) -> Before {
        let path = FILE_ARGS
            .iter()
            .find_map(|a| call.args.get(*a).and_then(Value::as_str))
            .and_then(|p| {
                let given = Path::new(p);
                if given.is_absolute() {
                    Some(given.to_path_buf())
                } else {
                    crate::folders::file_in(store, p).ok().flatten()
                }
            });
        let hash = path.as_deref().and_then(hash_of);
        Before { path, hash }
    }

    /// A changing tool ran: an action node led to by the step that asked for it, `CHANGED` to its file
    /// when the file's hash moved, and `APPROVED_BY` the person's yes it ran under.
    pub(crate) fn acted(
        &self,
        store: &ProjectStore,
        run: &str,
        call: &ToolCall,
        before: Before,
        result: &std::result::Result<ToolResult, Failure>,
        approval: Option<&Approval>,
    ) {
        let written = (|| {
            let w = WorkGraph::new(store)?;
            let st = self.lock();
            let step = st.calls.get(&call.id).copied().or(st.last);
            let reason = match step {
                Some(s) => w.node(s)?.map(|n| n.reason),
                None => None,
            }
            .unwrap_or_else(|| Reason::or_none(""));
            let after = before.path.as_deref().and_then(hash_of);
            let file = before.path.as_deref().map(file_key);
            let args = kept_args(&call.name, &call.args);
            let words = match result {
                Ok(_) => format!("Ran {}({args})", call.name),
                Err(f) => format!("Ran {}({args}), which failed: {}", call.name, f.message),
            };
            let props = json!({
                "tool": call.name,
                "args": args,
                "path": file,
                "before": before.hash,
                "after": after,
                "ran": result.is_ok(),
            });
            let id = w.add(run, WorkKind::Action, &words, &reason, &props)?;
            if let Some(s) = step {
                w.link(s, WorkLink::LedTo, &WorkTarget::Work(id), &reason)?;
            }
            if let Some(file) = file
                && before.hash != after
            {
                w.link(id, WorkLink::Changed, &WorkTarget::File(file), &reason)?;
            }
            if let Some(a) = approval
                && let Some(yes) = st.approvals.get(a.call.as_str())
            {
                w.link(
                    id,
                    WorkLink::ApprovedBy,
                    &WorkTarget::Work(*yes),
                    &Reason::or_none("it ran under the person's yes to exactly this call"),
                )?;
            }
            Ok(())
        })();
        self.keep(written);
    }

    /// How the run ended: its outcome node, led to by its last step, with the kind of task it was
    /// given and its delivery's verification: each claim the verifier dropped with why, and each name a
    /// claim used that none of its cited sources mentions (S098).
    pub(crate) fn outcome(
        &self,
        store: &ProjectStore,
        run: &str,
        kind: TaskKind,
        outcome: &Outcome,
    ) -> cc_graph::Result<WorkId> {
        let w = WorkGraph::new(store)?;
        let st = self.lock();
        let ending = key_of(&outcome.ending());
        let mut props = json!({ "ending": ending, "kind": key_of(&kind) });
        if let Some(began) = &st.began {
            props[BEGAN_WITH] = began.clone();
        }
        if let Outcome::Delivered {
            delivery,
            verification,
            dropped,
            ..
        } = outcome
        {
            props["claims"] = json!(delivery.claims().len());
            props["verified"] = json!(verification.verified);
            props["supported"] = json!(verification.supported());
            props["unsupported"] = json!(verification.unsupported());
            props["dropped"] = json!(dropped.len());
            props["dropped_claims"] = dropped
                .iter()
                .map(|d| {
                    json!({
                        "claim": d.claim.text.trim(),
                        "why": d.problems.first().map_or(NOT_BACKED, |p| p.why.words()),
                    })
                })
                .collect();
            let names: BTreeSet<&str> = verification
                .warnings
                .iter()
                .filter_map(|w| w.name.as_deref())
                .collect();
            props["unmentioned"] = json!(names);
        }
        let reason = Reason::or_none(&format!("the run ended: {}", ending.replace('_', " ")));
        let id = w.add(run, WorkKind::Outcome, &outcome.words(), &reason, &props)?;
        if let Some(last) = st.last {
            w.link(last, WorkLink::LedTo, &WorkTarget::Work(id), &reason)?;
        }
        Ok(id)
    }
}

/// On a run's outcome, what its first prompt held beside the person's question ([`Recorder::began`]).
const BEGAN_WITH: &str = "began_with";

/// The untrusted text a run had in its context (S100), from its own rows: what it began with, and each
/// lookup it made.
///
/// - What a run begins with beside the question (its material, the Wiki's index, a chat's earlier turns)
///   is made from the project's documents. A run whose outcome does not say what it began with is
///   taken to have begun with them: an ask is refused until a document is read, and starts from what
///   was read.
/// - A lookup put what its tool gave before the model: the project's documents for the app's own read
///   tools, a web page for a web tool, and a tool's output for any other, an add-on's included. One
///   that did not run counts as well: the rows do not tell a call that was never made from one that
///   failed part way, whose failure may carry the tool's own words.
fn beside_of(outcome: &WorkNode, steps: &[&WorkNode]) -> Vec<cc_learning::Untrusted> {
    use cc_learning::Untrusted;
    let began = &outcome.props[BEGAN_WITH];
    let nothing = began.is_object()
        && began["material"].as_u64() == Some(0)
        && began["orientation"] == false
        && began["history"] == false;
    let read = cc_tools::read_tool_set();
    let web = cc_tools::web_tools();
    let looked = steps
        .iter()
        .filter_map(|s| s.props["tool"].as_str())
        .map(|tool| {
            if web.iter().any(|t| t.name == tool) {
                Untrusted::Web
            } else if read.get(tool).is_some() {
                Untrusted::Document
            } else {
                Untrusted::Tool
            }
        });
    cc_learning::beside_of(
        (!nothing)
            .then_some(Untrusted::Document)
            .into_iter()
            .chain(looked),
    )
}

/// Why a dropped claim was dropped, when the verifier named no citation at fault.
const NOT_BACKED: &str = "nothing read backs it";
/// The kind or ending of a run recorded before the work graph kept it.
const NOT_RECORDED: &str = "not recorded";

/// What a handle's key names, as the far end of a `USED` edge. A command's output names nothing the
/// work graph holds: the step that ran the command keeps the command (S073).
fn target(kind: HandleKind, key: &str) -> Option<WorkTarget> {
    Some(match kind {
        HandleKind::Node => WorkTarget::Node(key.to_string()),
        HandleKind::Edge => WorkTarget::Edge(key.to_string()),
        HandleKind::Evidence => WorkTarget::Evidence(key.to_string()),
        HandleKind::Page => WorkTarget::Page(key.to_string()),
        HandleKind::Output => return None,
    })
}

/// The rows the project's harness page is written from (S098), read from its own work graph in one
/// snapshot, in the order its nodes were written, so the same rows always gather the same. Every run
/// the project has recorded is read each time.
///
/// A run is the steps recorded under its id up to its outcome; steps with no outcome after them are a
/// run with no recorded ending. A lookup is a step that carries a tool. It is behind a supported claim
/// when something it showed (`USED`) is cited by a claim of the answer the run delivered, which the
/// run's last Verify step records as what it `USED`. What stood is the verifier's word: every source
/// cited was shown to the run. A name did not resolve when a lookup of it in the map ran and showed
/// nothing.
pub(crate) fn harness_rows(store: &ProjectStore) -> cc_graph::Result<HarnessRows> {
    let (nodes, edges) = WorkGraph::new(store)?.snapshot(&[WorkLink::Used])?;
    let mut used: BTreeMap<WorkId, BTreeSet<&WorkTarget>> = BTreeMap::new();
    for e in &edges {
        used.entry(e.from).or_default().insert(&e.to);
    }
    let mut rows = HarnessRows::default();
    let mut open: BTreeMap<&str, Vec<&WorkNode>> = BTreeMap::new();
    for n in &nodes {
        match n.kind {
            // A review's step comes after its run's outcome and is no step of a run (S099).
            WorkKind::Step if is_review(n) => {}
            WorkKind::Step => open.entry(&n.run).or_default().push(n),
            // A triage of what a tool returned read no task and chose no way of working (S081).
            WorkKind::Decision if n.props["use"] == TRIAGE => {}
            // Nor did a choice between looking further and stopping (S361).
            WorkKind::Decision if n.props["use"] == FURTHER => {}
            // Nor a pick of what to look up (S373): the kind was settled before it.
            WorkKind::Decision if n.props["use"] == PICK => {}
            // Nor the judgement of whether what was found is enough (S415).
            WorkKind::Decision if n.props["use"] == GATE => {}
            // Nor a reading of the kind followed by the narrower question that settled it (S421):
            // that one is counted.
            WorkKind::Decision if n.props["asked_again"] == true => {}
            WorkKind::Decision => *rows.routed.entry(chooser_words(n)).or_default() += 1,
            WorkKind::Outcome => {
                let steps = open.remove(n.run.as_str()).unwrap_or_default();
                reads_of(&mut rows, &steps, &used, Some(n));
                ended(&mut rows, n);
            }
            WorkKind::Action | WorkKind::Approval => {}
        }
    }
    for steps in open.values() {
        rows.unfinished += 1;
        reads_of(&mut rows, steps, &used, None);
    }
    Ok(rows)
}

/// One run's lookups, counted by tool; what the claims of its delivered answer cite; and the names it
/// looked up in the map that matched nothing. `outcome` is how the run ended, when it did.
fn reads_of(
    rows: &mut HarnessRows,
    steps: &[&WorkNode],
    used: &BTreeMap<WorkId, BTreeSet<&WorkTarget>>,
    outcome: Option<&WorkNode>,
) {
    // A run whose outcome keeps no kind was recorded before its lookups were kept on their steps: which
    // lookup showed what is not known, so its reads are said to be uncounted, never counted as shown at
    // its start.
    if outcome.is_some_and(|o| o.props["kind"].is_null()) {
        rows.reads_not_kept += 1;
        return;
    }
    let none = BTreeSet::new();
    // Only a delivered answer has claims that stood. A check that sent the run to repair, in a run that
    // then stopped, failed or ran out, backs nothing anyone was given.
    let delivered =
        outcome.is_some_and(|o| o.props["ending"] == key_of(&cc_core::Ending::Delivered).as_str());
    let cited = steps
        .iter()
        .rev()
        .find(|s| s.props["operation"] == "verify")
        .filter(|_| delivered)
        .and_then(|s| used.get(&s.id))
        .unwrap_or(&none);
    let mut by_a_lookup: BTreeSet<&WorkTarget> = BTreeSet::new();
    let mut unresolved: BTreeSet<&str> = BTreeSet::new();
    for s in steps {
        let Some(tool) = s.props["tool"].as_str() else {
            continue;
        };
        let showed = used.get(&s.id).unwrap_or(&none);
        // A name looked up in the map that matched nothing: the lookup ran, and showed nothing.
        if showed.is_empty()
            && s.props["ran"] == true
            && let Some(name) = cc_tools::name_asked(tool, &s.props["args"])
        {
            unresolved.insert(name);
        }
        let hit = showed.intersection(cited).count();
        let row = rows.reads.entry(tool.to_string()).or_default();
        row.lookups += 1;
        if hit > 0 {
            row.behind += 1;
            row.cited += hit;
            rows.behind.push(ReadBehind {
                run: s.run.clone(),
                step: s.props["step"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .unwrap_or(0),
                tool: tool.to_string(),
                args: s.props["args"].to_string(),
                why: s.reason.as_str().to_string(),
                showed: showed.len(),
                cited: hit,
            });
        }
        by_a_lookup.extend(showed);
    }
    rows.cited_from_start += cited.difference(&by_a_lookup).count();
    // A name is counted once a run, however often the run looked it up.
    for name in unresolved {
        *rows.unresolved.entry(name.to_string()).or_default() += 1;
    }
}

/// A run's ending: its kind of task and how it ended, the names no cited source mentions, and the
/// claims the verifier dropped.
fn ended(rows: &mut HarnessRows, outcome: &WorkNode) {
    let word = |key: &str| {
        outcome.props[key]
            .as_str()
            .unwrap_or(NOT_RECORDED)
            .to_string()
    };
    *rows
        .tasks
        .entry(word("kind"))
        .or_default()
        .entry(word("ending"))
        .or_default() += 1;
    let list = |key: &str| outcome.props[key].as_array().cloned().unwrap_or_default();
    let names: BTreeSet<String> = list("unmentioned")
        .iter()
        .filter_map(|n| n.as_str().map(str::to_string))
        .collect();
    for name in names {
        *rows.unmentioned.entry(name).or_default() += 1;
    }
    for d in list("dropped_claims") {
        rows.dropped.push(DroppedClaim {
            run: outcome.run.clone(),
            claim: d["claim"].as_str().unwrap_or_default().to_string(),
            why: d["why"].as_str().unwrap_or(NOT_BACKED).to_string(),
        });
    }
}

/// The operation a review's step is kept under (S099). The core has no such operation: a run ends at
/// its outcome, and the review comes after.
pub(crate) const REVIEW_OPERATION: &str = "review";

fn is_review(n: &WorkNode) -> bool {
    n.kind == WorkKind::Step && n.props["operation"] == REVIEW_OPERATION
}

/// A delivered run as its review reads it (S099), from the run's own rows: each step by its row's id,
/// what it was and why, and for a lookup its tool, its arguments, how many things it showed (`USED`)
/// and how many of those a claim that stood cites, which the run's last check records as what it
/// `USED`. None when the run kept no steps or did not end in a delivery. Runs recorded under one id
/// are told apart by their outcomes, and the last is read: the trail carries its outcome's id, by which
/// its one lesson is known. It says too what untrusted text the run had in its context (S100,
/// [`beside_of`]).
pub(crate) fn review_trail(
    store: &ProjectStore,
    run: &str,
    question: &str,
) -> cc_graph::Result<Option<cc_learning::Trail>> {
    let w = WorkGraph::new(store)?;
    let nodes = w.of_run(run)?;
    let mut steps: Vec<&WorkNode> = Vec::new();
    let mut ended: Option<(Vec<&WorkNode>, &WorkNode)> = None;
    for n in &nodes {
        match n.kind {
            WorkKind::Step if !is_review(n) => steps.push(n),
            WorkKind::Outcome => ended = Some((std::mem::take(&mut steps), n)),
            _ => {}
        }
    }
    let Some((steps, outcome)) = ended else {
        return Ok(None);
    };
    if steps.is_empty() || outcome.props["ending"] != key_of(&cc_core::Ending::Delivered).as_str() {
        return Ok(None);
    }
    let mut used: BTreeMap<WorkId, BTreeSet<WorkTarget>> = BTreeMap::new();
    for s in &steps {
        let showed = w
            .edges_from(s.id)?
            .into_iter()
            .filter(|e| e.link == WorkLink::Used)
            .map(|e| e.to)
            .collect();
        used.insert(s.id, showed);
    }
    let none = BTreeSet::new();
    let cited = steps
        .iter()
        .rev()
        .find(|s| s.props["operation"] == "verify")
        .and_then(|s| used.get(&s.id))
        .unwrap_or(&none);
    let beside = beside_of(outcome, &steps);
    let steps = steps
        .iter()
        .map(|s| {
            let showed = used.get(&s.id).unwrap_or(&none);
            cc_learning::Step {
                id: s.id.to_string(),
                words: s.words.clone(),
                why: s.reason.as_str().to_string(),
                lookup: s.props["tool"].as_str().map(|tool| cc_learning::Lookup {
                    tool: tool.to_string(),
                    args: s.props["args"].to_string(),
                    ran: s.props["ran"] == true,
                    showed: showed.len(),
                    cited: showed.intersection(cited).count(),
                }),
            }
        })
        .collect();
    Ok(Some(cc_learning::Trail {
        run: run.to_string(),
        outcome: outcome.id.to_string(),
        question: question.to_string(),
        went: went_words(outcome),
        steps,
        beside,
    }))
}

/// How a delivered run went, for its review: whether its check passed, and its claims by count. No
/// claim's words are in it.
fn went_words(outcome: &WorkNode) -> String {
    let n = |key: &str| outcome.props[key].as_u64().unwrap_or(0);
    let claims = |n: u64| match n {
        1 => "1 claim".to_string(),
        n => format!("{n} claims"),
    };
    let mut words = if outcome.props["verified"] == true {
        format!(
            "delivered and verified, {} standing",
            claims(n("supported"))
        )
    } else {
        format!(
            "delivered but not verified, {} standing and {} citing nothing the run was shown",
            claims(n("supported")),
            n("unsupported")
        )
    };
    if n("dropped") > 0 {
        words.push_str(&format!("; the check dropped {}", claims(n("dropped"))));
    }
    words
}

/// What a run's review came to (S099), kept as a step led to by the run's outcome: its words say what
/// it came to, and its particulars carry the model asked, what the call cost and, for a refusal, why.
pub(crate) fn reviewed(
    store: &ProjectStore,
    run: &str,
    words: &str,
    props: &Value,
) -> cc_graph::Result<WorkId> {
    let w = WorkGraph::new(store)?;
    let reason = Reason::or_none("the answer was delivered and lesson writing is on");
    let id = w.add(run, WorkKind::Step, words, &reason, props)?;
    if let Some(outcome) = w.latest(run, WorkKind::Outcome)? {
        w.link(outcome.id, WorkLink::LedTo, &WorkTarget::Work(id), &reason)?;
    }
    Ok(id)
}

/// What read the task or chose how a run worked, in a sentence the page counts by: System One's
/// reading of the task, and whether it set the run's kind (it does not while routing only records what
/// it would have picked, when it is short of its line, or for a sampled task); that there was no
/// decision model or that it gave no choice; or the planner's choice in the words it was recorded with.
fn chooser_words(decision: &WorkNode) -> String {
    if decision.props["by"] != "System One" {
        return decision.words.clone();
    }
    let d = &decision.props["decision"];
    match (d["choice"].as_str(), d["decision"].as_str()) {
        (Some(choice), _) if decision.props["routed"] == true => {
            format!("System One read the task as {choice} and chose it")
        }
        (Some(choice), _) => format!("System One read the task as {choice}, without choosing"),
        (None, Some("absent")) => "No System One model was there to read the task".to_string(),
        (None, _) => "System One gave no choice".to_string(),
    }
}

/// A document the app wrote at `path` for `run`, recorded as an action that changed it: led to by the
/// run's outcome when the run has one, with its hashes before and after, and under the person's yes when
/// one was asked.
pub(crate) fn wrote(
    store: &ProjectStore,
    run: &str,
    words: &str,
    reason: &str,
    path: &Path,
    before: Option<String>,
    approved: Option<Approved<'_>>,
) -> cc_graph::Result<WorkId> {
    let w = WorkGraph::new(store)?;
    let reason = Reason::or_none(reason);
    let file = file_key(path);
    let props = json!({ "path": file, "before": before, "after": hash_of(path) });
    let id = w.add(run, WorkKind::Action, words, &reason, &props)?;
    if let Some(outcome) = w.latest(run, WorkKind::Outcome)? {
        w.link(outcome.id, WorkLink::LedTo, &WorkTarget::Work(id), &reason)?;
    }
    w.link(id, WorkLink::Changed, &WorkTarget::File(file), &reason)?;
    if let Some(a) = approved {
        let props = json!({
            "class": a.class,
            "by": "the person",
            "answer": "allowed",
            "allowed": a.allowed,
        });
        let yes = w.add(
            run,
            WorkKind::Approval,
            &format!("The person allowed: {}", a.allowed),
            &Reason::or_none(a.allowed),
            &props,
        )?;
        w.link(
            id,
            WorkLink::ApprovedBy,
            &WorkTarget::Work(yes),
            &Reason::or_none("it ran under the person's yes"),
        )?;
    }
    Ok(id)
}

impl crate::App {
    /// "Why did you change this file?", answered from the project's own work graph (S029): every change
    /// recorded to `file`, oldest first, each walked back through the approval it ran under and the steps
    /// that led to it, to the plan and the decisions they came from. A relative path is tried as given
    /// and under each of the project's folders. No model is asked, and no other project's work graph is
    /// read.
    pub fn why_changed(
        &self,
        project: &cc_store::ProjectEntry,
        file: &Path,
    ) -> crate::Result<cc_graph::WhyChanged> {
        let store = self.open_project(&project.id)?;
        let mut tried = vec![file_key(file)];
        if file.is_relative() {
            for f in crate::folders::folders(&store)? {
                tried.push(file_key(&f.path.join(file)));
            }
        }
        let mut none = None;
        for t in &tried {
            let found = cc_graph::why_changed(&store, t)
                .map_err(|e| crate::AppError::Work(cc_catalogue::Catalogued::entry(&e)))?;
            if !found.changes.is_empty() {
                return Ok(found);
            }
            none.get_or_insert(found);
        }
        Ok(none.unwrap_or(cc_graph::WhyChanged {
            file: file_key(file),
            changes: Vec::new(),
        }))
    }
}

/// A call's arguments as the work graph keeps them. A `write_file` call's text is not kept again in
/// each node that names the call: the change holds its diff and the bytes it replaced, so here the
/// text is kept as its length and its SHA-256, which still say exactly what was asked and allowed.
/// Every other call's arguments are kept as they are.
fn kept_args(tool: &str, args: &Value) -> Value {
    let text = match tool == cc_tools::WRITE_FILE {
        true => args.get("content").and_then(Value::as_str),
        false => None,
    };
    let Some(text) = text else {
        return args.clone();
    };
    let mut kept = args.clone();
    kept["content"] = json!(format!(
        "({} characters, SHA-256 {})",
        text.chars().count(),
        cc_tools::content_hash(text.as_bytes())
    ));
    kept
}

/// A file's content hash, when it can be read.
pub(crate) fn hash_of(path: &Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .map(|b| hex::encode(Sha256::digest(&b)))
}

/// A file as the work graph names it: its full path, with links and `..` resolved where it exists.
pub(crate) fn file_key(path: &Path) -> String {
    let full = match path.canonicalize() {
        Ok(p) => p,
        Err(_) => match (path.parent(), path.file_name()) {
            (Some(dir), Some(name)) if !dir.as_os_str().is_empty() => dir
                .canonicalize()
                .map_or_else(|_| path.to_path_buf(), |d| d.join(name)),
            _ => path.to_path_buf(),
        },
    };
    full.display().to_string()
}

fn key_of<T: Serialize>(t: &T) -> String {
    serde_json::to_value(t)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn class_key(c: ApprovalClass) -> &'static str {
    match c {
        ApprovalClass::A => "a",
        ApprovalClass::B => "b",
        ApprovalClass::C => "c",
    }
}

/// What a triage decision's node says it is for (S081).
pub(crate) const TRIAGE: &str = "triage";

/// What a decision's node says it is for when it chose between a further look and stopping (S361).
pub(crate) const FURTHER: &str = "further";

/// The use a pick of the run's next actions is recorded with (S373).
pub(crate) const PICK: &str = "pick";

/// The use the gate's judgement of what was found is recorded with (S415).
pub(crate) const GATE: &str = "gate";

/// A triage decision's node: System One's answer, and whether the text it read was flagged.
fn triage_props(d: &Decision, flagged: bool) -> Value {
    json!({"by": "System One", "use": TRIAGE, "decision": d, "flagged": flagged})
}

fn decision_words(d: &Decision) -> String {
    match d {
        Decision::Choice { .. } => format!("System One {}", d.words()),
        _ => format!("System One gave no choice: {}", d.words()),
    }
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// How many of the newest runs the work view draws over the map (S061): enough for a session's questions,
/// few enough to read over the map's own things (`assumption`).
pub const WORK_VIEW_RUNS: usize = 10;

/// The work graph as the window's work view draws it over the map (S061): the newest runs' steps,
/// actions, approvals, decisions and outcomes, each edge with its reason, and the things and links in
/// the map their steps `USED`, so each can be drawn even where the map's own view leaves it out.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkView {
    /// The newest runs' nodes, in the order written.
    pub nodes: Vec<WorkNode>,
    /// Every edge from those nodes, in the order written.
    pub edges: Vec<WorkViewEdge>,
    /// The things in the map a step used, and the two ends of each link one used.
    pub things: Vec<cc_graph::Node>,
    /// The links in the map a step used.
    pub links: Vec<cc_graph::Edge>,
    /// How many older runs the view leaves out.
    pub runs_left_out: usize,
}

/// An edge of the work view, with its far end placed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkViewEdge {
    pub edge: WorkEdge,
    /// Where a `USED` edge lands in the map, as the map's view names it: a thing's id, or a link's key
    /// `from|TYPE|to`. None for an edge between work nodes, for a quoted source, a page or a file, and
    /// for something no longer in the map.
    pub in_map: Option<String>,
    /// Its far end in words: the thing's name, the link as "A TYPE B", or what else it points at.
    pub far: String,
}

/// The work view of a project's own work graph (S061): the newest `runs` runs, by when each last wrote a
/// node, read in one snapshot of the work graph; each `USED` edge into the map is looked up there and
/// placed, and one into a thing or link since gone from the map is said to be gone, never dropped.
pub fn work_view(store: &ProjectStore, runs: usize) -> cc_graph::Result<WorkView> {
    let (all, edges) = WorkGraph::new(store)?.snapshot(&WorkLink::ALL)?;
    // The newest runs first, by the newest node each wrote.
    let mut last: BTreeMap<&str, WorkId> = BTreeMap::new();
    for n in &all {
        last.insert(&n.run, n.id);
    }
    let mut order: Vec<(&str, WorkId)> = last.into_iter().collect();
    order.sort_by_key(|a| std::cmp::Reverse(a.1));
    let kept: BTreeSet<&str> = order.iter().take(runs).map(|(r, _)| *r).collect();
    let runs_left_out = order.len().saturating_sub(kept.len());
    let nodes: Vec<WorkNode> = all
        .iter()
        .filter(|n| kept.contains(n.run.as_str()))
        .cloned()
        .collect();
    let ids: BTreeSet<WorkId> = nodes.iter().map(|n| n.id).collect();
    let graph = cc_graph::Graph::new(store)?;
    let mut things: BTreeMap<String, cc_graph::Node> = BTreeMap::new();
    let mut links: BTreeMap<String, cc_graph::Edge> = BTreeMap::new();
    let mut thing = |id: &cc_graph::NodeId| -> cc_graph::Result<Option<String>> {
        if let Some(n) = things.get(id.as_str()) {
            return Ok(Some(n.name.clone()));
        }
        Ok(graph.node(id)?.map(|n| {
            let name = n.name.clone();
            things.insert(id.to_string(), n);
            name
        }))
    };
    let mut out = Vec::new();
    for e in edges.into_iter().filter(|e| ids.contains(&e.from)) {
        let (in_map, far) = match &e.to {
            WorkTarget::Work(id) => (
                None,
                nodes
                    .iter()
                    .find(|n| n.id == *id)
                    .map_or_else(|| id.to_string(), |n| n.words.clone()),
            ),
            WorkTarget::Node(key) => match thing(&cc_graph::NodeId::from_stored(key.clone()))? {
                Some(name) => (Some(key.clone()), name),
                None => (None, format!("a thing no longer in the map ({key})")),
            },
            WorkTarget::Edge(key) => match link_of(&graph, key)? {
                Some(link) => {
                    let from = thing(&link.from)?.unwrap_or_else(|| link.from.to_string());
                    let to = thing(&link.to)?.unwrap_or_else(|| link.to.to_string());
                    let words = format!("{from} {} {to}", link.kind);
                    links.insert(key.clone(), link);
                    (Some(key.clone()), words)
                }
                None => (None, format!("a link no longer in the map ({key})")),
            },
            WorkTarget::Evidence(_) => (None, "a quoted source".to_string()),
            WorkTarget::Page(path) => (None, format!("the page {path}")),
            WorkTarget::File(path) => (None, format!("the file {path}")),
        };
        out.push(WorkViewEdge {
            edge: e,
            in_map,
            far,
        });
    }
    Ok(WorkView {
        nodes,
        edges: out,
        things: things.into_values().collect(),
        links: links.into_values().collect(),
        runs_left_out,
    })
}

/// The link in the map a key `from|TYPE|to` names. A thing's name may hold `|`, so each way of reading
/// the key is tried, the type being the part between.
fn link_of(graph: &cc_graph::Graph<'_>, key: &str) -> cc_graph::Result<Option<cc_graph::Edge>> {
    let bars: Vec<usize> = key.match_indices('|').map(|(i, _)| i).collect();
    for (n, &a) in bars.iter().enumerate() {
        for &b in &bars[n + 1..] {
            let (from, kind, to) = (&key[..a], &key[a + 1..b], &key[b + 1..]);
            if let Some(e) = graph.edge(
                &cc_graph::NodeId::from_stored(from),
                kind,
                &cc_graph::NodeId::from_stored(to),
            )? {
                return Ok(Some(e));
            }
        }
    }
    Ok(None)
}
