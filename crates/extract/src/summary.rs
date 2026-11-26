//! A summary of each document (S125): a few sentences, each resting on a passage copied from the
//! document and found in its text, written when the document is mapped and again only when its text
//! changes. A question across the whole folder reads them all at once (ADR 0061).

use crate::{MIGRATIONS, Owed, find_quote};
use cc_catalogue::Entry;
use cc_store::{ProjectStore, Val};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The most characters of a document one summary call reads; a longer one is summarised in parts,
/// their sentences kept together in order.
pub const SUMMARY_PART_CHARS: usize = 40_000;

/// One summary sentence for about this many characters of a part, at least [`MIN_SENTENCES`] and at
/// most [`MAX_SENTENCES`] (an assumption). Three to eight for every document left a 14,000-character
/// strategy page with eight sentences, all from its first fifth (Arc Q, 6 November 2026).
pub const CHARS_PER_SENTENCE: usize = 1_500;
pub const MIN_SENTENCES: usize = 3;
pub const MAX_SENTENCES: usize = 20;

/// How many sentences a part of this many characters is summarised in.
pub fn sentence_budget(chars: usize) -> usize {
    chars
        .div_ceil(CHARS_PER_SENTENCE)
        .clamp(MIN_SENTENCES, MAX_SENTENCES)
}

/// The instructions, with `{n}` for the part's sentence budget.
const SYSTEM: &str = "You summarise one document for someone who will answer questions across many \
documents and cannot read them all. Write {n} sentences: first what the document is, then the facts, \
decisions, figures, names and dates in it that a question might turn on. Spread them over the whole \
document: take from each of its sections, the last as well as the first. Give each sentence a quote: a \
short passage copied word for word from the document that the sentence rests on. Write only what the \
document says. Plain British English.";

fn instructions(n: usize) -> String {
    SYSTEM.replace("{n}", &n.to_string())
}

/// One sentence of a summary and the passage it rests on, in characters of the parsed text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SummarySentence {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// A document's summary as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub doc_id: String,
    pub sentences: Vec<SummarySentence>,
    /// Sentences left out because their passage is not in the text.
    pub dropped: usize,
    /// Why it could not be summarised, when it could not; tried again next time.
    pub problem: Option<String>,
}

/// What summarising one document did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Summarised {
    /// Its text and the prompt are as they were: no call made.
    Unchanged,
    Written(Summary),
    /// Not summarised, with why; the source page says so, and the next mapping tries again.
    Failed(Summary),
}

/// The schema a summary call answers to, for a budget of `n` sentences.
pub fn summary_schema(n: usize) -> Value {
    json!({
        "type": "object",
        "required": ["sentences"],
        "additionalProperties": false,
        "properties": {"sentences": {"type": "array", "minItems": 1, "maxItems": n, "items": {
            "type": "object",
            "required": ["text", "quote"],
            "additionalProperties": false,
            "properties": {"text": {"type": "string"}, "quote": {"type": "string"}}
        }}}
    })
}

fn version() -> String {
    let mut h = Sha256::new();
    h.update(SYSTEM.as_bytes());
    h.update(crate::MATCHER.as_bytes());
    h.update(summary_schema(0).to_string().as_bytes());
    h.update(format!("{CHARS_PER_SENTENCE} {MIN_SENTENCES} {MAX_SENTENCES}").as_bytes());
    hex::encode(&h.finalize()[..8])
}

/// The hash a document's text is kept under, so what was written from it is known to be of it.
pub(crate) fn hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Parts of at most [`SUMMARY_PART_CHARS`], cut at a blank line where one is near.
fn parts(text: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let mut end = (start + SUMMARY_PART_CHARS).min(chars.len());
        if end < chars.len()
            && let Some(cut) = (start + SUMMARY_PART_CHARS / 2..end)
                .rev()
                .find(|&i| chars[i] == '\n' && chars.get(i + 1) == Some(&'\n'))
        {
            end = cut;
        }
        out.push((start, chars[start..end].iter().collect()));
        start = end;
    }
    out
}

/// What [`summarise_document`] would still ask a model about this document (S047): nothing when its
/// summary is written from its text and the prompt as they are, or when it has no text to summarise;
/// a first summary; or one tried on this text before that failed, with why.
pub fn summary_owed(store: &ProjectStore, doc_id: &str) -> Result<Owed, cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    let Some(parsed) = cc_ingest::parsed(store, doc_id).ok().flatten() else {
        return Ok(Owed::Nothing);
    };
    if parts(&parsed.text).is_empty() {
        return Ok(Owed::Nothing);
    }
    let kept = store.db().rows(
        "SELECT problem FROM doc_summary WHERE doc_id = ?1 AND text_hash = ?2 AND version = ?3",
        &[
            Val::from(doc_id),
            Val::from(&hash(&parsed.text)),
            Val::from(&version()),
        ],
    )?;
    Ok(match kept.first() {
        None => Owed::Untried,
        Some(r) => match r.opt_text(0)? {
            None => Owed::Nothing,
            Some(why) => Owed::FailedBefore(vec![why.to_string()]),
        },
    })
}

/// Summarises one document through `call`, unless its text and the prompt are unchanged since its
/// summary was written. A sentence whose quote is not in the text is left out and counted.
pub async fn summarise_document(
    store: &ProjectStore,
    doc_id: &str,
    call: impl AsyncFn(&str, &str, &Value) -> Result<String, Entry>,
) -> Result<Summarised, cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    let Some(parsed) = cc_ingest::parsed(store, doc_id).ok().flatten() else {
        return Ok(Summarised::Unchanged);
    };
    let (text_hash, version) = (hash(&parsed.text), version());
    let kept = store.db().rows(
        "SELECT 1 FROM doc_summary WHERE doc_id = ?1 AND text_hash = ?2 AND version = ?3 AND problem IS NULL",
        &[Val::from(doc_id), Val::from(&text_hash), Val::from(&version)],
    )?;
    if !kept.is_empty() {
        return Ok(Summarised::Unchanged);
    }
    let mut summary = Summary {
        doc_id: doc_id.to_string(),
        sentences: Vec::new(),
        dropped: 0,
        problem: None,
    };
    for (offset, part) in parts(&parsed.text) {
        let user = format!("The document:\n\n{part}");
        let n = sentence_budget(part.chars().count());
        match call(&instructions(n), &user, &summary_schema(n)).await {
            Ok(raw) => {
                let v: Value = serde_json::from_str(raw.trim()).unwrap_or(Value::Null);
                for s in v["sentences"].as_array().into_iter().flatten() {
                    let (Some(text), Some(quote)) = (s["text"].as_str(), s["quote"].as_str())
                    else {
                        summary.dropped += 1;
                        continue;
                    };
                    match find_quote(&part, quote) {
                        Some((start, end, _)) => summary.sentences.push(SummarySentence {
                            text: text.trim().to_string(),
                            start: offset + start,
                            end: offset + end,
                        }),
                        None => summary.dropped += 1,
                    }
                }
            }
            Err(e) => {
                summary.problem = Some(e.message);
                break;
            }
        }
    }
    if summary.problem.is_none() && summary.sentences.is_empty() {
        summary.problem =
            Some("no sentence of it rested on a passage found in the document".into());
    }
    store.db().exec(
        "INSERT OR REPLACE INTO doc_summary (doc_id, text_hash, version, sentences, dropped, problem)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        &[
            Val::from(doc_id),
            Val::from(&text_hash),
            Val::from(&version),
            Val::from(serde_json::to_string(&summary.sentences).unwrap_or_else(|_| "[]".into())),
            Val::Int(i64::try_from(summary.dropped).unwrap_or(0)),
            summary.problem.as_deref().map_or(Val::Null, Val::from),
        ],
    )?;
    Ok(match summary.problem {
        Some(_) => Summarised::Failed(summary),
        None => Summarised::Written(summary),
    })
}

/// Every document's summary as kept, failed ones with their problem, in document order.
pub fn summaries(store: &ProjectStore) -> Result<Vec<Summary>, cc_store::StoreError> {
    store.migrate(MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT s.doc_id, s.sentences, s.dropped, s.problem
         FROM doc_summary s JOIN document d ON d.id = s.doc_id ORDER BY d.path",
        &[],
    )?;
    rows.iter()
        .map(|r| {
            Ok(Summary {
                doc_id: r.text(0)?.to_string(),
                sentences: serde_json::from_str(r.text(1)?).unwrap_or_default(),
                dropped: usize::try_from(r.int(2)?).unwrap_or(0),
                problem: r.opt_text(3)?.map(str::to_string),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
