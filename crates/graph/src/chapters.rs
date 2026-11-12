//! Chapters (S052): stable parts of a project that depend on no question, so it can be read in parts
//! that stay put as it grows. Every link and every event is a **member**, and every member lies in
//! exactly one chapter.
//!
//! - **The partition is kept rows.** The first partition groups members into threads (events joined by
//!   [`THREAD_LINKS`], each link with its event), then packs the threads in time order, a chapter at
//!   most [`CHAPTER_MAX_CHARS`]. After that a new member joins the chapter of what it touches, and what
//!   touches nothing placed is packed the same way, from the last chapter on. A placed member never moves: a
//!   full chapter is continued in a new one, never split, so a handle (`c3.12`) names one member for
//!   good. Partitioning from scratch is its own act ([`Graph::rechapter`]) and starts a new version.
//! - **The text is derived**: one JSON line per member under its handle, each link with its reason and
//!   the passages it quotes. It lives in its own table with a full-text index, never as a Wiki page.
//!   Deleting it and bringing the chapters up to date gives the same bytes back. A chapter is judged
//!   changed by the fingerprint of its lines with the passages named, not quoted; a passage's name is
//!   made from its content, so the two change together.
//! - **Never read stale**: [`Graph::read_chapters`] brings the chapters up to the graph before it
//!   reads, [`Graph::chapter_fingerprints`] says what each chapter's text is now, whatever was last
//!   rendered, and [`Graph::chapter_handles`] says which handles the graph still holds.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Codex.md, "Chapters and digests".

use crate::{EDGE_COLS, Edge, Graph, NODE_COLS, Node, Result, edge_from, node_from};
use cc_store::{Tx, Val};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The most one chapter holds, in characters, so a part reader reads one whole (`assumption`).
pub const CHAPTER_MAX_CHARS: usize = 25_000;

/// The links that make two events one thread: one led to the other, came before it, or is the same
/// event (`assumption`).
pub const THREAD_LINKS: &[&str] = &["CAUSED", "CONTRIBUTED_TO", "PRECEDED", "SAME_AS"];

/// Where an undated member sorts: after every date.
const NO_TIME: &str = "9999";
const KINDS_SHOWN: usize = 8;
const THINGS_SHOWN: usize = 5;

/// A member's handle: its chapter and its number within it, fixed when it was placed.
pub fn chapter_handle(chapter: i64, ord: i64) -> String {
    format!("c{chapter}.{ord}")
}

/// What a chapter holds, worked out from its members: what the Wiki's index lists it by.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChapterSummary {
    pub n: i64,
    /// The name of what the chapter is about: its first thread's earliest event, or the thing its
    /// first links grew from; "(continued)" when it continues a full chapter.
    pub title: String,
    /// The chapter this one continues, when that one was full.
    pub continues: Option<i64>,
    /// The earliest and latest dates among its members, each at its own precision.
    pub from: Option<String>,
    pub to: Option<String>,
    pub links: usize,
    pub events: usize,
    /// Its links by type, most first.
    pub kinds: Vec<(String, usize)>,
    /// The things its links touch most, events aside.
    pub things: Vec<(String, usize)>,
    /// The size of its text, in characters.
    pub chars: usize,
    /// What its text is judged changed by.
    pub fingerprint: String,
}

/// A chapter's text: one line per member, each under its handle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChapterText {
    pub summary: ChapterSummary,
    pub body: String,
    /// Each handle in the text and the member it names: `e:<from>|<type>|<to>` or `v:<event id>`.
    pub handles: BTreeMap<String, String>,
}

/// What bringing the chapters up to the graph did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChapterSync {
    /// The partition's version: 1 until the project is partitioned from scratch again.
    pub version: i64,
    pub chapters: usize,
    /// Members placed this time; none of them was placed before.
    pub placed: usize,
    /// Members the graph no longer holds. Each keeps its row, so its handle is never given to another.
    pub gone: usize,
    /// Members gone before that the graph holds again, back under their old handles.
    pub back: usize,
    /// The chapters whose text was rendered again.
    pub rendered: Vec<i64>,
}

/// Which cited handles the graph still holds, with the member each names, and which it does not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChapterHandles {
    pub live: BTreeMap<String, String>,
    pub gone: Vec<String>,
}

/// A chapter a search found, best first.
#[derive(Debug, Clone, PartialEq)]
pub struct ChapterHit {
    pub n: i64,
    pub title: String,
    /// FTS5's bm25 score: lower is better.
    pub rank: f64,
}

// ---- the members a graph holds ----

enum What {
    Event(String),
    Edge(usize),
}

struct Member {
    key: String,
    what: What,
    time: Option<String>,
    /// Time, events before links, then the key: the order members are placed and rendered in.
    order: String,
}

struct View {
    nodes: HashMap<String, Node>,
    edges: Vec<Edge>,
    members: BTreeMap<String, Member>,
    /// The edges at each node, by their place in `edges`.
    edges_at: HashMap<String, Vec<usize>>,
}

/// A link's member key. `|` parts it safely: a thing's id is its type, a colon and its name as
/// compared (letters, digits and single spaces), and a type, of a thing or a link, is a base word or
/// `module.TYPE`, so none of the three holds a `|`.
fn edge_member(e: &Edge) -> String {
    format!("e:{}|{}|{}", e.from, e.kind, e.to)
}

fn event_member(id: &str) -> String {
    format!("v:{id}")
}

impl View {
    fn load(tx: &Tx<'_>) -> Result<View> {
        let nodes: HashMap<String, Node> = tx
            .rows(&format!("SELECT {NODE_COLS} FROM graph_node n"), &[])?
            .iter()
            .map(|r| node_from(r).map(|n| (n.id.to_string(), n)))
            .collect::<Result<_>>()?;
        let edges: Vec<Edge> = tx
            .rows(
                &format!(
                    "SELECT {EDGE_COLS} FROM graph_edge e ORDER BY e.from_id, e.type, e.to_id"
                ),
                &[],
            )?
            .iter()
            .map(|r| edge_from(r, 0))
            .collect::<Result<_>>()?;
        let mut view = View {
            nodes,
            edges,
            members: BTreeMap::new(),
            edges_at: HashMap::new(),
        };
        for (i, e) in view.edges.iter().enumerate() {
            let key = edge_member(e);
            // A link takes its time from its event: the one it leaves, else the one it reaches.
            let time = [e.from.as_str(), e.to.as_str()]
                .into_iter()
                .find_map(|id| view.time_of(id))
                .map(str::to_string);
            let order = format!("{}|1|{key}", time.as_deref().unwrap_or(NO_TIME));
            view.members.insert(
                key.clone(),
                Member {
                    key,
                    what: What::Edge(i),
                    time,
                    order,
                },
            );
            for id in [e.from.as_str(), e.to.as_str()] {
                view.edges_at.entry(id.to_string()).or_default().push(i);
            }
        }
        let events: Vec<(String, Option<String>)> = view
            .nodes
            .values()
            .filter(|n| n.apex == "EVENT")
            .map(|n| (n.id.to_string(), n.occurred_at.clone()))
            .collect();
        for (id, time) in events {
            let key = event_member(&id);
            let order = format!("{}|0|{key}", time.as_deref().unwrap_or(NO_TIME));
            view.members.insert(
                key.clone(),
                Member {
                    key,
                    what: What::Event(id),
                    time,
                    order,
                },
            );
        }
        Ok(view)
    }

    fn is_event(&self, id: &str) -> bool {
        self.nodes.get(id).is_some_and(|n| n.apex == "EVENT")
    }

    /// An event's date; none for anything else.
    fn time_of(&self, id: &str) -> Option<&str> {
        self.nodes
            .get(id)
            .filter(|n| n.apex == "EVENT")
            .and_then(|n| n.occurred_at.as_deref())
    }

    fn name<'a>(&'a self, id: &'a str) -> &'a str {
        self.nodes.get(id).map_or(id, |n| n.name.as_str())
    }

    /// The other end of an edge at `id`.
    fn other<'v>(&'v self, edge: usize, id: &str) -> &'v str {
        let e = &self.edges[edge];
        if e.from.as_str() == id {
            e.to.as_str()
        } else {
            e.from.as_str()
        }
    }
}

// ---- placing members: the first partition and every one after it ----

#[derive(Debug, Clone, PartialEq, Eq)]
struct Chapter {
    n: i64,
    version: i64,
    /// The node the chapter is about.
    home: String,
    continues: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Placed {
    member: String,
    chapter: i64,
    ord: i64,
    /// Its line's length when last rendered.
    chars: usize,
    gone: bool,
}

#[derive(Default)]
struct Placement {
    /// Chapters opened by this placement.
    chapters: Vec<Chapter>,
    /// Members placed by it.
    members: Vec<Placed>,
    gone: Vec<String>,
    back: Vec<String>,
}

struct Placer<'v> {
    view: &'v View,
    version: i64,
    max: usize,
    chapters: BTreeMap<i64, Chapter>,
    opened: Vec<Chapter>,
    next: i64,
    /// The characters each chapter holds, and the highest number given in it.
    chars: HashMap<i64, usize>,
    ords: HashMap<i64, i64>,
    continued_by: HashMap<i64, i64>,
    /// Where each node lives: an event where its own line is; any other node the lowest chapter a
    /// link at it is in.
    home: HashMap<String, i64>,
    out: Vec<Placed>,
}

impl Placer<'_> {
    fn settle(&mut self, key: &str, chapter: i64) {
        let Some(m) = self.view.members.get(key) else {
            return;
        };
        match &m.what {
            What::Event(id) => {
                self.home.insert(id.clone(), chapter);
            }
            What::Edge(i) => {
                let e = &self.view.edges[*i];
                for id in [e.from.as_str(), e.to.as_str()] {
                    if self.view.is_event(id) {
                        continue;
                    }
                    let lower = self.home.get(id).is_none_or(|was| chapter < *was);
                    if lower {
                        self.home.insert(id.to_string(), chapter);
                    }
                }
            }
        }
    }

    fn open(&mut self, home: String, continues: Option<i64>) -> i64 {
        let c = Chapter {
            n: self.next,
            version: self.version,
            home,
            continues,
        };
        self.next += 1;
        if let Some(of) = continues {
            self.continued_by.insert(of, c.n);
        }
        self.chapters.insert(c.n, c.clone());
        self.opened.push(c.clone());
        c.n
    }

    fn put(&mut self, key: &str, chapter: i64, size: usize) {
        let ord = self.ords.get(&chapter).copied().unwrap_or(0) + 1;
        self.ords.insert(chapter, ord);
        *self.chars.entry(chapter).or_default() += size;
        self.out.push(Placed {
            member: key.to_string(),
            chapter,
            ord,
            chars: size,
            gone: false,
        });
        self.settle(key, chapter);
    }

    /// The chapter a member joins when it belongs with `c`: the last of `c`'s continuations, or a
    /// new one when that is full.
    fn room_in(&mut self, c: i64, size: usize) -> i64 {
        let mut tail = c;
        while let Some(next) = self.continued_by.get(&tail) {
            tail = *next;
        }
        let used = self.chars.get(&tail).copied().unwrap_or(0);
        if used == 0 || used + size <= self.max {
            return tail;
        }
        let home = self
            .chapters
            .get(&c)
            .map(|c| c.home.clone())
            .unwrap_or_default();
        self.open(home, Some(tail))
    }

    /// The chapter a member belongs with, given what is placed so far, or none yet: an event its
    /// thread's, else any event's it is linked to; a link its event's, else its ends'.
    fn belongs(&self, m: &Member) -> Option<i64> {
        let lowest = |ids: &mut dyn Iterator<Item = &str>| -> Option<i64> {
            ids.filter_map(|id| self.home.get(id).copied()).min()
        };
        match &m.what {
            What::Event(id) => {
                let at: Vec<usize> = self
                    .view
                    .edges_at
                    .get(id)
                    .map(|v| {
                        v.iter()
                            .copied()
                            .filter(|i| self.view.is_event(self.view.other(*i, id)))
                            .collect()
                    })
                    .unwrap_or_default();
                lowest(
                    &mut at
                        .iter()
                        .filter(|i| THREAD_LINKS.contains(&self.view.edges[**i].kind.as_str()))
                        .map(|i| self.view.other(*i, id)),
                )
                .or_else(|| lowest(&mut at.iter().map(|i| self.view.other(*i, id))))
            }
            What::Edge(i) => {
                let e = &self.view.edges[*i];
                let ends = [e.from.as_str(), e.to.as_str()];
                if ends.iter().any(|id| self.view.is_event(id)) {
                    lowest(&mut ends.into_iter().filter(|id| self.view.is_event(id)))
                } else {
                    lowest(&mut ends.into_iter())
                }
            }
        }
    }
}

/// Places every member the graph holds that is not placed yet, and never moves one that is. `size`
/// gives a member's line length. With nothing placed, this is the first partition.
fn place(
    view: &View,
    chapters: &[Chapter],
    members: &[Placed],
    size: &dyn Fn(&str) -> usize,
    version: i64,
    max: usize,
) -> Placement {
    let mut p = Placer {
        view,
        version,
        max,
        chapters: chapters.iter().map(|c| (c.n, c.clone())).collect(),
        opened: Vec::new(),
        next: chapters.iter().map(|c| c.n).max().unwrap_or(0) + 1,
        chars: HashMap::new(),
        ords: HashMap::new(),
        continued_by: HashMap::new(),
        home: HashMap::new(),
        out: Vec::new(),
    };
    let gone = members
        .iter()
        .filter(|m| !m.gone && !view.members.contains_key(&m.member))
        .map(|m| m.member.clone())
        .collect();
    let back = members
        .iter()
        .filter(|m| m.gone && view.members.contains_key(&m.member))
        .map(|m| m.member.clone())
        .collect();
    for m in members {
        // A number once given is never given again, whether or not its member is still there.
        let ord = p.ords.entry(m.chapter).or_default();
        *ord = (*ord).max(m.ord);
        if view.members.contains_key(&m.member) {
            *p.chars.entry(m.chapter).or_default() += m.chars;
        }
    }
    for c in chapters {
        if let Some(of) = c.continues {
            let last = p.continued_by.entry(of).or_insert(c.n);
            *last = (*last).max(c.n);
        }
    }
    for m in members {
        if view.members.contains_key(&m.member) {
            p.settle(&m.member, m.chapter);
        }
    }
    let placed: BTreeSet<&str> = members.iter().map(|m| m.member.as_str()).collect();
    let mut pending: Vec<&Member> = view
        .members
        .values()
        .filter(|m| !placed.contains(m.key.as_str()))
        .collect();
    pending.sort_by(|a, b| a.order.cmp(&b.order));
    // What touches something placed joins it, until nothing more does.
    let mut moved = true;
    while moved && !pending.is_empty() {
        moved = false;
        let mut left = Vec::new();
        for m in pending {
            match p.belongs(m) {
                Some(c) => {
                    let s = size(&m.key);
                    let into = p.room_in(c, s);
                    p.put(&m.key, into, s);
                    moved = true;
                }
                None => left.push(m),
            }
        }
        pending = left;
    }
    // The rest is new ground: threads, packed in time order. A small thread shares the chapter the
    // one before it ended in, which for the first of them is the project's last chapter, so a
    // project mapped a file at a time is not left a chapter for each map; a thread that does not
    // fit there opens a new chapter, and a big one runs on into continuations.
    let mut packing: Option<i64> = p.chapters.keys().next_back().copied();
    for topic in topics_of(&pending, view) {
        let total: usize = topic.members.iter().map(|m| size(&m.key)).sum();
        let mut chapter = match packing {
            Some(c) if p.chars.get(&c).copied().unwrap_or(0) + total <= max => c,
            _ => p.open(topic.home.clone(), None),
        };
        for m in &topic.members {
            let s = size(&m.key);
            let used = p.chars.get(&chapter).copied().unwrap_or(0);
            if used > 0 && used + s > max {
                let home = p.chapters[&chapter].home.clone();
                chapter = p.open(home, Some(chapter));
            }
            p.put(&m.key, chapter, s);
        }
        packing = Some(chapter);
    }
    Placement {
        chapters: p.opened,
        members: p.out,
        gone,
        back,
    }
}

struct Topic<'v> {
    home: String,
    members: Vec<&'v Member>,
}

/// Members placed nowhere yet, grouped: events joined by [`THREAD_LINKS`] are one thread; a link goes
/// with its event (the one it leaves first), a link between two other things with the thread of the
/// earliest event at either end, else with its first end; an event on its own is a thread of its own.
/// Threads come in the order of their earliest member, each in time order.
fn topics_of<'v>(pending: &[&'v Member], view: &View) -> Vec<Topic<'v>> {
    let mut parent: HashMap<String, String> = HashMap::new();
    fn find(parent: &HashMap<String, String>, x: &str) -> String {
        let mut r = x.to_string();
        while let Some(up) = parent.get(&r) {
            if *up == r {
                break;
            }
            r = up.clone();
        }
        r
    }
    for m in pending {
        if let What::Edge(i) = &m.what {
            let e = &view.edges[*i];
            if THREAD_LINKS.contains(&e.kind.as_str())
                && view.is_event(e.from.as_str())
                && view.is_event(e.to.as_str())
            {
                let (a, b) = (find(&parent, e.from.as_str()), find(&parent, e.to.as_str()));
                if a != b {
                    // The lower id leads, so the same graph always gives the same threads.
                    let (low, high) = if a < b { (a, b) } else { (b, a) };
                    parent.insert(high, low);
                }
            }
        }
    }
    let event_end = |e: &Edge| -> Option<String> {
        [e.from.as_str(), e.to.as_str()]
            .into_iter()
            .find(|id| view.is_event(id))
            .map(str::to_string)
    };
    // A thing that is not an event takes the thread of the earliest event a pending link gives it.
    let mut node_topic: HashMap<String, (String, &str)> = HashMap::new();
    for m in pending {
        let What::Edge(i) = &m.what else { continue };
        let e = &view.edges[*i];
        let Some(ev) = event_end(e) else { continue };
        for id in [e.from.as_str(), e.to.as_str()] {
            if view.is_event(id) {
                continue;
            }
            let earlier = node_topic
                .get(id)
                .is_none_or(|(_, order)| m.order.as_str() < *order);
            if earlier {
                node_topic.insert(id.to_string(), (find(&parent, &ev), m.order.as_str()));
            }
        }
    }
    let topic_of = |m: &Member| -> String {
        match &m.what {
            What::Event(id) => find(&parent, id),
            What::Edge(i) => {
                let e = &view.edges[*i];
                match event_end(e) {
                    Some(ev) => find(&parent, &ev),
                    None => node_topic
                        .get(e.from.as_str())
                        .or_else(|| node_topic.get(e.to.as_str()))
                        .map_or_else(|| e.from.to_string(), |(t, _)| t.clone()),
                }
            }
        }
    };
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut topics: Vec<Topic<'v>> = Vec::new();
    for m in pending {
        let t = topic_of(m);
        match at.get(&t) {
            Some(i) => topics[*i].members.push(m),
            None => {
                at.insert(t.clone(), topics.len());
                topics.push(Topic {
                    home: t,
                    members: vec![m],
                });
            }
        }
    }
    // A thread is about its earliest event: the members came in time order.
    for topic in &mut topics {
        if let Some(id) = topic.members.iter().find_map(|m| match &m.what {
            What::Event(id) => Some(id.clone()),
            What::Edge(_) => None,
        }) {
            topic.home = id;
        }
    }
    topics.sort_by(|a, b| {
        a.members[0]
            .order
            .cmp(&b.members[0].order)
            .then_with(|| a.home.cmp(&b.home))
    });
    topics
}

// ---- rendering ----

/// A quoted passage: its document and its words.
type Spans = HashMap<String, (String, String)>;

fn js(s: &str) -> String {
    serde_json::Value::String(s.to_string()).to_string()
}

/// A member's line under its handle; its passages quoted when given, named when not.
fn line_of(view: &View, m: &Member, handle: &str, spans: Option<&Spans>) -> String {
    let mut out = format!("{{\"id\":{}", js(handle));
    match &m.what {
        What::Event(id) => {
            let node = view.nodes.get(id);
            out.push_str(&format!(",\"event\":{}", js(view.name(id))));
            out.push_str(&format!(
                ",\"type\":{}",
                js(node.map_or("", |n| n.kind.as_str()))
            ));
            if let Some(t) = &m.time {
                out.push_str(&format!(",\"occurred_at\":{}", js(t)));
            }
            if node.is_some_and(|n| n.date_inferred) {
                out.push_str(",\"date_inferred\":true");
            }
        }
        What::Edge(i) => {
            let e = &view.edges[*i];
            out.push_str(&format!(
                ",\"from\":{},\"type\":{},\"to\":{},\"reason\":{}",
                js(view.name(e.from.as_str())),
                js(&e.kind),
                js(view.name(e.to.as_str())),
                js(e.reason.as_str())
            ));
            if e.deterministic {
                out.push_str(",\"deterministic\":true");
            }
            let ids: BTreeSet<&str> = e.evidence_ids.iter().map(String::as_str).collect();
            let quoted: Vec<String> = ids
                .into_iter()
                .map(|id| match spans.and_then(|s| s.get(id)) {
                    Some((doc, quote)) if spans.is_some() => format!(
                        "{{\"id\":{},\"doc\":{},\"quote\":{}}}",
                        js(id),
                        js(doc),
                        js(quote)
                    ),
                    _ if spans.is_some() => format!("{{\"id\":{}}}", js(id)),
                    _ => js(id),
                })
                .collect();
            out.push_str(&format!(",\"evidence\":[{}]", quoted.join(",")));
            if let Some(t) = &m.time {
                out.push_str(&format!(",\"occurred_at\":{}", js(t)));
            }
        }
    }
    out.push('}');
    out
}

/// A member's words alone, for the full-text index: its names, its reason and what it quotes, with
/// none of the line's field names, which every line carries.
fn words_of(view: &View, m: &Member, spans: &Spans) -> String {
    match &m.what {
        What::Event(id) => view.name(id).to_string(),
        What::Edge(i) => {
            let e = &view.edges[*i];
            let mut out = format!(
                "{} {} {}",
                view.name(e.from.as_str()),
                view.name(e.to.as_str()),
                e.reason.as_str()
            );
            for id in &e.evidence_ids {
                if let Some((_, quote)) = spans.get(id) {
                    out.push(' ');
                    out.push_str(quote);
                }
            }
            out
        }
    }
}

struct Rendered {
    summary: ChapterSummary,
    body: String,
    handles: BTreeMap<String, String>,
    /// Each member's line length.
    chars: Vec<(String, usize)>,
    words: String,
}

/// The members of a chapter the graph holds, in the order they are rendered.
fn rows_of<'a>(
    view: &'a View,
    chapter: i64,
    members: &'a [Placed],
) -> Vec<(&'a Placed, &'a Member)> {
    let mut rows: Vec<(&Placed, &Member)> = members
        .iter()
        .filter(|p| p.chapter == chapter && !p.gone)
        .filter_map(|p| view.members.get(&p.member).map(|m| (p, m)))
        .collect();
    rows.sort_by(|a, b| a.1.order.cmp(&b.1.order));
    rows
}

fn header(c: &Chapter) -> String {
    match c.continues {
        Some(of) => format!("{{\"chapter\":{},\"continues\":{of}}}", c.n),
        None => format!("{{\"chapter\":{}}}", c.n),
    }
}

/// What a chapter's text is judged changed by: its lines with each passage named, not quoted.
fn fingerprint_of(view: &View, c: &Chapter, members: &[Placed]) -> String {
    let mut h = Sha256::new();
    h.update(header(c).as_bytes());
    for (p, m) in rows_of(view, c.n, members) {
        h.update(b"\n");
        h.update(line_of(view, m, &chapter_handle(c.n, p.ord), None).as_bytes());
    }
    hex::encode(h.finalize())[..32].to_string()
}

fn render(view: &View, c: &Chapter, members: &[Placed], spans: &Spans) -> Rendered {
    let rows = rows_of(view, c.n, members);
    let mut body = header(c);
    body.push('\n');
    let mut handles = BTreeMap::new();
    let mut chars = Vec::new();
    let mut words = String::new();
    let mut times: Vec<&str> = Vec::new();
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut things: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut links, mut events) = (0, 0);
    for (p, m) in &rows {
        let handle = chapter_handle(c.n, p.ord);
        let line = line_of(view, m, &handle, Some(spans));
        chars.push((p.member.clone(), line.chars().count() + 1));
        body.push_str(&line);
        body.push('\n');
        words.push_str(&words_of(view, m, spans));
        words.push('\n');
        handles.insert(handle, p.member.clone());
        if let Some(t) = &m.time {
            times.push(t);
        }
        match &m.what {
            What::Event(_) => events += 1,
            What::Edge(i) => {
                links += 1;
                let e = &view.edges[*i];
                *kinds.entry(e.kind.as_str()).or_default() += 1;
                for id in [e.from.as_str(), e.to.as_str()] {
                    if !view.is_event(id) {
                        *things.entry(view.name(id)).or_default() += 1;
                    }
                }
            }
        }
    }
    times.sort_unstable();
    let most = |counts: BTreeMap<&str, usize>, shown: usize| -> Vec<(String, usize)> {
        let mut v: Vec<(String, usize)> = counts
            .into_iter()
            .map(|(k, n)| (k.to_string(), n))
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v.truncate(shown);
        v
    };
    let title = format!(
        "{}{}",
        view.name(&c.home),
        if c.continues.is_some() {
            " (continued)"
        } else {
            ""
        }
    );
    Rendered {
        summary: ChapterSummary {
            n: c.n,
            title,
            continues: c.continues,
            from: times.first().map(|t| (*t).to_string()),
            to: times.last().map(|t| (*t).to_string()),
            links,
            events,
            kinds: most(kinds, KINDS_SHOWN),
            things: most(things, THINGS_SHOWN),
            chars: body.chars().count(),
            fingerprint: fingerprint_of(view, c, members),
        },
        body,
        handles,
        chars,
        words,
    }
}

fn summary_json(s: &ChapterSummary) -> String {
    let counted = |v: &[(String, usize)]| -> Vec<serde_json::Value> {
        v.iter().map(|(k, n)| serde_json::json!([k, n])).collect()
    };
    serde_json::json!({
        "title": s.title,
        "continues": s.continues,
        "from": s.from,
        "to": s.to,
        "links": s.links,
        "events": s.events,
        "kinds": counted(&s.kinds),
        "things": counted(&s.things),
        "chars": s.chars,
    })
    .to_string()
}

fn summary_from(n: i64, fingerprint: &str, json: &str) -> ChapterSummary {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let count = |key: &str| usize::try_from(v[key].as_u64().unwrap_or(0)).unwrap_or(0);
    let counted = |key: &str| -> Vec<(String, usize)> {
        v[key]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        Some((
                            x[0].as_str()?.to_string(),
                            usize::try_from(x[1].as_u64()?).ok()?,
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    ChapterSummary {
        n,
        title: v["title"].as_str().unwrap_or_default().to_string(),
        continues: v["continues"].as_i64(),
        from: v["from"].as_str().map(str::to_string),
        to: v["to"].as_str().map(str::to_string),
        links: count("links"),
        events: count("events"),
        kinds: counted("kinds"),
        things: counted("things"),
        chars: count("chars"),
        fingerprint: fingerprint.to_string(),
    }
}

// ---- the tables ----

fn spans_in(tx: &Tx<'_>, ids: &BTreeSet<&str>) -> Result<Spans> {
    if ids.is_empty() {
        return Ok(Spans::new());
    }
    let json = serde_json::to_string(ids).unwrap_or_else(|_| "[]".into());
    tx.rows(
        "SELECT id, doc_id, snippet FROM evidence WHERE id IN (SELECT value FROM json_each(?))",
        &[json.into()],
    )?
    .iter()
    .map(|r| {
        Ok((
            r.text(0)?.to_string(),
            (r.text(1)?.to_string(), r.text(2)?.to_string()),
        ))
    })
    .collect()
}

/// The passages the links among `members` quote.
fn evidence_of<'v>(view: &'v View, members: impl Iterator<Item = &'v str>) -> BTreeSet<&'v str> {
    members
        .filter_map(|key| view.members.get(key))
        .filter_map(|m| match &m.what {
            What::Edge(i) => Some(&view.edges[*i]),
            What::Event(_) => None,
        })
        .flat_map(|e| e.evidence_ids.iter().map(String::as_str))
        .collect()
}

fn kept(tx: &Tx<'_>) -> Result<(Vec<Chapter>, Vec<Placed>)> {
    let chapters = tx
        .rows(
            "SELECT n, version, home, continues FROM chapter ORDER BY n",
            &[],
        )?
        .iter()
        .map(|r| {
            Ok(Chapter {
                n: r.int(0)?,
                version: r.int(1)?,
                home: r.text(2)?.to_string(),
                continues: r.opt_int(3)?,
            })
        })
        .collect::<Result<_>>()?;
    let members = tx
        .rows(
            "SELECT member, chapter, ord, chars, gone FROM chapter_member ORDER BY chapter, ord",
            &[],
        )?
        .iter()
        .map(|r| {
            Ok(Placed {
                member: r.text(0)?.to_string(),
                chapter: r.int(1)?,
                ord: r.int(2)?,
                chars: usize::try_from(r.int(3)?).unwrap_or(0),
                gone: r.bool(4)?,
            })
        })
        .collect::<Result<_>>()?;
    Ok((chapters, members))
}

/// The chapters as the graph now makes them: what is kept, with what a sync would place, let go and
/// take back. Nothing is written.
struct Plan {
    view: View,
    version: i64,
    /// Whether the kept rows are from no partition in force and go before anything is placed.
    afresh: bool,
    placement: Placement,
    /// Every chapter and every member's place, once the placement is applied.
    chapters: Vec<Chapter>,
    members: Vec<Placed>,
}

fn plan(tx: &Tx<'_>, rechapter: bool, max: usize) -> Result<Plan> {
    let view = View::load(tx)?;
    let (mut chapters, mut members) = kept(tx)?;
    let mut version = chapters.iter().map(|c| c.version).max().unwrap_or(0);
    let afresh = rechapter || version == 0;
    if afresh {
        chapters.clear();
        members.clear();
        version += 1;
    }
    let known: BTreeSet<&str> = members.iter().map(|m| m.member.as_str()).collect();
    let spans = spans_in(
        tx,
        &evidence_of(
            &view,
            view.members
                .keys()
                .map(String::as_str)
                .filter(|k| !known.contains(k)),
        ),
    )?;
    let size = |key: &str| -> usize {
        view.members.get(key).map_or(0, |m| {
            line_of(&view, m, "c0000.0000", Some(&spans))
                .chars()
                .count()
                + 1
        })
    };
    let placement = place(&view, &chapters, &members, &size, version, max);
    for m in &mut members {
        if placement.gone.contains(&m.member) {
            m.gone = true;
        } else if placement.back.contains(&m.member) {
            m.gone = false;
        }
    }
    chapters.extend(placement.chapters.iter().cloned());
    members.extend(placement.members.iter().cloned());
    Ok(Plan {
        view,
        version,
        afresh,
        placement,
        chapters,
        members,
    })
}

fn text_from(r: &cc_store::Row) -> Result<ChapterText> {
    Ok(ChapterText {
        summary: summary_from(r.int(0)?, r.text(1)?, r.text(3)?),
        body: r.text(2)?.to_string(),
        handles: serde_json::from_str(r.text(4)?).unwrap_or_default(),
    })
}

const TEXT_COLS: &str = "chapter, fingerprint, body, summary, handles";

impl Graph<'_> {
    /// Brings the chapters up to the graph: places what is new, lets go what the graph no longer
    /// holds, and renders again each chapter whose text changed. A placed member never moves, so no
    /// handle changes.
    pub fn sync_chapters(&self) -> Result<ChapterSync> {
        self.sync_chapters_within(false, CHAPTER_MAX_CHARS)
    }

    /// Partitions the project from scratch, as a new version: every handle is given afresh, so what
    /// was written by the old ones no longer stands.
    pub fn rechapter(&self) -> Result<ChapterSync> {
        self.sync_chapters_within(true, CHAPTER_MAX_CHARS)
    }

    pub(crate) fn sync_chapters_within(&self, rechapter: bool, max: usize) -> Result<ChapterSync> {
        self.store.db().tx(|tx| {
            let plan = plan(tx, rechapter, max)?;
            if plan.afresh {
                for table in ["chapter_fts", "chapter_text", "chapter_member", "chapter"] {
                    tx.exec(&format!("DELETE FROM {table}"), &[])?;
                }
            }
            let p = &plan.placement;
            for (members, gone) in [(&p.gone, 1_i64), (&p.back, 0)] {
                for m in members {
                    tx.exec(
                        "UPDATE chapter_member SET gone = ? WHERE member = ?",
                        &[gone.into(), m.as_str().into()],
                    )?;
                }
            }
            for c in &p.chapters {
                tx.exec(
                    "INSERT INTO chapter (n, version, home, continues) VALUES (?, ?, ?, ?)",
                    &[
                        c.n.into(),
                        c.version.into(),
                        c.home.as_str().into(),
                        c.continues.into(),
                    ],
                )?;
            }
            for m in &p.members {
                tx.exec(
                    "INSERT INTO chapter_member (member, chapter, ord, chars) VALUES (?, ?, ?, ?)",
                    &[
                        m.member.as_str().into(),
                        m.chapter.into(),
                        m.ord.into(),
                        m.chars.into(),
                    ],
                )?;
            }
            // Each chapter is judged by its fingerprint; only one whose text changed is rendered.
            let known: HashMap<i64, String> = tx
                .rows("SELECT chapter, fingerprint FROM chapter_text", &[])?
                .iter()
                .map(|r| Ok((r.int(0)?, r.text(1)?.to_string())))
                .collect::<Result<_>>()?;
            let changed: Vec<&Chapter> = plan
                .chapters
                .iter()
                .filter(|c| {
                    known.get(&c.n) != Some(&fingerprint_of(&plan.view, c, &plan.members))
                })
                .collect();
            let spans = spans_in(
                tx,
                &evidence_of(
                    &plan.view,
                    plan.members
                        .iter()
                        .filter(|m| changed.iter().any(|c| c.n == m.chapter))
                        .map(|m| m.member.as_str()),
                ),
            )?;
            for c in &changed {
                let r = render(&plan.view, c, &plan.members, &spans);
                tx.exec(
                    "INSERT INTO chapter_text (chapter, fingerprint, body, summary, handles)
                     VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT (chapter) DO UPDATE SET fingerprint = excluded.fingerprint,
                         body = excluded.body, summary = excluded.summary, handles = excluded.handles",
                    &[
                        c.n.into(),
                        r.summary.fingerprint.as_str().into(),
                        r.body.as_str().into(),
                        summary_json(&r.summary).into(),
                        serde_json::to_string(&r.handles)
                            .unwrap_or_else(|_| "{}".into())
                            .into(),
                    ],
                )?;
                tx.exec("DELETE FROM chapter_fts WHERE chapter = ?", &[c.n.into()])?;
                tx.exec(
                    "INSERT INTO chapter_fts (chapter, words) VALUES (?, ?)",
                    &[c.n.into(), r.words.as_str().into()],
                )?;
                for (member, chars) in &r.chars {
                    tx.exec(
                        "UPDATE chapter_member SET chars = ?1 WHERE member = ?2 AND chars <> ?1",
                        &[Val::from(*chars), member.as_str().into()],
                    )?;
                }
            }
            Ok(ChapterSync {
                version: plan.version,
                chapters: plan.chapters.len(),
                placed: p.members.len(),
                gone: p.gone.len(),
                back: p.back.len(),
                rendered: changed.iter().map(|c| c.n).collect(),
            })
        })
    }

    /// Every chapter that holds something, in order, as last brought up to the graph: what the case
    /// index lists.
    pub fn chapters(&self) -> Result<Vec<ChapterSummary>> {
        Ok(self
            .chapter_texts(&[])?
            .into_iter()
            .map(|t| t.summary)
            .collect())
    }

    /// The chapters' texts (all, or those numbered in `only`) as last brought up to the graph; none
    /// is brought up to it here. A chapter that holds nothing is left out.
    pub fn chapter_texts(&self, only: &[i64]) -> Result<Vec<ChapterText>> {
        let texts: Vec<ChapterText> = self
            .store
            .db()
            .rows(
                &format!("SELECT {TEXT_COLS} FROM chapter_text ORDER BY chapter"),
                &[],
            )?
            .iter()
            .map(text_from)
            .collect::<Result<_>>()?;
        Ok(texts
            .into_iter()
            .filter(|t| only.is_empty() || only.contains(&t.summary.n))
            .filter(|t| t.summary.links + t.summary.events > 0)
            .collect())
    }

    /// The chapters' texts as the graph now makes them: brought up to it first, so a chapter whose
    /// members changed is rendered again before it is read and every handle names something the
    /// graph holds.
    pub fn read_chapters(&self, only: &[i64]) -> Result<Vec<ChapterText>> {
        self.sync_chapters()?;
        self.chapter_texts(only)
    }

    /// Each chapter's fingerprint as the graph now makes its text, whatever was last rendered: what a
    /// digest written from a chapter is judged against. Nothing is written.
    pub fn chapter_fingerprints(&self) -> Result<BTreeMap<i64, String>> {
        self.store.db().tx(|tx| {
            let plan = plan(tx, false, CHAPTER_MAX_CHARS)?;
            Ok(plan
                .chapters
                .iter()
                .map(|c| (c.n, fingerprint_of(&plan.view, c, &plan.members)))
                .collect())
        })
    }

    /// Which of the cited handles (`c3.12`) the graph still holds, and the member each names; the
    /// rest are gone. A handle is checked against the graph as it is now, not as last rendered.
    pub fn chapter_handles(&self, handles: &[String]) -> Result<ChapterHandles> {
        self.store.db().tx(|tx| {
            let mut out = ChapterHandles::default();
            for h in handles {
                let place = h
                    .strip_prefix('c')
                    .and_then(|rest| rest.split_once('.'))
                    .and_then(|(c, o)| Some((c.parse::<i64>().ok()?, o.parse::<i64>().ok()?)));
                let member = match place {
                    Some((chapter, ord)) => tx
                        .rows(
                            "SELECT member FROM chapter_member WHERE chapter = ? AND ord = ?",
                            &[chapter.into(), ord.into()],
                        )?
                        .first()
                        .map(|r| r.text(0).map(str::to_string))
                        .transpose()?,
                    None => None,
                };
                let held = match member.as_deref().and_then(|m| m.split_once(':')) {
                    Some(("v", id)) => !tx
                        .rows(
                            "SELECT 1 FROM graph_node WHERE id = ? AND apex = 'EVENT'",
                            &[id.into()],
                        )?
                        .is_empty(),
                    Some(("e", key)) => {
                        let mut parts = key.splitn(3, '|');
                        match (parts.next(), parts.next(), parts.next()) {
                            (Some(from), Some(kind), Some(to)) => !tx
                                .rows(
                                    "SELECT 1 FROM graph_edge WHERE from_id = ? AND type = ? AND to_id = ?",
                                    &[from.into(), kind.into(), to.into()],
                                )?
                                .is_empty(),
                            _ => false,
                        }
                    }
                    _ => false,
                };
                match member {
                    Some(m) if held => {
                        out.live.insert(h.clone(), m);
                    }
                    _ => out.gone.push(h.clone()),
                }
            }
            Ok(out)
        })
    }

    /// The chapters whose text holds any of the query's words, best first. Each word is matched as
    /// written, so no query syntax reaches the index.
    pub fn search_chapters(&self, query: &str, limit: usize) -> Result<Vec<ChapterHit>> {
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(|t| format!("\"{t}\""))
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        self.store
            .db()
            .rows(
                "SELECT f.chapter, t.summary, t.fingerprint, bm25(chapter_fts)
                 FROM chapter_fts f JOIN chapter_text t ON t.chapter = f.chapter
                 WHERE chapter_fts MATCH ?1 ORDER BY bm25(chapter_fts), f.chapter LIMIT ?2",
                &[terms.join(" OR ").into(), Val::from(limit)],
            )?
            .iter()
            .map(|r| {
                let n = r.int(0)?;
                Ok(ChapterHit {
                    n,
                    title: summary_from(n, r.text(2)?, r.text(1)?).title,
                    rank: r.real(3)?,
                })
            })
            .collect()
    }

    /// Drops every chapter's text. It is derived: the next sync renders it again, byte for byte.
    pub fn drop_chapter_text(&self) -> Result<()> {
        self.store.db().tx(|tx| {
            tx.exec("DELETE FROM chapter_fts", &[])?;
            tx.exec("DELETE FROM chapter_text", &[])?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
