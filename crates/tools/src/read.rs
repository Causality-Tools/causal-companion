//! The read tools the agent loop offers: the graph walks (`resolve`, `neighbourhood`, `causal_paths`,
//! `timeline`, `evidence`), the Wiki (`codex`) and the documents (`read_document`, `search_project`).
//!
//! Each is a [`ToolSpec`] of the lowest approval class and an implementation over a project's store.
//! Arguments name things by the handles the run was shown (`N3`, `E2`, `ev_4`, `P1`), which the host's
//! [`HandleBook`] maps back to keys; outputs name every node, edge, quote and Wiki page as `{n}`, its
//! place in [`ToolOutput::shown`], so a raw key never reaches a model. Outputs are compact: a header
//! line, at most [`PAGE_LINES`] lines, and a footer saying which page this is and how to ask for the
//! next. Only what a page names is listed as shown on it.
//!
//! Specified on the Causal Companion wiki: Extending.md, How-It-Works.md
//! ("Tools"), Project-Wiki.md ("The retrieval seam and staleness").

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::OnceLock;

use cc_catalogue::Catalogued;
use cc_codex::{Codex, INDEX_PATH, shown_to_runs};
use cc_core::{Handle, HandleBook, HandleKind, Meter, Shown, ToolOutput};
use cc_graph::{Direction, Edge, EvidenceOf, Graph, GraphError, Node, NodeId, TimelineQuery};
use cc_ingest::{DocState, Document};
use cc_store::ProjectStore;
use serde_json::{Value, json};

use crate::{ApprovalClass, PAGE_LINES, ToolCall, ToolError, ToolSet, ToolSpec};

mod spans;

use spans::{Layout, first_match, is_marker, parse_span_key, span_key};

/// The tool that looks a name up in the project's map.
const RESOLVE: &str = "resolve";

/// The read tools' names, in the order [`read_tools`] lists them.
pub const READ_TOOLS: [&str; 8] = [
    RESOLVE,
    "neighbourhood",
    "causal_paths",
    "timeline",
    "evidence",
    "codex",
    "read_document",
    "search_project",
];

/// The name a call asked the project's map for, when the call is a `resolve`: the one read tool that
/// takes a name as it is written, where the others take handles. A `resolve` that ran and showed
/// nothing is a name that did not resolve, which the project's harness page counts (S098).
pub fn name_asked<'a>(tool: &str, args: &'a Value) -> Option<&'a str> {
    if tool != RESOLVE {
        return None;
    }
    args.get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// The most a walk or search gathers before it stops and says so: ten pages.
pub const GATHER: usize = 10 * PAGE_LINES;
/// The most paths `causal_paths` gathers: each takes a few lines.
const PATHS: usize = 20;
/// A shown line is cut at about this many characters, at a space where it can be.
const WRAP: usize = 200;
/// A quote is shown up to this many characters.
const QUOTE: usize = 300;
/// How far `causal_paths` looks when not told.
const HOPS: u64 = 4;
/// The farthest `causal_paths` may look.
const MAX_HOPS: u64 = 6;

fn page_arg() -> Value {
    json!({
        "type": "integer", "minimum": 1, "maximum": 10000,
        "description": "Which page of the output, from 1 (the first, if not given)."
    })
}

/// A handle, or a thing's name: as long as the names the map gives events, which run to 80
/// characters and more (S378, `assumption`), so code can walk a thing it found by name.
fn handle_arg(what: &str) -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": NAME_MOST, "description": what })
}

/// The most characters of a thing's name a tool takes (S378, `assumption`).
const NAME_MOST: u64 = 160;

fn text_arg(max: u64, what: &str) -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": max, "description": what })
}

fn spec(name: &str, description: &str, properties: Value, required: &[&str]) -> ToolSpec {
    ToolSpec {
        name: name.to_string(),
        schema: json!({
            "type": "object",
            "description": description,
            "properties": properties,
            "required": required,
            "additionalProperties": false
        }),
        class: ApprovalClass::A,
        outward: false,
    }
}

/// The eight read tools, each with its schema; all internal reads, which never ask.
pub fn read_tools() -> Vec<ToolSpec> {
    vec![
        spec(
            "resolve",
            "Which nodes of the project's map a name means: every best match, each with its handle.",
            json!({
                "name": text_arg(200, "The name as the question or a document writes it."),
                "page": page_arg()
            }),
            &["name"],
        ),
        spec(
            "neighbourhood",
            "What touches a node: each link in or out, the node at its other end, and why the link holds.",
            json!({
                "node": handle_arg("A node handle you were shown, such as N3, or the thing's name."),
                "types": {
                    "type": "array", "maxItems": 20,
                    "items": { "type": "string", "minLength": 1, "maxLength": 40 },
                    "description": "Only links of these types, such as CAUSED (all, if not given)."
                },
                "page": page_arg()
            }),
            &["node"],
        ),
        spec(
            "causal_paths",
            "How one node led to another: every path along the links' direction, shortest first.",
            json!({
                "from": handle_arg("The node where the paths start, such as N3, or its name."),
                "to": handle_arg("The node where the paths end, such as N7, or its name."),
                "max_hops": {
                    "type": "integer", "minimum": 1, "maximum": MAX_HOPS,
                    "description": "The most links a path may have (4, if not given)."
                },
                "page": page_arg()
            }),
            &["from", "to"],
        ),
        spec(
            "timeline",
            "What happened, in date order: dated nodes around a node, in a span of dates, or all of them.",
            json!({
                "around": handle_arg(
                    "Only this node and the nodes linked to it, such as N3, or its name."
                ),
                "from": text_arg(10, "The earliest date, written 2026, 2026-03 or 2026-03-14."),
                "to": text_arg(10, "The latest date, written 2026, 2026-03 or 2026-03-14."),
                "page": page_arg()
            }),
            &[],
        ),
        spec(
            "evidence",
            "The quoted spans behind nodes, links or quotes: each with its document and place.",
            json!({
                "of": {
                    "type": "array", "minItems": 1, "maxItems": 20,
                    "items": { "type": "string", "minLength": 1, "maxLength": 40 },
                    "description": "Handles you were shown: nodes (N3), links (E2) or quotes (ev_4), \
                                    including quotes from read_document and search_project."
                },
                "page": page_arg()
            }),
            &["of"],
        ),
        spec(
            "codex",
            "The project's Wiki, which orients and is never cited: the Wiki's index, the page list, \
             one page, or a search, best match first.",
            json!({
                "op": {
                    "type": "string", "enum": ["index", "list", "page", "search"],
                    "description": "What to fetch: page with a path, search with a query; \
                                    the index, if neither is given."
                },
                "path": text_arg(300, "A page handle you were shown, such as P2, or a page's path."),
                "query": text_arg(200, "Words to look for in the pages."),
                "page": page_arg()
            }),
            &[],
        ),
        spec(
            "read_document",
            "A project document's text, 20 lines a page. Each sentence follows its quote handle \
             (ev_…), which an answer can cite.",
            json!({
                "path": text_arg(1000, "The document's path in the project folder, such as notes/memo.md."),
                "page": page_arg()
            }),
            &["path"],
        ),
        spec(
            "search_project",
            "Full-text search over the project's documents: the matching sentence of each passage, best \
             first, after its quote handle (ev_…), which an answer can cite, and where it opens.",
            json!({
                "query": text_arg(200, "Words to look for; any of them may match."),
                "page": page_arg()
            }),
            &["query"],
        ),
    ]
}

/// The read tools as a closed set, for a run that offers only them.
pub fn read_tool_set() -> ToolSet {
    ToolSet::new(read_tools())
}

fn checked_set() -> &'static ToolSet {
    static SET: OnceLock<ToolSet> = OnceLock::new();
    SET.get_or_init(read_tool_set)
}

/// Performs a read tool's call over a project's store, mapping the handles in its arguments back to
/// keys through the run's `book`. The call is checked against its schema first: a bad one earns a
/// one-line correction ([`ToolError::correction`]) and reads nothing.
pub fn dispatch(
    store: &ProjectStore,
    book: &HandleBook,
    call: &ToolCall,
) -> Result<ToolOutput, ToolError> {
    dispatch_with(store, book, call, None)
}

/// A document of the project as `read_document` shows it, for a tool that kept the document itself
/// (`read_page`, S080): `page` of its text, 20 lines a page, each sentence after its quote handle, which
/// an answer can cite. The footer names `read_document` for the next page: once kept, a page read from
/// the web is read like any document, with no call and nothing to ask.
pub fn document_shown(
    store: &ProjectStore,
    book: &HandleBook,
    doc: &Document,
    page: usize,
) -> Result<ToolOutput, ToolError> {
    let call = ToolCall {
        id: cc_core::EffectId(0),
        name: "read_document".into(),
        args: json!({ "path": doc.path, "page": page.max(1) }),
    };
    Cx {
        store,
        drawn: &[],
        scope: None,
        book,
        call: &call,
        meaning: None,
        prepared: Prepared::default(),
        several: None,
        bound: &[],
    }
    .document_pages(doc)
}

/// A query's vector by meaning, with the model that made it, or none when meaning search is not
/// ready (no model, or the chunks not embedded by it).
pub type Meaning<'a> = &'a dyn Fn(&str) -> Option<(String, Vec<f32>)>;

/// What a `search_project` call was prepared with before it runs.
#[derive(Clone, Copy, Default)]
pub struct Prepared<'a> {
    /// The chunk ids System One reordered the search's first results into, best first; they lead,
    /// and the rest follow in search's own order (S136).
    pub order: Option<&'a [String]>,
    /// The search's own hits for this call's query, best first, when they were gathered already
    /// (S440): the tool shows these and searches nothing. Whoever hands them over has checked that
    /// they still stand.
    pub hits: Option<&'a [cc_ingest::ChunkHit]>,
}

/// As [`dispatch`], with `meaning` to embed a search's words, so `search_project` finds by words
/// and by meaning together (S044).
pub fn dispatch_with(
    store: &ProjectStore,
    book: &HandleBook,
    call: &ToolCall,
    meaning: Option<Meaning<'_>>,
) -> Result<ToolOutput, ToolError> {
    dispatch_ordered(store, book, call, meaning, None)
}

/// As [`dispatch_with`], with `order`: the chunk ids System One reordered `search_project`'s first
/// results into, best first; they lead, and the rest follow in search's own order (S136).
pub fn dispatch_ordered(
    store: &ProjectStore,
    book: &HandleBook,
    call: &ToolCall,
    meaning: Option<Meaning<'_>>,
    order: Option<&[String]>,
) -> Result<ToolOutput, ToolError> {
    dispatch_across(
        store,
        &[],
        book,
        call,
        meaning,
        Prepared { order, hits: None },
    )
}

/// As [`dispatch_ordered`], also reading the projects the asking one draws on (S158): search and
/// reading a document reach their files too, each read as it stands, and everything from one of them
/// names it ("Company project › sales/case-studies.md"). `prepared` is what a search was prepared
/// with: System One's order, and its hits when they were gathered already (S440).
pub fn dispatch_across(
    store: &ProjectStore,
    drawn: &[cc_ingest::Drawn<'_>],
    book: &HandleBook,
    call: &ToolCall,
    meaning: Option<Meaning<'_>>,
    prepared: Prepared<'_>,
) -> Result<ToolOutput, ToolError> {
    dispatch_bound(store, drawn, book, call, meaning, prepared, None, &[])
}

/// The most things one name's lookup reads when the name means several (S256, an assumption).
pub const EVERY_MATCH_MOST: usize = 3;

/// As [`dispatch_across`], for a lookup made at once, which nothing can make again with a handle
/// (S256): a name that means several things in the map is looked up for each, the closest three, and
/// the output says so in its first line, then gives each thing's result under its name. With every
/// one failing, the call fails, saying so.
pub fn dispatch_every(
    store: &ProjectStore,
    drawn: &[cc_ingest::Drawn<'_>],
    book: &HandleBook,
    call: &ToolCall,
    meaning: Option<Meaning<'_>>,
    prepared: Prepared<'_>,
) -> Result<ToolOutput, ToolError> {
    let noted = RefCell::new(None);
    let mut first: Option<(String, usize)> = None;
    let mut passed = 0usize;
    let mut done: Vec<(Settled, Out)> = Vec::new();
    let mut to_do: Vec<Settled> = vec![Vec::new()];
    while let Some(bound) = to_do.pop() {
        noted.replace(None);
        let out = dispatch_bound(
            store,
            drawn,
            book,
            call,
            meaning,
            prepared,
            Some(&noted),
            &bound,
        );
        match (out, noted.take()) {
            // Another name of the call means several things: each of its closest is tried in turn.
            (Err(_), Some(several)) => {
                passed += several.total - several.nodes.len();
                first.get_or_insert((several.name.clone(), several.total));
                for node in several.nodes.into_iter().rev() {
                    let mut next = bound.clone();
                    next.push((several.arg.clone(), node));
                    to_do.push(next);
                }
            }
            // No name was in doubt: the call's own result.
            (out, _) if bound.is_empty() => return out,
            (_, _) if done.len() == EVERY_MATCH_MOST => passed += 1,
            (out, _) => done.push((bound, out)),
        }
    }
    let Some((name, total)) = first else {
        return Err(ToolError::BadArguments {
            name: call.name.clone(),
            why: "the name could not be looked up".into(),
        });
    };
    let looked = done.len();
    if let Some(why) = done
        .iter()
        .all(|(_, out)| out.is_err())
        .then(|| done.first().and_then(|(_, out)| out.as_ref().err()))
        .flatten()
    {
        return Err(ToolError::BadArguments {
            name: call.name.clone(),
            why: format!(
                "{name:?} means {total} things and none could be looked up: {}",
                why.correction().trim_end_matches('.')
            ),
        });
    }
    let how_many = match (looked, passed) {
        (2, 0) => "looked at both".to_string(),
        (n, 0) => format!("looked at all {n}"),
        (n, p) => format!("looked at the {n} closest, {p} passed over"),
    };
    let mut text = braces(&format!("{name:?} means {total} things; {how_many}."));
    let mut shown = Vec::new();
    let mut meter = Meter::default();
    for (bound, out) in done {
        let label: Vec<String> = bound
            .iter()
            .map(|(_, n)| format!("{} ({})", n.name, n.kind))
            .collect();
        let label = braces(&label.join(", "));
        match out {
            Ok(out) => {
                let _ = write!(
                    text,
                    "\n\nFor {label}:\n{}",
                    shifted(&out.text, shown.len())
                );
                shown.extend(out.shown);
                meter.add(out.meter);
            }
            Err(e) => {
                let _ = write!(text, "\n\nFor {label}: {}", braces(&e.correction()));
            }
        }
    }
    Ok(ToolOutput { text, shown, meter })
}

/// Text with its braces doubled, so it is read as words and never as a reference to something shown.
fn braces(text: &str) -> String {
    text.replace('{', "{{").replace('}', "}}")
}

/// An output's text with each reference to the thing shown at `{n}` moved on by `by`, so several
/// outputs can share one list of things shown.
fn shifted(text: &str, by: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push_str("{{");
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push_str("}}");
            }
            '{' => {
                let mut digits = String::new();
                while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                    digits.push(*d);
                    chars.next();
                }
                out.push('{');
                match digits.parse::<usize>() {
                    Ok(n) if chars.peek() == Some(&'}') => out.push_str(&(n + by).to_string()),
                    _ => out.push_str(&digits),
                }
            }
            c => out.push(c),
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn dispatch_bound<'a>(
    store: &'a ProjectStore,
    drawn: &'a [cc_ingest::Drawn<'a>],
    book: &'a HandleBook,
    call: &'a ToolCall,
    meaning: Option<Meaning<'a>>,
    prepared: Prepared<'a>,
    several: Option<&'a RefCell<Option<Several>>>,
    bound: &'a [(String, Node)],
) -> Result<ToolOutput, ToolError> {
    checked_set().check(call)?;
    let cx = Cx {
        store,
        drawn,
        scope: None,
        book,
        call,
        meaning,
        prepared,
        several,
        bound,
    };
    // A walk from a project drawn on runs in that project's graph, as if it were the asking one; what it
    // shows comes back qualified with the project (S158).
    if matches!(
        call.name.as_str(),
        "neighbourhood" | "causal_paths" | "timeline" | "evidence"
    ) && let Some(d) = cx.scope_of_args()?
    {
        let inner = Cx {
            store: d.store,
            drawn: &[],
            scope: Some(d),
            ..cx
        };
        let mut out = match call.name.as_str() {
            "neighbourhood" => inner.neighbourhood(),
            "causal_paths" => inner.causal_paths(),
            "timeline" => inner.timeline(),
            _ => inner.evidence(),
        }?;
        for shown in &mut out.shown {
            shown.key = cc_ingest::qualify_key(d.id, &shown.key);
        }
        return Ok(out);
    }
    match call.name.as_str() {
        "resolve" => cx.resolve(),
        "neighbourhood" => cx.neighbourhood(),
        "causal_paths" => cx.causal_paths(),
        "timeline" => cx.timeline(),
        "evidence" => cx.evidence(),
        "codex" => cx.codex(),
        "read_document" => cx.read_document(),
        "search_project" => cx.search_project(),
        _ => Err(ToolError::UnknownTool {
            name: call.name.clone(),
        }),
    }
}

// ---- Output: lines that name shown things by place, paged ----

#[derive(Debug, Clone)]
enum Seg {
    Text(String),
    Ref(usize),
}

/// One line of output: text, and references to shown things.
#[derive(Debug, Clone, Default)]
struct Line(Vec<Seg>);

impl Line {
    fn text(s: impl Into<String>) -> Self {
        Line(vec![Seg::Text(s.into())])
    }
    fn t(mut self, s: impl Into<String>) -> Self {
        self.0.push(Seg::Text(s.into()));
        self
    }
    fn r(mut self, i: usize) -> Self {
        self.0.push(Seg::Ref(i));
        self
    }
}

/// Everything an output may show, each once.
#[derive(Debug, Default)]
struct Refs(Vec<Shown>);

impl Refs {
    fn show(&mut self, kind: HandleKind, key: &str) -> usize {
        if let Some(i) = self.0.iter().position(|s| s.kind == kind && s.key == key) {
            return i;
        }
        self.0.push(Shown {
            kind,
            key: key.to_string(),
        });
        self.0.len() - 1
    }
    fn node(&mut self, id: &NodeId) -> usize {
        self.show(HandleKind::Node, id.as_str())
    }
    fn edge(&mut self, e: &Edge) -> usize {
        self.show(HandleKind::Edge, &edge_key(e))
    }
}

/// An edge's key, as the handle book holds it.
fn edge_key(e: &Edge) -> String {
    format!("{}|{}|{}", e.from, e.kind, e.to)
}

/// Writes the lines, each `{n}` numbered by its place in the shown list of this page alone.
fn render<'l>(
    refs: &[Shown],
    lines: impl Iterator<Item = &'l Line>,
    footer: Option<String>,
) -> ToolOutput {
    let mut place: Vec<Option<usize>> = vec![None; refs.len()];
    let mut shown = Vec::new();
    let mut text = String::new();
    for line in lines {
        if !text.is_empty() {
            text.push('\n');
        }
        for seg in &line.0 {
            match seg {
                Seg::Text(s) => escape(s, &mut text),
                Seg::Ref(i) => {
                    let (Some(slot), Some(thing)) = (place.get_mut(*i), refs.get(*i)) else {
                        continue;
                    };
                    let n = *slot.get_or_insert_with(|| {
                        shown.push(thing.clone());
                        shown.len() - 1
                    });
                    let _ = write!(text, "{{{n}}}");
                }
            }
        }
    }
    if let Some(f) = footer {
        text.push('\n');
        escape(&f, &mut text);
    }
    ToolOutput {
        text,
        shown,
        meter: Meter::default(),
    }
}

/// Free text with its braces doubled, so the core reads them as literal braces.
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '{' => out.push_str("{{"),
            '}' => out.push_str("}}"),
            c => out.push(c),
        }
    }
}

/// Text on one line: each run of spaces, tabs and line breaks becomes one space, cut at `max` characters.
fn flat(s: &str, max: usize) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        one
    } else {
        let cut: String = one.chars().take(max).collect();
        format!("{}…", cut.trim_end())
    }
}

/// `1 thing` or `3 things`.
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// A text's lines as shown: each cut at about [`WRAP`] characters, with the character offset where it
/// starts, so a place in the text can be found on its page.
fn display_lines(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut at = 0;
    for raw in text.split('\n') {
        let len = raw.chars().count();
        let chars: Vec<char> = raw.strip_suffix('\r').unwrap_or(raw).chars().collect();
        if chars.is_empty() {
            out.push((at, String::new()));
        }
        let mut i = 0;
        while i < chars.len() {
            let mut j = (i + WRAP).min(chars.len());
            if j < chars.len()
                && let Some(k) = (i + WRAP / 2..j)
                    .rev()
                    .find(|k| chars.get(*k) == Some(&' '))
            {
                j = k + 1;
            }
            let piece: String = chars.get(i..j).unwrap_or_default().iter().collect();
            out.push((at + i, piece.trim_end().to_string()));
            i = j;
        }
        at += len + 1;
    }
    while out.last().is_some_and(|(_, l)| l.trim().is_empty()) {
        out.pop();
    }
    out
}

/// The page of [`display_lines`] that holds a character offset.
fn page_of(starts: &[usize], at: usize) -> usize {
    starts.partition_point(|s| *s <= at).saturating_sub(1) / PAGE_LINES + 1
}

/// A document's parsed text as characters, its layout, and where each shown line starts.
struct Text {
    chars: Vec<char>,
    layout: Layout,
    starts: Vec<usize>,
}

/// The project's documents by id, their text, and where a place in each opens.
struct Docs<'a> {
    store: &'a ProjectStore,
    drawn: &'a [cc_ingest::Drawn<'a>],
    by_id: HashMap<String, Document>,
    texts: HashMap<String, Option<Text>>,
}

impl<'a> Docs<'a> {
    /// The asking project's documents and those of each project it draws on, by id.
    fn new(
        store: &'a ProjectStore,
        drawn: &'a [cc_ingest::Drawn<'a>],
    ) -> Result<Self, cc_ingest::IngestError> {
        let by_id = cc_ingest::documents_across(store, drawn)?
            .into_iter()
            .map(|d| (d.id.clone(), d))
            .collect();
        Ok(Docs {
            store,
            drawn,
            by_id,
            texts: HashMap::new(),
        })
    }

    /// A listed document's parsed text, read once, from whichever file it is in.
    fn text(&mut self, doc_id: &str) -> Option<&Text> {
        if !self.texts.contains_key(doc_id) {
            let text = cc_ingest::parsed_across(self.store, self.drawn, doc_id)
                .ok()
                .flatten()
                .filter(|_| self.by_id.contains_key(doc_id))
                .map(|p| {
                    let chars: Vec<char> = p.text.chars().collect();
                    let layout = Layout::of(&chars);
                    Text {
                        starts: layout.starts(),
                        layout,
                        chars,
                    }
                });
            self.texts.insert(doc_id.to_string(), text);
        }
        self.texts.get(doc_id).and_then(Option::as_ref)
    }

    /// Where a span opens, in words the model can act on.
    fn place(&mut self, doc_id: &str, start: usize, end: usize) -> String {
        let Some(path) = self.by_id.get(doc_id).map(|d| d.path.clone()) else {
            return format!("a document no longer listed, chars {start}–{end}");
        };
        match self.text(doc_id).filter(|t| !t.starts.is_empty()) {
            Some(t) => format!(
                "{path}, read_document page {}, chars {start}–{end}",
                page_of(&t.starts, start)
            ),
            None => format!("{path}, chars {start}–{end}"),
        }
    }

    /// The text of a span key, if it names a span of a document this project lists.
    fn span(&mut self, key: &str) -> Option<(String, usize, usize, String)> {
        let (doc, start, end) = parse_span_key(key)?;
        let text: String = self.text(doc)?.chars.get(start..end)?.iter().collect();
        Some((doc.to_string(), start, end, text))
    }
}

// ---- The calls ----

#[derive(Clone, Copy)]
struct Cx<'a> {
    store: &'a ProjectStore,
    /// The projects the asking one draws on, read only (S158).
    drawn: &'a [cc_ingest::Drawn<'a>],
    /// The project drawn on this call walks in, when its handles came from one: `store` is then its
    /// file, and the keys it is given are unqualified.
    scope: Option<&'a cc_ingest::Drawn<'a>>,
    book: &'a HandleBook,
    call: &'a ToolCall,
    meaning: Option<Meaning<'a>>,
    prepared: Prepared<'a>,
    /// Where a name that means several things is noted, for a lookup that reads each (S256); none for
    /// a call the model can make again with a handle.
    several: Option<&'a RefCell<Option<Several>>>,
    /// Arguments already settled on one of the things their name means (S256).
    bound: &'a [(String, Node)],
}

/// A name that means several things in the map (S256): the argument that gave it, the closest few and
/// how many there are in all.
struct Several {
    arg: String,
    name: String,
    nodes: Vec<Node>,
    total: usize,
}

type Out = Result<ToolOutput, ToolError>;

/// The arguments of a call settled on one thing each, by the argument's name (S256).
type Settled = Vec<(String, Node)>;

/// How a kind of handle is named to the model, an example, and how to come by one.
fn kind_words(kind: HandleKind) -> (&'static str, &'static str, &'static str) {
    match kind {
        HandleKind::Node => ("a node", "N3", "call resolve with its name first"),
        HandleKind::Edge => (
            "a link",
            "E2",
            "call neighbourhood on one of its ends first",
        ),
        HandleKind::Evidence => ("a quote", "ev_4", "call evidence on a node or link first"),
        HandleKind::Page => ("a Wiki page", "P2", "call codex with op list first"),
        HandleKind::Output => (
            "a command's output",
            "out_1",
            "run the command with run_command first",
        ),
    }
}

impl<'a> Cx<'a> {
    fn name(&self) -> &str {
        &self.call.name
    }

    fn bad(&self, why: impl Into<String>) -> ToolError {
        ToolError::BadArguments {
            name: self.call.name.clone(),
            why: why.into(),
        }
    }

    fn fail(&self, e: &impl Catalogued) -> ToolError {
        ToolError::failed(&self.call.name, e)
    }

    /// A graph failure, with "no such node" read as "not in this project".
    fn graph_fail(&self, e: GraphError) -> ToolError {
        match e {
            GraphError::NoSuchNode(_) => ToolError::NotInProject,
            e => self.fail(&e),
        }
    }

    fn arg(&self, key: &str) -> Option<&'a Value> {
        self.call.args.get(key).filter(|v| !v.is_null())
    }

    fn str_arg(&self, key: &str) -> Option<&'a str> {
        self.arg(key).and_then(Value::as_str).map(str::trim)
    }

    fn need_str(&self, key: &str) -> Result<&'a str, ToolError> {
        self.str_arg(key)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| self.bad(format!("{key} is missing")))
    }

    fn str_list(&self, key: &str) -> Vec<&'a str> {
        self.arg(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::trim).collect())
            .unwrap_or_default()
    }

    fn page(&self) -> usize {
        self.arg("page")
            .and_then(Value::as_u64)
            .and_then(|p| usize::try_from(p).ok())
            .unwrap_or(1)
            .max(1)
    }

    fn graph(&self) -> Result<Graph<'a>, ToolError> {
        Graph::new(self.store).map_err(|e| self.fail(&e))
    }

    /// The documents this call reads, named under its project when it walks in one drawn on.
    fn docs(&self) -> Result<Docs<'a>, ToolError> {
        let mut docs = Docs::new(self.store, self.drawn).map_err(|e| self.fail(&e))?;
        if let Some(s) = self.scope {
            for d in docs.by_id.values_mut() {
                d.path = format!("{} › {}", s.name, d.path);
            }
        }
        Ok(docs)
    }

    /// The project drawn on that a walk's handles came from, if any: every node, link and quote it
    /// names must come from one project.
    fn scope_of_args(&self) -> Result<Option<&'a cc_ingest::Drawn<'a>>, ToolError> {
        let mut texts: Vec<&str> = ["node", "from", "to", "around"]
            .iter()
            .filter_map(|a| self.str_arg(a))
            .collect();
        texts.extend(self.str_list("of"));
        let mut found: Option<Option<&str>> = None;
        for text in texts {
            let Some((_, key)) = self.book.resolve(&Handle::parse(text)) else {
                continue;
            };
            let (project, _) = cc_ingest::unqualify_key(key);
            match found {
                None => found = Some(project),
                Some(p) if p == project => {}
                Some(_) => {
                    return Err(self
                        .bad("these come from different projects; walk one project's at a time"));
                }
            }
        }
        Ok(match found.flatten() {
            Some(p) => Some(
                self.drawn
                    .iter()
                    .find(|d| d.id == p)
                    .ok_or(ToolError::NotInProject)?,
            ),
            None => None,
        })
    }

    /// The key behind a handle the run was shown, of the kind wanted.
    fn key_of(&self, arg: &str, text: &str, want: HandleKind) -> Result<String, ToolError> {
        let handle = Handle::parse(text);
        let (a, example, how) = kind_words(want);
        match handle.kind() {
            None => Err(self.bad(format!(
                "{arg} takes {a} handle such as {example}, not {text:?}; {how}"
            ))),
            Some(kind) if kind != want => Err(self.bad(format!(
                "{text} is {}, not {a}; {arg} takes {a} handle such as {example}",
                kind_words(kind).0
            ))),
            Some(_) => match self.book.resolve(&handle) {
                // Walking in a project drawn on, its keys are read in its own file.
                Some((_, key)) => match (self.scope, cc_ingest::unqualify_key(key)) {
                    (None, _) => Ok(key.to_string()),
                    (Some(d), (Some(p), raw)) if p == d.id => Ok(raw),
                    (Some(_), _) => Err(ToolError::NotInProject),
                },
                None => Err(self.bad(format!("{text} is not {a} you have been shown; {how}"))),
            },
        }
    }

    /// The node an argument names, if it was given; one the project's map lacks is not in this project.
    fn node_arg(&self, g: &Graph<'_>, arg: &str) -> Result<Option<Node>, ToolError> {
        let Some(text) = self.str_arg(arg) else {
            return Ok(None);
        };
        // Already settled on one of the things its name means (S256).
        if let Some((_, node)) = self.bound.iter().find(|(a, _)| a == arg) {
            return Ok(Some(node.clone()));
        }
        // Not a handle: the thing's name, so a lookup can be named before anything is shown (S238).
        if Handle::parse(text).kind().is_none() {
            return self.node_named(g, arg, text).map(Some);
        }
        let key = self.key_of(arg, text, HandleKind::Node)?;
        match g.node(&NodeId::from_stored(key)) {
            Ok(Some(n)) => Ok(Some(n)),
            Ok(None) => Err(ToolError::NotInProject),
            Err(e) => Err(self.graph_fail(e)),
        }
    }

    /// The node a name means (S238): the one match, or the one whose name is the name given. None, or
    /// several as near, is a correction naming them, so the run can resolve the name and take a handle.
    fn node_named(&self, g: &Graph<'_>, arg: &str, name: &str) -> Result<Node, ToolError> {
        let found = g.resolve(name, GATHER).map_err(|e| self.graph_fail(e))?;
        let mut items = found.items;
        if items.len() > 1 {
            let exact: Vec<Node> = items
                .iter()
                .filter(|n| n.name.trim().eq_ignore_ascii_case(name.trim()))
                .cloned()
                .collect();
            if exact.len() == 1 {
                items = exact;
            }
        }
        match items.len() {
            0 => Err(self.bad(format!(
                "{arg}: nothing in the map is called {name:?}; try resolve with a shorter name, or search_project for the words"
            ))),
            1 => Ok(items.remove(0)),
            n => {
                let names: Vec<String> = items
                    .iter()
                    .take(5)
                    .map(|i| format!("{} ({})", i.name, i.kind))
                    .collect();
                let more = if n > 5 { format!(" and {} more", n - 5) } else { String::new() };
                // A lookup that reads each is told which they are, the closest first (S256).
                if let Some(noted) = self.several {
                    noted.replace(Some(Several {
                        arg: arg.to_string(),
                        name: name.to_string(),
                        nodes: items.iter().take(EVERY_MATCH_MOST).cloned().collect(),
                        total: n,
                    }));
                }
                Err(self.bad(format!(
                    "{arg}: {name:?} may mean {n} things: {}{more}; resolve it and use one's handle",
                    names.join(", ")
                )))
            }
        }
    }

    fn need_node(&self, g: &Graph<'_>, arg: &str) -> Result<Node, ToolError> {
        self.node_arg(g, arg)?
            .ok_or_else(|| self.bad(format!("{arg} is missing")))
    }

    /// Lays lines out a page at a time under a header, with a footer when there is more than one page.
    fn paged(&self, refs: Refs, header: Option<Line>, lines: Vec<Line>) -> Out {
        let pages = lines.len().div_ceil(PAGE_LINES).max(1);
        let page = self.page();
        if page > pages {
            let there = if pages == 1 {
                "there is 1 page".to_string()
            } else {
                format!("there are {pages} pages")
            };
            return Err(self.bad(format!("page {page} is past the end; {there}")));
        }
        let body = lines
            .get((page - 1) * PAGE_LINES..(page * PAGE_LINES).min(lines.len()))
            .unwrap_or_default();
        let footer = (pages > 1).then(|| {
            if page < pages {
                format!(
                    "Page {page} of {pages}; call {} with page {} for the next.",
                    self.name(),
                    page + 1
                )
            } else {
                format!("Page {page} of {pages}.")
            }
        });
        Ok(render(&refs.0, header.iter().chain(body), footer))
    }

    /// One line of plain words and nothing shown.
    fn say(&self, refs: Refs, line: Line) -> Out {
        self.paged(refs, None, vec![line])
    }

    fn resolve(&self) -> Out {
        let name = self.need_str("name")?;
        let g = self.graph()?;
        let found = g.resolve(name, GATHER).map_err(|e| self.graph_fail(e))?;
        let mut refs = Refs::default();
        // Each project drawn on is asked too; a thing from one is named with its project (S158).
        let mut items: Vec<(Option<&cc_ingest::Drawn<'_>>, Node)> =
            found.items.into_iter().map(|n| (None, n)).collect();
        let mut stopped_at_budget = found.stopped_at_budget;
        for d in self.drawn {
            if let Ok(theirs) = Graph::new(d.store).and_then(|g| g.resolve(name, GATHER)) {
                stopped_at_budget |= theirs.stopped_at_budget;
                items.extend(theirs.items.into_iter().map(|n| (Some(d), n)));
            }
        }
        if items.is_empty() {
            return self.say(
                refs,
                Line::text(format!(
                    "No node matches {name:?}; try a shorter or different name, or search_project for the words."
                )),
            );
        }
        let header = Line::text(format!(
            "{name:?} may mean {}:",
            count(items.len(), "node", "nodes")
        ));
        let mut lines: Vec<Line> = items
            .iter()
            .map(|(d, n)| match d {
                None => node_line(&mut refs, n),
                Some(d) => {
                    let mut theirs = n.clone();
                    theirs.id = NodeId::from_stored(cc_ingest::qualify_key(d.id, n.id.as_str()));
                    node_line(&mut refs, &theirs).t(format!(" in {}", d.name))
                }
            })
            .collect();
        if stopped_at_budget {
            lines.push(stopped());
        }
        self.paged(refs, Some(header), lines)
    }

    fn neighbourhood(&self) -> Out {
        let g = self.graph()?;
        let node = self.need_node(&g, "node")?;
        let types = self.str_list("types");
        let walked = g
            .neighbourhood(&node.id, &types, GATHER)
            .map_err(|e| self.graph_fail(e))?;
        let mut refs = Refs::default();
        let of_types = if types.is_empty() {
            String::new()
        } else {
            format!(" of type {}", types.join(", "))
        };
        if walked.items.is_empty() {
            let line = node_line(&mut refs, &node).t(format!(
                " has no links{of_types}; try evidence for its quotes, or timeline around it."
            ));
            return self.say(refs, line);
        }
        // One line for each link of the world (S383): links of one type to the names of one thing
        // joined as the same are one, under the name that stands for it, with all their quotes. The
        // first such link is its handle, and its quotes fetch theirs too.
        let mut told: Vec<(Direction, Edge, Node, BTreeSet<String>)> = Vec::new();
        for nb in &walked.items {
            let end = g
                .standing(&nb.node.id)
                .map_err(|e| self.graph_fail(e))?
                .unwrap_or_else(|| nb.node.clone());
            match told
                .iter_mut()
                .find(|(d, e, n, _)| *d == nb.direction && e.kind == nb.edge.kind && n.id == end.id)
            {
                Some((_, _, _, ids)) => ids.extend(nb.edge.evidence_ids.iter().cloned()),
                None => told.push((
                    nb.direction,
                    nb.edge.clone(),
                    end,
                    nb.edge.evidence_ids.iter().cloned().collect(),
                )),
            }
        }
        let header = node_line(&mut refs, &node).t(format!(
            " has {}{of_types}:",
            count(told.len(), "link", "links")
        ));
        let mut lines: Vec<Line> = told
            .into_iter()
            .map(|(direction, mut edge, end, ids)| {
                let arrow = match direction {
                    Direction::Out => format!(" -{}-> ", edge.kind),
                    Direction::In => format!(" <-{}- ", edge.kind),
                };
                let line = Line::default().r(refs.edge(&edge)).t(arrow);
                edge.evidence_ids = ids.into_iter().collect();
                line.r(refs.node(&end.id)).t(format!(
                    " {:?} ({}): {}{}",
                    end.name,
                    end.kind,
                    flat(edge.reason.shown(), WRAP),
                    quotes(&edge)
                ))
            })
            .collect();
        if walked.stopped_at_budget {
            lines.push(stopped());
        }
        self.paged(refs, Some(header), lines)
    }

    fn causal_paths(&self) -> Out {
        let g = self.graph()?;
        let from = self.need_node(&g, "from")?;
        let to = self.need_node(&g, "to")?;
        if from.id == to.id {
            return Err(self.bad("from and to are the same node"));
        }
        let hops = self.arg("max_hops").and_then(Value::as_u64).unwrap_or(HOPS);
        let walked = g
            .causal_paths(&from.id, &to.id, usize::try_from(hops).unwrap_or(1), PATHS)
            .map_err(|e| self.graph_fail(e))?;
        let mut refs = Refs::default();
        let ends = |refs: &mut Refs, lead: &str, mid: &str| {
            Line::text(lead)
                .r(refs.node(&from.id))
                .t(format!(" {:?}{mid}", from.name))
                .r(refs.node(&to.id))
                .t(format!(" {:?}", to.name))
        };
        if walked.items.is_empty() {
            let wider = if hops < MAX_HOPS {
                ", or a larger max_hops"
            } else {
                ""
            };
            let line = ends(&mut refs, "No path leads from ", " to ").t(format!(
                " within {}; try neighbourhood on either{wider}.",
                count(usize::try_from(hops).unwrap_or(0), "step", "steps")
            ));
            return self.say(refs, line);
        }
        let mut names: HashMap<NodeId, Node> = HashMap::new();
        names.insert(from.id.clone(), from.clone());
        names.insert(to.id.clone(), to.clone());
        let header = ends(
            &mut refs,
            &format!(
                "{} from ",
                count(walked.items.len(), "path leads", "paths lead")
            ),
            " to ",
        )
        .t(", shortest first:");
        let mut lines = Vec::new();
        for (i, path) in walked.items.iter().enumerate() {
            lines.push(Line::text(format!(
                "Path {}, {}:",
                i + 1,
                count(path.edges.len(), "step", "steps")
            )));
            for e in &path.edges {
                for id in [&e.from, &e.to] {
                    if !names.contains_key(id) {
                        let n = g.node(id).map_err(|e| self.graph_fail(e))?;
                        if let Some(n) = n {
                            names.insert(id.clone(), n);
                        }
                    }
                }
                lines.push(edge_line(&mut refs, &names, e));
            }
        }
        if walked.stopped_at_budget {
            lines.push(Line::text(format!(
                "Stopped at {PATHS} paths; there may be more: try a smaller max_hops."
            )));
        }
        self.paged(refs, Some(header), lines)
    }

    fn timeline(&self) -> Out {
        let g = self.graph()?;
        let around = self.node_arg(&g, "around")?;
        let from = self.str_arg("from").filter(|s| !s.is_empty());
        let to = self.str_arg("to").filter(|s| !s.is_empty());
        let walked = g
            .timeline(
                &TimelineQuery {
                    around: around.as_ref().map(|n| n.id.clone()),
                    from: from.map(str::to_string),
                    to: to.map(str::to_string),
                },
                GATHER,
            )
            .map_err(|e| self.graph_fail(e))?;
        let mut refs = Refs::default();
        let mut limits = Line::default();
        if let Some(n) = &around {
            limits = limits
                .t(" around ")
                .r(refs.node(&n.id))
                .t(format!(" {:?}", n.name));
        }
        if let Some(f) = from {
            limits = limits.t(format!(" from {f}"));
        }
        if let Some(t) = to {
            limits = limits.t(format!(" to {t}"));
        }
        let limited = around.is_some() || from.is_some() || to.is_some();
        if walked.items.is_empty() {
            let line = if limited {
                let mut line = Line::text("No dated nodes");
                line.0.extend(limits.0);
                line.t("; try timeline without limits, or neighbourhood for links.")
            } else {
                Line::text("No node in this project has a date yet; try resolve or search_project.")
            };
            return self.say(refs, line);
        }
        let mut header = Line::text(count(walked.items.len(), "dated node", "dated nodes"));
        header.0.extend(limits.0);
        let header = header.t(", in date order:");
        let mut lines: Vec<Line> = walked
            .items
            .iter()
            .map(|n| {
                Line::text(format!(
                    "{} ",
                    n.occurred_at.as_deref().unwrap_or("undated")
                ))
                .r(refs.node(&n.id))
                .t(format!(" {:?} ({})", n.name, n.kind))
            })
            .collect();
        if walked.stopped_at_budget {
            lines.push(stopped());
        }
        self.paged(refs, Some(header), lines)
    }

    fn evidence(&self) -> Out {
        let g = self.graph()?;
        let asked = self.str_list("of");
        if asked.is_empty() {
            return Err(self.bad("of is missing"));
        }
        let mut docs = self.docs()?;
        let mut refs = Refs::default();
        let mut names: HashMap<NodeId, Node> = HashMap::new();
        let mut lines = Vec::new();
        for text in asked {
            let kind = Handle::parse(text).kind();
            match kind {
                Some(HandleKind::Node) => {
                    let id = NodeId::from_stored(self.key_of("of", text, HandleKind::Node)?);
                    let node = g
                        .node(&id)
                        .map_err(|e| self.graph_fail(e))?
                        .ok_or(ToolError::NotInProject)?;
                    let spans = g
                        .evidence(&EvidenceOf::Node(id))
                        .map_err(|e| self.graph_fail(e))?;
                    lines.push(node_line(&mut refs, &node).t(":"));
                    if spans.is_empty() {
                        lines.push(Line::text("  No quotes are kept for it."));
                    }
                    for ev in &spans {
                        lines.push(quote_line(&mut refs, &mut docs, ev));
                    }
                }
                Some(HandleKind::Edge) => {
                    let key = self.key_of("of", text, HandleKind::Edge)?;
                    let mut edge = self.edge(&g, &key)?;
                    // Its ends under the names that stand for them, and the quotes of every link
                    // of its type between the same things under their other names (S383).
                    for id in [&edge.from, &edge.to] {
                        if !names.contains_key(id)
                            && let Some(n) = g.standing(id).map_err(|e| self.graph_fail(e))?
                        {
                            names.insert(id.clone(), n);
                        }
                    }
                    let told = g.parallel(&edge).map_err(|e| self.graph_fail(e))?;
                    let mut spans: Vec<cc_graph::Evidence> = Vec::new();
                    for e in told.iter().chain(told.is_empty().then_some(&edge)) {
                        for ev in g
                            .evidence(&EvidenceOf::Edge {
                                from: e.from.clone(),
                                kind: e.kind.clone(),
                                to: e.to.clone(),
                            })
                            .map_err(|e| self.graph_fail(e))?
                        {
                            if !spans.iter().any(|s| s.id == ev.id) {
                                spans.push(ev);
                            }
                        }
                    }
                    let ids: BTreeSet<String> = told
                        .iter()
                        .flat_map(|e| e.evidence_ids.iter().cloned())
                        .chain(edge.evidence_ids.iter().cloned())
                        .collect();
                    edge.evidence_ids = ids.into_iter().collect();
                    lines.push(edge_line(&mut refs, &names, &edge).t(":"));
                    if spans.is_empty() {
                        lines.push(Line::text(
                            "  No quotes: this link was derived, not quoted.",
                        ));
                    }
                    for ev in &spans {
                        lines.push(quote_line(&mut refs, &mut docs, ev));
                    }
                }
                Some(HandleKind::Evidence) => {
                    let key = self.key_of("of", text, HandleKind::Evidence)?;
                    if key.starts_with("span:") {
                        let (doc, start, end, quote) =
                            docs.span(&key).ok_or(ToolError::NotInProject)?;
                        lines.push(Line::text("  ").r(refs.show(HandleKind::Evidence, &key)).t(
                            format!(
                                " {}: \"{}\"",
                                docs.place(&doc, start, end),
                                flat(&quote, QUOTE)
                            ),
                        ));
                        continue;
                    }
                    let spans = g
                        .evidence(&EvidenceOf::Ids(vec![key]))
                        .map_err(|e| self.graph_fail(e))?;
                    let ev = spans.first().ok_or(ToolError::NotInProject)?;
                    lines.push(quote_line(&mut refs, &mut docs, ev));
                }
                Some(HandleKind::Page) => {
                    return Err(self.bad(format!(
                        "{text} is a Wiki page, which has no quotes; of takes nodes (N3), links (E2) or quotes (ev_4)"
                    )));
                }
                Some(HandleKind::Output) => {
                    return Err(self.bad(format!(
                        "{text} is a command's output, which has no quotes; of takes nodes (N3), links (E2) or quotes (ev_4)"
                    )));
                }
                None => {
                    return Err(self.bad(format!(
                        "of takes handles you were shown, such as N3, E2 or ev_4, not {text:?}"
                    )));
                }
            }
        }
        self.paged(refs, None, lines)
    }

    /// The edge behind a key; one the map lacks is not in this project.
    fn edge(&self, g: &Graph<'_>, key: &str) -> Result<Edge, ToolError> {
        let mut parts = key.splitn(3, '|');
        let (Some(from), Some(kind), Some(to)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(ToolError::NotInProject);
        };
        g.edge(&NodeId::from_stored(from), kind, &NodeId::from_stored(to))
            .map_err(|e| self.graph_fail(e))?
            .ok_or(ToolError::NotInProject)
    }

    fn codex(&self) -> Out {
        let codex = Codex::new(self.store).map_err(|e| self.fail(&e))?;
        let path = self.str_arg("path").filter(|s| !s.is_empty());
        let query = self.str_arg("query").filter(|s| !s.is_empty());
        let op = match (self.str_arg("op"), path, query) {
            (Some(op), _, _) => op,
            (None, Some(_), _) => "page",
            (None, None, Some(_)) => "search",
            (None, None, None) => "index",
        };
        let mut refs = Refs::default();
        match op {
            "page" => {
                let path = path.ok_or_else(|| self.bad("op page needs a path"))?;
                let handle = Handle::parse(path);
                let (key, from_book) = match handle.kind() {
                    Some(_) => (self.key_of("path", path, HandleKind::Page)?, true),
                    None => (path.trim_start_matches("./").to_string(), false),
                };
                if !shown_to_runs(&key) {
                    return self.say(
                        refs,
                        Line::text(format!(
                            "{key:?} is the harness's own record of its work, kept for the person; a run \
                             is not shown it. Call codex with op list for the pages there are."
                        )),
                    );
                }
                match codex.page(&key).map_err(|e| self.fail(&e))? {
                    Some(page) => {
                        let header = Line::default()
                            .r(refs.show(HandleKind::Page, &page.path))
                            .t(format!(
                                " {}: {}",
                                page.title,
                                flat(&page.description, WRAP)
                            ))
                            .t(stale_words(page.stale.as_deref()));
                        let lines = display_lines(&page.body_md)
                            .into_iter()
                            .map(|(_, l)| Line::text(l))
                            .collect();
                        self.paged(refs, Some(header), lines)
                    }
                    None if from_book => Err(ToolError::NotInProject),
                    None => self.say(
                        refs,
                        Line::text(format!(
                            "No Wiki page at {key:?}; call codex with op list to see them."
                        )),
                    ),
                }
            }
            "search" => {
                let query = query.ok_or_else(|| self.bad("op search needs a query"))?;
                let hits = codex
                    .search_for_runs(query, GATHER)
                    .map_err(|e| self.fail(&e))?;
                if hits.is_empty() {
                    return self.say(
                        refs,
                        Line::text(format!(
                            "No Wiki page mentions {query:?}; try search_project for the documents."
                        )),
                    );
                }
                let header = Line::text(format!(
                    "{} {query:?}, best first:",
                    count(hits.len(), "Wiki page matches", "Wiki pages match")
                ));
                let lines = hits
                    .iter()
                    .map(|h| {
                        Line::default()
                            .r(refs.show(HandleKind::Page, &h.path))
                            .t(format!(" {}: {}", h.title, flat(&h.snippet, WRAP)))
                    })
                    .collect();
                self.paged(refs, Some(header), lines)
            }
            "list" => {
                let mut pages = codex.list().map_err(|e| self.fail(&e))?;
                pages.retain(|p| shown_to_runs(&p.path));
                if pages.is_empty() {
                    return self.say(
                        refs,
                        Line::text("The Wiki has no pages yet; try search_project or resolve."),
                    );
                }
                let header = Line::text(format!(
                    "{}, by path:",
                    count(pages.len(), "Wiki page", "Wiki pages")
                ));
                let lines = pages
                    .iter()
                    .map(|p| {
                        Line::default()
                            .r(refs.show(HandleKind::Page, &p.path))
                            .t(format!(" {}: {}", p.title, flat(&p.description, WRAP)))
                            .t(stale_words(p.stale.as_deref()))
                    })
                    .collect();
                self.paged(refs, Some(header), lines)
            }
            _ => match codex.page(INDEX_PATH).map_err(|e| self.fail(&e))? {
                Some(page) => {
                    let header = Line::default()
                        .r(refs.show(HandleKind::Page, &page.path))
                        .t(format!(" {}:", page.title))
                        .t(stale_words(page.stale.as_deref()));
                    let lines = display_lines(&page.body_md)
                        .into_iter()
                        .map(|(_, l)| Line::text(l))
                        .collect();
                    self.paged(refs, Some(header), lines)
                }
                None => self.say(
                    refs,
                    Line::text(
                        "No index has been written yet; call codex with op list for the pages, \
                         or search_project for words.",
                    ),
                ),
            },
        }
    }

    fn read_document(&self) -> Out {
        let asked = self.need_str("path")?;
        let found = match self.document_at(asked) {
            Ok(found) => found,
            Err(cc_ingest::IngestError::AmbiguousPath { matches, .. }) => {
                let paths: Vec<&str> = matches.iter().take(5).map(String::as_str).collect();
                return Err(self.bad(format!(
                    "{asked:?} could be {}; give the whole path",
                    paths.join(", ")
                )));
            }
            Err(e) => return Err(self.fail(&e)),
        };
        let Some(doc) = found else {
            return self.say(
                Refs::default(),
                Line::text(format!(
                    "No document at {asked:?}; try search_project for its words, or codex with op list."
                )),
            );
        };
        self.document_pages(&doc)
    }

    /// A document's text, the page asked for: each sentence after its quote handle.
    fn document_pages(&self, doc: &Document) -> Out {
        let parsed =
            cc_ingest::parsed_across(self.store, self.drawn, &doc.id).map_err(|e| self.fail(&e))?;
        let Some(parsed) = parsed else {
            let why = doc.problem.as_deref().unwrap_or("it has no text");
            return self.say(
                Refs::default(),
                Line::text(format!("{} was not read: {why}.", doc.path)),
            );
        };
        let chars: Vec<char> = parsed.text.chars().collect();
        let layout = Layout::of(&chars);
        if layout.lines.is_empty() {
            return self.say(
                Refs::default(),
                Line::text(format!("{} has no text.", doc.path)),
            );
        }
        let page = self.page();
        let first = (page - 1) * PAGE_LINES + 1;
        let last = (page * PAGE_LINES).min(layout.lines.len());
        let note = match doc.state {
            DocState::ReadInPart => format!(
                " (read in part: {})",
                doc.problem
                    .as_deref()
                    .unwrap_or("not all of it could be read")
            ),
            DocState::Missing => " (its file is gone; this is the text as last read)".to_string(),
            DocState::Parsed | DocState::Unreadable => String::new(),
        };
        let header = Line::text(format!(
            "{}{note}, lines {first}–{last} of {}:",
            doc.path,
            layout.lines.len()
        ));
        // Each sentence follows its own quote handle, so a claim can cite exactly the sentence that
        // states it; search_project cuts the same segments, so a sentence has one key either way.
        let mut refs = Refs::default();
        let lines = layout
            .lines
            .iter()
            .map(|(_, segs)| {
                let mut line = Line::default();
                for (i, (s, e)) in segs
                    .iter()
                    .filter_map(|k| layout.segments.get(*k).copied())
                    .enumerate()
                {
                    let piece = chars.get(s..e).unwrap_or_default();
                    let quote: String = piece.iter().collect();
                    if i > 0 {
                        line = line.t(" ");
                    }
                    line = if is_marker(piece) {
                        line.t(quote)
                    } else {
                        line.r(refs.show(HandleKind::Evidence, &span_key(&doc.id, s, e)))
                            .t(format!(" {quote}"))
                    };
                }
                line
            })
            .collect();
        self.paged(refs, Some(header), lines)
    }

    /// The document at a path: in the asking project, or in a project it draws on, named as
    /// "Company project › sales/case-studies.md" or by its path alone when no own document has it.
    fn document_at(&self, asked: &str) -> Result<Option<Document>, cc_ingest::IngestError> {
        let qualified = |d: &cc_ingest::Drawn<'_>, doc: Document| Document {
            id: cc_ingest::qualify(d.id, &doc.id),
            path: format!("{} › {}", d.name, doc.path),
            ..doc
        };
        if let Some((name, path)) = asked.split_once(" › ")
            && let Some(d) = self.drawn.iter().find(|d| d.name == name.trim())
        {
            return Ok(cc_ingest::document_by_path(d.store, path)?.map(|doc| qualified(d, doc)));
        }
        if let Some(doc) = cc_ingest::document_by_path(self.store, asked)? {
            return Ok(Some(doc));
        }
        for d in self.drawn {
            if let Ok(Some(doc)) = cc_ingest::document_by_path(d.store, asked) {
                return Ok(Some(qualified(d, doc)));
            }
        }
        Ok(None)
    }

    fn search_project(&self) -> Out {
        let query = self.need_str("query")?;
        let hits = match self.prepared.hits {
            // Gathered already for these words (S440): nothing is embedded or searched again.
            Some(hits) => hits.to_vec(),
            None => {
                let vector = self.meaning.and_then(|embed| embed(query));
                cc_ingest::search_across(
                    self.store,
                    self.drawn,
                    query,
                    GATHER,
                    vector
                        .as_ref()
                        .map(|(model, v)| (model.as_str(), v.as_slice())),
                )
                .map_err(|e| self.fail(&e))?
                .0
            }
        };
        if hits.is_empty() {
            return self.say(
                Refs::default(),
                Line::text(format!(
                    "Nothing in the documents matches {query:?}; try other words, or resolve a name."
                )),
            );
        }
        let hits = match self.prepared.order {
            Some(order) => ordered(hits, order),
            None => hits,
        };
        let mut docs = self.docs()?;
        let lead = if hits.len() == GATHER {
            "At least "
        } else {
            ""
        };
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect();
        let mut refs = Refs::default();
        let mut lines = Vec::new();
        let mut seen = Vec::new();
        for h in &hits {
            let chunk: Vec<char> = h.chunk.text.chars().collect();
            let at = h.chunk.start + first_match(&chunk, &terms).unwrap_or(0);
            let doc = h.chunk.doc_id.as_str();
            let Some((start, end, quote)) = docs.text(doc).and_then(|t| {
                let (s, e) = t.layout.segment_at(at)?;
                let piece = t.chars.get(s..e)?;
                (!is_marker(piece)).then(|| (s, e, piece.iter().collect::<String>()))
            }) else {
                continue;
            };
            let key = span_key(doc, start, end);
            if seen.contains(&key) {
                continue;
            }
            lines.push(
                Line::default()
                    .r(refs.show(HandleKind::Evidence, &key))
                    .t(format!(" {}: \"{quote}\"", docs.place(doc, start, end))),
            );
            seen.push(key);
        }
        let header = Line::text(format!(
            "{lead}{} {query:?}, best first:",
            count(lines.len(), "passage matches", "passages match")
        ));
        self.paged(refs, Some(header), lines)
    }
}

/// The hits `order` names first, in its order, then the rest in their own.
pub fn ordered(hits: Vec<cc_ingest::ChunkHit>, order: &[String]) -> Vec<cc_ingest::ChunkHit> {
    let (mut first, rest): (Vec<_>, Vec<_>) =
        hits.into_iter().partition(|h| order.contains(&h.chunk.id));
    first.sort_by_key(|h| order.iter().position(|id| id == &h.chunk.id));
    first.extend(rest);
    first
}

/// `{n} "Name" (TYPE)`, and its date when it has one.
fn node_line(refs: &mut Refs, n: &Node) -> Line {
    let date = n
        .occurred_at
        .as_deref()
        .map(|d| format!(", {d}"))
        .unwrap_or_default();
    Line::default()
        .r(refs.node(&n.id))
        .t(format!(" {:?} ({}){date}", n.name, n.kind))
}

/// `{e} {a} "A" -TYPE-> {b} "B": reason [quotes]`, each end the node `names` gives for it: its own,
/// or the one that stands for it.
fn edge_line(refs: &mut Refs, names: &HashMap<NodeId, Node>, e: &Edge) -> Line {
    let name = |id: &NodeId| {
        names
            .get(id)
            .map(|n| format!(" {:?}", n.name))
            .unwrap_or_default()
    };
    let shown = |id: &NodeId| names.get(id).map_or(id, |n| &n.id).clone();
    Line::text("  ")
        .r(refs.edge(e))
        .t(" ")
        .r(refs.node(&shown(&e.from)))
        .t(format!("{} -{}-> ", name(&e.from), e.kind))
        .r(refs.node(&shown(&e.to)))
        .t(format!(
            "{}: {}{}",
            name(&e.to),
            flat(e.reason.shown(), WRAP),
            quotes(e)
        ))
}

/// `  {q} path, read_document page 2, chars 10–40: "quote"`.
fn quote_line(refs: &mut Refs, docs: &mut Docs<'_>, ev: &cc_graph::Evidence) -> Line {
    Line::text("  ")
        .r(refs.show(HandleKind::Evidence, &ev.id))
        .t(format!(
            " {}: \"{}\"",
            docs.place(&ev.doc_id, ev.start, ev.end),
            flat(&ev.snippet, QUOTE)
        ))
}

/// A page's staleness, after its header: `" (stale: why)"`, or nothing when it is current.
fn stale_words(stale: Option<&str>) -> String {
    stale
        .map(|why| format!(" (stale: {})", flat(why, WRAP)))
        .unwrap_or_default()
}

/// How an edge is grounded: derived, or how many quotes it rests on.
fn quotes(e: &Edge) -> String {
    if e.deterministic {
        " [derived]".to_string()
    } else {
        format!(" [{}]", count(e.evidence_ids.len(), "quote", "quotes"))
    }
}

fn stopped() -> Line {
    Line::text(format!(
        "Stopped at {GATHER}; there may be more: narrow it down."
    ))
}

#[cfg(test)]
mod tests;
