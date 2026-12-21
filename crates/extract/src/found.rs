//! Things found by code and System One (S405, the inversion's arc I2): a map's things with no chat
//! reading, so the focus step has something to pair on a cold folder.
//!
//! - **Code finds the candidates.** In a passage, by rule: dates and amounts by their pattern; runs
//!   of capitalised words, a sentence's opening word not one of them alone; and, in one sentence,
//!   the clauses either side of a word of cause or time ("X because Y", "after Y, X"). The known
//!   things a passage names need no finding: the focus step takes them from the graph.
//! - **System One types them**, every candidate of a passage in one request: one of the base kinds,
//!   or not a thing of its own. A date or an amount is typed by its rule, asking nothing. Locate is
//!   not asked to list things: asked live for "each event the passage reports" it found none, so it
//!   is kept for the words that state a link, where the focus step asks it.
//! - **Code writes what is kept**, each thing with its exact words as evidence, under a part of its
//!   own: a passage whose text changes, or whose document goes, takes back what was found in it.
//! - **Once a passage and version, and bounded.** A passage is looked at once for its text, the
//!   questions as worded, the ontology and the model; one whose request fails is tried again at the
//!   next map, up to [`TRIES_MOST`] times.
//!
//! The crate asks through closures and holds no model's name.

use crate::causes::Halt;
use crate::focus::{FocusAnswer, FocusAsk, FocusKind, FocusSaid, said_once};
use crate::gate::passage_item;
use crate::step::ExtractError;
use cc_catalogue::Entry;
use cc_graph::{Graph, NewEvidence, NewNode, Ontology};
use cc_ingest::Chunk;
use cc_store::{Migrations, ProjectStore};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// The passages looked at, by document, passage and version: what was found, or that it failed.
pub const FOUND_MIGRATIONS: Migrations = (
    "found",
    &["CREATE TABLE found_passage (
        doc_id TEXT NOT NULL,
        item TEXT NOT NULL,
        version TEXT NOT NULL,
        outcome TEXT NOT NULL CHECK (outcome IN ('done', 'failed')),
        attempts INTEGER NOT NULL DEFAULT 0,
        things INTEGER NOT NULL DEFAULT 0,
        problem TEXT,
        found_at TEXT NOT NULL DEFAULT (datetime('now')),
        PRIMARY KEY (doc_id, item, version)
    );"],
);

/// How sure System One must be of a candidate's kind for it to be written (`assumption`: the line
/// the decision model's typing cleared by far in the live probe of 15 December 2026, where an event
/// was typed at 0.90).
pub const TYPED_AT: f64 = 0.6;
/// The most candidates of one passage put to the decision model, in the order they come
/// (`assumption`): the interface takes 64 questions a request.
pub const CANDIDATES_A_PASSAGE_MOST: usize = 24;
/// The longest candidate kept, in characters: a clause longer than this names nothing well.
pub const NAME_CHARS_MOST: usize = 120;
/// How often a passage is tried before it is left alone under a version.
pub const TRIES_MOST: i64 = 3;
/// The most passages one map asks about (`assumption`: at about half a second a request, one at a
/// time, the step fits a few minutes); the rest wait for the next map, and the map says so.
pub const PASSAGES_A_MAP_MOST: usize = 400;
/// The rules that find candidates and the questions as worded: a change to either asks every
/// passage again, and what an older version found is taken back. 2: a heading's first word alone.
/// 3: words of consequence after a comma or a semicolon ("X, so Y"). 4: clauses of time alone (S426).
/// 5: months cut short ("6 Feb") and named in full, a possessive loses its ending, a pronoun is no name (S427).
const WORDING: &str = "found-6";

/// Words of cause or time that join two clauses of one sentence, longest first so "because of" is
/// found before "because". Shared with the focus step's signals in spirit, not by list: these split
/// a sentence, those rank a pair.
const JOINS: &[&str] = &[
    "as a result of",
    "which led to",
    "which meant",
    "because of",
    "resulted in",
    "owing to",
    "which let",
    "meant that",
    "led to",
    "leading to",
    "due to",
    "because",
    "caused",
    "following",
    "after",
    "before",
    "so that",
    "prevented",
    "delayed",
    "enabled",
];

/// The joins of time alone: what an event came before or after.
const TIME_JOINS: &[&str] = &["following", "after", "before"];

/// Which joins part a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Joins {
    All,
    Time,
}

/// Words of consequence that join two clauses only straight after a comma or a semicolon (S419): "The
/// supplier raised its prices, so the order was cut". Anywhere else they join nothing: "so far", "and
/// so on", a "therefore" whose cause is the sentence before. Looked for after [`JOINS`], so "as a
/// result of" is found as the join it is.
const JOINS_AFTER_A_BREAK: &[&str] = &[
    "which is why",
    "as a result",
    "consequently",
    "therefore",
    "hence",
    "thus",
    "so",
];

/// Words after "so" that make it no join even straight after a comma: "so far", "so called", "so forth"
/// (S419); "so to speak" and "so long as" are matched whole ([`SO_NO_JOIN_PHRASES`]). "So many
/// customers left" and "so long queues formed" are consequences, so are kept.
const SO_NO_JOIN_BEFORE: &[&str] = &["far", "called", "forth"];

/// The two words after "so" that make it no join, matched whole: "so to speak", "so long as".
const SO_NO_JOIN_PHRASES: &[[&str; 2]] = &[["to", "speak"], ["long", "as"]];

/// Words that open a sentence and name nothing: a capitalised run that starts with one loses it.
const OPENERS: &[&str] = &[
    "a",
    "after",
    "also",
    "an",
    "and",
    "as",
    "at",
    "because",
    "before",
    "but",
    "by",
    "during",
    "following",
    "for",
    "from",
    "he",
    "her",
    "his",
    "however",
    "if",
    "in",
    "it",
    "its",
    "meanwhile",
    "on",
    "once",
    "our",
    "she",
    "since",
    "so",
    "that",
    "the",
    "their",
    "then",
    "these",
    "they",
    "this",
    "those",
    "to",
    "under",
    "until",
    "we",
    "when",
    "where",
    "while",
    "with",
    "yet",
];

/// Small words a name may hold between capitalised words ("Bank of England").
const NAME_JOINERS: &[&str] = &[
    "of", "and", "for", "the", "de", "van", "von", "da", "la", "le",
];

/// Words a clause loses at its start: they join it to the sentence, they are not what it names.
const CLAUSE_LEADS: &[&str] = &["and", "but", "then", "that", "which", "so", "this", "also"];

const MONTHS: &[&str] = &[
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    // Cut short, as a log or a table writes them (S427).
    "jan",
    "feb",
    "mar",
    "apr",
    "jun",
    "jul",
    "aug",
    "sep",
    "sept",
    "oct",
    "nov",
    "dec",
];

/// Words that stand for someone and name no one, alone or with an ending ("I'd", "We've").
const PRONOUNS: &[&str] = &[
    "i", "you", "he", "she", "it", "we", "they", "me", "us", "my", "our",
];

/// Words before a month alone that make it a date ("in May"): never "May" as a name.
const DATE_LEADS: &[&str] = &[
    "in", "on", "by", "until", "from", "since", "during", "before", "after",
];

const AMOUNT_WORDS: &[&str] = &[
    "pounds", "euros", "dollars", "per cent", "percent", "million", "billion",
];

/// How a candidate was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    Date,
    Amount,
    Name,
    Clause,
}

/// A candidate thing of a passage: where its words lie, in characters of the passage, and how it
/// was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub rule: Rule,
}

/// The kinds System One may give a candidate, as the request's options: each option's key, what
/// it means, and the base type it writes.
const KINDS: &[(&str, &str, &str)] = &[
    ("event", "something that happened or was done", "EVENT"),
    ("person", "a person", "PERSON"),
    (
        "organisation",
        "an organisation, a group or a company",
        "ORGANISATION",
    ),
    ("place", "a place", "PLACE"),
    ("claim", "something said to be true", "CLAIM"),
    ("issue", "a problem or a question raised", "ISSUE"),
    ("task", "something to be done", "TASK"),
    (
        "none",
        "not a thing of its own: only part of something else, or a word",
        "",
    ),
];

/// What the step did, for the map's report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundReport {
    /// Passages looked at, and of those the ones code found no candidate in.
    pub passages: usize,
    pub no_candidates: usize,
    /// Candidates put to the decision model, and those typed by rule.
    pub asked: usize,
    pub by_rule: usize,
    /// Things written, and candidates not kept: typed as no thing, or not surely enough.
    pub written: usize,
    pub not_kept: usize,
    /// Passages whose request failed; they are tried again at the next map.
    pub failed: usize,
    /// Passages left for the next map: after a stop or a failure that ends the step.
    pub left: usize,
    /// Why the pass ended early, in the person's words.
    pub ended: Option<String>,
}

impl FoundReport {
    /// The report in the person's words; none when the step had nothing to look at.
    pub fn words(&self) -> Option<String> {
        if self.passages == 0 && self.left == 0 && self.ended.is_none() {
            return None;
        }
        let mut w = format!(
            "Things found by code and the decision model: {} looked at, {} written.",
            plural(self.passages, "passage", "passages"),
            plural(self.written, "thing", "things"),
        );
        if self.failed > 0 {
            w.push_str(&format!(
                " {} could not be asked about and will be tried at the next map.",
                plural(self.failed, "passage", "passages")
            ));
        }
        if let Some(why) = &self.ended {
            w.push_str(&format!(" The step ended early: {why}."));
        }
        if self.left > 0 {
            w.push_str(&format!(
                " {} for the next map.",
                if self.left == 1 {
                    "1 passage waits".to_string()
                } else {
                    format!("{} passages wait", self.left)
                }
            ));
        }
        Some(w)
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The version a passage's finding is kept under: the rules and the questions as worded, the
/// ontology, and the model that typed it.
pub fn found_version(under: &str, model: &str) -> String {
    found_version_of(WORDING, under, model)
}

/// The same for the questions and rules `worded` names: the causes step keeps what it finds in the
/// same records (S426).
pub(crate) fn found_version_of(worded: &str, under: &str, model: &str) -> String {
    let mut h = Sha256::new();
    h.update(format!("{worded}|{under}|{model}").as_bytes());
    let mut d = hex::encode(h.finalize());
    d.truncate(16);
    format!("{worded}:{d}")
}

/// Records a stretch of a document as read for its causes (S426), with how many of its statements
/// report anything, or why its requests failed.
pub(crate) fn record_stretch(
    store: &ProjectStore,
    of: (&str, &str, &str),
    read: Result<usize, &str>,
) -> Result<(), ExtractError> {
    store.migrate(FOUND_MIGRATIONS)?;
    record(
        store,
        of,
        read.is_ok(),
        *read.as_ref().unwrap_or(&0),
        read.err(),
    )
}

/// The part what was found in a passage is written under: the graph takes it back when the part is
/// no longer current.
pub fn part_of(item: &str, version: &str) -> String {
    format!("found:{item}:{version}")
}

/// The parts that hold up the things found in a document's passages, for those whose text is among
/// `passages`: handed to the graph beside the readings' own parts.
pub fn standing_parts(
    store: &ProjectStore,
    doc_id: &str,
    passages: &[Chunk],
) -> Result<Vec<String>, ExtractError> {
    store.migrate(FOUND_MIGRATIONS)?;
    let mut items: BTreeSet<String> = passages.iter().map(|c| passage_item(&c.text)).collect();
    items.extend(crate::causes::items_of(store, doc_id)?);
    let mut out = Vec::new();
    for r in &store.db().rows(
        "SELECT item, version FROM found_passage WHERE doc_id = ? AND outcome = 'done'",
        &[doc_id.into()],
    )? {
        let item = r.text(0)?;
        if items.contains(item) {
            out.push(part_of(item, r.text(1)?));
        }
    }
    Ok(out)
}

/// The passages of `passages` the chat model is left to read (S406): those the skim found likely
/// to state a relationship, whose finding is done under `version`, and in which code and the
/// decision model found fewer than two things to pair. A passage whose request failed, or that no
/// finding has looked at, is never one: nothing goes to the chat model in System One's place. Nor is
/// one System One read for its causes under `causes` and found statements in (S426): what it says
/// of causes is then known, and no chat model is asked for more.
pub fn left_over(
    store: &ProjectStore,
    ontology: &Ontology,
    passages: &[Chunk],
    version: &str,
    causes: Option<&str>,
) -> Result<Vec<Chunk>, ExtractError> {
    store.migrate(FOUND_MIGRATIONS)?;
    let likely: BTreeSet<String> = crate::reader::cards(store, None)?
        .into_iter()
        .filter(crate::focus::likely)
        .map(|c| c.chunk_id)
        .collect();
    let graph = Graph::with_ontology(store, ontology.clone())?;
    let mut read = CausesRead::under(store, causes);
    let mut out = Vec::new();
    for chunk in passages {
        if !likely.contains(&chunk.id) {
            continue;
        }
        let (done, _) = looked_at(store, &chunk.doc_id, &passage_item(&chunk.text), version)?;
        if done
            && matches!(read.of(chunk)?, None | Some(Causes::Nothing))
            && crate::focus::things_in(&graph, chunk)?.len() < 2
        {
            out.push(chunk.clone());
        }
    }
    Ok(out)
}

/// How far System One has come with a passage's causes (S426), over the stretches that hold it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Causes {
    /// Read, with statements that report something: what it says of causes is known.
    Told,
    /// Read, and nothing in it reports anything.
    Nothing,
    /// Not read yet, with tries left.
    Waiting,
    /// Its requests failed at every try.
    Failed,
}

/// The causes of each passage, as far as they are read under `version`; none where the causes step
/// does not run. One document's stretches are worked out once.
struct CausesRead<'a> {
    store: &'a ProjectStore,
    version: Option<&'a str>,
    docs: BTreeMap<String, Vec<(usize, usize, Causes)>>,
}

impl<'a> CausesRead<'a> {
    fn under(store: &'a ProjectStore, version: Option<&'a str>) -> Self {
        Self {
            store,
            version,
            docs: BTreeMap::new(),
        }
    }

    fn of(&mut self, chunk: &Chunk) -> Result<Option<Causes>, ExtractError> {
        let Some(version) = self.version else {
            return Ok(None);
        };
        if !self.docs.contains_key(&chunk.doc_id) {
            let mut known = Vec::new();
            for s in crate::causes::of_document(self.store, &chunk.doc_id)? {
                let item = s.item();
                let (done, attempts) = looked_at(self.store, &chunk.doc_id, &item, version)?;
                let how = if done {
                    let rows = self.store.db().rows(
                        "SELECT things FROM found_passage
                         WHERE doc_id = ? AND item = ? AND version = ?",
                        &[
                            chunk.doc_id.as_str().into(),
                            item.as_str().into(),
                            version.into(),
                        ],
                    )?;
                    match rows.first().map(|r| r.int(0)).transpose()? {
                        Some(n) if n > 0 => Causes::Told,
                        _ => Causes::Nothing,
                    }
                } else if attempts >= TRIES_MOST {
                    Causes::Failed
                } else {
                    Causes::Waiting
                };
                known.push((s.start, s.end, how));
            }
            self.docs.insert(chunk.doc_id.clone(), known);
        }
        let over: Vec<Causes> = self.docs[&chunk.doc_id]
            .iter()
            .filter(|(start, end, _)| *start < chunk.end && chunk.start < *end)
            .map(|(_, _, how)| *how)
            .collect();
        Ok([
            Causes::Waiting,
            Causes::Failed,
            Causes::Told,
            Causes::Nothing,
        ]
        .into_iter()
        .find(|how| over.contains(how)))
    }
}

/// The passages of `passages` code and the decision model have not yet looked at under `version`:
/// never tried, or tried and failed with tries left (S406), for things or, under `causes`, for what
/// led to what (S426). A part holding one waits for them.
pub fn waiting(
    store: &ProjectStore,
    passages: &[Chunk],
    version: &str,
    causes: Option<&str>,
) -> Result<Vec<Chunk>, ExtractError> {
    store.migrate(FOUND_MIGRATIONS)?;
    let mut read = CausesRead::under(store, causes);
    let mut out = Vec::new();
    for chunk in passages {
        let (done, attempts) =
            looked_at(store, &chunk.doc_id, &passage_item(&chunk.text), version)?;
        if (!done && attempts < TRIES_MOST) || read.of(chunk)? == Some(Causes::Waiting) {
            out.push(chunk.clone());
        }
    }
    Ok(out)
}

/// How far a map's passages have come (S410), for the map's report and the person: each passage of
/// the folders counted once, under the first of these that holds for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Backlog {
    /// The passages indexed by words (and by meaning, where search by meaning is on): every one.
    pub indexed: usize,
    /// Those System One's skim holds a card for.
    pub skimmed: usize,
    /// Those code and the decision model looked at for things, and so for links.
    pub enriched: usize,
    /// Those whose request failed at every try.
    pub failed: usize,
    /// Those not looked at that lie in a part the reader put off, kept for a later map.
    pub put_off: usize,
    /// Those not yet looked at otherwise: the decision model away, a stop, or the step's cap.
    pub waiting: usize,
    /// Of those looked at, the ones left over for a chat model to read where none is set up.
    pub for_chat: usize,
}

impl Backlog {
    /// The backlog in the person's words.
    pub fn words(&self) -> String {
        let mut w = format!(
            "Passages: {} indexed, {} skimmed, {} looked at for things and links",
            self.indexed, self.skimmed, self.enriched
        );
        if self.for_chat > 0 {
            w.push_str(&format!(
                " ({} of them left over for a chat model to read, and none is set up)",
                self.for_chat
            ));
        }
        if self.put_off > 0 {
            w.push_str(&format!(", {} put off for a later map", self.put_off));
        }
        if self.waiting > 0 {
            w.push_str(&format!(", {} waiting to be looked at", self.waiting));
        }
        if self.failed > 0 {
            w.push_str(&format!(", {} failed at every try", self.failed));
        }
        w.push('.');
        w
    }
}

/// The backlog of `passages`: looked at under `version`, and for causes under the version beside it
/// (S426), none where no decision model types things; put off where a part in `put_off` (by document and range) holds a passage not looked at.
pub fn backlog(
    store: &ProjectStore,
    passages: &[Chunk],
    (version, causes): (Option<&str>, Option<&str>),
    put_off: &[(String, usize, usize)],
) -> Result<Backlog, ExtractError> {
    store.migrate(FOUND_MIGRATIONS)?;
    let carded: BTreeSet<String> = crate::reader::cards(store, None)?
        .into_iter()
        .map(|c| c.chunk_id)
        .collect();
    let mut read = CausesRead::under(store, causes);
    let mut b = Backlog {
        indexed: passages.len(),
        ..Backlog::default()
    };
    for c in passages {
        if carded.contains(&c.id) {
            b.skimmed += 1;
        }
        let (done, attempts) = match version {
            Some(v) => looked_at(store, &c.doc_id, &passage_item(&c.text), v)?,
            None => (false, 0),
        };
        let read = read.of(c)?;
        if done && !matches!(read, Some(Causes::Waiting | Causes::Failed)) {
            b.enriched += 1;
        } else if attempts >= TRIES_MOST || (done && read == Some(Causes::Failed)) {
            b.failed += 1;
        } else if put_off
            .iter()
            .any(|(d, s, e)| *d == c.doc_id && c.start >= *s && c.end <= *e)
        {
            b.put_off += 1;
        } else {
            b.waiting += 1;
        }
    }
    Ok(b)
}

/// What the versions of this step's records begin with, and of the causes step's kept beside them,
/// whatever the wording's number: a record kept under an earlier wording or build stands until
/// the passage is looked at again.
const FOUND: &str = "found-";
const CAUSES: &str = "causes-";

/// Where the folders' passages stand (S446), whatever build of the decision model read them and
/// with no model asked: each passage counted once, as read closely, failed, put off or waiting,
/// the first that holds for it. `skimmed` is counted beside them: a skimmed passage is also one of
/// the four.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    pub passages: usize,
    /// Those System One's skim holds a card for.
    pub skimmed: usize,
    /// Those read closely: looked at for things by code and the decision model and, where it
    /// reads causes, read for those too, with the records still standing; or lying in a part the
    /// chat model read.
    pub read: usize,
    /// Those not read whose request, for things or for causes, failed at every try.
    pub failed: usize,
    /// Those not read that lie in a part the reader put off, by the reason's key, the most first.
    pub put_off: Vec<(String, usize)>,
    /// Those not read otherwise.
    pub waiting: usize,
}

/// Ranges of a document's text, each by its first character and the one after its last.
pub type Ranges = Vec<(usize, usize)>;

/// [`Standing`] for `passages`, counted as [`backlog`] counts them, under any build: `causes` says
/// whether the decision model reads causes apart, so a passage whose causes wait or failed is not
/// read; `parts_read` gives the ranges of the parts of a document the chat model read
/// ([`crate::PartsRead`]), asked once a document and only for one holding a passage the decision
/// model's records do not show as read; `put_off` holds the parts the reader keeps for a later map.
pub fn standing(
    store: &ProjectStore,
    passages: &[Chunk],
    causes: bool,
    parts_read: &dyn Fn(&str) -> Result<Ranges, ExtractError>,
    put_off: &[crate::reader::queue::Kept],
) -> Result<Standing, ExtractError> {
    store.migrate(FOUND_MIGRATIONS)?;
    let carded: BTreeSet<String> = crate::reader::cards(store, None)?
        .into_iter()
        .map(|c| c.chunk_id)
        .collect();
    // The records of each passage, and of each stretch read for causes, under any version of the
    // two steps, read once: whether one is done, with what it found, and the most tries of one
    // that failed.
    let mut looked: BTreeMap<(String, String), (bool, i64, i64)> = BTreeMap::new();
    for r in &store.db().rows(
        "SELECT doc_id, item, outcome, attempts, things FROM found_passage
         WHERE version LIKE ?1 OR version LIKE ?2",
        &[format!("{FOUND}%").into(), format!("{CAUSES}%").into()],
    )? {
        let at = looked
            .entry((r.text(0)?.to_string(), r.text(1)?.to_string()))
            .or_default();
        match r.text(2)? == "done" {
            true => (at.0, at.2) = (true, at.2.max(r.int(4)?)),
            false => at.1 = at.1.max(r.int(3)?),
        }
    }
    let kept = |doc_id: &str, item: String| {
        looked
            .get(&(doc_id.to_string(), item))
            .copied()
            .unwrap_or_default()
    };
    let within = |c: &Chunk, s: usize, e: usize| c.start >= s && c.end <= e;
    let mut by_reason: BTreeMap<&str, usize> = BTreeMap::new();
    let mut finished: BTreeMap<String, Ranges> = BTreeMap::new();
    let mut stretches: BTreeMap<String, Vec<(usize, usize, Causes)>> = BTreeMap::new();
    let mut s = Standing {
        passages: passages.len(),
        ..Standing::default()
    };
    for c in passages {
        if carded.contains(&c.id) {
            s.skimmed += 1;
        }
        let (done, attempts, _) = kept(&c.doc_id, passage_item(&c.text));
        // Its causes, as [`CausesRead`] reads them, over the stretches that hold it.
        let read_for_causes = match done && causes {
            false => None,
            true => {
                if !stretches.contains_key(&c.doc_id) {
                    let mut known = Vec::new();
                    for stretch in crate::causes::of_document(store, &c.doc_id)? {
                        let (done, attempts, things) = kept(&c.doc_id, stretch.item());
                        let how = match (done, things > 0, attempts >= TRIES_MOST) {
                            (true, true, _) => Causes::Told,
                            (true, false, _) => Causes::Nothing,
                            (false, _, true) => Causes::Failed,
                            (false, _, false) => Causes::Waiting,
                        };
                        known.push((stretch.start, stretch.end, how));
                    }
                    stretches.insert(c.doc_id.clone(), known);
                }
                let over: Vec<Causes> = stretches[&c.doc_id]
                    .iter()
                    .filter(|(start, end, _)| *start < c.end && c.start < *end)
                    .map(|(_, _, how)| *how)
                    .collect();
                [
                    Causes::Waiting,
                    Causes::Failed,
                    Causes::Told,
                    Causes::Nothing,
                ]
                .into_iter()
                .find(|how| over.contains(how))
            }
        };
        if done && !matches!(read_for_causes, Some(Causes::Waiting | Causes::Failed)) {
            s.read += 1;
            continue;
        }
        if !finished.contains_key(&c.doc_id) {
            finished.insert(c.doc_id.clone(), parts_read(&c.doc_id)?);
        }
        let in_a_part_read = finished
            .get(&c.doc_id)
            .is_some_and(|parts| parts.iter().any(|(s, e)| within(c, *s, *e)));
        if in_a_part_read {
            s.read += 1;
        } else if attempts >= TRIES_MOST || (done && read_for_causes == Some(Causes::Failed)) {
            s.failed += 1;
        } else if let Some(kept) = put_off
            .iter()
            .find(|k| k.doc_id == c.doc_id && within(c, k.start, k.end))
        {
            *by_reason.entry(kept.reason.as_str()).or_default() += 1;
        } else {
            s.waiting += 1;
        }
    }
    s.put_off = by_reason
        .into_iter()
        .map(|(reason, n)| (reason.to_string(), n))
        .collect();
    s.put_off.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(s)
}

/// Forgets what was found for passages no longer among `passages` (the folders' passages as they
/// now are): a passage whose text changed, a document deleted or left out of the evidence. Its
/// things are taken back with its part; one that comes back is looked at again, never skipped as
/// done with nothing standing. Says how many records went.
pub fn forget_gone(store: &ProjectStore, passages: &[Chunk]) -> Result<usize, ExtractError> {
    store.migrate(FOUND_MIGRATIONS)?;
    let mut current: BTreeSet<(String, String)> = passages
        .iter()
        .map(|c| (c.doc_id.clone(), passage_item(&c.text)))
        .collect();
    let docs: BTreeSet<&str> = passages.iter().map(|c| c.doc_id.as_str()).collect();
    for doc in docs {
        for item in crate::causes::items_of(store, doc)? {
            current.insert((doc.to_string(), item));
        }
    }
    let mut gone = 0;
    for r in &store
        .db()
        .rows("SELECT DISTINCT doc_id, item FROM found_passage", &[])?
    {
        let (doc_id, item) = (r.text(0)?, r.text(1)?);
        if !current.contains(&(doc_id.to_string(), item.to_string())) {
            gone += store.db().exec(
                "DELETE FROM found_passage WHERE doc_id = ? AND item = ?",
                &[doc_id.into(), item.into()],
            )?;
        }
    }
    Ok(gone)
}

/// Whether a passage was looked at under `version`, and how often it was tried.
pub(crate) fn looked_at(
    store: &ProjectStore,
    doc_id: &str,
    item: &str,
    version: &str,
) -> Result<(bool, i64), ExtractError> {
    let rows = store.db().rows(
        "SELECT outcome, attempts FROM found_passage WHERE doc_id = ? AND item = ? AND version = ?",
        &[doc_id.into(), item.into(), version.into()],
    )?;
    Ok(match rows.first() {
        Some(r) => (r.text(0)? == "done", r.int(1)?),
        None => (false, 0),
    })
}

fn record(
    store: &ProjectStore,
    (doc_id, item, version): (&str, &str, &str),
    done: bool,
    things: usize,
    problem: Option<&str>,
) -> Result<(), ExtractError> {
    // What a passage's finding under another version holds no longer stands once it is looked at
    // under this one: its part is taken back with the rest the map's reading no longer holds.
    if done {
        store.db().exec(
            "DELETE FROM found_passage WHERE doc_id = ? AND item = ? AND version <> ?",
            &[doc_id.into(), item.into(), version.into()],
        )?;
    }
    store.db().exec(
        "INSERT INTO found_passage (doc_id, item, version, outcome, attempts, things, problem)
         VALUES (?, ?, ?, ?, 1, ?, ?)
         ON CONFLICT (doc_id, item, version) DO UPDATE SET outcome = excluded.outcome,
             attempts = found_passage.attempts + 1, things = excluded.things,
             problem = excluded.problem, found_at = datetime('now')",
        &[
            doc_id.into(),
            item.into(),
            version.into(),
            if done { "done" } else { "failed" }.into(),
            things.into(),
            problem.into(),
        ],
    )?;
    Ok(())
}

/// The sentences of a text, each as its first and last character, trimmed of space. A full stop
/// ends a sentence only before space and a word not in lower case, or at the text's end, so "3.5"
/// and "e.g. the" do not; "!", "?" and a new line always do.
pub fn sentences(chars: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let ends = match c {
            '!' | '?' | '\n' => true,
            '.' => {
                let next = chars[i + 1..].iter().position(|c| !c.is_whitespace());
                match next {
                    None => true,
                    Some(0) => false,
                    Some(k) => !chars[i + 1 + k].is_lowercase(),
                }
            }
            _ => false,
        };
        if ends {
            push_trimmed(chars, from, i + 1, &mut out);
            from = i + 1;
        }
        i += 1;
    }
    push_trimmed(chars, from, chars.len(), &mut out);
    out
}

fn push_trimmed(chars: &[char], mut a: usize, mut b: usize, out: &mut Vec<(usize, usize)>) {
    while a < b && chars[a].is_whitespace() {
        a += 1;
    }
    while b > a && chars[b - 1].is_whitespace() {
        b -= 1;
    }
    if b > a {
        out.push((a, b));
    }
}

/// The words of a stretch of text: each word's first and last character, a word being letters,
/// digits and the marks inside a word ("O'Neill", "re-open", "40,000", "3.5").
fn words(chars: &[char], (a, b): (usize, usize)) -> Vec<(usize, usize)> {
    let inside = |i: usize| -> bool {
        let c = chars[i];
        if c.is_alphanumeric() {
            return true;
        }
        let between =
            i > a && i + 1 < b && chars[i - 1].is_alphanumeric() && chars[i + 1].is_alphanumeric();
        between
            && matches!(c, '\'' | '’' | '-' | ',' | '.')
            && !(c == ',' && !chars[i - 1].is_ascii_digit())
    };
    let mut out = Vec::new();
    let mut i = a;
    while i < b {
        if inside(i) {
            let s = i;
            while i < b && inside(i) {
                i += 1;
            }
            out.push((s, i));
        } else {
            i += 1;
        }
    }
    out
}

fn text_of(chars: &[char], (a, b): (usize, usize)) -> String {
    chars[a..b].iter().collect()
}

fn lower(chars: &[char], w: (usize, usize)) -> String {
    text_of(chars, w).to_lowercase()
}

fn capitalised(chars: &[char], (a, _): (usize, usize)) -> bool {
    chars[a].is_uppercase()
}

/// The candidates of a passage's text, by rule, in the order they come: dates and amounts first
/// where they overlap anything else, then names, then clauses. At most
/// [`CANDIDATES_A_PASSAGE_MOST`] of the names and clauses.
pub fn candidates(text: &str) -> Vec<Candidate> {
    candidates_joined(text, Joins::All, Some(CANDIDATES_A_PASSAGE_MOST))
}

/// Every name, date and amount of a whole text, none cut and no clause: what a document's card
/// counts (arc F2's review), so a name a long document uses from its third page on is counted as
/// one it uses on its first. The cap and the clauses are a passage's, for what is asked of it.
pub fn names_dates_and_amounts(text: &str) -> Vec<Candidate> {
    candidates_joined(text, Joins::All, None)
        .into_iter()
        .filter(|c| c.rule != Rule::Clause)
        .collect()
}

/// The candidates of `text`, the names and clauses cut to the first `most` where it is given.
fn candidates_joined(text: &str, joins: Joins, most: Option<usize>) -> Vec<Candidate> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Candidate> = Vec::new();
    for s in sentences(&chars) {
        let ws = words(&chars, s);
        dates_and_amounts(&chars, &ws, &mut out);
    }
    let fixed: Vec<(usize, usize)> = out.iter().map(|c| (c.start, c.end)).collect();
    let overlaps_fixed = |a: usize, b: usize| fixed.iter().any(|(s, e)| a < *e && *s < b);
    let mut asked: Vec<Candidate> = Vec::new();
    for s in sentences(&chars) {
        let ws = words(&chars, s);
        for (a, b) in names(&chars, &ws) {
            if !overlaps_fixed(a, b) {
                push(&chars, (a, b), Rule::Name, &mut asked);
            }
        }
        if most.is_some() {
            for (a, b) in clauses(&chars, s, &ws, joins) {
                push(&chars, (a, b), Rule::Clause, &mut asked);
            }
        }
    }
    asked.sort_by_key(|c| (c.start, c.end));
    if let Some(most) = most {
        asked.truncate(most);
    }
    out.extend(asked);
    out.sort_by_key(|c| (c.start, c.end, c.rule));
    out
}

fn push(chars: &[char], (a, b): (usize, usize), rule: Rule, out: &mut Vec<Candidate>) {
    let text = text_of(chars, (a, b));
    let n = text.chars().count();
    if !(2..=NAME_CHARS_MOST).contains(&n) || out.iter().any(|c| (c.start, c.end) == (a, b)) {
        return;
    }
    out.push(Candidate {
        start: a,
        end: b,
        text,
        rule,
    });
}

fn is_number(w: &str) -> bool {
    let digits = w.chars().filter(char::is_ascii_digit).count();
    digits > 0
        && w.chars()
            .all(|c| c.is_ascii_digit() || c == ',' || c == '.')
}

/// A date with its month in full, so "6 Feb 2026" and "6 February 2026" are one thing. Its quote
/// keeps the document's words.
fn spelled(date: &str) -> String {
    date.split(' ')
        .map(|w| {
            let short = w.trim_end_matches('.').to_lowercase();
            let full = MONTHS[..12]
                .iter()
                .find(|m| (3..=4).contains(&short.len()) && m.starts_with(&short));
            match full.filter(|_| month(&short)) {
                Some(m) => format!("{}{}", m[..1].to_uppercase(), &m[1..]),
                None => w.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn month(w: &str) -> bool {
    MONTHS.contains(&w)
}

fn dates_and_amounts(chars: &[char], ws: &[(usize, usize)], out: &mut Vec<Candidate>) {
    let lw: Vec<String> = ws.iter().map(|w| lower(chars, *w)).collect();
    let mut i = 0;
    while i < ws.len() {
        let w = lw[i].as_str();
        // "3 March 2026", "3 March"
        if is_number(w) && w.len() <= 2 && lw.get(i + 1).is_some_and(|m| month(m)) {
            let mut end = i + 1;
            if lw.get(i + 2).is_some_and(|y| is_year(y)) {
                end = i + 2;
            }
            push(chars, (ws[i].0, ws[end].1), Rule::Date, out);
            i = end + 1;
            continue;
        }
        // "March 3, 2026", "March 2026", "March 3"
        if month(w) && capitalised(chars, ws[i]) {
            let next = lw.get(i + 1);
            if next.is_some_and(|n| is_year(n)) {
                push(chars, (ws[i].0, ws[i + 1].1), Rule::Date, out);
                i += 2;
                continue;
            }
            if next.is_some_and(|n| is_number(n) && n.len() <= 2) {
                let mut end = i + 1;
                if lw.get(i + 2).is_some_and(|y| is_year(y)) {
                    end = i + 2;
                }
                push(chars, (ws[i].0, ws[end].1), Rule::Date, out);
                i = end + 1;
                continue;
            }
            // "in May": a month alone only after a word that makes it a date.
            if i > 0 && DATE_LEADS.contains(&lw[i - 1].as_str()) {
                push(chars, ws[i], Rule::Date, out);
                i += 1;
                continue;
            }
        }
        // "2026-03-03"
        if is_iso_date(w) {
            push(chars, ws[i], Rule::Date, out);
            i += 1;
            continue;
        }
        // "in 2026"
        if is_year(w) && i > 0 && DATE_LEADS.contains(&lw[i - 1].as_str()) {
            push(chars, ws[i], Rule::Date, out);
            i += 1;
            continue;
        }
        // "£40,000", "$1.2m", "€3 million"
        if is_number_word(w) {
            let a = ws[i].0;
            let currency = a > 0 && matches!(chars[a - 1], '£' | '$' | '€');
            let start = if currency { a - 1 } else { a };
            let mut end = i;
            let unit = |j: usize| lw.get(j).map(String::as_str);
            if matches!(unit(i + 1), Some("million" | "billion" | "m" | "bn" | "k")) {
                end = i + 1;
            }
            let after = ws[end].1;
            let percent = after < chars.len() && chars[after] == '%';
            let worded = unit(end + 1).is_some_and(|u| {
                AMOUNT_WORDS.contains(&u) || (u == "per" && unit(end + 2) == Some("cent"))
            });
            if currency || percent {
                push(
                    chars,
                    (start, ws[end].1 + usize::from(percent)),
                    Rule::Amount,
                    out,
                );
                i = end + 1;
                continue;
            }
            if worded {
                let last = if unit(end + 1) == Some("per") {
                    end + 2
                } else {
                    end + 1
                };
                push(chars, (start, ws[last].1), Rule::Amount, out);
                i = last + 1;
                continue;
            }
        }
        i += 1;
    }
}

fn is_number_word(w: &str) -> bool {
    is_number(w) || {
        // "1.2m", "40k"
        let t = w.trim_end_matches(['m', 'k']);
        t.len() < w.len() && is_number(t)
    }
}

fn is_year(w: &str) -> bool {
    w.len() == 4
        && w.chars().all(|c| c.is_ascii_digit())
        && (w.starts_with("19") || w.starts_with("20"))
}

fn is_iso_date(w: &str) -> bool {
    let b = w.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && w.chars()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// Runs of capitalised words in one sentence: a run that opens the sentence loses an opening word
/// that names nothing, and a single word that opens it is no name on its own. A month is a name's
/// word here; where it is a date, the date's rule wins.
fn names(chars: &[char], ws: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < ws.len() {
        if !capitalised(chars, ws[i]) {
            i += 1;
            continue;
        }
        let first = i;
        let mut last = i;
        let mut j = i + 1;
        while j < ws.len() {
            let gap_plain = chars[ws[j - 1].1..ws[j].0].iter().all(|c| *c == ' ');
            if !gap_plain {
                break;
            }
            if capitalised(chars, ws[j]) {
                last = j;
                j += 1;
            } else if NAME_JOINERS.contains(&lower(chars, ws[j]).as_str())
                && ws.get(j + 1).is_some_and(|n| capitalised(chars, *n))
                && chars[ws[j].1..ws[j + 1].0].iter().all(|c| *c == ' ')
            {
                j += 1;
            } else {
                break;
            }
        }
        i = last + 1;
        let mut from = first;
        // The sentence's first word, after any mark that opens it: a heading's `#`, a list's dash.
        let opens = first == 0;
        if opens && OPENERS.contains(&lower(chars, ws[first]).as_str()) {
            from += 1;
            // "Meanwhile the Bank of England": the small words after it go too.
            while from <= last && !capitalised(chars, ws[from]) {
                from += 1;
            }
        }
        if from > last {
            continue;
        }
        // A single word that opens the sentence is any sentence's first word.
        if from == last && from == 0 {
            continue;
        }
        let word = lower(chars, ws[last]);
        let bare = word.split(['\'', '’']).next().unwrap_or_default();
        if from == last && PRONOUNS.contains(&bare) {
            continue;
        }
        // "Helen's correction" names Helen.
        let owns = word.ends_with("'s") || word.ends_with("’s");
        out.push((ws[from].0, ws[last].1 - if owns { 2 } else { 0 }));
    }
    out
}

/// The clauses either side of a word of cause or time in one sentence: from the join back to the
/// last comma, semicolon or the sentence's start, and on from it to the next. Each clause loses the
/// words that only join it ("and", "which").
fn clauses(
    chars: &[char],
    s: (usize, usize),
    ws: &[(usize, usize)],
    joins: Joins,
) -> Vec<(usize, usize)> {
    let lw: Vec<String> = ws.iter().map(|w| lower(chars, *w)).collect();
    let breaks: Vec<usize> = (s.0..s.1)
        .filter(|i| matches!(chars[*i], ',' | ';' | ':' | '(' | ')' | '—' | '–'))
        // A comma inside a number ("40,000") is no break; one after a year ("March 2026, the …") is.
        .filter(|i| {
            !(chars[*i] == ','
                && *i > 0
                && chars[*i - 1].is_ascii_digit()
                && chars.get(*i + 1).is_some_and(char::is_ascii_digit))
        })
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < ws.len() {
        let at = |j: &&&str| {
            let parts: Vec<&str> = j.split(' ').collect();
            parts.len() + i <= lw.len() && parts.iter().enumerate().all(|(k, p)| lw[i + k] == *p)
        };
        let of_time = |j: &&&str| joins == Joins::All || TIME_JOINS.contains(*j);
        let (join, after_a_break) = match JOINS.iter().filter(of_time).find(at) {
            Some(j) => (j, false),
            None => match JOINS_AFTER_A_BREAK.iter().filter(of_time).find(at) {
                Some(j) => (j, true),
                None => {
                    i += 1;
                    continue;
                }
            },
        };
        let n = join.split(' ').count();
        let (ja, jb) = (ws[i].0, ws[i + n - 1].1);
        let broken = breaks.iter().rev().find(|b| **b < ja).copied();
        let before = broken.map_or(s.0, |b| b + 1);
        // A break straight after a word of consequence ("; therefore, Y") ends no clause: the one
        // after it does. After any other join the next break ends it, as before.
        let after = breaks
            .iter()
            .find(|b| {
                **b >= jb && (!after_a_break || chars[jb..**b].iter().any(|c| c.is_alphanumeric()))
            })
            .copied()
            .unwrap_or(s.1);
        let cut = |a: usize, b: usize| clause_trimmed(chars, a, b);
        // Whether the join opens its clause: no word between the clause's start and it.
        let opens = !chars[before..ja].iter().any(|c| c.is_alphanumeric());
        let right_after_a_break = opens && broken.is_some_and(|b| matches!(chars[b], ',' | ';'));
        let so_is_no_join = *join == "so"
            && (lw
                .get(i + 1)
                .is_some_and(|w| SO_NO_JOIN_BEFORE.contains(&w.as_str()))
                || SO_NO_JOIN_PHRASES.iter().any(|[a, b]| {
                    lw.get(i + 1).map(String::as_str) == Some(*a)
                        && lw.get(i + 2).map(String::as_str) == Some(*b)
                }));
        if after_a_break && (!right_after_a_break || so_is_no_join) {
            i += n;
            continue;
        }
        match (opens, broken) {
            (true, None) => {
                // "After Y, X": the clause after the join, then the one after its comma.
                if let Some(y) = cut(jb, after) {
                    out.push(y);
                }
                let next = breaks.iter().find(|b| **b > after).copied().unwrap_or(s.1);
                if after < s.1
                    && let Some(x) = cut(after + 1, next)
                {
                    out.push(x);
                }
            }
            (true, Some(b)) => {
                // "X, because Y" and "X, which led to Y": the clause before the comma.
                let from = breaks.iter().rev().find(|p| **p < b).map_or(s.0, |p| p + 1);
                if let Some(x) = cut(from, b) {
                    out.push(x);
                }
                if let Some(y) = cut(jb, after) {
                    out.push(y);
                }
            }
            (false, _) => {
                if let Some(x) = cut(before, ja) {
                    out.push(x);
                }
                if let Some(y) = cut(jb, after) {
                    out.push(y);
                }
            }
        }
        i += n;
    }
    out
}

/// A clause's words, trimmed of space, closing marks and the words that only join it.
fn clause_trimmed(chars: &[char], a: usize, b: usize) -> Option<(usize, usize)> {
    let ws = words(chars, (a, b));
    let mut from = 0;
    while from < ws.len() && CLAUSE_LEADS.contains(&lower(chars, ws[from]).as_str()) {
        from += 1;
    }
    let first = ws.get(from)?;
    let last = ws.last()?;
    // A clause of one word names too little to be a thing.
    (ws.len() - from >= 2).then_some((first.0, last.1))
}

/// What the kinds' meanings are said under, once for a passage.
const KINDS_HEAD: &str = "Of each thing asked about, what it is in this passage:";

/// What the decision model is asked of a passage's candidates: one question each, its kind.
pub fn kind_asks(asked: &[&Candidate]) -> Vec<FocusAsk> {
    let options: BTreeMap<String, String> = KINDS
        .iter()
        .map(|(k, says, _)| ((*k).to_string(), (*says).to_string()))
        .collect();
    asked
        .iter()
        .enumerate()
        .map(|(i, c)| FocusAsk {
            name: format!("kind_{i}"),
            instructions: format!("In this passage, what is \"{}\"?", c.text),
            kind: FocusKind::Pick(options.clone()),
        })
        .collect()
}

fn type_of(key: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, _, t)| *t)
        .filter(|t| !t.is_empty())
}

/// Who types the candidates, for what the finding is kept under.
pub struct FoundBy<'a> {
    pub model: &'a str,
    /// The ontology's version, as the map names it.
    pub under: &'a str,
    /// Whether the clauses either side of a word of cause are candidates too, as they were before
    /// System One was asked what led to what of every statement (S426). Not where the causes step
    /// runs ([`crate::causes`]): it finds a cause however it is worded, and writes both its ends.
    pub cause_clauses: bool,
}

/// How many passages or stretches a step asks the decision model about side by side (`assumption`).
/// A request costs its sending whatever it holds, and a host that takes several at once reads them
/// together; the host's own queue decides how many are out. What is found is written in order. A
/// request holds its place on the queue until it is polled to its end, so while some are out nothing
/// else may be awaited that needs a place: what is written between their answers is written without
/// asking, or waits until every answer is in (as focus does).
pub(crate) const SIDE_BY_SIDE: usize = 8;

/// A passage to look at, and the candidates code found in it.
struct Look<'a> {
    chunk: &'a Chunk,
    item: String,
    found: Vec<Candidate>,
}

/// Finds the things of each passage of `passages` not yet looked at under this version (S405):
/// candidates by rule, typed by `decide` one request a passage, written by code with their words as
/// evidence. `decide` is asked with the passage's own text as its state. No store transaction is
/// open while it is awaited.
pub async fn find(
    store: &ProjectStore,
    ontology: &Ontology,
    by: FoundBy<'_>,
    passages: &[Chunk],
    decide: impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
    stop: &dyn Fn() -> bool,
) -> Result<FoundReport, ExtractError> {
    store.migrate(FOUND_MIGRATIONS)?;
    let version = found_version(by.under, by.model);
    let graph = Graph::with_ontology(store, ontology.clone())?;
    let dates: BTreeMap<String, Option<String>> = cc_ingest::documents(store)?
        .into_iter()
        .map(|d| (d.id, d.date))
        .collect();
    let mut report = FoundReport::default();
    // The passages whose request failed in this map: given their try back if the decision model
    // then stops answering, as the failures were most likely its going away (the step learns it is
    // away only after a few failed requests), never the passages' own.
    let mut failed_now: Vec<(String, String)> = Vec::new();
    let mut looks: Vec<Look<'_>> = Vec::new();
    let mut taken = BTreeSet::new();
    for chunk in passages {
        let item = passage_item(&chunk.text);
        let (done, attempts) = looked_at(store, &chunk.doc_id, &item, &version)?;
        if done || attempts >= TRIES_MOST || !taken.insert((&chunk.doc_id, item.clone())) {
            continue;
        }
        if report.ended.is_some() || looks.len() >= PASSAGES_A_MAP_MOST {
            report.left += 1;
            continue;
        }
        if stop() {
            report.ended = Some("the map was stopped".into());
            report.left += 1;
            continue;
        }
        let joins = if by.cause_clauses {
            Joins::All
        } else {
            Joins::Time
        };
        looks.push(Look {
            chunk,
            item,
            found: candidates_joined(&chunk.text, joins, Some(CANDIDATES_A_PASSAGE_MOST)),
        });
    }
    let decide = &decide;
    let asked = looks
        .iter()
        .map(|l| async move { (l, kinds_of(l, decide).await) });
    let mut asked = std::pin::pin!(futures_util::stream::iter(asked).buffered(SIDE_BY_SIDE));
    let mut left = looks.len();
    while let Some((look, said)) = asked.next().await {
        let Look { chunk, item, found } = look;
        left -= 1;
        match said {
            Ok(said) => {
                let doc_date = dates.get(&chunk.doc_id).cloned().flatten();
                let part = graph.for_part(part_of(item, &version));
                let n = write(&part, look, &said, &doc_date, &mut report)?;
                report.passages += 1;
                if found.is_empty() {
                    report.no_candidates += 1;
                }
                record(store, (&chunk.doc_id, item, &version), true, n, None)?;
            }
            // A request a Stop ended is no failure: the passage waits, and is not counted as tried.
            Err(Halt::Failed(_)) if stop() => {
                report.ended = Some("the map was stopped".into());
                report.left += 1;
            }
            Err(Halt::Failed(why)) => {
                report.failed += 1;
                record(store, (&chunk.doc_id, item, &version), false, 0, Some(&why))?;
                failed_now.push((chunk.doc_id.clone(), item.clone()));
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

/// Takes back a failed try (S410): the passage waits as if never tried, or as tried one time fewer.
pub(crate) fn give_back_a_try(
    store: &ProjectStore,
    (doc_id, item, version): (&str, &str, &str),
) -> Result<(), ExtractError> {
    store.db().exec(
        "UPDATE found_passage SET attempts = attempts - 1
         WHERE doc_id = ? AND item = ? AND version = ? AND outcome = 'failed'",
        &[doc_id.into(), item.into(), version.into()],
    )?;
    store.db().exec(
        "DELETE FROM found_passage WHERE doc_id = ? AND item = ? AND version = ? AND attempts <= 0",
        &[doc_id.into(), item.into(), version.into()],
    )?;
    Ok(())
}

/// The candidates a rule does not type, which the decision model is asked about, in order.
fn untyped(found: &[Candidate]) -> Vec<&Candidate> {
    found
        .iter()
        .filter(|c| matches!(c.rule, Rule::Name | Rule::Clause))
        .collect()
}

/// What the decision model says each untyped candidate of a passage is.
async fn kinds_of(
    look: &Look<'_>,
    decide: &impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
) -> Result<BTreeMap<String, FocusAnswer>, Halt> {
    let asked = untyped(&look.found);
    if asked.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut asks = kind_asks(&asked);
    let state = said_once(&look.chunk.text, KINDS_HEAD, &mut asks);
    match Box::pin(decide(&state, &asks)).await {
        Ok(FocusSaid::Answers(a)) => Ok(a),
        // Longer than the decision model reads: what the rules typed stands.
        Ok(FocusSaid::TooLong) => Ok(BTreeMap::new()),
        Err(e) => Err(match crate::asking_ends(&e) {
            Some(words) => Halt::End(words),
            None => Halt::Failed(e.message),
        }),
    }
}

/// Writes what a passage names, each thing with its exact words; how many were written.
fn write(
    graph: &Graph<'_>,
    Look { chunk, found, .. }: &Look<'_>,
    answers: &BTreeMap<String, FocusAnswer>,
    doc_date: &Option<String>,
    report: &mut FoundReport,
) -> Result<usize, ExtractError> {
    let asked = untyped(found);
    let mut kinds: Vec<(&Candidate, &'static str)> = found
        .iter()
        .filter_map(|c| match c.rule {
            Rule::Date => Some((c, "DATE")),
            Rule::Amount => Some((c, "AMOUNT")),
            _ => None,
        })
        .collect();
    report.by_rule += kinds.len();
    report.asked += asked.len();
    for (i, c) in asked.iter().enumerate() {
        match answers.get(&format!("kind_{i}")) {
            Some(FocusAnswer::Picked { key, p, .. }) if *p >= TYPED_AT => match type_of(key) {
                Some(t) => kinds.push((c, t)),
                None => report.not_kept += 1,
            },
            _ => report.not_kept += 1,
        }
    }
    let mut written = 0;
    for (c, kind) in kinds {
        let start = chunk.start + c.start;
        let end = chunk.start + c.end;
        let name = match c.rule {
            Rule::Date => spelled(&c.text),
            _ => c.text.clone(),
        };
        let mut node = NewNode::new(kind, name);
        node.evidence.push(NewEvidence {
            doc_id: chunk.doc_id.clone(),
            start,
            end,
            snippet: c.text.clone(),
        });
        if kind == "EVENT"
            && let Some(d) = doc_date
        {
            node = node.date_from_document(d.clone());
        }
        match graph.add_node(node) {
            Ok(_) => written += 1,
            // A kind the project's ontology does not hold is not written.
            Err(cc_graph::GraphError::TypeNotAllowed(_) | cc_graph::GraphError::EmptyName) => {
                report.not_kept += 1;
            }
            Err(e) => return Err(e.into()),
        }
    }
    report.written += written;
    Ok(written)
}

#[cfg(test)]
mod tests;
