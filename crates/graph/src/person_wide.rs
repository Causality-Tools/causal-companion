//! The person-wide graph (S048): what the person's Shared projects know, brought together in the
//! person's own file. Each Shared project's things, links and evidence are copied in with the project
//! they came from; a project marked Private, or deleted, takes its own back out. The same person or
//! organisation in two projects is put forward when their names meet after normalisation, and asked of
//! a yes-or-no judge the caller passes in (System One, ADR 0054): at or above the line the two are
//! joined by a same-as link whose reason holds the probability and what matched; below it the pair is
//! listed for the person, unless the judge was fairly sure they are different, when it is kept and not
//! listed. A join never makes two things of one project one that the project itself holds apart: such
//! a pair is listed instead. A link can be undone, and an undone pair is never put forward again: only
//! a digest of it is kept, so nothing readable of a project stays once it has left.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Causal-Graph.md (the person-wide graph).

use crate::identity::bare_name;
use crate::{
    EDGE_COLS, EV_COLS, Edge, Evidence, Graph, GraphError, NODE_COLS, Node, NodeId, Result,
    edge_from, evidence_from, name_key, node_from, normalise,
};
use cc_catalogue::Entry;
use cc_store::{Migrations, PersonStore, Row, Tx, Val};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// The person-wide graph's migrations on the person's file, run by [`PersonWide::open`]. Append a
/// step; never edit one.
pub const PERSON_WIDE_MIGRATIONS: Migrations = (
    "person_wide",
    &[
        "CREATE TABLE pw_node (
            project TEXT NOT NULL CHECK (length(project) > 0),
            id TEXT NOT NULL,
            type TEXT NOT NULL CHECK (length(type) > 0),
            apex TEXT NOT NULL CHECK (length(apex) > 0),
            name TEXT NOT NULL CHECK (length(trim(name)) > 0),
            occurred_at TEXT,
            props TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(props)),
            date_inferred INTEGER NOT NULL DEFAULT 0 CHECK (date_inferred IN (0, 1)),
            PRIMARY KEY (project, id)
        );
        CREATE TABLE pw_alias (
            project TEXT NOT NULL,
            node_id TEXT NOT NULL,
            alias TEXT NOT NULL CHECK (length(trim(alias)) > 0),
            PRIMARY KEY (project, node_id, alias)
        );
        CREATE TABLE pw_evidence (
            project TEXT NOT NULL,
            id TEXT NOT NULL,
            doc_id TEXT NOT NULL,
            start_char INTEGER NOT NULL,
            end_char INTEGER NOT NULL,
            snippet TEXT NOT NULL,
            PRIMARY KEY (project, id)
        );
        CREATE TABLE pw_node_evidence (
            project TEXT NOT NULL,
            node_id TEXT NOT NULL,
            evidence_id TEXT NOT NULL,
            PRIMARY KEY (project, node_id, evidence_id)
        );
        CREATE TABLE pw_edge (
            project TEXT NOT NULL,
            from_id TEXT NOT NULL,
            type TEXT NOT NULL CHECK (length(type) > 0),
            to_id TEXT NOT NULL,
            reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
            deterministic INTEGER NOT NULL DEFAULT 0 CHECK (deterministic IN (0, 1)),
            evidence_ids TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(evidence_ids)),
            PRIMARY KEY (project, from_id, type, to_id)
        );
        CREATE INDEX pw_edge_to ON pw_edge (project, to_id);
        CREATE TABLE pw_same_as (
            a_project TEXT NOT NULL,
            a_id TEXT NOT NULL,
            b_project TEXT NOT NULL,
            b_id TEXT NOT NULL,
            reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
            probability REAL CHECK (probability IS NULL OR (probability >= 0 AND probability <= 1)),
            made_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (a_project, a_id, b_project, b_id),
            CHECK (a_project <> b_project)
        );
        CREATE TABLE pw_unsure (
            a_project TEXT NOT NULL,
            a_id TEXT NOT NULL,
            b_project TEXT NOT NULL,
            b_id TEXT NOT NULL,
            probability REAL NOT NULL CHECK (probability >= 0 AND probability <= 1),
            matched TEXT NOT NULL,
            judged_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (a_project, a_id, b_project, b_id),
            CHECK (a_project <> b_project)
        );
        CREATE TABLE pw_undone (
            pair TEXT PRIMARY KEY CHECK (length(pair) = 64),
            undone_at TEXT NOT NULL DEFAULT (datetime('now'))
        );",
        // Pairs the judge could not answer, as digests: they are asked after the rest next time.
        "CREATE TABLE pw_unanswered (
            pair TEXT PRIMARY KEY CHECK (length(pair) = 64),
            times INTEGER NOT NULL DEFAULT 1 CHECK (times > 0)
        );",
    ],
);

/// The question each pair is put, worded for a System One yes-or-no (`noul`). The state it is asked
/// about is "A: … B: …" with the two descriptions.
pub const PERSON_WIDE_QUESTION: &str = "A and B each describe a person or an organisation, from two \
different sets of documents. Are they one and the same in the real world? Answer yes only if they are \
the same one, not two that share a name, and not one and a part of it.";

/// The probability of "same" at or above which a pair is joined. An `assumption`: it is not yet drawn
/// from the person's labels (S021), so it is set high.
pub const PERSON_WIDE_LINE: f64 = 0.9;

/// The probability of "same" at or below which the judge is taken to say the two are different: the
/// answer is kept, so the pair is not asked again, and the pair is not listed for the person. An
/// `assumption`, the line a "different" stands at when events are joined (0.6 sure of it, S138).
pub const PERSON_WIDE_DIFFERENT_LINE: f64 = 0.4;

/// The most pairs one run puts to the judge; the rest wait for the next.
pub const PERSON_WIDE_PAIR_CAP: usize = 200;

/// The apex whose things are put forward as the same across projects: people and organisations, and
/// the overlay types that refine them.
const MERGED_APEX: &str = "IDENTITY";

/// What one project gives the person-wide graph: its things with their other names, its links, and
/// the evidence either cites.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contribution {
    pub nodes: Vec<Node>,
    pub aliases: Vec<(NodeId, String)>,
    pub edges: Vec<Edge>,
    pub evidence: Vec<Evidence>,
    /// Which evidence each thing rests on.
    pub node_evidence: Vec<(NodeId, String)>,
}

impl Graph<'_> {
    /// Everything this project's graph holds, read in one snapshot, for the person-wide graph.
    pub fn contribution(&self) -> Result<Contribution> {
        self.store.db().tx(|tx| {
            let nodes = tx
                .rows(
                    &format!("SELECT {NODE_COLS} FROM graph_node n ORDER BY n.id"),
                    &[],
                )?
                .iter()
                .map(node_from)
                .collect::<Result<Vec<_>>>()?;
            let aliases = pairs_of(&tx.rows(
                "SELECT node_id, alias FROM graph_alias ORDER BY node_id, norm_alias",
                &[],
            )?)?;
            let edges = tx
                .rows(
                    &format!(
                        "SELECT {EDGE_COLS} FROM graph_edge e ORDER BY e.from_id, e.type, e.to_id"
                    ),
                    &[],
                )?
                .iter()
                .map(|r| edge_from(r, 0))
                .collect::<Result<Vec<_>>>()?;
            // A link of one of the project's own categories (S365) is given as the shared link it
            // comes under: the category, its name and its definition stay in the project's file.
            let shared = crate::categories::shared_links(tx)?;
            let mut given: std::collections::BTreeMap<(String, String, String), Edge> =
                std::collections::BTreeMap::new();
            for mut e in edges {
                if e.kind.starts_with(crate::PROJECT_PREFIX) {
                    match shared.get(&e.kind) {
                        Some(link) => e.kind = link.clone(),
                        None => continue,
                    }
                }
                let key = (
                    e.from.as_str().to_string(),
                    e.kind.clone(),
                    e.to.as_str().to_string(),
                );
                match given.get_mut(&key) {
                    Some(there) => {
                        for id in e.evidence_ids {
                            if !there.evidence_ids.contains(&id) {
                                there.evidence_ids.push(id);
                            }
                        }
                    }
                    None => {
                        given.insert(key, e);
                    }
                }
            }
            let edges: Vec<Edge> = given.into_values().collect();
            let node_evidence = pairs_of(&tx.rows(
                "SELECT node_id, evidence_id FROM graph_node_evidence ORDER BY node_id, evidence_id",
                &[],
            )?)?;
            // Only what a thing or a link cites: a span nothing rests on is no part of the map.
            let cited: BTreeSet<&str> = node_evidence
                .iter()
                .map(|(_, e)| e.as_str())
                .chain(
                    edges
                        .iter()
                        .flat_map(|e| e.evidence_ids.iter().map(String::as_str)),
                )
                .collect();
            let evidence = tx
                .rows(
                    &format!("SELECT {EV_COLS} FROM evidence ev ORDER BY ev.id"),
                    &[],
                )?
                .iter()
                .map(evidence_from)
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .filter(|e| cited.contains(e.id.as_str()))
                .collect();
            Ok(Contribution {
                nodes,
                aliases,
                edges,
                evidence,
                node_evidence,
            })
        })
    }
}

fn pairs_of(rows: &[Row]) -> Result<Vec<(NodeId, String)>> {
    rows.iter()
        .map(|r| Ok((NodeId::from_stored(r.text(0)?), r.text(1)?.to_string())))
        .collect()
}

/// A thing in the person-wide graph: the project it came from, and its id there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PwRef {
    pub project: String,
    pub id: NodeId,
}

impl PwRef {
    pub fn new(project: impl Into<String>, id: NodeId) -> Self {
        Self {
            project: project.into(),
            id,
        }
    }
}

/// A thing as the person-wide graph holds it, with its provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PwNode {
    pub at: PwRef,
    pub kind: String,
    pub name: String,
}

/// A link of the person-wide graph, with the project it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct PwEdge {
    pub project: String,
    pub edge: Edge,
}

/// Two things in two projects joined as the same.
#[derive(Debug, Clone, PartialEq)]
pub struct PwSameAs {
    pub a: PwNode,
    pub b: PwNode,
    /// Who joined them, the probability and what matched.
    pub reason: String,
    /// The judge's probability that they are the same; none when the person joined them unasked.
    pub probability: Option<f64>,
}

/// A pair the judge was not sure enough of, listed for the person to confirm or reject.
#[derive(Debug, Clone, PartialEq)]
pub struct PwUnsure {
    pub a: PwNode,
    pub b: PwNode,
    pub probability: f64,
    /// What matched in their names.
    pub matched: String,
    /// Two things of one project that joining the pair would also make one, though that project
    /// holds them as two: why a pair the judge was sure of is listed and not joined. Empty otherwise.
    pub apart: Vec<(PwNode, PwNode)>,
}

/// Two things that may be one, with what the judge is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct PwPair {
    pub a: PwNode,
    pub b: PwNode,
    pub a_summary: String,
    pub b_summary: String,
    pub matched: String,
}

/// How much of one project the person-wide graph holds, or was given, or gave back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PwCounts {
    pub nodes: usize,
    pub edges: usize,
    pub evidence: usize,
}

/// What one pass over the candidate pairs did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PwReport {
    pub judged: usize,
    pub linked: Vec<PwSameAs>,
    pub unsure: Vec<PwUnsure>,
    /// Pairs the judge was fairly sure are different: kept, not listed, and not asked again.
    pub different: usize,
    /// Pairs the judge could not answer, with its words; they are asked again next time, after
    /// the rest.
    pub failures: Vec<String>,
    /// Pairs past the cap, or left when the pass was stopped, for the next pass.
    pub waiting: usize,
    /// The pass was stopped before every pair was asked.
    pub stopped: bool,
}

/// What became of one judged pair.
#[derive(Debug, Clone, PartialEq)]
pub enum PwDecided {
    Joined(PwSameAs),
    /// Listed for the person: the judge was not sure enough, or the join would make two things of
    /// one project one ([`PwUnsure::apart`]).
    Unsure(PwUnsure),
    /// The judge was fairly sure they are different: kept, and not listed.
    Different,
}

/// What became of the person's "these two are different".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PwUndone {
    /// A join between the two was undone, or a listed pair rejected; the pair is remembered.
    Ended,
    /// Nothing joined or listed the two; the pair is remembered all the same.
    Remembered,
    /// The two are one through other things, given in order from the first to the second: nothing
    /// was changed, since parting them means parting one of the joins on the way.
    StillOne(Vec<PwNode>),
}

/// The person-wide graph, over the person's file.
pub struct PersonWide<'s> {
    store: &'s PersonStore,
}

fn ordered<'a>(a: &'a PwRef, b: &'a PwRef) -> (&'a PwRef, &'a PwRef) {
    if a <= b { (a, b) } else { (b, a) }
}

/// The digest an undone pair is remembered by: nothing of either project can be read back from it.
fn pair_digest(a: &PwRef, b: &PwRef) -> String {
    let (x, y) = ordered(a, b);
    let mut h = Sha256::new();
    for part in [&x.project, x.id.as_str(), &y.project, y.id.as_str()] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    hex::encode(h.finalize())
}

fn pair_params(a: &PwRef, b: &PwRef) -> [Val; 4] {
    let (x, y) = ordered(a, b);
    [
        x.project.as_str().into(),
        x.id.as_str().into(),
        y.project.as_str().into(),
        y.id.as_str().into(),
    ]
}

fn count(tx: &Tx<'_>, table: &str, project: &str) -> Result<usize> {
    let rows = tx.rows(
        &format!("SELECT count(*) FROM {table} WHERE project = ?"),
        &[project.into()],
    )?;
    Ok(rows
        .first()
        .map(|r| r.int(0))
        .transpose()?
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0))
}

fn counts(tx: &Tx<'_>, project: &str) -> Result<PwCounts> {
    Ok(PwCounts {
        nodes: count(tx, "pw_node", project)?,
        edges: count(tx, "pw_edge", project)?,
        evidence: count(tx, "pw_evidence", project)?,
    })
}

const CONTRIBUTED: &[&str] = &[
    "pw_node",
    "pw_alias",
    "pw_evidence",
    "pw_node_evidence",
    "pw_edge",
];

fn node_in(tx: &Tx<'_>, at: &PwRef) -> Result<Option<PwNode>> {
    tx.rows(
        "SELECT type, name FROM pw_node WHERE project = ? AND id = ?",
        &[at.project.as_str().into(), at.id.as_str().into()],
    )?
    .first()
    .map(|r| -> Result<PwNode> {
        Ok(PwNode {
            at: at.clone(),
            kind: r.text(0)?.to_string(),
            name: r.text(1)?.to_string(),
        })
    })
    .transpose()
}

fn must_node(tx: &Tx<'_>, at: &PwRef) -> Result<PwNode> {
    node_in(tx, at)?.ok_or_else(|| GraphError::NoSuchNode(at.id.to_string()))
}

/// Which things are one: the same-as links within each project, and those across projects.
struct Classes {
    of: BTreeMap<PwRef, usize>,
    members: Vec<Vec<PwRef>>,
}

/// Every same-as link: those each project holds within itself, and those across projects.
fn same_as_links(tx: &Tx<'_>) -> Result<Vec<(PwRef, PwRef)>> {
    let mut links: Vec<(PwRef, PwRef)> = Vec::new();
    for r in &tx.rows(
        "SELECT project, from_id, to_id FROM pw_edge WHERE type = 'SAME_AS'",
        &[],
    )? {
        let p = r.text(0)?;
        links.push((
            PwRef::new(p, NodeId::from_stored(r.text(1)?)),
            PwRef::new(p, NodeId::from_stored(r.text(2)?)),
        ));
    }
    for r in &tx.rows(
        "SELECT a_project, a_id, b_project, b_id FROM pw_same_as",
        &[],
    )? {
        links.push((
            PwRef::new(r.text(0)?, NodeId::from_stored(r.text(1)?)),
            PwRef::new(r.text(2)?, NodeId::from_stored(r.text(3)?)),
        ));
    }
    Ok(links)
}

fn neighbours(links: &[(PwRef, PwRef)]) -> BTreeMap<&PwRef, Vec<&PwRef>> {
    let mut near: BTreeMap<&PwRef, Vec<&PwRef>> = BTreeMap::new();
    for (a, b) in links {
        near.entry(a).or_default().push(b);
        near.entry(b).or_default().push(a);
    }
    near
}

/// The things between `a` and `b` on the shortest chain of same-as links that joins them without
/// the link between the two themselves, in order from `a`; none when no such chain does.
fn chain_between(links: &[(PwRef, PwRef)], a: &PwRef, b: &PwRef) -> Option<Vec<PwRef>> {
    let direct = |x: &PwRef, y: &PwRef| (x == a && y == b) || (x == b && y == a);
    let near = neighbours(links);
    let mut from: BTreeMap<&PwRef, &PwRef> = BTreeMap::new();
    let mut todo = std::collections::VecDeque::from([a]);
    while let Some(x) = todo.pop_front() {
        for &y in near.get(x).into_iter().flatten() {
            if y == a || direct(x, y) || from.contains_key(y) {
                continue;
            }
            from.insert(y, x);
            if y == b {
                let (mut chain, mut at) = (Vec::new(), from[b]);
                while at != a {
                    chain.push(at.clone());
                    at = from[at];
                }
                chain.reverse();
                return Some(chain);
            }
            todo.push_back(y);
        }
    }
    None
}

impl Classes {
    fn load(tx: &Tx<'_>) -> Result<Self> {
        let links = same_as_links(tx)?;
        let near = neighbours(&links);
        let (mut of, mut members) = (BTreeMap::new(), Vec::new());
        for start in near.keys() {
            if of.contains_key(*start) {
                continue;
            }
            let (mut class, mut todo) = (Vec::new(), vec![*start]);
            while let Some(x) = todo.pop() {
                if of.insert(x.clone(), members.len()).is_some() {
                    continue;
                }
                class.push(x.clone());
                todo.extend(near.get(x).into_iter().flatten().copied());
            }
            class.sort();
            members.push(class);
        }
        Ok(Self { of, members })
    }

    /// Everything that is one with `at`, itself included, in order.
    fn class(&self, at: &PwRef) -> Vec<PwRef> {
        match self.of.get(at) {
            Some(i) => self.members[*i].clone(),
            None => vec![at.clone()],
        }
    }

    fn same(&self, a: &PwRef, b: &PwRef) -> bool {
        a == b || matches!((self.of.get(a), self.of.get(b)), (Some(x), Some(y)) if x == y)
    }
}

fn undone_pairs(tx: &Tx<'_>) -> Result<BTreeSet<String>> {
    tx.rows("SELECT pair FROM pw_undone", &[])?
        .iter()
        .map(|r| Ok(r.text(0)?.to_string()))
        .collect()
}

/// Joining `a` and `b` would put two things the person said were different into one identity.
fn rejoins_undone(classes: &Classes, undone: &BTreeSet<String>, a: &PwRef, b: &PwRef) -> bool {
    if undone.is_empty() {
        return false;
    }
    let (ca, cb) = (classes.class(a), classes.class(b));
    ca.iter()
        .any(|x| cb.iter().any(|y| undone.contains(&pair_digest(x, y))))
}

/// The things of one project that joining `a` and `b` would make one, though the project holds them
/// as two: one is already the same as `a` and the other as `b`. A project's own map decides what is
/// one within it, a merge undone there included, so no join across projects decides it instead.
fn folded(classes: &Classes, a: &PwRef, b: &PwRef) -> Vec<(PwRef, PwRef)> {
    let (ca, cb) = (classes.class(a), classes.class(b));
    ca.iter()
        .flat_map(|x| {
            cb.iter()
                .filter(move |y| y.project == x.project)
                .map(move |y| (x.clone(), y.clone()))
        })
        .collect()
}

fn folded_nodes(
    tx: &Tx<'_>,
    classes: &Classes,
    a: &PwRef,
    b: &PwRef,
) -> Result<Vec<(PwNode, PwNode)>> {
    let mut out = Vec::new();
    for (x, y) in folded(classes, a, b) {
        if let (Some(x), Some(y)) = (node_in(tx, &x)?, node_in(tx, &y)?) {
            out.push((x, y));
        }
    }
    Ok(out)
}

/// The pairs the judge could not answer, by digest, and how often.
fn unanswered_pairs(tx: &Tx<'_>) -> Result<BTreeMap<String, i64>> {
    tx.rows("SELECT pair, times FROM pw_unanswered", &[])?
        .iter()
        .map(|r| Ok((r.text(0)?.to_string(), r.int(1)?)))
        .collect()
}

fn answered(tx: &Tx<'_>, a: &PwRef, b: &PwRef) -> Result<()> {
    tx.exec(
        "DELETE FROM pw_unanswered WHERE pair = ?",
        &[pair_digest(a, b).into()],
    )?;
    Ok(())
}

fn probability_of(p: f64) -> f64 {
    if p.is_finite() {
        p.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl<'s> PersonWide<'s> {
    /// The person-wide graph in the person's file. Runs its migrations.
    pub fn open(store: &'s PersonStore) -> Result<Self> {
        store.migrate(PERSON_WIDE_MIGRATIONS)?;
        Ok(Self { store })
    }

    /// Puts `given` in place of everything `project` gave before, in one step, and says how much it
    /// now holds of it. A join or an unsure pair that rested on a thing no longer there goes with it.
    pub fn replace(&self, project: &str, given: &Contribution) -> Result<PwCounts> {
        self.overwrite_what_is_deleted()?;
        self.store.db().tx(|tx| {
            for table in CONTRIBUTED {
                tx.exec(
                    &format!("DELETE FROM {table} WHERE project = ?"),
                    &[project.into()],
                )?;
            }
            for n in &given.nodes {
                tx.exec(
                    "INSERT INTO pw_node (project, id, type, apex, name, occurred_at, props, date_inferred)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                    &[
                        project.into(),
                        n.id.as_str().into(),
                        n.kind.as_str().into(),
                        n.apex.as_str().into(),
                        n.name.as_str().into(),
                        n.occurred_at.as_deref().into(),
                        n.props.to_string().into(),
                        n.date_inferred.into(),
                    ],
                )?;
            }
            for (id, alias) in &given.aliases {
                tx.exec(
                    "INSERT OR IGNORE INTO pw_alias (project, node_id, alias) VALUES (?, ?, ?)",
                    &[project.into(), id.as_str().into(), alias.as_str().into()],
                )?;
            }
            for e in &given.evidence {
                tx.exec(
                    "INSERT INTO pw_evidence (project, id, doc_id, start_char, end_char, snippet)
                     VALUES (?, ?, ?, ?, ?, ?)",
                    &[
                        project.into(),
                        e.id.as_str().into(),
                        e.doc_id.as_str().into(),
                        e.start.into(),
                        e.end.into(),
                        e.snippet.as_str().into(),
                    ],
                )?;
            }
            for (id, evidence) in &given.node_evidence {
                tx.exec(
                    "INSERT OR IGNORE INTO pw_node_evidence (project, node_id, evidence_id) VALUES (?, ?, ?)",
                    &[project.into(), id.as_str().into(), evidence.as_str().into()],
                )?;
            }
            for e in &given.edges {
                tx.exec(
                    "INSERT INTO pw_edge (project, from_id, type, to_id, reason, deterministic, evidence_ids)
                     VALUES (?, ?, ?, ?, ?, ?, ?)",
                    &[
                        project.into(),
                        e.from.as_str().into(),
                        e.kind.as_str().into(),
                        e.to.as_str().into(),
                        e.reason.as_str().into(),
                        e.deterministic.into(),
                        serde_json::to_string(&e.evidence_ids)
                            .unwrap_or_else(|_| "[]".into())
                            .into(),
                    ],
                )?;
            }
            // What was joined or listed through a thing this reading no longer holds goes with it.
            for table in ["pw_same_as", "pw_unsure"] {
                tx.exec(
                    &format!(
                        "DELETE FROM {table} WHERE
                           (a_project = ?1 AND NOT EXISTS
                              (SELECT 1 FROM pw_node n WHERE n.project = a_project AND n.id = a_id))
                           OR (b_project = ?1 AND NOT EXISTS
                              (SELECT 1 FROM pw_node n WHERE n.project = b_project AND n.id = b_id))"
                    ),
                    &[project.into()],
                )?;
            }
            counts(tx, project)
        })
    }

    /// Takes out everything `project` gave, with every join and unsure pair that names it, and says
    /// how much that was. The digests of its undone pairs stay, so a pair the person parted is not put
    /// forward again if the project comes back.
    pub fn remove(&self, project: &str) -> Result<PwCounts> {
        self.overwrite_what_is_deleted()?;
        let had = self.store.db().tx(|tx| -> Result<PwCounts> {
            let had = counts(tx, project)?;
            for table in CONTRIBUTED {
                tx.exec(
                    &format!("DELETE FROM {table} WHERE project = ?"),
                    &[project.into()],
                )?;
            }
            for table in ["pw_same_as", "pw_unsure"] {
                tx.exec(
                    &format!("DELETE FROM {table} WHERE a_project = ?1 OR b_project = ?1"),
                    &[project.into()],
                )?;
            }
            Ok(had)
        })?;
        // The write-ahead log still holds the pages as they were before: it is written into the
        // file and emptied now. A reader in the way leaves that to the next checkpoint, so its
        // answer is not waited on as an error.
        let _ = self.store.db().rows("PRAGMA wal_checkpoint(TRUNCATE)", &[]);
        Ok(had)
    }

    /// What a project gave is deleted with the freed space overwritten, not left readable in a freed
    /// page of the person's file: a deleted project's quotes are not kept on under the person's key.
    fn overwrite_what_is_deleted(&self) -> Result<()> {
        self.store.db().rows("PRAGMA secure_delete = ON", &[])?;
        Ok(())
    }

    /// The projects it holds something of, by id, and how much of each.
    pub fn feeding(&self) -> Result<Vec<(String, PwCounts)>> {
        self.store.db().tx(|tx| {
            let mut ids = BTreeSet::new();
            for table in CONTRIBUTED {
                for r in &tx.rows(&format!("SELECT DISTINCT project FROM {table}"), &[])? {
                    ids.insert(r.text(0)?.to_string());
                }
            }
            ids.into_iter()
                .map(|id| {
                    let c = counts(tx, &id)?;
                    Ok((id, c))
                })
                .collect()
        })
    }

    /// One thing, if a project gave it.
    pub fn node(&self, at: &PwRef) -> Result<Option<PwNode>> {
        self.store.db().tx(|tx| node_in(tx, at))
    }

    /// The things called `name`, by their own name or another the source gives, in every project that
    /// feeds the graph.
    pub fn named(&self, name: &str) -> Result<Vec<PwNode>> {
        let key = name_key(name);
        if key.is_empty() {
            return Ok(Vec::new());
        }
        let mut found = BTreeMap::new();
        self.store.db().tx(|tx| -> Result<()> {
            for r in &tx.rows(
                "SELECT n.project, n.id, n.type, n.name, a.alias FROM pw_node n
                 LEFT JOIN pw_alias a ON a.project = n.project AND a.node_id = n.id
                 ORDER BY n.project, n.id",
                &[],
            )? {
                let at = PwRef::new(r.text(0)?, NodeId::from_stored(r.text(1)?));
                let (kind, name) = (r.text(2)?, r.text(3)?);
                if name_key(name) == key || r.opt_text(4)?.is_some_and(|a| name_key(a) == key) {
                    found.entry(at.clone()).or_insert_with(|| PwNode {
                        at,
                        kind: kind.to_string(),
                        name: name.to_string(),
                    });
                }
            }
            Ok(())
        })?;
        Ok(found.into_values().collect())
    }

    /// Who is the same as whom, within and across projects: everything joined to `at`, itself included.
    pub fn identity(&self, at: &PwRef) -> Result<Vec<PwRef>> {
        self.store.db().tx(|tx| Ok(Classes::load(tx)?.class(at)))
    }

    /// Every link that touches `at` or anything that is the same as it, each with its project; the
    /// same-as links themselves are left out.
    pub fn links_of(&self, at: &PwRef) -> Result<Vec<PwEdge>> {
        self.store.db().tx(|tx| {
            let mut out = Vec::new();
            for member in Classes::load(tx)?.class(at) {
                for r in &tx.rows(
                    &format!(
                        "SELECT {EDGE_COLS} FROM pw_edge e
                         WHERE e.project = ?1 AND (e.from_id = ?2 OR e.to_id = ?2) AND e.type <> 'SAME_AS'
                         ORDER BY e.from_id, e.type, e.to_id"
                    ),
                    &[member.project.as_str().into(), member.id.as_str().into()],
                )? {
                    out.push(PwEdge {
                        project: member.project.clone(),
                        edge: edge_from(r, 0)?,
                    });
                }
            }
            Ok(out)
        })
    }

    /// The evidence a project gave, by id, in the order asked; an id it did not give is left out.
    pub fn evidence(&self, project: &str, ids: &[String]) -> Result<Vec<Evidence>> {
        let mut out = Vec::new();
        for id in ids {
            let rows = self.store.db().rows(
                &format!("SELECT {EV_COLS} FROM pw_evidence ev WHERE ev.project = ? AND ev.id = ?"),
                &[project.into(), id.as_str().into()],
            )?;
            if let Some(r) = rows.first() {
                out.push(evidence_from(r)?);
            }
        }
        Ok(out)
    }

    /// The pairs to put to the judge, at most `cap`, and how many more wait: two things of one kind in
    /// two projects whose names meet after normalisation (the name, another name the source gives, or
    /// the name without a title or a company suffix), not already one, not judged before, and not
    /// undone. A pair the judge could not answer before comes after the rest, the oftener the later,
    /// so it never keeps another from being asked.
    pub fn pairs(&self, cap: usize) -> Result<(Vec<PwPair>, usize)> {
        self.store.db().tx(|tx| {
            // Each thing's keys, and how each was come by.
            let mut things: BTreeMap<PwRef, (String, String, BTreeMap<String, &'static str>)> =
                BTreeMap::new();
            for r in &tx.rows(
                "SELECT project, id, type, name FROM pw_node WHERE apex = ? ORDER BY project, id",
                &[MERGED_APEX.into()],
            )? {
                let (kind, name) = (r.text(2)?.to_string(), r.text(3)?.to_string());
                let mut keys = BTreeMap::new();
                keys.insert(name_key(&name), "the name");
                keys.entry(bare_name(&name))
                    .or_insert("the name without its title or company suffix");
                things.insert(
                    PwRef::new(r.text(0)?, NodeId::from_stored(r.text(1)?)),
                    (kind, name, keys),
                );
            }
            for r in &tx.rows("SELECT project, node_id, alias FROM pw_alias", &[])? {
                let at = PwRef::new(r.text(0)?, NodeId::from_stored(r.text(1)?));
                if let Some((_, _, keys)) = things.get_mut(&at) {
                    keys.entry(name_key(r.text(2)?)).or_insert("another name");
                }
            }
            let mut by_key: BTreeMap<(&str, &str), Vec<(&PwRef, &'static str)>> = BTreeMap::new();
            for (at, (kind, _, keys)) in &things {
                for (key, how) in keys {
                    if !key.is_empty() {
                        by_key
                            .entry((kind.as_str(), key.as_str()))
                            .or_default()
                            .push((at, how));
                    }
                }
            }
            let (classes, undone) = (Classes::load(tx)?, undone_pairs(tx)?);
            let listed: BTreeSet<(PwRef, PwRef)> = tx
                .rows(
                    "SELECT a_project, a_id, b_project, b_id FROM pw_unsure",
                    &[],
                )?
                .iter()
                .map(|r| {
                    Ok((
                        PwRef::new(r.text(0)?, NodeId::from_stored(r.text(1)?)),
                        PwRef::new(r.text(2)?, NodeId::from_stored(r.text(3)?)),
                    ))
                })
                .collect::<Result<_>>()?;
            let mut found: BTreeMap<(&PwRef, &PwRef), String> = BTreeMap::new();
            for ((_, key), holders) in &by_key {
                for (i, &(a, how_a)) in holders.iter().enumerate() {
                    for &(b, how_b) in &holders[i + 1..] {
                        if a.project == b.project {
                            continue;
                        }
                        let (x, y) = ordered(a, b);
                        if classes.same(x, y)
                            || listed.contains(&(x.clone(), y.clone()))
                            || undone.contains(&pair_digest(x, y))
                            || rejoins_undone(&classes, &undone, x, y)
                        {
                            continue;
                        }
                        let matched = if how_a == how_b && how_a == "the name" {
                            format!("the name \"{key}\"")
                        } else {
                            let (hx, hy) = if a == x {
                                (how_a, how_b)
                            } else {
                                (how_b, how_a)
                            };
                            format!("\"{key}\", {hx} of the first and {hy} of the second")
                        };
                        found.entry((x, y)).or_insert(matched);
                    }
                }
            }
            let waiting = found.len().saturating_sub(cap);
            let unanswered = unanswered_pairs(tx)?;
            let mut found: Vec<_> = found.into_iter().collect();
            found.sort_by_key(|((a, b), _)| {
                unanswered.get(&pair_digest(a, b)).copied().unwrap_or(0)
            });
            let mut pairs = Vec::new();
            for ((a, b), matched) in found.into_iter().take(cap) {
                let node = |at: &PwRef| {
                    let (kind, name, _) = &things[at];
                    PwNode {
                        at: at.clone(),
                        kind: kind.clone(),
                        name: name.clone(),
                    }
                };
                pairs.push(PwPair {
                    a_summary: describe(tx, a)?,
                    b_summary: describe(tx, b)?,
                    a: node(a),
                    b: node(b),
                    matched,
                });
            }
            Ok((pairs, waiting))
        })
    }

    /// Keeps the judge's answer on one pair: at or above `line` the two are joined, with the
    /// probability and what matched in the reason; below it the pair is listed for the person, or,
    /// at or below [`PERSON_WIDE_DIFFERENT_LINE`], kept as different and not listed. A join that
    /// would make two things of one project one, which that project holds as two, is not made: the
    /// pair is listed, saying which two. Nothing is kept, and nothing returned, for a pair that
    /// became one meanwhile or was undone.
    pub fn decide(
        &self,
        pair: &PwPair,
        probability: f64,
        by: &str,
        line: f64,
    ) -> Result<Option<PwDecided>> {
        let probability = probability_of(probability);
        let (a, b) = (&pair.a.at, &pair.b.at);
        self.store.db().tx(|tx| {
            let (classes, undone) = (Classes::load(tx)?, undone_pairs(tx)?);
            if classes.same(a, b)
                || undone.contains(&pair_digest(a, b))
                || rejoins_undone(&classes, &undone, a, b)
                || node_in(tx, a)?.is_none()
                || node_in(tx, b)?.is_none()
            {
                return Ok(None);
            }
            answered(tx, a, b)?;
            let apart = if probability < line {
                Vec::new()
            } else {
                folded_nodes(tx, &classes, a, b)?
            };
            let mut params = pair_params(a, b).to_vec();
            if probability < line || !apart.is_empty() {
                params.extend([probability.into(), pair.matched.as_str().into()]);
                tx.exec(
                    "INSERT INTO pw_unsure (a_project, a_id, b_project, b_id, probability, matched)
                     VALUES (?, ?, ?, ?, ?, ?)
                     ON CONFLICT (a_project, a_id, b_project, b_id) DO UPDATE SET
                         probability = excluded.probability, matched = excluded.matched,
                         judged_at = datetime('now')",
                    &params,
                )?;
                if probability < line && probability <= PERSON_WIDE_DIFFERENT_LINE {
                    return Ok(Some(PwDecided::Different));
                }
                return Ok(Some(PwDecided::Unsure(PwUnsure {
                    a: pair.a.clone(),
                    b: pair.b.clone(),
                    probability,
                    matched: pair.matched.clone(),
                    apart,
                })));
            }
            let reason = format!(
                "judged the same {} by {by}: \"{}\" and \"{}\" (probability {probability:.2}; matched on {})",
                pair.a.kind.to_lowercase(),
                pair.a.name,
                pair.b.name,
                pair.matched
            );
            params.extend([reason.as_str().into(), probability.into()]);
            tx.exec(
                "INSERT INTO pw_same_as (a_project, a_id, b_project, b_id, reason, probability)
                 VALUES (?, ?, ?, ?, ?, ?)",
                &params,
            )?;
            Ok(Some(PwDecided::Joined(PwSameAs {
                a: pair.a.clone(),
                b: pair.b.clone(),
                reason,
                probability: Some(probability),
            })))
        })
    }

    /// Puts each candidate pair to `judge`, which gives the probability that the two are the same,
    /// and keeps each answer ([`PersonWide::decide`]). A pair the judge cannot answer is asked again
    /// next time, after the rest. `by` names the judge in each join's reason. `stop` is asked before
    /// each pair: once it says yes no more are asked, and the rest wait for the next pass.
    pub async fn join(
        &self,
        judge: impl AsyncFn(&str, &str, &str) -> std::result::Result<f64, Entry>,
        by: &str,
        line: f64,
        cap: usize,
        stop: impl Fn() -> bool,
    ) -> Result<PwReport> {
        let (pairs, waiting) = self.pairs(cap)?;
        let mut report = PwReport {
            waiting,
            ..PwReport::default()
        };
        let total = pairs.len();
        for (i, p) in pairs.into_iter().enumerate() {
            if stop() {
                report.stopped = true;
                report.waiting += total - i;
                break;
            }
            let probability = match judge(PERSON_WIDE_QUESTION, &p.a_summary, &p.b_summary).await {
                Ok(probability) => probability,
                Err(e) => {
                    report
                        .failures
                        .push(format!("{} / {}: {}", p.a.name, p.b.name, e.message));
                    self.store.db().exec(
                        "INSERT INTO pw_unanswered (pair) VALUES (?)
                         ON CONFLICT (pair) DO UPDATE SET times = times + 1",
                        &[pair_digest(&p.a.at, &p.b.at).into()],
                    )?;
                    continue;
                }
            };
            match self.decide(&p, probability, by, line)? {
                Some(PwDecided::Joined(j)) => {
                    report.judged += 1;
                    report.linked.push(j);
                }
                Some(PwDecided::Unsure(u)) => {
                    report.judged += 1;
                    report.unsure.push(u);
                }
                Some(PwDecided::Different) => {
                    report.judged += 1;
                    report.different += 1;
                }
                None => {}
            }
        }
        Ok(report)
    }

    /// Every join across projects, in order.
    pub fn merges(&self) -> Result<Vec<PwSameAs>> {
        self.store.db().tx(|tx| {
            tx.rows(
                "SELECT a_project, a_id, b_project, b_id, reason, probability FROM pw_same_as
                 ORDER BY a_project, a_id, b_project, b_id",
                &[],
            )?
            .iter()
            .map(|r| {
                Ok(PwSameAs {
                    a: must_node(tx, &PwRef::new(r.text(0)?, NodeId::from_stored(r.text(1)?)))?,
                    b: must_node(tx, &PwRef::new(r.text(2)?, NodeId::from_stored(r.text(3)?)))?,
                    reason: r.text(4)?.to_string(),
                    probability: match r.get(5) {
                        Some(Val::Null) | None => None,
                        _ => Some(r.real(5)?),
                    },
                })
            })
            .collect()
        })
    }

    /// The pairs left for the person to confirm or reject, the likeliest first: those the judge was
    /// not sure enough of, and those it was sure of whose join would make two things of one project
    /// one ([`PwUnsure::apart`]). A pair it was fairly sure is different is not listed, nor one that
    /// has become one since through other joins.
    pub fn unsure(&self) -> Result<Vec<PwUnsure>> {
        self.store.db().tx(|tx| {
            let classes = Classes::load(tx)?;
            let mut out = Vec::new();
            for r in &tx.rows(
                "SELECT a_project, a_id, b_project, b_id, probability, matched FROM pw_unsure
                 WHERE probability > ?
                 ORDER BY probability DESC, a_project, a_id, b_project, b_id",
                &[PERSON_WIDE_DIFFERENT_LINE.into()],
            )? {
                let a = PwRef::new(r.text(0)?, NodeId::from_stored(r.text(1)?));
                let b = PwRef::new(r.text(2)?, NodeId::from_stored(r.text(3)?));
                if classes.same(&a, &b) {
                    continue;
                }
                out.push(PwUnsure {
                    apart: folded_nodes(tx, &classes, &a, &b)?,
                    a: must_node(tx, &a)?,
                    b: must_node(tx, &b)?,
                    probability: r.real(4)?,
                    matched: r.text(5)?.to_string(),
                });
            }
            Ok(out)
        })
    }

    /// How many pairs the judge was fairly sure are different: kept, so they are not asked again,
    /// and not listed. The person can still join one.
    pub fn different(&self) -> Result<usize> {
        let rows = self.store.db().rows(
            "SELECT count(*) FROM pw_unsure WHERE probability <= ?",
            &[PERSON_WIDE_DIFFERENT_LINE.into()],
        )?;
        Ok(rows
            .first()
            .map(|r| r.int(0))
            .transpose()?
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(0))
    }

    /// The person says two things in two projects are the same: they are joined, whatever the judge
    /// said, and a pair undone before is joined again. Two of different kinds, or of one project, are
    /// refused.
    pub fn confirm(&self, a: &PwRef, b: &PwRef) -> Result<PwSameAs> {
        self.store.db().tx(|tx| {
            let (na, nb) = (must_node(tx, a)?, must_node(tx, b)?);
            if a.project == b.project {
                return Err(GraphError::NotAcrossProjects);
            }
            if na.kind != nb.kind {
                return Err(GraphError::SameAsAcrossKinds(na.kind, nb.kind));
            }
            let (na, nb) = if a <= b { (na, nb) } else { (nb, na) };
            let params = pair_params(a, b).to_vec();
            let listed = tx.rows(
                "SELECT probability, matched FROM pw_unsure
                 WHERE a_project = ? AND a_id = ? AND b_project = ? AND b_id = ?",
                &params,
            )?;
            let (reason, probability) = match listed.first() {
                Some(r) => {
                    let p = r.real(0)?;
                    (
                        format!(
                            "confirmed by you: \"{}\" and \"{}\" (the judge's probability was {p:.2}; matched on {})",
                            na.name,
                            nb.name,
                            r.text(1)?
                        ),
                        Some(p),
                    )
                }
                None => (
                    format!("joined by you: \"{}\" and \"{}\"", na.name, nb.name),
                    None,
                ),
            };
            tx.exec(
                "DELETE FROM pw_unsure WHERE a_project = ? AND a_id = ? AND b_project = ? AND b_id = ?",
                &params,
            )?;
            tx.exec(
                "DELETE FROM pw_undone WHERE pair = ?",
                &[pair_digest(a, b).into()],
            )?;
            answered(tx, a, b)?;
            let mut row = params;
            row.extend([reason.as_str().into(), probability.into()]);
            tx.exec(
                "INSERT INTO pw_same_as (a_project, a_id, b_project, b_id, reason, probability)
                 VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT (a_project, a_id, b_project, b_id) DO UPDATE SET
                     reason = excluded.reason, probability = excluded.probability",
                &row,
            )?;
            Ok(PwSameAs {
                a: na,
                b: nb,
                reason,
                probability,
            })
        })
    }

    /// The person says two things in two projects are not the same: a join between them is undone, a
    /// listed pair is rejected, and the pair is remembered so it is never put forward again. Two that
    /// are one through other things stay so, and nothing is changed or remembered: the answer names
    /// what stands between them, since one of those joins is the one to part.
    pub fn undo(&self, a: &PwRef, b: &PwRef) -> Result<PwUndone> {
        if a.project == b.project {
            return Err(GraphError::NotAcrossProjects);
        }
        self.store.db().tx(|tx| {
            if let Some(chain) = chain_between(&same_as_links(tx)?, a, b) {
                let mut between = Vec::new();
                for at in &chain {
                    between.extend(node_in(tx, at)?);
                }
                return Ok(PwUndone::StillOne(between));
            }
            answered(tx, a, b)?;
            let params = pair_params(a, b).to_vec();
            let mut ended = 0;
            for table in ["pw_same_as", "pw_unsure"] {
                ended += tx.exec(
                    &format!(
                        "DELETE FROM {table}
                         WHERE a_project = ? AND a_id = ? AND b_project = ? AND b_id = ?"
                    ),
                    &params,
                )?;
            }
            tx.exec(
                "INSERT OR IGNORE INTO pw_undone (pair) VALUES (?)",
                &[pair_digest(a, b).into()],
            )?;
            Ok(if ended > 0 {
                PwUndone::Ended
            } else {
                PwUndone::Remembered
            })
        })
    }
}

/// What the judge reads of one thing: its name and kind, its other names, a few of its links and one
/// quote from its source.
fn describe(tx: &Tx<'_>, at: &PwRef) -> Result<String> {
    let node = must_node(tx, at)?;
    let who = [at.project.as_str().into(), at.id.as_str().into()];
    let names: Vec<String> = tx
        .rows(
            "SELECT alias FROM pw_alias WHERE project = ? AND node_id = ? ORDER BY alias LIMIT 5",
            &who,
        )?
        .iter()
        .map(|r| Ok(r.text(0)?.to_string()))
        .collect::<Result<_>>()?;
    let links: Vec<String> = tx
        .rows(
            "SELECT e.type, n.name, e.from_id = ?2 FROM pw_edge e
             JOIN pw_node n ON n.project = e.project
                  AND n.id = CASE WHEN e.from_id = ?2 THEN e.to_id ELSE e.from_id END
             WHERE e.project = ?1 AND (e.from_id = ?2 OR e.to_id = ?2) AND e.type <> 'SAME_AS'
             ORDER BY e.type, n.name LIMIT 6",
            &who,
        )?
        .iter()
        .map(|r| {
            let kind = normalise(r.text(0)?);
            Ok(if r.bool(2)? {
                format!("{kind} {}", r.text(1)?)
            } else {
                format!("{} {kind} it", r.text(1)?)
            })
        })
        .collect::<Result<_>>()?;
    let quote = tx
        .rows(
            "SELECT ev.snippet FROM pw_node_evidence ne
             JOIN pw_evidence ev ON ev.project = ne.project AND ev.id = ne.evidence_id
             WHERE ne.project = ? AND ne.node_id = ? ORDER BY ev.id LIMIT 1",
            &who,
        )?
        .first()
        .map(|r| r.text(0).map(|s| format!(" Source says: \"{s}\".")))
        .transpose()?
        .unwrap_or_default();
    let also = if names.is_empty() {
        String::new()
    } else {
        format!(" Also called: {}.", names.join("; "))
    };
    let links = if links.is_empty() {
        String::new()
    } else {
        format!(" Links: {}.", links.join("; "))
    };
    Ok(format!(
        "\"{}\" ({}).{also}{links}{quote}",
        node.name,
        node.kind.to_lowercase()
    ))
}

#[cfg(test)]
mod tests;
