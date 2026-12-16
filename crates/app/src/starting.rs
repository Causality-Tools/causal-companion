//! What a question starts from (S431, ADR 0141): what fits it, within one reading.
//!
//! A large folder's summaries alone are many readings, so a run that starts from every one of them
//! reads about each document before it answers anything. Here a question starts from the project's own
//! summary, then the summaries of the documents search finds for it and of the folders they are in,
//! then the passages themselves and the map's links around what the question names.
//!
//! - **Which documents fit is search's answer**, as System One reordered its passages (S136): no
//!   document's summary is asked about by itself.
//! - **All of it fits one reading**, counted as the core counts it ([`cc_core::material_chars`]), so a
//!   run never starts by reading in parts. What does not fit is left out, the least fitting first.
//! - **Each sentence of a summary is shown with its passage**, and is kept under that passage's key, so
//!   a claim cites the passage and never the summary (ADR 0071).
//!
//! The start before it, every summary and the documents System One chose to read whole, is
//! [`App::ask_material`], parked behind [`crate::Levers::every_summary`].
//!
//! Specified on the Causal Companion wiki: Asking.md (Before the run: the material).

use crate::work::{DRAWN_LEAST, StartedFrom, drawn_knows, graph_around, span};
use crate::{AppError, Levers, Result};
use cc_catalogue::Catalogued;
use cc_core::{HandleKind, Material};
use cc_store::ProjectStore;
use std::collections::{BTreeMap, BTreeSet};

/// How many documents' summaries a question may start from (`assumption`).
pub(crate) const DOCUMENTS: usize = 8;

/// How many of those documents' folders are summarised beside them, nearest first (`assumption`).
const FOLDERS: usize = 4;

/// The most sentences of one document's summary: a long document's runs on, and the passages search
/// found say the rest (`assumption`).
const SENTENCES: usize = 6;

/// The share of the reading the summaries may take: the rest is the passages'.
const SUMMARIES_SHARE: usize = 2;

/// Material gathered within a reading, each passage once.
struct Gathered {
    items: Vec<Material>,
    keys: BTreeSet<String>,
    left: usize,
}

impl Gathered {
    fn within(chars: usize) -> Self {
        Gathered {
            items: Vec::new(),
            keys: BTreeSet::new(),
            left: chars,
        }
    }

    /// Keeps `m` if its passage is not there yet and it fits what is left; says whether it did.
    fn add(&mut self, m: Material) -> bool {
        let size = cc_core::material_chars(&m);
        if size > self.left || self.keys.contains(&m.key) {
            return false;
        }
        self.left -= size;
        self.keys.insert(m.key.clone());
        self.items.push(m);
        true
    }
}

/// The documents' texts, each read once, to show a sentence with its passage's own words.
struct Texts<'a> {
    store: &'a ProjectStore,
    read: BTreeMap<String, Vec<char>>,
}

impl Texts<'_> {
    fn words(&mut self, doc: &str, start: usize, end: usize) -> Result<String> {
        if !self.read.contains_key(doc) {
            let text = cc_ingest::parsed(self.store, doc)?.map_or_else(String::new, |p| p.text);
            self.read.insert(doc.to_string(), text.chars().collect());
        }
        let t = &self.read[doc];
        let words: String = t[start.min(t.len())..end.min(t.len())].iter().collect();
        Ok(words.split_whitespace().collect::<Vec<_>>().join(" "))
    }

    /// A sentence the map wrote, shown with the passage it was written from and kept under it.
    fn sentence(
        &mut self,
        text: &str,
        whose: &str,
        (doc, start, end): (&str, usize, usize),
    ) -> Result<Material> {
        Ok(Material {
            kind: HandleKind::Evidence,
            key: span(doc, start, end),
            text: format!(
                "{text} (summary of {whose}) Its passage: \"{}\"",
                self.words(doc, start, end)?
            ),
        })
    }
}

/// A passage search found, as a run is shown it: its words, its document and the section it is in.
fn passage(h: &cc_ingest::ChunkHit, path: &str) -> Material {
    Material {
        kind: HandleKind::Evidence,
        key: span(&h.chunk.doc_id, h.chunk.start, h.chunk.end),
        text: match &h.chunk.heading {
            Some(under) => format!("{} ({path}, under {under})", h.chunk.text),
            None => format!("{} ({path})", h.chunk.text),
        },
    }
}

/// The folders holding `path`, nearest first, the project itself left out.
fn folders_of(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = path;
    while let Some((folder, _)) = at.rsplit_once('/') {
        out.push(folder.to_string());
        at = folder;
    }
    out
}

/// What `question` starts from, within `room` characters as the core counts them: `passages` are
/// search's, best first.
pub(crate) fn material(
    levers: &Levers,
    store: &ProjectStore,
    drawn: &[cc_ingest::Drawn<'_>],
    question: &str,
    passages: &[cc_ingest::ChunkHit],
    room: usize,
) -> Result<(Vec<Material>, StartedFrom)> {
    let docs = cc_ingest::documents(store)?;
    let labels: BTreeMap<String, String> = docs.iter().map(|d| (d.id.clone(), d.label())).collect();
    // A passage from a project drawn on is named under it (S158).
    let paths: BTreeMap<String, String> = cc_ingest::documents_across(store, drawn)?
        .into_iter()
        .map(|d| (d.id, d.path))
        .collect();
    let path = |id: &str| paths.get(id).cloned().unwrap_or_else(|| id.to_string());
    // A document whose file is gone answers nothing (S313, ADR 0073).
    let answering = cc_ingest::answering(store)?;
    let mut texts = Texts {
        store,
        read: BTreeMap::new(),
    };
    let mut started = StartedFrom::default();
    let mut given = Gathered::within(room / SUMMARIES_SHARE);

    // The documents search's passages are in, the best passage's first.
    let mut fitting: Vec<&str> = Vec::new();
    for h in passages {
        let doc = h.chunk.doc_id.as_str();
        if answering.contains(doc) && !fitting.contains(&doc) {
            fitting.push(doc);
        }
    }
    fitting.truncate(DOCUMENTS);

    if levers.summaries {
        let folders = cc_extract::folder_summaries(store).map_err(|e| AppError::Work(e.entry()))?;
        // The whole project's first, then the folders the best documents are in.
        let mut wanted = vec![String::new()];
        for doc in &fitting {
            for folder in folders_of(&path(doc)) {
                if !wanted.contains(&folder) && folders.iter().any(|f| f.folder == folder) {
                    wanted.push(folder);
                }
            }
        }
        wanted.truncate(FOLDERS + 1);
        for name in &wanted {
            let Some(f) = folders
                .iter()
                .find(|f| f.folder == *name && f.problem.is_none())
            else {
                continue;
            };
            let whose = match name.is_empty() {
                true => "the whole project".to_string(),
                false => format!("the folder {name}"),
            };
            let before = given.items.len();
            for x in &f.sentences {
                let Some((doc, start, end)) = x.spans.first() else {
                    continue;
                };
                if x.spans.iter().all(|(d, _, _)| answering.contains(d)) {
                    given.add(texts.sentence(&x.text, &whose, (doc, *start, *end))?);
                }
            }
            if given.items.len() > before {
                match name.is_empty() {
                    true => started.project = true,
                    false => started.folders += 1,
                }
            }
        }
        let summaries: BTreeMap<String, cc_extract::Summary> = cc_extract::summaries(store)
            .map_err(|e| AppError::Work(e.entry()))?
            .into_iter()
            .filter(|s| {
                s.problem.is_none() && !s.sentences.is_empty() && answering.contains(&s.doc_id)
            })
            .map(|s| (s.doc_id.clone(), s))
            .collect();
        started.summarised = summaries.len();
        for doc in &fitting {
            let Some(s) = summaries.get(*doc) else {
                continue;
            };
            let before = given.items.len();
            for (i, x) in s.sentences.iter().take(SENTENCES).enumerate() {
                // The first sentence names the document with its own date and status.
                let whose = match i {
                    0 => labels.get(*doc).cloned().unwrap_or_else(|| path(doc)),
                    _ => path(doc),
                };
                given.add(texts.sentence(&x.text, &whose, (doc, x.start, x.end))?);
            }
            let sentences = given.items.len() - before;
            started.sentences += sentences;
            started.summaries += usize::from(sentences > 0);
        }
    }

    // The map around the things the question names (S126).
    match graph_around(store, &answering, question, &|doc| doc.to_string(), &path) {
        Ok((quoted, things)) => {
            started.graph_things = things;
            for m in quoted {
                started.graph_quotes += usize::from(given.add(m));
            }
        }
        Err(_) => started.graph_unread = true,
    }
    // What each project drawn on knows about the question (S171).
    for d in drawn {
        let (items, from) = drawn_knows(d, question, DRAWN_LEAST, &path);
        for m in items {
            given.add(m);
        }
        started.drawn.push(from);
    }

    // The passages themselves take what the reading has left.
    given.left += room - room / SUMMARIES_SHARE;
    for h in passages.iter().take(crate::work::ASK_PASSAGES) {
        let m = passage(h, &path(&h.chunk.doc_id));
        started.passages += usize::from(given.add(m));
    }
    Ok((given.items, started))
}
