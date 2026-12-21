//! The extraction step: a document's parts through the model, [`validate`], and into the graph.
//!
//! Model-agnostic: the caller passes the model call as an async closure `(system, user, schema)`, and its
//! client retries a malformed reply once (cc-models does). A part that still fails is counted as failed,
//! in plain words, and tried again next time; a part already extracted under the same prompt and schema
//! is skipped.
//!
//! A project is read in one combined pass unless it is switched to two ([`Passes`], S046): then each part
//! is asked for its things, and asked again for the links between the things kept, each pass held to its
//! own schema, over parts of [`PART_CHARS`] characters that share [`OVERLAP_CHARS`].

use crate::{
    DropReason, Passage, extraction_schema_for, links_schema_for, prompts, things_schema_for,
    validate,
};
use cc_catalogue::{Catalogued, Entry};
use cc_graph::{Added, Graph, GraphError, Ontology};
use cc_ingest::{Chunk, IngestError};
use cc_store::{Migrations, ProjectStore, StoreError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The extraction step's own migrations. Append a step; never edit one.
pub const MIGRATIONS: Migrations = (
    "extract",
    &[
        "CREATE TABLE extract_part (
            doc_id TEXT NOT NULL,
            start_char INTEGER NOT NULL,
            end_char INTEGER NOT NULL,
            text_hash TEXT NOT NULL,
            version TEXT NOT NULL,
            outcome TEXT NOT NULL CHECK (outcome IN ('done', 'failed')),
            nodes INTEGER NOT NULL DEFAULT 0,
            edges INTEGER NOT NULL DEFAULT 0,
            drops TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(drops)),
            problem TEXT,
            extracted_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (doc_id, text_hash, version)
        );",
        // Each document's summary (S125): its sentences with the passages they rest on, kept for the
        // text and prompt it was written from, so an unchanged document is never summarised again.
        "CREATE TABLE doc_summary (
            doc_id TEXT PRIMARY KEY,
            text_hash TEXT NOT NULL,
            version TEXT NOT NULL,
            sentences TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(sentences)),
            dropped INTEGER NOT NULL DEFAULT 0,
            problem TEXT,
            written_at TEXT NOT NULL DEFAULT (datetime('now'))
        );",
        // Each chunk's System One answer to "anything here worth the graph?" (S127), by model: the
        // probability of yes, kept so the gate's line can be calibrated on labels (S021).
        "CREATE TABLE chunk_gate (
            chunk_n INTEGER NOT NULL,
            model TEXT NOT NULL,
            yes REAL NOT NULL CHECK (yes >= 0 AND yes <= 1),
            PRIMARY KEY (chunk_n, model)
        );",
        // Each folder's summary (S128), written from its documents' and subfolders' summaries; the
        // whole project is the folder "". Kept for the input it was written from.
        "CREATE TABLE folder_summary (
            folder TEXT PRIMARY KEY,
            input_hash TEXT NOT NULL,
            version TEXT NOT NULL,
            sentences TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(sentences)),
            dropped INTEGER NOT NULL DEFAULT 0,
            problem TEXT,
            written_at TEXT NOT NULL DEFAULT (datetime('now'))
        );",
        // The person's labels on the gate's passages (S021), by a hash of the passage's text, so a
        // label holds while its text does: kept, or fine to set aside. The gate's line is drawn from
        // them; it has no fixed line.
        "CREATE TABLE chunk_label (
            item TEXT PRIMARY KEY,
            kept INTEGER NOT NULL CHECK (kept IN (0, 1)),
            labelled_at TEXT NOT NULL DEFAULT (datetime('now'))
        );",
        // How the project's documents are read (S046): no row is one combined pass, the default.
        "CREATE TABLE extract_passes (
            only_row INTEGER PRIMARY KEY CHECK (only_row = 1),
            passes TEXT NOT NULL CHECK (passes IN ('one', 'two'))
        );",
        // What a label names for the text a gate answer was given on (S127): an answer kept under a
        // number another text now has is no answer to it. None, from before it was kept, is asked
        // again.
        "ALTER TABLE chunk_gate ADD COLUMN item TEXT;",
        // The passages the labelled gate set aside (S127). Nothing writes it since the gate was
        // removed (S381); each map empties it, so an older project's are read again.
        "CREATE TABLE gate_set_aside (
            chunk_id TEXT PRIMARY KEY,
            item TEXT NOT NULL,
            model TEXT NOT NULL,
            yes INTEGER NOT NULL CHECK (yes >= 0 AND yes <= 1000),
            line INTEGER NOT NULL CHECK (line >= 0 AND line <= 1000)
        );",
        // The text each document a folder's summary rests on had when it was written (S316), as a
        // JSON object of document id to text hash: the summary is kept only while each still has it.
        // None, from before it was kept, is dropped once a document it rests on fails to be summarised.
        "ALTER TABLE folder_summary ADD COLUMN rests_on TEXT;",
    ],
);

/// The most characters a part holds. Parts are runs of whole chunks; each part after the first starts
/// with the previous part's last chunk, so a sentence across the seam is read whole (the wiki's 800
/// characters of overlap, rounded to a chunk).
pub const PART_CHARS: usize = 12_000;

/// About how many characters neighbouring parts share when a project is read in two passes (S046), so
/// what straddles a cut is whole in one of them: the next part starts at the paragraph, else the
/// sentence, else the word that begins nearest this far before the cut.
pub const OVERLAP_CHARS: usize = 800;

/// How a project's documents are read into the graph (S046). One combined pass is the default; two is a
/// switch kept with the project, compared with it by `harness eval`. Each has its own version
/// ([`version_of`]), so a project switched from one to the other is read again by its next map.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Passes {
    /// Things and links in one answer, over runs of whole chunks, each part after the first starting
    /// with the last chunk of the one before.
    #[default]
    One,
    /// The things first, then the links between the things kept, each pass held to its own schema, over
    /// parts of [`PART_CHARS`] characters sharing [`OVERLAP_CHARS`].
    Two,
}

impl Passes {
    /// The word the setting is kept and written by: `one` or `two`.
    pub fn key(self) -> &'static str {
        match self {
            Passes::One => "one",
            Passes::Two => "two",
        }
    }

    /// The setting `key` names, if it names one.
    pub fn from_key(key: &str) -> Option<Passes> {
        [Passes::One, Passes::Two]
            .into_iter()
            .find(|p| p.key() == key)
    }

    /// The other way of reading.
    pub fn other(self) -> Passes {
        match self {
            Passes::One => Passes::Two,
            Passes::Two => Passes::One,
        }
    }
}

/// How this project's documents are read: one combined pass unless it was switched to two.
pub fn passes(store: &ProjectStore) -> Result<Passes, ExtractError> {
    store.migrate(MIGRATIONS)?;
    let rows = store.db().rows("SELECT passes FROM extract_passes", &[])?;
    Ok(match rows.first() {
        Some(r) => Passes::from_key(r.text(0)?).unwrap_or_default(),
        None => Passes::One,
    })
}

/// Switches how this project's documents are read. Nothing is read here: the next map reads every part
/// again under the other version, and takes back what the earlier reading alone wrote.
pub fn set_passes(store: &ProjectStore, passes: Passes) -> Result<(), ExtractError> {
    store.migrate(MIGRATIONS)?;
    store.db().exec(
        "INSERT INTO extract_passes (only_row, passes) VALUES (1, ?)
         ON CONFLICT (only_row) DO UPDATE SET passes = excluded.passes",
        &[passes.key().into()],
    )?;
    Ok(())
}

/// The documents whose reading in the graph is not the one the project is set to (S046): those with a
/// part read the other way and not yet read again as set. A project switched and not yet mapped again
/// has them, and so has one `harness eval` read the other way for an arm and could not read back; its
/// next map reads them as set.
pub fn read_otherwise(store: &ProjectStore, ontology: &Ontology) -> Result<usize, ExtractError> {
    let other = version_of(ontology, passes(store)?.other());
    let mut n = 0;
    for doc in cc_ingest::documents(store)? {
        if !store
            .db()
            .rows(
                "SELECT 1 FROM extract_part WHERE doc_id = ? AND version = ? AND outcome = 'done' LIMIT 1",
                &[doc.id.as_str().into(), other.as_str().into()],
            )?
            .is_empty()
        {
            n += 1;
        }
    }
    Ok(n)
}

/// A part longer than this that answers empty is asked again in halves (S046, an `assumption`): on the
/// sales folder 12 of 75 parts once answered empty, among them whole pages of up to 12,000 characters,
/// while a short part with nothing to record is common.
pub const SPLIT_EMPTY_ABOVE: usize = 4_000;

/// The catalogue's problem for a model answer cut at its reply cap (S140).
const REPLY_CUT: &str = "models/reply-cut";

/// Why extraction could not run. A part the model fails on is not an error: it is counted in the report.
#[derive(Debug, thiserror::Error)]
pub enum ExtractError {
    #[error("no document with id {0}")]
    NoSuchDocument(String),
    #[error(transparent)]
    Ingest(#[from] IngestError),
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl Catalogued for ExtractError {
    fn entry(&self) -> Entry {
        match self {
            ExtractError::NoSuchDocument(id) => Entry::new(
                "extract/no-such-document",
                format!("The document {id} is not in this project, so it could not be mapped."),
                "Map the folder again, then try once more.",
            ),
            ExtractError::Ingest(e) => e.entry(),
            ExtractError::Graph(e) => e.entry(),
            ExtractError::Store(e) => e.entry(),
        }
    }
}

/// A part the model could not extract, with the words the person sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartFailure {
    pub doc_id: String,
    pub start: usize,
    pub end: usize,
    pub why: String,
}

/// What one extraction did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtractReport {
    /// Parts sent to the model and stored.
    pub parts_done: usize,
    /// Parts already extracted under this prompt and schema, skipped.
    pub parts_skipped: usize,
    pub nodes_added: i64,
    pub edges_added: i64,
    /// Edges already in the graph that gained evidence.
    pub merged: usize,
    /// Dropped items, counted by reason ([`DropReason::key`]).
    pub drops: BTreeMap<&'static str, usize>,
    /// Parts that failed; each is tried again next time.
    pub failures: Vec<PartFailure>,
    /// `SAME_AS` links the identity pass made afterwards.
    pub identities_linked: usize,
    /// Names that may mean several people, listed for the person to decide.
    pub identities_unsure: usize,
    /// Parts of more than one chunk that answered empty and were asked again in halves (S046).
    pub parts_split: usize,
    /// Of those, parts still empty in both halves: recorded as done, and counted so it is said.
    pub parts_empty: usize,
    /// Parts of more than one chunk whose answer outgrew its reply cap, asked again in halves (S046):
    /// on the sales folder a rate card and an architecture page wrote past 8,192 tokens, twice.
    pub parts_cut: usize,
    /// What earlier readings wrote that the current ones replaced, taken back (S137).
    pub retracted: cc_graph::Retracted,
    /// What documents left out of the evidence held up, taken out of the graph (S174).
    pub left_out: LeftOut,
    /// The chunks of the documents read.
    pub passages: usize,
    /// A reading recorded before was forgotten, as the document is read otherwise now: its text
    /// changed.
    pub reading_changed: bool,
    /// Parts the reader's queue left for a later reading (S363): not asked, and kept as deferred
    /// work. A document with one keeps what its earlier readings wrote until every part is read.
    pub parts_deferred: usize,
    /// Parts code and System One mapped, with nothing left over for the chat model to read (S406).
    pub parts_by_code: usize,
    /// Parts that wait for the decision model to look at a passage of theirs (S406): owed still.
    pub parts_waiting: usize,
}

impl ExtractReport {
    fn absorb(&mut self, other: ExtractReport) {
        self.parts_done += other.parts_done;
        self.parts_skipped += other.parts_skipped;
        self.nodes_added += other.nodes_added;
        self.edges_added += other.edges_added;
        self.merged += other.merged;
        for (k, v) in other.drops {
            *self.drops.entry(k).or_insert(0) += v;
        }
        self.failures.extend(other.failures);
        self.parts_split += other.parts_split;
        self.parts_empty += other.parts_empty;
        self.parts_cut += other.parts_cut;
        self.retracted.absorb(other.retracted);
        self.passages += other.passages;
        self.reading_changed |= other.reading_changed;
        self.parts_deferred += other.parts_deferred;
        self.parts_by_code += other.parts_by_code;
        self.parts_waiting += other.parts_waiting;
        self.identities_linked += other.identities_linked;
        self.identities_unsure = other.identities_unsure;
    }
}

/// Where extraction is, after each part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractProgress<'a> {
    pub doc_id: &'a str,
    pub done: usize,
    pub total: usize,
}

/// What extracting the rest of the project would take, for "estimate, then extract".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Estimate {
    /// Documents with at least one part not yet extracted.
    pub documents: usize,
    /// Their chunks.
    pub chunks: usize,
    /// Model calls: one per part not yet extracted, two when the project is read in two passes (a retry
    /// may add one).
    pub calls: usize,
    /// Characters the model will read.
    pub characters: usize,
    /// About how many tokens it will read, prompts included (characters / 4).
    pub input_tokens: usize,
}

/// The prompt and schema version: a hash of the prompt files and the schema, so editing either
/// re-extracts what was extracted before.
pub fn prompt_version(ontology: &Ontology) -> String {
    let mut h = Sha256::new();
    h.update(prompts::system(ontology).as_bytes());
    // How quotes are matched: a better matcher extracts again what it would now keep (S046).
    h.update(crate::MATCHER.as_bytes());
    h.update(
        prompts::user(
            &Passage {
                doc_id: "",
                start: 0,
                text: "",
            },
            ontology,
        )
        .as_bytes(),
    );
    h.update(extraction_schema_for(ontology).to_string().as_bytes());
    hex::encode(h.finalize())[..12].to_string()
}

/// The version a part is recorded under when the project is read in `passes` (S046): [`prompt_version`]
/// for one pass, as before the switch was built; for two, a hash of both passes' prompts and schemas and
/// of how the parts are cut. The two never agree, so switching a project reads it again.
pub fn version_of(ontology: &Ontology, passes: Passes) -> String {
    if passes == Passes::One {
        return prompt_version(ontology);
    }
    let nothing = Passage {
        doc_id: "",
        start: 0,
        text: "",
    };
    let mut h = Sha256::new();
    h.update(format!("two passes; parts of {PART_CHARS} sharing {OVERLAP_CHARS}").as_bytes());
    h.update(crate::MATCHER.as_bytes());
    h.update(prompts::things_system(ontology).as_bytes());
    h.update(prompts::things_user(&nothing, ontology).as_bytes());
    h.update(things_schema_for(ontology).to_string().as_bytes());
    h.update(prompts::links_system(ontology).as_bytes());
    h.update(prompts::links_user(&nothing, ontology, &[]).as_bytes());
    h.update(links_schema_for(ontology).to_string().as_bytes());
    hex::encode(h.finalize())[..12].to_string()
}

/// One part of a document: its place in the parsed text and its verbatim text.
pub(crate) struct Part {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) text: String,
    pub(crate) chunks: usize,
}

/// Which of a document's parts a reading takes now, and in what order (S363): the reader's queue
/// plans it. Empty, every part is read, as a reading without a plan reads them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartPlan {
    /// The parts to read, the first to ask first, each by its range in the document's text. A part
    /// not named is read after those that are.
    pub order: Vec<(usize, usize)>,
    /// The parts left for a later reading.
    pub not_now: std::collections::BTreeSet<(usize, usize)>,
    /// With the map inverted (S406): the passages, by their range in the document's text, the chat
    /// model is left to read because code and System One found too little in them. With a set, a
    /// part holding none of them is mapped by code and System One: it is not asked, and is recorded
    /// as done by code. With none, every part the plan takes is read, as before.
    pub left_over: Option<std::collections::BTreeSet<(usize, usize)>>,
    /// With the map inverted: the passages code and System One have not yet looked at, by range. A
    /// part holding one, and none left over, waits for the decision model: it is neither read nor
    /// recorded, so it stays owed.
    pub waiting: std::collections::BTreeSet<(usize, usize)>,
    /// Whether System One finds this document's causes (S426): a cause in the chat model's reply is
    /// then left out, and counted.
    pub causes_apart: bool,
}

/// What a part mapped by code and System One is recorded with (S406): done, and asked of no model
/// here. A part recorded so is read after all once a passage of it is left over.
pub const BY_CODE: &str = "mapped by code and the decision model";

fn parts(chars: &[char], chunks: &[Chunk]) -> Vec<Part> {
    let slice = |s: usize, e: usize| {
        chars[s.min(chars.len())..e.min(chars.len())]
            .iter()
            .collect()
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < chunks.len() {
        let first = i;
        let mut last = i;
        while last + 1 < chunks.len() && chunks[last + 1].end - chunks[first].start <= PART_CHARS {
            last += 1;
        }
        let (start, end) = (chunks[first].start, chunks[last].end);
        out.push(Part {
            start,
            end,
            text: slice(start, end),
            chunks: last - first + 1,
        });
        if last + 1 >= chunks.len() {
            break;
        }
        // Overlap: the next part starts with this part's last chunk, unless that would not move on.
        i = if last > first { last } else { last + 1 };
    }
    out
}

/// A document's parts as its project is read: runs of whole chunks for one pass, as before the switch
/// was built, and parts by characters for two.
fn parts_of(chars: &[char], chunks: &[Chunk], passes: Passes) -> Vec<Part> {
    match passes {
        Passes::One => parts(chars, chunks),
        Passes::Two => parts_by_chars(chars, chunks),
    }
}

/// A document as it is read now: its parts, and the chunks they are made of.
pub(crate) struct Reading {
    pub(crate) parts: Vec<Part>,
    pub(crate) passing: Vec<Chunk>,
}

/// How a document is read: whole, every chunk in its parts. The labelled gate that once set chunks
/// aside is removed (S381).
pub(crate) fn reading(text: &str, chunks: Vec<Chunk>, passes: Passes) -> Reading {
    let chars: Vec<char> = text.chars().collect();
    Reading {
        parts: parts_of(&chars, &chunks, passes),
        passing: chunks,
    }
}

/// The chunks a stretch of the text takes in, whole or in part.
fn chunks_in(chunks: &[Chunk], start: usize, end: usize) -> usize {
    chunks
        .iter()
        .filter(|c| c.start < end && c.end > start)
        .count()
}

/// A document's parts when its project is read in two passes (S046): each of at most [`PART_CHARS`]
/// characters, ending where a chunk ends, so never inside a sentence; each after the first starting
/// about [`OVERLAP_CHARS`] before the one before it ended ([`overlap_start`]).
fn parts_by_chars(chars: &[char], chunks: &[Chunk]) -> Vec<Part> {
    let (Some(first), Some(last)) = (chunks.first(), chunks.last()) else {
        return Vec::new();
    };
    let whole = last.end.min(chars.len());
    let piece = |start: usize, end: usize| Part {
        start,
        end,
        text: chars[start.min(whole)..end.min(whole)].iter().collect(),
        chunks: chunks_in(chunks, start, end),
    };
    let mut out = Vec::new();
    let mut start = first.start.min(whole);
    // Where the part before ended: each part ends further on, whatever the text looks like.
    let mut before = start;
    loop {
        if whole - start <= PART_CHARS {
            out.push(piece(start, whole));
            break;
        }
        let end = chunks
            .iter()
            .map(|c| c.end)
            .filter(|e| *e > before && *e <= start + PART_CHARS)
            .max()
            .unwrap_or(start + PART_CHARS);
        out.push(piece(start, end));
        before = end;
        start = overlap_start(chars, end, start + 1);
    }
    out
}

/// Where the part after one ending at `cut` starts, so the two share about [`OVERLAP_CHARS`]: at the
/// paragraph that begins nearest that far back, else the sentence, else the word, looking from half as
/// far again to half as far; else exactly that far back. Never before `floor`.
fn overlap_start(chars: &[char], cut: usize, floor: usize) -> usize {
    let target = cut.saturating_sub(OVERLAP_CHARS).max(floor).min(cut);
    let lo = cut.saturating_sub(OVERLAP_CHARS * 3 / 2).max(floor);
    let hi = cut.saturating_sub(OVERLAP_CHARS / 2);
    let word = |i: usize| {
        i > 0 && i < chars.len() && !chars[i].is_whitespace() && chars[i - 1].is_whitespace()
    };
    // The whitespace before a word, and the last character before that.
    let gap = |i: usize| {
        let from = chars[..i]
            .iter()
            .rposition(|c| !c.is_whitespace())
            .map_or(0, |b| b + 1);
        (&chars[from..i], from.checked_sub(1).map(|b| chars[b]))
    };
    let paragraph = |i: usize| word(i) && gap(i).0.iter().filter(|c| **c == '\n').count() >= 2;
    let sentence = |i: usize| word(i) && matches!(gap(i).1, Some('.' | '!' | '?' | ':' | ';'));
    let nearest = |is: &dyn Fn(usize) -> bool| {
        (lo..=hi)
            .filter(|i| is(*i))
            .min_by_key(|i| i.abs_diff(target))
    };
    nearest(&paragraph)
        .or_else(|| nearest(&sentence))
        .or_else(|| nearest(&word))
        .unwrap_or(target)
}

/// A part's two halves when its project is read in two passes: cut between the two chunks that meet
/// nearest its middle, sharing nothing.
fn halves_by_chars(part: &Part, chunks: &[Chunk], text: &str) -> [Part; 2] {
    let chars: Vec<char> = text.chars().collect();
    let piece = |start: usize, end: usize| Part {
        start,
        end,
        text: chars[start.min(chars.len())..end.min(chars.len())]
            .iter()
            .collect(),
        chunks: chunks_in(chunks, start, end),
    };
    let middle = part.start + (part.end - part.start) / 2;
    let cut = chunks
        .windows(2)
        .filter(|w| w[0].end > part.start && w[1].start < part.end)
        .min_by_key(|w| w[1].start.abs_diff(middle))
        .map_or((middle, middle), |w| (w[0].end, w[1].start));
    [piece(part.start, cut.0), piece(cut.1, part.end)]
}

/// A part's two halves, by its chunks: the first half of them, then the rest.
fn halves(part: &Part, chunks: &[Chunk], text: &str) -> [Part; 2] {
    let chars: Vec<char> = text.chars().collect();
    let slice = |s: usize, e: usize| -> String {
        chars[s.min(chars.len())..e.min(chars.len())]
            .iter()
            .collect()
    };
    let inside: Vec<&Chunk> = chunks
        .iter()
        .filter(|c| c.start >= part.start && c.end <= part.end)
        .collect();
    let mid = (inside.len() / 2)
        .max(1)
        .min(inside.len().saturating_sub(1));
    let (a, b) = inside.split_at(mid);
    let half = |cs: &[&Chunk]| {
        let (start, end) = (
            cs.first().map_or(part.start, |c| c.start),
            cs.last().map_or(part.end, |c| c.end),
        );
        Part {
            start,
            end,
            text: slice(start, end),
            chunks: cs.len(),
        }
    };
    [half(a), half(b)]
}

/// The items one passage's answer kept, and its drops by reason.
type Kept = (usize, usize, BTreeMap<&'static str, usize>);

/// The schema, or the two passes' schemas, a project's parts are asked under.
enum Asked {
    One(Value),
    Two { things: Value, links: Value },
}

impl Asked {
    fn of(ontology: &Ontology, passes: Passes) -> Asked {
        match passes {
            Passes::One => Asked::One(extraction_schema_for(ontology)),
            Passes::Two => Asked::Two {
                things: things_schema_for(ontology),
                links: links_schema_for(ontology),
            },
        }
    }
}

/// One passage read in two passes (S046): asked for its things, then, when it kept two or more, for the
/// links between them, shown the things kept as the only ends a link may have. The two answers come
/// back as one, in the combined pass's shape, so [`validate`] checks them by the same rules. A passage
/// that kept fewer than two things has nothing to link and is asked once.
async fn ask_twice(
    passage: &Passage<'_>,
    ontology: &Ontology,
    (things, links): (&Value, &Value),
    call: &impl AsyncFn(&str, &str, &Value) -> Result<String, Entry>,
) -> Result<String, Entry> {
    let first = call(
        &prompts::things_system(ontology),
        &prompts::things_user(passage, ontology),
        things,
    )
    .await?;
    let list = |raw: &str, key: &str| {
        serde_json::from_str::<Value>(raw)
            .ok()
            .and_then(|v| v.get(key).and_then(Value::as_array).cloned())
    };
    // An answer that is not a list of things is refused whole by `validate`, as the combined pass's is.
    let Some(entities) = list(&first, "entities") else {
        return Ok(first);
    };
    let combined =
        |relations: Vec<Value>| json!({ "entities": entities, "relations": relations }).to_string();
    let kept: Vec<(String, String)> = validate(&combined(Vec::new()), passage, ontology)
        .0
        .into_iter()
        .map(|n| (n.kind, n.name))
        .collect();
    if kept.len() < 2 {
        return Ok(combined(Vec::new()));
    }
    let second = call(
        &prompts::links_system(ontology),
        &prompts::links_user(passage, ontology, &kept),
        links,
    )
    .await?;
    // A second answer that is not a list of links is one item not in the shape asked for: the things
    // stand, and the drop is counted.
    Ok(combined(
        list(&second, "relations").unwrap_or_else(|| vec![Value::String(second)]),
    ))
}

/// Asks the model for one passage, validates its answer against the passage, and writes what holds to
/// the graph. The model call's failure, in its words, is returned for the part to record.
#[allow(clippy::too_many_arguments)]
async fn extract_passage(
    graph: &Graph<'_>,
    passage: &Passage<'_>,
    ontology: &Ontology,
    (asked, causes_apart): (&Asked, bool),
    call: &impl AsyncFn(&str, &str, &Value) -> Result<String, Entry>,
    doc_date: &Option<String>,
    report: &mut ExtractReport,
) -> Result<Result<Kept, Entry>, ExtractError> {
    let answer = match asked {
        Asked::One(schema) => {
            let user = prompts::user(passage, ontology);
            call(&prompts::system(ontology), &user, schema).await
        }
        Asked::Two { things, links } => ask_twice(passage, ontology, (things, links), call).await,
    };
    let raw = match answer {
        Ok(raw) => raw,
        Err(entry) => return Ok(Err(entry)),
    };
    let (nodes, mut edges, mut drops) = validate(&raw, passage, ontology);
    if causes_apart {
        edges.retain(|e| {
            let causal =
                cc_graph::Family::of_link(ontology, &e.kind) == Some(cc_graph::Family::Causal);
            if causal {
                drops.push(crate::Drop {
                    item: format!("{} {} {}", e.from, e.kind, e.to),
                    reason: DropReason::CauseFoundApart,
                });
            }
            !causal
        });
    }
    let (n, e) = (nodes.len(), edges.len());
    // Counted around this passage's writes, which nothing else interleaves with (no await between
    // them), so documents extracted side by side count only their own.
    let written_from = graph.stats()?;
    for mut node in nodes {
        if node.kind == "EVENT"
            && node.occurred_at.is_none()
            && let Some(d) = doc_date
        {
            node = node.date_from_document(d.clone());
        }
        graph.add_node(node)?;
    }
    for edge in edges {
        match graph.add_edge(edge.clone()) {
            Ok(Added::Merged) => report.merged += 1,
            Ok(Added::New) => {}
            Err(GraphError::Store(s)) => return Err(s.into()),
            Err(other) => drops.push(crate::Drop {
                item: format!("{} {} {}", edge.from, edge.kind, edge.to),
                reason: DropReason::RefusedByGraph(other.entry().message),
            }),
        }
    }
    let written = graph.stats()?;
    report.nodes_added += written.nodes - written_from.nodes;
    report.edges_added += written.edges - written_from.edges;
    let counts = crate::count_drops(&drops);
    for (k, v) in &counts {
        *report.drops.entry(k).or_insert(0) += v;
    }
    Ok(Ok((n, e, counts)))
}

/// A part's key as the graph records it: its text's hash and the prompt's version.
fn part_key(hash: &str, version: &str) -> String {
    format!("{hash}:{version}")
}

/// The parts of the readings recorded, by document and as the graph names them (`hash:version`), of
/// the documents still in their folders: a document gone answers nothing (S137), so a reading's
/// link of its held on a denial goes with it.
pub(crate) fn reading_parts(
    store: &ProjectStore,
) -> Result<std::collections::BTreeSet<(String, String)>, ExtractError> {
    store.migrate(MIGRATIONS)?;
    let here: std::collections::BTreeSet<String> = cc_ingest::documents(store)?
        .into_iter()
        .filter(|d| d.state != cc_ingest::DocState::Missing)
        .map(|d| d.id)
        .collect();
    let mut out = std::collections::BTreeSet::new();
    for r in &store.db().rows(
        "SELECT doc_id, text_hash || ':' || version FROM extract_part",
        &[],
    )? {
        let doc = r.text(0)?;
        if here.contains(doc) {
            out.insert((doc.to_string(), r.text(1)?.to_string()));
        }
    }
    Ok(out)
}

/// Forgets the record of each part given, by document, so the next map reads it again (S382): a
/// reading's link a denial held, now that no denial holds it. A call made before is answered from
/// the response cache. Says how many records went.
pub fn read_again(store: &ProjectStore, parts: &[(String, String)]) -> Result<usize, StoreError> {
    store.migrate(MIGRATIONS)?;
    let mut gone = 0;
    for (doc, part) in parts {
        gone += store.db().exec(
            "DELETE FROM extract_part WHERE doc_id = ? AND text_hash || ':' || version = ?",
            &[doc.as_str().into(), part.as_str().into()],
        )?;
    }
    Ok(gone)
}

/// Takes back everything the graph holds from documents no longer in the folder (S137): their text is
/// kept, as ingest keeps it, but nothing of theirs answers a question.
pub fn retract_missing(store: &ProjectStore) -> Result<cc_graph::Retracted, ExtractError> {
    let graph = Graph::new(store)?;
    let mut out = cc_graph::Retracted::default();
    for doc in cc_ingest::documents(store)? {
        if doc.state == cc_ingest::DocState::Missing {
            out.absorb(graph.retract_stale(&doc.id, &[])?);
        }
    }
    Ok(out)
}

/// What leaving documents out of the evidence took from the graph (S174): the things and links that went,
/// the documents they went with, and each document the graph could not be changed for, in plain words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeftOut {
    pub retracted: cc_graph::Retracted,
    pub documents: Vec<String>,
    pub failed: Vec<String>,
}

impl LeftOut {
    /// What went, in a sentence, when anything did.
    pub fn words(&self) -> Option<String> {
        if self.documents.is_empty() {
            return None;
        }
        let r = &self.retracted;
        let count =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        Some(format!(
            "Left out of the evidence, {}: {} and {} went from the graph with {}.",
            self.documents.join(", "),
            count(r.nodes, "thing", "things"),
            count(r.edges, "link", "links"),
            if self.documents.len() == 1 {
                "it"
            } else {
                "them"
            }
        ))
    }
}

/// Takes out of the graph everything documents left out of the evidence held up (S174), such as the person's
/// Working Document, and forgets the parts read from them, so one brought back is read and extracted again
/// like a new file. A document the graph cannot be changed for stays left out of the index, and is said.
pub fn retract_left_out(store: &ProjectStore) -> Result<LeftOut, ExtractError> {
    store.migrate(MIGRATIONS)?;
    let graph = Graph::new(store)?;
    let mut out = LeftOut::default();
    for (id, path) in cc_ingest::left_out_documents(store)? {
        let held = !store
            .db()
            .rows(
                "SELECT 1 FROM evidence WHERE doc_id = ?1
                 UNION ALL SELECT 1 FROM extract_part WHERE doc_id = ?1 LIMIT 1",
                &[id.as_str().into()],
            )?
            .is_empty();
        if !held {
            continue;
        }
        let taken = graph.retract_document(&id).and_then(|r| {
            store
                .db()
                .exec(
                    "DELETE FROM extract_part WHERE doc_id = ?",
                    &[id.as_str().into()],
                )
                .map_err(cc_graph::GraphError::from)?;
            Ok(r)
        });
        match taken {
            Ok(r) => {
                out.retracted.absorb(r);
                out.documents.push(path);
            }
            Err(e) => out.failed.push(format!(
                "{path} is left out of the evidence, but the graph still holds what it said, as it could not be changed ({e}). Update the map to take it out."
            )),
        }
    }
    Ok(out)
}

/// Takes back what the graph holds of a document whose text changed, where no deep reading runs to
/// do it (the fast map, ADR 0153): what its old card named, and what code and System One found in
/// passages no longer in it. What stands is what the step after a deep reading keeps (S137): the
/// current card, what was found, focused on and put in a category in passages still there; and
/// every reading the chat model made, left for the deep map to judge when it runs.
pub fn retract_changed(
    store: &ProjectStore,
    graph: &Graph<'_>,
    doc_id: &str,
    chunks: &[Chunk],
) -> Result<cc_graph::Retracted, ExtractError> {
    store.migrate(MIGRATIONS)?;
    let mut standing: Vec<String> = Vec::new();
    for r in &store.db().rows(
        "SELECT text_hash, version FROM extract_part WHERE doc_id = ?",
        &[doc_id.into()],
    )? {
        standing.push(part_key(r.text(0)?, r.text(1)?));
    }
    standing.extend(crate::categories::standing_parts(store, doc_id, chunks)?);
    standing.extend(crate::focus::standing_parts(store, doc_id, chunks)?);
    standing.extend(crate::found::standing_parts(store, doc_id, chunks)?);
    standing.extend(crate::card::standing_parts(store, doc_id)?);
    Ok(graph.retract_stale(doc_id, &standing)?)
}

pub(crate) fn text_hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))[..16].to_string()
}

pub(crate) fn already_done(
    store: &ProjectStore,
    doc_id: &str,
    hash: &str,
    version: &str,
) -> Result<bool, StoreError> {
    Ok(!store
        .db()
        .rows(
            "SELECT 1 FROM extract_part WHERE doc_id = ? AND text_hash = ? AND version = ? AND outcome = 'done'",
            &[doc_id.into(), hash.into(), version.into()],
        )?
        .is_empty())
}

/// What reading one document as the project is read in `passes` would still ask a model (S047):
/// nothing once every part of it is done; a part no map has tried; or only parts tried before that
/// failed, with why each did.
pub fn parts_owed(
    store: &ProjectStore,
    doc_id: &str,
    ontology: &Ontology,
    passes: Passes,
) -> Result<crate::Owed, ExtractError> {
    store.migrate(MIGRATIONS)?;
    let Some(parsed) = cc_ingest::parsed(store, doc_id)? else {
        return Ok(crate::Owed::Nothing);
    };
    let version = version_of(ontology, passes);
    let chunks = cc_ingest::chunks(store, doc_id)?;
    let mut failed = Vec::new();
    for p in reading(&parsed.text, chunks, passes).parts {
        let rows = store.db().rows(
            "SELECT outcome, problem FROM extract_part WHERE doc_id = ? AND text_hash = ? AND version = ?",
            &[doc_id.into(), text_hash(&p.text).into(), version.as_str().into()],
        )?;
        match rows.first() {
            None => return Ok(crate::Owed::Untried),
            Some(r) if r.text(0)? == "done" => {}
            Some(r) => failed.push(r.opt_text(1)?.unwrap_or_default().to_string()),
        }
    }
    Ok(if failed.is_empty() {
        crate::Owed::Nothing
    } else {
        crate::Owed::FailedBefore(failed)
    })
}

/// Estimates what extracting every document of the project's folders not yet extracted would take, as
/// the project is read: in two passes each part is two calls, and is read twice.
pub fn estimate(store: &ProjectStore, ontology: &Ontology) -> Result<Estimate, ExtractError> {
    estimate_as(store, ontology, passes(store)?)
}

/// [`estimate`] for the project read in `passes`, whatever it is set to (see [`extract_document_as`]).
pub fn estimate_as(
    store: &ProjectStore,
    ontology: &Ontology,
    passes: Passes,
) -> Result<Estimate, ExtractError> {
    estimate_only(store, ontology, passes, None)
}

/// [`estimate_as`] counting, where `left_over` is given (S406), only the parts holding a passage the
/// chat model is left to read, by document and range: a map that is inverted asks it of nothing else.
pub fn estimate_only(
    store: &ProjectStore,
    ontology: &Ontology,
    passes: Passes,
    left_over: Option<&BTreeMap<String, std::collections::BTreeSet<(usize, usize)>>>,
) -> Result<Estimate, ExtractError> {
    store.migrate(MIGRATIONS)?;
    let version = version_of(ontology, passes);
    let nothing = Passage {
        doc_id: "",
        start: 0,
        text: "",
    };
    // Each call's prompt apart from the passage: one call a part, or the two passes' calls.
    let prompt_chars: Vec<usize> = match passes {
        Passes::One => vec![
            prompts::system(ontology).len()
                + prompts::user(&nothing, ontology).len()
                + extraction_schema_for(ontology).to_string().len(),
        ],
        Passes::Two => vec![
            prompts::things_system(ontology).len()
                + prompts::things_user(&nothing, ontology).len()
                + things_schema_for(ontology).to_string().len(),
            prompts::links_system(ontology).len()
                + prompts::links_user(&nothing, ontology, &[]).len()
                + links_schema_for(ontology).to_string().len(),
        ],
    };
    let mut e = Estimate::default();
    // The folders' documents: a page read from the web is cited, never extracted (S080).
    for doc in cc_ingest::folder_documents(store)? {
        let Some(parsed) = cc_ingest::parsed(store, &doc.id)? else {
            continue;
        };
        let chunks = cc_ingest::chunks(store, &doc.id)?;
        let mut pending = 0;
        let left = left_over.map(|l| l.get(&doc.id).cloned().unwrap_or_default());
        for p in reading(&parsed.text, chunks, passes).parts {
            let read = left
                .as_ref()
                .is_none_or(|l| l.iter().any(|(s, e)| *s < p.end && *e > p.start));
            if read && !already_done(store, &doc.id, &text_hash(&p.text), &version)? {
                pending += 1;
                e.calls += prompt_chars.len();
                e.chunks += p.chunks;
                e.characters += p.text.chars().count();
                e.input_tokens += prompt_chars
                    .iter()
                    .map(|prompt| (p.text.len() + prompt) / 4)
                    .sum::<usize>();
            }
        }
        if pending > 0 {
            e.documents += 1;
        }
    }
    Ok(e)
}

/// The parts of a document the chat model has read, as the project is read in `passes` (S446):
/// each part's range in the document's text. A part recorded as mapped by code and the decision
/// model is none of them: what the decision model's own records say of its passages stands for
/// it. Asks no model anything.
pub struct PartsRead<'a> {
    store: &'a ProjectStore,
    version: String,
    passes: Passes,
}

impl<'a> PartsRead<'a> {
    pub fn new(
        store: &'a ProjectStore,
        ontology: &Ontology,
        passes: Passes,
    ) -> Result<Self, ExtractError> {
        store.migrate(MIGRATIONS)?;
        Ok(Self {
            store,
            version: version_of(ontology, passes),
            passes,
        })
    }

    /// The parts of one document the chat model read; none for a document not read.
    pub fn of(&self, doc_id: &str) -> Result<Vec<(usize, usize)>, ExtractError> {
        let Some(parsed) = cc_ingest::parsed(self.store, doc_id)? else {
            return Ok(Vec::new());
        };
        let chunks = cc_ingest::chunks(self.store, doc_id)?;
        let mut done = Vec::new();
        for p in reading(&parsed.text, chunks, self.passes).parts {
            let read = !self
                .store
                .db()
                .rows(
                    "SELECT 1 FROM extract_part WHERE doc_id = ? AND text_hash = ? AND version = ?
                     AND outcome = 'done' AND (problem IS NULL OR problem <> ?)",
                    &[
                        doc_id.into(),
                        text_hash(&p.text).into(),
                        self.version.as_str().into(),
                        BY_CODE.into(),
                    ],
                )?
                .is_empty();
            if read {
                done.push((p.start, p.end));
            }
        }
        Ok(done)
    }
}

/// Extracts every document in the project's folders (see [`extract_document`]); a page read from the
/// web is none of them (S080).
pub async fn extract_all(
    store: &ProjectStore,
    ontology: &Ontology,
    call: impl AsyncFn(&str, &str, &Value) -> Result<String, Entry>,
    mut progress: impl FnMut(&ExtractProgress<'_>),
) -> Result<ExtractReport, ExtractError> {
    let mut report = ExtractReport::default();
    for doc in cc_ingest::folder_documents(store)? {
        if cc_ingest::parsed(store, &doc.id)?.is_some() {
            let r = extract_document(store, &doc.id, ontology, &call, &mut progress).await?;
            report.absorb(r);
        }
    }
    Ok(report)
}

/// Extracts one document: each part not yet extracted under this prompt and schema goes to the model,
/// its answer is validated against the part's own text, and what holds is written to the graph.
pub async fn extract_document(
    store: &ProjectStore,
    doc_id: &str,
    ontology: &Ontology,
    call: impl AsyncFn(&str, &str, &Value) -> Result<String, Entry>,
    progress: impl FnMut(&ExtractProgress<'_>),
) -> Result<ExtractReport, ExtractError> {
    let passes = passes(store)?;
    extract_document_as(store, doc_id, ontology, passes, call, progress).await
}

/// [`extract_document`] with the document read in `passes` this once, the project's setting left as it
/// is (S046): how `harness eval` reads a project for an arm that reads it the other way. The graph then
/// holds a reading the project is not set to ([`read_otherwise`]) until it is read as set again.
pub async fn extract_document_as(
    store: &ProjectStore,
    doc_id: &str,
    ontology: &Ontology,
    passes: Passes,
    call: impl AsyncFn(&str, &str, &Value) -> Result<String, Entry>,
    progress: impl FnMut(&ExtractProgress<'_>),
) -> Result<ExtractReport, ExtractError> {
    let whole = PartPlan::default();
    extract_document_planned(store, doc_id, ontology, passes, &whole, call, progress).await
}

/// [`extract_document_as`] as the reader's queue plans it (S363): the parts in `plan.not_now` are
/// left for a later reading and the rest are asked in `plan.order`. A part left is not recorded, so
/// it is still owed. While any is left, what an earlier reading of its same text wrote stands in for
/// it, and what the document's old text alone wrote is taken back (S390); while a part has failed,
/// all the document's earlier readings stay.
pub async fn extract_document_planned(
    store: &ProjectStore,
    doc_id: &str,
    ontology: &Ontology,
    passes: Passes,
    plan: &PartPlan,
    call: impl AsyncFn(&str, &str, &Value) -> Result<String, Entry>,
    mut progress: impl FnMut(&ExtractProgress<'_>),
) -> Result<ExtractReport, ExtractError> {
    store.migrate(MIGRATIONS)?;
    let parsed = cc_ingest::parsed(store, doc_id)?
        .ok_or_else(|| ExtractError::NoSuchDocument(doc_id.to_string()))?;
    let chunks = cc_ingest::chunks(store, doc_id)?;
    let graph = Graph::with_ontology(store, ontology.clone())?;
    let version = version_of(ontology, passes);
    let asked = Asked::of(ontology, passes);
    // An event the passage gives no date for takes its document's own date, marked as inferred.
    let doc_date = cc_ingest::documents(store)?
        .into_iter()
        .find(|d| d.id == doc_id)
        .and_then(|d| d.date);
    let Reading {
        parts: all,
        passing: chunks,
    } = reading(&parsed.text, chunks, passes);
    let mut report = ExtractReport {
        passages: chunks.len(),
        ..ExtractReport::default()
    };
    // A document's parts are read side by side (S329): each part's reading fills a
    // report of its own, taken into the document's as the part ends, so a long document's later parts
    // do not wait for its first while the host has room.
    let read_part = async |part: &Part| -> Result<ExtractReport, ExtractError> {
        let mut report = ExtractReport::default();
        let report = &mut report;
        let hash = text_hash(&part.text);
        // What this part adds is recorded as its own, so a later reading of it can take it back.
        let graph = graph.for_part(part_key(&hash, &version));
        if already_done(store, doc_id, &hash, &version)? {
            report.parts_skipped += 1;
        } else {
            let passage = Passage {
                doc_id,
                start: part.start,
                text: &part.text,
            };
            let mut outcome = extract_passage(
                &graph,
                &passage,
                ontology,
                (&asked, plan.causes_apart),
                &call,
                &doc_date,
                &mut *report,
            )
            .await?;
            // A part of several chunks that answers empty is asked again in halves, never recorded
            // as done in silence (S046): on the sales folder 12 of 75 parts once answered empty. So
            // is one whose answer outgrew its reply cap, even asked again without thinking: it holds
            // more than one answer can carry.
            let empty =
                matches!(outcome, Ok((0, 0, _))) && part.text.chars().count() > SPLIT_EMPTY_ABOVE;
            let cut = matches!(&outcome, Err(e) if e.problem == REPLY_CUT);
            if (empty || cut) && part.chunks >= 2 {
                if cut {
                    report.parts_cut += 1;
                } else {
                    report.parts_split += 1;
                }
                let mut kept: Kept = (0, 0, BTreeMap::new());
                let mut failed: Option<Entry> = None;
                let halved = match passes {
                    Passes::One => halves(part, &chunks, &parsed.text),
                    Passes::Two => halves_by_chars(part, &chunks, &parsed.text),
                };
                for half in halved {
                    let p = Passage {
                        doc_id,
                        start: half.start,
                        text: &half.text,
                    };
                    match extract_passage(
                        &graph,
                        &p,
                        ontology,
                        (&asked, plan.causes_apart),
                        &call,
                        &doc_date,
                        &mut *report,
                    )
                    .await?
                    {
                        Ok((n, e, counts)) => {
                            kept.0 += n;
                            kept.1 += e;
                            for (k, v) in counts {
                                *kept.2.entry(k).or_insert(0) += v;
                            }
                        }
                        Err(entry) => {
                            failed = Some(entry);
                            break;
                        }
                    }
                }
                outcome = match failed {
                    // A half that fails fails the part, in its own words; it is tried again next time.
                    Some(entry) => Err(entry),
                    None => {
                        if empty && (kept.0, kept.1) == (0, 0) {
                            report.parts_empty += 1;
                        }
                        Ok(kept)
                    }
                };
            }
            match outcome {
                Ok((n, e, counts)) => {
                    record(
                        store, doc_id, part, &hash, &version, "done", n, e, &counts, None,
                    )?;
                    report.parts_done += 1;
                }
                Err(entry) => {
                    let why = entry.message;
                    record(
                        store,
                        doc_id,
                        part,
                        &hash,
                        &version,
                        "failed",
                        0,
                        0,
                        &BTreeMap::new(),
                        Some(&why),
                    )?;
                    report.failures.push(PartFailure {
                        doc_id: doc_id.to_string(),
                        start: part.start,
                        end: part.end,
                        why,
                    });
                }
            }
        }
        Ok(std::mem::take(report))
    };
    // What the queue leaves for later: a part already read is never one of them.
    let mut now: Vec<&Part> = Vec::with_capacity(all.len());
    let mut left_texts: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for p in &all {
        let hash = text_hash(&p.text);
        let holds_left_over = |left: &std::collections::BTreeSet<(usize, usize)>| {
            left.iter().any(|(s, e)| *s < p.end && *e > p.start)
        };
        if plan.not_now.contains(&(p.start, p.end))
            && !already_done(store, doc_id, &hash, &version)?
        {
            report.parts_deferred += 1;
            left_texts.insert(hash);
        } else if let Some(left) = &plan.left_over {
            if holds_left_over(left) {
                // Recorded as done by code before, and left over now: read after all.
                forget_by_code(store, doc_id, &hash, &version)?;
                now.push(p);
            } else if holds_left_over(&plan.waiting) {
                // Not yet looked at by the decision model: it waits, owed, and nothing goes to the
                // chat model in its place. What an earlier reading of it wrote stands.
                report.parts_waiting += 1;
                left_texts.insert(hash);
            } else {
                if already_done(store, doc_id, &hash, &version)? {
                    report.parts_skipped += 1;
                } else {
                    record(
                        store,
                        doc_id,
                        p,
                        &hash,
                        &version,
                        "done",
                        0,
                        0,
                        &BTreeMap::new(),
                        Some(BY_CODE),
                    )?;
                    report.parts_by_code += 1;
                }
                // What an earlier reading of its same text wrote stands beside what was found.
                left_texts.insert(hash);
            }
        } else {
            now.push(p);
        }
    }
    let place = |p: &Part| {
        plan.order
            .iter()
            .position(|o| *o == (p.start, p.end))
            .unwrap_or(usize::MAX)
    };
    now.sort_by_key(|p| place(p));
    let mut reading: futures_util::stream::FuturesUnordered<_> =
        now.iter().map(|p| read_part(p)).collect();
    let mut done = 0;
    while let Some(part) = futures_util::StreamExt::next(&mut reading).await {
        report.absorb(part?);
        done += 1;
        progress(&ExtractProgress {
            doc_id,
            done,
            total: now.len(),
        });
    }
    drop(reading);
    // Once every part is read under this prompt, what earlier readings of the document wrote and these
    // did not is taken back (S137). A part that failed keeps the document's old reading until it reads.
    if report.failures.is_empty() {
        let mut current: Vec<String> = all
            .iter()
            .map(|p| part_key(&text_hash(&p.text), &version))
            .collect();
        // A part left for later keeps what an earlier reading of its same text wrote (S390).
        current.extend(readings_of(store, doc_id, &left_texts)?);
        // A link a category made of a passage (S365) stands while the passage's text does.
        let mut standing = current.clone();
        standing.extend(crate::categories::standing_parts(store, doc_id, &chunks)?);
        standing.extend(crate::focus::standing_parts(store, doc_id, &chunks)?);
        // What code and System One found in a passage (S405) stands while the passage's text does.
        standing.extend(crate::found::standing_parts(store, doc_id, &chunks)?);
        // What the document's card named (S476) stands while its text does.
        standing.extend(crate::card::standing_parts(store, doc_id)?);
        report.retracted = graph.retract_stale(doc_id, &standing)?;
        report.reading_changed = forget_other_readings(store, doc_id, &current)? > 0;
    }
    let linking_from = graph.stats()?;
    let identity = graph.link_identities()?;
    report.identities_linked = identity.linked.len();
    report.identities_unsure = identity.unsure.len();
    let linked = graph.stats()?;
    report.nodes_added += linked.nodes - linking_from.nodes;
    report.edges_added += linked.edges - linking_from.edges;
    Ok(report)
}

/// The parts recorded for `doc_id` whose text is one of `texts`, under any reading, by the keys the
/// graph names them with.
fn readings_of(
    store: &ProjectStore,
    doc_id: &str,
    texts: &std::collections::BTreeSet<String>,
) -> Result<Vec<String>, StoreError> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for r in &store.db().rows(
        "SELECT text_hash, version FROM extract_part WHERE doc_id = ?",
        &[doc_id.into()],
    )? {
        let hash = r.text(0)?;
        if texts.contains(hash) {
            out.push(part_key(hash, r.text(1)?));
        }
    }
    Ok(out)
}

/// Forgets the parts of a document recorded under any reading but the current one, once the graph has
/// taken back what they alone wrote: a project switched to two passes and back, or a text that changes and
/// changes back, is then read again, never skipped as done with nothing of it left in the graph.
/// Forgets every part recorded as mapped by code and the decision model (S406), for a map that is
/// not inverted (System One first off, or no decision model set up): such a map reads every part
/// with the chat model, these among them, as before. Says how many records went.
pub fn forget_mapped_by_code(store: &ProjectStore) -> Result<usize, ExtractError> {
    store.migrate(MIGRATIONS)?;
    Ok(store.db().exec(
        "DELETE FROM extract_part WHERE problem = ?",
        &[BY_CODE.into()],
    )?)
}

fn forget_by_code(
    store: &ProjectStore,
    doc_id: &str,
    hash: &str,
    version: &str,
) -> Result<usize, StoreError> {
    store.db().exec(
        "DELETE FROM extract_part WHERE doc_id = ? AND text_hash = ? AND version = ? AND problem = ?",
        &[doc_id.into(), hash.into(), version.into(), BY_CODE.into()],
    )
}

fn forget_other_readings(
    store: &ProjectStore,
    doc_id: &str,
    current: &[String],
) -> Result<usize, StoreError> {
    let mut args: Vec<cc_store::Val> = vec![doc_id.into()];
    args.extend(current.iter().map(|p| cc_store::Val::from(p.as_str())));
    let not_current = if current.is_empty() {
        String::new()
    } else {
        format!(
            " AND text_hash || ':' || version NOT IN ({})",
            vec!["?"; current.len()].join(", ")
        )
    };
    store.db().exec(
        &format!("DELETE FROM extract_part WHERE doc_id = ?{not_current}"),
        &args,
    )
}

#[allow(clippy::too_many_arguments)]
fn record(
    store: &ProjectStore,
    doc_id: &str,
    part: &Part,
    hash: &str,
    version: &str,
    outcome: &str,
    nodes: usize,
    edges: usize,
    drops: &BTreeMap<&'static str, usize>,
    problem: Option<&str>,
) -> Result<(), StoreError> {
    store.db().exec(
        "INSERT INTO extract_part (doc_id, start_char, end_char, text_hash, version, outcome, nodes, edges, drops, problem)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (doc_id, text_hash, version) DO UPDATE SET outcome = excluded.outcome,
             nodes = excluded.nodes, edges = excluded.edges, drops = excluded.drops,
             problem = excluded.problem, extracted_at = datetime('now')",
        &[
            doc_id.into(),
            part.start.into(),
            part.end.into(),
            hash.into(),
            version.into(),
            outcome.into(),
            nodes.into(),
            edges.into(),
            serde_json::to_string(drops).unwrap_or_else(|_| "{}".into()).into(),
            problem.into(),
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars_of(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    #[test]
    fn parts_hold_whole_chunks_overlap_by_one_and_cover_the_text() {
        let text = "A sentence that runs on for a while. ".repeat(1_000);
        let chunks: Vec<Chunk> = cc_ingest::chunk_text(&text)
            .into_iter()
            .enumerate()
            .map(|(i, (start, end, text))| Chunk {
                id: format!("d.{i}"),
                doc_id: "d".into(),
                start,
                end,
                text,
                heading: None,
            })
            .collect();
        let ps = parts(&chars_of(&text), &chunks);
        assert!(ps.len() >= 4);
        for w in ps.windows(2) {
            assert!(w[1].start < w[0].end, "parts overlap");
            assert!(w[1].start > w[0].start, "parts move on");
        }
        for p in &ps {
            assert!(p.end - p.start <= PART_CHARS);
            assert_eq!(p.text.chars().count(), p.end - p.start);
        }
        assert_eq!(
            (ps[0].start, ps[ps.len() - 1].end),
            (chunks[0].start, chunks[chunks.len() - 1].end)
        );
    }

    fn chunked(text: &str) -> Vec<Chunk> {
        cc_ingest::chunk_text(text)
            .into_iter()
            .enumerate()
            .map(|(i, (start, end, text))| Chunk {
                id: format!("d.{i}"),
                doc_id: "d".into(),
                start,
                end,
                text,
                heading: None,
            })
            .collect()
    }

    /// S046: read in two passes, a document is cut into parts of at most 12,000 characters, each ending
    /// where a sentence does and each after the first starting about 800 characters before the one before
    /// it ended, at a sentence's start; one pass still shares a whole chunk.
    #[test]
    fn two_passes_cut_parts_of_12_000_characters_that_share_about_800() {
        assert_eq!((PART_CHARS, OVERLAP_CHARS), (12_000, 800));
        let sentence = "A sentence that runs on for a while. ";
        let text = sentence.repeat(1_000);
        let chunks = chunked(&text);
        let chars: Vec<char> = text.chars().collect();
        let ps = parts_by_chars(&chars_of(&text), &chunks);
        assert!(ps.len() >= 4, "{} parts", ps.len());
        for w in ps.windows(2) {
            let shared = w[0].end - w[1].start;
            assert!(
                shared.abs_diff(OVERLAP_CHARS) <= sentence.len() / 2,
                "neighbours share {shared} characters"
            );
            assert!(w[1].end > w[0].end, "parts move on");
            assert_eq!(
                chars[w[1].start], 'A',
                "a part starts at a sentence's start"
            );
            assert_eq!(chars[w[0].end - 1], '.', "a part ends at a sentence's end");
        }
        for p in &ps {
            assert!(p.end - p.start <= PART_CHARS);
            assert!(
                p.end - p.start > PART_CHARS - 1_600 || p.end == chunks[chunks.len() - 1].end,
                "a part is as long as its chunks allow: {}",
                p.end - p.start
            );
            assert_eq!(p.text.chars().count(), p.end - p.start);
            assert_eq!(p.text, chars[p.start..p.end].iter().collect::<String>());
        }
        assert_eq!(
            (ps[0].start, ps[ps.len() - 1].end),
            (chunks[0].start, chunks[chunks.len() - 1].end)
        );
        // One pass is cut as before: whole chunks, the next part starting with the last chunk of the one
        // before, far more than 800 characters here.
        let one = parts(&chars_of(&text), &chunks);
        assert!(one.windows(2).all(|w| w[0].end - w[1].start > 1_000));
        assert_eq!(
            parts_of(&chars_of(&text), &chunks, Passes::One).len(),
            one.len()
        );
        assert_eq!(
            parts_of(&chars_of(&text), &chunks, Passes::Two).len(),
            ps.len()
        );
    }

    /// S046: the shared stretch starts at a paragraph when one begins near 800 characters back, and a
    /// document within one part is one part, the text itself.
    #[test]
    fn the_shared_stretch_starts_at_a_paragraph_and_a_short_document_is_one_part() {
        let paragraph = format!(
            "{}\n\n",
            "Seven words make up each short line. ".repeat(9).trim_end()
        );
        let text = paragraph.repeat(60);
        let chunks = chunked(&text);
        let chars: Vec<char> = text.chars().collect();
        let ps = parts_by_chars(&chars_of(&text), &chunks);
        assert!(ps.len() >= 2);
        for w in ps.windows(2) {
            let s = w[1].start;
            assert_eq!(
                (chars[s - 2], chars[s - 1]),
                ('\n', '\n'),
                "after a blank line"
            );
            assert!((w[0].end - s).abs_diff(OVERLAP_CHARS) <= OVERLAP_CHARS / 2);
        }
        let short = "Ada Byron decided to delay the launch.";
        let ps = parts_by_chars(&chars_of(short), &chunked(short));
        assert_eq!(ps.len(), 1);
        assert_eq!(ps[0].text, short);
        assert!(parts_by_chars(&[], &[]).is_empty());
    }

    /// S046: a part read in two passes is halved between the chunks that meet nearest its middle.
    #[test]
    fn a_part_read_in_two_passes_is_halved_between_two_chunks_near_its_middle() {
        let text = "A sentence that runs on for a while. ".repeat(300);
        let chunks = chunked(&text);
        let ps = parts_by_chars(&chars_of(&text), &chunks);
        let part = &ps[0];
        let [a, b] = halves_by_chars(part, &chunks, &text);
        assert_eq!((a.start, b.end), (part.start, part.end));
        assert!(a.end <= b.start, "the halves share nothing");
        assert!(chunks.iter().any(|c| c.end == a.end) && chunks.iter().any(|c| c.start == b.start));
        let middle = part.start + (part.end - part.start) / 2;
        assert!(b.start.abs_diff(middle) <= 1_600, "near the middle");
        assert!(a.chunks >= 1 && b.chunks >= 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_part_that_answers_empty_is_asked_again_in_halves_and_counted() {
        let first = "Ada Byron decided to delay the launch. ".repeat(60);
        let second = "The parts came late from Brackwater. ".repeat(60);
        let folder = cc_store::testing::TempDir::new("extract-halves").unwrap();
        std::fs::write(
            folder.path().join("plan.md"),
            format!("{first}\n\n{second}"),
        )
        .unwrap();
        let (_data, store) = cc_store::testing::temp_project("halves").unwrap();
        cc_ingest::map_folder(folder.path(), &store, |_| {}).unwrap();
        let doc = cc_ingest::documents(&store).unwrap().remove(0).id;
        assert!(cc_ingest::chunks(&store, &doc).unwrap().len() >= 2);
        let asked = std::cell::Cell::new(0);
        let call = async |_s: &str, user: &str, _schema: &Value| {
            asked.set(asked.get() + 1);
            let thing = |name: &str, quote: &str| {
                format!(
                    r#"{{"entities":[{{"type":"PERSON","name":"{name}","quote":"{quote}"}}],"relations":[]}}"#
                )
            };
            Ok::<_, Entry>(
                match (user.contains("Ada Byron"), user.contains("Brackwater")) {
                    // The whole part, both halves in it: an empty answer.
                    (true, true) => r#"{"entities":[],"relations":[]}"#.to_string(),
                    (true, false) => thing("Ada Byron", "Ada Byron"),
                    _ => thing("Brackwater", "Brackwater"),
                },
            )
        };
        let r = extract_document(&store, &doc, &Ontology::base(), &call, |_| {})
            .await
            .unwrap();
        assert!(
            cc_ingest::parsed(&store, &doc)
                .unwrap()
                .unwrap()
                .text
                .chars()
                .count()
                > SPLIT_EMPTY_ABOVE
        );
        assert_eq!(asked.get(), 3, "the whole part, then each half");
        assert_eq!((r.parts_done, r.parts_split, r.parts_empty), (1, 1, 0));
        assert_eq!(r.nodes_added, 2);

        // Asked again under a changed matcher or prompt only: the same part is now skipped.
        let again = extract_document(&store, &doc, &Ontology::base(), &call, |_| {})
            .await
            .unwrap();
        assert_eq!((again.parts_skipped, asked.get()), (1, 3));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_part_whose_answer_outgrows_its_cap_is_asked_again_in_halves() {
        let first = "Ada Byron decided to delay the launch. ".repeat(60);
        let second = "The parts came late from Brackwater. ".repeat(60);
        let folder = cc_store::testing::TempDir::new("extract-cut").unwrap();
        std::fs::write(
            folder.path().join("plan.md"),
            format!("{first}\n\n{second}"),
        )
        .unwrap();
        let (_data, store) = cc_store::testing::temp_project("cut").unwrap();
        cc_ingest::map_folder(folder.path(), &store, |_| {}).unwrap();
        let doc = cc_ingest::documents(&store).unwrap().remove(0).id;
        let asked = std::cell::Cell::new(0);
        let cut = || Entry::new(REPLY_CUT, "The model wrote past its limit.", "Try again.");
        let call = async |_s: &str, user: &str, _schema: &Value| {
            asked.set(asked.get() + 1);
            let thing = |name: &str| {
                format!(
                    r#"{{"entities":[{{"type":"PERSON","name":"{name}","quote":"{name}"}}],"relations":[]}}"#
                )
            };
            match (user.contains("Ada Byron"), user.contains("Brackwater")) {
                // The whole part: more than one answer can carry.
                (true, true) => Err(cut()),
                (true, false) => Ok(thing("Ada Byron")),
                _ => Ok(thing("Brackwater")),
            }
        };
        let r = extract_document(&store, &doc, &Ontology::base(), &call, |_| {})
            .await
            .unwrap();
        assert_eq!(asked.get(), 3, "the whole part, then each half");
        assert_eq!(
            (r.parts_done, r.parts_cut, r.parts_split, r.failures.len()),
            (1, 1, 0, 0)
        );
        assert_eq!(r.nodes_added, 2);

        // A half still cut fails the part, in its words, to be tried again next time.
        let (_data2, store2) = cc_store::testing::temp_project("cut-twice").unwrap();
        cc_ingest::map_folder(folder.path(), &store2, |_| {}).unwrap();
        let doc2 = cc_ingest::documents(&store2).unwrap().remove(0).id;
        let always = async |_s: &str, _u: &str, _schema: &Value| Err::<String, Entry>(cut());
        let r = extract_document(&store2, &doc2, &Ontology::base(), &always, |_| {})
            .await
            .unwrap();
        assert_eq!((r.parts_done, r.parts_cut, r.failures.len()), (0, 1, 1));
        assert_eq!(r.failures[0].why, "The model wrote past its limit.");
    }

    /// S080: a page read from the web is cited, never extracted: the estimate counts none of its parts
    /// and extracting everything makes no call for it.
    #[tokio::test(flavor = "current_thread")]
    async fn a_page_read_from_the_web_is_not_estimated_or_extracted() {
        let (_data, store) = cc_store::testing::temp_project("fetched-not-extracted").unwrap();
        let scratch = cc_store::testing::TempDir::new("extract-scratch").unwrap();
        let (doc, _) = cc_ingest::keep_fetched(
            &store,
            &cc_ingest::InProcess,
            scratch.path(),
            &cc_ingest::FetchedPage {
                asked: "https://ports.example.org/lights",
                address: "https://ports.example.org/lights",
                host: "ports.example.org",
                kind: "html",
                query: None,
                at: 1_794_319_320,
            },
            b"<p>Ada Byron decided to delay the launch.</p>".to_vec(),
            &cc_ingest::Caps::default(),
        )
        .unwrap();
        assert!(cc_ingest::parsed(&store, &doc.id).unwrap().is_some());
        let e = estimate(&store, &Ontology::base()).unwrap();
        assert_eq!((e.documents, e.calls), (0, 0));
        let asked = std::cell::Cell::new(0);
        let call = async |_s: &str, _u: &str, _schema: &Value| {
            asked.set(asked.get() + 1);
            Ok::<_, Entry>(r#"{"entities":[],"relations":[]}"#.to_string())
        };
        let r = extract_all(&store, &Ontology::base(), &call, |_| {})
            .await
            .unwrap();
        assert_eq!(asked.get(), 0, "no model call for the page");
        assert_eq!(r.parts_done, 0);
    }
}
