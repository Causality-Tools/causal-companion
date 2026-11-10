//! The extraction step: a document's parts through the model, [`validate`], and into the graph.
//!
//! Model-agnostic: the caller passes the model call as an async closure `(system, user, schema)`, and its
//! client retries a malformed reply once (cc-models does). A part that still fails is counted as failed,
//! in plain words, and tried again next time; a part already extracted under the same prompt and schema
//! is skipped.

use crate::{DropReason, Passage, extraction_schema_for, prompts, validate};
use cc_catalogue::{Catalogued, Entry};
use cc_graph::{Added, Graph, GraphError, Ontology};
use cc_ingest::{Chunk, IngestError};
use cc_store::{Migrations, ProjectStore, StoreError};
use serde_json::Value;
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
    ],
);

/// The most characters a part holds. Parts are runs of whole chunks; each part after the first starts
/// with the previous part's last chunk, so a sentence across the seam is read whole (the wiki's 800
/// characters of overlap, rounded to a chunk).
pub const PART_CHARS: usize = 12_000;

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
    /// Model calls: one per part not yet extracted (a retry may add one).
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

/// One part of a document: its place in the parsed text and its verbatim text.
struct Part {
    start: usize,
    end: usize,
    text: String,
    chunks: usize,
}

fn parts(text: &str, chunks: &[Chunk]) -> Vec<Part> {
    let chars: Vec<char> = text.chars().collect();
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

/// Asks the model for one passage, validates its answer against the passage, and writes what holds to
/// the graph. The model call's failure, in its words, is returned for the part to record.
#[allow(clippy::too_many_arguments)]
async fn extract_passage(
    graph: &Graph<'_>,
    passage: &Passage<'_>,
    ontology: &Ontology,
    schema: &Value,
    call: &impl AsyncFn(&str, &str, &Value) -> Result<String, Entry>,
    doc_date: &Option<String>,
    report: &mut ExtractReport,
) -> Result<Result<Kept, Entry>, ExtractError> {
    let user = prompts::user(passage, ontology);
    let raw = match call(&prompts::system(ontology), &user, schema).await {
        Ok(raw) => raw,
        Err(entry) => return Ok(Err(entry)),
    };
    let (nodes, edges, mut drops) = validate(&raw, passage, ontology);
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
                "{path} is left out of the evidence, but the graph still holds what it said, as it could not be changed ({e}). Map again to take it out."
            )),
        }
    }
    Ok(out)
}

fn text_hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))[..16].to_string()
}

fn already_done(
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

/// Estimates what extracting every document not yet extracted would take.
pub fn estimate(store: &ProjectStore, ontology: &Ontology) -> Result<Estimate, ExtractError> {
    store.migrate(MIGRATIONS)?;
    let version = prompt_version(ontology);
    let prompt_chars = prompts::system(ontology).len()
        + prompts::user(
            &Passage {
                doc_id: "",
                start: 0,
                text: "",
            },
            ontology,
        )
        .len()
        + extraction_schema_for(ontology).to_string().len();
    let mut e = Estimate::default();
    for doc in cc_ingest::documents(store)? {
        let Some(parsed) = cc_ingest::parsed(store, &doc.id)? else {
            continue;
        };
        let chunks = cc_ingest::chunks(store, &doc.id)?;
        let mut pending = 0;
        for p in parts(&parsed.text, &chunks) {
            if !already_done(store, &doc.id, &text_hash(&p.text), &version)? {
                pending += 1;
                e.calls += 1;
                e.chunks += p.chunks;
                e.characters += p.text.chars().count();
                e.input_tokens += (p.text.len() + prompt_chars) / 4;
            }
        }
        if pending > 0 {
            e.documents += 1;
        }
    }
    Ok(e)
}

/// Extracts every document in the project (see [`extract_document`]).
pub async fn extract_all(
    store: &ProjectStore,
    ontology: &Ontology,
    call: impl AsyncFn(&str, &str, &Value) -> Result<String, Entry>,
    mut progress: impl FnMut(&ExtractProgress<'_>),
) -> Result<ExtractReport, ExtractError> {
    let mut report = ExtractReport::default();
    for doc in cc_ingest::documents(store)? {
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
    mut progress: impl FnMut(&ExtractProgress<'_>),
) -> Result<ExtractReport, ExtractError> {
    store.migrate(MIGRATIONS)?;
    let parsed = cc_ingest::parsed(store, doc_id)?
        .ok_or_else(|| ExtractError::NoSuchDocument(doc_id.to_string()))?;
    let chunks = cc_ingest::chunks(store, doc_id)?;
    let graph = Graph::with_ontology(store, ontology.clone())?;
    let version = prompt_version(ontology);
    let schema = extraction_schema_for(ontology);
    // An event the passage gives no date for takes its document's own date, marked as inferred.
    let doc_date = cc_ingest::documents(store)?
        .into_iter()
        .find(|d| d.id == doc_id)
        .and_then(|d| d.date);
    let all = parts(&parsed.text, &chunks);
    let mut report = ExtractReport::default();
    for (i, part) in all.iter().enumerate() {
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
                &schema,
                &call,
                &doc_date,
                &mut report,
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
                for half in halves(part, &chunks, &parsed.text) {
                    let p = Passage {
                        doc_id,
                        start: half.start,
                        text: &half.text,
                    };
                    match extract_passage(
                        &graph,
                        &p,
                        ontology,
                        &schema,
                        &call,
                        &doc_date,
                        &mut report,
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
        progress(&ExtractProgress {
            doc_id,
            done: i + 1,
            total: all.len(),
        });
    }
    // Once every part is read under this prompt, what earlier readings of the document wrote and these
    // did not is taken back (S137). A part that failed keeps the document's old reading until it reads.
    if report.failures.is_empty() {
        let current: Vec<String> = all
            .iter()
            .map(|p| part_key(&text_hash(&p.text), &version))
            .collect();
        report.retracted = graph.retract_stale(doc_id, &current)?;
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
        let ps = parts(&text, &chunks);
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
}
