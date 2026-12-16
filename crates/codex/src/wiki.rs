//! The living wiki (S053): what the project knows, as pages. A front page (`overview.md`), a page per
//! well-connected entity (`entities/`), a page per code of a module the map's facts fall under
//! (`themes/`), every dated event (`timeline.md`) and every figure (`figures.md`).
//!
//! Every fact on a page is read from the map's rows: [`gather_wiki`] reads them and [`plan_wiki`]
//! lays the pages out, the same rows always giving the same pages. The paragraph at the top of the
//! front page, an entity's page and a theme's page is a model's, written from exactly the facts on
//! that page ([`WikiPlan::questions`]): each passage it is shown has a handle (`[e1]`), and a
//! citation of anything it was not shown is taken out and counted on the page. A paragraph is kept
//! with the question it answers, so a page whose facts are as they were is not asked for again, and
//! a page whose paragraph could not be written keeps its facts and says so. A map, never evidence.

use std::collections::{BTreeMap, BTreeSet};

use cc_graph::{
    BASE_EDGES, BASE_TYPES, DEFAULT_LINE, Edge, Evidence, Graph, Node, NodeId, UnsurePair,
};
use cc_store::ProjectStore;
use sha2::{Digest, Sha256};

use crate::writer::count;
use crate::{Basis, Codex, CodexError, Page, Result, Writer};

/// The fewest links an entity needs for a page of its own (`assumption`): fewer is a name, not a
/// subject.
pub const WIKI_ENTITY_MIN_LINKS: usize = 3;
/// The most entities that get a page of their own, the best connected first (`assumption`): each
/// costs one model call when its facts change.
pub const WIKI_ENTITY_PAGES: usize = 20;
/// The fewest characters that make an overview (`assumption`).
pub const WIKI_MIN_CHARS: usize = 40;
/// The most characters an overview runs to, cut at a sentence's end.
const WIKI_CHARS: usize = 1_500;
/// The most lines a section of a page lists before it says how many it left out.
const PAGE_LINES: usize = 40;
const QUOTES: usize = 6;
const QUOTE_CHARS: usize = 320;
/// The most passages one question shows.
const SHOWN_PASSAGES: usize = 24;
/// The most handles one fact carries in a question.
const HANDLES_A_FACT: usize = 3;
const TIMELINE_LINES: usize = 400;
const FIGURE_LINES: usize = 300;
const LISTED_ENTITIES: usize = 200;
const FRONT_LINES: usize = 10;
/// The most links the front page tells of one entity.
const FRONT_LINKS: usize = 2;

/// The front page's path.
pub const WIKI_OVERVIEW_PATH: &str = "overview.md";
const TIMELINE_PATH: &str = "timeline.md";
const FIGURES_PATH: &str = "figures.md";
const ENTITIES_INDEX_PATH: &str = "entities/index.md";

/// The link types that say one thing came before another: such a link whose first end is dated
/// after its second runs backwards in time.
const ORDERED_LINKS: &[&str] = &["CAUSED", "CONTRIBUTED_TO", "PRECEDED"];

const MAP_NOT_SOURCE: &str = "_A map of what the project's documents say, laid out from the map's \
     rows. It is not a source: cite the passages, never this page._";

/// The rows the wiki is written from, each read through the crate that owns it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WikiRows {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub evidence: Vec<Evidence>,
    /// Which evidence each thing rests on.
    pub node_evidence: Vec<(NodeId, String)>,
    /// Other names the sources give a thing.
    pub aliases: Vec<(NodeId, String)>,
    /// Each identity of more than one node: the member that stands for it, then its members.
    pub classes: Vec<(NodeId, Vec<NodeId>)>,
    /// Pairs of events a judge was not sure enough of to join.
    pub unsure: Vec<UnsurePair>,
    /// Each document's path, by its id.
    pub documents: BTreeMap<String, String>,
    /// Documents with text that were never extracted into the map.
    pub never_extracted: Vec<String>,
}

/// Reads the rows the wiki is written from: the whole map in one snapshot, its identities, the pairs
/// left unsure, the documents' paths and the documents never extracted.
pub fn gather_wiki(store: &ProjectStore) -> Result<WikiRows> {
    let graph = Graph::new(store)?;
    let held = graph.contribution()?;
    Ok(WikiRows {
        nodes: held.nodes,
        edges: held.edges,
        evidence: held.evidence,
        node_evidence: held.node_evidence,
        aliases: held.aliases,
        classes: graph.identity_classes()?,
        unsure: graph.unsure_pairs(DEFAULT_LINE)?,
        documents: cc_ingest::documents(store)?
            .into_iter()
            .map(|d| (d.id, d.path))
            .collect(),
        never_extracted: crate::gather_case_facts(store)?.never_extracted,
    })
}

/// One fact on a page, with the evidence it rests on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Fact {
    text: String,
    evidence: Vec<String>,
}

impl Fact {
    fn new(text: impl Into<String>, evidence: impl IntoIterator<Item = String>) -> Self {
        let mut seen = BTreeSet::new();
        Fact {
            text: text.into(),
            evidence: evidence
                .into_iter()
                .filter(|e| seen.insert(e.clone()))
                .collect(),
        }
    }
}

/// A section of a page: its facts, how many more it left out, and what it says when it has none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Section {
    heading: String,
    facts: Vec<Fact>,
    left_out: usize,
    none: &'static str,
    /// Whether the model is shown it: what is worth checking and the list of sources are not what an
    /// overview is about.
    asked: bool,
}

impl Section {
    fn of(heading: &str, mut facts: Vec<Fact>, budget: usize, none: &'static str) -> Self {
        let left_out = facts.len().saturating_sub(budget);
        facts.truncate(budget);
        Section {
            heading: heading.to_string(),
            facts,
            left_out,
            none,
            asked: true,
        }
    }
    fn unasked(mut self) -> Self {
        self.asked = false;
        self
    }
}

/// One page of the wiki, laid out from rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WikiPage {
    pub path: String,
    pub title: String,
    pub description: String,
    /// Lines under the title: what kind of thing it is, its other names, its counts.
    lead: Vec<String>,
    sections: Vec<Section>,
    /// Whether the page opens with an overview a model writes.
    overview: bool,
}

impl WikiPage {
    /// Whether the page opens with an overview a model writes.
    pub fn opens_with_overview(&self) -> bool {
        self.overview
    }
}

/// A passage a fact rests on, as a page and a question show it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Passage {
    /// The document's path, or its id when the project no longer lists it.
    path: String,
    start: usize,
    end: usize,
    snippet: String,
}

/// The wiki's pages, with what they count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WikiPlan {
    pub pages: Vec<WikiPage>,
    passages: BTreeMap<String, Passage>,
    /// The page of each thing that has one, by the id of every node that tells it (S062).
    page_of: BTreeMap<NodeId, String>,
    /// Things that are neither an event nor a value.
    pub entities: usize,
    pub entity_pages: usize,
    pub themes: usize,
    pub events: usize,
    pub figures: usize,
    /// Lines under the front page's "worth checking".
    pub worth_checking: usize,
}

/// What a model is asked for one page's overview: the page's facts, each passage under a handle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiQuestion {
    pub path: String,
    pub title: String,
    /// The facts and passages, as the model reads them.
    pub text: String,
    /// The evidence shown, in handle order: `[e1]` is the first.
    shown: Vec<String>,
    /// The fingerprint of the instructions and the text: what a kept overview is the answer to.
    asked: String,
}

/// What writing the wiki's pages did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WikiWritten {
    pub pages: usize,
    /// Pages of an earlier wiki that the map no longer gives, deleted.
    pub removed: usize,
    /// Pages that open with an overview.
    pub overviews: usize,
    /// Of those, the pages whose overview is not written.
    pub not_written: usize,
    /// Citations of passages a model was not shown, taken out of the overviews now on the pages.
    pub citations_dropped: usize,
}

/// What writing one page of the wiki did (S298).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WikiPageWritten {
    /// Whether the page opens with an overview.
    pub overview: bool,
    /// Whether that overview is not written: the page says so and keeps its facts.
    pub not_written: bool,
    /// Citations of passages a model was not shown, taken out of the overview now on the page.
    pub citations_dropped: usize,
}

/// A thing as the wiki tells it: the node that stands for its identity, with what its other names
/// and its other tellings add.
#[derive(Debug, Clone)]
struct Thing {
    node: Node,
    also: BTreeSet<String>,
    evidence: BTreeSet<String>,
}

#[derive(Debug, Clone)]
struct Link {
    from: NodeId,
    kind: String,
    to: NodeId,
    reason: String,
    evidence: Vec<String>,
}

fn is_event(n: &Node) -> bool {
    n.apex == "EVENT"
}

fn is_date(n: &Node) -> bool {
    n.kind == "DATE"
}

/// A figure: a value that is not a date.
fn is_figure(n: &Node) -> bool {
    n.apex == "VALUE" && !is_date(n)
}

fn is_entity(n: &Node) -> bool {
    !is_event(n) && n.apex != "VALUE"
}

/// Whether a type is a module's code: namespaced, and none of the base's.
fn is_code(kind: &str, base: &[&str]) -> bool {
    kind.contains('.') && !base.contains(&kind)
}

/// A type in plain words: a base type in lower case, a module's code as it is written.
fn kind_words(kind: &str) -> String {
    if kind.contains('.') {
        format!("`{kind}`")
    } else {
        kind.to_lowercase().replace('_', " ")
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A date at the precision the map holds it: a year stays a year, a month never becomes its first day.
fn when_words(date: &str) -> String {
    let parts: Vec<&str> = date.split('-').collect();
    let number = |s: &str, len: usize| -> Option<usize> {
        (s.len() == len && s.chars().all(|c| c.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let month = |s: &str| number(s, 2).filter(|m| (1..=12).contains(m));
    match parts.as_slice() {
        [y] if number(y, 4).is_some() => (*y).to_string(),
        [y, m] => match (number(y, 4), month(m)) {
            (Some(_), Some(m)) => format!("{} {y}", MONTHS[m - 1]),
            _ => date.to_string(),
        },
        [y, m, d] => match (number(y, 4), month(m), number(d, 2)) {
            (Some(_), Some(m), Some(d)) => format!("{d} {} {y}", MONTHS[m - 1]),
            _ => date.to_string(),
        },
        _ => date.to_string(),
    }
}

/// Whether `first` is dated after `second`, as far as both dates go: a month is not after a day in it.
fn dated_after(first: &str, second: &str) -> bool {
    let plain = |s: &str| s.len() >= 4 && s.chars().all(|c| c.is_ascii_digit() || c == '-');
    if !plain(first) || !plain(second) {
        return false;
    }
    let n = first.len().min(second.len());
    first[..n] > second[..n]
}

/// A name as a path's last part: lower case, letters and digits, the rest a dash.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(60).collect();
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "page".into() } else { out }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(text: &str, chars: usize) -> String {
    let flat = one_line(text);
    if flat.chars().count() <= chars {
        flat
    } else {
        format!("{}…", flat.chars().take(chars - 1).collect::<String>())
    }
}

/// A description no longer than a list shows.
fn described(text: String) -> String {
    cut(&text, 160)
}

/// The map as the wiki reads it: one thing per identity, each link once between the things that
/// stand for its ends.
struct Held {
    /// Each node joined to another, with the node that stands for its identity.
    stands: BTreeMap<NodeId, NodeId>,
    things: BTreeMap<NodeId, Thing>,
    links: Vec<Link>,
    /// Each thing's links, by their place in `links`.
    touching: BTreeMap<NodeId, Vec<usize>>,
}

impl Held {
    fn of(rows: &WikiRows) -> Self {
        let stands: BTreeMap<&NodeId, &NodeId> = rows
            .classes
            .iter()
            .flat_map(|(rep, members)| members.iter().map(move |m| (m, rep)))
            .collect();
        let stand = |id: &NodeId| -> NodeId { (*stands.get(id).unwrap_or(&id)).clone() };
        let mut things: BTreeMap<NodeId, Thing> = BTreeMap::new();
        // The node that stands for each identity first, so the others add to it.
        for n in rows.nodes.iter().filter(|n| stand(&n.id) == n.id) {
            things.insert(
                n.id.clone(),
                Thing {
                    node: n.clone(),
                    also: BTreeSet::new(),
                    evidence: BTreeSet::new(),
                },
            );
        }
        // Another telling of the same thing gives its name, and its date when the first has none: a
        // date the source states before one taken from its document.
        let mut others: Vec<&Node> = rows.nodes.iter().filter(|n| stand(&n.id) != n.id).collect();
        others.sort_by_key(|n| (n.date_inferred, n.occurred_at.clone(), n.id.clone()));
        for n in others {
            let Some(t) = things.get_mut(&stand(&n.id)) else {
                continue;
            };
            if n.name != t.node.name {
                t.also.insert(n.name.clone());
            }
            if t.node.occurred_at.is_none() && n.occurred_at.is_some() {
                t.node.occurred_at = n.occurred_at.clone();
                t.node.date_inferred = n.date_inferred;
            }
        }
        for (id, alias) in &rows.aliases {
            if let Some(t) = things.get_mut(&stand(id))
                && *alias != t.node.name
            {
                t.also.insert(alias.clone());
            }
        }
        for (id, ev) in &rows.node_evidence {
            if let Some(t) = things.get_mut(&stand(id)) {
                t.evidence.insert(ev.clone());
            }
        }
        let mut merged: BTreeMap<(NodeId, String, NodeId), Link> = BTreeMap::new();
        for e in &rows.edges {
            let (from, to) = (stand(&e.from), stand(&e.to));
            if e.kind == "SAME_AS"
                || from == to
                || !things.contains_key(&from)
                || !things.contains_key(&to)
            {
                continue;
            }
            let link = merged
                .entry((from.clone(), e.kind.clone(), to.clone()))
                .or_insert_with(|| Link {
                    from,
                    kind: e.kind.clone(),
                    to,
                    reason: one_line(e.reason.as_str()),
                    evidence: Vec::new(),
                });
            for id in &e.evidence_ids {
                if !link.evidence.contains(id) {
                    link.evidence.push(id.clone());
                }
            }
        }
        let links: Vec<Link> = merged.into_values().collect();
        let mut touching: BTreeMap<NodeId, Vec<usize>> = BTreeMap::new();
        for (i, l) in links.iter().enumerate() {
            touching.entry(l.from.clone()).or_default().push(i);
            touching.entry(l.to.clone()).or_default().push(i);
        }
        let stands = stands
            .into_iter()
            .map(|(m, rep)| (m.clone(), rep.clone()))
            .collect();
        Held {
            stands,
            things,
            links,
            touching,
        }
    }

    /// The thing that tells a node: itself, or the one that stands for its identity.
    fn standing(&self, id: &NodeId) -> Option<&Thing> {
        self.things.get(self.stands.get(id).unwrap_or(id))
    }

    fn name<'a>(&'a self, id: &'a NodeId) -> &'a str {
        self.things.get(id).map_or(id.as_str(), |t| &t.node.name)
    }

    fn links_of(&self, id: &NodeId) -> Vec<&Link> {
        self.touching
            .get(id)
            .map(|at| at.iter().map(|i| &self.links[*i]).collect())
            .unwrap_or_default()
    }

    /// A link as a line: its two ends, its type and its reason.
    fn link_line(&self, l: &Link) -> String {
        format!(
            "{} -{}-> {}: {}",
            self.name(&l.from),
            l.kind,
            self.name(&l.to),
            l.reason
        )
    }

    /// What a thing rests on: its own evidence, then its links'.
    fn evidence_of(&self, t: &Thing) -> Vec<String> {
        let mut out: Vec<String> = t.evidence.iter().cloned().collect();
        for l in self.links_of(&t.node.id) {
            for id in &l.evidence {
                if !out.contains(id) {
                    out.push(id.clone());
                }
            }
        }
        out
    }

    /// An event as a line: its date at its own precision, then its name.
    fn event_line(&self, t: &Thing) -> String {
        match &t.node.occurred_at {
            Some(date) if t.node.date_inferred => format!(
                "{} (its document's date): {}",
                when_words(date),
                t.node.name
            ),
            Some(date) => format!("{}: {}", when_words(date), t.node.name),
            None => format!("Undated: {}", t.node.name),
        }
    }

    /// Things in date order, the undated last, then by name.
    fn by_date<'a>(&self, mut things: Vec<&'a Thing>) -> Vec<&'a Thing> {
        things.sort_by_key(|t| {
            (
                t.node.occurred_at.is_none(),
                t.node.occurred_at.clone(),
                t.node.name.clone(),
                t.node.id.clone(),
            )
        });
        things
    }

    /// The documents a set of evidence comes from, each with how many of its passages, most first.
    fn sources(&self, evidence: &[String], passages: &BTreeMap<String, Passage>) -> Vec<Fact> {
        let mut by_path: BTreeMap<&str, usize> = BTreeMap::new();
        for id in evidence {
            if let Some(p) = passages.get(id) {
                *by_path.entry(p.path.as_str()).or_default() += 1;
            }
        }
        let mut listed: Vec<(&str, usize)> = by_path.into_iter().collect();
        listed.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        listed
            .into_iter()
            .map(|(path, n)| Fact::new(format!("{path}: {}", count(n, "passage")), []))
            .collect()
    }
}

/// What laying the pages out shares: the map as the wiki reads it, the passages, which entity has
/// which page, and the codes of modules the map carries.
struct Layout<'a> {
    held: &'a Held,
    passages: &'a BTreeMap<String, Passage>,
    /// Entities, the best connected first.
    entities: Vec<&'a Thing>,
    page_of: BTreeMap<NodeId, String>,
    codes: BTreeSet<&'a str>,
    /// Events in date order, the undated last.
    events: Vec<&'a Thing>,
    /// Figures by name.
    figures: Vec<&'a Thing>,
}

fn theme_path(code: &str) -> String {
    format!("themes/{}.md", slug(code))
}

impl<'a> Layout<'a> {
    fn of(held: &'a Held, passages: &'a BTreeMap<String, Passage>) -> Self {
        let mut entities: Vec<&Thing> = held
            .things
            .values()
            .filter(|t| is_entity(&t.node))
            .collect();
        entities.sort_by(|a, b| {
            let links = |t: &Thing| held.links_of(&t.node.id).len();
            links(b)
                .cmp(&links(a))
                .then(a.node.name.cmp(&b.node.name))
                .then(a.node.id.cmp(&b.node.id))
        });
        // The best connected get a page, under a name no other page has.
        let mut taken: BTreeSet<String> = BTreeSet::from(["index".to_string()]);
        let mut page_of: BTreeMap<NodeId, String> = BTreeMap::new();
        for t in entities
            .iter()
            .filter(|t| held.links_of(&t.node.id).len() >= WIKI_ENTITY_MIN_LINKS)
            .take(WIKI_ENTITY_PAGES)
        {
            let base = slug(&t.node.name);
            let mut name = base.clone();
            if taken.contains(&name) {
                name = format!("{base}-{}", slug(&t.node.kind));
            }
            let mut n = 2;
            while taken.contains(&name) {
                name = format!("{base}-{n}");
                n += 1;
            }
            taken.insert(name.clone());
            page_of.insert(t.node.id.clone(), format!("entities/{name}.md"));
        }
        // Each code of a module that a thing or a link of the map carries.
        let base_types: Vec<&str> = BASE_TYPES.iter().map(|(t, _)| *t).collect();
        let mut codes: BTreeSet<&str> = BTreeSet::new();
        for t in held.things.values() {
            if is_code(&t.node.kind, &base_types) {
                codes.insert(&t.node.kind);
            }
        }
        for l in &held.links {
            if is_code(&l.kind, BASE_EDGES) {
                codes.insert(&l.kind);
            }
        }
        let events = held.by_date(held.things.values().filter(|t| is_event(&t.node)).collect());
        let mut figures: Vec<&Thing> = held
            .things
            .values()
            .filter(|t| is_figure(&t.node))
            .collect();
        figures.sort_by(|a, b| {
            a.node
                .name
                .cmp(&b.node.name)
                .then(a.node.id.cmp(&b.node.id))
        });
        Layout {
            held,
            passages,
            entities,
            page_of,
            codes,
            events,
            figures,
        }
    }

    fn link_fact(&self, l: &Link) -> Fact {
        Fact::new(self.held.link_line(l), l.evidence.iter().cloned())
    }

    fn event_fact(&self, t: &Thing) -> Fact {
        Fact::new(self.held.event_line(t), self.held.evidence_of(t))
    }

    /// A figure with what it is a figure of: each link that touches it.
    fn figure_fact(&self, t: &Thing) -> Fact {
        let of: Vec<String> = self
            .held
            .links_of(&t.node.id)
            .iter()
            .map(|l| self.held.link_line(l))
            .collect();
        let kind = if self.codes.contains(t.node.kind.as_str()) {
            format!(" ({})", kind_words(&t.node.kind))
        } else {
            String::new()
        };
        let text = if of.is_empty() {
            format!("{}{kind}", t.node.name)
        } else {
            format!("{}{kind}. {}", t.node.name, of.join("; "))
        };
        Fact::new(text, self.held.evidence_of(t))
    }

    /// An entity as a list names it: its kind, its links and its page when it has one.
    fn entity_line(&self, t: &Thing) -> String {
        let page = self
            .page_of
            .get(&t.node.id)
            .map(|p| format!("; its page is `{p}`"))
            .unwrap_or_default();
        format!(
            "{} ({}): {}{page}",
            t.node.name,
            kind_words(&t.node.kind),
            count(self.held.links_of(&t.node.id).len(), "link")
        )
    }

    /// An entity on the front page: as a list names it, then its first links, so a reader sees what
    /// it did before opening its page.
    fn key_entity_fact(&self, t: &Thing) -> Fact {
        let links = self.held.links_of(&t.node.id);
        let mut text = format!(
            "{}. {}",
            self.entity_line(t),
            links
                .iter()
                .take(FRONT_LINKS)
                .map(|l| self.held.link_line(l))
                .collect::<Vec<_>>()
                .join("; ")
        );
        if links.len() > FRONT_LINKS {
            text.push_str(&format!("; and {} more", links.len() - FRONT_LINKS));
        }
        Fact::new(
            text,
            links
                .iter()
                .take(FRONT_LINKS)
                .flat_map(|l| l.evidence.iter().cloned()),
        )
    }

    fn sources(&self, evidence: &[String]) -> Section {
        Section::of(
            "Sources",
            self.held.sources(evidence, self.passages),
            PAGE_LINES,
            "No document is cited.",
        )
        .unasked()
    }

    /// A well-connected entity's page: what happened to it in date order, how it connects, its
    /// figures, quotes and sources.
    fn entity_page(&self, t: &Thing, path: &str) -> WikiPage {
        let held = self.held;
        let links = held.links_of(&t.node.id);
        // The themes it falls under: its own code, its links' and those of what it is linked to.
        let mut themes: BTreeSet<String> = BTreeSet::new();
        let mut with_event: BTreeMap<NodeId, Vec<&Link>> = BTreeMap::new();
        let (mut connects, mut amounts) = (Vec::new(), Vec::new());
        for l in &links {
            let other = if l.from == t.node.id { &l.to } else { &l.from };
            if let Some(o) = held.things.get(other)
                && self.codes.contains(o.node.kind.as_str())
            {
                themes.insert(theme_path(&o.node.kind));
            }
            match held.things.get(other) {
                Some(o) if is_event(&o.node) => {
                    with_event.entry(o.node.id.clone()).or_default().push(l);
                }
                Some(o) if is_figure(&o.node) => amounts.push(*l),
                _ => connects.push(*l),
            }
        }
        let happened: Vec<Fact> = held
            .by_date(
                with_event
                    .keys()
                    .filter_map(|id| held.things.get(id))
                    .collect(),
            )
            .into_iter()
            .map(|e| {
                let ls = &with_event[&e.node.id];
                Fact::new(
                    format!(
                        "{}. {}",
                        held.event_line(e),
                        ls.iter()
                            .map(|l| held.link_line(l))
                            .collect::<Vec<_>>()
                            .join("; ")
                    ),
                    ls.iter().flat_map(|l| l.evidence.iter().cloned()),
                )
            })
            .collect();
        let rests_on = held.evidence_of(t);
        let quotes: Vec<Fact> = rests_on
            .iter()
            .filter_map(|id| self.passages.get(id).map(|p| (id, p)))
            .take(QUOTES)
            .map(|(id, p)| {
                Fact::new(
                    format!("\"{}\"", cut(&p.snippet, QUOTE_CHARS)),
                    [id.clone()],
                )
            })
            .collect();
        let mut lead = vec![format!("- Kind: {}.", kind_words(&t.node.kind))];
        if !t.also.is_empty() {
            lead.push(format!(
                "- Also named: {}.",
                t.also.iter().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        lead.push(format!("- Links: {}.", links.len()));
        if self.codes.contains(t.node.kind.as_str()) {
            themes.insert(theme_path(&t.node.kind));
        }
        for l in links
            .iter()
            .filter(|l| self.codes.contains(l.kind.as_str()))
        {
            themes.insert(theme_path(&l.kind));
        }
        if !themes.is_empty() {
            lead.push(format!(
                "- Themes: {}.",
                themes
                    .iter()
                    .map(|p| format!("`{p}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        WikiPage {
            path: path.to_string(),
            title: t.node.name.clone(),
            description: described(format!(
                "What the project knows about {}: {}, {} and {}.",
                t.node.name,
                count(happened.len(), "event"),
                count(connects.len(), "other link"),
                count(amounts.len(), "figure")
            )),
            lead,
            sections: vec![
                Section::of(
                    "What happened",
                    happened,
                    PAGE_LINES,
                    "No event of the map is linked to it.",
                ),
                Section::of(
                    "How it connects",
                    connects.iter().map(|l| self.link_fact(l)).collect(),
                    PAGE_LINES,
                    "No link to another thing.",
                ),
                Section::of(
                    "Figures",
                    amounts.iter().map(|l| self.link_fact(l)).collect(),
                    PAGE_LINES,
                    "No figure is linked to it.",
                ),
                Section::of("Quotes", quotes, QUOTES, "No passage is kept for it."),
                self.sources(&rests_on),
            ],
            overview: true,
        }
    }

    /// Every entity, the best connected first, each with its page when it has one.
    fn entities_page(&self) -> WikiPage {
        let own = if self.page_of.len() == 1 {
            "its"
        } else {
            "their"
        };
        WikiPage {
            path: ENTITIES_INDEX_PATH.into(),
            title: "Entities".into(),
            description: described(format!(
                "Every entity of the map, the best connected first: {}, {} with a page of {own} own.",
                self.entities.len(),
                self.page_of.len()
            )),
            lead: vec![format!(
                "- An entity with at least {WIKI_ENTITY_MIN_LINKS} links has a page of its own, the \
                 {WIKI_ENTITY_PAGES} best connected at most."
            )],
            sections: vec![Section::of(
                "Entities",
                self.entities
                    .iter()
                    .map(|t| Fact::new(self.entity_line(t), []))
                    .collect(),
                LISTED_ENTITIES,
                "None.",
            )],
            overview: false,
        }
    }

    /// A page for one code of a module: what falls under it here, linking up to its Reference page.
    fn theme_page(&self, code: &str) -> WikiPage {
        let held = self.held;
        let members: Vec<&Thing> = held.by_date(
            held.things
                .values()
                .filter(|t| t.node.kind == code)
                .collect(),
        );
        let ids: BTreeSet<&NodeId> = members.iter().map(|t| &t.node.id).collect();
        let of_type: Vec<&Link> = held.links.iter().filter(|l| l.kind == code).collect();
        let among: Vec<&Link> = held
            .links
            .iter()
            .filter(|l| l.kind != code && (ids.contains(&l.from) || ids.contains(&l.to)))
            .collect();
        let mut rests_on: Vec<String> = Vec::new();
        for id in members
            .iter()
            .flat_map(|t| held.evidence_of(t))
            .chain(of_type.iter().flat_map(|l| l.evidence.iter().cloned()))
        {
            if !rests_on.contains(&id) {
                rests_on.push(id);
            }
        }
        let (module, name) = code.split_once('.').unwrap_or(("", code));
        WikiPage {
            path: theme_path(code),
            title: format!("Theme: {code}"),
            description: described(format!(
                "What falls under the code {code} in this project: {} and {}.",
                count(members.len(), "thing"),
                count(of_type.len(), "link")
            )),
            lead: vec![
                format!("- Code: `{code}`, of the module `{module}`."),
                format!(
                    "- What it means: the module's Reference page for it, \
                     `reference/{module}/codes/{}.md`.",
                    slug(name)
                ),
            ],
            sections: vec![
                Section::of(
                    "What falls under it",
                    members
                        .iter()
                        .map(|t| {
                            let text = if t.node.occurred_at.is_some() {
                                held.event_line(t)
                            } else {
                                t.node.name.clone()
                            };
                            Fact::new(text, held.evidence_of(t))
                        })
                        .collect(),
                    PAGE_LINES,
                    "Nothing of the map is of this type.",
                ),
                Section::of(
                    "Links of this type",
                    of_type.iter().map(|l| self.link_fact(l)).collect(),
                    PAGE_LINES,
                    "No link of the map is of this type.",
                ),
                Section::of(
                    "How they connect",
                    among.iter().map(|l| self.link_fact(l)).collect(),
                    PAGE_LINES,
                    "No other link touches them.",
                ),
                self.sources(&rests_on),
            ],
            overview: true,
        }
    }

    fn dated(&self) -> Vec<&'a Thing> {
        self.events
            .iter()
            .copied()
            .filter(|t| t.node.occurred_at.is_some())
            .collect()
    }

    /// Every dated event at its own precision, a year to a section, then the undated.
    fn timeline_page(&self) -> WikiPage {
        let dated = self.dated();
        let undated: Vec<&Thing> = self
            .events
            .iter()
            .copied()
            .filter(|t| t.node.occurred_at.is_none())
            .collect();
        let mut sections: Vec<Section> = Vec::new();
        let mut room = TIMELINE_LINES;
        for t in &dated {
            let year: String = t
                .node
                .occurred_at
                .as_deref()
                .unwrap_or_default()
                .chars()
                .take(4)
                .collect();
            if sections.last().is_none_or(|s| s.heading != year) {
                sections.push(Section::of(&year, Vec::new(), usize::MAX, ""));
            }
            if let Some(s) = sections.last_mut() {
                if room > 0 {
                    s.facts.push(self.event_fact(t));
                    room -= 1;
                } else {
                    s.left_out += 1;
                }
            }
        }
        if dated.is_empty() {
            sections.push(Section::of(
                "Dated events",
                Vec::new(),
                0,
                "No event of the map has a date.",
            ));
        }
        if !undated.is_empty() {
            sections.push(Section::of(
                "Undated",
                undated
                    .iter()
                    .map(|t| Fact::new(t.node.name.clone(), self.held.evidence_of(t)))
                    .collect(),
                PAGE_LINES,
                "",
            ));
        }
        WikiPage {
            path: TIMELINE_PATH.into(),
            title: "Timeline".into(),
            description: described(format!(
                "Every dated event of the map in date order, each at the precision its source \
                 gives: {} dated, {} undated.",
                dated.len(),
                undated.len()
            )),
            lead: vec![format!(
                "- {} and {} with no date.",
                count(dated.len(), "dated event"),
                undated.len()
            )],
            sections,
            overview: false,
        }
    }

    /// Every figure, with what it is a figure of.
    fn figures_page(&self) -> WikiPage {
        WikiPage {
            path: FIGURES_PATH.into(),
            title: "Figures".into(),
            description: described(format!(
                "Every figure of the map with what it measures: {}.",
                count(self.figures.len(), "figure")
            )),
            lead: vec![format!("- {}.", count(self.figures.len(), "figure"))],
            sections: vec![Section::of(
                "Figures",
                self.figures.iter().map(|t| self.figure_fact(t)).collect(),
                FIGURE_LINES,
                "The map holds no figure.",
            )],
            overview: false,
        }
    }

    /// What is worth checking: names that may be one, documents never extracted, and links that run
    /// backwards in time.
    fn worth_checking(&self, rows: &WikiRows) -> Vec<Fact> {
        let held = self.held;
        let mut worth: Vec<Fact> = Vec::new();
        for p in &rows.unsure {
            let (Some(a), Some(b)) = (held.standing(&p.a), held.standing(&p.b)) else {
                continue;
            };
            if a.node.id == b.node.id {
                continue;
            }
            worth.push(Fact::new(
                format!(
                    "May be one event: \"{}\" and \"{}\". The judge said {}, at a confidence of \
                     {:.2}: not sure enough to join them or to leave them.",
                    a.node.name,
                    b.node.name,
                    if p.same { "the same" } else { "different" },
                    p.confidence
                ),
                [],
            ));
        }
        let mut by_name: BTreeMap<(&str, String), Vec<&Thing>> = BTreeMap::new();
        for t in self.entities.iter().copied() {
            let key = cc_graph::name_key(&t.node.name);
            if !key.is_empty() {
                by_name
                    .entry((t.node.apex.as_str(), key))
                    .or_default()
                    .push(t);
            }
        }
        for group in by_name.values().filter(|g| g.len() > 1) {
            let mut group = group.clone();
            group.sort_by(|a, b| a.node.id.cmp(&b.node.id));
            for other in &group[1..] {
                worth.push(Fact::new(
                    format!(
                        "May be one: \"{}\" ({}) and \"{}\" ({}) share a name and are not joined.",
                        group[0].node.name,
                        kind_words(&group[0].node.kind),
                        other.node.name,
                        kind_words(&other.node.kind)
                    ),
                    [],
                ));
            }
        }
        for path in &rows.never_extracted {
            worth.push(Fact::new(
                format!("Never extracted: {path} was read, and nothing of it is in the map."),
                [],
            ));
        }
        for l in held
            .links
            .iter()
            .filter(|l| ORDERED_LINKS.contains(&l.kind.as_str()))
        {
            let date = |id: &NodeId| held.things.get(id).and_then(|t| t.node.occurred_at.clone());
            if let (Some(first), Some(second)) = (date(&l.from), date(&l.to))
                && dated_after(&first, &second)
            {
                worth.push(Fact::new(
                    format!(
                        "Runs backwards in time: {} -{}-> {}, yet the first is dated {} and the \
                         second {}.",
                        held.name(&l.from),
                        l.kind,
                        held.name(&l.to),
                        when_words(&first),
                        when_words(&second)
                    ),
                    [],
                ));
            }
        }
        worth
    }

    /// The front page: what the map holds, its key entities, the latest events, what led to what,
    /// its figures and themes, its sources, and what is worth checking.
    fn front_page(&self, worth: Vec<Fact>) -> WikiPage {
        let held = self.held;
        let dated = self.dated();
        let own = if self.page_of.len() == 1 {
            "its"
        } else {
            "their"
        };
        let mut lead = vec![
            format!(
                "- The map holds {} and {}, from {}.",
                count(held.things.len(), "thing"),
                count(held.links.len(), "link"),
                count(
                    self.passages
                        .values()
                        .map(|p| p.path.as_str())
                        .collect::<BTreeSet<_>>()
                        .len(),
                    "document"
                )
            ),
            format!(
                "- Events: {} dated and {} undated, on `{TIMELINE_PATH}`.",
                dated.len(),
                self.events.len() - dated.len()
            ),
            format!("- Figures: {}, on `{FIGURES_PATH}`.", self.figures.len()),
        ];
        if !self.entities.is_empty() {
            lead.push(format!(
                "- Entities: {}, {} with a page of {own} own, listed on `{ENTITIES_INDEX_PATH}`.",
                self.entities.len(),
                self.page_of.len()
            ));
        }
        let mut latest = Section::of(
            "Latest on the timeline",
            dated
                .iter()
                .skip(dated.len().saturating_sub(FRONT_LINES))
                .map(|t| self.event_fact(t))
                .collect(),
            FRONT_LINES,
            "No event of the map has a date.",
        );
        latest.left_out = dated.len().saturating_sub(FRONT_LINES);
        let mut sections = vec![
            Section::of(
                "Key entities",
                self.entities
                    .iter()
                    .filter(|t| !held.links_of(&t.node.id).is_empty())
                    .map(|t| self.key_entity_fact(t))
                    .collect(),
                FRONT_LINES,
                "No entity of the map has a link.",
            ),
            latest,
            Section::of(
                "Events with no date",
                self.events
                    .iter()
                    .filter(|t| t.node.occurred_at.is_none())
                    .map(|t| Fact::new(t.node.name.clone(), held.evidence_of(t)))
                    .collect(),
                FRONT_LINES,
                "Every event of the map has a date.",
            ),
            Section::of(
                "What led to what",
                held.links
                    .iter()
                    .filter(|l| ORDERED_LINKS.contains(&l.kind.as_str()))
                    .map(|l| self.link_fact(l))
                    .collect(),
                FRONT_LINES,
                "The map holds no link saying one thing led to another.",
            ),
            Section::of(
                "Figures",
                self.figures.iter().map(|t| self.figure_fact(t)).collect(),
                FRONT_LINES,
                "The map holds no figure.",
            ),
        ];
        if !self.codes.is_empty() {
            sections.push(Section::of(
                "Themes",
                self.codes
                    .iter()
                    .map(|code| {
                        let things = held.things.values().filter(|t| t.node.kind == *code);
                        let links = held.links.iter().filter(|l| l.kind == *code);
                        Fact::new(
                            format!(
                                "`{code}`: {} and {}; its page is `{}`",
                                count(things.count(), "thing"),
                                count(links.count(), "link"),
                                theme_path(code)
                            ),
                            [],
                        )
                    })
                    .collect(),
                PAGE_LINES,
                "",
            ));
        }
        let cited: Vec<String> = self.passages.keys().cloned().collect();
        let mut sources = self.sources(&cited);
        sources.left_out += sources.facts.len().saturating_sub(PAGE_LINES / 2);
        sources.facts.truncate(PAGE_LINES / 2);
        sections.push(sources);
        let checks = worth.len();
        sections.push(
            Section::of("Worth checking", worth, PAGE_LINES, "Nothing stands out.").unasked(),
        );
        WikiPage {
            path: WIKI_OVERVIEW_PATH.into(),
            title: "What this project knows".into(),
            description: described(format!(
                "The front page: what the map holds, its key entities, the latest events, its \
                 figures, and {} worth checking.",
                match checks {
                    0 => "nothing".to_string(),
                    n => count(n, "thing"),
                }
            )),
            lead,
            sections,
            overview: true,
        }
    }
}

/// Lays the wiki's pages out from the rows. The same rows always give the same pages; a map that
/// holds nothing gives none.
pub fn plan_wiki(rows: &WikiRows) -> WikiPlan {
    let held = Held::of(rows);
    if held.things.is_empty() {
        return WikiPlan::default();
    }
    let passages: BTreeMap<String, Passage> = rows
        .evidence
        .iter()
        .map(|e| {
            (
                e.id.clone(),
                Passage {
                    path: rows
                        .documents
                        .get(&e.doc_id)
                        .cloned()
                        .unwrap_or_else(|| e.doc_id.clone()),
                    start: e.start,
                    end: e.end,
                    snippet: e.snippet.clone(),
                },
            )
        })
        .collect();
    let layout = Layout::of(&held, &passages);
    let mut pages: Vec<WikiPage> = layout
        .entities
        .iter()
        .filter_map(|t| {
            layout
                .page_of
                .get(&t.node.id)
                .map(|path| layout.entity_page(t, path))
        })
        .collect();
    if !layout.entities.is_empty() {
        pages.push(layout.entities_page());
    }
    pages.extend(layout.codes.iter().map(|code| layout.theme_page(code)));
    pages.push(layout.timeline_page());
    pages.push(layout.figures_page());
    let worth = layout.worth_checking(rows);
    let worth_checking = worth.len();
    pages.push(layout.front_page(worth));
    pages.sort_by(|a, b| a.path.cmp(&b.path));
    // A thing's page is reached from every node that tells it, not only the one standing for it.
    let mut page_of = layout.page_of.clone();
    for (rep, members) in &rows.classes {
        if let Some(path) = layout.page_of.get(rep) {
            for m in members {
                page_of.entry(m.clone()).or_insert_with(|| path.clone());
            }
        }
    }
    let (entities, entity_pages, themes, events, figures) = (
        layout.entities.len(),
        layout.page_of.len(),
        layout.codes.len(),
        layout.events.len(),
        layout.figures.len(),
    );
    WikiPlan {
        pages,
        passages,
        page_of,
        entities,
        entity_pages,
        themes,
        events,
        figures,
        worth_checking,
    }
}

impl WikiPlan {
    /// The path of the page a node's thing has, when it has one of its own: only the best-connected
    /// entities do (S062).
    pub fn entity_page(&self, node: &NodeId) -> Option<&str> {
        self.page_of.get(node).map(String::as_str)
    }

    /// What a model is asked for each page that opens with an overview, by path. `instructions` is
    /// what it is told beside the facts: a change to either is another question.
    pub fn questions(&self, instructions: &str) -> Vec<WikiQuestion> {
        self.pages
            .iter()
            .filter(|p| p.overview)
            .map(|p| self.question(p, instructions))
            .collect()
    }

    fn question(&self, page: &WikiPage, instructions: &str) -> WikiQuestion {
        let mut shown: Vec<String> = Vec::new();
        let mut text = format!("PAGE: {}\n", page.title);
        for l in &page.lead {
            text.push_str(&format!("{l}\n"));
        }
        for s in page.sections.iter().filter(|s| s.asked) {
            text.push_str(&format!("\n## {}\n", s.heading));
            if s.facts.is_empty() {
                text.push_str(&format!("{}\n", s.none));
            }
            for f in &s.facts {
                let mut handles = String::new();
                for id in f
                    .evidence
                    .iter()
                    .filter(|id| self.passages.contains_key(*id))
                    .take(HANDLES_A_FACT)
                {
                    let at = match shown.iter().position(|s| s == id) {
                        Some(at) => at,
                        None if shown.len() < SHOWN_PASSAGES => {
                            shown.push(id.clone());
                            shown.len() - 1
                        }
                        None => continue,
                    };
                    handles.push_str(&format!(" [e{}]", at + 1));
                }
                text.push_str(&format!("- {}{handles}\n", f.text));
            }
            if s.left_out > 0 {
                text.push_str(&format!("- … and {} more, not shown.\n", s.left_out));
            }
        }
        text.push_str("\nPASSAGES (cite one by its handle in square brackets):\n");
        if shown.is_empty() {
            text.push_str("None.\n");
        }
        for (i, id) in shown.iter().enumerate() {
            if let Some(p) = self.passages.get(id) {
                text.push_str(&format!(
                    "[e{}] {}: \"{}\"\n",
                    i + 1,
                    p.path,
                    cut(&p.snippet, QUOTE_CHARS)
                ));
            }
        }
        let mut h = Sha256::new();
        h.update(instructions.as_bytes());
        h.update([0]);
        h.update(text.as_bytes());
        WikiQuestion {
            path: page.path.clone(),
            title: page.title.clone(),
            text,
            shown,
            asked: hex::encode(h.finalize())[..16].to_string(),
        }
    }

    /// The documents a fact's evidence comes from, as a page says them after the fact.
    fn source_words(&self, evidence: &[String]) -> String {
        let mut paths: Vec<&str> = Vec::new();
        for id in evidence {
            if let Some(p) = self.passages.get(id)
                && !paths.contains(&p.path.as_str())
            {
                paths.push(&p.path);
            }
        }
        match paths.as_slice() {
            [] => String::new(),
            [one] => format!(" Source: {one}."),
            [a, b] => format!(" Sources: {a} and {b}."),
            [a, b, rest @ ..] => format!(" Sources: {a}, {b} and {} more.", rest.len()),
        }
    }

    /// A page's body: its title, its overview when it opens with one, then its facts.
    fn body(&self, page: &WikiPage, overview: Option<&str>) -> String {
        let mut out = format!("# {}\n\n{MAP_NOT_SOURCE}\n", page.title);
        if let Some(block) = overview {
            out.push_str(&format!("\n## Overview\n\n{block}"));
        }
        if !page.lead.is_empty() {
            out.push('\n');
            for l in &page.lead {
                out.push_str(&format!("{l}\n"));
            }
        }
        for s in &page.sections {
            out.push_str(&format!("\n## {}\n\n", s.heading));
            if s.facts.is_empty() {
                out.push_str(&format!("{}\n", s.none));
            }
            for f in &s.facts {
                let stop = if f.text.ends_with(['.', '"', '?', '!']) {
                    ""
                } else {
                    "."
                };
                out.push_str(&format!(
                    "- {}{stop}{}\n",
                    f.text,
                    self.source_words(&f.evidence)
                ));
            }
            if s.left_out > 0 {
                out.push_str(&format!("- … and {} more, not shown.\n", s.left_out));
            }
        }
        out
    }
}

impl WikiQuestion {
    /// How many passages the question shows.
    pub fn passages_shown(&self) -> usize {
        self.shown.len()
    }
}

/// Whether what stands between two square brackets is a citation: handles (`e3`) or evidence ids
/// (`ev_…`), one or several. Gives each as written.
fn citations(inner: &str) -> Option<Vec<String>> {
    let tokens: Vec<String> = inner
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|t| !t.is_empty() && *t != "and")
        .map(str::to_lowercase)
        .collect();
    let cites = |t: &String| {
        let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
        t.strip_prefix("ev_")
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric()))
            || t.strip_prefix('e').is_some_and(digits)
    };
    (!tokens.is_empty() && tokens.iter().all(cites)).then_some(tokens)
}

/// A model's overview as a page keeps it: one paragraph, each citation of a passage it was shown
/// kept, each citation of anything else taken out and counted, and no more than [`WIKI_CHARS`], cut
/// at a sentence's end. Gives the paragraph, the handles it cites, and how many citations went.
fn kept_overview(reply: &str, shown: usize) -> (String, Vec<usize>, usize) {
    let flat = one_line(reply);
    let mut out = String::with_capacity(flat.len());
    let (mut cited, mut dropped) = (Vec::new(), 0);
    let mut rest = flat.as_str();
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after
            .find(']')
            .and_then(|close| citations(&after[..close]).map(|tokens| (close, tokens)))
        {
            Some((close, tokens)) => {
                let mut kept: Vec<usize> = Vec::new();
                for t in &tokens {
                    match t.strip_prefix('e').and_then(|n| n.parse::<usize>().ok()) {
                        Some(n) if (1..=shown).contains(&n) => {
                            if !kept.contains(&n) {
                                kept.push(n);
                            }
                        }
                        _ => dropped += 1,
                    }
                }
                if kept.is_empty() {
                    // The space before a citation taken out goes with it.
                    if out.ends_with(' ') {
                        out.pop();
                    }
                } else {
                    for n in &kept {
                        out.push_str(&format!("[e{n}]"));
                        if !cited.contains(n) {
                            cited.push(*n);
                        }
                    }
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let out = out.trim().to_string();
    cited.sort_unstable();
    if out.chars().count() <= WIKI_CHARS {
        return (out, cited, dropped);
    }
    let cut: String = out.chars().take(WIKI_CHARS).collect();
    let end = cut.rfind(". ").map_or(cut.len(), |i| i + 1);
    let cut = cut[..end].trim().to_string();
    cited.retain(|n| cut.contains(&format!("[e{n}]")));
    (cut, cited, dropped)
}

/// Whether a model's reply says enough to be a page's overview, as the page would keep it: at least
/// [`WIKI_MIN_CHARS`] once the citations of what it was not shown are out.
pub fn overview_says_enough(reply: &str, question: &WikiQuestion) -> bool {
    kept_overview(reply, question.shown.len()).0.chars().count() >= WIKI_MIN_CHARS
}

/// What a page's overview says, up to a citation, with the passages it cites there (S432).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    pub text: String,
    pub passages: Vec<ToldFrom>,
}

/// A passage an overview cites, as its page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToldFrom {
    /// The document's path.
    pub path: String,
    pub start: usize,
    pub end: usize,
    /// The passage's words as the page quotes them, cut where they are long.
    pub quote: String,
}

/// The passage a line under an overview lists ([`overview_block`]), with its handle's number.
fn listed_passage(line: &str) -> Option<(usize, ToldFrom)> {
    let (n, rest) = line.strip_prefix("- [e")?.split_once("] ")?;
    let (place, quote) = rest.split_once(": \"")?;
    let (path, span) = place.rsplit_once(", characters ")?;
    let (start, end) = span.split_once('–')?;
    Some((
        n.parse().ok()?,
        ToldFrom {
            path: path.to_string(),
            start: start.parse().ok()?,
            end: end.parse().ok()?,
            quote: quote.strip_suffix('"').unwrap_or(quote).to_string(),
        },
    ))
}

/// What the overview at the top of a page of the wiki says, as [`overview_block`] wrote it: its words
/// up to each citation, from the start of the sentence, with the passages cited there. Words no citation follows are left out: nothing
/// is known of what they rest on. Empty for a page with no overview written.
pub fn told_by_overview(body_md: &str) -> Vec<Told> {
    let Some((_, after)) = body_md.split_once("\n## Overview\n\n") else {
        return Vec::new();
    };
    let mut lines = after.lines();
    let words = lines.next().unwrap_or_default();
    let listed: BTreeMap<usize, ToldFrom> = lines
        .take_while(|l| !l.starts_with("## "))
        .filter_map(listed_passage)
        .collect();
    let mut out: Vec<Told> = Vec::new();
    let (mut sentence, mut cited_in_it, mut rest) = (String::new(), false, words);
    while let Some(open) = rest.find("[e") {
        let (cited, after) = citations_at(&rest[open..]);
        // A bracket that is no citation stays in the words.
        let upto = if cited.is_empty() { open + 2 } else { open };
        match sentence_end(&rest[..upto]).filter(|_| cited_in_it) {
            Some(end) => {
                sentence = rest[end..upto].to_string();
                cited_in_it = false;
            }
            None => sentence.push_str(&rest[..upto]),
        }
        if cited.is_empty() {
            rest = &rest[upto..];
            continue;
        }
        rest = after;
        sentence.truncate(sentence.trim_end().len());
        cited_in_it = true;
        let passages: Vec<ToldFrom> = cited
            .iter()
            .filter_map(|n| listed.get(n).cloned())
            .collect();
        let text = sentence.trim_start().to_string();
        if !text.is_empty() && !passages.is_empty() {
            out.push(Told { text, passages });
        }
    }
    out
}

/// The citations `text` opens with, "[e1][e3]" or "[e1] [e3]", and what follows them; none when the
/// bracket it opens with is no citation.
fn citations_at(text: &str) -> (Vec<usize>, &str) {
    let mut cited = Vec::new();
    let mut at = text;
    while let Some((n, after)) = at
        .trim_start()
        .strip_prefix("[e")
        .and_then(|r| r.split_once(']'))
        .and_then(|(n, after)| Some((n.parse::<usize>().ok()?, after)))
    {
        cited.push(n);
        at = after;
    }
    (cited, at)
}

/// Where the first sentence of `text` ends, its full stop and the space after it passed.
fn sentence_end(text: &str) -> Option<usize> {
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if matches!(c, '.' | '!' | '?') && chars.peek().is_none_or(|(_, n)| n.is_whitespace()) {
            return Some(i + c.len_utf8());
        }
    }
    None
}

/// An overview kept for a page.
struct KeptOverview {
    asked: String,
    words: String,
    model: String,
}

impl Codex<'_> {
    /// The overviews kept, by their page's path.
    fn overviews_kept(&self) -> Result<BTreeMap<String, KeptOverview>> {
        self.store
            .db()
            .rows(
                "SELECT path, asked, words, model FROM codex_wiki_overview ORDER BY path",
                &[],
            )?
            .iter()
            .map(|r| {
                Ok((
                    r.text(0)?.to_string(),
                    KeptOverview {
                        asked: r.text(1)?.to_string(),
                        words: r.text(2)?.to_string(),
                        model: r.text(3)?.to_string(),
                    },
                ))
            })
            .collect()
    }

    /// The questions still owed an answer, in the order given: each page with no overview kept, or
    /// with one that answers another question, as its facts have changed since. A page whose facts
    /// are as they were is not listed, so it costs no model call.
    pub fn overviews_due(&self, questions: &[WikiQuestion]) -> Result<Vec<WikiQuestion>> {
        let kept = self.overviews_kept()?;
        Ok(questions
            .iter()
            .filter(|q| kept.get(&q.path).is_none_or(|k| k.asked != q.asked))
            .cloned()
            .collect())
    }

    /// Keeps a model's reply as a page's overview, under the question it answers. A reply that says
    /// nothing once the citations of what it was not shown are out is refused.
    pub fn keep_overview(&self, question: &WikiQuestion, reply: &str, model: &str) -> Result<()> {
        if kept_overview(reply, question.shown.len()).0.is_empty() {
            return Err(CodexError::EmptyField("overview"));
        }
        self.store.db().exec(
            "INSERT INTO codex_wiki_overview (path, asked, words, model) VALUES (?, ?, ?, ?)
             ON CONFLICT (path) DO UPDATE SET asked = excluded.asked, words = excluded.words,
                 model = excluded.model",
            &[
                question.path.as_str().into(),
                question.asked.as_str().into(),
                one_line(reply).into(),
                model.into(),
            ],
        )?;
        Ok(())
    }

    /// Writes the wiki's pages from the plan and deletes the pages of an earlier wiki it no longer
    /// gives: each page as [`Codex::write_wiki_page`] writes it, then [`Codex::finish_wiki`]. Why an
    /// overview is not written comes from `not_written` (by path) when the caller knows.
    pub fn write_wiki(
        &self,
        run: &str,
        plan: &WikiPlan,
        questions: &[WikiQuestion],
        not_written: &BTreeMap<String, String>,
    ) -> Result<WikiWritten> {
        let mut written = WikiWritten::default();
        for page in &plan.pages {
            let question = questions.iter().find(|q| q.path == page.path);
            let one = self.write_wiki_page(
                run,
                plan,
                page,
                question,
                not_written.get(&page.path).map(String::as_str),
            )?;
            written.overviews += usize::from(one.overview);
            written.not_written += usize::from(one.not_written);
            written.citations_dropped += one.citations_dropped;
        }
        written.pages = plan.pages.len();
        written.removed = self.finish_wiki(plan)?;
        Ok(written)
    }

    /// Writes one page of the wiki from the plan (S298), whatever the others are. A page that opens
    /// with an overview (`question` is what its model was asked) has the one kept for that
    /// question, with each citation of a passage the model was not shown taken out and counted on
    /// the page; a page with none keeps its facts and says the overview is not written, with
    /// `why_not` when the caller knows. The page is marked with the map as it is now, so it is
    /// served stale once the map changes.
    pub fn write_wiki_page(
        &self,
        run: &str,
        plan: &WikiPlan,
        page: &WikiPage,
        question: Option<&WikiQuestion>,
        why_not: Option<&str>,
    ) -> Result<WikiPageWritten> {
        let mut written = WikiPageWritten::default();
        let overview = match question {
            None => None,
            Some(q) => {
                written.overview = true;
                let kept = self.overviews_kept()?;
                Some(match kept.get(&q.path).filter(|k| k.asked == q.asked) {
                    Some(k) => {
                        let (words, cited, dropped) = kept_overview(&k.words, q.shown.len());
                        written.citations_dropped = dropped;
                        overview_block(plan, q, &words, &cited, dropped, &k.model)
                    }
                    None => {
                        written.not_written = true;
                        format!(
                            "The overview is not written: {} The facts below are whole. It is \
                             asked for again when the wiki is next written.\n",
                            why_not.unwrap_or("it has not been asked for yet.")
                        )
                    }
                })
            }
        };
        self.write(
            Writer::Wiki,
            &Page {
                path: page.path.clone(),
                title: page.title.clone(),
                description: page.description.clone(),
                body_md: plan.body(page, overview.as_deref()),
                written_by_run: run.to_string(),
                as_of: String::new(),
                basis: Basis::Graph,
                written_at: String::new(),
                stale: None,
                annotations: Vec::new(),
            },
        )?;
        Ok(written)
    }

    /// Ends a writing of the wiki (S298): the pages of an earlier wiki that `plan` no longer gives
    /// are deleted, each overview kept for one of them with it, and how many pages went is given.
    pub fn finish_wiki(&self, plan: &WikiPlan) -> Result<usize> {
        let keep: Vec<String> = plan.pages.iter().map(|p| p.path.clone()).collect();
        let removed = self.clear(Writer::Wiki, &keep)?;
        // An overview of a page the wiki no longer has goes with it.
        for path in self.overviews_kept()?.keys().filter(|p| !keep.contains(p)) {
            self.store.db().exec(
                "DELETE FROM codex_wiki_overview WHERE path = ?",
                &[path.as_str().into()],
            )?;
        }
        Ok(removed)
    }
}

/// An overview as its page shows it: the paragraph, who wrote it, what was taken out, and each
/// passage it cites.
fn overview_block(
    plan: &WikiPlan,
    question: &WikiQuestion,
    words: &str,
    cited: &[usize],
    dropped: usize,
    model: &str,
) -> String {
    let mut out = format!("{words}\n\n- Written by: {model}, from the facts on this page.\n");
    if dropped > 0 {
        out.push_str(&format!(
            "- {} it gave {} to nothing it was shown and {} taken out.\n",
            count(dropped, "citation"),
            if dropped == 1 { "is" } else { "are" },
            if dropped == 1 { "was" } else { "were" }
        ));
    }
    for n in cited {
        if let Some(p) = question
            .shown
            .get(n - 1)
            .and_then(|id| plan.passages.get(id))
        {
            out.push_str(&format!(
                "- [e{n}] {}, characters {}–{}: \"{}\"\n",
                p.path,
                p.start,
                p.end,
                cut(&p.snippet, QUOTE_CHARS)
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests;
