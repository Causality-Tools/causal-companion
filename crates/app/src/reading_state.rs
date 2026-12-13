//! Where a project's reading stands (S369): how much is skimmed and read, what waits and what was
//! put off and why, the links classified by decision, and whether a decision model serves the
//! project. Counts and the app's own words only: no line carries a word of a document.

use crate::{App, Result, Routes, work::extract_error, work::graph_error};
use cc_store::ProjectEntry;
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

/// Where a project's reading stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadingState {
    /// The folder's documents and their passages.
    pub documents: usize,
    pub passages: usize,
    /// Passages with a skim card.
    pub skimmed: usize,
    /// Parts the closer reading has yet to read, and the documents they are in.
    pub to_read: usize,
    pub to_read_documents: usize,
    /// Parts put off for a later map, by the reason's key, the most first.
    pub put_off: Vec<(String, usize)>,
    /// Links classified by decision: written into the map, and kept as proposals.
    pub links_written: usize,
    pub links_held: usize,
    pub decision: DecisionState,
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
    /// The state in sentences, one fact each.
    pub fn lines(&self) -> Vec<String> {
        // Before a first map there is nothing to count: said so, not as "0 of 0 are skimmed".
        if self.passages == 0 {
            return vec![
                "No document is mapped yet: map the project's folder first.".into(),
                self.decision_line(),
            ];
        }
        let mut lines = vec![format!(
            "{} in {}.",
            count(self.passages, "passage", "passages"),
            count(self.documents, "document", "documents")
        )];
        lines.push(match (&self.decision, self.skimmed) {
            (DecisionState::Off | DecisionState::None, 0) => "No passage is skimmed.".into(),
            (_, n) => format!(
                "{n} of {} skimmed.",
                count(self.passages, "passage is", "passages are")
            ),
        });
        lines.push(match self.to_read {
            0 => "The closer reading is owed nothing: every part it was to read is read.".into(),
            n => format!(
                "{} for the closer reading, in {}.",
                count(n, "part waits", "parts wait"),
                count(self.to_read_documents, "document", "documents")
            ),
        });
        lines.push(if self.put_off.is_empty() {
            "Nothing is put off for a later map.".into()
        } else {
            let each: Vec<String> = self
                .put_off
                .iter()
                .map(|(key, n)| format!("{} {}", count(*n, "part", "parts"), put_off_words(key)))
                .collect();
            format!("Put off for a later map: {}.", each.join("; "))
        });
        if self.links_written + self.links_held > 0 {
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
            DecisionState::Off => format!(
                "{}: every passage is read with the chat model.",
                crate::SYSTEM_ONE_OFF
            ),
            DecisionState::None => format!(
                "{}: every passage is read with the chat model.",
                capitalised(crate::NO_DECISION_MODEL)
            ),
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
        let ontology = self.modules().ontology_of(&store)?;
        let passes = cc_extract::passes(&store).map_err(extract_error)?;
        let estimate = cc_extract::estimate_as(&store, &ontology, passes).map_err(extract_error)?;
        let documents = cc_ingest::folder_documents(&store)?;
        let passages = store
            .db()
            .rows("SELECT count(*) FROM chunk", &[])?
            .first()
            .map_or(0, |r| usize::try_from(r.int(0).unwrap_or(0)).unwrap_or(0));
        let skimmed = cc_extract::reader::cards(&store, None)
            .map_err(extract_error)?
            .len();
        let mut by_reason: std::collections::BTreeMap<String, usize> = Default::default();
        for kept in cc_extract::reader::queue::deferred(&store, cc_extract::reader::queue::MAP)
            .map_err(extract_error)?
        {
            *by_reason.entry(kept.reason).or_default() += 1;
        }
        let mut put_off: Vec<(String, usize)> = by_reason.into_iter().collect();
        put_off.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let (links_written, links_held) = cc_graph::Proposals::open(&store)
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
        Ok(ReadingState {
            documents: documents.len(),
            passages,
            skimmed,
            to_read: estimate.calls,
            to_read_documents: estimate.documents,
            put_off,
            links_written,
            links_held,
            decision,
        })
    }
}
