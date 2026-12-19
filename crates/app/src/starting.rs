//! What a question starts from (S431, S432, ADR 0141): what fits it, within one reading, the Wiki and
//! the map first.
//!
//! A large folder's summaries alone are many readings, so a run that starts from every one of them
//! reads about each document before it answers anything. Here a question starts from what the map has
//! already made, in this order: the person's own Wiki pages search finds for it; the project's summary
//! and the overview of the Wiki's front page; the summaries of the folders the fitting documents are in;
//! the overviews of the app's pages the Wiki's search finds; the map's links around what the question
//! names; and the summaries of the documents that fit. Search's passages are kept apart ([`Start`]):
//! the core reads them too only where System One is not sure the rest answers the question, the best
//! first, as many as the reading still holds (S433).
//!
//! - **Which documents fit is search's answer**, as System One reordered its passages (S136): no
//!   document's summary is asked about by itself.
//! - **All of it fits one reading**, counted as the core counts it ([`cc_core::material_chars`]), so a
//!   run never starts by reading in parts. What does not fit is left out, the least fitting first.
//! - **Each sentence of a summary or an overview is shown with its passage**, and is kept under that
//!   passage's key, so a claim cites the passage and never the page or the summary (ADR 0071). A
//!   sentence whose passage no longer reads as the page quotes it is left out.
//!
//! The start before it, every summary and the documents System One chose to read whole, is
//! [`App::ask_material`], parked behind [`crate::Levers::every_summary`].
//!
//! Specified on the Causal Companion wiki: Asking.md (Before the run: the material).

use crate::work::{DRAWN_LEAST, StartedFrom, drawn_knows, graph_around, span};
use crate::{AppError, Levers, Result};
use cc_catalogue::Catalogued;
use cc_core::{HandleKind, Material};
use cc_models::{Answer, DecisionModel, OllamaSystemOne, Question};
use cc_store::ProjectStore;
use futures_util::StreamExt;
use std::collections::{BTreeMap, BTreeSet};

/// How many documents' summaries a question may start from (`assumption`).
pub(crate) const DOCUMENTS: usize = 8;

/// How many of those documents' folders are summarised beside them, nearest first (`assumption`).
const FOLDERS: usize = 4;

/// The most sentences of one document's summary: a long document's runs on, and the passages search
/// found say the rest (`assumption`).
const SENTENCES: usize = 6;

/// The share of the reading the Wiki and the map may take: the rest is the passages'.
const WIKI_SHARE: usize = 2;

/// The most the Wiki and the map may take whatever the reading, in characters: a quick answer is
/// written from little (`assumption`).
pub(crate) const WIKI_CHARS: usize = 20_000;

/// How many of the app's own Wiki pages a question may start from beside the front page, and how many
/// of the Wiki's hits are looked through for them (`assumption`).
const PAGES: usize = 3;
const PAGES_SEARCHED: usize = 30;

/// How many of the passages an overview's sentence cites are shown with it (`assumption`).
const PASSAGES_A_SENTENCE: usize = 2;

/// Among how many of search's best passages one of the person's own Wiki pages is read first: past
/// them it does not fit the question (`assumption`).
const OWN_WITHIN: usize = 10;

/// How much of a page's quote must still stand in its passage for the page to be taken at its word.
const QUOTE_CHECKED: usize = 60;

/// What a question starts from.
#[derive(Debug, Clone, Default)]
pub(crate) struct Start {
    /// The Wiki's and the map's, each piece under the passage behind it.
    pub wiki: Vec<Material>,
    /// Search's passages, read where the Wiki's is not enough.
    pub passages: Vec<Material>,
    pub started: StartedFrom,
}

/// How many of the documents search's passages are in System One is asked about, to open the page that
/// answers (`assumption`): asked side by side, about a second for them all.
const PAGES_ASKED: usize = 12;

/// How many pages a question opens whole, and the longest one it opens, in characters: a page, not a
/// report (`assumption`).
const PAGES_OPENED: usize = 2;
const PAGE_CHARS: usize = 14_000;

/// How much of a page's opening System One is shown to judge it (`assumption`).
const PAGE_OPENING: usize = 1_500;

/// The yes at or above which a page is opened (`assumption`).
const PAGE_LINE: f64 = 0.5;

/// The pages that hold what `question` asks for (S434), best first, as System One reads each one's path
/// and opening: at most [`PAGES_OPENED`] of the documents search's passages are in, the person's own
/// Wiki pages asked about and opened before the rest. Search finds a page by its scraps, and a page is
/// often the answer where none of its scraps is. With no System One none is opened, and the passages
/// speak for themselves. When it does not answer, the pages it did judge are opened, no page after the
/// first it could not judge is asked about, and why is given in plain words (S445): its silence about a
/// page is never read as a no.
pub(crate) async fn pages_that_fit(
    s1: Option<&OllamaSystemOne>,
    store: &ProjectStore,
    question: &str,
    passages: &[cc_ingest::ChunkHit],
) -> Result<(Vec<String>, Option<String>)> {
    let Some(s1) = s1 else {
        return Ok((Vec::new(), None));
    };
    let own = own_pages(store)?;
    let answering = cc_ingest::answering(store)?;
    let paths: BTreeMap<String, String> = cc_ingest::documents(store)?
        .into_iter()
        .map(|d| (d.id, d.path))
        .collect();
    // Each document once, in the order of its best passage, the person's own pages first.
    let mut asked: Vec<(&str, &str, bool)> = Vec::new();
    for h in passages {
        let doc = h.chunk.doc_id.as_str();
        if let Some(path) = paths.get(doc)
            && answering.contains(doc)
            && !asked.iter().any(|(d, _, _)| *d == doc)
        {
            asked.push((doc, path, is_own(&own, path)));
        }
    }
    asked.sort_by_key(|(_, _, theirs)| !theirs);
    asked.truncate(PAGES_ASKED);
    let mut states = Vec::new();
    for (doc, path, theirs) in asked {
        let text = cc_ingest::parsed(store, doc)?.map_or_else(String::new, |p| p.text);
        if text.trim().is_empty() || text.chars().count() > PAGE_CHARS {
            continue;
        }
        let opening: String = text.chars().take(PAGE_OPENING).collect();
        states.push((
            doc.to_string(),
            theirs,
            format!("Question: {question}\n\nDocument: {path}\n{opening}"),
        ));
    }
    let qs: BTreeMap<String, Question> = [(
        "read".to_string(),
        Question::Noul {
            instructions: crate::work::WHOLE_QUESTION.to_string(),
        },
    )]
    .into_iter()
    .collect();
    let s1 = s1.clone().for_task("open-page");
    let pages = states.len();
    let mut asked = futures_util::stream::iter(states)
        .map(|(doc, theirs, state)| {
            let (s1, qs) = (s1.clone(), qs.clone());
            async move {
                match s1.decide(&state, &qs).await {
                    Ok(a) => Ok(match a.get("read") {
                        Some(Answer::Noul { yes, .. }) => Some((doc, theirs, *yes)),
                        _ => None,
                    }),
                    Err(e) => Err(e.entry().message),
                }
            }
        })
        .buffered(crate::work::RERANK_AT_ONCE);
    let mut scored: Vec<(String, bool, f64)> = Vec::new();
    let (mut judged, mut failed) = (0usize, None);
    while let Some(said) = asked.next().await {
        match said {
            Ok(page) => {
                judged += 1;
                scored.extend(page);
            }
            // Nothing more is asked of a decision model that is not answering.
            Err(why) => {
                failed = Some(why);
                break;
            }
        }
    }
    let note = failed.map(|why| {
        format!(
            "Whether to read a page whole was judged for {judged} of {pages}: System One could not be asked about the rest ({}), so they were read only where search found them.",
            why.trim_end_matches('.')
        )
    });
    let mut fits: Vec<(String, bool, f64)> = scored
        .into_iter()
        .filter(|(_, _, yes)| *yes >= PAGE_LINE)
        .collect();
    fits.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.total_cmp(&a.2)));
    fits.truncate(PAGES_OPENED);
    Ok((fits.into_iter().map(|(doc, _, _)| doc).collect(), note))
}

/// Whether the document at `path` is one of the person's own Wiki pages `own` names.
fn is_own(own: &[String], path: &str) -> bool {
    own.iter()
        .any(|p| path == *p || path.ends_with(&format!("/{p}")))
}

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
        let passage = self.words(doc, start, end)?;
        Ok(stated(
            text,
            &format!("summary of {whose}"),
            &passage,
            (doc, start, end),
        ))
    }
}

/// What a page or a summary states, shown with the passage behind it and kept under its key.
fn stated(
    text: &str,
    whose: &str,
    passage: &str,
    (doc, start, end): (&str, usize, usize),
) -> Material {
    Material {
        kind: HandleKind::Evidence,
        key: span(doc, start, end),
        text: format!("{text} ({whose}) Its passage: \"{passage}\""),
    }
}

/// Whether `passage` still reads as a page quotes it, as far as the quote is checked.
fn still_reads(passage: &str, quote: &str) -> bool {
    let quote = quote.split_whitespace().collect::<Vec<_>>().join(" ");
    let start: String = quote
        .trim_end_matches('…')
        .chars()
        .take(QUOTE_CHECKED)
        .collect();
    !start.trim().is_empty() && passage.contains(start.trim())
}

/// The app's Wiki pages a question starts from that open with an overview: the front page, and those
/// the Wiki's search finds for the question, best first.
struct Pages {
    front: Option<cc_codex::Page>,
    found: Vec<cc_codex::Page>,
}

fn pages_for(store: &ProjectStore, question: &str) -> Result<Pages> {
    let failed = |e: cc_codex::CodexError| AppError::Work(e.entry());
    let codex = cc_codex::Codex::new(store).map_err(failed)?;
    let told = |p: &cc_codex::Page| !cc_codex::told_by_overview(&p.body_md).is_empty();
    let front = codex
        .page(cc_codex::WIKI_OVERVIEW_PATH)
        .map_err(failed)?
        .filter(told);
    let mut found = Vec::new();
    for hit in codex
        .search_for_runs(question, PAGES_SEARCHED)
        .map_err(failed)?
    {
        if found.len() == PAGES {
            break;
        }
        if hit.path == cc_codex::WIKI_OVERVIEW_PATH
            || codex.is_the_persons(&hit.path).map_err(failed)?
        {
            continue;
        }
        found.extend(codex.page(&hit.path).map_err(failed)?.filter(told));
    }
    Ok(Pages { front, found })
}

/// The documents that are pages the person wrote in the project's Wiki (ADR 0123), by the end of their
/// paths in the project.
fn own_pages(store: &ProjectStore) -> Result<Vec<String>> {
    let Some(working) = crate::folders::working_folder(store)? else {
        return Ok(Vec::new());
    };
    let Some(name) = crate::wiki_folder::passed_over(store, &working)? else {
        return Ok(Vec::new());
    };
    Ok(crate::wiki_folder::the_persons_own(store)?
        .into_iter()
        .map(|page| format!("{name}/{page}"))
        .collect())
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
    pages: &[String],
    room: usize,
) -> Result<Start> {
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
    let wiki_room = (room / WIKI_SHARE).min(WIKI_CHARS);
    let mut given = Gathered::within(wiki_room);

    // The documents search's passages are in, the best passage's first.
    let mut fitting: Vec<&str> = Vec::new();
    for h in passages {
        let doc = h.chunk.doc_id.as_str();
        if answering.contains(doc) && !fitting.contains(&doc) {
            fitting.push(doc);
        }
    }
    fitting.truncate(DOCUMENTS);

    // The pages System One chose, opened whole before anything else (S434).
    for doc in pages {
        let before = given.items.len();
        for c in cc_ingest::chunks(store, doc)? {
            let key = span(&c.doc_id, c.start, c.end);
            given.add(Material {
                kind: HandleKind::Evidence,
                key,
                text: format!("{} ({})", c.text, path(doc)),
            });
        }
        if given.items.len() > before {
            started.opened.push(path(doc));
        }
    }
    // The person's own Wiki pages search finds scraps of: hand-written, and evidence (ADR 0123).
    let own = own_pages(store)?;
    for h in passages.iter().take(OWN_WITHIN) {
        let at = path(&h.chunk.doc_id);
        if is_own(&own, &at)
            && answering.contains(&h.chunk.doc_id)
            && given.add(passage(h, &format!("{at}, the person's own Wiki page")))
            && !started.own_pages.contains(&at)
        {
            started.own_pages.push(at);
        }
    }

    // The whole project's summary, then the folders' the best documents are in.
    let folders = match levers.summaries {
        true => cc_extract::folder_summaries(store).map_err(|e| AppError::Work(e.entry()))?,
        false => Vec::new(),
    };
    let mut wanted = Vec::new();
    for doc in &fitting {
        for folder in folders_of(&path(doc)) {
            if !wanted.contains(&folder) && folders.iter().any(|f| f.folder == folder) {
                wanted.push(folder);
            }
        }
    }
    wanted.truncate(FOLDERS);
    let of_folder = |name: &str, given: &mut Gathered, texts: &mut Texts<'_>| -> Result<bool> {
        let Some(f) = folders
            .iter()
            .find(|f| f.folder == name && f.problem.is_none())
        else {
            return Ok(false);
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
        Ok(given.items.len() > before)
    };
    let pages = pages_for(store, question)?;
    let ids: BTreeMap<&str, &str> = docs
        .iter()
        .map(|d| (d.path.as_str(), d.id.as_str()))
        .collect();
    let of_page =
        |page: &cc_codex::Page, given: &mut Gathered, texts: &mut Texts<'_>| -> Result<bool> {
            let before = given.items.len();
            for told in cc_codex::told_by_overview(&page.body_md) {
                for from in told.passages.iter().take(PASSAGES_A_SENTENCE) {
                    let Some(doc) = ids
                        .get(from.path.as_str())
                        .filter(|d| answering.contains(**d))
                    else {
                        continue;
                    };
                    let words = texts.words(doc, from.start, from.end)?;
                    if still_reads(&words, &from.quote) {
                        given.add(stated(
                            &told.text,
                            &format!("the Wiki's page {}", page.title),
                            &words,
                            (doc, from.start, from.end),
                        ));
                    }
                }
            }
            Ok(given.items.len() > before)
        };
    started.project = of_folder("", &mut given, &mut texts)?;
    if let Some(page) = &pages.front
        && of_page(page, &mut given, &mut texts)?
    {
        started.wiki.push(page.title.clone());
    }
    for name in &wanted {
        started.folders += usize::from(of_folder(name, &mut given, &mut texts)?);
    }
    for page in &pages.found {
        if of_page(page, &mut given, &mut texts)? {
            started.wiki.push(page.title.clone());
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
    // The summaries of the documents that fit.
    if levers.summaries {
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

    // What each project drawn on knows about the question (S171).
    for d in drawn {
        let (items, from) = drawn_knows(d, question, DRAWN_LEAST, &path);
        for m in items {
            given.add(m);
        }
        started.drawn.push(from);
    }

    // Search's passages take what the reading has left, and are kept apart.
    let mut beside = Gathered::within(room - (wiki_room - given.left));
    beside.keys = given.keys;
    for h in passages {
        let m = passage(h, &path(&h.chunk.doc_id));
        started.passages += usize::from(beside.add(m));
    }
    Ok(Start {
        wiki: given.items,
        passages: beside.items,
        started,
    })
}
