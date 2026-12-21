//! The reader (ADR 0126): a folder read in levels, by priority. This module holds the skim (S362):
//! System One is asked a bundle of questions about each passage, in one request a passage, and what it
//! says is kept as the passage's **skim card**, for the project and the source's revision. The cards
//! order the closer reading (S363); they never shut a passage out.
//!
//! - Every question is answerable from the request's state alone: the passage, where it is, and the
//!   facts supplied to compare it with. With no fact supplied, whether it is new, contradicts or closes
//!   a gap is "unknown", set by code and never asked.
//! - A skim that fails, or a passage longer than the model reads, leaves no card: the passage is read
//!   closely, as one the skim never saw.
//! - A card stands for the text it was written on. A source that changes drops its cards (the store
//!   deletes them with the passages they were of), and one whose text is not the passage's is ignored.
//! - The store's tables are this module's own (owner `reader`): [`forget_reader`] takes them away and
//!   leaves every source's text, passage and reading as it was.
//!
//! The crate asks through a closure and holds no model's name: the app turns each [`SkimAsk`] into the
//! decision interface's question.

pub mod locate;
pub mod queue;

use crate::gate::passage_item;
use crate::step::ExtractError;
use cc_catalogue::Entry;
use cc_graph::{Graph, Ontology};
use cc_ingest::{Chunk, PreviewRange};
use cc_store::{Migrations, ProjectStore, Val};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The reader's own tables. A card is kept by its passage's id and dropped with it: a source that is
/// read again has its passages written again, so its cards go.
pub const READER_MIGRATIONS: Migrations = (
    "reader",
    &[
        "CREATE TABLE skim_card (
             chunk_id TEXT PRIMARY KEY,
             doc_id TEXT NOT NULL,
             revision TEXT NOT NULL,
             item TEXT NOT NULL,
             card TEXT NOT NULL CHECK (json_valid(card)),
             model TEXT NOT NULL,
             host TEXT NOT NULL,
             ontology TEXT NOT NULL,
             skimmed_at INTEGER NOT NULL
         );
         CREATE INDEX skim_card_doc ON skim_card (doc_id);
         CREATE TABLE skim_question (
             chunk_id TEXT NOT NULL,
             question TEXT NOT NULL,
             relevance INTEGER NOT NULL CHECK (relevance >= 0 AND relevance <= 1000),
             model TEXT NOT NULL,
             asked_at INTEGER NOT NULL,
             PRIMARY KEY (chunk_id, question)
         );
         CREATE TRIGGER skim_card_passage_gone AFTER DELETE ON chunk BEGIN
             DELETE FROM skim_card WHERE chunk_id = old.id;
             DELETE FROM skim_question WHERE chunk_id = old.id;
         END;",
        // What a reading left for later (S363): a part, by its document and its text's hash, in the
        // context it would be read in, with why. Each reading writes its context's rows afresh.
        "CREATE TABLE reader_deferred (
             doc_id TEXT NOT NULL,
             item TEXT NOT NULL,
             context TEXT NOT NULL,
             start_char INTEGER NOT NULL,
             end_char INTEGER NOT NULL,
             reason TEXT NOT NULL,
             why TEXT NOT NULL,
             priority INTEGER NOT NULL,
             deferred_at INTEGER NOT NULL,
             PRIMARY KEY (doc_id, item, context)
         );",
        // What the last skim's cards stand on besides their passages' text (S390): a card skimmed
        // under any other key is not used.
        "CREATE TABLE reader_key (
             id INTEGER PRIMARY KEY CHECK (id = 1),
             key TEXT NOT NULL
         );",
        // How many skims of a passage failed, under the key it was asked under: after
        // [`crate::found::TRIES_MOST`] it is given up, as the other steps give up a passage, until
        // its text or what it is asked under changes.
        "CREATE TABLE skim_tries (
             chunk_id TEXT NOT NULL,
             item TEXT NOT NULL,
             key TEXT NOT NULL,
             tries INTEGER NOT NULL,
             PRIMARY KEY (chunk_id, item, key)
         );
         CREATE TRIGGER skim_tries_passage_gone AFTER DELETE ON chunk BEGIN
             DELETE FROM skim_tries WHERE chunk_id = old.id;
         END;",
    ],
);

/// The reader's tables arrive after the passages they are kept beside, and the gate's, whose one
/// question the skim asks with its own.
fn migrate(store: &ProjectStore) -> Result<(), cc_store::StoreError> {
    store.migrate(cc_ingest::MIGRATIONS)?;
    store.migrate(crate::MIGRATIONS)?;
    store.migrate(READER_MIGRATIONS)
}

/// The way back (S362): the reader's tables and its trigger are taken away, and the file is as a build
/// from before the reader made it. No source's text, passage, reading or graph is touched.
pub fn forget_reader(store: &ProjectStore) -> Result<(), cc_store::StoreError> {
    for sql in [
        "DROP TRIGGER IF EXISTS skim_card_passage_gone",
        "DROP TABLE IF EXISTS skim_card",
        "DROP TABLE IF EXISTS skim_question",
        "DROP TABLE IF EXISTS reader_deferred",
        "DROP TABLE IF EXISTS reader_key",
        "DROP TRIGGER IF EXISTS skim_tries_passage_gone",
        "DROP TABLE IF EXISTS skim_tries",
        "DELETE FROM store_migration WHERE owner = 'reader'",
    ] {
        store.db().exec(sql, &[])?;
    }
    Ok(())
}

// ---- the lines the skim's answers are read at, in one place (`assumption`, tuned in arc D5) ----

/// At or above this, in thousandths, a passage that looks causal, worth recording or important is
/// read closely.
pub const CLOSELY_AT: u16 = 500;
/// Below this on cause and on worth, and below [`UNIMPORTANT_BELOW`], a passage is low: read last, or
/// put off where a reading puts low passages off.
pub const LOW_BELOW: u16 = 300;
/// Importance below this is low: under about one and a fifth of its three levels.
pub const UNIMPORTANT_BELOW: u16 = 400;
/// At or above this a passage needs its neighbours, a slow reading, or looks like a category nobody
/// has named.
pub const SURE_AT: u16 = 700;

/// The lines above as one stamp: what a skim's answers are read at, and so part of what an answer
/// is reused on (S363).
pub fn lines() -> String {
    format!("skim lines {CLOSELY_AT}/{LOW_BELOW}/{UNIMPORTANT_BELOW}/{SURE_AT}")
}

/// The form of a skim's state ([`skim_state`]): moved when it changes, so cards skimmed on another
/// form are skimmed again.
const SKIM_STATE: &str = "skim state 1";

/// What a card stands on besides its passage's text (S390, S396): the model and its digest, the
/// skim's questions and the form of its state: what the skim is asked, nothing else. Not the chat
/// model's extraction prompt, which it is not asked, nor the lines its scores are read at, which a
/// card's next step is read at again from its scores. A card kept under another key is not used,
/// and its passage is skimmed again.
pub fn skim_key(ontology: &Ontology, model: &str, digest: &str) -> String {
    key_of(&[
        model.to_string(),
        digest.to_string(),
        format!(
            "{:?}{:?}",
            skim_asks(ontology, true),
            skim_asks(ontology, false)
        ),
        SKIM_STATE.to_string(),
    ])
}

/// A card's key before S396, which also held the extraction prompt's version and the lines: a card
/// kept under it is carried over to its key now.
fn old_skim_key(ontology: &Ontology, model: &str, digest: &str) -> String {
    key_of(&[
        model.to_string(),
        digest.to_string(),
        crate::prompt_version(ontology),
        lines(),
        format!(
            "{:?}{:?}",
            skim_asks(ontology, true),
            skim_asks(ontology, false)
        ),
        SKIM_STATE.to_string(),
    ])
}

fn key_of(parts: &[String]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for part in parts {
        h.update(part.as_bytes());
        h.update([0]);
    }
    let mut key = hex::encode(h.finalize());
    key.truncate(16);
    key
}

/// The key of the last skim's cards; none before any skim kept one.
fn current_key(store: &ProjectStore) -> Result<Option<String>, ExtractError> {
    Ok(store
        .db()
        .rows("SELECT key FROM reader_key WHERE id = 1", &[])?
        .first()
        .map(|r| r.text(0).map(str::to_string))
        .transpose()?)
}

/// The most facts supplied to compare a passage with, and the most topics asked about.
const FACTS_MOST: usize = 8;
const TOPICS_MOST: usize = 12;
/// Link types that are bookkeeping, never what a passage is about.
const NOT_TOPICS: [&str; 3] = ["MENTIONED_IN", "SAME_AS", "WEBSITE_OF"];

/// How a question is answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskKind {
    /// A yes or no, as the probability of yes.
    YesNo,
    /// A score on anchored levels, lowest first.
    Levels(Vec<String>),
}

/// One question of the skim's bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkimAsk {
    pub name: String,
    pub kind: AskKind,
    pub instructions: String,
}

/// What the decision model said to a bundle: each answer from 0 to 1 by its question's name (a score
/// as its share of the top level), or that the passage is longer than it reads.
#[derive(Debug, Clone, PartialEq)]
pub enum SkimSaid {
    Answers(BTreeMap<String, f64>),
    TooLong,
}

/// An answer that needs something to compare against: unknown when nothing was supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Known {
    Unknown,
    Scored(u16),
}

impl Known {
    fn at_least(self, line: u16) -> bool {
        matches!(self, Known::Scored(s) if s >= line)
    }
}

/// What a card says to do with its passage, with why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "next", content = "why")]
pub enum Next {
    Closely(String),
    Neighbours(String),
    Deferred(String),
}

impl Next {
    pub fn why(&self) -> &str {
        match self {
            Next::Closely(w) | Next::Neighbours(w) | Next::Deferred(w) => w,
        }
    }

    pub fn is_low(&self) -> bool {
        matches!(self, Next::Deferred(_))
    }
}

/// Who skimmed a passage, under which categories, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkimmedBy {
    pub ontology: String,
    pub model: String,
    pub host: String,
    /// Seconds since 1970; 0 on a card not yet kept.
    #[serde(default)]
    pub at: i64,
    /// What it stands on besides its passage's text ([`skim_key`]); empty on a card kept before.
    #[serde(default)]
    pub key: String,
}

/// A passage's skim card, with the fields the Reader page lists. Every score is in thousandths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkimCard {
    // Where.
    pub chunk_id: String,
    pub doc_id: String,
    /// The source's revision: its file's hash and the reader that parsed it.
    pub revision: String,
    /// The ranges of its document's preview that lie in the passage.
    pub preview: Vec<PreviewRange>,
    // What it is about: a passage may have several topics.
    pub topics: BTreeMap<String, u16>,
    // How it looks.
    pub worth: u16,
    pub causal: u16,
    pub importance: u16,
    pub subject: u16,
    // Against what is known.
    pub new: Known,
    pub contradicts: Known,
    pub gap: Known,
    /// The graph and the categories the three above were asked against; none when nothing was asked.
    pub known_as_of: Option<String>,
    // What next.
    pub neighbours: u16,
    pub unnamed: u16,
    pub deep: u16,
    pub next: Next,
    // Provenance.
    pub by: SkimmedBy,
}

fn permille(v: f64) -> u16 {
    (v.clamp(0.0, 1.0) * 1000.0).round() as u16
}

fn shown(t: u16) -> String {
    format!("{:.2}", f64::from(t) / 1000.0)
}

/// What to do with a passage, from its scores, at the lines above. A passage is low only when it is
/// low on cause, on worth and on importance together and nothing else speaks for it: anything
/// between, or unknown, is read.
pub fn next_of(card: &SkimCard) -> Next {
    let speaks = card.contradicts.at_least(CLOSELY_AT)
        || card.gap.at_least(CLOSELY_AT)
        || card.deep >= SURE_AT
        || card.unnamed >= SURE_AT;
    if card.causal < LOW_BELOW
        && card.worth < LOW_BELOW
        && card.importance < UNIMPORTANT_BELOW
        && !speaks
    {
        return Next::Deferred(format!(
            "the skim scored it low: cause {}, worth recording {}, importance {}",
            shown(card.causal),
            shown(card.worth),
            shown(card.importance)
        ));
    }
    let why = if card.contradicts.at_least(CLOSELY_AT) {
        "it may contradict what is recorded".to_string()
    } else if card.gap.at_least(CLOSELY_AT) {
        "it may close a gap in what is recorded".to_string()
    } else if card.causal >= CLOSELY_AT {
        format!("it looks causal ({})", shown(card.causal))
    } else if card.importance >= CLOSELY_AT {
        format!("it looks important ({})", shown(card.importance))
    } else if card.worth >= CLOSELY_AT {
        format!("it looks worth recording ({})", shown(card.worth))
    } else if card.deep >= SURE_AT {
        "it is dense".to_string()
    } else if card.unnamed >= SURE_AT {
        "it may hold a category nobody has named".to_string()
    } else {
        "the skim was not sure it is low".to_string()
    };
    if card.neighbours >= SURE_AT {
        Next::Neighbours(format!("{why}, and it needs the passages beside it"))
    } else {
        Next::Closely(why)
    }
}

fn humanise(link: &str) -> String {
    link.to_lowercase().replace('_', " ")
}

/// The topics a skim asks about: the project's kinds of link, but for the bookkeeping ones.
pub fn topics(ontology: &Ontology) -> Vec<String> {
    ontology
        .edge_types()
        .filter(|e| !NOT_TOPICS.contains(e))
        .take(TOPICS_MOST)
        .map(str::to_string)
        .collect()
}

fn yes_no(name: &str, instructions: impl Into<String>) -> SkimAsk {
    SkimAsk {
        name: name.to_string(),
        kind: AskKind::YesNo,
        instructions: instructions.into(),
    }
}

/// The three questions that need facts to compare against.
pub fn novelty_asks() -> Vec<SkimAsk> {
    vec![
        yes_no(
            "new",
            "Does the passage state something that is not among the facts already recorded?",
        ),
        yes_no(
            "contradicts",
            "Does the passage contradict one of the facts already recorded?",
        ),
        yes_no(
            "gap",
            "Does the passage give a cause, a date or an outcome that one of the facts already \
             recorded is missing?",
        ),
    ]
}

/// The skim's bundle for one passage: each question with its own criteria, answerable from the state
/// alone; the three about what is known only where facts are supplied.
pub fn skim_asks(ontology: &Ontology, with_facts: bool) -> Vec<SkimAsk> {
    let names: Vec<String> = topics(ontology);
    let mut asks = vec![
        yes_no("worth", crate::GATE_QUESTION),
        yes_no(
            "causal",
            "Does the passage state an event, or evidence that one thing caused, enabled, delayed \
             or prevented another?",
        ),
        SkimAsk {
            name: "importance".into(),
            kind: AskKind::Levels(vec![
                "Boilerplate, a contents list, greetings or formatting only".into(),
                "Background or routine detail".into(),
                "A fact, date, figure or decision that matters".into(),
                "A key event, cause, decision or commitment".into(),
            ]),
            instructions: "How important is the passage to someone mapping what happened in this \
                           folder and why?"
                .into(),
        },
        yes_no(
            "subject",
            "Is the passage about the subject its document and section name, rather than an aside \
             or an unrelated matter?",
        ),
        yes_no(
            "neighbours",
            "Does the passage begin or end in the middle of a point, so that the passage before or \
             after it is needed to understand it?",
        ),
        yes_no(
            "unnamed",
            format!(
                "Does the passage describe a kind of relationship between things that none of \
                 these names fits: {}?",
                names
                    .iter()
                    .map(|n| humanise(n))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
        yes_no(
            "deep",
            "Is the passage dense with several events, causes or figures, or a table, so that it \
             needs a slow and careful reading?",
        ),
    ];
    for name in &names {
        asks.push(yes_no(
            &format!("topic_{name}"),
            format!(
                "Does the passage record a relationship of the kind \"{}\" between two things?",
                humanise(name)
            ),
        ));
    }
    if with_facts {
        asks.extend(novelty_asks());
    }
    asks
}

/// The state a bundle is asked about: the facts supplied, where the passage is, and the passage.
pub fn skim_state(path: &str, heading: Option<&str>, facts: &[String], text: &str) -> String {
    let mut out = String::new();
    if !facts.is_empty() {
        out.push_str("Already recorded:\n");
        for f in facts {
            out.push_str("- ");
            out.push_str(f);
            out.push('\n');
        }
        out.push('\n');
    }
    out.push_str("Document: ");
    out.push_str(path);
    out.push('\n');
    if let Some(h) = heading {
        out.push_str("Section: ");
        out.push_str(h);
        out.push('\n');
    }
    out.push_str("\nPassage:\n");
    out.push_str(text);
    out
}

/// What a skim of `state` ([`skim_state`]) is asked about: its document, section and passage, not
/// the facts recorded so far, so a passage keeps one subject as the map grows (S394).
pub fn skim_subject(state: &str) -> &str {
    state.find("Document: ").map_or(state, |at| &state[at..])
}

/// The facts a passage is compared with: the things the graph already holds that the passage names,
/// each as its kind, its name and its date. Values and documents are no facts.
fn facts_for(graph: &Graph<'_>, text: &str) -> Result<Vec<String>, cc_graph::GraphError> {
    Ok(graph
        .named_in(text, FACTS_MOST * 2)?
        .into_iter()
        .filter(|n| !matches!(n.kind.as_str(), "DOCUMENT" | "DATE" | "AMOUNT"))
        .take(FACTS_MOST)
        .map(|n| match &n.occurred_at {
            Some(when) => format!("{}: {} ({when})", humanise(&n.kind), n.name),
            None => format!("{}: {}", humanise(&n.kind), n.name),
        })
        .collect())
}

/// What the skim did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkimReport {
    /// Passages asked about now, and those whose card already stood.
    pub asked: usize,
    pub already: usize,
    /// Passages whose skim failed after its retries, and those longer than the model reads: no card,
    /// so each is read closely.
    pub failed: usize,
    /// Passages whose skim failed at each of [`crate::found::TRIES_MOST`] skims: no card, and not
    /// asked again until their text or what they are asked under changes.
    pub given_up: usize,
    pub too_long: usize,
    /// Cards whose three answers against what is known were asked again, the graph or the
    /// categories having changed.
    pub novelty_again: usize,
    /// Every passage of the folders' documents.
    pub total: usize,
    /// The skim was stopped before it had asked about every passage.
    pub stopped: bool,
    /// The decision model stopped answering part way (S372): the rest were not asked, and a
    /// passage with no card is put off, never read by the chat model in the skim's place.
    pub lost: bool,
}

/// Who skims, how often a failed request is tried again, and how many requests are out at once.
#[derive(Debug, Clone, Copy)]
pub struct SkimBy<'a> {
    pub model: &'a str,
    /// The model's digest as its host gave it; empty when unknown.
    pub digest: &'a str,
    pub host: &'a str,
    pub retries: u8,
    /// How many passages are asked about at once.
    pub at_once: usize,
    /// Only these documents' passages are skimmed when set: a reading in depth skims the documents
    /// it reads, never the folder (arc F1).
    pub only: Option<&'a BTreeSet<String>>,
    /// Whether a card that stands is asked again what it holds that is new, contradicts or fills a
    /// gap, once what is known has changed: the deep map's reader reads those answers, a reading
    /// in depth does not.
    pub novelty: bool,
}

struct Row {
    chunk: Chunk,
    path: String,
    revision: String,
}

/// One request of a skim: a passage's whole bundle, or the three questions about what is known asked
/// again of a card that stands.
struct Job<'a> {
    row: &'a Row,
    item: String,
    state: String,
    asks: Vec<SkimAsk>,
    again: Option<SkimCard>,
    with_facts: bool,
}

fn folder_passages(store: &ProjectStore) -> Result<Vec<Row>, cc_store::StoreError> {
    let rows = store.db().rows(
        "SELECT c.id, c.doc_id, c.start_char, c.end_char, c.text, d.path, d.sha256,
                COALESCE(d.reader, 1)
         FROM chunk c JOIN document d ON d.id = c.doc_id
         WHERE d.origin <> ?1 ORDER BY d.path, c.seq",
        &[Val::from(cc_ingest::FETCHED)],
    )?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        out.push(Row {
            chunk: Chunk {
                id: r.text(0)?.to_string(),
                doc_id: r.text(1)?.to_string(),
                start: r.int(2)? as usize,
                end: r.int(3)? as usize,
                text: r.text(4)?.to_string(),
                heading: None,
            },
            path: r.text(5)?.to_string(),
            revision: format!("{}:{}", r.text(6)?, r.int(7)?),
        });
    }
    Ok(out)
}

/// The stamp of what a passage is compared with: the graph's content and the categories.
pub fn known_stamp(store: &ProjectStore, ontology: &Ontology) -> Result<String, ExtractError> {
    Ok(format!(
        "{}:{}",
        Graph::with_ontology(store, ontology.clone())?.fingerprint()?,
        crate::prompt_version(ontology)
    ))
}

fn put_card(store: &ProjectStore, card: &SkimCard, item: &str) -> Result<(), ExtractError> {
    store.db().exec(
        "INSERT OR REPLACE INTO skim_card
             (chunk_id, doc_id, revision, item, card, model, host, ontology, skimmed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, unixepoch())",
        &[
            card.chunk_id.as_str().into(),
            card.doc_id.as_str().into(),
            card.revision.as_str().into(),
            item.into(),
            serde_json::to_string(card)
                .expect("a card is plain data")
                .into(),
            card.by.model.as_str().into(),
            card.by.host.as_str().into(),
            card.by.ontology.as_str().into(),
        ],
    )?;
    // The worth question is one of the skim's (ADR 0126): its answer is kept for the person's
    // labels to draw a line over, which nothing acts on at mapping (S381).
    crate::gate::keep_worth(
        store,
        &card.chunk_id,
        &card.by.model,
        f64::from(card.worth) / 1000.0,
        item,
    )?;
    Ok(())
}

/// The cards that stand: each for a passage whose text is still the one it was written on, kept
/// under the last skim's key (S390). Of one document, or of every one.
pub fn cards(store: &ProjectStore, doc_id: Option<&str>) -> Result<Vec<SkimCard>, ExtractError> {
    migrate(store)?;
    let key = current_key(store)?;
    let rows = store.db().rows(
        "SELECT k.card, k.item, c.text, k.skimmed_at FROM skim_card k
         JOIN chunk c ON c.id = k.chunk_id
         WHERE ?1 IS NULL OR k.doc_id = ?1 ORDER BY c.doc_id, c.seq",
        &[doc_id.map_or(Val::Null, Val::from)],
    )?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        if passage_item(r.text(2)?) != r.text(1)? {
            continue;
        }
        if let Ok(mut card) = serde_json::from_str::<SkimCard>(r.text(0)?) {
            if key.as_ref().is_some_and(|k| *k != card.by.key) {
                continue;
            }
            card.by.at = r.int(3)?;
            // Its next step is read from its scores at the lines in force (S396).
            card.next = next_of(&card);
            out.push(card);
        }
    }
    Ok(out)
}

/// What a passage scored for one question, kept apart from its card and reused only for that question.
pub fn relevance_for(
    store: &ProjectStore,
    chunk_id: &str,
    question: &str,
) -> Result<Option<u16>, ExtractError> {
    migrate(store)?;
    let rows = store.db().rows(
        "SELECT relevance FROM skim_question WHERE chunk_id = ?1 AND question = ?2",
        &[chunk_id.into(), passage_item(question).into()],
    )?;
    Ok(match rows.first() {
        Some(r) => Some(u16::try_from(r.int(0)?).unwrap_or(1000).min(1000)),
        None => None,
    })
}

/// Keeps what a passage scored for one question.
pub fn keep_relevance(
    store: &ProjectStore,
    chunk_id: &str,
    question: &str,
    relevance: f64,
    model: &str,
) -> Result<(), ExtractError> {
    migrate(store)?;
    store.db().exec(
        "INSERT OR REPLACE INTO skim_question (chunk_id, question, relevance, model, asked_at)
         VALUES (?1, ?2, ?3, ?4, unixepoch())",
        &[
            chunk_id.into(),
            passage_item(question).into(),
            Val::Int(i64::from(permille(relevance))),
            model.into(),
        ],
    )?;
    Ok(())
}

fn known(answers: &BTreeMap<String, f64>, name: &str) -> Known {
    answers
        .get(name)
        .map_or(Known::Unknown, |v| Known::Scored(permille(*v)))
}

/// Skims every passage of the folders' documents that has no card for its text, this model and these
/// categories: one request a passage, each tried again up to `by.retries` times when it fails. A
/// passage of a document in `unread` whose card was asked against another graph or other categories
/// is asked the three questions about what is known again, alone. Up to `by.at_once` requests are out
/// at once, and `stop` is asked before each. A page read from the web is none of the folders', and is not skimmed.
pub async fn skim(
    store: &ProjectStore,
    ontology: &Ontology,
    by: SkimBy<'_>,
    unread: &BTreeSet<String>,
    ask: impl AsyncFn(&str, &[SkimAsk], &str) -> Result<SkimSaid, Entry>,
    mut progress: impl FnMut(usize, usize),
    stop: &dyn Fn() -> bool,
) -> Result<SkimReport, ExtractError> {
    migrate(store)?;
    let graph = Graph::with_ontology(store, ontology.clone())?;
    let stamp = known_stamp(store, ontology)?;
    let version = crate::prompt_version(ontology);
    let key = skim_key(ontology, by.model, by.digest);
    // A card kept under its key before S396 stands under its key now, its next step read again.
    let old = old_skim_key(ontology, by.model, by.digest);
    for r in store
        .db()
        .rows("SELECT card, item FROM skim_card", &[])?
        .iter()
    {
        if let Ok(mut card) = serde_json::from_str::<SkimCard>(r.text(0)?)
            && card.by.key == old
        {
            card.by.key = key.clone();
            card.next = next_of(&card);
            // When it was skimmed stays as it was.
            store.db().exec(
                "UPDATE skim_card SET card = ?1 WHERE chunk_id = ?2 AND item = ?3",
                &[
                    serde_json::to_string(&card)
                        .expect("a card is plain data")
                        .into(),
                    card.chunk_id.as_str().into(),
                    r.text(1)?.into(),
                ],
            )?;
        }
    }
    store.db().exec(
        "INSERT OR REPLACE INTO reader_key (id, key) VALUES (1, ?1)",
        &[key.as_str().into()],
    )?;
    let mut passages = folder_passages(store)?;
    if let Some(only) = by.only {
        passages.retain(|r| only.contains(&r.chunk.doc_id));
    }
    let mut standing: BTreeMap<String, (SkimCard, String)> = BTreeMap::new();
    for r in store
        .db()
        .rows("SELECT card, item FROM skim_card", &[])?
        .iter()
    {
        if let Ok(card) = serde_json::from_str::<SkimCard>(r.text(0)?) {
            standing.insert(card.chunk_id.clone(), (card, r.text(1)?.to_string()));
        }
    }
    let mut previews: BTreeMap<String, cc_ingest::Preview> = BTreeMap::new();
    let mut headings: BTreeMap<String, cc_ingest::Headings> = BTreeMap::new();
    let mut report = SkimReport {
        total: passages.len(),
        ..SkimReport::default()
    };
    // What there is to ask, worked out first: a whole bundle for a passage with no card that stands,
    // or the three questions about what is known for a card asked against another graph.
    let mut jobs: Vec<Job<'_>> = Vec::new();
    for row in &passages {
        let c = &row.chunk;
        let item = passage_item(&c.text);
        let stands = standing
            .get(&c.id)
            .filter(|(card, kept)| *kept == item && card.by.key == key);
        if let Some((card, _)) = stands {
            report.already += 1;
            // What it scored against what is known is never reused once that has changed: asked
            // again, alone, for a passage still to be read.
            if !by.novelty
                || card.known_as_of.as_deref() == Some(stamp.as_str())
                || !unread.contains(&c.doc_id)
            {
                continue;
            }
            let facts = facts_for(&graph, &c.text)?;
            if facts.is_empty() {
                if card.known_as_of.is_some() {
                    let mut card = card.clone();
                    (card.new, card.contradicts, card.gap) =
                        (Known::Unknown, Known::Unknown, Known::Unknown);
                    card.known_as_of = None;
                    card.next = next_of(&card);
                    put_card(store, &card, &item)?;
                }
                continue;
            }
            jobs.push(Job {
                row,
                item,
                state: skim_state(&row.path, None, &facts, &c.text),
                asks: novelty_asks(),
                again: Some(card.clone()),
                with_facts: true,
            });
            continue;
        }
        if skim_tries(store, &c.id, &item, &key)? >= crate::found::TRIES_MOST {
            report.given_up += 1;
            continue;
        }
        if !previews.contains_key(&c.doc_id) {
            let text = cc_ingest::parsed(store, &c.doc_id)?
                .map(|p| p.text)
                .unwrap_or_default();
            previews.insert(c.doc_id.clone(), cc_ingest::preview(&text));
            headings.insert(c.doc_id.clone(), cc_ingest::Headings::of(&text));
        }
        let heading = headings.get(&c.doc_id).and_then(|h| h.path_at(c.start));
        let facts = facts_for(&graph, &c.text)?;
        jobs.push(Job {
            row,
            item,
            state: skim_state(&row.path, heading.as_deref(), &facts, &c.text),
            asks: skim_asks(ontology, !facts.is_empty()),
            again: None,
            with_facts: !facts.is_empty(),
        });
    }
    // Asked with its retries, a stop asked before each request: the answers, too long, the failure
    // that outlasted the retries, or nothing once stopped.
    // Once the decision model is said to have stopped answering, nothing more is asked (S372).
    let away: std::cell::RefCell<Option<Entry>> = std::cell::RefCell::new(None);
    let asked = async |job: &Job<'_>| -> Option<Result<SkimSaid, Entry>> {
        let mut tries = 0;
        loop {
            if stop() {
                return None;
            }
            if let Some(e) = away.borrow().clone() {
                return Some(Err(e));
            }
            match ask(&job.state, &job.asks, &job.row.revision).await {
                Ok(said) => return Some(Ok(said)),
                Err(e) if crate::asking_ends(&e).is_some() => {
                    *away.borrow_mut() = Some(e.clone());
                    return Some(Err(e));
                }
                Err(e) if tries >= by.retries => return Some(Err(e)),
                Err(_) => tries += 1,
            }
        }
    };
    let total = jobs.len();
    let mut answers = std::pin::pin!(futures_util::StreamExt::buffered(
        futures_util::stream::iter(jobs.iter().map(|job| {
            let asked = &asked;
            async move { (job, asked(job).await) }
        })),
        by.at_once.max(1),
    ));
    let mut done = 0;
    let mut failed_now: Vec<(String, String)> = Vec::new();
    progress(done, total);
    // Nothing in this loop awaits another request: while it runs, the answers not yet read hold
    // their places on the host's queue (crate::found::SIDE_BY_SIDE says why).
    while let Some((job, said)) = futures_util::StreamExt::next(&mut answers).await {
        done += 1;
        progress(done, total);
        let c = &job.row.chunk;
        let a = match said {
            None => {
                report.stopped = true;
                continue;
            }
            Some(Ok(SkimSaid::Answers(a))) => a,
            Some(Ok(SkimSaid::TooLong)) if job.again.is_none() => {
                report.too_long += 1;
                continue;
            }
            Some(Err(e)) if crate::asking_ends(&e).is_some() => {
                report.lost = true;
                if job.again.is_none() {
                    report.failed += 1;
                }
                continue;
            }
            Some(Err(_)) if job.again.is_none() => {
                report.failed += 1;
                // A failure a Stop made is no try of the passage.
                if !stop() {
                    failed_now.push((c.id.clone(), job.item.clone()));
                }
                continue;
            }
            // The three questions asked again and not answered: the card stands as it was.
            Some(_) => continue,
        };
        // Every question asked is answered, or the reply is no card: a missing answer is a failure.
        if job.asks.iter().any(|q| !a.contains_key(&q.name)) {
            if job.again.is_none() {
                report.failed += 1;
                failed_now.push((c.id.clone(), job.item.clone()));
            }
            continue;
        }
        let score = |name: &str| permille(a.get(name).copied().unwrap_or(0.0));
        let mut card = match &job.again {
            Some(card) => {
                report.novelty_again += 1;
                card.clone()
            }
            None => {
                report.asked += 1;
                SkimCard {
                    chunk_id: c.id.clone(),
                    doc_id: c.doc_id.clone(),
                    revision: job.row.revision.clone(),
                    preview: previews
                        .get(&c.doc_id)
                        .map(|p| p.within(c.start, c.end).cloned().collect())
                        .unwrap_or_default(),
                    topics: topics(ontology)
                        .into_iter()
                        .map(|t| {
                            let s = score(&format!("topic_{t}"));
                            (t, s)
                        })
                        .collect(),
                    worth: score("worth"),
                    causal: score("causal"),
                    importance: score("importance"),
                    subject: score("subject"),
                    new: Known::Unknown,
                    contradicts: Known::Unknown,
                    gap: Known::Unknown,
                    known_as_of: None,
                    neighbours: score("neighbours"),
                    unnamed: score("unnamed"),
                    deep: score("deep"),
                    next: Next::Closely(String::new()),
                    by: SkimmedBy {
                        ontology: version.clone(),
                        model: by.model.to_string(),
                        host: by.host.to_string(),
                        at: 0,
                        key: key.clone(),
                    },
                }
            }
        };
        if job.with_facts {
            card.new = known(&a, "new");
            card.contradicts = known(&a, "contradicts");
            card.gap = known(&a, "gap");
            card.known_as_of = Some(stamp.clone());
        }
        card.next = next_of(&card);
        put_card(store, &card, &job.item)?;
    }
    // A failed skim counts towards giving its passage up, as the other steps' tries do; not where
    // the decision model then stopped answering, as its going away is the likely reason they failed.
    if !report.lost {
        for (chunk_id, item) in &failed_now {
            skim_failed(store, chunk_id, item, &key)?;
        }
    }
    Ok(report)
}

/// How many skims of a passage failed under `key`.
fn skim_tries(
    store: &ProjectStore,
    chunk_id: &str,
    item: &str,
    key: &str,
) -> Result<i64, cc_store::StoreError> {
    store
        .db()
        .rows(
            "SELECT tries FROM skim_tries WHERE chunk_id = ? AND item = ? AND key = ?",
            &[chunk_id.into(), item.into(), key.into()],
        )?
        .first()
        .map_or(Ok(0), |r| r.int(0))
}

/// One more failed skim of a passage under `key`.
fn skim_failed(
    store: &ProjectStore,
    chunk_id: &str,
    item: &str,
    key: &str,
) -> Result<(), cc_store::StoreError> {
    store.db().exec(
        "INSERT INTO skim_tries (chunk_id, item, key, tries) VALUES (?, ?, ?, 1)
         ON CONFLICT (chunk_id, item, key) DO UPDATE SET tries = tries + 1",
        &[chunk_id.into(), item.into(), key.into()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
