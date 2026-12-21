//! Graph extraction: prompts, output schemas and the type allowlist.
//!
//! A model reads a passage under [`extraction_schema`] and answers with things and links, each with a
//! quote. [`validate`] keeps only what holds: a type the ontology allows, a reason, and a quote found in
//! the passage's own text, whose place becomes the evidence span. Everything else is dropped and counted
//! with its reason; nothing is dropped silently.
//!
//! Specified on the Causal Companion wiki: Reading-a-Folder.md (Extraction), Causal-Graph.md.

mod budget;
pub mod build;
pub mod card;
pub mod categories;
pub mod causes;
mod clear;
pub mod focus;
pub use clear::MAP_TABLES;
mod folders;
pub mod found;
mod gate;
pub mod who;
pub use budget::{
    BUDGET_MIGRATIONS, DEFAULT_MONTHLY_TOKENS, Owed, Spent, Started, budget_reached, hold,
    monthly_budget, release, release_all_but, set_monthly_budget, spend, spent, waiting,
};
pub use folders::{
    FolderReport, FolderSentence, FolderSummary, folder_summaries, summarise_folders,
};
pub mod reader;
pub mod statements;
mod step;
mod summary;
pub mod topics;
pub use gate::{
    GATE_QUESTION, GatePassage, GateState, gate_models, gate_not_run, gate_state, keep_worth,
    label_passage, passage_item,
};
pub use summary::{
    Summarised, Summary, SummarySentence, summaries, summarise_document, summary_owed,
    summary_schema,
};

pub use step::{
    BY_CODE, Estimate, ExtractError, ExtractProgress, ExtractReport, LeftOut, MIGRATIONS,
    OVERLAP_CHARS, PART_CHARS, PartFailure, PartPlan, PartsRead, Passes, estimate, estimate_as,
    estimate_only, extract_all, extract_document, extract_document_as, extract_document_planned,
    forget_mapped_by_code, parts_owed, passes, prompt_version, read_again, read_otherwise,
    retract_changed, retract_left_out, retract_missing, set_passes, version_of,
};

use cc_catalogue::{Catalogued, Entry};
use cc_graph::{NewEdge, NewEvidence, NewNode, NodeId, Ontology, Reason, normalise};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The prompts, as files under `crates/extract/prompts/`.
pub mod prompts {
    use super::Passage;
    use cc_graph::Ontology;

    /// The system prompt for an extraction pass.
    pub const SYSTEM: &str = include_str!("../prompts/system.md");
    const USER: &str = include_str!("../prompts/user.md");

    /// The system prompt for this ontology: the base's, then each active module's guidance (S139).
    pub fn system(ontology: &Ontology) -> String {
        let mut s = SYSTEM.to_string();
        for g in ontology.guidance() {
            s.push_str("\n\n");
            s.push_str(g);
        }
        s
    }

    /// The user prompt for one passage, listing the types the ontology allows.
    pub fn user(passage: &Passage<'_>, ontology: &Ontology) -> String {
        USER.replace(
            "{{node_types}}",
            &ontology.node_types().collect::<Vec<_>>().join(", "),
        )
        .replace(
            "{{edge_types}}",
            &ontology.edge_types().collect::<Vec<_>>().join(", "),
        )
        .replace("{{text}}", passage.text)
    }

    /// The system prompt of the first of two passes (S046): the things a passage names, and no links.
    pub const THINGS: &str = include_str!("../prompts/things.md");
    const THINGS_USER: &str = include_str!("../prompts/things-user.md");
    /// The system prompt of the second of two passes: the links between the things the first kept.
    pub const LINKS: &str = include_str!("../prompts/links.md");
    const LINKS_USER: &str = include_str!("../prompts/links-user.md");

    fn with_guidance(base: &str, ontology: &Ontology) -> String {
        let mut s = base.to_string();
        for g in ontology.guidance() {
            s.push_str("\n\n");
            s.push_str(g);
        }
        s
    }

    /// The first pass's system prompt for this ontology: the base's, then each active module's guidance.
    pub fn things_system(ontology: &Ontology) -> String {
        with_guidance(THINGS, ontology)
    }

    /// The second pass's system prompt for this ontology, with each active module's guidance.
    pub fn links_system(ontology: &Ontology) -> String {
        with_guidance(LINKS, ontology)
    }

    /// The first pass's user prompt for one passage, listing the kinds of thing the ontology allows.
    pub fn things_user(passage: &Passage<'_>, ontology: &Ontology) -> String {
        THINGS_USER
            .replace(
                "{{node_types}}",
                &ontology.node_types().collect::<Vec<_>>().join(", "),
            )
            .replace("{{text}}", passage.text)
    }

    /// The second pass's user prompt for one passage: the kinds of link the ontology allows, and the
    /// things the first pass kept, each as its type and name, the only ends a link may have.
    pub fn links_user(
        passage: &Passage<'_>,
        ontology: &Ontology,
        things: &[(String, String)],
    ) -> String {
        let listed: Vec<String> = things
            .iter()
            .map(|(kind, name)| format!("- {kind}: {name}"))
            .collect();
        LINKS_USER
            .replace(
                "{{edge_types}}",
                &ontology.edge_types().collect::<Vec<_>>().join(", "),
            )
            .replace("{{things}}", &listed.join("\n"))
            .replace("{{text}}", passage.text)
    }
}

/// The passage a model read: a document's id, where the passage starts in the document's parsed text
/// (in characters), and its text. Evidence spans are placed in the document from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Passage<'a> {
    pub doc_id: &'a str,
    pub start: usize,
    pub text: &'a str,
}

/// How a step's asking ends where a request failed with `e` (S372), in words that follow "The step
/// ended early:": its decision model stopped answering, or no request to its host can be sent. None
/// where the step goes on.
pub(crate) fn asking_ends(e: &Entry) -> Option<String> {
    match e.problem {
        cc_catalogue::DECISION_AWAY => Some(
            "the decision model stopped answering, and nothing is handed to the chat model in its place"
                .into(),
        ),
        cc_catalogue::QUEUE_JAMMED => Some(
            "no request could be sent to the decision model, every place on its host's queue held by a request the app had stopped finishing"
                .into(),
        ),
        _ => None,
    }
}

/// The JSON schema an extraction answer is held to (sent as the model call's `format`).
pub fn extraction_schema() -> Value {
    schema(json!({ "type": "string" }), json!({ "type": "string" }))
}

/// The schema with the ontology's types as closed lists, so a small model cannot name another type.
pub fn extraction_schema_for(ontology: &Ontology) -> Value {
    schema(
        json!({ "type": "string", "enum": ontology.node_types().collect::<Vec<_>>() }),
        json!({ "type": "string", "enum": ontology.edge_types().collect::<Vec<_>>() }),
    )
}

/// The first pass's schema of two (S046): the things alone, of the ontology's kinds.
pub fn things_schema_for(ontology: &Ontology) -> Value {
    json!({
        "type": "object",
        "properties": {
            "entities": entities(json!({ "type": "string", "enum": ontology.node_types().collect::<Vec<_>>() }))
        },
        "required": ["entities"]
    })
}

/// The second pass's schema of two (S046): the links alone, of the ontology's kinds.
pub fn links_schema_for(ontology: &Ontology) -> Value {
    json!({
        "type": "object",
        "properties": {
            "relations": relations(json!({ "type": "string", "enum": ontology.edge_types().collect::<Vec<_>>() }))
        },
        "required": ["relations"]
    })
}

fn schema(node_type: Value, edge_type: Value) -> Value {
    json!({
        "type": "object",
        "properties": {
            "entities": entities(node_type),
            "relations": relations(edge_type)
        },
        "required": ["entities", "relations"]
    })
}

/// The list of things an answer holds, each of `node_type`.
fn entities(node_type: Value) -> Value {
    json!({
        "type": "array",
        "items": {
            "type": "object",
            "properties": {
                "type": node_type,
                "name": { "type": "string" },
                "occurred_at": { "type": "string" },
                "aliases": { "type": "array", "items": { "type": "string" } },
                "quote": { "type": "string" }
            },
            "required": ["type", "name", "quote"]
        }
    })
}

/// The list of links an answer holds, each of `edge_type`.
fn relations(edge_type: Value) -> Value {
    json!({
        "type": "array",
        "items": {
            "type": "object",
            "properties": {
                "from": { "type": "string" },
                "type": edge_type,
                "to": { "type": "string" },
                "reason": { "type": "string" },
                "quote": { "type": "string" }
            },
            "required": ["from", "type", "to", "reason", "quote"]
        }
    })
}

/// Why an item was dropped. Each is counted on the document's extraction page.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum DropReason {
    /// The answer, or this item, was not in the schema's shape.
    NotTheSchema,
    /// A type outside the project's ontology.
    TypeNotAllowed(String),
    EmptyName,
    /// A link with no reason.
    EmptyReason,
    /// The quote is not in the passage's text.
    QuoteNotFound,
    /// A link whose end names no thing recorded from this passage.
    DanglingEnd(String),
    SelfLoop,
    Duplicate,
    /// The graph refused it, with its words.
    RefusedByGraph(String),
    /// Another name for a thing that is not in the passage's text (the thing itself is kept).
    AliasNotFound,
    /// A cause, where System One finds them from what the document states (S426): the chat model
    /// plays no part in it.
    CauseFoundApart,
}

impl DropReason {
    /// A stable key for counting drops by kind.
    pub fn key(&self) -> &'static str {
        match self {
            DropReason::NotTheSchema => "not-the-schema",
            DropReason::TypeNotAllowed(_) => "type-not-allowed",
            DropReason::EmptyName => "empty-name",
            DropReason::EmptyReason => "empty-reason",
            DropReason::QuoteNotFound => "quote-not-found",
            DropReason::DanglingEnd(_) => "dangling-end",
            DropReason::SelfLoop => "self-loop",
            DropReason::Duplicate => "duplicate",
            DropReason::RefusedByGraph(_) => "refused-by-graph",
            DropReason::AliasNotFound => "alias-not-found",
            DropReason::CauseFoundApart => "cause-found-apart",
        }
    }

    /// What one dropped item was, in plain words for the person: a noun phrase that reads after a
    /// count ("3 left out: a quote not found in the document").
    pub fn words(&self) -> &'static str {
        match self {
            DropReason::NotTheSchema => "an item not in the shape asked for",
            DropReason::TypeNotAllowed(_) => "an item of a type this project does not use",
            DropReason::EmptyName => "a thing without a name",
            DropReason::EmptyReason => "a link with no reason given",
            DropReason::QuoteNotFound => "a quote not found in the document",
            DropReason::DanglingEnd(_) => "a link to something the passage never named",
            DropReason::SelfLoop => "a link from something to itself",
            DropReason::Duplicate => "the same item given twice",
            DropReason::RefusedByGraph(_) => "an item the map refused",
            DropReason::AliasNotFound => "another name not found in the document",
            DropReason::CauseFoundApart => "a cause, which the decision model finds instead",
        }
    }

    /// One of each reason, for looking words up by key.
    fn every() -> [DropReason; 11] {
        [
            DropReason::NotTheSchema,
            DropReason::TypeNotAllowed(String::new()),
            DropReason::EmptyName,
            DropReason::EmptyReason,
            DropReason::QuoteNotFound,
            DropReason::DanglingEnd(String::new()),
            DropReason::SelfLoop,
            DropReason::Duplicate,
            DropReason::RefusedByGraph(String::new()),
            DropReason::AliasNotFound,
            DropReason::CauseFoundApart,
        ]
    }
}

/// The person's words for a drop counted under `key` ([`DropReason::key`]); reports count drops by
/// key, so this is how they are shown.
pub fn drop_words(key: &str) -> &'static str {
    DropReason::every()
        .iter()
        .find(|r| r.key() == key)
        .map_or("an item left out for another reason", DropReason::words)
}

impl Catalogued for DropReason {
    fn entry(&self) -> Entry {
        let next = "It was left out of the map and counted on the document's extraction page.";
        let (problem, message) = match self {
            DropReason::NotTheSchema => (
                "extract/not-the-schema",
                "The model's answer was not in the shape asked for.".to_string(),
            ),
            DropReason::TypeNotAllowed(t) => (
                "extract/type-not-allowed",
                format!("The model named a type, {t}, that this project does not use."),
            ),
            DropReason::EmptyName => (
                "extract/empty-name",
                "The model named something without a name.".to_string(),
            ),
            DropReason::EmptyReason => (
                "extract/empty-reason",
                "The model gave a link with no reason.".to_string(),
            ),
            DropReason::QuoteNotFound => (
                "extract/quote-not-found",
                "The model quoted words that are not in the document.".to_string(),
            ),
            DropReason::DanglingEnd(name) => (
                "extract/dangling-end",
                format!("The model linked to {name}, which it did not record from this passage."),
            ),
            DropReason::SelfLoop => (
                "extract/self-loop",
                "The model linked something to itself.".to_string(),
            ),
            DropReason::Duplicate => (
                "extract/duplicate",
                "The model gave the same thing twice.".to_string(),
            ),
            DropReason::RefusedByGraph(why) => ("extract/refused-by-graph", why.clone()),
            DropReason::AliasNotFound => (
                "extract/alias-not-found",
                "The model gave another name for something that is not in the document."
                    .to_string(),
            ),
            DropReason::CauseFoundApart => (
                "extract/cause-found-apart",
                "The chat model gave a cause, which the decision model finds instead.".to_string(),
            ),
        };
        Entry::new(problem, message, next)
    }
}

/// One dropped item: what it was, in brief, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drop {
    pub item: String,
    pub reason: DropReason,
}

/// Drops counted by kind, in a stable order.
pub fn count_drops(drops: &[Drop]) -> BTreeMap<&'static str, usize> {
    let mut out = BTreeMap::new();
    for d in drops {
        *out.entry(d.reason.key()).or_insert(0) += 1;
    }
    out
}

/// How [`find_quote`] matches, in the versions of extraction and summaries: a better matcher does both
/// again, keeping what it would now find.
pub const MATCHER: &str = "markdown marks folded; hyphens and dashes folded";

/// Finds a quote in the text: exactly, or else ignoring differences of spacing, case and curly quotes.
/// Returns the span in characters and the text's own words there.
pub fn find_quote(text: &str, quote: &str) -> Option<(usize, usize, String)> {
    let quote = quote.trim();
    // A quote with no word in it rests on nothing.
    if !quote.chars().any(char::is_alphanumeric) {
        return None;
    }
    if let Some(b) = text.find(quote) {
        let start = text[..b].chars().count();
        return Some((start, start + quote.chars().count(), quote.to_string()));
    }
    // Tolerant: fold both, keeping each folded character's place in the original.
    let (folded, places) = fold(text);
    let (q, _) = fold(quote);
    let q: String = q.into_iter().collect();
    let hay: String = folded.iter().collect();
    let byte = hay.find(q.trim())?;
    let first = hay[..byte].chars().count();
    let n = q.trim().chars().count();
    let (start_b, _) = places[first];
    let (last_b, last_len) = places[first + n - 1];
    let snippet = &text[start_b..last_b + last_len];
    let start = text[..start_b].chars().count();
    Some((start, start + snippet.chars().count(), snippet.to_string()))
}

/// Folds text for matching: whitespace runs become one space, curly quotes straight, letters lower case,
/// and Markdown's emphasis and code marks (`*`, `_`, backticks) left out. A hyphen or dash after a letter is
/// left out with the spaces beside it (S150), so a word broken at a line's end ("manage-⏎ment") meets the
/// word whole, "customer-⏎controlled" meets "customer-controlled", and "bubbles —re-keying" meets
/// "bubbles — re-keying"; a soft hyphen is always left out. A dash not after a letter, such as a minus
/// before a figure, is kept.
/// Each folded character keeps the byte place and length of the original character it came from.
fn fold(text: &str) -> (Vec<char>, Vec<(usize, usize)>) {
    let mut out: Vec<char> = Vec::new();
    let mut places = Vec::new();
    let mut in_space = false;
    // After a dash that was left out, the spaces that follow it are too.
    let mut after_dash = false;
    for (b, c) in text.char_indices() {
        if c == '\u{00AD}' {
            continue;
        }
        if matches!(
            c,
            '-' | '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}'
        ) {
            let before = out.iter().rev().find(|x| **x != ' ');
            if before.is_some_and(|x| x.is_alphabetic()) {
                while out.last() == Some(&' ') {
                    out.pop();
                    places.pop();
                }
                in_space = false;
                after_dash = true;
                continue;
            }
        }
        if c.is_whitespace() {
            if after_dash {
                continue;
            }
            if !in_space {
                out.push(' ');
                places.push((b, c.len_utf8()));
            }
            in_space = true;
            continue;
        }
        after_dash = false;
        // Markdown's emphasis and code marks are not words: a quote of the words alone matches.
        if matches!(c, '*' | '_' | '`') {
            continue;
        }
        in_space = false;
        let len = c.len_utf8();
        let c = match c {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201C}' | '\u{201D}' => '"',
            '\u{2013}' | '\u{2014}' => '-',
            other => other,
        };
        for l in c.to_lowercase() {
            out.push(l);
            places.push((b, len));
        }
    }
    (out, places)
}

fn text_field<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

fn brief(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 120 {
        format!("{}…", s.chars().take(120).collect::<String>())
    } else {
        s
    }
}

/// Checks a model's extraction answer against the passage and the ontology. Keeps what holds, with each
/// quote's place as its evidence span, and drops the rest with a reason.
pub fn validate(
    raw: &str,
    passage: &Passage<'_>,
    ontology: &Ontology,
) -> (Vec<NewNode>, Vec<NewEdge>, Vec<Drop>) {
    let mut nodes: Vec<NewNode> = Vec::new();
    let mut edges: Vec<NewEdge> = Vec::new();
    let mut drops = Vec::new();
    let answer: Value = match serde_json::from_str(raw) {
        Ok(v @ Value::Object(_)) => v,
        _ => {
            drops.push(Drop {
                item: "the whole answer".into(),
                reason: DropReason::NotTheSchema,
            });
            return (nodes, edges, drops);
        }
    };
    let list = |key: &str| answer.get(key).and_then(Value::as_array).cloned();
    let (Some(entities), Some(relations)) = (list("entities"), list("relations")) else {
        drops.push(Drop {
            item: "the whole answer".into(),
            reason: DropReason::NotTheSchema,
        });
        return (nodes, edges, drops);
    };
    let evidence = |quote: &str| {
        find_quote(passage.text, quote).map(|(s, e, snippet)| NewEvidence {
            doc_id: passage.doc_id.to_string(),
            start: passage.start + s,
            end: passage.start + e,
            snippet,
        })
    };

    // Things first; links may name only things kept from this passage.
    let mut by_name: BTreeMap<String, NodeId> = BTreeMap::new();
    let mut seen: BTreeSet<NodeId> = BTreeSet::new();
    for item in &entities {
        let drop = |reason| Drop {
            item: brief(item),
            reason,
        };
        let (Some(kind), Some(name), Some(quote)) = (
            text_field(item, "type"),
            text_field(item, "name"),
            text_field(item, "quote"),
        ) else {
            drops.push(drop(DropReason::NotTheSchema));
            continue;
        };
        if !ontology.allows_node(kind) {
            drops.push(drop(DropReason::TypeNotAllowed(kind.to_string())));
            continue;
        }
        if normalise(name).is_empty() {
            drops.push(drop(DropReason::EmptyName));
            continue;
        }
        let Some(ev) = evidence(quote) else {
            drops.push(drop(DropReason::QuoteNotFound));
            continue;
        };
        let mut node = NewNode::new(kind, name.trim()).with_evidence(ev);
        if let Some(when) = text_field(item, "occurred_at").filter(|w| !w.trim().is_empty()) {
            node = node.occurred_at(when.trim());
        }
        for alias in item
            .get("aliases")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|a| !a.trim().is_empty() && normalise(a) != normalise(name))
        {
            match find_quote(passage.text, alias) {
                Some((_, _, words)) => node = node.with_alias(words),
                None => drops.push(Drop {
                    item: format!("{name}: \"{alias}\""),
                    reason: DropReason::AliasNotFound,
                }),
            }
        }
        let id = node.id();
        if !seen.insert(id.clone()) {
            drops.push(drop(DropReason::Duplicate));
            continue;
        }
        by_name.entry(normalise(name)).or_insert(id);
        nodes.push(node);
    }

    let mut seen_edges: BTreeSet<(NodeId, String, NodeId)> = BTreeSet::new();
    for item in &relations {
        let drop = |reason| Drop {
            item: brief(item),
            reason,
        };
        let (Some(from), Some(kind), Some(to), Some(reason), Some(quote)) = (
            text_field(item, "from"),
            text_field(item, "type"),
            text_field(item, "to"),
            text_field(item, "reason"),
            text_field(item, "quote"),
        ) else {
            drops.push(drop(DropReason::NotTheSchema));
            continue;
        };
        if !ontology.allows_edge(kind) {
            drops.push(drop(DropReason::TypeNotAllowed(kind.to_string())));
            continue;
        }
        let Ok(reason) = Reason::new(reason.trim()) else {
            drops.push(drop(DropReason::EmptyReason));
            continue;
        };
        let ends = [from, to].map(|n| by_name.get(&normalise(n)).cloned());
        let [Some(from_id), Some(to_id)] = ends else {
            let missing = if ends[0].is_none() { from } else { to };
            drops.push(drop(DropReason::DanglingEnd(missing.to_string())));
            continue;
        };
        if from_id == to_id {
            drops.push(drop(DropReason::SelfLoop));
            continue;
        }
        let Some(ev) = evidence(quote) else {
            drops.push(drop(DropReason::QuoteNotFound));
            continue;
        };
        if !seen_edges.insert((from_id.clone(), kind.to_string(), to_id.clone())) {
            drops.push(drop(DropReason::Duplicate));
            continue;
        }
        edges.push(NewEdge {
            from: from_id,
            kind: kind.to_string(),
            to: to_id,
            reason,
            deterministic: false,
            evidence: vec![ev],
        });
    }
    (nodes, edges, drops)
}

#[cfg(test)]
mod tests;
