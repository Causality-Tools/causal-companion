//! Summaries of summaries (S128): each folder summarised from its documents' summaries and its
//! subfolders', bottom up, to the whole project (the folder ""), so a question across everything
//! reads what matters across it first. Each sentence rests on the summary sentences it names, and so
//! on their passages; a sentence that names none it was shown is left out and counted.

use crate::{ExtractError, summaries};
use cc_catalogue::Entry;
use cc_store::{ProjectStore, Val};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const SYSTEM: &str = "You summarise a folder of documents from the summaries of what it holds, for \
someone who will answer questions across the whole folder. Write three to eight sentences: what the \
folder is for, then what matters most across it: the decisions, priorities, plans, figures and names a \
question would turn on. Where its documents differ, prefer the one that says it plans or decides, and \
the newest. Give each sentence, in rests_on, the numbers of the summary sentences it rests on, such as \
\"S3\". Write only what those sentences say. Plain British English.";

/// The passages a folder's sentence rests on: (document, start, end) in characters.
pub type Span = (String, usize, usize);

/// One sentence of a folder's summary and the passages it rests on.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FolderSentence {
    pub text: String,
    pub spans: Vec<Span>,
}

/// A folder's summary as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderSummary {
    /// The folder's path in the project, "" for the whole project.
    pub folder: String,
    pub sentences: Vec<FolderSentence>,
    pub dropped: usize,
    pub problem: Option<String>,
}

/// What summarising the folders did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderReport {
    pub written: usize,
    pub unchanged: usize,
    /// Folders not summarised, with why; tried again next time.
    pub failed: Vec<(String, String)>,
}

impl FolderReport {
    pub fn words(&self) -> String {
        let mut s = format!(
            "Folder summaries: {} written, {} unchanged",
            self.written, self.unchanged
        );
        if !self.failed.is_empty() {
            s.push_str(&format!(", {} not summarised", self.failed.len()));
        }
        s.push('.');
        // Each folder not summarised is named with why, and tried again next time (S128).
        if !self.failed.is_empty() {
            let named: Vec<String> = self
                .failed
                .iter()
                .map(|(folder, why)| {
                    let name = if folder.is_empty() {
                        "the whole project"
                    } else {
                        folder.as_str()
                    };
                    format!("{name} ({})", why.trim().trim_end_matches('.'))
                })
                .collect();
            s.push_str(&format!(
                " Not summarised, and tried again next time: {}.",
                named.join("; ")
            ));
        }
        s
    }
}

fn schema() -> Value {
    json!({
        "type": "object",
        "required": ["sentences"],
        "additionalProperties": false,
        "properties": {"sentences": {"type": "array", "minItems": 1, "maxItems": 8, "items": {
            "type": "object",
            "required": ["text", "rests_on"],
            "additionalProperties": false,
            "properties": {
                "text": {"type": "string"},
                "rests_on": {"type": "array", "minItems": 1, "items": {"type": "string"}}
            }
        }}}
    })
}

fn version() -> String {
    let mut h = Sha256::new();
    h.update(SYSTEM.as_bytes());
    h.update(schema().to_string().as_bytes());
    hex::encode(&h.finalize()[..8])
}

/// The folder a path is in: `a/b/c.md` is in `a/b`; `c.md` in "".
fn parent(path: &str) -> String {
    path.rsplit_once('/')
        .map_or(String::new(), |(dir, _)| dir.to_string())
}

/// Every folder holding one of `summarised`, each document's path found in `paths`, and every folder
/// above it, each once.
fn holding<'a>(
    paths: &BTreeMap<String, String>,
    summarised: impl Iterator<Item = &'a crate::Summary>,
) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    for s in summarised {
        let mut f = parent(paths.get(&s.doc_id).map_or("", String::as_str));
        loop {
            if !folders.contains(&f) {
                folders.push(f.clone());
            }
            if f.is_empty() {
                break;
            }
            f = parent(&f);
        }
    }
    folders
}

/// The most passages a folder's sentence carries.
const SPANS_PER_SENTENCE: usize = 4;

/// Summarises every folder, deepest first, from what is in it, unless its input is as it was.
pub async fn summarise_folders(
    store: &ProjectStore,
    call: impl AsyncFn(&str, &str, &Value) -> Result<String, Entry>,
) -> Result<FolderReport, ExtractError> {
    store.migrate(crate::MIGRATIONS)?;
    let listed = cc_ingest::documents(store)?;
    let paths: BTreeMap<String, String> = listed
        .iter()
        .map(|d| (d.id.clone(), d.path.clone()))
        .collect();
    // Each document named with its own date and status, so the newest and the plan can be preferred.
    let labels: BTreeMap<String, String> =
        listed.iter().map(|d| (d.id.clone(), d.label())).collect();
    // Every folder that holds a summarised document that may answer, and every folder above it: one
    // whose file is gone or left out of the evidence feeds no folder's summary (S316, ADR 0073).
    let answering = cc_ingest::answering(store)?;
    let docs: Vec<_> = summaries(store)?
        .into_iter()
        .filter(|s| answering.contains(&s.doc_id))
        .collect();
    let mut folders = holding(&paths, docs.iter().filter(|s| s.problem.is_none()));
    // A folder still holding a document that may answer keeps its summary when that document's own
    // summary failed this pass on the text the folder's was written from: it is not written again
    // from it, and is not dropped for it.
    let keep = holding(&paths, docs.iter());
    let failed: Vec<&str> = docs
        .iter()
        .filter(|s| s.problem.is_some())
        .map(|s| s.doc_id.as_str())
        .collect();
    // The hash of the text each document's summary was written from, which its passages count
    // characters in.
    let summarised_from: BTreeMap<String, String> = store
        .db()
        .rows("SELECT doc_id, text_hash FROM doc_summary", &[])?
        .iter()
        .map(|r| Ok((r.text(0)?.to_string(), r.text(1)?.to_string())))
        .collect::<Result<_, cc_store::StoreError>>()?;
    let mut text_now: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut done: BTreeMap<String, FolderSummary> = BTreeMap::new();
    // Before any folder is asked about, so it holds however the pass below ends (a failed subfolder
    // leaves its parents nothing to rewrite from, a cancelled pass stops part way): a folder left
    // holding nothing that answers keeps no summary of what was in it, and none kept rests on a
    // document that may not answer or whose text is not the text it was written from.
    for r in store.db().rows(
        "SELECT folder, sentences, dropped, problem, rests_on FROM folder_summary",
        &[],
    )? {
        let f = r.text(0)?;
        let sentences: Vec<FolderSentence> = serde_json::from_str(r.text(1)?).unwrap_or_default();
        let cited: Vec<&str> = sentences
            .iter()
            .flat_map(|x| x.spans.iter().map(|(d, _, _)| d.as_str()))
            .collect();
        let rests_on_gone = cited.iter().any(|d| !answering.contains(*d));
        let written_from: Option<BTreeMap<String, String>> =
            r.opt_text(4)?.and_then(|j| serde_json::from_str(j).ok());
        let text_changed = match &written_from {
            Some(from) => {
                let mut changed = cited.iter().any(|d| !from.contains_key(*d));
                for (d, h) in from {
                    if changed {
                        break;
                    }
                    if !text_now.contains_key(d) {
                        let now =
                            cc_ingest::parsed(store, d)?.map(|p| crate::summary::hash(&p.text));
                        text_now.insert(d.clone(), now);
                    }
                    changed = text_now[d].as_ref() != Some(h);
                }
                changed
            }
            // Written before the text it rests on was kept: whether a document's text changed is not
            // known, so it is dropped once one of them is not summarised.
            None => cited.iter().any(|d| failed.contains(d)),
        };
        if rests_on_gone || text_changed || !keep.iter().any(|kept| kept == f) {
            store
                .db()
                .exec("DELETE FROM folder_summary WHERE folder = ?", &[f.into()])?;
        } else if !folders.contains(&f.to_string()) && r.opt_text(3)?.is_none() {
            // Kept and not written again this pass: the folders above it are written from it as from
            // one written now.
            done.insert(
                f.to_string(),
                FolderSummary {
                    folder: f.to_string(),
                    sentences,
                    dropped: usize::try_from(r.int(2)?).unwrap_or(0),
                    problem: None,
                },
            );
        }
    }
    folders.sort_by_key(|f| {
        std::cmp::Reverse(if f.is_empty() {
            0
        } else {
            f.matches('/').count() + 1
        })
    });
    let (version, schema) = (version(), schema());
    let mut report = FolderReport::default();
    // A folder's summary is written from the documents in it and the folders directly under it, so
    // the folders of one depth rest on none of each other: each depth is prepared, asked for
    // together (S331), then kept, deepest first. How many calls a host takes at once is the caller's
    // to hold.
    struct Asked {
        folder: String,
        name: String,
        items: Vec<(String, String, Vec<Span>)>,
        input_hash: String,
        rests_on: String,
        user: String,
    }
    let depth = |f: &str| {
        if f.is_empty() {
            0
        } else {
            f.matches('/').count() + 1
        }
    };
    let mut at = 0;
    while at < folders.len() {
        let level = depth(&folders[at]);
        let end = at
            + folders[at..]
                .iter()
                .take_while(|f| depth(f) == level)
                .count();
        let mut asked: Vec<Asked> = Vec::new();
        for folder in &folders[at..end] {
            let folder = folder.clone();
            // Its input: each document directly in it, then each subfolder directly under it.
            let mut items: Vec<(String, String, Vec<Span>)> = Vec::new();
            for s in docs.iter().filter(|s| s.problem.is_none()) {
                let path = paths.get(&s.doc_id).cloned().unwrap_or_default();
                if parent(&path) == folder {
                    let label = labels.get(&s.doc_id).cloned().unwrap_or(path);
                    for x in &s.sentences {
                        items.push((
                            label.clone(),
                            x.text.clone(),
                            vec![(s.doc_id.clone(), x.start, x.end)],
                        ));
                    }
                }
            }
            for (sub, summary) in &done {
                if !sub.is_empty() && parent(sub) == folder {
                    for x in &summary.sentences {
                        items.push((format!("folder {sub}"), x.text.clone(), x.spans.clone()));
                    }
                }
            }
            if items.is_empty() {
                continue;
            }
            let listing: String = items
                .iter()
                .enumerate()
                .map(|(i, (from, text, _))| format!("S{} ({from}): {text}\n", i + 1))
                .collect();
            let name = if folder.is_empty() {
                "the whole project".to_string()
            } else {
                format!("the folder {folder}")
            };
            // The passages each item rests on are part of its input as well as its words: the same words
            // resting on a document whose file is gone are not the same input.
            let input_hash = hex::encode(Sha256::digest(
                serde_json::to_string(&items).unwrap_or_default().as_bytes(),
            ));
            // The text each document its input rests on was summarised from.
            let rests_on: BTreeMap<&str, &str> = items
                .iter()
                .flat_map(|(_, _, spans)| spans.iter().map(|(d, _, _)| d.as_str()))
                .filter_map(|d| summarised_from.get(d).map(|h| (d, h.as_str())))
                .collect();
            let rests_on = serde_json::to_string(&rests_on).unwrap_or_else(|_| "{}".into());
            let kept = store.db().rows(
                "SELECT sentences, dropped, rests_on FROM folder_summary
                 WHERE folder = ?1 AND input_hash = ?2 AND version = ?3 AND problem IS NULL",
                &[
                    Val::from(&folder),
                    Val::from(&input_hash),
                    Val::from(&version),
                ],
            )?;
            if let Some(r) = kept.first() {
                // One written before the text it rests on was kept learns it here, from the same input.
                if r.opt_text(2)? != Some(rests_on.as_str()) {
                    store.db().exec(
                        "UPDATE folder_summary SET rests_on = ?1 WHERE folder = ?2",
                        &[Val::from(&rests_on), Val::from(&folder)],
                    )?;
                }
                done.insert(
                    folder.clone(),
                    FolderSummary {
                        folder: folder.clone(),
                        sentences: serde_json::from_str(r.text(0)?).unwrap_or_default(),
                        dropped: usize::try_from(r.int(1)?).unwrap_or(0),
                        problem: None,
                    },
                );
                report.unchanged += 1;
                continue;
            }
            asked.push(Asked {
                user: format!("What {name} holds, as numbered summary sentences:\n\n{listing}"),
                folder,
                name,
                items,
                input_hash,
                rests_on,
            });
        }
        at = end;
        let replies =
            futures_util::future::join_all(asked.iter().map(|a| call(SYSTEM, &a.user, &schema)))
                .await;
        for (a, reply) in asked.into_iter().zip(replies) {
            let Asked {
                folder,
                name,
                items,
                input_hash,
                rests_on,
                ..
            } = a;
            let mut summary = FolderSummary {
                folder: folder.clone(),
                sentences: Vec::new(),
                dropped: 0,
                problem: None,
            };
            match reply {
                Ok(raw) => {
                    let v: Value = serde_json::from_str(raw.trim()).unwrap_or(Value::Null);
                    for s in v["sentences"].as_array().into_iter().flatten() {
                        let text = s["text"].as_str().unwrap_or_default().trim().to_string();
                        let mut spans: Vec<Span> = Vec::new();
                        for id in s["rests_on"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                        {
                            let n: Option<usize> =
                                id.trim().trim_start_matches(['S', 's']).parse().ok();
                            if let Some((_, _, sp)) =
                                n.and_then(|n| n.checked_sub(1)).and_then(|i| items.get(i))
                            {
                                for x in sp {
                                    if spans.len() < SPANS_PER_SENTENCE && !spans.contains(x) {
                                        spans.push(x.clone());
                                    }
                                }
                            }
                        }
                        if text.is_empty() || spans.is_empty() {
                            summary.dropped += 1;
                        } else {
                            summary.sentences.push(FolderSentence { text, spans });
                        }
                    }
                    if summary.sentences.is_empty() {
                        summary.problem = Some(
                            "no sentence of it rested on a summary sentence it was shown".into(),
                        );
                    }
                }
                Err(e) => summary.problem = Some(e.message),
            }
            store.db().exec(
                "INSERT OR REPLACE INTO folder_summary
                     (folder, input_hash, version, sentences, dropped, problem, rests_on)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                &[
                    Val::from(&folder),
                    Val::from(&input_hash),
                    Val::from(&version),
                    Val::from(
                        serde_json::to_string(&summary.sentences).unwrap_or_else(|_| "[]".into()),
                    ),
                    Val::Int(i64::try_from(summary.dropped).unwrap_or(0)),
                    summary.problem.as_deref().map_or(Val::Null, Val::from),
                    Val::from(&rests_on),
                ],
            )?;
            match &summary.problem {
                Some(why) => report.failed.push((name, why.clone())),
                None => report.written += 1,
            }
            done.insert(folder, summary);
        }
    }
    Ok(report)
}

/// Every folder's summary as kept, the whole project first, then by folder.
pub fn folder_summaries(store: &ProjectStore) -> Result<Vec<FolderSummary>, cc_store::StoreError> {
    store.migrate(crate::MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT folder, sentences, dropped, problem FROM folder_summary ORDER BY folder",
        &[],
    )?;
    rows.iter()
        .map(|r| {
            Ok(FolderSummary {
                folder: r.text(0)?.to_string(),
                sentences: serde_json::from_str(r.text(1)?).unwrap_or_default(),
                dropped: usize::try_from(r.int(2)?).unwrap_or(0),
                problem: r.opt_text(3)?.map(str::to_string),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
