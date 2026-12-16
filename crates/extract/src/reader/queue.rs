//! The queue of what to read next (S363, ADR 0126). Code holds it: the skim's cards give each part of
//! a document its signs, a plain weighted sum makes them a priority, and the caps end a reading. No
//! model orders anything here or decides when to stop.
//!
//! - **An entry is a part**: the run of passages the closer reading asks a model about in one call
//!   ([`crate::PART_CHARS`]), with its document, its text's hash, its range and the context it is
//!   read in. The same entry is never planned twice, and one already read costs nothing.
//! - **A part is low only when the skim scored every passage of it low.** A part with a passage the
//!   skim never saw is read: a skim that failed shuts nothing out.
//! - **Nothing is set aside for good.** A part not read now is kept as deferred work with its reason
//!   (`reader_deferred`), and a share of every later reading goes to what was put off, oldest first.
//! - **The floors are read first under a cap**: the parts holding a document's opening, its closing
//!   and the start of each outermost section. A repeatable sample of the low parts is read too, so
//!   what the skim would have missed can be audited.
//!
//! The weights, the caps and the shares are in one place each, all an `assumption` until arc D5
//! measures them.

use super::{Known, SURE_AT, SkimCard};
use crate::step::{ExtractError, PartPlan, Passes};
use cc_graph::Ontology;
use cc_ingest::Chunk;
use cc_store::{ProjectStore, Val};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

/// The context a map reads in. A question's reading is a context of its own.
pub const MAP: &str = "map";

/// What each sign counts for in a part's priority. A plain weighted sum (`assumption`): it is not
/// called information gain until that is defined and measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    /// How much the part is about the project's subject, or looks important.
    pub relevance: f64,
    /// The gap in what is recorded that it might close.
    pub gap: f64,
    /// That it may contradict what is recorded.
    pub contradiction: f64,
    /// That it says something not yet recorded.
    pub novelty: f64,
    /// That reading it will yield evidence: it looks causal, or worth recording.
    pub support: f64,
    /// The cost of reading it, which counts against it.
    pub cost: f64,
    /// A spread of sources: a document's best part counts whole, its next half, and so on.
    pub spread: f64,
    /// How recent its document says it is, among the documents in the queue.
    pub recency: f64,
}

/// The weights, in one place.
pub const WEIGHTS: Weights = Weights {
    relevance: 1.0,
    gap: 0.8,
    contradiction: 0.8,
    novelty: 0.6,
    support: 1.0,
    cost: 0.2,
    spread: 0.3,
    recency: 0.1,
};

/// What ends a reading. The defaults are far above an ordinary folder, which is read whole and only
/// reordered (`assumption`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    /// How far a part's need for the parts beside it is followed: a neighbour fetched for a part is
    /// depth 1, a neighbour of that neighbour depth 2.
    pub depth: u8,
    /// The most neighbours fetched in one reading.
    pub neighbours: usize,
    /// The most parts one reading asks a model about.
    pub candidates: usize,
    /// The most tokens of source text one reading sends, at four bytes a token.
    pub tokens: usize,
    /// How often a request that failed is made again within the reading.
    pub retries: u8,
    /// How long a reading goes on taking up new documents.
    pub time: Duration,
}

impl Default for Caps {
    fn default() -> Self {
        Caps {
            depth: 2,
            neighbours: 500,
            candidates: 20_000,
            tokens: 60_000_000,
            retries: 2,
            time: Duration::from_secs(8 * 60 * 60),
        }
    }
}

/// The share of a reading kept for coverage, in hundredths: of what it reads, and of its cap on parts.
pub const COVERAGE_PERCENT: usize = 10;
/// One low part in this many is read as the sample, chosen by its text's hash, so the same parts are
/// chosen every time.
pub const SAMPLE_ONE_IN: u64 = 20;
/// The tokens at which a part's cost counts whole.
const COST_WHOLE_AT: f64 = 3_000.0;

/// What the skim's cards say of a part: the most any of its passages scored, in thousandths. None,
/// or unknown, where no passage of it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signs {
    pub relevance: Option<u16>,
    pub gap: Known,
    pub contradiction: Known,
    pub novelty: Known,
    pub support: Option<u16>,
}

impl Default for Signs {
    fn default() -> Self {
        Signs {
            relevance: None,
            gap: Known::Unknown,
            contradiction: Known::Unknown,
            novelty: Known::Unknown,
            support: None,
        }
    }
}

/// One entry of the queue: a part of a document, as it would be read in one context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub doc_id: String,
    pub path: String,
    pub start: usize,
    pub end: usize,
    /// The hash of the part's own text: with its document, its revision and its range.
    pub item: String,
    /// Its place among its document's parts.
    pub seq: usize,
    /// Its text's size in tokens, at four bytes a token.
    pub tokens: usize,
    pub signs: Signs,
    /// Why it is low: the skim scored every passage of it low. None when any passage of it is not
    /// low, or was never skimmed.
    pub low: Option<String>,
    /// The skim holds a card for every passage of it.
    pub skimmed: bool,
    /// A passage of it needs the passages beside it.
    pub wants_neighbours: bool,
    /// It holds a floor: its document's opening, closing, or the start of an outermost section.
    pub floor: bool,
    /// When it was put off by an earlier reading in this context, in seconds since 1970.
    pub put_off_before: Option<i64>,
    /// Its document's own date, `YYYY-MM-DD`, where it states one.
    pub date: Option<String>,
    /// Already read in this context: nothing is asked.
    pub done: bool,
}

/// Why a part is read now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// In the order of its priority.
    Priority,
    /// It holds a floor, and the skim scored it low.
    Floor,
    /// It is low, and one of the repeatable sample.
    Sample,
    /// It is low, and a part beside it needs it.
    Neighbour,
    /// It is low, and the reading's share for coverage took it up.
    Coverage,
}

/// Why a part is not read now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutOff {
    /// The skim scored it low, in its words.
    Low(String),
    /// The reading had taken its most parts.
    Candidates,
    /// The reading had sent its most tokens.
    Tokens,
    /// The reading's time ran out before its document's turn.
    Time,
    /// The decision model was not answering, so the part was not skimmed (S372): it is not read by
    /// the chat model in the skim's place.
    Unanswered,
}

impl PutOff {
    /// A stable name, for the store and for counting.
    pub fn key(&self) -> &'static str {
        match self {
            PutOff::Low(_) => "low",
            PutOff::Candidates => "candidates",
            PutOff::Tokens => "tokens",
            PutOff::Time => "time",
            PutOff::Unanswered => "unanswered",
        }
    }

    /// In the person's words.
    pub fn words(&self) -> String {
        match self {
            PutOff::Low(why) => why.clone(),
            PutOff::Candidates => "the reading had taken as many parts as one reading takes".into(),
            PutOff::Tokens => "the reading had sent as much text as one reading sends".into(),
            PutOff::Time => "the reading's time ran out before its document's turn".into(),
            PutOff::Unanswered => {
                "the decision model was not answering, so the part was not skimmed".into()
            }
        }
    }
}

/// A part a reading takes, with its priority in thousandths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub entry: Entry,
    pub priority: i64,
    pub why: Why,
}

/// A part a reading leaves for later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deferred {
    pub entry: Entry,
    pub priority: i64,
    pub reason: PutOff,
}

/// What one reading takes, in the order it takes it, and what it leaves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub read: Vec<Planned>,
    pub deferred: Vec<Deferred>,
    /// Entries already read: nothing asked.
    pub already: usize,
    /// Neighbours a part needed that a cap refused.
    pub neighbours_refused: usize,
}

fn share(v: Option<u16>) -> f64 {
    v.map_or(0.5, |s| f64::from(s) / 1000.0)
}

fn known(k: Known) -> f64 {
    match k {
        // Neither for nor against.
        Known::Unknown => 0.5,
        Known::Scored(s) => f64::from(s) / 1000.0,
    }
}

/// A part's priority before the spread of sources and recency, which depend on the rest of the queue.
fn base(e: &Entry, w: &Weights) -> f64 {
    w.relevance * share(e.signs.relevance)
        + w.gap * known(e.signs.gap)
        + w.contradiction * known(e.signs.contradiction)
        + w.novelty * known(e.signs.novelty)
        + w.support * share(e.signs.support)
        - w.cost * (e.tokens as f64 / COST_WHOLE_AT).min(1.0)
}

/// Whether a low part is one of the repeatable sample: by its document and its text, so the same
/// parts are sampled on every reading and on every computer.
pub fn sampled(doc_id: &str, item: &str) -> bool {
    let h = Sha256::digest(format!("{doc_id}\n{item}").as_bytes());
    u64::from_be_bytes(h[..8].try_into().expect("eight bytes")) % SAMPLE_ONE_IN == 0
}

fn share_of(n: usize) -> usize {
    (n * COVERAGE_PERCENT).div_ceil(100)
}

/// Plans one reading. Pure: the same entries, caps and weights give the same plan.
///
/// Every entry not yet read is given its priority. With `put_off_low`, a low part is left for later
/// unless it holds a floor, is one of the sample, is needed by a part beside it (within the caps on
/// depth and neighbours) or is taken up by the share kept for coverage, what was put off before
/// first. Without it every part is read, the low ones last. Then the caps on parts and on tokens are
/// applied: the floors are kept first, then the coverage share of the cap for what was put off, then
/// the rest by priority.
pub fn plan(entries: Vec<Entry>, caps: &Caps, weights: &Weights, put_off_low: bool) -> Plan {
    plan_of(entries, caps, weights, put_off_low)
}

/// The plan of a reading whose decision model is not answering (S372): a part the skim holds no
/// whole card for is put off with that reason, whatever it is (a floor too), and the rest are
/// planned as ever. Nothing goes to the chat model in the skim's place.
pub fn plan_unanswered(
    entries: Vec<Entry>,
    caps: &Caps,
    weights: &Weights,
    put_off_low: bool,
) -> Plan {
    let (skimmed, not): (Vec<Entry>, Vec<Entry>) =
        entries.into_iter().partition(|e| e.done || e.skimmed);
    let mut plan = plan_of(skimmed, caps, weights, put_off_low);
    let mut seen = BTreeSet::new();
    for entry in not {
        if seen.insert((
            entry.doc_id.clone(),
            entry.item.clone(),
            entry.start,
            entry.end,
        )) {
            plan.deferred.push(Deferred {
                entry,
                priority: 0,
                reason: PutOff::Unanswered,
            });
        }
    }
    plan
}

fn plan_of(entries: Vec<Entry>, caps: &Caps, weights: &Weights, put_off_low: bool) -> Plan {
    let mut seen = BTreeSet::new();
    let mut already = 0;
    let mut open: Vec<Entry> = Vec::new();
    for e in entries {
        // No work twice: one source, revision, range and context.
        if !seen.insert((e.doc_id.clone(), e.item.clone(), e.start, e.end)) {
            continue;
        }
        if e.done {
            already += 1;
        } else {
            open.push(e);
        }
    }
    let n = open.len();
    // The priorities.
    let bases: Vec<f64> = open.iter().map(|e| base(e, weights)).collect();
    let mut by_doc: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, e) in open.iter().enumerate() {
        by_doc.entry(e.doc_id.as_str()).or_default().push(i);
    }
    let mut spread = vec![1.0; n];
    for of_doc in by_doc.values_mut() {
        of_doc.sort_by(|a, b| {
            bases[*b]
                .total_cmp(&bases[*a])
                .then(open[*a].start.cmp(&open[*b].start))
        });
        for (rank, i) in of_doc.iter().enumerate() {
            spread[*i] = 1.0 / (1.0 + rank as f64);
        }
    }
    let dates: Vec<&str> = open
        .iter()
        .filter_map(|e| e.date.as_deref())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let recency = |e: &Entry| match e.date.as_deref() {
        Some(d) if dates.len() > 1 => {
            dates.iter().position(|x| *x == d).unwrap_or(0) as f64 / (dates.len() - 1) as f64
        }
        _ => 0.5,
    };
    let priority: Vec<i64> = (0..n)
        .map(|i| {
            let p = bases[i] + weights.spread * spread[i] + weights.recency * recency(&open[i]);
            (p * 1000.0).round() as i64
        })
        .collect();
    let in_order = |a: &usize, b: &usize| {
        priority[*b]
            .cmp(&priority[*a])
            .then_with(|| open[*a].path.cmp(&open[*b].path))
            .then(open[*a].start.cmp(&open[*b].start))
    };

    // What is read, and why.
    let mut why: Vec<Option<Why>> = open
        .iter()
        .map(|e| match &e.low {
            None => Some(Why::Priority),
            Some(_) if e.floor => Some(Why::Floor),
            Some(_) if !put_off_low => Some(Why::Priority),
            Some(_) if sampled(&e.doc_id, &e.item) => Some(Why::Sample),
            Some(_) => None,
        })
        .collect();
    let mut neighbours_refused = 0;
    if put_off_low {
        // The parts beside a part that needs them, breadth first from the highest priority.
        let at: BTreeMap<(&str, usize), usize> = open
            .iter()
            .enumerate()
            .map(|(i, e)| ((e.doc_id.as_str(), e.seq), i))
            .collect();
        let mut from: Vec<usize> = (0..n)
            .filter(|i| why[*i].is_some() && open[*i].wants_neighbours)
            .collect();
        from.sort_by(in_order);
        let mut frontier: VecDeque<(usize, u8)> = from.into_iter().map(|i| (i, 0)).collect();
        let mut fetched = 0;
        while let Some((i, depth)) = frontier.pop_front() {
            let e = &open[i];
            let beside = [e.seq.checked_sub(1), e.seq.checked_add(1)];
            for seq in beside.into_iter().flatten() {
                let Some(&j) = at.get(&(e.doc_id.as_str(), seq)) else {
                    continue;
                };
                if why[j].is_some() {
                    continue;
                }
                if depth >= caps.depth || fetched >= caps.neighbours {
                    neighbours_refused += 1;
                    continue;
                }
                why[j] = Some(Why::Neighbour);
                fetched += 1;
                if open[j].wants_neighbours {
                    frontier.push_back((j, depth + 1));
                }
            }
        }
        // The share kept for coverage: what was put off before first, the longest ago first.
        let taken = why.iter().filter(|w| w.is_some()).count();
        let mut left: Vec<usize> = (0..n).filter(|i| why[*i].is_none()).collect();
        left.sort_by(|a, b| {
            let (x, y) = (&open[*a], &open[*b]);
            x.put_off_before
                .is_none()
                .cmp(&y.put_off_before.is_none())
                .then(x.put_off_before.cmp(&y.put_off_before))
                .then_with(|| in_order(a, b))
        });
        for i in left.into_iter().take(share_of(taken).max(1)) {
            why[i] = Some(Why::Coverage);
        }
    }

    // The caps on parts and on tokens. Kept first: the floors; then, of the cap's share for coverage,
    // what was put off before or is read for coverage; then the rest by priority.
    let mut chosen: Vec<usize> = (0..n).filter(|i| why[*i].is_some()).collect();
    chosen.sort_by(in_order);
    let floors: Vec<usize> = chosen.iter().copied().filter(|i| open[*i].floor).collect();
    let mut for_coverage: Vec<usize> = chosen
        .iter()
        .copied()
        .filter(|i| {
            !open[*i].floor && (open[*i].put_off_before.is_some() || why[*i] == Some(Why::Coverage))
        })
        .collect();
    for_coverage.sort_by(|a, b| {
        let (x, y) = (&open[*a], &open[*b]);
        x.put_off_before
            .is_none()
            .cmp(&y.put_off_before.is_none())
            .then(x.put_off_before.cmp(&y.put_off_before))
            .then_with(|| in_order(a, b))
    });
    for_coverage.truncate(share_of(caps.candidates));
    let first: BTreeSet<usize> = floors.iter().chain(&for_coverage).copied().collect();
    let keep_order = floors
        .iter()
        .chain(&for_coverage)
        .copied()
        .chain(chosen.iter().copied().filter(|i| !first.contains(i)));
    let mut kept = BTreeSet::new();
    let mut capped: BTreeMap<usize, PutOff> = BTreeMap::new();
    let mut tokens = 0usize;
    for i in keep_order {
        if kept.len() >= caps.candidates {
            capped.insert(i, PutOff::Candidates);
        } else if tokens + open[i].tokens > caps.tokens {
            capped.insert(i, PutOff::Tokens);
        } else {
            tokens += open[i].tokens;
            kept.insert(i);
        }
    }

    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(in_order);
    let mut plan = Plan {
        already,
        neighbours_refused,
        ..Plan::default()
    };
    for i in order {
        let entry = open[i].clone();
        match (why[i], capped.remove(&i)) {
            (Some(why), None) => plan.read.push(Planned {
                entry,
                priority: priority[i],
                why,
            }),
            (Some(_), Some(reason)) => plan.deferred.push(Deferred {
                entry,
                priority: priority[i],
                reason,
            }),
            (None, _) => plan.deferred.push(Deferred {
                reason: PutOff::Low(entry.low.clone().unwrap_or_default()),
                entry,
                priority: priority[i],
            }),
        }
    }
    plan
}

/// What a reading did with its queue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadingReport {
    /// Low parts were put off, not only read last.
    pub put_off_low: bool,
    /// The skim's cards gave the order (S390); with none, the folders' own order is kept and only
    /// the caps put anything off.
    pub by_skim: bool,
    /// Parts taken up, in the order of their priority, and those already read.
    pub taken: usize,
    pub already: usize,
    /// Of those taken: low parts read for a floor, as the sample, for a part beside them, and for
    /// coverage.
    pub floors: usize,
    pub sampled: usize,
    pub neighbours: usize,
    pub coverage: usize,
    /// Of those taken: parts an earlier reading had put off.
    pub taken_up: usize,
    /// Neighbours a part needed that a cap refused.
    pub neighbours_refused: usize,
    /// What is left for later, counted by its reason's [`PutOff::key`].
    pub deferred: BTreeMap<&'static str, usize>,
}

impl ReadingReport {
    /// How many parts are left for later.
    pub fn put_off(&self) -> usize {
        self.deferred.values().sum()
    }

    /// In the person's words.
    pub fn words(&self) -> String {
        let parts = |n: usize| if n == 1 { "part" } else { "parts" };
        let mut words = format!(
            "The reading took {} {} {}",
            self.taken,
            parts(self.taken),
            match self.by_skim {
                true => "in the order the skim gave them",
                false => "in the folders' order, with no skim to order them",
            }
        );
        let mut of: Vec<String> = Vec::new();
        for (n, what) in [
            (
                self.floors,
                "scored low and read as a document's opening, closing or section start",
            ),
            (self.sampled, "scored low and read as the sample"),
            (self.neighbours, "scored low and read for the part beside"),
            (self.coverage, "scored low and read for coverage"),
            (self.taken_up, "put off before and taken up now"),
        ] {
            if n > 0 {
                of.push(format!("{n} {what}"));
            }
        }
        if !of.is_empty() {
            words.push_str(&format!(" ({})", of.join("; ")));
        }
        words.push('.');
        let left = self.put_off();
        if left == 0 {
            words.push_str(" Nothing is put off.");
        } else {
            let mut why: Vec<String> = Vec::new();
            for (key, what) in [
                ("low", "scored low by the skim"),
                ("candidates", "past the most parts one reading takes"),
                ("tokens", "past the most text one reading sends"),
                ("time", "left when the reading's time ran out"),
                (
                    "unanswered",
                    "not skimmed, the decision model not answering",
                ),
            ] {
                if let Some(n) = self.deferred.get(key).filter(|n| **n > 0) {
                    why.push(format!("{n} {what}"));
                }
            }
            words.push_str(&format!(
                " {left} {} put off and kept for a later reading: {}.",
                if left == 1 { "part is" } else { "parts are" },
                why.join(", ")
            ));
        }
        if self.neighbours_refused > 0 {
            words.push_str(&format!(
                " {} neighbouring {} not fetched, past the reading's caps.",
                self.neighbours_refused,
                if self.neighbours_refused == 1 {
                    "part was"
                } else {
                    "parts were"
                }
            ));
        }
        words
    }
}

/// One document's turn in a reading: which of its parts are read now, and in what order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub doc_id: String,
    pub parts: PartPlan,
    /// Why each part of the turn is read, whether an earlier reading had put it off, and its range:
    /// counted once the turn is read ([`Walk::read`]).
    taking: Vec<(Why, bool, (usize, usize))>,
}

struct OfDoc {
    doc_id: String,
    planned: Vec<Planned>,
    not_now: BTreeSet<(usize, usize)>,
}

/// A reading under way: every document in turn, the one holding the highest-priority part first, and
/// those with nothing to read now last. Past the cap on time a document's turn still comes, with every
/// part it had planned left for later.
pub struct Walk {
    docs: VecDeque<OfDoc>,
    /// The skim's cards gave the order: a turn's parts go in the plan's order, not the document's.
    by_skim: bool,
    time: Duration,
    deferred: Vec<Deferred>,
    report: Option<ReadingReport>,
}

impl Walk {
    /// The walk of `plan` over the documents `docs`, given in the order a reading without a plan takes
    /// them. With no plan every document is read whole, in that order, and nothing ends the reading.
    pub fn new(plan: Option<Plan>, put_off_low: bool, docs: &[String], caps: &Caps) -> Walk {
        let Some(plan) = plan else {
            return Walk {
                docs: docs
                    .iter()
                    .map(|d| OfDoc {
                        doc_id: d.clone(),
                        planned: Vec::new(),
                        not_now: BTreeSet::new(),
                    })
                    .collect(),
                time: Duration::MAX,
                deferred: Vec::new(),
                report: None,
                by_skim: false,
            };
        };
        // With no card to order them (S390), the documents and their parts are read in their own
        // order, as a reading without a plan reads them, and only the caps put anything off.
        let by_skim = plan
            .read
            .iter()
            .map(|p| &p.entry)
            .chain(plan.deferred.iter().map(|d| &d.entry))
            .any(|e| e.skimmed);
        let mut report = ReadingReport {
            put_off_low,
            by_skim,
            already: plan.already,
            neighbours_refused: plan.neighbours_refused,
            ..ReadingReport::default()
        };
        let mut of: BTreeMap<&str, OfDoc> = docs
            .iter()
            .map(|d| {
                (
                    d.as_str(),
                    OfDoc {
                        doc_id: d.clone(),
                        planned: Vec::new(),
                        not_now: BTreeSet::new(),
                    },
                )
            })
            .collect();
        // The documents in the order of their best part: the plan's own order.
        let mut first: Vec<&str> = Vec::new();
        for p in &plan.read {
            if let Some(d) = of.get_mut(p.entry.doc_id.as_str()) {
                if d.planned.is_empty() && by_skim {
                    first.push(docs.iter().find(|x| **x == p.entry.doc_id).expect("known"));
                }
                d.planned.push(p.clone());
            }
        }
        for d in &plan.deferred {
            if let Some(doc) = of.get_mut(d.entry.doc_id.as_str()) {
                doc.not_now.insert((d.entry.start, d.entry.end));
            }
            *report.deferred.entry(d.reason.key()).or_insert(0) += 1;
        }
        let rest: Vec<&str> = docs
            .iter()
            .map(String::as_str)
            .filter(|d| !first.contains(d))
            .collect();
        let docs = first
            .into_iter()
            .chain(rest)
            .filter_map(|d| of.remove(d))
            .collect();
        Walk {
            docs,
            by_skim,
            time: caps.time,
            deferred: plan.deferred,
            report: Some(report),
        }
    }

    /// The next document's turn, `elapsed` into the reading; none once every document has had its.
    pub fn next(&mut self, elapsed: Duration) -> Option<Turn> {
        let mut doc = self.docs.pop_front()?;
        let report = self.report.as_mut();
        if elapsed >= self.time {
            let n = doc.planned.len();
            for p in doc.planned.drain(..) {
                doc.not_now.insert((p.entry.start, p.entry.end));
                self.deferred.push(Deferred {
                    entry: p.entry,
                    priority: p.priority,
                    reason: PutOff::Time,
                });
            }
            if let Some(r) = report
                && n > 0
            {
                *r.deferred.entry(PutOff::Time.key()).or_insert(0) += n;
            }
        }
        Some(Turn {
            taking: doc
                .planned
                .iter()
                .map(|p| {
                    (
                        p.why,
                        p.entry.put_off_before.is_some(),
                        (p.entry.start, p.entry.end),
                    )
                })
                .collect(),
            doc_id: doc.doc_id,
            parts: PartPlan {
                order: match self.by_skim {
                    true => doc
                        .planned
                        .iter()
                        .map(|p| (p.entry.start, p.entry.end))
                        .collect(),
                    false => Vec::new(),
                },
                not_now: doc.not_now,
                left_over: None,
                waiting: Default::default(),
                causes_apart: false,
            },
        })
    }

    /// Counts a turn's parts as taken: called once the document was read as the turn planned,
    /// with the parts whose reading `failed`, which are not counted. A turn the reading did not
    /// take up (the month's budget held its document, or its reading failed) is not counted
    /// either, and its parts stay owed.
    pub fn read(&mut self, turn: &Turn, failed: &[(usize, usize)]) {
        let Some(r) = self.report.as_mut() else {
            return;
        };
        for (why, put_off_before, part) in &turn.taking {
            if failed.contains(part) {
                continue;
            }
            r.taken += 1;
            match why {
                Why::Priority => {}
                Why::Floor => r.floors += 1,
                Why::Sample => r.sampled += 1,
                Why::Neighbour => r.neighbours += 1,
                Why::Coverage => r.coverage += 1,
            }
            if *put_off_before {
                r.taken_up += 1;
            }
        }
    }

    /// Documents whose turn has not come.
    pub fn left(&self) -> usize {
        self.docs.len()
    }

    /// What the reading did, and what it leaves for later; none of either when it had no plan.
    pub fn finish(self) -> Option<(ReadingReport, Vec<Deferred>)> {
        Some((self.report?, self.deferred))
    }
}

/// One part kept as deferred work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub doc_id: String,
    pub start: usize,
    pub end: usize,
    pub item: String,
    /// The reason's [`PutOff::key`], and its words.
    pub reason: String,
    pub why: String,
    pub priority: i64,
    /// When it was first put off, in seconds since 1970.
    pub deferred_at: i64,
}

/// The deferred work kept for `context`, the longest put off first.
pub fn deferred(store: &ProjectStore, context: &str) -> Result<Vec<Kept>, ExtractError> {
    super::migrate(store)?;
    let rows = store.db().rows(
        "SELECT doc_id, start_char, end_char, item, reason, why, priority, deferred_at
         FROM reader_deferred WHERE context = ?1
         ORDER BY deferred_at, priority DESC, doc_id, start_char",
        &[context.into()],
    )?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        out.push(Kept {
            doc_id: r.text(0)?.to_string(),
            start: r.int(1)? as usize,
            end: r.int(2)? as usize,
            item: r.text(3)?.to_string(),
            reason: r.text(4)?.to_string(),
            why: r.text(5)?.to_string(),
            priority: r.int(6)?,
            deferred_at: r.int(7)?,
        });
    }
    Ok(out)
}

/// Settles the deferred work of `context` after a reading: what the reading left for later is kept,
/// and a row is dropped once its part is read, or is no part of its document as it is now read (its
/// source changed or left the folders). A part put off again keeps the time it was first put off,
/// and so does one whose turn a stopped reading never reached: the longest waiting is taken up first.
/// A reading with no plan leaves nothing new, and still drops the rows of what it read.
pub fn keep_deferred(
    store: &ProjectStore,
    ontology: &Ontology,
    passes: Passes,
    context: &str,
    left: &[Deferred],
) -> Result<(), ExtractError> {
    let before: BTreeMap<(String, String), i64> = deferred(store, context)?
        .into_iter()
        .map(|k| ((k.doc_id, k.item), k.deferred_at))
        .collect();
    // What is still owed, as the folders are now read.
    let owed: BTreeSet<(String, String)> = entries(store, ontology, passes, context)?
        .into_iter()
        .filter(|e| !e.done)
        .map(|e| (e.doc_id, e.item))
        .collect();
    for gone in before.keys().filter(|k| !owed.contains(*k)) {
        store.db().exec(
            "DELETE FROM reader_deferred WHERE context = ?1 AND doc_id = ?2 AND item = ?3",
            &[
                context.into(),
                gone.0.as_str().into(),
                gone.1.as_str().into(),
            ],
        )?;
    }
    for d in left {
        let e = &d.entry;
        let first = e
            .put_off_before
            .or_else(|| before.get(&(e.doc_id.clone(), e.item.clone())).copied());
        store.db().exec(
            "INSERT OR REPLACE INTO reader_deferred
                 (doc_id, item, context, start_char, end_char, reason, why, priority, deferred_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, COALESCE(?9, unixepoch()))",
            &[
                e.doc_id.as_str().into(),
                e.item.as_str().into(),
                context.into(),
                e.start.into(),
                e.end.into(),
                d.reason.key().into(),
                d.reason.words().into(),
                Val::Int(d.priority),
                first.map_or(Val::Null, Val::Int),
            ],
        )?;
    }
    Ok(())
}

/// The signs of a part from the cards of its passages: the most any of them scored.
fn signs_of(cards: &[&SkimCard]) -> Signs {
    let most = |f: fn(&SkimCard) -> u16| cards.iter().map(|c| f(c)).max();
    let most_known = |f: fn(&SkimCard) -> Known| {
        cards
            .iter()
            .filter_map(|c| match f(c) {
                Known::Scored(s) => Some(s),
                Known::Unknown => None,
            })
            .max()
            .map_or(Known::Unknown, Known::Scored)
    };
    Signs {
        relevance: most(|c| c.importance.max(c.subject)),
        gap: most_known(|c| c.gap),
        contradiction: most_known(|c| c.contradicts),
        novelty: most_known(|c| c.new),
        support: most(|c| c.causal.max(c.worth)),
    }
}

/// Whether a part needs the passages beside it (S390): a passage of it at one of its edges does,
/// by its card. A passage inside it has its neighbours in the part already.
fn wants_neighbours(part: (usize, usize), passages: &[(usize, usize, u16)]) -> bool {
    passages
        .iter()
        .any(|&(start, end, n)| (start <= part.0 || end >= part.1) && n >= SURE_AT)
}

/// The queue's entries for `context`: every part of every document of the folders as it would be read
/// now, with what the skim's cards say of it, whether it is read already, and whether an earlier
/// reading put it off.
pub fn entries(
    store: &ProjectStore,
    ontology: &Ontology,
    passes: Passes,
    context: &str,
) -> Result<Vec<Entry>, ExtractError> {
    super::migrate(store)?;
    let version = crate::step::version_of(ontology, passes);
    let before: BTreeMap<(String, String), i64> = deferred(store, context)?
        .into_iter()
        .map(|k| ((k.doc_id, k.item), k.deferred_at))
        .collect();
    let mut out = Vec::new();
    for doc in cc_ingest::folder_documents(store)? {
        let Some(parsed) = cc_ingest::parsed(store, &doc.id)? else {
            continue;
        };
        let chunks: Vec<Chunk> = cc_ingest::chunks(store, &doc.id)?;
        let cards: BTreeMap<String, SkimCard> = super::cards(store, Some(&doc.id))?
            .into_iter()
            .map(|c| (c.chunk_id.clone(), c))
            .collect();
        let mut floors = cc_ingest::preview(&parsed.text).floors();
        let reading = crate::step::reading(&parsed.text, chunks.clone(), passes);
        for (seq, p) in reading.parts.iter().enumerate() {
            let inside: Vec<&Chunk> = chunks
                .iter()
                .filter(|c| c.start < p.end && c.end > p.start)
                .collect();
            let of: Vec<&SkimCard> = inside.iter().filter_map(|c| cards.get(&c.id)).collect();
            // A floor belongs to the first part that holds it: parts share a passage at their edges.
            let held = floors.len();
            floors.retain(|f| !(p.start <= *f && *f < p.end));
            let item = crate::step::text_hash(&p.text);
            let low = (!inside.is_empty()
                && of.len() == inside.len()
                && of.iter().all(|c| c.next.is_low()))
            .then(|| match of.as_slice() {
                [one] => one.next.why().to_string(),
                many => format!("the skim scored each of its {} passages low", many.len()),
            });
            out.push(Entry {
                done: crate::step::already_done(store, &doc.id, &item, &version)?,
                put_off_before: before.get(&(doc.id.clone(), item.clone())).copied(),
                doc_id: doc.id.clone(),
                path: doc.path.clone(),
                start: p.start,
                end: p.end,
                item,
                seq,
                tokens: p.text.len() / 4,
                signs: signs_of(&of),
                low,
                skimmed: of.len() == inside.len(),
                wants_neighbours: wants_neighbours(
                    (p.start, p.end),
                    &inside
                        .iter()
                        .filter_map(|c| cards.get(&c.id).map(|k| (c.start, c.end, k.neighbours)))
                        .collect::<Vec<_>>(),
                ),
                floor: floors.len() < held,
                date: doc.date.clone(),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
