//! The work graph (ADR 0056): the agent's own steps, the actions it took, the approvals they ran under,
//! the decisions it came from and each run's outcome, joined by edges that each say why.
//!
//! It is kept in the project's own file beside the causal graph, never inside it:
//!
//! - Its tables belong to their own owner, `work`, so the causal graph's migrations, walks and
//!   fingerprint never meet them, and a project opened only to read (one drawn on, ADR 0083) never runs,
//!   reads or writes them.
//! - It may point at the causal graph (a step `USED` a node, an edge or a span of evidence), never the
//!   reverse: no causal-graph table references a work table.
//! - Every node and every edge carries its reason; a blank one is recorded as "no reason given", never
//!   invented, and the tables refuse an empty one as [`Reason`] does.
//!
//! "Why did you change this file?" is answered by [`why_changed`], a walk over these rows: no model is
//! asked to remember.

use crate::{GraphError, Reason, Result};
use cc_store::{Migrations, ProjectStore, Row, Tx, Val};
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};

/// The work graph's own migrations, run by [`WorkGraph::new`]. Append a step; never edit one.
pub const WORK_MIGRATIONS: Migrations = (
    "work",
    &["CREATE TABLE work_node (
            id INTEGER PRIMARY KEY,
            run TEXT NOT NULL CHECK (length(trim(run)) > 0),
            kind TEXT NOT NULL CHECK (kind IN ('step', 'action', 'approval', 'decision', 'outcome')),
            words TEXT NOT NULL CHECK (length(trim(words)) > 0),
            reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
            props TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(props)),
            at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE INDEX work_node_run ON work_node (run, kind);
        CREATE TABLE work_edge (
            id INTEGER PRIMARY KEY,
            from_node INTEGER NOT NULL REFERENCES work_node (id),
            type TEXT NOT NULL
                CHECK (type IN ('LED_TO', 'USED', 'CHANGED', 'APPROVED_BY', 'DECIDED_BY')),
            to_node INTEGER REFERENCES work_node (id),
            to_kind TEXT CHECK (to_kind IN ('node', 'edge', 'evidence', 'page', 'file')),
            to_key TEXT CHECK (to_key IS NULL OR length(trim(to_key)) > 0),
            reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
            CHECK ((to_node IS NULL) <> (to_kind IS NULL)),
            CHECK ((to_kind IS NULL) = (to_key IS NULL)),
            CHECK (CASE type
                WHEN 'USED' THEN coalesce(to_kind, '') IN ('node', 'edge', 'evidence', 'page')
                WHEN 'CHANGED' THEN coalesce(to_kind, '') = 'file'
                ELSE to_node IS NOT NULL END),
            CHECK (to_node IS NULL OR to_node <> from_node)
        );
        CREATE UNIQUE INDEX work_edge_once
            ON work_edge (from_node, type, coalesce(to_node, 0), coalesce(to_kind, ''), coalesce(to_key, ''));
        CREATE INDEX work_edge_to_node ON work_edge (to_node) WHERE to_node IS NOT NULL;
        CREATE INDEX work_edge_to_key ON work_edge (to_kind, to_key) WHERE to_key IS NOT NULL;"],
);

/// The most steps a walk back from one change follows (`LED_TO`), so a long run's answer stays bounded;
/// its approvals and the steps' decisions are cited beside them.
pub const WALK_CAP: usize = 200;

/// A work-graph node's id, unique in its project's file. Shown as `w12`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkId(pub i64);

impl std::fmt::Display for WorkId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "w{}", self.0)
    }
}

/// What a work-graph node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkKind {
    /// A step of a run: its operation, role, model, host and meter.
    Step,
    /// A command run or a file or document changed, with its before and after hashes.
    Action,
    /// The person's answer to an ask: its class, who answered, and what exactly it allowed.
    Approval,
    /// A System One answer with its probabilities, or the planner's choice.
    Decision,
    /// How a run ended: its delivery and its verification.
    Outcome,
}

impl WorkKind {
    pub const ALL: [WorkKind; 5] = [
        WorkKind::Step,
        WorkKind::Action,
        WorkKind::Approval,
        WorkKind::Decision,
        WorkKind::Outcome,
    ];

    /// The kind as the table keeps it.
    pub fn key(self) -> &'static str {
        match self {
            WorkKind::Step => "step",
            WorkKind::Action => "action",
            WorkKind::Approval => "approval",
            WorkKind::Decision => "decision",
            WorkKind::Outcome => "outcome",
        }
    }

    fn of(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }
}

/// What a work-graph edge means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkLink {
    /// The far node came next because of this one.
    LedTo,
    /// This step used the far node, edge or evidence of the causal graph, or a Codex page.
    Used,
    /// This action changed the far file.
    Changed,
    /// This action ran under the far approval.
    ApprovedBy,
    /// This step's route or choice came from the far decision.
    DecidedBy,
}

impl WorkLink {
    pub const ALL: [WorkLink; 5] = [
        WorkLink::LedTo,
        WorkLink::Used,
        WorkLink::Changed,
        WorkLink::ApprovedBy,
        WorkLink::DecidedBy,
    ];

    /// The link as the table keeps it.
    pub fn key(self) -> &'static str {
        match self {
            WorkLink::LedTo => "LED_TO",
            WorkLink::Used => "USED",
            WorkLink::Changed => "CHANGED",
            WorkLink::ApprovedBy => "APPROVED_BY",
            WorkLink::DecidedBy => "DECIDED_BY",
        }
    }

    fn of(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }
}

/// What a work-graph edge points at: another of its own nodes, or something outside the work graph,
/// by its key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkTarget {
    Work(WorkId),
    /// A node of the causal graph, by its id.
    Node(String),
    /// An edge of the causal graph, by its key `from|type|to`.
    Edge(String),
    /// A span of evidence, by its key.
    Evidence(String),
    /// A Codex page, by its path.
    Page(String),
    /// A file, by its full path.
    File(String),
}

impl WorkTarget {
    fn outside(&self) -> Option<(&'static str, &str)> {
        match self {
            WorkTarget::Work(_) => None,
            WorkTarget::Node(k) => Some(("node", k)),
            WorkTarget::Edge(k) => Some(("edge", k)),
            WorkTarget::Evidence(k) => Some(("evidence", k)),
            WorkTarget::Page(k) => Some(("page", k)),
            WorkTarget::File(k) => Some(("file", k)),
        }
    }

    fn of(kind: &str, key: String) -> Option<Self> {
        Some(match kind {
            "node" => WorkTarget::Node(key),
            "edge" => WorkTarget::Edge(key),
            "evidence" => WorkTarget::Evidence(key),
            "page" => WorkTarget::Page(key),
            "file" => WorkTarget::File(key),
            _ => return None,
        })
    }

    /// The target in a word, for a refusal's words.
    fn word(&self) -> &'static str {
        match self {
            WorkTarget::Work(_) => "work-graph node",
            WorkTarget::Node(_) => "thing in the map",
            WorkTarget::Edge(_) => "link in the map",
            WorkTarget::Evidence(_) => "quoted source",
            WorkTarget::Page(_) => "casebook page",
            WorkTarget::File(_) => "file",
        }
    }
}

/// A node of the work graph, as read back.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkNode {
    pub id: WorkId,
    pub run: String,
    pub kind: WorkKind,
    /// What it was, in the person's words.
    pub words: String,
    /// Why it came about: the plan's words, the tool call's stated purpose, or "no reason given".
    pub reason: Reason,
    /// Its particulars: a step's operation, role, model, host and meter; an action's tool, path and
    /// hashes; an approval's class and what it allowed; a decision's probabilities.
    pub props: Value,
}

/// An edge of the work graph, as read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkEdge {
    pub from: WorkId,
    pub link: WorkLink,
    pub to: WorkTarget,
    pub reason: Reason,
}

/// One change to a file, and why, as the work graph records it.
#[derive(Debug, Clone, PartialEq)]
pub struct Changed {
    /// The action that changed the file.
    pub action: WorkNode,
    /// The reason on its `CHANGED` edge.
    pub reason: Reason,
    /// The approvals it ran under (`APPROVED_BY`).
    pub approvals: Vec<WorkNode>,
    /// The steps that led to it, nearest first, back to the first of its run (`LED_TO`).
    pub steps: Vec<WorkNode>,
    /// The decisions those steps came from (`DECIDED_BY`).
    pub decisions: Vec<WorkNode>,
    /// The walk stopped at [`WALK_CAP`] steps before it reached the run's first.
    pub stopped_at_cap: bool,
}

/// Every recorded change to one file, oldest first, each with what led to it.
#[derive(Debug, Clone, PartialEq)]
pub struct WhyChanged {
    pub file: String,
    pub changes: Vec<Changed>,
}

impl WhyChanged {
    /// Every node the answer cites, in the order it cites them.
    pub fn cites(&self) -> Vec<WorkId> {
        let mut out = Vec::new();
        for c in &self.changes {
            out.push(c.action.id);
            out.extend(c.approvals.iter().map(|n| n.id));
            out.extend(c.steps.iter().map(|n| n.id));
            out.extend(c.decisions.iter().map(|n| n.id));
        }
        out
    }
}

/// A project's work graph, over its own store.
pub struct WorkGraph<'s> {
    store: &'s ProjectStore,
}

const COLS: &str = "id, run, kind, words, reason, props";
const EDGE_COLS: &str = "from_node, type, to_node, to_kind, to_key, reason";

impl<'s> WorkGraph<'s> {
    /// The work graph of a project's store. Runs its migrations, so the store must be open to write.
    pub fn new(store: &'s ProjectStore) -> Result<Self> {
        store.migrate(WORK_MIGRATIONS)?;
        Ok(Self { store })
    }

    /// Adds a node of `run`, giving its id. Its words must say something.
    pub fn add(
        &self,
        run: &str,
        kind: WorkKind,
        words: &str,
        reason: &Reason,
        props: &Value,
    ) -> Result<WorkId> {
        if words.trim().is_empty() || run.trim().is_empty() {
            return Err(GraphError::EmptyName);
        }
        self.store.db().tx(|tx| -> Result<WorkId> {
            tx.exec(
                "INSERT INTO work_node (run, kind, words, reason, props) VALUES (?, ?, ?, ?, ?)",
                &[
                    run.into(),
                    kind.key().into(),
                    words.trim().into(),
                    reason.as_str().into(),
                    props.to_string().into(),
                ],
            )?;
            let r = tx.rows("SELECT last_insert_rowid()", &[])?;
            Ok(WorkId(
                r.first().map(|r| r.int(0)).transpose()?.unwrap_or(0),
            ))
        })
    }

    /// Replaces a node's particulars, such as a step's meter once its model call is done.
    pub fn set_props(&self, id: WorkId, props: &Value) -> Result<()> {
        let n = self.store.db().exec(
            "UPDATE work_node SET props = ? WHERE id = ?",
            &[props.to_string().into(), id.0.into()],
        )?;
        if n == 0 {
            return Err(GraphError::MissingEnd(id.to_string()));
        }
        Ok(())
    }

    /// Adds an edge from one of its nodes. `LED_TO`, `APPROVED_BY` and `DECIDED_BY` join two of its
    /// nodes (an approval and a decision at their far ends); `USED` points from a step into the causal
    /// graph or the Codex, and `CHANGED` from an action to a file, each named by a key that says
    /// something. Gives false when it was there already; any other row the tables refuse is an error.
    pub fn link(
        &self,
        from: WorkId,
        link: WorkLink,
        to: &WorkTarget,
        reason: &Reason,
    ) -> Result<bool> {
        self.store.db().tx(|tx| -> Result<bool> {
            let from_kind =
                kind_in(tx, from)?.ok_or_else(|| GraphError::MissingEnd(from.to_string()))?;
            let to_kind = match to {
                WorkTarget::Work(id) => {
                    if *id == from {
                        return Err(GraphError::SelfLoop);
                    }
                    Some(kind_in(tx, *id)?.ok_or_else(|| GraphError::MissingEnd(id.to_string()))?)
                }
                _ => None,
            };
            let fits = match (link, to_kind) {
                (WorkLink::LedTo, Some(_)) => true,
                (WorkLink::ApprovedBy, Some(WorkKind::Approval)) => from_kind == WorkKind::Action,
                (WorkLink::DecidedBy, Some(WorkKind::Decision)) => from_kind == WorkKind::Step,
                (WorkLink::Used, None) => {
                    from_kind == WorkKind::Step && !matches!(to, WorkTarget::File(_))
                }
                (WorkLink::Changed, None) => {
                    from_kind == WorkKind::Action && matches!(to, WorkTarget::File(_))
                }
                _ => false,
            };
            if !fits {
                return Err(GraphError::EndsNotAllowed(
                    link.key().into(),
                    from_kind.key().into(),
                    to_kind.map_or(to.word(), WorkKind::key).into(),
                ));
            }
            // A far end outside the work graph is named by its key; a blank one names nothing.
            if to.outside().is_some_and(|(_, key)| key.trim().is_empty()) {
                return Err(GraphError::EmptyName);
            }
            let (to_node, to_kind, to_key) = match (to, to.outside()) {
                (WorkTarget::Work(id), _) => (Val::Int(id.0), Val::Null, Val::Null),
                (_, Some((kind, key))) => (Val::Null, kind.into(), key.into()),
                (_, None) => (Val::Null, Val::Null, Val::Null),
            };
            // Only the same edge already there is skipped: `OR IGNORE` would also skip a row its
            // CHECKs refuse, losing it without a word.
            let n = tx.exec(
                "INSERT INTO work_edge (from_node, type, to_node, to_kind, to_key, reason)
                 VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
                &[
                    from.0.into(),
                    link.key().into(),
                    to_node,
                    to_kind,
                    to_key,
                    reason.as_str().into(),
                ],
            )?;
            Ok(n > 0)
        })
    }

    /// One node, by its id.
    pub fn node(&self, id: WorkId) -> Result<Option<WorkNode>> {
        self.store.db().tx(|tx| node_in(tx, id))
    }

    /// Every node of a run, in the order written.
    pub fn of_run(&self, run: &str) -> Result<Vec<WorkNode>> {
        self.store.db().tx(|tx| {
            tx.rows(
                &format!("SELECT {COLS} FROM work_node WHERE run = ? ORDER BY id"),
                &[run.into()],
            )?
            .iter()
            .map(node_from)
            .collect()
        })
    }

    /// The newest node of this kind in a run, if any.
    pub fn latest(&self, run: &str, kind: WorkKind) -> Result<Option<WorkNode>> {
        self.store.db().tx(|tx| {
            tx.rows(
                &format!(
                    "SELECT {COLS} FROM work_node WHERE run = ? AND kind = ? ORDER BY id DESC LIMIT 1"
                ),
                &[run.into(), kind.key().into()],
            )?
            .first()
            .map(node_from)
            .transpose()
        })
    }

    /// Every edge from a node, in the order written.
    pub fn edges_from(&self, id: WorkId) -> Result<Vec<WorkEdge>> {
        self.store.db().tx(|tx| edges_from_in(tx, id))
    }

    /// Every edge that points at a node, in the order written.
    pub fn edges_into(&self, id: WorkId) -> Result<Vec<WorkEdge>> {
        self.store.db().tx(|tx| edges_into_in(tx, id))
    }

    /// The whole work graph in one snapshot: every node of every run, and every edge of the links asked
    /// for, each in the order written. What a page built from all of a project's runs reads (S098).
    pub fn snapshot(&self, links: &[WorkLink]) -> Result<(Vec<WorkNode>, Vec<WorkEdge>)> {
        self.store.db().tx(|tx| {
            let nodes = tx
                .rows(&format!("SELECT {COLS} FROM work_node ORDER BY id"), &[])?
                .iter()
                .map(node_from)
                .collect::<Result<Vec<_>>>()?;
            if links.is_empty() {
                return Ok((nodes, Vec::new()));
            }
            let marks = vec!["?"; links.len()].join(", ");
            let keys: Vec<Val> = links.iter().map(|l| l.key().into()).collect();
            let edges = tx
                .rows(
                    &format!(
                        "SELECT {EDGE_COLS} FROM work_edge WHERE type IN ({marks}) ORDER BY id"
                    ),
                    &keys,
                )?
                .iter()
                .map(edge_from)
                .collect::<Result<Vec<_>>>()?;
            Ok((nodes, edges))
        })
    }

    /// Why a file was changed: each `CHANGED` edge to it, oldest first, followed back through its
    /// approvals (`APPROVED_BY`) and the steps that led to it (`LED_TO`), with the decisions those steps
    /// came from (`DECIDED_BY`). Read in one snapshot; no model is asked.
    pub fn why_changed(&self, file: &str) -> Result<WhyChanged> {
        self.store.db().tx(|tx| -> Result<WhyChanged> {
            let mut changes = Vec::new();
            for r in tx.rows(
                "SELECT from_node, reason FROM work_edge
                 WHERE type = 'CHANGED' AND to_kind = 'file' AND to_key = ? ORDER BY id",
                &[file.into()],
            )? {
                let id = WorkId(r.int(0)?);
                let reason = Reason::new(r.text(1)?)?;
                let Some(action) = node_in(tx, id)? else {
                    continue;
                };
                changes.push(walk_back(tx, action, reason)?);
            }
            Ok(WhyChanged {
                file: file.to_string(),
                changes,
            })
        })
    }
}

/// "Why did you change this file?", answered from a project's work graph (see
/// [`WorkGraph::why_changed`]).
pub fn why_changed(store: &ProjectStore, file: &str) -> Result<WhyChanged> {
    WorkGraph::new(store)?.why_changed(file)
}

fn walk_back(tx: &Tx<'_>, action: WorkNode, reason: Reason) -> Result<Changed> {
    let mut approvals = Vec::new();
    for e in edges_from_in(tx, action.id)? {
        if let (WorkLink::ApprovedBy, WorkTarget::Work(id)) = (e.link, &e.to)
            && let Some(n) = node_in(tx, *id)?
        {
            approvals.push(n);
        }
    }
    let mut seen = BTreeSet::from([action.id]);
    let mut queue = VecDeque::from([action.id]);
    let mut steps = Vec::new();
    let mut stopped_at_cap = false;
    'walk: while let Some(at) = queue.pop_front() {
        // The nearest first: the newest edge into a node is the step that came just before it.
        let mut into = edges_into_in(tx, at)?;
        into.reverse();
        for e in into.into_iter().filter(|e| e.link == WorkLink::LedTo) {
            if !seen.insert(e.from) {
                continue;
            }
            if steps.len() >= WALK_CAP {
                stopped_at_cap = true;
                break 'walk;
            }
            if let Some(n) = node_in(tx, e.from)? {
                steps.push(n);
                queue.push_back(e.from);
            }
        }
    }
    let mut decisions = Vec::new();
    for s in &steps {
        for e in edges_from_in(tx, s.id)? {
            if let (WorkLink::DecidedBy, WorkTarget::Work(id)) = (e.link, &e.to)
                && seen.insert(*id)
                && let Some(n) = node_in(tx, *id)?
            {
                decisions.push(n);
            }
        }
    }
    Ok(Changed {
        action,
        reason,
        approvals,
        steps,
        decisions,
        stopped_at_cap,
    })
}

fn kind_in(tx: &Tx<'_>, id: WorkId) -> Result<Option<WorkKind>> {
    Ok(tx
        .rows("SELECT kind FROM work_node WHERE id = ?", &[id.0.into()])?
        .first()
        .map(|r| r.text(0).map(WorkKind::of))
        .transpose()?
        .flatten())
}

fn node_in(tx: &Tx<'_>, id: WorkId) -> Result<Option<WorkNode>> {
    tx.rows(
        &format!("SELECT {COLS} FROM work_node WHERE id = ?"),
        &[id.0.into()],
    )?
    .first()
    .map(node_from)
    .transpose()
}

fn edges_from_in(tx: &Tx<'_>, id: WorkId) -> Result<Vec<WorkEdge>> {
    tx.rows(
        &format!("SELECT {EDGE_COLS} FROM work_edge WHERE from_node = ? ORDER BY id"),
        &[id.0.into()],
    )?
    .iter()
    .map(edge_from)
    .collect()
}

fn edges_into_in(tx: &Tx<'_>, id: WorkId) -> Result<Vec<WorkEdge>> {
    tx.rows(
        &format!("SELECT {EDGE_COLS} FROM work_edge WHERE to_node = ? ORDER BY id"),
        &[id.0.into()],
    )?
    .iter()
    .map(edge_from)
    .collect()
}

fn unreadable(what: &str) -> GraphError {
    GraphError::Store(cc_store::StoreError::Database(format!(
        "a work-graph row holds {what}"
    )))
}

fn node_from(r: &Row) -> Result<WorkNode> {
    let kind = r.text(2)?;
    Ok(WorkNode {
        id: WorkId(r.int(0)?),
        run: r.text(1)?.to_string(),
        kind: WorkKind::of(kind).ok_or_else(|| unreadable(&format!("the kind {kind}")))?,
        words: r.text(3)?.to_string(),
        reason: Reason::new(r.text(4)?)?,
        props: serde_json::from_str(r.text(5)?).unwrap_or(Value::Null),
    })
}

fn edge_from(r: &Row) -> Result<WorkEdge> {
    let link = r.text(1)?;
    let to = match (r.opt_int(2)?, r.opt_text(3)?, r.opt_text(4)?) {
        (Some(id), _, _) => WorkTarget::Work(WorkId(id)),
        (None, Some(kind), Some(key)) => WorkTarget::of(kind, key.to_string())
            .ok_or_else(|| unreadable(&format!("the target kind {kind}")))?,
        _ => return Err(unreadable("an edge with no far end")),
    };
    Ok(WorkEdge {
        from: WorkId(r.int(0)?),
        link: WorkLink::of(link).ok_or_else(|| unreadable(&format!("the link {link}")))?,
        to,
        reason: Reason::new(r.text(5)?)?,
    })
}

#[cfg(test)]
mod tests;
