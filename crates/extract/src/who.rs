//! Who, when and where, statement by statement (S427, the inversion): what each person, organisation,
//! place and date a document names is to what it says there.
//!
//! Code already knows each name and each statement it stands in, so System One is asked no more than
//! what the one is to the other: did they do it, decide it, say it, or are they only named; did it
//! happen there; is that when it was, or a date it was moved from. As with causes
//! ([`crate::causes`]) the page is sent once, as numbered statements, and every question is a line.
//!
//! - **After the causes, of the same stretches.** A name joins the happening its statement already is in
//!   the map: the statement whole, or the phrase of it a cause was found in, the one that holds the
//!   name or else the nearest. A statement not in the map is written as one, with its link or not at
//!   all.
//! - **A log's row is read whole**: its date stands in a cell of its own, and is said with each entry.
//! - **Code decides what becomes a link**, by the one policy every link goes through
//!   ([`cc_graph::policy`]). Who said a thing is kept apart from who did it.

use crate::causes::{
    Halt, KINDS, LEFT_OUT_AT, OPTIONS_MOST, Odds, Page, SAYS_NOTHING, Stretch, bare,
    causes_version, kind_of, meanings, name, of, pick, put, queue, sum,
};
use crate::focus::{FocusAsk, FocusSaid, TRIES_MOST};
use crate::found::{
    FOUND_MIGRATIONS, SIDE_BY_SIDE, found_version_of, give_back_a_try, looked_at, part_of,
    record_stretch,
};
use crate::statements::{Statement, statements};
use crate::step::ExtractError;
use cc_catalogue::Entry;
use cc_graph::{
    Brings, Categories, Claim, ClaimBy, Decided, Frozen, Graph, GraphError, HAPPENINGS, Kept,
    NewEvidence, NewNode, Node, NodeId, Ontology, Proposals, Speaker, Stance, Way,
};
use cc_ingest::Chunk;
use cc_store::ProjectStore;
use futures_util::StreamExt;
use std::collections::{BTreeMap, BTreeSet};

/// How an item of this step begins, beside the causes step's own.
pub const WHO_ITEMS: &str = "who:";
/// The questions as worded and the rules that join a name to a happening: a change to either asks again.
const WORDING: &str = "who-1";
/// How many characters of text one map reads for it (`assumption`: a tenth of what causes cost).
pub const CHARS_A_MAP_MOST: usize = 400_000;
/// What a name may be to a statement and not be written: below it the answer says nothing of the pair.
const SAID_AT: f64 = 0.5;

/// What a person or an organisation can be to a statement: the key, what it means, and the link it is.
type Part = (&'static str, &'static str, Option<&'static str>);
const WHO: &[Part] = &[
    (
        "decided",
        "They made the decision, or gave the approval, that the statement tells of.",
        Some("DECIDED"),
    ),
    (
        "did",
        "They did what the statement tells, are to do it, or took part in it.",
        Some("PARTICIPATED_IN"),
    ),
    (
        "said",
        "They say, report or record what the statement tells.",
        Some("ASSERTED"),
    ),
    (
        "affected",
        "It happened to them, was done to or for them, or it describes them.",
        Some("PARTICIPATED_IN"),
    ),
    (
        "named",
        "They are only named in passing, and have no part in what the statement tells.",
        None,
    ),
];
const WHERE: &[Part] = &[
    (
        "there",
        "What the statement tells happened there, or is there.",
        Some("LOCATED_AT"),
    ),
    (
        "named",
        "It is only named in passing, or is part of another name.",
        None,
    ),
];
const WHEN: &[Part] = &[
    (
        "when",
        "The date on which, or by which, what the statement tells happened, or is to happen or be done.",
        Some("ON_DATE"),
    ),
    (
        "former",
        "A date that no longer holds, or from which something was moved.",
        None,
    ),
    (
        "other",
        "The date of something else that the statement only mentions.",
        None,
    ),
];

fn parts_of(node: &Node) -> Option<&'static [Part]> {
    match (node.apex.as_str(), node.kind.as_str()) {
        ("IDENTITY", _) => Some(WHO),
        ("LOCATION", _) => Some(WHERE),
        (_, "DATE") => Some(WHEN),
        _ => None,
    }
}

/// The version a stretch's who, when and where is kept under. What the causes step wrote is what
/// names are joined to, so another version of that step asks again.
pub fn who_version(under: &str, model: &str) -> String {
    found_version_of(WORDING, &causes_version(under, model), model)
}

/// What the step did, for the map's report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WhoReport {
    /// Stretches read, and the names and dates asked about in them.
    pub stretches: usize,
    pub names: usize,
    /// Links written, those kept as proposals, and the happenings written with them.
    pub written: usize,
    pub held: usize,
    pub things: usize,
    /// Stretches whose requests failed; they are tried again at the next map.
    pub failed: usize,
    /// Stretches that wait for the next map.
    pub left: usize,
    /// Why the pass ended early, in the person's words.
    pub ended: Option<String>,
}

impl WhoReport {
    /// The report in the person's words; none when the step had nothing to look at.
    pub fn words(&self) -> Option<String> {
        if self.stretches == 0 && self.failed == 0 && self.left == 0 && self.ended.is_none() {
            return None;
        }
        let many =
            |n: usize, one: &str, more: &str| format!("{n} {}", if n == 1 { one } else { more });
        let mut w = format!(
            "Who, when and where, by the decision model: {} asked about, {} written.",
            many(self.names, "name or date", "names and dates"),
            many(self.written, "link", "links"),
        );
        if self.failed > 0 {
            w.push_str(&format!(
                " {} could not be asked about and will be tried at the next map.",
                many(self.failed, "stretch of text", "stretches of text")
            ));
        }
        if let Some(why) = &self.ended {
            w.push_str(&format!(" The step ended early: {why}."));
        }
        if self.left > 0 {
            w.push_str(&format!(
                " {} for the next map.",
                if self.left == 1 {
                    "1 stretch of text waits".to_string()
                } else {
                    format!("{} stretches of text wait", self.left)
                }
            ));
        }
        Some(w)
    }
}

/// A statement and where the names that bear on it may stand: in its own words, and, for an entry of a
/// table, in the other cells of its row.
#[derive(Debug, Clone, PartialEq)]
struct Told {
    /// The statement, its words said with the row's other cells.
    said: Statement,
    /// The statement's own words.
    own: String,
    reach: Vec<(usize, usize)>,
}

fn told(text: &str) -> Vec<Told> {
    let chars: Vec<char> = text.chars().collect();
    statements(text)
        .into_iter()
        .map(|s| {
            let from = chars[..s.start]
                .iter()
                .rposition(|c| *c == '\n')
                .map_or(0, |i| i + 1);
            let to = chars[s.end..]
                .iter()
                .position(|c| *c == '\n')
                .map_or(chars.len(), |i| s.end + i);
            let mut reach = vec![(s.start, s.end)];
            let mut beside = Vec::new();
            if chars[from..to].iter().find(|c| !c.is_whitespace()) == Some(&'|') {
                let mut a = from;
                for b in (from..=to).filter(|i| *i == to || chars[*i] == '|') {
                    let words: String = chars[a..b].iter().collect();
                    let apart = b <= s.start || s.end <= a;
                    if apart && !words.trim().is_empty() {
                        reach.push((a, b));
                        beside.push(words.trim().to_string());
                    }
                    a = (b + 1).min(to);
                }
            }
            let own = s.words.clone();
            let words = match beside.is_empty() {
                true => own.clone(),
                false => format!("{}: {own}", beside.join("; ")),
            };
            Told {
                said: Statement { words, ..s },
                own,
                reach,
            }
        })
        .collect()
}

/// A thing of the map a statement of the stretch holds, and where its words lie in the stretch.
#[derive(Debug, Clone, PartialEq)]
struct Held {
    node: Node,
    at: (usize, usize),
}

/// What a name is joined to: a happening of the map, or the statement itself, not yet in it.
#[derive(Debug, Clone, PartialEq)]
enum To {
    Thing(Held),
    Statement,
}

/// One name of one statement, to be asked about.
struct Pair {
    statement: usize,
    name: Held,
    parts: &'static [Part],
    to: To,
}

/// The happening of `things` a name at `at` bears on: the statement whole where the map holds it, or
/// the shortest that holds the name, or the nearest to it.
fn bears_on(things: &[Held], statement: (usize, usize), at: (usize, usize)) -> To {
    let whole = things
        .iter()
        .find(|t| t.at.0 <= statement.0 + 1 && t.at.1 + 1 >= statement.1);
    let holds = |t: &&Held| t.at.0 <= at.0 && at.1 <= t.at.1;
    let long = |t: &&Held| t.at.1 - t.at.0;
    let apart = |t: &&Held| t.at.0.saturating_sub(at.1).max(at.0.saturating_sub(t.at.1));
    whole
        .or_else(|| things.iter().filter(holds).min_by_key(long))
        .or_else(|| things.iter().min_by_key(apart))
        .map_or(To::Statement, |t| To::Thing(t.clone()))
}

/// The names of each statement with what each bears on, from what the map holds of the stretch.
fn pairs(graph: &Graph<'_>, s: &Stretch, all: &[Told]) -> Result<Vec<Pair>, ExtractError> {
    let mut out = Vec::new();
    for (i, t) in all.iter().enumerate() {
        let mut names: Vec<Held> = Vec::new();
        let mut things: Vec<Held> = Vec::new();
        for (n, (a, b)) in t.reach.iter().enumerate() {
            for (node, from, to) in graph.mentions_in(&s.doc_id, s.start + a, s.start + b)? {
                let held = Held {
                    at: (from - s.start, to - s.start),
                    node,
                };
                // Another cell of the row gives names, never what happened.
                if n == 0 && HAPPENINGS.contains(&held.node.apex.as_str()) {
                    things.push(held);
                } else if parts_of(&held.node).is_some()
                    && !names.iter().any(|h| h.node.id == held.node.id)
                {
                    names.push(held);
                }
            }
        }
        // "Tom Pryce" in "Tom Pryce and Sons" is asked of once, by the longer name.
        let inside = |h: &Held| {
            names
                .iter()
                .any(|o| o.at != h.at && o.at.0 <= h.at.0 && h.at.1 <= o.at.1)
        };
        for name in names.iter().filter(|h| !inside(h)) {
            if let Some(parts) = parts_of(&name.node) {
                out.push(Pair {
                    statement: i,
                    to: bears_on(&things, (t.said.start, t.said.end), name.at),
                    name: name.clone(),
                    parts,
                });
            }
        }
    }
    Ok(out)
}

/// What the stretch says of one pair: the link, how surely, and what it joins.
struct Found<'a> {
    pair: &'a Pair,
    link: &'static str,
    p: f64,
    /// The kind the statement is written as, where it is not yet in the map.
    kind: &'static str,
}

async fn read<'a>(
    all: &[Told],
    pairs: &'a [Pair],
    decide: &impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
) -> Result<Vec<Found<'a>>, Halt> {
    let said: Vec<Statement> = all.iter().map(|t| t.said.clone()).collect();
    let page = Page::new(&said);
    let every: Vec<usize> = (0..said.len()).collect();
    let text = page.text(&every);

    // What each statement is that no cause put in the map: a label or a rule has no who or when.
    let new: BTreeSet<usize> = pairs
        .iter()
        .filter(|p| p.to == To::Statement)
        .map(|p| p.statement)
        .collect();
    let asks: Vec<FocusAsk> = new
        .iter()
        .map(|i| {
            pick(
                format!("states_{i:03}"),
                format!("What is statement [{}]?", page.number(*i)),
                bare(KINDS.iter().map(|(k, _)| *k)),
            )
        })
        .collect();
    let kinds = put(
        decide,
        &(text.clone() + &meanings("What a statement can be:", KINDS)),
        &asks,
    )
    .await?;
    let typed: BTreeMap<usize, &Odds> = new
        .iter()
        .filter_map(|i| Some((*i, kinds.get(&format!("states_{i:03}"))?)))
        .filter(|(_, p)| sum(p, &SAYS_NOTHING) < LEFT_OUT_AT)
        .collect();
    let kept: Vec<&Pair> = pairs
        .iter()
        .filter(|p| p.to != To::Statement || typed.contains_key(&p.statement))
        .collect();

    let asks: Vec<FocusAsk> = kept
        .iter()
        .enumerate()
        .map(|(n, p)| {
            let t = &all[p.statement];
            // Where a statement holds more than one happening, or its row says more than it does, which
            // of them is meant is said.
            let of_it = match &p.to {
                To::Thing(h) if h.at != (t.said.start, t.said.end) => {
                    format!(" of \"{}\"", h.node.name)
                }
                _ if t.own != t.said.words => format!(" of \"{}\"", t.own),
                _ => String::new(),
            };
            pick(
                format!("part_{n:03}"),
                format!(
                    "What is \"{}\" to what statement [{}] tells{of_it}?",
                    p.name.node.name,
                    page.number(p.statement)
                ),
                bare(p.parts.iter().map(|(k, ..)| *k)),
            )
        })
        .collect();
    let mean = |head: &str, of: &[Part]| {
        let lines: Vec<(&str, &str)> = of.iter().map(|(k, v, _)| (*k, *v)).collect();
        meanings(head, &lines)
    };
    let beside = format!(
        "{text}{}{}{}",
        mean(
            "What a person or an organisation can be to a statement:",
            WHO
        ),
        mean("What a place can be to a statement:", WHERE),
        mean("What a date can be to a statement:", WHEN),
    );
    let said = put(decide, &beside, &asks).await?;
    let mut out = Vec::new();
    for (n, p) in kept.into_iter().enumerate() {
        let Some(a) = said.get(&format!("part_{n:03}")) else {
            continue;
        };
        // Two answers may be one link: whoever did it and whoever it was done to both took part.
        let mut links: BTreeMap<&'static str, f64> = BTreeMap::new();
        for (key, _, link) in p.parts {
            if let Some(link) = link {
                *links.entry(link).or_default() += of(a, key);
            }
        }
        let best = links.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((link, sure)) = best.filter(|(_, sure)| *sure >= SAID_AT) {
            out.push(Found {
                pair: p,
                link,
                p: sure,
                kind: typed.get(&p.statement).map_or("EVENT", |k| kind_of(k)),
            });
        }
    }
    Ok(out)
}

/// Who answers, for what the links are kept under.
#[derive(Debug, Clone, Copy)]
pub struct WhoBy<'a> {
    pub model: &'a str,
    /// The ontology's version, as the map names it.
    pub under: &'a str,
}

/// Says who, when and where of the statements of `passages`' documents (S427), one stretch at a time,
/// once its causes are read. `decide` is asked with the stretch as its state. No store transaction is
/// open while it is awaited.
pub async fn find(
    store: &ProjectStore,
    ontology: &Ontology,
    by: WhoBy<'_>,
    passages: &[Chunk],
    decide: impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
    stop: &dyn Fn() -> bool,
) -> Result<WhoReport, ExtractError> {
    store.migrate(FOUND_MIGRATIONS)?;
    let version = who_version(by.under, by.model);
    let causes = causes_version(by.under, by.model);
    let graph = Graph::with_ontology(store, ontology.clone())?;
    let props = Proposals::open(store)?;
    let frozen = Categories::open(store)?.freeze(ontology)?;
    let claim_by = ClaimBy {
        model: by.model,
        version: &version,
    };
    let dates: BTreeMap<String, Option<String>> = cc_ingest::documents(store)?
        .into_iter()
        .map(|d| (d.id, d.date))
        .collect();
    let mut report = WhoReport::default();
    let mut taken = 0;
    let mut failed_now: Vec<(String, String)> = Vec::new();
    let mut reads = Vec::new();
    for s in queue(store, passages)? {
        let item = s.who_item();
        let (done, attempts) = looked_at(store, &s.doc_id, &item, &version)?;
        if (done && props.focused(&s.doc_id, &item, &version)?) || (!done && attempts >= TRIES_MOST)
        {
            continue;
        }
        // What its names would be joined to is not known until its causes are, or until the causes
        // step gave the stretch up after its tries: then it has none to join them to, and waiting
        // on it would leave the stretch, and its document, unread in depth for good.
        let (causes_done, causes_tries) = looked_at(store, &s.doc_id, &s.item(), &causes)?;
        if !(causes_done || causes_tries >= TRIES_MOST)
            || report.ended.is_some()
            || taken >= CHARS_A_MAP_MOST
        {
            report.left += 1;
            continue;
        }
        if stop() {
            report.ended = Some("the map was stopped".into());
            report.left += 1;
            continue;
        }
        taken += s.end - s.start;
        let mut all = told(&s.text);
        all.truncate(OPTIONS_MOST);
        let pairs = pairs(&graph, &s, &all)?;
        reads.push((s, item, done, all, pairs));
    }
    // Asked side by side, written in order.
    let decide = &decide;
    let asked = reads
        .iter()
        .map(|r| async move { (r, read(&r.3, &r.4, decide).await) });
    let mut asked = std::pin::pin!(futures_util::stream::iter(asked).buffered(SIDE_BY_SIDE));
    let mut left = reads.len();
    while let Some(((s, item, done, all, pairs), said)) = asked.next().await {
        left -= 1;
        match said {
            Ok(found) => {
                let date = dates.get(&s.doc_id).cloned().flatten();
                if write(
                    store,
                    &frozen,
                    (s, item, all),
                    claim_by,
                    (&found, date),
                    &mut report,
                )? {
                    report.stretches += 1;
                    report.names += pairs.len();
                } else {
                    report.ended = Some(
                        "the project's categories changed while it ran, so the rest wait".into(),
                    );
                    report.left += 1;
                }
            }
            // A request a Stop ended is no failure: the stretch waits, and is not counted as tried.
            Err(Halt::Failed(_)) if stop() => {
                report.ended = Some("the map was stopped".into());
                report.left += 1;
            }
            Err(Halt::Failed(why)) => {
                report.failed += 1;
                if !done {
                    record_stretch(store, (&s.doc_id, item, &version), Err(&why))?;
                    failed_now.push((s.doc_id.clone(), item.clone()));
                }
            }
            Err(Halt::End(words)) => {
                report.ended = Some(words);
                report.left += 1;
                for (doc_id, item) in failed_now.drain(..) {
                    give_back_a_try(store, (&doc_id, &item, &version))?;
                    report.failed -= 1;
                    report.left += 1;
                }
            }
        }
        // Ended: those still being asked about are given up, and wait for the next map.
        if report.ended.is_some() {
            report.left += left;
            break;
        }
    }
    Ok(report)
}

/// Writes what a stretch was found to say of who, when and where, each link as the policy allows. Says
/// whether it could: not where the project's categories moved meanwhile.
fn write(
    store: &ProjectStore,
    frozen: &Frozen,
    (s, item, all): (&Stretch, &str, &[Told]),
    by: ClaimBy<'_>,
    (found, date): (&[Found<'_>], Option<String>),
    report: &mut WhoReport,
) -> Result<bool, ExtractError> {
    let props = Proposals::open(store)?;
    let part = part_of(item, by.version);
    let chars: Vec<char> = s.text.chars().collect();
    let quote = |(a, b): (usize, usize)| NewEvidence {
        doc_id: s.doc_id.clone(),
        start: s.start + a,
        end: s.start + b,
        snippet: chars[a..b].iter().collect(),
    };
    let mut kept = BTreeSet::new();
    let mut things = BTreeSet::new();
    for f in found {
        let t = &all[f.pair.statement];
        let at = (t.said.start, t.said.end);
        // A name already in the map keeps its own evidence: its node is given as it stands.
        let standing = |n: &Node, at: (usize, usize)| {
            let mut new = NewNode::new(n.kind.clone(), n.name.clone());
            new.evidence.push(quote(at));
            new
        };
        let who = standing(&f.pair.name.node, f.pair.name.at);
        let (thing, what) = match &f.pair.to {
            To::Thing(h) => (h.node.id.clone(), standing(&h.node, h.at)),
            To::Statement => {
                let mut new = NewNode::new(f.kind, name(&t.own));
                new.evidence.push(quote(at));
                if let Some(d) = date.clone().filter(|_| f.kind == "EVENT") {
                    new = new.date_from_document(d);
                }
                (NodeId::of(f.kind, &name(&t.own)), new)
            }
        };
        let named = &f.pair.name.node.id;
        if *named == thing {
            continue;
        }
        // Where and when run from what happened; who runs to it.
        let from_name = !matches!(f.link, "LOCATED_AT" | "ON_DATE");
        let (pair, ends) = if from_name {
            ((named, &thing), [&who, &what])
        } else {
            ((&thing, named), [&what, &who])
        };
        // A date in another cell of the row: the link rests on both.
        let first = quote(at);
        let inside = at.0 <= f.pair.name.at.0 && f.pair.name.at.1 <= at.1;
        let also: Vec<NewEvidence> = (!inside)
            .then(|| quote(f.pair.name.at))
            .into_iter()
            .collect();
        let claim = Claim {
            pair,
            link: f.link,
            decided: Decided {
                fits: f.p,
                direction: (Way::Forward, 1.0),
                stance: (Stance::Asserted, 1.0),
                speaker: (Speaker::Source, 1.0),
            },
            doc_id: &s.doc_id,
            item,
            evidence: Some(first),
        };
        let brings = Brings {
            also: &also,
            ends: Some((ends, &part)),
        };
        match props.offer_with(frozen, &claim, &by, brings) {
            Ok((k, key)) => {
                kept.insert(key);
                match k {
                    Kept::Written => {
                        report.written += 1;
                        if f.pair.to == To::Statement && things.insert(thing.clone()) {
                            report.things += 1;
                        }
                    }
                    Kept::Held(_) => report.held += 1,
                }
            }
            // A kind or a link the project's ontology does not hold is not written.
            Err(GraphError::TypeNotAllowed(_) | GraphError::EmptyName) => {}
            Err(GraphError::CategoriesMoved) => return Ok(false),
            Err(e) => return Err(e.into()),
        }
    }
    record_stretch(store, (&s.doc_id, item, by.version), Ok(found.len()))?;
    let outcome = format!("{} of who, when and where", kept.len());
    let released = props.done(&s.doc_id, item, &by, &outcome, &kept)?;
    crate::step::read_again(store, &released)?;
    Ok(true)
}

#[cfg(test)]
mod tests;
