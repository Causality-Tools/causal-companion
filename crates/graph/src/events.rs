//! The same event told by several documents: candidate pairs found by rule (similar names, close dates,
//! shared neighbours such as the same decider or cause), each put to a yes-or-no judge the caller passes
//! in — a local System One decision model first (ADR 0054), or a chat model. Above the confidence line
//! the pair is joined by `SAME_AS` with both sources as evidence; below it the pair is listed as unsure
//! for the person. Every judgement is remembered, so a second pass asks nothing again, and an undone
//! link is never made again. Never across kinds: only events are paired.

use crate::identity::{canonical_in, class_in, undone_reason};
use crate::{
    EvidenceOf, Graph, NewEdge, NewEvidence, Node, NodeId, Reason, Result, SameAs, node_from,
    normalise,
};
use cc_catalogue::Entry;
use std::collections::{BTreeMap, BTreeSet};

/// The question each pair is put, worded for a System One yes-or-no (`noul`) and readable by a chat
/// model. The state it is asked about is "A: … B: …" with the two summaries.
pub const EVENT_QUESTION: &str = "A and B each describe an event from the project's documents. Do they \
describe the same real event: one occurrence, told twice? Answer yes only if they are the same \
occurrence, not two similar or related events. A meeting and a decision taken at it are different \
events, and so are an event and its cause or its outcome.";

/// The confidence a "same" judgement needs before the pair is joined.
pub const DEFAULT_LINE: f64 = 0.8;

/// At or above this, System One's "different" stands and the chat model is not asked (S138, an
/// `assumption`, not yet calibrated on pplx-decider-flash).
pub const DIFFERENT_LINE: f64 = 0.6;
/// The most pairs one pass puts to the judge.
pub const DEFAULT_PAIR_CAP: usize = 30;
/// The most pairs one run judges, over all its passes: passes go on until no unjudged candidate is
/// left or this many have been judged.
pub const MAX_JUDGED_PER_RUN: usize = 200;

/// Who decided a pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DecidedBy {
    /// The one judge passed to [`Graph::join_events`].
    Judge,
    /// The System One decision model, sure enough on its own.
    SystemOne,
    /// The chat model, because System One was unsure (its answer given) or could not answer (`None`).
    ChatModel { system_one: Option<Judgement> },
}

impl DecidedBy {
    /// Plain words for a reason or a report.
    pub fn words(&self) -> String {
        match self {
            DecidedBy::Judge => "the judge".into(),
            DecidedBy::SystemOne => "System One".into(),
            DecidedBy::ChatModel {
                system_one: Some(s),
            } => format!(
                "the chat model, after System One was unsure ({} at {:.2})",
                if s.same { "same" } else { "different" },
                s.confidence
            ),
            DecidedBy::ChatModel { system_one: None } => {
                "the chat model, as System One could not answer".into()
            }
        }
    }
}

/// A judge's answer: whether the two are the same, and how sure (0 to 1) it is of that answer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Judgement {
    pub same: bool,
    pub confidence: f64,
}

/// Two events that may be one, with what the judge is shown and why they were paired.
#[derive(Debug, Clone, PartialEq)]
pub struct EventPair {
    pub a: NodeId,
    pub b: NodeId,
    pub a_summary: String,
    pub b_summary: String,
    /// Why the pair was put forward, in plain words.
    pub signals: String,
    pub score: f64,
}

/// A pair the judge was not sure enough about, listed for the person to decide.
#[derive(Debug, Clone, PartialEq)]
pub struct UnsurePair {
    pub a: NodeId,
    pub b: NodeId,
    pub same: bool,
    pub confidence: f64,
}

/// What one event-identity pass did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventIdentityReport {
    /// Pairs put forward over all passes (each pass after its cap, before skipping ones joined meanwhile).
    pub candidates: usize,
    pub judged: usize,
    pub linked: Vec<SameAs>,
    pub unsure: Vec<UnsurePair>,
    /// Pairs the judge could not answer, with its words; they are asked again next time.
    pub failures: Vec<String>,
    /// Passes run.
    pub passes: usize,
    /// Pairs decided by System One alone, and by the chat model (with the mixed judge).
    pub by_system_one: usize,
    pub by_chat: usize,
    /// The run stopped at [`MAX_JUDGED_PER_RUN`] with candidates still waiting.
    pub stopped_at_cap: bool,
}

const STOP: &[&str] = &[
    "the", "of", "a", "an", "to", "in", "on", "for", "and", "by", "at", "with", "from", "its",
    "his", "her", "their", "new",
];

fn tokens(name: &str) -> Vec<String> {
    normalise(name)
        .split(' ')
        .filter(|w| w.chars().count() > 1 && !STOP.contains(w))
        .map(str::to_string)
        .collect()
}

/// Two words agree when they are equal or share their first six letters ("postponement", "postponed").
fn agree(a: &str, b: &str) -> bool {
    a == b
        || (a.chars().count() >= 6
            && b.chars().count() >= 6
            && a.chars().take(6).eq(b.chars().take(6)))
}

/// The share of the shorter name's words found in the other (0 to 1).
fn name_overlap(a: &[String], b: &[String]) -> f64 {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.is_empty() {
        return 0.0;
    }
    let hits = short
        .iter()
        .filter(|w| long.iter().any(|v| agree(w, v)))
        .count();
    hits as f64 / short.len() as f64
}

/// A day number for `YYYY-MM-DD`, close enough to compare dates a week apart.
fn day(date: &str) -> Option<i64> {
    let mut p = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, d) = (p.next()??, p.next()??, p.next()??);
    Some(y * 372 + m * 31 + d)
}

fn ordered(a: &NodeId, b: &NodeId) -> (String, String) {
    if a.as_str() <= b.as_str() {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

/// Joining `a` and `b` would put two things the person said were different back into one identity.
fn rejoins_undone(tx: &cc_store::Tx<'_>, a: &NodeId, b: &NodeId) -> Result<bool> {
    let mut union = class_in(tx, a)?;
    union.extend(class_in(tx, b)?);
    let members = crate::identity::class_json(&union);
    Ok(!tx
        .rows(
            "SELECT 1 FROM graph_identity_undone
             WHERE a IN (SELECT value FROM json_each(?1)) AND b IN (SELECT value FROM json_each(?1))",
            &[members],
        )?
        .is_empty())
}

/// A judgement with its confidence kept between 0 and 1.
fn clamped(j: Judgement) -> Judgement {
    Judgement {
        same: j.same,
        confidence: if j.confidence.is_finite() {
            j.confidence.clamp(0.0, 1.0)
        } else {
            0.0
        },
    }
}

struct EventInfo {
    node: Node,
    words: Vec<String>,
    neighbours: BTreeSet<NodeId>,
    summary: String,
}

impl Graph<'_> {
    /// Pairs of events that may be one, best first, at most `cap`: not already joined, not undone,
    /// not judged before.
    pub fn event_pairs(&self, cap: usize) -> Result<Vec<EventPair>> {
        let events = self.event_infos()?;
        let judged: BTreeSet<(String, String)> = self
            .store
            .db()
            .rows("SELECT a, b FROM graph_identity_judged", &[])?
            .iter()
            .map(|r| Ok((r.text(0)?.to_string(), r.text(1)?.to_string())))
            .collect::<Result<_>>()?;
        let mut pairs = Vec::new();
        for (i, a) in events.iter().enumerate() {
            for b in &events[i + 1..] {
                let key = ordered(&a.node.id, &b.node.id);
                if judged.contains(&key) {
                    continue;
                }
                let undone = self.store.db().tx(|tx| -> Result<bool> {
                    Ok(undone_reason(tx, &a.node.id, &b.node.id)?.is_some()
                        || rejoins_undone(tx, &a.node.id, &b.node.id)?)
                })?;
                if undone {
                    continue;
                }
                let overlap = name_overlap(&a.words, &b.words);
                let shared = a.neighbours.intersection(&b.neighbours).count();
                let close = match (
                    a.node.occurred_at.as_deref().and_then(day),
                    b.node.occurred_at.as_deref().and_then(day),
                ) {
                    (Some(x), Some(y)) => (x - y).abs() <= 7,
                    _ => false,
                };
                if overlap == 0.0 && shared == 0 {
                    continue;
                }
                let score = overlap + 0.5 * shared.min(2) as f64 + if close { 0.3 } else { 0.0 };
                if score < 0.5 {
                    continue;
                }
                let mut signals = Vec::new();
                if overlap > 0.0 {
                    signals.push(format!(
                        "{:.0}% of the shorter name's words in common",
                        overlap * 100.0
                    ));
                }
                if shared > 0 {
                    signals.push(format!("{shared} linked thing(s) in common"));
                }
                if close {
                    signals.push("dates within a week".to_string());
                }
                pairs.push(EventPair {
                    a: a.node.id.clone(),
                    b: b.node.id.clone(),
                    a_summary: a.summary.clone(),
                    b_summary: b.summary.clone(),
                    signals: signals.join(", "),
                    score,
                });
            }
        }
        pairs.sort_by(|x, y| {
            y.score
                .total_cmp(&x.score)
                .then_with(|| x.a.cmp(&y.a))
                .then_with(|| x.b.cmp(&y.b))
        });
        pairs.truncate(cap);
        Ok(pairs)
    }

    /// Puts each candidate pair to `judge` and joins those judged the same above `line`, pass after
    /// pass of at most `cap` pairs, until none is left unjudged or [`MAX_JUDGED_PER_RUN`] are judged.
    pub async fn join_events(
        &self,
        judge: impl AsyncFn(&str, &str, &str) -> std::result::Result<Judgement, Entry>,
        line: f64,
        cap: usize,
    ) -> Result<EventIdentityReport> {
        let judge = &judge;
        self.join_with(
            async |q: &str, a: &str, b: &str| judge(q, a, b).await.map(|j| (j, DecidedBy::Judge)),
            line,
            cap,
        )
        .await
    }

    /// System One first (ADR 0054): its confident "no" ends a pair as different, its confident "yes"
    /// (at or above `line`) joins it, and anything in between, or no answer, goes to the chat model,
    /// whose answer then stands under the same line. Which of them decided is kept with each pair and
    /// said in each link's reason.
    pub async fn join_events_mixed(
        &self,
        system_one: impl AsyncFn(&str, &str, &str) -> std::result::Result<Judgement, Entry>,
        chat: impl AsyncFn(&str, &str, &str) -> std::result::Result<Judgement, Entry>,
        line: f64,
        cap: usize,
    ) -> Result<EventIdentityReport> {
        let (system_one, chat) = (&system_one, &chat);
        self.join_with(
            async |q: &str, a: &str, b: &str| {
                let first = system_one(q, a, b).await.ok().map(clamped);
                match first {
                    Some(s) if s.confidence >= line => Ok((s, DecidedBy::SystemOne)),
                    // A "different" System One is fairly sure of stands: the chat model joined about
                    // 9 of 28 pairs wrongly, most of them over System One's "different" (S138).
                    Some(s) if !s.same && s.confidence >= DIFFERENT_LINE => {
                        Ok((s, DecidedBy::SystemOne))
                    }
                    s => chat(q, a, b)
                        .await
                        .map(|c| (c, DecidedBy::ChatModel { system_one: s })),
                }
            },
            line,
            cap,
        )
        .await
    }

    async fn join_with(
        &self,
        judge: impl AsyncFn(&str, &str, &str) -> std::result::Result<(Judgement, DecidedBy), Entry>,
        line: f64,
        cap: usize,
    ) -> Result<EventIdentityReport> {
        let mut report = EventIdentityReport::default();
        loop {
            let left = MAX_JUDGED_PER_RUN.saturating_sub(report.judged);
            let pairs = self.event_pairs(cap.min(left).max(1))?;
            if pairs.is_empty() {
                break;
            }
            if left == 0 {
                report.stopped_at_cap = true;
                break;
            }
            report.passes += 1;
            report.candidates += pairs.len();
            let judged_before = report.judged;
            for p in pairs {
                self.judge_pair(&p, &judge, line, &mut report).await?;
            }
            if report.judged == judged_before {
                // Only failures this pass: they are asked again next run, not again now.
                break;
            }
        }
        Ok(report)
    }

    async fn judge_pair(
        &self,
        p: &EventPair,
        judge: &impl AsyncFn(&str, &str, &str) -> std::result::Result<(Judgement, DecidedBy), Entry>,
        line: f64,
        report: &mut EventIdentityReport,
    ) -> Result<()> {
        let skip = self.store.db().tx(|tx| -> Result<bool> {
            Ok(class_in(tx, &p.a)?.contains(&p.b) || rejoins_undone(tx, &p.a, &p.b)?)
        })?;
        if skip {
            return Ok(());
        }
        let (j, by) = match judge(EVENT_QUESTION, &p.a_summary, &p.b_summary).await {
            Ok((j, by)) => (clamped(j), by),
            Err(e) => {
                report
                    .failures
                    .push(format!("{} / {}: {}", p.a, p.b, e.message));
                return Ok(());
            }
        };
        report.judged += 1;
        match by {
            DecidedBy::SystemOne => report.by_system_one += 1,
            DecidedBy::ChatModel { .. } => report.by_chat += 1,
            DecidedBy::Judge => {}
        }
        let (x, y) = ordered(&p.a, &p.b);
        self.store.db().exec(
            "INSERT INTO graph_identity_judged (a, b, same, confidence, judged_by) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (a, b) DO UPDATE SET same = excluded.same, confidence = excluded.confidence,
                 judged_by = excluded.judged_by, judged_at = datetime('now')",
            &[
                x.into(),
                y.into(),
                j.same.into(),
                j.confidence.into(),
                by.words().into(),
            ],
        )?;
        let unsure = || UnsurePair {
            a: p.a.clone(),
            b: p.b.clone(),
            same: j.same,
            confidence: j.confidence,
        };
        if j.confidence < line {
            report.unsure.push(unsure());
            return Ok(());
        }
        if !j.same {
            return Ok(());
        }
        let mut evidence = self.quotes_for(&p.a)?;
        evidence.extend(self.quotes_for(&p.b)?);
        if evidence.is_empty() {
            report.unsure.push(unsure());
            return Ok(());
        }
        let (na, nb) = (
            self.node(&p.a)?.map(|n| n.name).unwrap_or_default(),
            self.node(&p.b)?.map(|n| n.name).unwrap_or_default(),
        );
        let reason = format!(
            "judged the same event by {}: \"{na}\" and \"{nb}\" (confidence {:.2}; {})",
            by.words(),
            j.confidence,
            p.signals
        );
        self.add_edge(NewEdge {
            from: p.a.clone(),
            kind: "SAME_AS".into(),
            to: p.b.clone(),
            reason: Reason::new(reason.clone())?,
            deterministic: false,
            evidence,
        })?;
        report.linked.push(SameAs {
            from: p.a.clone(),
            to: p.b.clone(),
            reason,
        });
        Ok(())
    }

    /// One quote for a node: its own evidence, else the evidence of its first edge.
    fn quotes_for(&self, id: &NodeId) -> Result<Vec<NewEvidence>> {
        let mut ev = self.evidence(&EvidenceOf::Node(id.clone()))?;
        if ev.is_empty()
            && let Some(nb) = self.neighbourhood(id, &[], 1)?.items.first()
        {
            ev = self.evidence(&EvidenceOf::Edge {
                from: nb.edge.from.clone(),
                kind: nb.edge.kind.clone(),
                to: nb.edge.to.clone(),
            })?;
        }
        Ok(ev
            .into_iter()
            .take(1)
            .map(|e| NewEvidence {
                doc_id: e.doc_id,
                start: e.start,
                end: e.end,
                snippet: e.snippet,
            })
            .collect())
    }

    /// Every event that stands for its identity, with its words, neighbours and the summary a judge reads.
    fn event_infos(&self) -> Result<Vec<EventInfo>> {
        let rows = self.store.db().rows(
            &format!(
                "SELECT {} FROM graph_node n WHERE n.type = 'EVENT' ORDER BY n.id",
                crate::NODE_COLS
            ),
            &[],
        )?;
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for r in &rows {
            let node = node_from(r)?;
            let canon = self
                .store
                .db()
                .tx(|tx| canonical_in(tx, &class_in(tx, &node.id)?))?;
            // One event per identity: the node that stands for it.
            if canon != node.id || !seen.insert(canon.clone()) {
                continue;
            }
            let walk = self.neighbourhood(&node.id, &[], 12)?;
            let mut neighbours = BTreeSet::new();
            let mut links: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for nb in &walk.items {
                let c = self
                    .store
                    .db()
                    .tx(|tx| canonical_in(tx, &class_in(tx, &nb.node.id)?))?;
                neighbours.insert(c);
                let label = match (nb.direction, nb.edge.kind.as_str()) {
                    (crate::Direction::In, "DECIDED") => "decided by",
                    (crate::Direction::In, "CAUSED" | "CONTRIBUTED_TO") => "caused by",
                    (crate::Direction::Out, "CAUSED" | "CONTRIBUTED_TO") => "led to",
                    _ => "linked to",
                };
                links
                    .entry(label.to_string())
                    .or_default()
                    .push(nb.node.name.clone());
            }
            let quote = self
                .evidence(&EvidenceOf::Node(node.id.clone()))?
                .into_iter()
                .next()
                .map(|e| format!(" Source says: \"{}\".", e.snippet))
                .unwrap_or_default();
            let date = match (&node.occurred_at, node.date_inferred) {
                (Some(d), false) => format!(" Date: {d}."),
                (Some(d), true) => format!(" Date: {d} (the document's date)."),
                (None, _) => String::new(),
            };
            let links = links
                .iter()
                .map(|(k, v)| format!(" {k}: {}.", v.join("; ")))
                .collect::<String>();
            let summary = format!("\"{}\".{date}{links}{quote}", node.name);
            out.push(EventInfo {
                words: tokens(&node.name),
                node,
                neighbours,
                summary,
            });
        }
        Ok(out)
    }
}
