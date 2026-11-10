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

use cc_approvals::{Approval, ApprovalClass};
use cc_core::{
    Decision, EffectId, Failure, HandleBook, HandleKind, Meter, Operation, Outcome, StepRecord,
};
use cc_graph::{Reason, WorkGraph, WorkId, WorkKind, WorkLink, WorkTarget};
use cc_host::{AskRequest, Asked};
use cc_store::ProjectStore;
use cc_tools::{ToolCall, ToolResult};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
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
        let words = format!("{} (step {})", step.operation.words(), step.step);
        let id = w.add(run, WorkKind::Step, &words, &reason, &props)?;
        if let Some(after) = step.after.and_then(|a| st.steps.get(&a).copied()) {
            w.link(after, WorkLink::LedTo, &WorkTarget::Work(id), &reason)?;
        }
        st.steps.entry(step.step).or_insert(id);
        for h in &step.used {
            if let Some((kind, key)) = book.resolve(h) {
                let to = match kind {
                    HandleKind::Node => WorkTarget::Node(key.to_string()),
                    HandleKind::Edge => WorkTarget::Edge(key.to_string()),
                    HandleKind::Evidence => WorkTarget::Evidence(key.to_string()),
                    HandleKind::Page => WorkTarget::Page(key.to_string()),
                };
                w.link(id, WorkLink::Used, &to, &reason)?;
            }
        }
        let decided = match &step.decision {
            Some(d) => Some((
                decision_words(d),
                json!({"by": "System One", "decision": d}),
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
            let call = format!("{}({})", request.tool, request.args);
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
                "args": request.args,
                "answer": said,
                "by": by,
                "allowed": request.words,
                "call": request.call.as_str(),
            });
            let reason = Reason::or_none(&request.words);
            let id = w.add(run, WorkKind::Approval, &words, &reason, &props)?;
            if let Some(last) = st.last {
                w.link(last, WorkLink::LedTo, &WorkTarget::Work(id), &reason)?;
            }
            if matches!(answer, Asked::Allowed(_) | Asked::Listed(_)) {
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
            let words = match result {
                Ok(_) => format!("Ran {}({})", call.name, call.args),
                Err(f) => format!(
                    "Ran {}({}), which failed: {}",
                    call.name, call.args, f.message
                ),
            };
            let props = json!({
                "tool": call.name,
                "args": call.args,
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

    /// How the run ended: its outcome node, led to by its last step, with its delivery's verification.
    pub(crate) fn outcome(
        &self,
        store: &ProjectStore,
        run: &str,
        outcome: &Outcome,
    ) -> cc_graph::Result<WorkId> {
        let w = WorkGraph::new(store)?;
        let st = self.lock();
        let ending = key_of(&outcome.ending());
        let mut props = json!({ "ending": ending });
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
        }
        let reason = Reason::or_none(&format!("the run ended: {}", ending.replace('_', " ")));
        let id = w.add(run, WorkKind::Outcome, &outcome.words(), &reason, &props)?;
        if let Some(last) = st.last {
            w.link(last, WorkLink::LedTo, &WorkTarget::Work(id), &reason)?;
        }
        Ok(id)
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
