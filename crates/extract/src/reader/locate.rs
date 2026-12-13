//! Locate (S364, ADR 0126): the evidence in a passage as the source's own words, found without a
//! written reply. Where a host serves Locate, the decision model is asked for the spans that answer
//! one instruction; where none does, or it fails, the spans are those the extraction there is already
//! wrote for the passage. Nothing depends on Locate being there.
//!
//! - **Locate reads the source's text.** The request's state is the passage's own text and nothing
//!   else, taken from the store by the passage's id: a caller cannot hand it a preview or a summary.
//!   With no prefix, a span's place in the source is the passage's start plus its place in the state.
//! - **One check, for both.** A span is kept only once code has found the source's text at its
//!   offsets, inside the passage asked about, equal to the words given ([`in_passage`]). A span that
//!   is not is refused, never searched for elsewhere: an offset a model gives is never trusted.
//! - **Overlapping spans are each kept**, and the same span twice is kept once.
//!
//! The crate asks through a closure and holds no model's name; the unit a host counts offsets in is
//! translated before a span reaches here ([`cc_models::place_span`]'s one place).

use crate::step::ExtractError;
use cc_catalogue::Entry;
use cc_graph::{EvidenceOf, Graph, Ontology};
use cc_store::ProjectStore;

/// A span's score, in thousandths, at or above which Locate's span is kept (`assumption`, tuned in
/// arc D5).
pub const LOCATE_AT_LEAST: u16 = 500;

/// A span as the decision model gave it: characters of the request's state, and the words there.
#[derive(Debug, Clone, PartialEq)]
pub struct StateSpan {
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// From 0 to 1.
    pub score: f64,
}

/// What the decision model said to a request for spans.
#[derive(Debug, Clone, PartialEq)]
pub enum LocateSaid {
    Spans(Vec<StateSpan>),
    /// The passage is longer than the model reads.
    TooLong,
}

/// Where a span of evidence came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundBy {
    /// The decision model's Locate.
    Locate,
    /// The extraction the chat model wrote before, its quotes found in the source by code.
    Extraction,
}

/// One span of evidence: characters of its document's text, and the source's own words there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub doc_id: String,
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// Locate's score in thousandths; none for a span from the extraction, which gives none.
    pub score: Option<u16>,
    pub by: FoundBy,
}

/// The evidence found in one passage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub doc_id: String,
    /// The passage asked about, in characters of its document's text.
    pub start: usize,
    pub end: usize,
    pub found: Vec<Found>,
    /// Where the spans came from.
    pub by: FoundBy,
    /// Spans given that were not the source's text at their offsets inside the passage: refused.
    pub refused: usize,
    /// Locate's spans below the line, left out.
    pub below: usize,
    /// Why Locate did not answer, where the extraction stood in for it.
    pub locate_not_used: Option<String>,
}

impl Located {
    /// In the person's words.
    pub fn words(&self) -> String {
        let spans = |n: usize| if n == 1 { "span" } else { "spans" };
        let mut words = match self.by {
            FoundBy::Locate => format!(
                "Locate found {} {} of the source's own words in the passage.",
                self.found.len(),
                spans(self.found.len())
            ),
            FoundBy::Extraction => format!(
                "{} {} from the extraction there is, checked against the source{}.",
                self.found.len(),
                spans(self.found.len()),
                match &self.locate_not_used {
                    Some(why) => format!(" ({why})"),
                    None => String::new(),
                }
            ),
        };
        if self.refused > 0 {
            words.push_str(&format!(
                " {} {} not the source's text where it said, and refused.",
                self.refused,
                if self.refused == 1 {
                    "span was"
                } else {
                    "spans were"
                }
            ));
        }
        words
    }
}

/// The one check: `said` is the source's own text at characters `start..end`, and the span lies
/// inside the passage asked about. Every span, from Locate or from the extraction, passes here or is
/// refused.
pub fn in_passage(
    source: &str,
    passage: (usize, usize),
    start: usize,
    end: usize,
    said: &str,
) -> bool {
    start < end
        && passage.0 <= start
        && end <= passage.1
        && !said.is_empty()
        && cc_ingest::slice_chars(source, start, end) == Some(said)
}

/// Finds the evidence in the passage `chunk_id` for `what`: by `locate` where one is given and
/// answers, else from the extraction there is. `locate` is asked with the passage's own text as its
/// state and `what` as its instruction.
pub async fn evidence_in(
    store: &ProjectStore,
    ontology: &Ontology,
    chunk_id: &str,
    what: &str,
    locate: Option<impl AsyncFn(&str, &str) -> Result<LocateSaid, Entry>>,
) -> Result<Located, ExtractError> {
    let rows = store.db().rows(
        "SELECT doc_id, start_char, end_char, text FROM chunk WHERE id = ?1",
        &[chunk_id.into()],
    )?;
    let row = rows
        .first()
        .ok_or_else(|| ExtractError::NoSuchDocument(chunk_id.to_string()))?;
    let doc_id = row.text(0)?.to_string();
    let (start, end) = (row.int(1)? as usize, row.int(2)? as usize);
    let passage = row.text(3)?.to_string();
    let source = cc_ingest::parsed(store, &doc_id)?
        .ok_or_else(|| ExtractError::NoSuchDocument(doc_id.clone()))?
        .text;
    let mut out = Located {
        doc_id: doc_id.clone(),
        start,
        end,
        found: Vec::new(),
        by: FoundBy::Extraction,
        refused: 0,
        below: 0,
        locate_not_used: None,
    };
    let keep = |out: &mut Located, start: usize, end: usize, text: &str, f: Found| {
        if !in_passage(&source, (out.start, out.end), start, end, text) {
            out.refused += 1;
        } else if !out.found.iter().any(|x| (x.start, x.end) == (start, end)) {
            out.found.push(f);
        }
    };
    match locate {
        None => out.locate_not_used = Some("no host this project may use serves Locate".into()),
        Some(locate) => match locate(&passage, what).await {
            Ok(LocateSaid::Spans(spans)) => {
                out.by = FoundBy::Locate;
                for s in spans {
                    let score = (s.score.clamp(0.0, 1.0) * 1000.0).round() as u16;
                    if score < LOCATE_AT_LEAST {
                        out.below += 1;
                        continue;
                    }
                    // The state is the passage's own text: its place in the source is the
                    // passage's start further on.
                    let (from, to) = (start + s.start, start + s.end);
                    keep(
                        &mut out,
                        from,
                        to,
                        &s.text,
                        Found {
                            doc_id: doc_id.clone(),
                            start: from,
                            end: to,
                            text: s.text.clone(),
                            score: Some(score),
                            by: FoundBy::Locate,
                        },
                    );
                }
                out.found.sort_by_key(|f| (f.start, f.end));
                return Ok(out);
            }
            Ok(LocateSaid::TooLong) => {
                out.locate_not_used = Some("the passage is longer than Locate reads".into());
            }
            Err(e) => out.locate_not_used = Some(format!("Locate did not answer: {}", e.message)),
        },
    }
    // The extraction there is: what it wrote for this passage, each span through the same check.
    let graph = Graph::with_ontology(store, ontology.clone())?;
    for ev in graph.evidence(&EvidenceOf::Passage {
        doc_id: doc_id.clone(),
        start,
        end,
    })? {
        keep(
            &mut out,
            ev.start,
            ev.end,
            &ev.snippet,
            Found {
                doc_id: doc_id.clone(),
                start: ev.start,
                end: ev.end,
                text: ev.snippet.clone(),
                score: None,
                by: FoundBy::Extraction,
            },
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
