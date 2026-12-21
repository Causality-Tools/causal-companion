//! Where a project's reading stands (S369, S446): the one statement of how far the folder is read,
//! the same wherever it is shown. How many documents and passages are indexed, embedded, skimmed
//! and read closely, what waits, what was put off and why, what failed and what could not be read;
//! then the links classified by decision, and whether a decision model serves the project. Counts
//! and the app's own words only: no line carries a word of a document.

use crate::{App, Result, Routes, work::extract_error, work::graph_error};
use cc_store::{ProjectEntry, ProjectStore};
use std::time::Duration;

/// Whether a decision model serves a project's steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionState {
    /// One is set up on a host the project may use: the model and where it is.
    Serving { model: String, at: String },
    /// One is set up and was not answering when it was last asked: what was said of it.
    Away { by: String },
    /// The person switched System One first off in Settings.
    Off,
    /// None is set up on a host the project may use.
    None,
}

/// How far the meaning model has embedded a project's passages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Embedded {
    /// The meaning model is not downloaded: search is by words alone.
    NoModel,
    /// This many passages hold its vector.
    Passages(usize),
}

impl Embedded {
    /// The passages search by meaning reaches: none without the model.
    pub fn count(self) -> usize {
        match self {
            Embedded::NoModel => 0,
            Embedded::Passages(n) => n,
        }
    }
}

/// On the fast map (ADR 0153, S484), the folder's documents with a card for their current text, and
/// those read in depth; the rest are read in depth when a question chooses them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastRead {
    pub carded: usize,
    pub deep: usize,
}

/// Where a project's reading stands. Every count but `documents`, `in_part` and `unreadable` is in
/// passages, and each passage is exactly one of `read`, `failed`, put off and `waiting`: a passage
/// not read is never counted as read. `embedded` and `skimmed` are counted beside those four.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadingState {
    /// The folders' documents that were read, in whole or in part, and their passages: each
    /// passage is indexed by its words.
    pub documents: usize,
    pub passages: usize,
    /// Of those documents, the ones read only in part.
    pub in_part: usize,
    /// Documents the folders hold that could not be read at all: none of their words is indexed.
    pub unreadable: usize,
    /// Passages the meaning model has embedded.
    pub embedded: Embedded,
    /// Passages with a skim card.
    pub skimmed: usize,
    /// Passages read closely: looked at for things and links.
    pub read: usize,
    /// Passages not read that lie in a part put off for a later map, by the reason's key, the most
    /// first.
    pub put_off: Vec<(String, usize)>,
    /// Passages not read whose request failed at every try.
    pub failed: usize,
    /// Passages not read otherwise: they wait for a map.
    pub waiting: usize,
    /// Links classified by decision: written into the map, and kept as proposals.
    pub links_written: usize,
    pub links_held: usize,
    pub decision: DecisionState,
    /// On the fast map (S484): what it has carded and read in depth, said in documents in place of
    /// the passages that wait to be read; none on the deep map.
    pub fast: Option<FastRead>,
}

/// A count with its noun: "1 part", "3 parts".
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Why parts were put off, by the reason's key, in words that follow their count.
fn put_off_words(key: &str) -> &'static str {
    match key {
        "low" => "scored low by the skim",
        "candidates" => "left when a reading had taken as many parts as one reading takes",
        "tokens" => "left when a reading had sent as much text as one reading sends",
        "time" => "left when a reading's time ran out",
        "unanswered" => "not skimmed, the decision model not answering",
        _ => "put off",
    }
}

impl ReadingState {
    /// The state in sentences, one fact each: how far the folder is read, then the links
    /// classified by decision and the decision model.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = self.coverage();
        if self.passages > 0 && self.links_written + self.links_held > 0 {
            lines.push(format!(
                "Links classified by decision: {} written into the map, {} kept as {}.",
                self.links_written,
                self.links_held,
                if self.links_held == 1 {
                    "a proposal"
                } else {
                    "proposals"
                }
            ));
        }
        lines.push(self.decision_line());
        lines
    }

    /// How far the folder is read, in sentences with each count's unit (S446): what an answer
    /// could draw on, and what it could not. The same lines stand under an answer and in
    /// [`ReadingState::lines`].
    pub fn coverage(&self) -> Vec<String> {
        let unreadable = (self.unreadable > 0).then(|| {
            format!(
                "{} could not be read: none of {} words is indexed.",
                count(self.unreadable, "document", "documents"),
                if self.unreadable == 1 { "its" } else { "their" }
            )
        });
        // Before a first map there is nothing to count: said so, not as "0 of 0 are skimmed".
        if self.passages == 0 {
            return std::iter::once(
                "No document is mapped yet: map the project's folder first.".to_string(),
            )
            .chain(unreadable)
            .collect();
        }
        let of_all = |n: usize, are: &str| {
            format!(
                "{n} of {} {are}",
                count(self.passages, "passage is", "passages are")
            )
        };
        let mut lines = vec![format!(
            "{} in {} {} indexed by {} words.",
            count(self.passages, "passage", "passages"),
            count(self.documents, "document", "documents"),
            if self.passages == 1 { "is" } else { "are" },
            if self.passages == 1 { "its" } else { "their" }
        )];
        lines.extend(unreadable);
        if self.in_part > 0 {
            lines.push(format!(
                "{} read only in part.",
                count(self.in_part, "document was", "documents were")
            ));
        }
        lines.push(match self.embedded {
            Embedded::NoModel => format!(
                "{}: the meaning model is not downloaded, so search is by words alone.",
                of_all(0, "embedded")
            ),
            Embedded::Passages(n) if n >= self.passages => {
                format!("{} for search by meaning.", of_all(n, "embedded"))
            }
            Embedded::Passages(n) => format!(
                "{} for search by meaning; the rest are found by words alone.",
                of_all(n, "embedded")
            ),
        });
        // The fast map reads a document in depth when a question chooses it (S484): said in documents,
        // never as passages that wait for a map.
        if let Some(fast) = self.fast {
            let of_documents = |n: usize, are: &str| {
                format!(
                    "{n} of {} {are}",
                    count(self.documents, "document", "documents")
                )
            };
            lines.push(format!(
                "{}: a question's documents are chosen by their cards.",
                of_documents(
                    fast.carded,
                    if self.documents == 1 {
                        "has a card"
                    } else {
                        "have a card"
                    }
                )
            ));
            let are = if self.documents == 1 { "is" } else { "are" };
            lines.push(match fast.deep >= self.documents {
                true => format!(
                    "{}, for the things and links {} holds.",
                    of_documents(fast.deep, &format!("{are} read in depth")),
                    if self.documents == 1 { "it" } else { "each" }
                ),
                false => format!(
                    "{}; the rest are read in depth when a question chooses them.",
                    of_documents(fast.deep, &format!("{are} read in depth"))
                ),
            });
            return lines;
        }
        lines.push(match (&self.decision, self.skimmed) {
            (DecisionState::Off | DecisionState::None, 0) => "No passage is skimmed.".into(),
            (_, n) => format!("{}.", of_all(n, "skimmed")),
        });
        lines.push(format!(
            "{}, for the things and links {} holds.",
            of_all(self.read, "read closely"),
            if self.passages == 1 { "it" } else { "each" }
        ));
        lines.push(if self.put_off.is_empty() {
            "Nothing is put off for a later map.".into()
        } else {
            let each: Vec<String> = self
                .put_off
                .iter()
                .map(|(key, n)| {
                    format!(
                        "{} {}",
                        count(*n, "passage", "passages"),
                        put_off_words(key)
                    )
                })
                .collect();
            format!("Put off for a later map: {}.", each.join("; "))
        });
        if self.failed > 0 {
            lines.push(format!(
                "{} not read: {} failed at every try.",
                count(self.failed, "passage is", "passages are"),
                if self.failed == 1 {
                    "its request"
                } else {
                    "their requests"
                }
            ));
        }
        lines.push(match self.waiting {
            0 => "No passage waits to be read closely.".into(),
            n => format!(
                "{} to be read closely.",
                count(n, "passage waits", "passages wait")
            ),
        });
        lines
    }

    /// Passages not read closely, whatever the reason: put off, failed or waiting.
    pub fn not_read(&self) -> usize {
        self.failed + self.waiting + self.put_off.iter().map(|(_, n)| n).sum::<usize>()
    }

    /// Whether a decision model serves the project, as a sentence.
    fn decision_line(&self) -> String {
        match &self.decision {
            // Parts put off as unanswered are there only because the last map got no answer: the
            // model is named as set up, not as if it had answered.
            DecisionState::Serving { model, at }
                if self.put_off.iter().any(|(key, _)| key == "unanswered") =>
            {
                format!(
                    "The decision model is {model} at {at}; it did not answer when the last map asked."
                )
            }
            DecisionState::Serving { model, at } => {
                format!("The decision model is {model} at {at}.")
            }
            DecisionState::Away { by } => {
                format!("The decision model is set up and was not answering: {by}")
            }
            DecisionState::Off | DecisionState::None => {
                let why = match self.decision {
                    DecisionState::Off => crate::SYSTEM_ONE_OFF.to_string(),
                    _ => capitalised(crate::NO_DECISION_MODEL),
                };
                // The fast map reads no passage with the chat model: its cards are code's alone.
                match self.fast {
                    Some(_) => format!(
                        "{why}: the documents are carded by code alone, and none is labelled or read in depth."
                    ),
                    None => format!("{why}: every passage is read with the chat model."),
                }
            }
        }
    }
}

/// The words with their first letter a capital, to begin a sentence.
fn capitalised(words: &str) -> String {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// How long something took, in words: "under a second", "42 seconds", "3 minutes 5 seconds",
/// "1 hour 12 minutes".
pub fn took_words(took: Duration) -> String {
    let secs = took.as_secs();
    match secs {
        0 => "under a second".into(),
        1..=59 => count(secs as usize, "second", "seconds"),
        60..=3599 => match secs % 60 {
            0 => count((secs / 60) as usize, "minute", "minutes"),
            s => format!(
                "{} {}",
                count((secs / 60) as usize, "minute", "minutes"),
                count(s as usize, "second", "seconds")
            ),
        },
        _ => match (secs % 3600) / 60 {
            0 => count((secs / 3600) as usize, "hour", "hours"),
            m => format!(
                "{} {}",
                count((secs / 3600) as usize, "hour", "hours"),
                count(m as usize, "minute", "minutes")
            ),
        },
    }
}

/// How long a map took, as a sentence of its end's account.
pub fn map_took(took: Duration) -> String {
    format!("The map took {}.", took_words(took))
}

impl App {
    /// Where `project`'s reading stands, with what `routes` say of its decision model. Reads the
    /// project's store and asks no model anything.
    pub fn reading_state(&self, project: &ProjectEntry, routes: &Routes) -> Result<ReadingState> {
        let store = self.open_project(&project.id)?;
        self.reading_of(&store, routes, self.reads_deep(&project.id)?)
    }

    /// [`App::reading_state`] for a project already open, mapped Deep or Fast (S485): the one place
    /// its counts are made, for the command, the window and an answer alike (S446).
    pub(crate) fn reading_of(
        &self,
        store: &ProjectStore,
        routes: &Routes,
        deep: bool,
    ) -> Result<ReadingState> {
        let ontology = self.modules().ontology_of(store)?;
        let passes = cc_extract::passes(store).map_err(extract_error)?;
        let (mut documents, mut in_part, mut unreadable) = (0, 0, 0);
        let mut passages = Vec::new();
        // The documents counted, at their current text: what the fast map has carded and read in
        // depth is said of them (S484).
        let mut of: Vec<(String, String)> = Vec::new();
        for doc in cc_ingest::folder_documents(store)? {
            match doc.state {
                cc_ingest::DocState::Unreadable => unreadable += 1,
                // A file no longer in the folder is no document of it.
                cc_ingest::DocState::Missing => {}
                cc_ingest::DocState::Parsed | cc_ingest::DocState::ReadInPart => {
                    if cc_ingest::parsed(store, &doc.id)?.is_none() {
                        continue;
                    }
                    documents += 1;
                    of.push((doc.id.clone(), doc.sha256.clone()));
                    if doc.state == cc_ingest::DocState::ReadInPart {
                        in_part += 1;
                    }
                    passages.extend(cc_ingest::chunks(store, &doc.id)?);
                }
            }
        }
        let parts_read =
            cc_extract::PartsRead::new(store, &ontology, passes).map_err(extract_error)?;
        let put_off = cc_extract::reader::queue::deferred(store, cc_extract::reader::queue::MAP)
            .map_err(extract_error)?;
        let stands = cc_extract::found::standing(
            store,
            &passages,
            crate::work::CAUSES_APART,
            &|doc| parts_read.of(doc),
            &put_off,
        )
        .map_err(extract_error)?;
        let embedded = match crate::embedding::embedded_in(&self.data_dir().models(), store)? {
            None => Embedded::NoModel,
            Some(n) => Embedded::Passages(n.min(stands.passages)),
        };
        let (links_written, links_held) = cc_graph::Proposals::open(store)
            .and_then(|p| p.counts())
            .map_err(graph_error)?;
        let decision = match (routes.system_one(), routes.decision_away()) {
            (Some(r), _) => DecisionState::Serving {
                model: r.model.clone(),
                at: r.address.clone(),
            },
            (None, Some(by)) => DecisionState::Away { by: by.to_string() },
            (None, None) if routes.system_one_off() => DecisionState::Off,
            (None, None) => DecisionState::None,
        };
        let fast = match deep {
            true => None,
            false => {
                let kept = cc_extract::card::kept_cards(store)?;
                let carded = of
                    .iter()
                    .filter(|(id, sha)| kept.get(id).is_some_and(|k| &k.sha256 == sha))
                    .count();
                let deep = cc_extract::card::read_deep(store, &of)?.len();
                Some(FastRead { carded, deep })
            }
        };
        Ok(ReadingState {
            fast,
            documents,
            passages: stands.passages,
            in_part,
            unreadable,
            embedded,
            skimmed: stands.skimmed,
            read: stands.read,
            put_off: stands.put_off,
            failed: stands.failed,
            waiting: stands.waiting,
            links_written,
            links_held,
            decision,
        })
    }
}
