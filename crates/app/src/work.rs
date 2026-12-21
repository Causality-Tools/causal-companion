//! The work over a mapped project: routing roles to models, extraction into the graph with the Wiki
//! pages it writes, and asking, through the host and a performer over `models` and `tools`.

use crate::{App, AppError, PagePlanned, PageState, Result};
use cc_approvals::{Approval, Approvals};
use cc_catalogue::{Catalogued, Entry};
use cc_codex::{Codex, ExtractionRow, INDEX_PATH, RunLine};
use cc_core::{
    Decision, Delivery, Failure, Frame, HandleBook, HandleKind, Meter, ModelReply, Operation,
    Outcome, Run, RunInput, RunLog, StepRecord, TaskKind,
};
use cc_extract::{Estimate, ExtractReport};
use cc_graph::{DEFAULT_LINE, DEFAULT_PAIR_CAP, EvidenceOf, Graph, Judgement, NodeId};
use cc_host::{Cancel, Host, ModelCall, Performer, Streamed, TokenSink};
use cc_models::{
    Abilities, Answer, ChatFrame, ChatMessage, ChatPurpose, ChatRequest, DecisionModel,
    ModelClient, ModelsError, OllamaSystemOne, Role, Sensitivity,
};
use cc_store::{ProjectEntry, ProjectStore, Val};
use cc_tools::{ToolCall, ToolResult};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// The context an extraction call asks for, at most: a part (12,000 characters), the prompt and the
/// answer fit well inside it.
pub const EXTRACT_CTX: u32 = 16_384;

/// What a draft, an edit or a transformation says when no model in the pool passed the writing measure, so
/// the planner and answerer's model wrote it (S189).
/// Said to the model of a write the tool could not take (S343).
pub const WRITES_NOT_READS: &str = "write_file writes a file and reads none: to read one, name read_file among the `lookups` of your reply, where its form takes them";

/// Said to the model with a change it made to a file (S343).
pub const CHANGE_MADE: &str = "That change is made and kept: do not state it or write it again. When everything the task asked for is done, give your final reply, and say there what you changed.";

pub const NO_DRAFTER: &str = "No model in your pool is measured to write better, so the planner and answerer's model wrote this.";

/// How often a map's model call is looked at while it runs, for a Stop or its time limit (S280).
const MAP_CALL_LOOK: std::time::Duration = std::time::Duration::from_millis(200);

/// The person's setting, by project, holding the index's latest map: its id and what it did.
const LATEST_MAP: &str = "latest_map";

/// The longest one model call of a map may go on writing (S280, S330, `assumption`): a document's
/// extraction, a summary, a chapter or a Wiki page still being written by then is given up, and the map
/// goes on. A host that sends nothing is ended sooner, by the client's own wait
/// ([`cc_models::IDLE_TIMEOUT`]); this is only for a call that never stops writing. Thirty minutes lets
/// a reply at its cap finish on a host writing five tokens a second, as one busy with sixteen calls does:
/// at ten minutes, readings of a long part were given up while they were still arriving.
pub(crate) const MAP_CALL_LIMIT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// What became of a map's model call, watched while it ran.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Watched<T> {
    /// It ended, well or badly, with what it said.
    Done(T),
    /// The person stopped the map: the call is given up at once.
    Stopped,
    /// It was still going at its limit: given up, and the map goes on.
    StillWriting,
}

/// Watches one model call of a map (S280, S330): Stop is looked at every [`MAP_CALL_LOOK`], and a call
/// still going after `limit` is given up. The time counts from here, so a call's wait for a slot on its
/// host is no part of it.
pub(crate) async fn watched<T>(
    call: impl Future<Output = T>,
    stop: impl Fn() -> bool,
    limit: std::time::Duration,
) -> Watched<T> {
    let mut call = std::pin::pin!(call);
    let began = std::time::Instant::now();
    loop {
        match tokio::time::timeout(MAP_CALL_LOOK, &mut call).await {
            Ok(done) => return Watched::Done(done),
            Err(_) if stop() => return Watched::Stopped,
            Err(_) if began.elapsed() >= limit => return Watched::StillWriting,
            Err(_) => {}
        }
    }
}

/// A map's request for spans, watched as its decisions are (S443): a Stop gives it up, waiting on
/// its host's queue or being answered, and one past its limit is given up too.
pub(crate) async fn locate_watched<M: cc_models::DecisionModel>(
    model: &M,
    state: &str,
    what: &str,
    stop: impl Fn() -> bool,
) -> std::result::Result<cc_extract::reader::locate::LocateSaid, Entry> {
    if stop() {
        return Err(stopped_entry());
    }
    match watched(
        crate::reader::locate(model, state, what),
        stop,
        MAP_CALL_LIMIT,
    )
    .await
    {
        Watched::Done(said) => said,
        Watched::Stopped | Watched::StillWriting => Err(stopped_entry()),
    }
}

/// What System One is asked of a task before the person is asked about a change to a file (S340).
pub(crate) const FILE_ASKED_QUESTION: &str = "Does the request ask for a file or a page to be created, written, changed, renamed, moved or deleted? A request for an answer, an explanation, a summary or a draft alone does not.";

/// Under this, System One's yes reads as a plain no (S340, `assumption`, as the support check's own
/// line is): the task asked for no file, and a change to one is not put to the person.
pub(crate) const FILE_NOT_ASKED_BELOW: f64 = 0.2;

/// What a run is told when it asks to make a new file after the person refused one in the task (S353).
pub(crate) const NO_OTHER_NEW_FILE: &str = "a new file was not allowed earlier in this task, and another is not asked for. Deliver the result as the answer or the text that was asked for, and say that no file was made";

/// Why a change to a file the person named in a task that asks for it needs no ask (ADR 0124, S353).
pub(crate) const NAMED_IN_THE_TASK: &str = "you named the file in your request";

/// Below this, System One withholds the yes code gives a file the person's words bind (ADR 0132,
/// S402, `assumption`): it doubts the task asks for a file to be made or changed, so the person is
/// asked. It never gives the yes. With the parked `judged-file-yes` feature, from this up its yes was
/// the yes (ADR 0124, S353).
pub(crate) const FILE_ASKED_FROM: f64 = 0.5;

/// What a checked run's last step says while each claim is checked against the passage it cites, after
/// the run itself has ended (S276): the run is not done until that check is.
pub const CHECKING_FACTS: &str =
    "Now checking each claim against the passage it cites, fact by fact.";

/// What a checked result says when nothing in the project is mapped yet (S185): it read nothing, which is
/// not the same as the files not saying.
pub const NOTHING_MAPPED: &str = "Nothing in this project is mapped yet, so this read nothing from its files: what they say is not known yet. Ask again once mapping has run.";

/// The most characters of a named file a run is shown when it is read directly (S185, `assumption`).
pub const NAMED_CHARS: usize = 20_000;

/// The words of `question` that read as file names: a stem, a dot and an extension of one to five
/// letters or digits, one a letter at least, with the punctuation around them taken off. A figure
/// or a version ("3.5", "v1.2") is no file name, nor is an abbreviation ("e.g.", "U.S.", "Ph.D."):
/// an extension of one letter needs a stem of three characters or more. Each name found sends a
/// question looking through the folders.
pub(crate) fn file_names_in(question: &str) -> Vec<String> {
    question
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| "\"'“”‘’,;:()[]?!".contains(c))
                .trim_end_matches('.')
        })
        .filter(|w| {
            w.rsplit_once('.').is_some_and(|(stem, ext)| {
                !stem.is_empty()
                    && (1..=5).contains(&ext.len())
                    && ext.chars().all(|c| c.is_ascii_alphanumeric())
                    && ext.chars().any(|c| c.is_ascii_alphabetic())
                    && (ext.len() > 1 || stem.chars().count() >= 3)
            })
        })
        .map(str::to_string)
        .collect()
}

/// The names by which `task`, as the person put it, names the file at `shown`, its path in the Working
/// Folder (ADR 0124, S353): that path, a path that ends it, or its name alone, whatever the case. A
/// name with spaces in it is found in the task's own words, at the start of a word. Empty when the
/// task does not name the file.
pub(crate) fn names_for(task: &str, shown: &str) -> Vec<String> {
    let shown = shown.trim_start_matches("./").to_lowercase();
    let mut names: Vec<String> = file_names_in(task)
        .iter()
        .map(|n| n.trim_start_matches("./").to_lowercase())
        .filter(|n| names_it(n, &shown))
        .collect();
    // A name the task's words cannot hold as one word.
    let last = shown.rsplit('/').next().unwrap_or(&shown);
    if last.contains(char::is_whitespace) && last.contains('.') {
        let task = task.to_lowercase();
        let said = task.match_indices(last).any(|(at, _)| {
            task[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric())
        });
        if said {
            names.push(last.to_string());
        }
    }
    names
}

/// Whether `name`, a file's name or the end of its path, names the file at `shown`; both in lower case.
pub(crate) fn names_it(name: &str, shown: &str) -> bool {
    !name.is_empty() && (shown == name || shown.ends_with(&format!("/{name}")))
}

/// The deepest folder the look for a second file of the same name goes into: deeper than any
/// person's folder goes, and an end to folders that hold themselves.
const TWINS_DEEPEST: usize = 24;

/// Whether one of `names`, by which a task names the file at `shown`, is the name of another file
/// under `root` as well: the task then does not say which of them it means, and the person is asked.
/// A name that is the file's whole path names only it. Short of the whole path, a name is also no
/// name for a file in a folder the person's own view leaves out (a dot folder, the kept copies), and
/// names nothing surely in a folder too deep to look through: both count as another file (S447).
/// A linked folder is not gone into: what it leads to is listed where it is kept. And where the
/// task's own words spell a longer name that ends in this one and is another file's ("my notes.md"
/// beside "notes.md"), it is that file they name, whatever else the name fits.
fn names_another(root: &std::path::Path, task: &str, names: &[String], shown: &str) -> bool {
    /// The files under `dir`, in lower case; false when a folder was too deep to go into.
    fn files(dir: &std::path::Path, under: &str, depth: usize, out: &mut Vec<String>) -> bool {
        if depth > TWINS_DEEPEST {
            return false;
        }
        let mut whole = true;
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if left_out(&n) {
                continue;
            }
            let at = match under.is_empty() {
                true => n.to_lowercase(),
                false => format!("{under}/{}", n.to_lowercase()),
            };
            match e.file_type().is_ok_and(|t| t.is_dir()) {
                true => whole &= files(&e.path(), &at, depth + 1, out),
                false => out.push(at),
            }
        }
        whole
    }
    fn left_out(name: &str) -> bool {
        name.starts_with('.') || name.eq_ignore_ascii_case(crate::working::BACKUPS)
    }
    let shown = shown.trim_start_matches("./").to_lowercase();
    let mut others = Vec::new();
    let whole = files(root, "", 0, &mut others);
    // Another file's name, spaces in it, that ends in this file's and stands in the task's words.
    let last = shown.rsplit('/').next().unwrap_or(&shown);
    let task = task.to_lowercase();
    let spelt_longer = others.iter().any(|other| {
        let name = other.rsplit('/').next().unwrap_or(other);
        *other != shown
            && name
                .strip_suffix(last)
                .is_some_and(|before| before.ends_with(char::is_whitespace))
            && task.match_indices(name).any(|(at, _)| {
                task[..at]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric())
            })
    });
    if spelt_longer {
        return true;
    }
    if names.contains(&shown) {
        return false;
    }
    if shown.rsplit('/').skip(1).any(left_out) {
        return true;
    }
    !whole
        || others
            .iter()
            .any(|other| *other != shown && names.iter().any(|n| names_it(n, other)))
}

/// Whether the path `shown` under `root` is another file's name: a link at any part of it (S447). A
/// change made by that name lands on the file the link leads to, which the person's words did not
/// name, so their words are no yes for it and they are asked. Nothing there yet is no link. A file
/// kept under a second name (a hard link) needs no such care: a write puts a new file in the place
/// of the one name, and the other keeps what it had.
fn another_files_name(root: &std::path::Path, shown: &str) -> bool {
    let mut at = root.to_path_buf();
    for part in shown.split('/').filter(|p| !p.is_empty() && *p != ".") {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

/// The most things, and the most documents, a task names that code binds look-ups to (`assumption`).
const TASK_CANDIDATES: usize = 3;

/// What an answer taken from the map says of itself once the check against its quotes has
/// corrected some of its claims (S367): the checker's words are a model's, and it is said.
pub(crate) fn corrected_from_the_map(corrected: usize) -> String {
    format!(
        "Taken from the map's links as they stand, each with the quotes kept for it; the check against those quotes then corrected {}.",
        match corrected {
            1 => "one claim's words".to_string(),
            n => format!("the words of {n} claims"),
        }
    )
}

/// The things and the mapped documents `question` names (S373): what code binds the arguments of the
/// look-ups it offers from, so none is written by a model. A thing is one of the map's whose name,
/// or another name recorded for it, the question's words hold; a document is a mapped one the
/// question names by its file name or by a path that ends in it.
#[cfg(test)]
pub(crate) fn task_candidates(
    store: &ProjectStore,
    question: &str,
) -> Result<Vec<cc_core::Candidate>> {
    Ok(task_candidates_with(store, question, &[])?.0)
}

/// The most passages search finds for a question whose things are offered beside those it names
/// (`assumption`, S414).
pub(crate) const PASSAGES_FOR_THINGS: usize = 5;

/// [`task_candidates`], widened (S414, S448, deviation 7): the things the map holds in the passages
/// search found for the question join those it names, by a name, another name recorded for one or
/// its links' words, each kept once, in the order search ranked them, at most [`TASK_CANDIDATES`]
/// in all (`assumption`). One that joins things the question names is marked found: it is offered
/// to look up, and a plain fact is never answered from it. Where the question names none, those
/// found stand in for them, as before (S414). The names of those found and not offered come back
/// too, to be said as not yet looked at and offered where what is found falls short, never counted
/// as looked at. With no passage, the offer is what the question names alone.
pub(crate) fn task_candidates_with(
    store: &ProjectStore,
    question: &str,
    passages: &[cc_ingest::Chunk],
) -> Result<(Vec<cc_core::Candidate>, Vec<String>)> {
    let graph = Graph::new(store).map_err(graph_error)?;
    let mut things = graph
        .named_in(question, TASK_CANDIDATES)
        .map_err(graph_error)?;
    if things.len() < TASK_CANDIDATES {
        for node in named_by_their_links(&graph, question)? {
            if things.len() >= TASK_CANDIDATES {
                break;
            }
            if !things.iter().any(|t| t.id == node.id) {
                things.push(node);
            }
        }
    }
    // One look-up for each thing (S383): names joined as the same walk the same links. Counted as
    // found, before they are made one: counted once before the cap, three things let in one the
    // question does not ask about (the epic's review, measured on both folders).
    let mut seen = BTreeSet::new();
    let mut unique = Vec::new();
    for node in things {
        if seen.insert(standing_id(&graph, &node)?) {
            unique.push(node);
        }
    }
    // A name that matched no longer keeps out what search found (S448): a question that words
    // things differently from the documents is offered the things its passages hold as well.
    let named = unique.len();
    let mut left: Vec<String> = Vec::new();
    for chunk in passages {
        for (node, _, _) in graph
            .mentions_in(&chunk.doc_id, chunk.start, chunk.end)
            .map_err(graph_error)?
        {
            if !seen.insert(standing_id(&graph, &node)?) {
                continue;
            }
            match unique.len() < TASK_CANDIDATES {
                true => unique.push(node),
                false => left.push(node.name),
            }
        }
    }
    let mut out: Vec<cc_core::Candidate> = Vec::new();
    for (at, node) in unique.into_iter().enumerate() {
        let found = named > 0 && at >= named;
        // The map's links are shown for what a plain fact may be answered from: the things named.
        let links = match found {
            true => Vec::new(),
            false => links_shown(&graph, &node, question)?,
        };
        out.push(cc_core::Candidate::Thing {
            name: node.name,
            links,
            found,
        });
    }
    let names: Vec<String> = file_names_in(question)
        .iter()
        .map(|n| n.trim_start_matches("./").to_lowercase())
        .collect();
    if !names.is_empty() {
        let mapped = cc_ingest::documents(store)?
            .into_iter()
            .filter(|d| cc_ingest::parsed(store, &d.id).ok().flatten().is_some())
            .filter(|d| names.iter().any(|n| names_it(n, &d.path.to_lowercase())))
            .take(TASK_CANDIDATES);
        out.extend(mapped.map(|d| cc_core::Candidate::Document { path: d.path }));
    }
    Ok((out, left))
}

/// The node that stands for `node`'s identity, or its own id where it is joined to none.
fn standing_id(graph: &Graph<'_>, node: &cc_graph::Node) -> Result<cc_graph::NodeId> {
    Ok(graph
        .standing(&node.id)
        .map_err(graph_error)?
        .map_or_else(|| node.id.clone(), |n| n.id))
}

/// The most links read for the things a question names in other words (`assumption`).
const LINKS_SCANNED: usize = 200;

/// The fewest of a question's words a link's names and quote must share to stand for what it asks
/// about (`assumption`).
const WORDS_SHARED: usize = 2;

/// The things a question names only in other words (S378): of each link whose ends' names, kind and
/// first quote share two or more of its words, those sharing most first, the end the question asks
/// about. That is the end whose name it shares more words with, or the link's object where neither
/// shares more, as in "who decided to postpone the opening" of "Helen Okafor decided the spring
/// exhibition", quoted as "decided ... to postpone the opening of the spring exhibition".
fn named_by_their_links(graph: &Graph<'_>, question: &str) -> Result<Vec<cc_graph::Node>> {
    let words = cc_core::asked_words(question);
    if words.len() < WORDS_SHARED {
        return Ok(Vec::new());
    }
    let mut found: Vec<(usize, cc_graph::Node)> = graph
        .links_carrying(&words, LINKS_SCANNED)
        .map_err(graph_error)?
        .into_iter()
        .filter_map(|l| {
            let text = format!(
                "{} {} {} {}",
                l.from.name,
                l.kind.to_lowercase().replace(['_', '.'], " "),
                l.to.name,
                l.quote.as_deref().unwrap_or_default()
            );
            let shared = cc_core::bears_on(question, &text);
            (shared >= WORDS_SHARED).then(|| {
                let end = match cc_core::bears_on(question, &l.from.name)
                    > cc_core::bears_on(question, &l.to.name)
                {
                    true => l.from,
                    false => l.to,
                };
                (shared, end)
            })
        })
        .collect();
    // Stable: among links sharing as many words, the order the map gave them in.
    found.sort_by_key(|(shared, _)| std::cmp::Reverse(*shared));
    let mut out: Vec<cc_graph::Node> = Vec::new();
    for (_, node) in found {
        if !out.iter().any(|n| n.id == node.id) {
            out.push(node);
        }
    }
    Ok(out)
}

/// The most links of a thing walked to choose those shown (`assumption`).
const LINKS_WALKED: usize = 48;

/// The most characters of a quote shown with a link (`assumption`).
const QUOTE_SHOWN: usize = 200;

/// The links the map holds of `node`, as System One is shown them when it chooses whether the map
/// answers `question` (S378): each as it reads, "Helen Okafor decided the postponement", with the
/// first quote it was written from. Those whose words and quote share most words with the question
/// come first, at most as many as a plain fact is answered from: a link written by decision gives
/// its reason in fixed words, so its quote says what it is about.
fn links_shown(graph: &Graph<'_>, node: &cc_graph::Node, question: &str) -> Result<Vec<String>> {
    let walked = graph
        .neighbourhood(&node.id, &[], LINKS_WALKED)
        .map_err(graph_error)?;
    let mut ranked: Vec<(usize, String, Option<String>)> = Vec::new();
    let standing = |id: &cc_graph::NodeId, own: &str| -> Result<String> {
        Ok(graph
            .standing(id)
            .map_err(graph_error)?
            .map_or_else(|| own.to_string(), |n| n.name))
    };
    let here = standing(&node.id, &node.name)?;
    for nb in walked.items {
        // Each end under the name that stands for it, so one link told under several names of
        // the same thing is shown once (S383).
        let there = standing(&nb.node.id, &nb.node.name)?;
        let (from, to) = match nb.direction {
            cc_graph::Direction::Out => (here.as_str(), there.as_str()),
            cc_graph::Direction::In => (there.as_str(), here.as_str()),
        };
        let reads = cc_core::link_reads(from, &nb.edge.kind, to);
        let quote = match nb.edge.evidence_ids.is_empty() {
            true => None,
            false => graph
                .evidence(&EvidenceOf::Ids(nb.edge.evidence_ids))
                .map_err(graph_error)?
                .into_iter()
                .map(|e| e.snippet)
                .find(|q| !q.trim().is_empty()),
        };
        let said = format!(
            "{reads} {} {}",
            nb.edge.reason.shown(),
            quote.as_deref().unwrap_or_default()
        );
        ranked.push((cc_core::bears_on(question, &said), reads, quote));
    }
    ranked.sort_by_key(|a| std::cmp::Reverse(a.0));
    // Each link once, as the best of its names' quotes bears on the question.
    let mut shown = BTreeSet::new();
    ranked.retain(|(_, reads, _)| shown.insert(reads.clone()));
    Ok(ranked
        .into_iter()
        .take(cc_core::FACT_LINKS)
        .map(|(_, reads, quote)| match quote {
            Some(q) => format!("{reads}: \"{}\"", cut_at_word(q.trim(), QUOTE_SHOWN)),
            None => reads,
        })
        .collect())
}

/// `text` cut to at most `most` characters at a word, with an ellipsis where it was cut.
fn cut_at_word(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let cut: String = text.chars().take(most).collect();
    let at = cut.rfind(' ').unwrap_or(cut.len());
    format!("{}…", cut[..at].trim_end())
}

/// Whether `question` names a file of the project's folders other than `open`, the file open in front
/// of the person (S345): such a task is about that file, whatever is open or selected.
fn names_another_file(store: &ProjectStore, question: &str, open: &str) -> Result<bool> {
    let folders = crate::folders::folders(store)?;
    Ok(file_names_in(question).into_iter().any(|name| {
        // Named by its name, or by a path that ends in it.
        let last = name.rsplit('/').next().unwrap_or(&name);
        !last.eq_ignore_ascii_case(open)
            && folders
                .iter()
                .any(|f| find_file(&f.path, last, 0).is_some())
    }))
}

/// Whether the task, as the person put it, asks for a file or a page to be made or changed: System One's
/// answer to [`FILE_ASKED_QUESTION`], a yes unless it is a plain no ([`FILE_NOT_ASKED_BELOW`]). None with
/// no decision model, or when it did not answer.
pub(crate) async fn asks_for_a_file(s1: Option<&OllamaSystemOne>, task: &str) -> Option<bool> {
    Some(how_sure_a_file_is_asked_for(s1, task).await? >= FILE_NOT_ASKED_BELOW)
}

/// How sure System One is that the task asks for a file or a page to be made or changed, from 0 to 1
/// ([`FILE_ASKED_QUESTION`]). None with no decision model, or when it did not answer.
pub(crate) async fn how_sure_a_file_is_asked_for(
    s1: Option<&OllamaSystemOne>,
    task: &str,
) -> Option<f64> {
    let qs: BTreeMap<String, cc_models::Question> = [(
        "file".to_string(),
        cc_models::Question::Noul {
            instructions: FILE_ASKED_QUESTION.to_string(),
        },
    )]
    .into_iter()
    .collect();
    match s1?.decide(&format!("Request: {task}"), &qs).await {
        Ok(answers) => match answers.get("file") {
            Some(Answer::Noul { yes, .. }) => Some(*yes),
            _ => None,
        },
        Err(_) => None,
    }
}

/// The kinds whose change, for a task asked with `open` in front of the person, goes in through the
/// editor and never through a file write (S345): an edit or a transformation of what is selected, and
/// a draft where the open file is a Word document. None when the task names another file to work on.
fn editor_kinds(store: &ProjectStore, question: &str, open: Option<&str>) -> Result<Vec<TaskKind>> {
    let Some(said) = open.and_then(crate::open::said) else {
        return Ok(Vec::new());
    };
    if names_another_file(store, question, &said.file)? {
        return Ok(Vec::new());
    }
    let mut kinds = Vec::new();
    if said.selected {
        kinds.extend([TaskKind::Edit, TaskKind::Transform]);
    }
    if said.word() {
        kinds.push(TaskKind::Draft);
    }
    Ok(kinds)
}

/// The files `question` names, by a file name in it, that are in the project's folders but not mapped
/// yet (S185): read directly with the app's own parser when `read_them`, else named as not read. A
/// mapped file is left to search and the material. Each file that cannot be read directly is said, with
/// why.
fn named_files(
    store: &ProjectStore,
    parser: &dyn cc_ingest::Parser,
    question: &str,
    read_them: bool,
) -> Result<(Option<String>, Vec<String>)> {
    let names = file_names_in(question);
    if names.is_empty() {
        return Ok((None, Vec::new()));
    }
    let mapped: Vec<String> = cc_ingest::documents(store)?
        .into_iter()
        .filter(|d| cc_ingest::parsed(store, &d.id).ok().flatten().is_some())
        .map(|d| d.path)
        .collect();
    let mut block = String::new();
    let mut notes = Vec::new();
    for name in names {
        let Some(path) = crate::folders::folders(store)?
            .into_iter()
            .find_map(|f| find_file(&f.path, &name, 0))
        else {
            continue;
        };
        let shown = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| name.clone());
        if mapped
            .iter()
            .any(|m| m.rsplit('/').next() == Some(shown.as_str()))
        {
            continue;
        }
        if !read_them {
            notes.push(format!(
                "{shown} was not read: it is not mapped yet, so nothing here rests on it."
            ));
            continue;
        }
        let kind = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let read = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                parser
                    .parse(&kind, &path, bytes, &cc_ingest::Caps::default())
                    .map_err(|p| cc_catalogue::Catalogued::entry(&p).message)
            });
        match read {
            Ok(out) => {
                let text: String = out.text.chars().take(NAMED_CHARS).collect();
                let cut = out.text.chars().count() > NAMED_CHARS;
                block.push_str(&format!("### {shown}\n{}\n", text.trim()));
                if cut {
                    notes.push(format!(
                        "{shown} was read directly only in part: its first {NAMED_CHARS} characters, as it is not mapped yet."
                    ));
                }
            }
            Err(why) => notes.push(format!("{shown} could not be read directly: {why}")),
        }
    }
    Ok(((!block.is_empty()).then_some(block), notes))
}

/// A file called `name` (any case) under `dir`, a few folders deep, passing over hidden ones and backups.
fn find_file(dir: &std::path::Path, name: &str, depth: usize) -> Option<std::path::PathBuf> {
    if depth > 6 {
        return None;
    }
    let mut sub = Vec::new();
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with('.') || n == crate::working::BACKUPS {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            sub.push(p);
        } else if n.eq_ignore_ascii_case(name) {
            return Some(p);
        }
    }
    sub.into_iter().find_map(|d| find_file(&d, name, depth + 1))
}

/// The core's role as the model pool names it.
pub fn pool_role(role: cc_core::Role) -> Role {
    match role {
        cc_core::Role::Planner => Role::Planner,
        cc_core::Role::PartReader => Role::PartReader,
        cc_core::Role::Extractor => Role::Extractor,
        cc_core::Role::Summariser => Role::Summariser,
        cc_core::Role::Checker => Role::Checker,
        cc_core::Role::Drafter => Role::Drafter,
    }
}

/// The chat purpose of a call the run makes (S398).
fn chat_purpose(purpose: cc_core::ModelPurpose) -> ChatPurpose {
    match purpose {
        cc_core::ModelPurpose::Brief => ChatPurpose::Brief,
        cc_core::ModelPurpose::CompactHistory => ChatPurpose::CompactHistory,
        cc_core::ModelPurpose::Plan => ChatPurpose::Plan,
        cc_core::ModelPurpose::ReadPart => ChatPurpose::ReadPart,
        cc_core::ModelPurpose::Investigate => ChatPurpose::Investigate,
        cc_core::ModelPurpose::Write | cc_core::ModelPurpose::WriteShort => ChatPurpose::Write,
        cc_core::ModelPurpose::Repair => ChatPurpose::Repair,
    }
}

/// A role's model: its host's client, its name and what it measured.
#[derive(Clone)]
pub struct Routed {
    pub client: ModelClient,
    /// The host's id, such as `localhost-11434`.
    pub host: String,
    /// The host's address as the person typed it, `host:port`, for the person's words.
    pub address: String,
    pub model: String,
    pub abilities: Option<Abilities>,
}

/// A host's address for the person's words: the `host:port` of its base URL as they typed it.
pub(crate) fn address_of(base_url: &str) -> String {
    cc_egress::HostPort::from_url(base_url)
        .map_or_else(|_| base_url.to_string(), |hp| hp.to_string())
}

impl Routed {
    pub(crate) fn num_ctx(&self) -> u32 {
        self.abilities
            .as_ref()
            .map_or(cc_models::MIN_READING_CONTEXT, |a| a.context_length)
    }

    /// The room one call has for its prompt and its reply (S325): the size the host serves the model
    /// at, where that is fixed; elsewhere what the model reads in one go.
    pub(crate) fn room(&self) -> u32 {
        self.abilities
            .as_ref()
            .map_or(cc_models::MIN_READING_CONTEXT, cc_models::Abilities::room)
    }
}

/// Every role that routes to a model, from the saved hosts and their measurements, and the System One
/// decision model, when a host holds one the app may use.
#[derive(Clone, Default)]
pub struct Routes {
    roles: BTreeMap<Role, Routed>,
    system_one: Option<Routed>,
    /// Where the decision model's requests made through these routes spent their time (S449).
    decision_spent: std::sync::Arc<cc_models::DecisionSpent>,
    /// What serves the decision model, for each outcome's record ("ollama 0.40.22"), and the role whose
    /// model answers: the fallback's, when the decision model's own does not answer (S359).
    decision_runtime: Option<String>,
    /// The decision model's quantisation, where its host's record says: part of what an answer is
    /// reused on (S363).
    decision_quantisation: Option<String>,
    decision_as: Option<cc_models::DecisionRole>,
    /// A decision model is set up, and its host could not be read as these routes were made
    /// (S372): "model at address". None of the hosts that answer holds one, so `system_one` is none,
    /// and a map pauses its skim instead of reading everything with the chat model.
    decision_away: Option<String>,
    /// A decision model is set up only on hosts not trusted with material at the level these
    /// routes were made for (S389): a step says so, never that no decision model is present.
    decision_untrusted: Option<Sensitivity>,
    /// The person switched System One first off (S369): no decision model, no Locate and no
    /// record of one away are handed out, so every use takes its slower path and says why.
    first_off: bool,
    /// These routes are a map's (S363): on a host's queue its decision requests wait behind a
    /// person's.
    mapping: bool,
    /// The model that finds exact spans, only where a probe found its host serves them (S359), and
    /// the unit that probe found its host counts offsets in (S364).
    locate: Option<Routed>,
    locate_unit: Option<cc_models::Unit>,
    /// The precision the model that finds spans is served at, where its host's test learned it.
    locate_quantisation: Option<String>,
    /// How each decision role's host is asked, as its record says (S360): the interface it speaks
    /// and what it reads. None where no record stands: the client then asks the host.
    decision_served: Option<Served>,
    locate_served: Option<Served>,
    /// Roles a model fits, but only on hosts the project's level does not allow, with what to say.
    untrusted: BTreeMap<Role, ModelsError>,
    /// Models whose measurement failed, so they are never routed, those on trusted hosts first.
    unmeasured: Vec<ModelsError>,
    /// The other hosts the extractor's and the part reader's work spreads across, after each role's own
    /// route (ADR 0064, S013).
    spread: BTreeMap<Role, Vec<Routed>>,
}

impl Routes {
    /// The same routes, every call asking its host afresh: for a test whose second run of a task must
    /// be answered by the host, where the response cache would replay the first.
    #[cfg(test)]
    pub(crate) fn uncached(&self) -> Routes {
        let fresh = |r: &Routed| Routed {
            client: r.client.clone().uncached(),
            ..r.clone()
        };
        Routes {
            roles: self.roles.iter().map(|(k, r)| (*k, fresh(r))).collect(),
            system_one: self.system_one.as_ref().map(fresh),
            decision_spent: self.decision_spent.clone(),
            decision_runtime: self.decision_runtime.clone(),
            decision_quantisation: self.decision_quantisation.clone(),
            decision_as: self.decision_as,
            decision_away: self.decision_away.clone(),
            decision_untrusted: self.decision_untrusted,
            first_off: self.first_off,
            mapping: self.mapping,
            locate: self.locate.as_ref().map(fresh),
            locate_unit: self.locate_unit,
            locate_quantisation: self.locate_quantisation.clone(),
            decision_served: self.decision_served,
            locate_served: self.locate_served,
            untrusted: self.untrusted.clone(),
            unmeasured: self.unmeasured.clone(),
            spread: self
                .spread
                .iter()
                .map(|(k, rs)| (*k, rs.iter().map(fresh).collect()))
                .collect(),
        }
    }

    /// Every host extraction spreads across: the extractor's route, then the others that fit.
    pub fn extractors(&self) -> Vec<&Routed> {
        self.spread(Role::Extractor)
    }

    /// Every host a role's work can go to: its route, then the others that fit. The extractor's and the
    /// part reader's work spreads across them (S013); any role's moves to the next when its host stops
    /// answering (S014).
    pub fn spread(&self, role: Role) -> Vec<&Routed> {
        self.roles
            .get(&role)
            .into_iter()
            .chain(self.spread.get(&role).into_iter().flatten())
            .collect()
    }

    pub fn get(&self, role: Role) -> Option<&Routed> {
        self.roles.get(&role)
    }

    /// Why a role has no model for a Private project: none is trusted with it (when a model fits on
    /// an untrusted host), the trusted one waits for the person's yes to the warning about the app's
    /// own Tailscale connection (S132), a model that might fit has not been measured because its
    /// measurement failed (named, with how to measure it again), or none fits at all.
    pub fn missing(&self, role: Role) -> ModelsError {
        if let Some(e) = self.untrusted.get(&role) {
            e.clone()
        } else if let Some(e) = self.unmeasured.first() {
            e.clone()
        } else {
            ModelsError::NoModelForRole { role }
        }
    }

    /// The System One decision model: the one its role gives (the person's pin, else the app's list of
    /// decision models in order), on a host the project's level allows; never one off the list, whose
    /// licence the app has not read (ADR 0069, S359).
    pub fn system_one(&self) -> Option<&Routed> {
        self.system_one.as_ref()
    }

    /// The decision model as a client for `project`, saying what serves it; none when no host the
    /// project may use holds one.
    pub fn decision_model(&self, project: Option<&str>) -> Option<OllamaSystemOne> {
        let r = self.system_one.as_ref()?;
        let client = r.client.clone().for_project(project.map(str::to_string));
        let mut s1 = OllamaSystemOne::over(client, r.model.clone());
        if let Some(runtime) = &self.decision_runtime {
            s1 = s1.served_by(runtime.clone());
        }
        if let Some(quantisation) = &self.decision_quantisation {
            s1 = s1.quantised(quantisation.clone());
        }
        s1 = as_served(s1, self.decision_served).counting_into(self.decision_spent.clone());
        Some(if self.mapping { s1.for_mapping() } else { s1 })
    }

    /// Where the decision model's requests made through these routes spent their time (S449).
    pub(crate) fn decision_spent(&self) -> &cc_models::DecisionSpent {
        &self.decision_spent
    }

    /// The same routes for a map (S363): on a host's queue a person's question goes ahead of its
    /// decision requests, and mapping still advances.
    pub fn for_mapping(&self) -> Routes {
        Routes {
            mapping: true,
            ..self.clone()
        }
    }

    /// Whether the fallback answers decisions, the decision model's own not answering on any host the
    /// project may use: a step it answered says so.
    pub fn decided_by_fallback(&self) -> bool {
        self.decision_as == Some(cc_models::DecisionRole::Fallback)
    }

    /// A decision model that is set up and whose host is not answering, as "model at address"
    /// (S372); none when one answers, or when none is set up at all.
    pub fn decision_away(&self) -> Option<&str> {
        self.decision_away.as_deref()
    }

    /// Whether the person switched System One first off (S369).
    pub fn system_one_off(&self) -> bool {
        self.first_off
    }

    /// A decision model set up only on hosts not trusted with the project's material (S389): the
    /// level they are not trusted with.
    pub fn decision_untrusted(&self) -> Option<Sensitivity> {
        self.decision_untrusted
    }

    /// Why no decision model answers a step, in words that end a sentence: the setting is off, no
    /// host trusted with the project's material holds one (S389), or no host the project may use
    /// holds one.
    pub fn no_decision_model(&self) -> String {
        match (self.first_off, self.decision_untrusted) {
            (true, _) => SYSTEM_ONE_OFF.to_string(),
            (false, Some(level)) => untrusted_words(level),
            (false, None) => NO_DECISION_MODEL.to_string(),
        }
    }

    /// The decision a step is given when no decision model may be asked (S389): one away is said
    /// as not answering, one only on hosts not trusted with the material as such, and only where
    /// none is set up at all is it absent.
    pub(crate) fn no_decision(&self) -> Decision {
        match (self.decision_away(), self.decision_untrusted) {
            (Some(by), _) => Decision::Failed {
                words: format!("The decision model ({by}) is not answering."),
            },
            (None, Some(level)) => Decision::Untrusted {
                level: level.words().to_string(),
            },
            (None, None) => Decision::Absent,
        }
    }

    /// Who answers the decision model's steps (S389), as a step says it: the model, its host and
    /// what serves it, the fallback named as such.
    pub fn decided_by(&self, s1: &OllamaSystemOne) -> String {
        let who = cc_models::DecisionModel::provenance(s1).words();
        match self.decided_by_fallback() {
            true => format!("the fallback, {who}"),
            false => who,
        }
    }

    /// Why a step that only System One does was skipped, as a map's account ends its sentence: the
    /// setting is off, or there is no model.
    pub fn no_system_one(&self) -> &'static str {
        match self.first_off {
            true => SYSTEM_ONE_OFF,
            false => "no System One model",
        }
    }

    /// The model that finds exact spans, where a host serves them.
    pub fn locate(&self) -> Option<&Routed> {
        self.locate.as_ref()
    }

    /// The model that finds exact spans as a client for `project` (S364), placing each span in the
    /// unit its host was found to count in; none where no host the project may use serves Locate.
    pub fn locate_model(&self, project: Option<&str>) -> Option<OllamaSystemOne> {
        let r = self.locate.as_ref()?;
        let client = r.client.clone().for_project(project.map(str::to_string));
        let mut s1 = OllamaSystemOne::over(client, r.model.clone()).for_task("locate");
        if let Some(unit) = self.locate_unit {
            s1 = s1.counting(unit);
        }
        // A span is the answer of one build of the model: its precision is part of what a saved
        // one is reused on, as a decision's is (S397).
        if let Some(quantisation) = &self.locate_quantisation {
            s1 = s1.quantised(quantisation.clone());
        }
        s1 = as_served(s1, self.locate_served);
        Some(if self.mapping { s1.for_mapping() } else { s1 })
    }
}

/// How a decision model's host is asked, from the record of its test (S360).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Served {
    protocol: cc_models::Protocol,
    /// What the model reads, in tokens; none where its host did not say.
    context: Option<u32>,
}

impl Served {
    fn of(record: Option<&cc_models::DecisionCapability>) -> Option<Served> {
        let record = record?;
        Some(Served {
            protocol: cc_models::Protocol::from_path(&record.protocol)?,
            context: (record.context > 0).then_some(record.context),
        })
    }
}

/// A decision client asking its host as the host's record says, so the host is not asked again.
fn as_served(s1: OllamaSystemOne, served: Option<Served>) -> OllamaSystemOne {
    let Some(served) = served else {
        return s1;
    };
    let s1 = s1.speaking(served.protocol);
    match served.context {
        Some(tokens) => s1.with_context(tokens),
        None => s1,
    }
}

/// What to say where a step needs a decision model and no host the project may use holds one.
/// The levels of a map that have no step of their own, as a running map says them (S369).
pub const SKIMMING: &str = "skimming the passages with the decision model";
pub const NAMING_CATEGORIES: &str = "looking for the folder's own kinds of link";
pub const CLASSIFYING_LINKS: &str = "classifying links with the decision model";
pub const FINDING_THINGS: &str = "finding things with the decision model";
pub const FINDING_CAUSES: &str = "finding what led to what with the decision model";
/// The words of the step that says who, when and where (S427).
pub const FINDING_WHO: &str = "finding who, when and where with the decision model";

/// Whether causes are looked for by the clauses either side of a word of cause and by pairs of things,
/// as they were before the decision model was asked what led to what of every statement (S426):
/// switched off. Parked, not removed: the product owner may switch it back on.
pub(crate) const CAUSES_BY_PAIRS: bool = false;
/// Whether the decision model reads a passage's causes in a step apart, so a passage is read
/// closely only once that step has read it too (S446).
pub(crate) const CAUSES_APART: bool = !CAUSES_BY_PAIRS;

/// The build of the decision model that answers `project` now, among those the project has met
/// (S397): what a map's saved decision steps stand on besides the ontology. Another digest or
/// another precision asks those steps again; the build a folder's records already stand on, and a
/// part its host does not give, ask nothing again.
pub(crate) fn stood_on(
    store: &ProjectStore,
    routes: &Routes,
    project: &str,
) -> Result<cc_extract::build::Stood> {
    let Some((r, s1)) = routes
        .system_one()
        .zip(routes.decision_model(Some(project)))
    else {
        return Ok(Default::default());
    };
    let digest = cc_models::DecisionModel::provenance(&s1)
        .digest
        .unwrap_or_default();
    let quantisation = routes.decision_quantisation.as_deref().unwrap_or("");
    cc_extract::build::stood_on(store, &r.model, &digest, quantisation).map_err(extract_error)
}

/// The version a map's causes are read under (S426); none where they are looked for by pairs.
fn causes_read(under: &str, model: &str) -> Option<String> {
    (!CAUSES_BY_PAIRS).then(|| cc_extract::causes::causes_version(under, model))
}

/// Whether the chat model judges the pairs of events System One is unsure of (S392): switched off,
/// so the chat model makes no bounded decision and an unsure pair stays two, listed for the person.
/// Parked, not removed: the product owner may switch it back on.
pub const CHAT_JUDGES_EVENTS: bool = false;

/// What the joining rule names in the chat judge's place while it is parked (S392).
pub(crate) const SYSTEM_ONE_ONLY: &str =
    "none: System One only, an unsure pair listed for the person";

pub const NO_DECISION_MODEL: &str =
    "no host this project may use holds a System One decision model";

/// The same where a decision model is set up, only on hosts not trusted with material at `level`
/// (S389), as `models/decision-not-trusted` says it.
pub fn untrusted_words(level: Sensitivity) -> String {
    format!(
        "no decision model is on a host trusted with {} material",
        level.words()
    )
}

/// What to say where a step would go to the decision model and the person has switched System One
/// first off (S369): the one coarse setting, which is not the same as no decision model being set up.
pub const SYSTEM_ONE_OFF: &str = "System One first is switched off in Settings";

/// The one coarse setting as it stands, in the person's words (S369).
pub fn system_one_first_words(on: bool) -> String {
    match on {
        true => "System One first is on: each bounded decision goes to the decision model before the chat model.",
        false => "System One first is off: no decision is asked of the decision model. A map reads every passage with the chat model and a question takes its slower paths. Nothing is lost from your sources or the map, and what was decided before is kept.",
    }
    .to_string()
}

/// Whether a model is one of the app's System One decision models: on its list, by its name before the
/// tag (S359). No decision model is named in code.
pub fn is_system_one(model: &str) -> bool {
    cc_models::listed(model).is_some()
}

/// Why the app does or does not use a decision model a host holds, in the person's words (ADR 0069).
pub fn decision_words(model: &str) -> String {
    cc_models::listed_words(model)
}

/// How the same events across documents were joined after extraction.
#[derive(Debug, Clone, PartialEq)]
pub enum Joining {
    /// Not run, and why, in plain words.
    Skipped(String),
    Ran(JoinedEvents),
}

/// What joining the same events did: System One first, the chat model where it was unsure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedEvents {
    /// The System One model, and its host's address (`host:port`).
    pub model: String,
    pub host: String,
    pub judged: usize,
    pub linked: usize,
    /// Pairs neither was sure enough about, left for the person to decide.
    pub unsure: usize,
    pub by_system_one: usize,
    pub by_chat: usize,
    /// Pairs that could not be judged, each with why; they are asked again next time.
    pub failures: Vec<String>,
    /// Of those judged, the pairs an older version of the joining rule had judged (S142); of them,
    /// the joins taken out because the rule no longer makes them, and the joins it newly made.
    pub judged_again: usize,
    pub undone: usize,
    pub made: usize,
    /// The map judged as many pairs as one map may and pairs still wait: they are judged at the next.
    pub more_wait: bool,
}

/// What the chat model is told when it judges a pair of events System One was unsure of. Part of the
/// joining rule's version: changing it has every pair judged again (S142).
pub(crate) const CHAT_JUDGE: &str = "You answer one yes-or-no question about two descriptions, in JSON: `same`, and `confidence` from 0 to 1 that your answer is right.";

impl Joining {
    /// The joining in a sentence.
    pub fn words(&self) -> String {
        match self {
            Joining::Skipped(why) => format!("Same events not joined: {why}."),
            Joining::Ran(j) => {
                let mut words = format!(
                    "Same events joined: {} linked and {} left for you to decide, of {} pairs judged; {} decided by System One ({} at {}), {} by the chat model.",
                    j.linked, j.unsure, j.judged, j.by_system_one, j.model, j.host, j.by_chat
                );
                let s = |n: usize| if n == 1 { "" } else { "s" };
                if j.judged_again > 0 {
                    words.push_str(&format!(
                        " {} pair{} judged again under the new joining rule: {} join{} undone and {} made.",
                        j.judged_again,
                        s(j.judged_again),
                        j.undone,
                        s(j.undone),
                        j.made
                    ));
                } else if j.undone + j.made > 0 {
                    // The kept judgements read again at a new line, nothing asked (S396).
                    words.push_str(&format!(
                        " Judgements kept read again at the line, asking nothing: {} join{} undone and {} made.",
                        j.undone,
                        s(j.undone),
                        j.made
                    ));
                }
                if j.more_wait {
                    words.push_str(&format!(
                        " One map judges {} pairs at most: more wait for the next map.",
                        cc_graph::MAX_JUDGED_PER_RUN
                    ));
                }
                words
            }
        }
    }
}

/// Why a map the app started on its own joined no events: it reads what is new or changed, and no more.
pub const JOINED_BY_THE_PERSONS_MAP: &str = "they wait for a map you start";

/// Why extraction did not run, or what it did.
#[derive(Debug, Clone, PartialEq)]
pub enum Extraction {
    /// No chat model can act as the extractor: skipped, not failed.
    NoChatModel,
    Ran(Box<ExtractionRan>),
    /// The map did only what is quick (arc F1, ADR 0153): cards, labels, topics, the graph from the
    /// cards and the living Wiki, each step timed.
    Fast(Box<crate::fast_prep::FastReport>),
}

/// Whether a deep map has a model to read with: the chat model as the extractor, or, by the
/// inversion (S406), System One first on with a decision model set up, which finds the things and
/// classifies the links with no chat model, leaving it only what code and the decision model leave
/// over. Without either, there is nothing to map Deep with.
pub(crate) fn deep_map_reads(routes: &Routes) -> bool {
    let directs = !routes.system_one_off()
        && (routes.system_one().is_some() || routes.decision_away().is_some());
    routes.get(Role::Extractor).is_some() || directs
}

/// What an extraction that ran did.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractionRan {
    pub host: String,
    pub model: String,
    pub estimate: Estimate,
    pub report: ExtractReport,
    /// Wiki pages written: sources and extraction pages (the Wiki's index is always written).
    pub source_pages: usize,
    pub extraction_pages: usize,
    /// Stopped before every part was read: what was extracted is kept, and the next extraction
    /// picks up with the parts not yet done.
    pub stopped: bool,
    /// Stopped by the person while the Wiki was written, every document read: the pages written
    /// and the pages planned. The rest say why, and are written by the next map.
    pub wiki_stopped: Option<(usize, usize)>,
    /// The Wiki pages this map wrote, counted as its telling counts them (and the build view's panel).
    pub wiki_written: usize,
    /// The model host stopped answering part way: its words. Extraction stopped there, as if
    /// stopped, rather than trying every part left against a host that is not there.
    pub lost: Option<Entry>,
    /// The same events across documents, joined after extraction.
    pub joining: Joining,
    /// What the step that finds the folder's own categories did (S365); none when it did not run.
    pub categories: Option<cc_extract::categories::CategoryReport>,
    /// What the step that classifies links from candidates by decision did (S366); none when it
    /// did not run: no decision model, a map started on its own, a stop, or the budget.
    pub focus: Option<cc_extract::focus::FocusReport>,
    /// What the step that finds things by code and the decision model did (S405); none when it did
    /// not run: no decision model answering, or System One first off.
    pub found: Option<cc_extract::found::FoundReport>,
    /// What the step that finds causes by the decision model did (S426); none when it did not run, as
    /// above.
    pub causes: Option<cc_extract::causes::CausesReport>,
    /// What the step that says who, when and where did (S427); none when it did not run, as above.
    pub who: Option<cc_extract::who::WhoReport>,
    /// How far the folders' passages have come (S410): indexed, skimmed, looked at, put off, failed
    /// and waiting; none where the map is not inverted (System One first off, or no decision model
    /// set up).
    pub backlog: Option<cc_extract::found::Backlog>,
    /// What the map gave the person-wide graph, and what was joined across Shared projects (S048).
    pub person_wide: crate::PersonWideFed,
    /// Each document's summary, written as it was extracted (S125).
    pub summaries: SummaryReport,
    /// The settings and models the map worked with (S401).
    pub settings: crate::Effective,
    /// How the passages were chosen for the closer reading: the reader's skim, or why it did not run.
    pub gate: Gate,
    /// How long the map took, from its first step to its last page (S369).
    pub took: std::time::Duration,
    /// What the reader's queue did (S363): the parts it took in the skim's order and what it left for
    /// a later reading. None when nothing was skimmed, so the folder was read as before.
    pub reading: Option<cc_extract::reader::queue::ReadingReport>,
    /// Each folder's summary from its documents' (S128); none when extraction did not finish.
    pub folders: Option<cc_extract::FolderReport>,
    /// The documents the month's budget held back, by path (S047): a map the app started on its own
    /// leaves them unread once its budget is reached, and a map the person starts reads them.
    pub waiting: Vec<String>,
    /// The project's chapters brought up to the map, and their digests (S052); none when the map
    /// was stopped first, or read the project otherwise than it is set, which leaves them alone.
    pub chapters: Option<crate::ChapterReport>,
    /// The project's wiki, written from the map as it now is (S053); none when the map was stopped
    /// first, or read the project otherwise than it is set.
    pub wiki: Option<crate::WikiReport>,
}

/// How the passages were chosen for the closer reading: the reader's skim (S362, ADR 0126), or why
/// it did not run. The labelled gate on each chunk that came before it is removed (S381).
#[derive(Debug, Clone, PartialEq)]
pub enum Gate {
    /// The reader took the gate's place (S362, ADR 0126): System One skimmed each passage in one
    /// request and its card was kept. Nothing is set aside; `by` is the model and where it answers.
    Skimmed {
        report: cc_extract::reader::SkimReport,
        by: String,
    },
    /// The reader would have skimmed, and no host the project may use holds a decision model: every
    /// passage is read as before the reader.
    NotSkimmed,
    /// System One first is switched off (S369): nothing is skimmed or put off, every passage is read
    /// as before the reader, and what was decided before is kept.
    SwitchedOff,
    /// A decision model is set up and its host was not answering as the map began (S372, ADR 0129):
    /// nothing was skimmed, and what has no card is put off, never read by the chat model in the
    /// skim's place. `by` is the model and where it should answer.
    Away { by: String },
}

impl Gate {
    /// In the person's words.
    pub fn words(&self) -> String {
        match self {
            Gate::NotSkimmed => format!(
                "No passage was skimmed: {NO_DECISION_MODEL}, so every passage is read as before."
            ),
            Gate::SwitchedOff => format!(
                "No passage was skimmed: {SYSTEM_ONE_OFF}, so every passage is read with the chat model, as before. What System One decided earlier is kept."
            ),
            Gate::Away { by } => format!(
                "No passage was skimmed: the decision model ({by}) is not answering. What it has not skimmed is put off and kept, not read by the chat model in its place."
            ),
            Gate::Skimmed { report: r, by } => {
                let mut words = format!(
                    "System One ({by}) has skimmed {} of {} passages, {} of them now, and keeps a card for each.",
                    r.asked + r.already,
                    r.total,
                    r.asked
                );
                let unread = r.failed + r.too_long;
                if r.lost {
                    words.push_str(&format!(
                        " The decision model stopped answering part way: {unread} were not skimmed, and what it has not skimmed is put off and kept, not read by the chat model in its place."
                    ));
                } else if unread > 0 {
                    words.push_str(&format!(
                        " {unread} could not be skimmed ({} failed, {} longer than it reads): they wait for the decision model, and none is read by the chat model in its place.",
                        r.failed, r.too_long
                    ));
                }
                if r.given_up > 0 {
                    words.push_str(&format!(
                        " {} failed at each of three maps and are given up: they are not asked again until their text changes.",
                        r.given_up
                    ));
                }
                if r.novelty_again > 0 {
                    words.push_str(&format!(
                        " {} were asked again what is new, the map having changed.",
                        r.novelty_again
                    ));
                }
                if r.stopped {
                    words
                        .push_str(" The skim was stopped before it had asked about every passage.");
                }
                words
            }
        }
    }
}

/// What summarising the documents did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SummaryReport {
    pub written: usize,
    /// Their text unchanged since their summary: no call made.
    pub unchanged: usize,
    /// Sentences left out because their passage is not in the text.
    pub dropped: usize,
    /// Documents not summarised, by path, with why; tried again next time.
    pub failed: Vec<(String, String)>,
}

impl SummaryReport {
    /// In the person's words.
    pub fn words(&self) -> String {
        let mut s = format!(
            "Summaries: {} written, {} unchanged",
            self.written, self.unchanged
        );
        if self.dropped > 0 {
            s.push_str(&format!(
                ", {} {} left out for a passage not in the text",
                self.dropped,
                if self.dropped == 1 {
                    "sentence"
                } else {
                    "sentences"
                }
            ));
        }
        if !self.failed.is_empty() {
            s.push_str(&format!(", {} not summarised", self.failed.len()));
        }
        s.push('.');
        s
    }
}

/// Where extraction is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractStep<'a> {
    /// What extracting what is left will take, before it starts.
    Estimated {
        estimate: &'a Estimate,
        model: &'a str,
        /// The host's address as the person typed it (`host:port`), never its id.
        host: &'a str,
        /// About how many minutes it will take at the hosts' measured speed (S046); none when unmeasured.
        minutes: Option<u32>,
    },
    /// A part of a document was extracted (or skipped, unchanged).
    Part {
        path: &'a str,
        done: usize,
        total: usize,
    },
    /// A model call of the map was answered (S326): what it read and wrote, and its time to its first
    /// token and in all, so a slow host is told from a long reply. One answered from the saved replies
    /// took no time and says so.
    Call {
        /// The host's address as the person typed it (`host:port`), never its id.
        host: &'a str,
        tokens_in: u32,
        tokens_out: u32,
        first_ms: Option<u64>,
        total_ms: u64,
        cached: bool,
    },
    /// What the map is doing now (S296): told as it enters a step, as a document is begun or done, as
    /// a part's things and links are stored, and as a counted step moves on. Each one stands in
    /// place of the last.
    Doing(&'a Doing),
    /// The pages the map is about to write to the Wiki, in the order it will write them, told once
    /// before the first model call for any of them (S298), and again as each document is read (S300).
    /// The flag says the plan is still growing: told while documents are read, more pages join it
    /// later (the next documents', then the Wiki's own at its step, where it is told whole).
    WikiPlan(&'a [crate::PagePlanned], bool),
    /// One of those pages, as it is being written, written, or not written with why (S298).
    WikiPage(&'a crate::PageTold),
}

/// A step of a map, in the order a map takes them (S296).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapStep {
    /// The folder's files are found, read and cut into passages.
    Files,
    /// The passages are embedded by meaning.
    Passages,
    /// System One sets passages aside, each new document's type is suggested, and what is left to
    /// read is counted.
    Choosing,
    /// The chat model reads each document into the graph.
    Reading,
    /// Each document's summary, then each folder's.
    Summarising,
    /// The folder's own kinds of link are looked for, links are classified by decision, and the
    /// same events across documents are joined.
    Joining,
    /// The Wiki's pages are written: sources, extraction, chapters and their digests, the Wiki itself.
    Wiki,
}

impl MapStep {
    /// The step in plain words, as the end of a sentence has it: "reading the documents".
    pub fn words(self) -> &'static str {
        match self {
            MapStep::Files => "reading the files",
            MapStep::Passages => "preparing the passages",
            MapStep::Choosing => "choosing what to read",
            MapStep::Reading => "reading the documents",
            MapStep::Summarising => "summarising",
            MapStep::Joining => "joining the same events",
            MapStep::Wiki => "writing the Wiki",
        }
    }
}

/// What a map is doing now (S296): its step, the documents being read, what the graph holds so far,
/// and how far a step that can be counted has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doing {
    pub step: MapStep,
    /// The step as a line of its own says it: "Reading the documents", "Summarising the folders".
    pub words: String,
    /// The documents being read now, by their paths in the folder, in the order they were begun.
    pub reading: Vec<String>,
    /// The things and the links the project's graph holds now.
    pub things: usize,
    pub links: usize,
    /// How far the step has got, done of all, where it can be counted.
    pub counted: Option<(usize, usize)>,
}

impl Doing {
    /// The map entering `step`, nothing being read and nothing counted, the graph holding `things`
    /// and `links`.
    pub fn entering(step: MapStep, things: usize, links: usize) -> Doing {
        Doing {
            step,
            words: sentence(step.words()),
            reading: Vec::new(),
            things,
            links,
            counted: None,
        }
    }

    /// The same, said in `words`: a step that has more than one part names the part.
    pub fn saying(mut self, words: &str) -> Doing {
        self.words = sentence(words);
        self
    }

    /// The same, `done` of `total` through.
    pub fn counted(mut self, done: usize, total: usize) -> Doing {
        self.counted = Some((done, total));
        self
    }
}

/// `words` with its first letter a capital.
fn sentence(words: &str) -> String {
    let mut rest = words.chars();
    rest.next()
        .map(|c| c.to_uppercase().chain(rest).collect())
        .unwrap_or_default()
}

/// One cited source, numbered in reading order across the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Citation {
    pub number: usize,
    /// The handle the claim cited, as the model wrote it.
    pub handle: String,
    pub doc_id: String,
    /// The document's path in the project's folder.
    pub document: String,
    /// The span in the document's parsed text, in characters.
    pub start: usize,
    pub end: usize,
    pub snippet: String,
    /// Where the span is, as a person cites it: a workbook's cell (`Costs!C14`) or a PDF's page
    /// (`page 3`); none in a document of one page (S143, S144).
    #[serde(default)]
    pub place: Option<String>,
}

/// Sets each citation's place from its document's pages, reading each document once.
pub(crate) fn place_citations(
    store: &ProjectStore,
    drawn: &[cc_ingest::Drawn<'_>],
    claims: &mut [CitedClaim],
) {
    let mut docs: BTreeMap<String, Option<cc_ingest::Parsed>> = BTreeMap::new();
    for c in claims.iter_mut().flat_map(|c| c.citations.iter_mut()) {
        let parsed = docs.entry(c.doc_id.clone()).or_insert_with(|| {
            cc_ingest::parsed_across(store, drawn, &c.doc_id)
                .ok()
                .flatten()
        });
        // A page or a cell where the document has them, else the section the passage sits under, so a
        // place is never named by characters (S164).
        c.place = parsed.as_ref().and_then(|p| {
            cc_ingest::place(p, c.start, c.end).or_else(|| {
                cc_ingest::Headings::of(&p.text)
                    .path_at(c.start)
                    .and_then(|path| path.rsplit(" > ").next().map(|h| format!("under {h}")))
            })
        });
    }
}

/// A claim that stood, with its sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitedClaim {
    pub text: String,
    pub citations: Vec<Citation>,
    /// Why the claim is marked as not stated by its sources, when the support check found so (S038).
    #[serde(default)]
    pub support: Option<String>,
    /// Why the claim is open (S456): the check of a fact of it could not be finished, as nobody was
    /// there to judge it, its call failed or the check was ended. Neither stated nor found not
    /// stated: no failed check, and never both this and `support`.
    #[serde(default)]
    pub open: Option<String>,
    /// The scholarly references the claim gives that were not verified, each as it is shown: "Reference
    /// not verified", the reference and why (S083). Empty when it gives none, or each was verified.
    #[serde(default)]
    pub references: Vec<String>,
}

/// An answer as the person reads it: each claim with its sources resolved to document spans, the
/// caveats, the verifier's verdict and what was read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnswerReport {
    pub run: String,
    pub question: String,
    pub claims: Vec<CitedClaim>,
    pub caveats: Vec<String>,
    pub verified: bool,
    pub supported: usize,
    pub unsupported: usize,
    /// The verdict in a sentence.
    pub verdict: String,
    /// Warnings beside the verdict, in the verifier's words, each naming its claim (such as a name
    /// the claim's sources never mention). They never change `verified`.
    #[serde(default)]
    pub warnings: Vec<String>,
    /// What was read, in a sentence.
    pub reading: String,
    /// What System One read the task type as (routing runs in shadow: the kind given stands), in a
    /// sentence, when it was asked.
    #[serde(default)]
    pub routing: Option<String>,
    /// The support check fact by fact, when it ran (S038).
    #[serde(default)]
    pub support: Option<crate::SupportReport>,
    /// The hash of the harness tree the run ran on (S030); none for an answer kept before it was recorded.
    #[serde(default)]
    pub harness: Option<String>,
    /// The settings and models the run worked with (S401); none for an answer kept before they were
    /// recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<crate::Effective>,
    /// The kind the run worked as, by its key (S181); none for an answer kept before kinds were kept,
    /// which was an answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Whether its kind was open when it was asked (S184): typed with no kind chosen, so the planner
    /// chose it. An improve pass's probe asks as it was asked, so it replays the same requests.
    #[serde(default)]
    pub open: bool,
    /// What the run drew on (S186), from what it was shown as its record holds it, never from the model's
    /// words: the documents, each with how many of its passages it was shown and the first to open at, and
    /// the Wiki pages. Empty for an answer kept before it was recorded.
    #[serde(default)]
    pub drew_on: DrewOn,
    /// What an unchecked kind delivered (S182): its text or its reply, and the files it changed. Its
    /// result is not source-checked, holds no claims and is never shown as checked. None for a checked
    /// kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written: Option<Written>,
    /// How far the project's folder was read when the run ended (S446), in the sentences of
    /// [`crate::ReadingState::coverage`]: what the answer could draw on, and what it could not. Empty for
    /// an answer kept before it was recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coverage: Vec<String>,
}

impl AnswerReport {
    /// Whether the result was source-checked: every checked kind's is, and no unchecked kind's is.
    pub fn checked(&self) -> bool {
        self.written.is_none()
    }
}

/// What a run drew on (S186): each document it was shown, by its path, and the Wiki pages.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrewOn {
    #[serde(default)]
    pub documents: Vec<DrewOnDocument>,
    #[serde(default)]
    pub pages: Vec<String>,
}

/// A document a run was shown: how many of its passages, and the first, which opens it there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrewOnDocument {
    pub passages: usize,
    pub first: Citation,
}

/// What the run drew on, from its ledger alone (S186): every handle it was shown, resolved as a claim's
/// citations are, grouped by document in the order first shown; and the Wiki pages it was shown. A name the
/// model wrote that the run was never shown is not in the ledger, so it is never listed.
pub(crate) fn drew_on(
    store: &ProjectStore,
    drawn: &[cc_ingest::Drawn<'_>],
    book: &HandleBook,
    shown: &[cc_core::Handle],
) -> Result<DrewOn> {
    let mut pages = Vec::new();
    let mut cites = Vec::new();
    for h in shown {
        match book.resolve(h) {
            Some((HandleKind::Page, key)) => {
                if !pages.iter().any(|p: &String| p == key) {
                    pages.push(key.to_string());
                }
            }
            Some((HandleKind::Output, _)) | None => {}
            Some(_) => cites.push(h.clone()),
        }
    }
    let all = Delivery::Answer {
        claims: vec![cc_core::Claim {
            text: String::new(),
            cites,
        }],
        caveats: Vec::new(),
    };
    let mut documents: Vec<DrewOnDocument> = Vec::new();
    for c in resolve(store, drawn, book, &all)?
        .into_iter()
        .flat_map(|c| c.citations)
    {
        match documents.iter_mut().find(|d| d.first.doc_id == c.doc_id) {
            Some(d) => d.passages += 1,
            None => documents.push(DrewOnDocument {
                passages: 1,
                first: c,
            }),
        }
    }
    Ok(DrewOn { documents, pages })
}

/// Every passage a run was shown, as a citation of it (S483): the spans of the evidence handles in
/// `shown`, each once, read as the run read them.
pub(crate) fn shown_passages(
    store: &ProjectStore,
    drawn: &[cc_ingest::Drawn<'_>],
    book: &HandleBook,
    shown: &[cc_core::Handle],
) -> Result<Vec<Citation>> {
    let cites: Vec<cc_core::Handle> = shown
        .iter()
        .filter(|h| matches!(book.resolve(h), Some((HandleKind::Evidence, _))))
        .cloned()
        .collect();
    let all = Delivery::Answer {
        claims: vec![cc_core::Claim {
            text: String::new(),
            cites,
        }],
        caveats: Vec::new(),
    };
    Ok(resolve(store, drawn, book, &all)?
        .into_iter()
        .flat_map(|c| c.citations)
        .collect())
}

/// What a run read, named as the person knows it (S250): each document by its path, once, and a Wiki
/// page by its own; never a key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadNamed {
    pub in_full: Vec<String>,
    pub in_parts: Vec<String>,
    pub searched_only: Vec<String>,
    pub not_read: Vec<String>,
}

/// What stands for a passage whose document has since left the project.
pub const DOCUMENT_GONE: &str = "a document no longer in the project";

/// The names of what `keys` hold, in the order first met: a passage's document by its path, each once,
/// one that is gone said as such; a Wiki page by its path; anything else counted, never shown.
pub(crate) fn names_of(paths: &BTreeMap<String, String>, keys: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut other = 0usize;
    for key in keys {
        let name = match cc_core::span_document(key) {
            Some(doc) => paths
                .get(doc)
                .cloned()
                .unwrap_or_else(|| DOCUMENT_GONE.to_string()),
            None if key.ends_with(".md") => format!("the Wiki page {key}"),
            None => {
                other += 1;
                continue;
            }
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    match other {
        0 => {}
        1 => names.push("1 passage of the map".to_string()),
        n => names.push(format!("{n} passages of the map")),
    }
    names
}

/// What an unchecked kind delivered (S182): for a draft, an edit or a transformation, its title and
/// its sections, each a heading and paragraphs, a gap marked `[missing: …]` where it goes (S196); for a
/// chat or file work, its reply in `done` and the files it changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Written {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub sections: Vec<WrittenSection>,
    #[serde(default)]
    pub done: String,
    #[serde(default)]
    pub files: Vec<String>,
    /// A review's changes to the open document (S223): its words as they stand, the new words and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<cc_core::Suggested>,
    /// The run asked to change something with a tool, a file of the folder most often, whether or not
    /// the change was then made (S350): what it wrote says what was done, and none of it is put into the
    /// file open in front of the person.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub acted: bool,
}

/// A heading and its paragraphs, in order: their words, with no mark of the writer's markup (S264).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrittenSection {
    pub heading: String,
    pub paragraphs: Vec<String>,
    /// Each paragraph as runs of plain, bold and italic text, one entry a paragraph; empty when none of
    /// the section's paragraphs has any formatting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Vec<crate::markup::Run>>,
}

impl WrittenSection {
    /// The sections a writer's section makes once its markup is read (S264): a markdown heading among
    /// its paragraphs starts a section of its own, each line of text is a paragraph, and bold and italic
    /// are kept as runs beside the plain words.
    fn read(heading: &str, paragraphs: &[&str]) -> Vec<WrittenSection> {
        use crate::markup::{self, Line};
        let mut out = Vec::new();
        let mut now = (markup::heading(heading), Vec::<Vec<markup::Run>>::new());
        let mut close = |(heading, runs): (String, Vec<Vec<markup::Run>>), last: bool| {
            if heading.is_empty() && runs.is_empty() && !last {
                return;
            }
            out.push(WrittenSection {
                heading,
                paragraphs: runs.iter().map(|r| markup::plain(r)).collect(),
                runs: if runs.iter().any(|r| markup::formatted(r)) {
                    runs
                } else {
                    Vec::new()
                },
            });
        };
        for line in paragraphs.iter().flat_map(|p| markup::lines(p)) {
            match line {
                Line::Heading(h) if now.0.is_empty() && now.1.is_empty() => now.0 = h,
                Line::Heading(h) => close(std::mem::replace(&mut now, (h, Vec::new())), false),
                Line::Text(runs) => now.1.push(runs),
            }
        }
        close(now, true);
        out
    }
}

impl Written {
    /// What an unchecked delivery holds, or none for a checked one.
    pub fn of(delivery: &cc_core::Delivery, checked: bool) -> Option<Written> {
        if checked {
            return None;
        }
        Some(match delivery {
            cc_core::Delivery::Document {
                title,
                sections,
                changes,
                ..
            } => Written {
                changes: changes.clone(),
                title: crate::markup::heading(title),
                sections: sections
                    .iter()
                    .flat_map(|s| {
                        let paragraphs: Vec<&str> =
                            s.claims.iter().map(|c| c.text.as_str()).collect();
                        WrittenSection::read(&s.heading, &paragraphs)
                    })
                    .collect(),
                ..Written::default()
            },
            cc_core::Delivery::Result { done, files, .. } => Written {
                done: done.clone(),
                files: files.clone(),
                ..Written::default()
            },
            other => Written {
                sections: {
                    let claims = other.claims();
                    let paragraphs: Vec<&str> = claims.iter().map(|c| c.text.as_str()).collect();
                    WrittenSection::read("", &paragraphs)
                },
                ..Written::default()
            },
        })
    }
}

/// How a question is asked: afresh, in the project's chat after a turn (none for a new line), or as a
/// probe of an improve pass, which starts from the line of the chat its first answer did and is no turn
/// of it (S101).
/// What the window says of a task beside its words: the kind the person chose, if any (S184), and the
/// file open in front of them, its outline and selection (S194).
#[derive(Debug, Clone, Copy, Default)]
pub struct Asking<'a> {
    pub kind: Option<TaskKind>,
    pub open: Option<&'a str>,
}

/// Where a run's kind comes from (S184).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KindGiven {
    /// Given by the code that asks, such as an eval's answer: routed in shadow, and it stands.
    Given(TaskKind),
    /// Chosen by the person, a skill or an action: not routed.
    Chosen(TaskKind),
    /// Typed into the composer with no kind chosen: the planner chooses.
    Open,
}

impl KindGiven {
    fn kind(self) -> TaskKind {
        match self {
            KindGiven::Given(k) | KindGiven::Chosen(k) => k,
            KindGiven::Open => TaskKind::Answer,
        }
    }
}

enum How<'a> {
    Afresh,
    InChat(Option<u32>),
    Probe(&'a crate::improve::Probe),
}

/// What asking gave: the outcome, and for a delivery the answer resolved to its sources.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    /// The run this ask was, its records in the project's work graph kept under it; a document task's
    /// asks taken as one name each slot's run.
    pub runs: Vec<String>,
    pub outcome: Outcome,
    pub answer: Option<AnswerReport>,
    /// What the run spent on its own model calls, as the core counted it: calls, tokens, time, and those
    /// answered from the response cache (S092). The checks after the run are not in it.
    pub spent: Meter,
    /// What the turn's question taught the person's profile (S104): each change, to show as
    /// "Remembered: …" with its undo, and why something heard was not kept. Empty outside a chat.
    pub taught: crate::Taught,
    /// The orientation the run had, or why it had none, as its log records it (S054).
    pub oriented: cc_core::Oriented,
    /// Where each step's time went (S449): the reading before the run, each step, and the checks
    /// after it. Counts only.
    pub spans: Vec<crate::StepSpan>,
    /// What each call of the chat model was sent (S458), those of the check of its facts among
    /// them: what the call was for and its prompt's size. Counts only.
    pub sent: Vec<crate::ChatSent>,
}

/// A research run's page as kept in the Wiki, or why it could not be written (S082).
type PageKept = std::result::Result<crate::ResearchPage, String>;

/// What a chat-model call of a run was for, in a word, as [`crate::ChatSent`] says it.
fn sent_for(purpose: cc_core::ModelPurpose) -> &'static str {
    use cc_core::ModelPurpose as P;
    match purpose {
        P::Brief => "brief",
        P::CompactHistory => "history",
        P::Plan => "plan",
        P::ReadPart => "read part",
        P::Investigate => "look further",
        P::Write | P::WriteShort => "write",
        P::Repair => "repair",
    }
}

/// A new run's id: `ask-` and the second it began, and a count after where another began in the
/// same second, so two asks at once (`harness fill` asks two) never share one run's rows.
pub(crate) fn new_run_id() -> String {
    static LAST: Mutex<(u64, u32)> = Mutex::new((0, 0));
    let now = now_secs();
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    if last.0 == now {
        last.1 += 1;
        format!("ask-{now}-{}", last.1)
    } else {
        *last = (now, 0);
        format!("ask-{now}")
    }
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The time now in seconds, as the curator and a lesson's use are given it (S103).
pub(crate) fn now_i64() -> i64 {
    i64::try_from(now_secs()).unwrap_or(i64::MAX)
}

fn failure(e: &impl Catalogued) -> Failure {
    Failure::from(e.entry())
}

/// A call a tool could not take, as the one-line correction the model is given.
fn corrected(e: cc_tools::ToolError) -> Failure {
    let entry = e.entry();
    Failure {
        problem: entry.problem.to_string(),
        message: e.correction(),
        next_step: entry.next_step,
    }
}

impl App {
    /// Each role routed to a model for a project's material at `level` ([`App::level`]): only to
    /// hosts the level allows, since the extractor, the answerer and System One read its documents.
    /// Asks each host what it holds now, for the measurements of the models it still has.
    pub async fn routes(&self, level: Sensitivity) -> Result<Routes> {
        self.routes_keeping(level, None).await
    }

    /// The routes for the next question in `project`'s chat: as [`App::routes`] at the level it is asked
    /// at, with the planner and answerer kept on the host its last question was asked on while that
    /// host answers and holds a model that fits (S013). A pin still wins.
    pub async fn chat_routes(&self, project: &ProjectEntry) -> Result<Routes> {
        let kept = self
            .answered_on
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&project.id)
            .cloned();
        self.routes_keeping(self.ask_level(project), kept.as_deref())
            .await
    }

    /// [`App::routes`], with the planner and answerer kept on `keep` while it answers and fits.
    pub(crate) async fn routes_keeping(
        &self,
        level: Sensitivity,
        keep: Option<&str>,
    ) -> Result<Routes> {
        let hosts = self.hosts()?;
        // Private material is held from a host that waits for the person's yes (S132).
        let pool = hosts.pool_now().await?;
        let views = hosts.list().await?;
        // A host is kept only while it answers.
        let keep = keep.filter(|id| views.iter().any(|v| &v.id == id && v.problem.is_none()));
        let mut routes = BTreeMap::new();
        let mut untrusted = BTreeMap::new();
        for role in Role::ALL {
            let found = match keep {
                Some(host) if role == Role::Planner => pool.route_keeping(role, level, host),
                _ => pool.route_for(role, level),
            };
            let (config, model) = match found {
                Ok(found) => found,
                Err(
                    e @ (ModelsError::NoTrustedHost { .. }
                    | ModelsError::PrivateWaitsForYes { .. }
                    | ModelsError::NoHostForConfidential { .. }),
                ) => {
                    untrusted.insert(role, e);
                    continue;
                }
                Err(_) => continue,
            };
            {
                let view = views
                    .iter()
                    .filter(|v| v.id == config.id)
                    .flat_map(|v| v.models.iter())
                    .find(|m| m.name == model);
                let abilities = view.and_then(|m| m.abilities.clone());
                // Each role's calls are kept under its key and the model's digest (S153).
                let digest = view.map(|m| m.digest.clone()).unwrap_or_default();
                routes.insert(
                    role,
                    Routed {
                        client: hosts
                            .client_for(&config.id, &model)?
                            .for_role(role.key())
                            .with_digest(digest)
                            .at_level(level),
                        host: config.id.clone(),
                        address: address_of(&config.base_url),
                        model,
                        abilities,
                    },
                );
            }
        }
        let mut system_one = None;
        let allowed: Vec<String> = hosts
            .configs()?
            .into_iter()
            .filter(|c| pool.allows(level, c))
            .map(|c| c.id)
            .collect();
        // A decision role goes to its pin, else the app's list in order, among the models the allowed
        // hosts hold, from records kept: nothing is probed here (S359).
        let allowed_views: Vec<cc_models::HostView> = views
            .iter()
            .filter(|v| allowed.contains(&v.id))
            .cloned()
            .collect();
        let routed = |held: &cc_models::Held| -> Result<Routed> {
            Ok(Routed {
                client: hosts
                    .client(&held.host)?
                    .for_role(cc_models::SYSTEM_ONE_ROLE)
                    .with_digest(held.digest.clone())
                    .at_level(level),
                address: address_of(&hosts.config(&held.host)?.base_url),
                host: held.host.clone(),
                model: held.model.clone(),
                abilities: None,
            })
        };
        let mut decision_runtime = None;
        let mut decision_quantisation = None;
        let mut decision_served = None;
        let mut decision_as = None;
        if let Some(route) =
            hosts.decision_route(cc_models::DecisionRole::Decider, &allowed_views)?
        {
            system_one = Some(routed(&route.held)?);
            decision_runtime = Some(route.held.runtime.clone());
            decision_quantisation = route
                .held
                .capability
                .as_ref()
                .map(|c| c.quantisation.clone())
                .filter(|q| !q.is_empty());
            decision_served = Served::of(route.held.capability.as_ref());
            decision_as = Some(route.as_role);
        }
        // None answers, and one was seen to answer on a host that cannot be read just now: set up
        // and away, which a map does not treat as none being set up (S372).
        let decision_away = match &system_one {
            Some(_) => None,
            None => hosts
                .decision_model_away(&allowed_views)?
                .map(|(host, model)| -> Result<String> {
                    Ok(format!(
                        "{model} at {}",
                        address_of(&hosts.config(&host)?.base_url)
                    ))
                })
                .transpose()?,
        };
        // None on a host the level allows, and none away, but one on a host it does not: set up,
        // and not trusted with this material (S389).
        let decision_untrusted = match (&system_one, &decision_away) {
            (None, None) => hosts
                .decision_route(cc_models::DecisionRole::Decider, &views)?
                .map(|_| level),
            _ => None,
        };
        let mut locate_unit = None;
        let mut locate_quantisation = None;
        let mut locate_served = None;
        let locate = match hosts.decision_route(cc_models::DecisionRole::Locate, &allowed_views)? {
            Some(route) => {
                locate_unit = route.held.capability.as_ref().and_then(|c| c.offsets);
                locate_quantisation = route
                    .held
                    .capability
                    .as_ref()
                    .map(|c| c.quantisation.clone())
                    .filter(|q| !q.is_empty());
                locate_served = Served::of(route.held.capability.as_ref());
                Some(routed(&route.held)?)
            }
            None => None,
        };
        let allowed = &allowed;
        let mut unmeasured: Vec<(bool, ModelsError)> = views
            .iter()
            .flat_map(|v| {
                v.models
                    .iter()
                    .filter(|m| m.abilities.is_none())
                    .filter_map(move |m| {
                        let why = m.problem.clone()?;
                        Some((
                            !allowed.contains(&v.id),
                            ModelsError::NotMeasured {
                                model: m.name.clone(),
                                address: address_of(&v.base_url),
                                id: v.id.clone(),
                                why,
                            },
                        ))
                    })
            })
            .collect();
        unmeasured.sort_by_key(|(untrusted, _)| *untrusted);
        // Every other allowed host whose model fits each role: the extractor's and the part reader's work
        // spreads across them (S013), and a role whose host stops answering moves to the next (S014).
        let mut spread: BTreeMap<Role, Vec<Routed>> = BTreeMap::new();
        let routed_on: BTreeMap<Role, String> =
            routes.iter().map(|(r, x)| (*r, x.host.clone())).collect();
        for (role, (config, model)) in Role::ALL.into_iter().flat_map(|role| {
            let own = routed_on.get(&role).cloned();
            pool.spread_for(role, level)
                .into_iter()
                .filter(move |(c, _)| own.as_ref() != Some(&c.id))
                .map(move |found| (role, found))
        }) {
            let view = views
                .iter()
                .filter(|v| v.id == config.id)
                .flat_map(|v| v.models.iter())
                .find(|m| m.name == model);
            let abilities = view.and_then(|m| m.abilities.clone());
            let digest = view.map(|m| m.digest.clone()).unwrap_or_default();
            spread.entry(role).or_default().push(Routed {
                client: hosts
                    .client_for(&config.id, &model)?
                    .for_role(role.key())
                    .with_digest(digest)
                    .at_level(level),
                host: config.id.clone(),
                address: address_of(&config.base_url),
                model,
                abilities,
            });
        }
        // The one coarse setting (S369): off, nothing is handed to the decision model. No model, no
        // Locate, and no record of one away, which would pause a map that should read as before.
        let first_off = !crate::settings::harness_settings_in(&self.person)?.system_one_first;
        let keep = |route: Option<Routed>| route.filter(|_| !first_off);
        Ok(Routes {
            roles: routes,
            system_one: keep(system_one),
            decision_spent: Default::default(),
            decision_runtime,
            decision_quantisation,
            decision_as: decision_as.filter(|_| !first_off),
            decision_away: decision_away.filter(|_| !first_off),
            decision_untrusted: decision_untrusted.filter(|_| !first_off),
            first_off,
            mapping: false,
            locate: keep(locate),
            locate_unit,
            locate_quantisation,
            decision_served,
            locate_served,
            untrusted,
            unmeasured: unmeasured.into_iter().map(|(_, e)| e).collect(),
            spread,
        })
    }

    /// How a project's documents are read into the graph (S046): in one combined pass, unless it was
    /// switched to two.
    pub fn passes(&self, project: &ProjectEntry) -> Result<cc_extract::Passes> {
        let store = self.open_project(&project.id)?;
        cc_extract::passes(&store).map_err(extract_error)
    }

    /// Switches how a project's documents are read (S046), kept with the project. Nothing is read here:
    /// its next map reads every part again the other way, and takes back what the earlier reading alone
    /// wrote. Off by default, and compared with the one pass by `harness eval`.
    pub fn set_passes(&self, project: &ProjectEntry, passes: cc_extract::Passes) -> Result<()> {
        let store = self.open_project(&project.id)?;
        cc_extract::set_passes(&store, passes).map_err(extract_error)
    }

    /// What reading the project in `passes` would still ask (S046): nothing when every part of its
    /// documents is read so already.
    pub fn unread_as(
        &self,
        project: &ProjectEntry,
        passes: cc_extract::Passes,
    ) -> Result<Estimate> {
        let store = self.open_project(&project.id)?;
        let ontology = self.modules().ontology_of(&store)?;
        cc_extract::estimate_as(&store, &ontology, passes).map_err(extract_error)
    }

    /// The documents whose reading in the graph is not the one the project is set to (S046): a project
    /// switched and not yet mapped again has them, and one an eval read the other way and could not
    /// read back. Its next map reads them as set.
    pub fn read_otherwise(&self, project: &ProjectEntry) -> Result<usize> {
        let store = self.open_project(&project.id)?;
        let ontology = self.modules().ontology_of(&store)?;
        cc_extract::read_otherwise(&store, &ontology).map_err(extract_error)
    }

    /// Extracts the project's parsed documents into the graph through the extractor's model, then
    /// writes the Wiki's source and extraction pages and the Wiki's index. Parts extracted before
    /// under the same prompt are skipped. With no model for the extractor it is skipped, not failed.
    pub async fn extract(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        progress: impl FnMut(ExtractStep<'_>),
    ) -> Result<Extraction> {
        self.extract_until(project, routes, progress, &|| false)
            .await
    }

    /// [`App::extract`] with the project read in `passes` this once, its setting left as it is (S046):
    /// how `harness eval` reads a project for an arm that reads it the other way, and back. Until it is
    /// read as set again its graph holds a reading it is not set to ([`App::read_otherwise`]).
    pub async fn extract_as(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        passes: cc_extract::Passes,
        progress: impl FnMut(ExtractStep<'_>),
    ) -> Result<Extraction> {
        self.extract_reading(
            project,
            routes,
            Some(passes),
            cc_extract::Started::ByPerson,
            progress,
            &|| false,
        )
        .await
    }

    /// [`App::extract`], asking `stop` before each document and each part: once it says yes, no
    /// further model call is made, what was extracted is kept, and `stopped` says so. The parts not
    /// reached are tried next time, as unchanged parts already done are skipped.
    pub async fn extract_until(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        progress: impl FnMut(ExtractStep<'_>),
        stop: &dyn Fn() -> bool,
    ) -> Result<Extraction> {
        self.extract_reading(
            project,
            routes,
            None,
            cc_extract::Started::ByPerson,
            progress,
            stop,
        )
        .await
    }

    /// Whether a map of the project would read no document: every part of every document in its
    /// folders is extracted already, by the chat model or by code and System One. A part put off by
    /// the reader, or waiting for the decision model, is still to read: a map the app starts on its
    /// own then takes up a share of it, bounded, so it moves on with each opening until none is
    /// left (S410). With nothing to read, a map the app starts on its own does nothing more (S047):
    /// what an earlier map left unwritten, a summary, a digest or an overview, waits with the pairs of
    /// events for a map the person starts. Such a map reads the project the way its last whole map
    /// ran (S485): a choice of Fast or Deep waits for the person's Update map.
    pub fn nothing_to_read(&self, project: &ProjectEntry) -> Result<bool> {
        let store = self.open_project(&project.id)?;
        // A fast map (arc F1) has nothing to read once every folder document has its card, for its
        // text as it is, and what the card names is in the graph. Labels System One could not give
        // (it was away, or a request failed) wait for a map the person starts, so opening a project
        // does not map it again each time.
        if !self.reads_deep(&project.id)? {
            let kept = cc_extract::card::kept_cards(&store)?;
            return Ok(cc_ingest::folder_documents(&store)?.iter().all(|d| {
                !matches!(
                    d.state,
                    cc_ingest::DocState::Parsed | cc_ingest::DocState::ReadInPart
                ) || kept
                    .get(&d.id)
                    .is_some_and(|k| k.sha256 == d.sha256 && k.graphed)
            }));
        }
        let ontology = self.modules().ontology_of(&store)?;
        let passes = cc_extract::passes(&store).map_err(extract_error)?;
        let estimate = cc_extract::estimate_as(&store, &ontology, passes).map_err(extract_error)?;
        Ok(estimate.documents == 0)
    }

    /// [`App::extract_until`] for a map the app starts on its own (S047), held to the project's budget
    /// in tokens a month: once what such maps spent this month reaches it, the chat model is asked
    /// nothing more (the skim of new passages is no part of the budget).
    /// A document with a part or a summary no map has yet tried is not started and waits, named in
    /// `waiting`; one with only what a map tried before and could not do is left as it is, not
    /// waiting, as mapping it now may fail the same way; and no folder is summarised, whether or not
    /// a document waits. A document being read as the budget is reached is finished, summary and all.
    /// A reply taken from the response cache costs nothing. It finds things and classifies links by
    /// decision as a map the person starts does, bounded, each passage once (S410). Under its budget
    /// or past it, such a map joins no events and asks nothing about the same people across
    /// projects: those wait for a map the person starts. Opening a project whose files have not
    /// changed asks no model anything once nothing is put off or waiting ([`App::nothing_to_read`]).
    pub async fn extract_on_its_own(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        progress: impl FnMut(ExtractStep<'_>),
        stop: &dyn Fn() -> bool,
    ) -> Result<Extraction> {
        self.extract_reading(
            project,
            routes,
            None,
            cc_extract::Started::OnItsOwn,
            progress,
            stop,
        )
        .await
    }

    /// The extraction, the project read as it is set, or in `reads` this once. Every call it makes is
    /// counted in the month's spend under who `started` it (S047). As it ends, stopped, failed or done,
    /// the graph chooses afresh which things a view draws (S301): never while it runs, so nothing drawn
    /// leaves the picture while a person watches it grow.
    async fn extract_reading(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        reads: Option<cc_extract::Passes>,
        started: cc_extract::Started,
        progress: impl FnMut(ExtractStep<'_>),
        stop: &dyn Fn() -> bool,
    ) -> Result<Extraction> {
        let once = reads.is_some();
        let own = started == cc_extract::Started::OnItsOwn;
        let done = self
            .extract_reading_now(project, routes, reads, started, progress, stop)
            .await;
        let chosen = self.open_project(&project.id).and_then(|store| {
            Graph::new(&store)
                .and_then(|g| g.choose_drawn())
                .map_err(graph_error)
        });
        let done = match (done, chosen) {
            (Err(e), _) | (Ok(_), Err(e)) => return Err(e),
            (Ok(done), Ok(_)) => done,
        };
        // The way a map the person started ran to its end is kept for the project's questions and
        // the app's own maps (S485); a reading in other passes this once, one stopped, or a map the
        // app started on its own, which reads that way already, leaves it as it was.
        let whole = match &done {
            _ if once || own => None,
            Extraction::Fast(fast) => (!fast.stopped).then_some(false),
            Extraction::Ran(ran) => (!ran.stopped).then_some(true),
            Extraction::NoChatModel => None,
        };
        if let Some(deep) = whole {
            self.mark_mapped(&project.id, deep)?;
        }
        Ok(done)
    }

    async fn extract_reading_now(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        reads: Option<cc_extract::Passes>,
        started: cc_extract::Started,
        progress: impl FnMut(ExtractStep<'_>),
        stop: &dyn Fn() -> bool,
    ) -> Result<Extraction> {
        // Fast prep (arc F1, ADR 0153): the map does only what is quick, with no model needed but
        // System One's labels; the deep reading waits for the questions, unless the project is
        // mapped Deep (S485). A map the app starts on its own reads it the way it was last mapped
        // whole: the person's choice waits for their Update map.
        let deep = match started {
            cc_extract::Started::OnItsOwn => self.reads_deep(&project.id)?,
            cc_extract::Started::ByPerson => self.maps_deep(&project.id)?,
        };
        if !deep {
            let _ = (&reads, &started, &progress);
            return Ok(Extraction::Fast(Box::new(
                Box::pin(self.fast_map(project, routes, stop)).await?,
            )));
        }
        let routed = routes.get(Role::Extractor);
        if !deep_map_reads(routes) {
            return match routes.missing(Role::Extractor) {
                e @ (ModelsError::NoTrustedHost { .. }
                | ModelsError::PrivateWaitsForYes { .. }
                | ModelsError::NotMeasured { .. }) => Err(e.into()),
                _ => Ok(Extraction::NoChatModel),
            };
        }
        let began = std::time::Instant::now();
        // A map's decision requests wait behind a person's on their host's queue (S363).
        let routes = &routes.for_mapping();
        let store = self.open_project(&project.id)?;
        // A page changed in the Wiki's folder since is read as it stands before any is written (S336).
        crate::wiki_folder::read(&store);
        // The budget is the person's, set once for every project (S287).
        crate::budget::follow_app_budget(self.person(), &store)?;
        let ontology = self.modules().ontology_of(&store)?;
        let month = crate::budget::month_now();
        let own = started == cc_extract::Started::OnItsOwn;
        // What a call that was made read and wrote goes on the month's count (S047).
        let count = |usage: &cc_models::Usage, chars: usize| -> std::result::Result<(), Entry> {
            match tokens_counted(usage, chars) {
                0 => Ok(()),
                used => cc_extract::spend(&store, &month, started, used).map_err(|e| e.entry()),
            }
        };
        // Whether a map started on its own has reached the month's budget: it then asks the chat
        // model nothing more.
        let past_budget = || -> Result<bool> {
            Ok(own && cc_extract::budget_reached(&store, &month).map_err(extract_error)?)
        };
        // What the map is doing, told as it changes (S296): the step, the documents being read, and
        // the graph's counts, read as each is told. A count that cannot be read keeps the last one:
        // telling never fails a map.
        let progress = Mutex::new(progress);
        let graph = Graph::new(&store).map_err(graph_error)?;
        let doing = Mutex::new(Doing::entering(MapStep::Choosing, 0, 0));
        let tell = |change: &dyn Fn(&mut Doing)| {
            let mut d = doing.lock().unwrap_or_else(|p| p.into_inner());
            change(&mut d);
            if let Ok(stats) = graph.stats() {
                d.things = usize::try_from(stats.nodes).unwrap_or(0);
                d.links = usize::try_from(stats.edges).unwrap_or(0);
            }
            let mut say = progress.lock().unwrap_or_else(|e| e.into_inner());
            say(ExtractStep::Doing(&d));
        };
        let enter = |step: MapStep, words: &str, counted: Option<(usize, usize)>| {
            tell(&|d: &mut Doing| {
                *d = Doing {
                    counted,
                    ..Doing::entering(step, d.things, d.links).saying(words)
                };
            });
        };
        enter(MapStep::Choosing, MapStep::Choosing.words(), None);
        let set = cc_extract::passes(&store).map_err(extract_error)?;
        let passes = reads.unwrap_or(set);
        // Read otherwise this once, as an eval's arm reads it (S046): the reading is put back
        // afterwards, so it places nothing in the chapters and no digest is written from it (S052).
        let read_otherwise = passes != set;
        // How the passages are chosen for the closer reading. The reader (S362, ADR 0126): System One
        // skims each passage in one request and its card is kept; nothing is set aside. Before the
        // estimate, which counts what will be read. What the labelled gate set aside in an older
        // project (S381 removed it) is read again.
        let reader = self.levers().reader;
        // What the map works with, taken as it starts, as an ask's is (S401).
        let ran_with = self.effective(&store, routes);
        cc_extract::gate_not_run(&store).map_err(|e| AppError::Work(e.entry()))?;
        // An answer of the skim is reused only for the skim, under these categories and lines.
        let gate = match routes
            .system_one()
            .zip(routes.decision_model(Some(&project.id)).map(|s| {
                s.for_task("skim")
                    .under_ontology(cc_extract::prompt_version(&ontology))
                    .calibrated(cc_extract::reader::lines())
            })) {
            Some((r, s1)) => {
                // A card stands on the model's digest too (S390): another build of the model
                // skims again.
                let digest = cc_models::DecisionModel::provenance(&s1)
                    .digest
                    .unwrap_or_default();
                // And on its precision (S397): the same digest served at another is another build.
                let digest = stood_on(&store, routes, &project.id)?.digest(&digest);
                // The documents with something still to read: only their passages are asked
                // again what is new once the graph has changed.
                let mut unread = std::collections::BTreeSet::new();
                for d in cc_ingest::folder_documents(&store)? {
                    if cc_extract::parts_owed(&store, &d.id, &ontology, passes)
                        .map_err(extract_error)?
                        != cc_extract::Owed::Nothing
                    {
                        unread.insert(d.id);
                    }
                }
                // Each request is of its source's revision, and is watched: a Stop reaches one
                // still waiting its turn on the host's queue, which then is never sent.
                let ask = async |state: &str,
                                 asks: &[cc_extract::reader::SkimAsk],
                                 revision: &str| {
                    let s1 = s1
                        .clone()
                        .at_revision(revision)
                        .about(cc_extract::reader::skim_subject(state));
                    match watched(crate::reader::ask(&s1, state, asks), stop, MAP_CALL_LIMIT).await
                    {
                        Watched::Done(said) => said,
                        Watched::Stopped | Watched::StillWriting => Err(stopped_entry()),
                    }
                };
                // The level being worked is said as it is entered (S369).
                enter(MapStep::Choosing, SKIMMING, None);
                let report = cc_extract::reader::skim(
                    &store,
                    &ontology,
                    cc_extract::reader::SkimBy {
                        model: &r.model,
                        digest: &digest,
                        host: &r.address,
                        retries: self.reading_caps().retries,
                        at_once: crate::reader::SKIM_AT_ONCE,
                        only: None,
                        novelty: true,
                    },
                    &unread,
                    &ask,
                    |done, total| {
                        if done % 8 == 0 || done == total {
                            tell(&|d: &mut Doing| d.counted = Some((done, total)));
                        }
                    },
                    stop,
                )
                .await
                .map_err(extract_error)?;
                // The skim's own last requests can be those that mark the model as not answering
                // (S385): none after them heard so, so it is looked up, and what was not skimmed is
                // put off rather than read by the chat model in the skim's place.
                let mut report = report;
                if !report.lost
                    && report.failed > 0
                    && cc_models::HostQueue::of(&r.client.host().base_url).is_away(&r.model)
                {
                    report.lost = true;
                }
                enter(MapStep::Choosing, MapStep::Choosing.words(), None);
                Gate::Skimmed {
                    report,
                    by: format!("{} at {}", r.model, r.address),
                }
            }
            // Set up and away is not the same as none set up: the skim pauses.
            None => match routes.decision_away() {
                Some(by) => Gate::Away { by: by.to_string() },
                None if routes.system_one_off() => Gate::SwitchedOff,
                None => Gate::NotSkimmed,
            },
        };
        // System One's suggestion of each new document's type over the project's types (S120): kept
        // beside the person's choice, and never a reason the map fails.
        crate::doc_types::suggest_in(&store, routes, &project.id, stop).await?;
        // The map is inverted (S406) wherever System One skims: things are found by code and the
        // decision model before any reading, and the chat model reads only the passages left over.
        // With System One first off, or no decision model set up, the chat model reads every part.
        let inverted = matches!(gate, Gate::Skimmed { .. } | Gate::Away { .. });
        // What the decision steps' requests are built from, and what their records are kept
        // under: the same, with the mark of the decision model's build where it is not the one
        // the folder's records stand on (S397). The mark is no part of a request.
        let asked_under = cc_extract::prompt_version(&ontology);
        let under = stood_on(&store, routes, &project.id)?.named(&asked_under);
        let mut passages = Vec::new();
        for doc in cc_ingest::folder_documents(&store)? {
            if cc_ingest::parsed(&store, &doc.id)?.is_some() {
                passages.extend(cc_ingest::chunks(&store, &doc.id)?);
            }
        }
        match inverted {
            // What was found in passages no longer there is forgotten, so one that comes back is
            // looked at again (S406).
            true => {
                cc_extract::found::forget_gone(&store, &passages).map_err(extract_error)?;
            }
            // Not inverted, the chat model reads every part as before: the parts code and System
            // One mapped in an earlier map among them (S406).
            false => {
                cc_extract::forget_mapped_by_code(&store).map_err(extract_error)?;
            }
        }
        // Things found by code and the decision model (S405): only where it answers.
        let finder = match &gate {
            Gate::Skimmed { report, .. } if !report.lost => routes.system_one().zip(
                routes
                    .decision_model(Some(&project.id))
                    .map(|s| s.for_task("found").under_ontology(asked_under.clone())),
            ),
            _ => None,
        };
        // A block of its own, on the heap: this routine's frame is large enough already.
        let finding = async {
            let found = match &finder {
                None => None,
                Some((r, s1)) => {
                    enter(MapStep::Choosing, FINDING_THINGS, None);
                    let decide = async |state: &str, asks: &[cc_extract::focus::FocusAsk]| {
                        if stop() {
                            return Err(stopped_entry());
                        }
                        match watched(
                            crate::reader::focus_ask(s1, state, asks),
                            stop,
                            MAP_CALL_LIMIT,
                        )
                        .await
                        {
                            Watched::Done(said) => said,
                            Watched::Stopped | Watched::StillWriting => Err(stopped_entry()),
                        }
                    };
                    let by = cc_extract::found::FoundBy {
                        model: &r.model,
                        under: &under,
                        cause_clauses: CAUSES_BY_PAIRS,
                    };
                    // What the reader's plan puts off this map is looked at no more than it is read
                    // (S409): no things are found in a passage every part holding it is put off,
                    // until a later map takes one up. Parts overlap, so a passage a part to be read
                    // holds is looked at. The plan is the reading's own below, from the same entries.
                    let (every, put_off) = {
                        use cc_extract::reader::queue;
                        let entries = queue::entries(&store, &ontology, passes, queue::MAP)
                            .map_err(extract_error)?;
                        let every: Vec<(String, usize, usize)> = entries
                            .iter()
                            .map(|e| (e.doc_id.clone(), e.start, e.end))
                            .collect();
                        let put_off: std::collections::BTreeSet<(String, usize, usize)> =
                            queue::plan(
                                entries,
                                &self.reading_caps(),
                                &queue::WEIGHTS,
                                reader == crate::ReaderMode::Defer,
                            )
                            .deferred
                            .into_iter()
                            .map(|d| (d.entry.doc_id, d.entry.start, d.entry.end))
                            .collect();
                        (every, put_off)
                    };
                    // A part holds a passage it overlaps, as the reading counts it: parts cut by
                    // characters may start inside a passage.
                    let holds = |c: &cc_ingest::Chunk, (d, s, e): &(String, usize, usize)| {
                        *d == c.doc_id && c.start < *e && *s < c.end
                    };
                    let looked: Vec<cc_ingest::Chunk> = passages
                        .iter()
                        .filter(|c| {
                            let mut parts = every.iter().filter(|p| holds(c, p)).peekable();
                            parts.peek().is_none() || parts.any(|p| !put_off.contains(p))
                        })
                        .cloned()
                        .collect();
                    // On the heap, as each step is below: their futures together outgrow a thread's stack.
                    let report = Box::pin(cc_extract::found::find(
                        &store, &ontology, by, &looked, decide, stop,
                    ))
                    .await
                    .map_err(extract_error)?;
                    // What led to what, as the documents state it (S426): System One alone, over the
                    // same passages, and before any is left over for the chat model.
                    let causes = match CAUSES_BY_PAIRS || report.ended.is_some() {
                        true => None,
                        false => {
                            enter(MapStep::Choosing, FINDING_CAUSES, None);
                            let s1 = s1.clone().for_task("causes");
                            let decide =
                                async |state: &str, asks: &[cc_extract::focus::FocusAsk]| {
                                    if stop() {
                                        return Err(stopped_entry());
                                    }
                                    match watched(
                                        crate::reader::focus_ask(&s1, state, asks),
                                        stop,
                                        MAP_CALL_LIMIT,
                                    )
                                    .await
                                    {
                                        Watched::Done(said) => said,
                                        Watched::Stopped | Watched::StillWriting => {
                                            Err(stopped_entry())
                                        }
                                    }
                                };
                            let by = cc_extract::causes::CausesBy {
                                model: &r.model,
                                under: &under,
                            };
                            Some(
                                Box::pin(cc_extract::causes::find(
                                    &store, &ontology, by, &looked, decide, stop,
                                ))
                                .await
                                .map_err(extract_error)?,
                            )
                        }
                    };
                    // Who, when and where, of the statements whose causes are read (S427).
                    let who = match causes.as_ref().is_some_and(|c| c.ended.is_none()) {
                        false => None,
                        true => {
                            enter(MapStep::Choosing, FINDING_WHO, None);
                            let s1 = s1.clone().for_task("who");
                            let decide =
                                async |state: &str, asks: &[cc_extract::focus::FocusAsk]| {
                                    if stop() {
                                        return Err(stopped_entry());
                                    }
                                    match watched(
                                        crate::reader::focus_ask(&s1, state, asks),
                                        stop,
                                        MAP_CALL_LIMIT,
                                    )
                                    .await
                                    {
                                        Watched::Done(said) => said,
                                        Watched::Stopped | Watched::StillWriting => {
                                            Err(stopped_entry())
                                        }
                                    }
                                };
                            let by = cc_extract::who::WhoBy {
                                model: &r.model,
                                under: &under,
                            };
                            Some(
                                Box::pin(cc_extract::who::find(
                                    &store, &ontology, by, &looked, decide, stop,
                                ))
                                .await
                                .map_err(extract_error)?,
                            )
                        }
                    };
                    enter(MapStep::Choosing, MapStep::Choosing.words(), None);
                    Some((report, causes, who))
                }
            };
            Ok::<_, AppError>(found)
        };
        let (found, causes, who) = match Box::pin(finding).await? {
            Some((found, causes, who)) => (Some(found), causes, who),
            None => (None, None, None),
        };
        // The passages left over for the chat model, by document and range: none where the
        // decision model did not answer, as nothing goes to the chat model in its place. And those
        // it has not yet looked at, which wait for it: every passage, where it does not answer.
        type ByDoc = BTreeMap<String, std::collections::BTreeSet<(usize, usize)>>;
        let (left_over, waiting): (Option<ByDoc>, ByDoc) = if inverted {
            let mut left = ByDoc::new();
            let mut waits = ByDoc::new();
            match &finder {
                Some((r, _)) => {
                    let version = cc_extract::found::found_version(&under, &r.model);
                    let read = causes_read(&under, &r.model);
                    let read = read.as_deref();
                    for c in
                        cc_extract::found::left_over(&store, &ontology, &passages, &version, read)
                            .map_err(extract_error)?
                    {
                        left.entry(c.doc_id).or_default().insert((c.start, c.end));
                    }
                    for c in cc_extract::found::waiting(&store, &passages, &version, read)
                        .map_err(extract_error)?
                    {
                        waits.entry(c.doc_id).or_default().insert((c.start, c.end));
                    }
                }
                None => {
                    for c in &passages {
                        waits
                            .entry(c.doc_id.clone())
                            .or_default()
                            .insert((c.start, c.end));
                    }
                }
            }
            (Some(left), waits)
        } else {
            (None, ByDoc::new())
        };
        // Inverted with no chat model (S410): what is left over waits for one, neither read nor
        // failed, so the rest of its document is still taken back where it changed; the backlog
        // counts it.
        let mut for_chat = 0;
        let (left_over, waiting) = match left_over {
            Some(left) if routes.extractors().is_empty() => {
                let mut waits = waiting;
                for (doc, ranges) in left {
                    for_chat += ranges.len();
                    waits.entry(doc).or_default().extend(ranges);
                }
                (Some(ByDoc::new()), waits)
            }
            other => (other, waiting),
        };
        let estimate = cc_extract::estimate_only(&store, &ontology, passes, left_over.as_ref())
            .map_err(extract_error)?;
        // Every host the extractor's work spreads across (ADR 0064), the first pick first.
        let extractors = routes.extractors();
        let addresses: Vec<&str> = extractors.iter().map(|r| r.address.as_str()).collect();
        (progress.lock().unwrap_or_else(|e| e.into_inner()))(ExtractStep::Estimated {
            estimate: &estimate,
            model: routed.map_or("", |r| r.model.as_str()),
            host: &addresses.join(" and "),
            minutes: expected_minutes(
                &estimate,
                &extractors
                    .iter()
                    .filter_map(|r| r.abilities.as_ref())
                    .collect::<Vec<_>>(),
            ),
        });
        struct OnHost {
            client: ModelClient,
            model: String,
            num_ctx: u32,
            slots: u32,
            /// As many calls at once as the host takes (S329): a document's parts are read side by
            /// side, so the calls are counted here, not the documents.
            gate: tokio::sync::Semaphore,
        }
        let hosts: Vec<OnHost> = extractors
            .iter()
            .map(|r| OnHost {
                client: r.client.clone().for_project(Some(project.id.clone())),
                model: r.model.clone(),
                num_ctx: r.num_ctx().min(EXTRACT_CTX),
                slots: r.abilities.as_ref().map_or(1, |a| a.parallel_slots.max(1)),
                gate: tokio::sync::Semaphore::new(
                    r.abilities.as_ref().map_or(1, |a| a.parallel_slots.max(1)) as usize,
                ),
            })
            .collect();
        // Each host that stops answering, or whose name is no longer found (S131), by its place in
        // `hosts`: its share stops there, and the others go on with theirs.
        let lost: Mutex<BTreeMap<usize, Entry>> = Mutex::new(BTreeMap::new());
        let is_lost = |i: usize| {
            lost.lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains_key(&i)
        };
        // One call on a host, its reply held to `schema` and to what `fits` adds to it.
        let call_fitting = async |i: usize,
                                  purpose: ChatPurpose,
                                  system: &str,
                                  user: &str,
                                  schema: &Value,
                                  fits: cc_models::Fits<'_>| {
            if stop() || is_lost(i) {
                return Err(stopped_entry());
            }
            let h = &hosts[i];
            let req = ChatRequest {
                purpose,
                model: h.model.clone(),
                system: Some(system.to_string()),
                messages: vec![ChatMessage::user(user)],
                format: None,
                think: false,
                num_ctx: h.num_ctx,
                max_reply: None,
            };
            // A call is watched while it runs (S280): Stop ends it at once, and one that runs past
            // its time is ended, so no step of a map can hold the map, or what waits behind it, for
            // as long as a host keeps a call open.
            // The call waits here for one of its host's slots; its time is counted from when it has one.
            let _slot = h.gate.acquire().await;
            // Stopped, or its host lost, while it waited: it is never sent. A host goes on writing a
            // reply nobody is left to read, so a call that waited must not start after Stop.
            if stop() || is_lost(i) {
                return Err(stopped_entry());
            }
            let call = h.client.chat_json_fitting(&req, schema, fits);
            let began = std::time::Instant::now();
            let answer = match watched(call, &stop, MAP_CALL_LIMIT).await {
                Watched::Done(done) => done,
                Watched::Stopped => return Err(stopped_entry()),
                Watched::StillWriting => Err(cc_models::ModelsError::StillWriting {
                    host: h.client.host().base_url.clone(),
                    mins: MAP_CALL_LIMIT.as_secs() / 60,
                }),
            };
            let answer = answer.map_err(|e| {
                let entry = e.entry();
                if entry.problem == HOST_UNREACHABLE || entry.problem == HOST_NOT_FOUND {
                    lost.lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .entry(i)
                        .or_insert_with(|| entry.clone());
                }
                entry
            })?;
            let chars =
                system.chars().count() + user.chars().count() + answer.reply.text.chars().count();
            count(&answer.reply.usage, chars)?;
            let usage = &answer.reply.usage;
            (progress.lock().unwrap_or_else(|e| e.into_inner()))(ExtractStep::Call {
                host: &address_of(&h.client.host().base_url),
                tokens_in: usage.tokens_in,
                tokens_out: usage.tokens_out,
                first_ms: usage.first_ms.filter(|_| !usage.cached),
                // By this computer's clock, the wait for a free slot on the host left out.
                total_ms: if usage.cached {
                    0
                } else {
                    u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX)
                },
                cached: usage.cached,
            });
            Ok(answer.reply.text)
        };
        let call_on =
            async |i: usize, purpose: ChatPurpose, system: &str, user: &str, schema: &Value| {
                call_fitting(i, purpose, system, user, schema, &|_| Vec::new()).await
            };
        let run = format!("map-{}", now_secs());
        // The Wiki's plan, told as it grows (S300): a document's two pages join it as soon as the
        // document is read, and are written then; the rest join it at the Wiki's step.
        let telling = crate::wiki_told::Telling::of(Vec::new());
        // What extraction took from a document, as its extraction page says it.
        let extraction_row =
            |doc: &cc_ingest::Document, r: &ExtractReport| -> Result<Option<ExtractionRow>> {
                // A document read this time, or one whose reading changed, has its page written.
                if !(r.parts_done > 0 || r.reading_changed) {
                    return Ok(None);
                }
                Ok(Some(ExtractionRow {
                    doc_id: doc.id.clone(),
                    path: doc.path.clone(),
                    nodes_written: usize::try_from(r.nodes_added).unwrap_or(0),
                    links_written: usize::try_from(r.edges_added).unwrap_or(0),
                    dropped: r
                        .drops
                        .iter()
                        .map(|(k, v)| (cc_extract::drop_words(k).to_string(), *v))
                        .collect(),
                }))
            };
        // A document's source page and its extraction page, as soon as it is read: planned, told and
        // written. Each is written again at the Wiki's step with what the map has by then (its
        // summary among it), so the finished Wiki is what writing them there alone gave. Writing
        // early never fails a map: a page not written now is written and told at the Wiki's step.
        let write_as_read = |doc: &cc_ingest::Document, row: Option<&ExtractionRow>| {
            if !pages_as_read() {
                return;
            }
            let Ok(mut source) = cc_codex::gather_source(&store, doc.clone()) else {
                return;
            };
            if let Ok(kept) = cc_extract::summaries(&store) {
                source.summary = source_summary(&kept, &doc.id);
            }
            let mut pages = vec![source.page()];
            pages.extend(row.map(|r| r.page()));
            if telling.grow(
                pages
                    .iter()
                    .map(|(path, title)| PagePlanned::of(path, title, false)),
            ) {
                (progress.lock().unwrap_or_else(|e| e.into_inner()))(ExtractStep::WikiPlan(
                    &telling.plan(),
                    true,
                ));
            }
            let told = |path: &str, state: PageState| {
                if let Some(told) = telling.page(path, state) {
                    (progress.lock().unwrap_or_else(|e| e.into_inner()))(ExtractStep::WikiPage(
                        &told,
                    ));
                }
            };
            let Ok(codex) = Codex::new(&store).map(|c| c.at(crate::utc_now_iso())) else {
                return;
            };
            let (path, _) = &pages[0];
            told(path, PageState::Writing);
            if codex.write_source(&run, &source).is_err() {
                return;
            }
            told(path, PageState::Written);
            if let (Some(row), Some((path, _))) = (row, pages.get(1)) {
                told(path, PageState::Writing);
                if codex.write_extraction_page(&run, row).is_ok() {
                    told(path, PageState::Written);
                }
            }
        };
        // What a document left out of the evidence, such as the Working Document, held up leaves the graph
        // before anything is read (S174).
        let mut report = ExtractReport {
            left_out: cc_extract::retract_left_out(&store).map_err(extract_error)?,
            ..ExtractReport::default()
        };
        let mut rows = Vec::new();
        // One worker for each slot of each host, every worker taking the next document from one
        // queue: a host takes as many documents at once as it was measured to take, one until
        // measured, so Ollama keeps one at a time. A stop, or the worker's host lost, starts no new
        // document; what finished is kept.
        let mut pending = std::collections::VecDeque::new();
        // The folders' documents: a page read from the web is cited, never extracted or summarised
        // by the map (S080).
        for doc in cc_ingest::folder_documents(&store)? {
            if cc_ingest::parsed(&store, &doc.id)?.is_some() {
                pending.push_back(doc);
            }
        }
        // A document that left the folders waits for nothing (S047).
        cc_extract::release_all_but(
            &store,
            &pending.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
        )
        .map_err(extract_error)?;
        // Every document is taken in turn, one that needs nothing read among them.
        let to_read = pending.len();
        let read = std::cell::Cell::new(0usize);
        enter(
            MapStep::Reading,
            MapStep::Reading.words(),
            Some((0, to_read)),
        );
        // The order of the reading (S363): with the skim's cards, the reader's queue plans it, the
        // parts by priority and what a cap or a low score leaves for later; with none, every
        // document in the folders' order, as before, and the caps still hold (S390).
        let caps = self.reading_caps();
        let put_off_low = reader == crate::ReaderMode::Defer;
        // The decision model is set up and does not answer (S372): what it has not skimmed is put
        // off, and nothing goes to the chat model in the skim's place.
        let decision_away = match &gate {
            Gate::Away { .. } => true,
            Gate::Skimmed { report, .. } => report.lost,
            _ => false,
        };
        let planned = match &gate {
            _ if decision_away => {
                use cc_extract::reader::queue;
                let entries =
                    queue::entries(&store, &ontology, passes, queue::MAP).map_err(extract_error)?;
                Some(queue::plan_unanswered(
                    entries,
                    &caps,
                    &queue::WEIGHTS,
                    put_off_low,
                ))
            }
            // A skim that kept no card gives no order: the folder is read in its own, and only
            // the caps put anything off.
            _ => {
                use cc_extract::reader::queue;
                let entries =
                    queue::entries(&store, &ontology, passes, queue::MAP).map_err(extract_error)?;
                Some(queue::plan(entries, &caps, &queue::WEIGHTS, put_off_low))
            }
        };
        let in_turn: Vec<String> = pending.iter().map(|d| d.id.clone()).collect();
        let documents: BTreeMap<String, cc_ingest::Document> =
            pending.into_iter().map(|d| (d.id.clone(), d)).collect();
        let queue = Mutex::new(cc_extract::reader::queue::Walk::new(
            planned,
            put_off_low,
            &in_turn,
            &caps,
        ));
        let reading_began = std::time::Instant::now();
        let finished = Mutex::new(Vec::new());
        // The documents the month's budget holds back from a map started on its own, by id with their
        // paths, and those this map took up to read: what it starts it finishes, summary and all.
        let held: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
        let taken: Mutex<std::collections::BTreeSet<String>> = Mutex::new(Default::default());
        let budget_failed: Mutex<Option<cc_extract::ExtractError>> = Mutex::new(None);
        let is_held = |id: &str| {
            held.lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains_key(id)
        };
        // What becomes of a document at its turn. Only a map started on its own, with something left
        // to ask a model about (`owed`), once the month's budget is reached, does not take it up. It
        // then waits for what no map has tried, or a stop kept from its call: that is what the budget
        // alone holds back, and a map the person starts ends the wait. With only what a map tried
        // and could not do, it is left as it is, asked nothing and not called waiting.
        let stop_words = stopped_entry().message;
        let turn =
            |doc: &cc_ingest::Document,
             owed: &dyn Fn() -> std::result::Result<cc_extract::Owed, cc_extract::ExtractError>|
             -> Turn {
                let decide = || -> std::result::Result<Turn, cc_extract::ExtractError> {
                    let owed = if own {
                        owed()?
                    } else {
                        cc_extract::Owed::Nothing
                    };
                    if owed != cc_extract::Owed::Nothing {
                        if cc_extract::budget_reached(&store, &month)? {
                            if kept_by_the_budget(&owed, &stop_words) {
                                cc_extract::hold(&store, &doc.id, &month)?;
                                return Ok(Turn::Wait);
                            }
                            cc_extract::release(&store, &doc.id)?;
                            return Ok(Turn::Leave);
                        }
                        taken
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(doc.id.clone());
                    }
                    cc_extract::release(&store, &doc.id)?;
                    Ok(Turn::Take)
                };
                match decide() {
                    Ok(Turn::Wait) => {
                        held.lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(doc.id.clone(), doc.path.clone());
                        Turn::Wait
                    }
                    Ok(turn) => turn,
                    Err(e) => {
                        budget_failed
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .get_or_insert(e);
                        Turn::Leave
                    }
                }
            };
        let budget_broke = || {
            budget_failed
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_some()
        };
        let worker = async |i: usize| {
            let call = async |system: &str, user: &str, schema: &Value| {
                // Inverted with no chat model: what is left over waits for one (S406).
                if hosts.is_empty() {
                    return Err(no_chat_for_left_over());
                }
                call_on(i, ChatPurpose::ExtractPart, system, user, schema).await
            };
            loop {
                if stop() || is_lost(i) {
                    break;
                }
                let Some(turn_now) = queue
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .next(reading_began.elapsed())
                else {
                    break;
                };
                let Some(doc) = documents.get(&turn_now.doc_id).cloned() else {
                    continue;
                };
                if turn(&doc, &|| {
                    cc_extract::parts_owed(&store, &doc.id, &ontology, passes)
                }) != Turn::Take
                {
                    if budget_broke() {
                        break;
                    }
                    read.set(read.get() + 1);
                    tell(&|d: &mut Doing| d.counted = Some((read.get(), to_read)));
                    continue;
                }
                tell(&|d: &mut Doing| d.reading.push(doc.path.clone()));
                // Inverted (S406): only the parts holding a passage left over are read.
                let mut plan = turn_now.parts.clone();
                if let Some(left) = &left_over {
                    plan.left_over = Some(left.get(&doc.id).cloned().unwrap_or_default());
                    plan.waiting = waiting.get(&doc.id).cloned().unwrap_or_default();
                    plan.causes_apart = !CAUSES_BY_PAIRS;
                }
                let r = cc_extract::extract_document_planned(
                    &store,
                    &doc.id,
                    &ontology,
                    passes,
                    &plan,
                    &call,
                    |p| {
                        (progress.lock().unwrap_or_else(|e| e.into_inner()))(ExtractStep::Part {
                            path: &doc.path,
                            done: p.done,
                            total: p.total,
                        });
                        // What the part stored is in the counts.
                        tell(&|_: &mut Doing| {});
                    },
                )
                .await;
                read.set(read.get() + 1);
                tell(&|d: &mut Doing| {
                    if let Some(at) = d.reading.iter().position(|p| p == &doc.path) {
                        d.reading.remove(at);
                    }
                    d.counted = Some((read.get(), to_read));
                });
                let failed = r.is_err();
                // Read as the queue planned it: its parts are counted as taken only now, and a part
                // whose reading failed is not.
                if let Ok(done) = &r {
                    let not_read: Vec<(usize, usize)> =
                        done.failures.iter().map(|f| (f.start, f.end)).collect();
                    queue
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .read(&turn_now, &not_read);
                }
                let row = match &r {
                    Ok(r) => extraction_row(&doc, r),
                    Err(_) => Ok(None),
                };
                if let (Ok(_), Ok(row)) = (&r, &row) {
                    write_as_read(&doc, row.as_ref());
                }
                finished
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push((doc, r, row));
                if failed {
                    break;
                }
            }
        };
        // Inverted with no chat model, one worker still walks the documents: what code and the
        // decision model mapped is recorded, and what earlier readings of a changed text wrote is
        // taken back (S406).
        let slots: Vec<usize> = if hosts.is_empty() && left_over.is_some() {
            vec![0]
        } else {
            hosts
                .iter()
                .enumerate()
                .flat_map(|(i, h)| (0..h.slots).map(move |_| i))
                .collect()
        };
        let workers: Vec<_> = slots.into_iter().map(|i| worker(i)).collect();
        futures_util::future::join_all(workers).await;
        if let Some(e) = budget_failed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            return Err(extract_error(e));
        }
        // Then each document's summary (S125), side by side the same way, once extraction is done, and
        // only when nothing stopped it: a document whose text is as it was makes no call.
        let summaries_done = Mutex::new(Vec::new());
        let walked = queue.into_inner().unwrap_or_else(|p| p.into_inner());
        let left_by_extraction = walked.left() > 0;
        // What the reading left for later is kept, with why, for the next to take up (S363).
        // A reading with no plan leaves nothing new, and what it read is put off no longer.
        // With no skim to order it and nothing put off, the reading was the folder's as before,
        // and says nothing of its own.
        let (reading, left) = match walked.finish() {
            Some((report, left)) => (Some(report).filter(|r| r.by_skim || r.put_off() > 0), left),
            None => (None, Vec::new()),
        };
        cc_extract::reader::queue::keep_deferred(
            &store,
            &ontology,
            passes,
            cc_extract::reader::queue::MAP,
            &left,
        )
        .map_err(extract_error)?;
        // Whether the links step is running beside the summaries, which then says so as they end.
        let linking = std::cell::Cell::new(false);
        type Summed = (Vec<String>, bool, Option<cc_extract::FolderReport>);
        let summarising = async || -> Result<Summed> {
            if !stop() && !left_by_extraction {
                let mut again = std::collections::VecDeque::new();
                for doc in cc_ingest::folder_documents(&store)? {
                    if cc_ingest::parsed(&store, &doc.id)?.is_some() {
                        again.push_back(doc);
                    }
                }
                let to_summarise = again.len();
                let summarised_so_far = std::cell::Cell::new(0usize);
                enter(
                    MapStep::Summarising,
                    "summarising the documents",
                    Some((0, to_summarise)),
                );
                let one_more = || {
                    summarised_so_far.set(summarised_so_far.get() + 1);
                    tell(&|d: &mut Doing| {
                        d.counted = Some((summarised_so_far.get(), to_summarise));
                    });
                };
                let summary_queue = Mutex::new(again);
                let summariser = async |i: usize| {
                    let call = async |system: &str, user: &str, schema: &Value| {
                        call_on(i, ChatPurpose::SummariseDocument, system, user, schema).await
                    };
                    loop {
                        if stop() || is_lost(i) {
                            break;
                        }
                        let Some(doc) = summary_queue
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .pop_front()
                        else {
                            break;
                        };
                        // One the budget held back is not summarised either; one read before whose summary
                        // no map has tried waits too once the budget is reached, and one whose summary
                        // failed before is left as it is (S047).
                        let read_now = taken
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .contains(&doc.id);
                        if is_held(&doc.id)
                            || (own
                                && !read_now
                                && turn(&doc, &|| Ok(cc_extract::summary_owed(&store, &doc.id)?))
                                    != Turn::Take)
                        {
                            if budget_broke() {
                                break;
                            }
                            one_more();
                            continue;
                        }
                        let s = cc_extract::summarise_document(&store, &doc.id, &call).await;
                        one_more();
                        summaries_done
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .push((doc, s));
                    }
                };
                let workers: Vec<_> = hosts
                    .iter()
                    .enumerate()
                    .flat_map(|(i, h)| (0..h.slots).map(move |_| i))
                    .map(|i| summariser(i))
                    .collect();
                futures_util::future::join_all(workers).await;
            }
            if let Some(e) = budget_failed
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
            {
                return Err(extract_error(e));
            }
            let mut waiting: Vec<String> = held
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .values()
                .cloned()
                .collect();
            waiting.sort();
            // Then each folder's summary from what is in it, bottom up (S128), once every document's is:
            // not while the budget holds any back, nor once a map started on its own has reached it,
            // whether or not a document waits (S047). What they are kept as stays until a map with room
            // in the budget, or one the person starts, writes them again.
            let held_back = !waiting.is_empty() || past_budget()?;
            let folders =
                if !stop() && !left_by_extraction && !hosts.is_empty() && !is_lost(0) && !held_back
                {
                    enter(MapStep::Summarising, "summarising the folders", None);
                    let call = async |system: &str, user: &str, schema: &Value| {
                        call_on(0, ChatPurpose::SummariseFolders, system, user, schema).await
                    };
                    Some(
                        cc_extract::summarise_folders(&store, &call)
                            .await
                            .map_err(extract_error)?,
                    )
                } else {
                    None
                };
            if linking.get() {
                enter(MapStep::Joining, CLASSIFYING_LINKS, None);
            }
            Ok((waiting, held_back, folders))
        };
        // In a map started on its own the budget may hold documents back here, and what follows
        // rests on whether it did. In one the person starts it never does, so the summaries, which
        // are the chat model's and rest on the documents alone, are written beside the links step
        // below, which is the decision model's.
        let mut summed = match own {
            true => Some(Box::pin(summarising()).await?),
            false => None,
        };
        let held_back = summed.as_ref().is_some_and(|s| s.1);
        for (_, r, row) in finished.into_inner().unwrap_or_else(|p| p.into_inner()) {
            let r = r.map_err(extract_error)?;
            rows.extend(row?);
            absorb(&mut report, r);
        }
        // Stopped when documents were left: by the person, or because every host was lost.
        let mut stopped = stop() || left_by_extraction;
        // Finished in any order; the Wiki's extraction pages are written in the documents' order.
        rows.sort_by(|a, b| a.path.cmp(&b.path));
        // A part a stop kept from its model call is not a failure: it is tried next time.
        let before = report.failures.len();
        report.failures.retain(|f| f.why != stop_words);
        stopped |= report.failures.len() < before;
        // What documents no longer in the folder held up leaves the answer path (S137).
        if !stopped {
            report
                .retracted
                .absorb(cc_extract::retract_missing(&store).map_err(extract_error)?);
        }
        // The folder's own categories (S365): the passages the skim found to describe a relationship
        // no link type names go to the chat model in one bounded request, and code admits or refuses
        // what it proposes. Not after a stop or past the budget, nor in a map started on its own,
        // which reads what is new and asks nothing else; nor with System One first switched off
        // (S369), when the map works as it did before it and the categories there are stand.
        let categories = if stopped
            || own
            || held_back
            || routes.system_one_off()
            || hosts.is_empty()
            || past_budget()?
        {
            None
        } else {
            // Said where a decision model skims: its cards are what the step asks about.
            if routes.system_one().is_some() {
                enter(MapStep::Joining, NAMING_CATEGORIES, None);
            }
            let ask = async |ask: &cc_extract::categories::CategoryAsk| {
                let said = call_fitting(
                    0,
                    ChatPurpose::ProposeCategories,
                    &ask.system,
                    &ask.user,
                    &ask.schema,
                    &|_| Vec::new(),
                )
                .await?;
                serde_json::from_str::<Value>(&said).map_err(|_| {
                    Entry::new(
                        "app/category-reply",
                        "The chat model's reply about the folder's categories was not JSON.",
                        "Update the map: the passages are put to it again.",
                    )
                })
            };
            let grown = cc_extract::categories::grow(&store, &ontology, &hosts[0].model, ask)
                .await
                .map_err(extract_error)?;
            // A request a Stop ended is no failure to tell: its passages wait for the next map.
            (!(stop() && grown.failure.is_some())).then_some(grown)
        };
        // Links by decision (S366): the things each passage names are paired by rule, the decision
        // model says what the passage states of each pair, and code decides what becomes a link. Not
        // after a stop or past the budget; a map started on its own runs it too, bounded as ever
        // (S410), as it runs the finding of things. With the decision model away it waits, and
        // nothing of it goes to the chat model.
        let focusing = async || -> Result<Option<cc_extract::focus::FocusReport>> {
            Ok(if stopped || held_back || decision_away || past_budget()? {
                None
            } else {
                let asked_under = cc_extract::prompt_version(&ontology);
                // The pairs' records name no model, so another model marks them too (S397).
                let under = stood_on(&store, routes, &project.id)?.unnamed(&asked_under);
                match routes.system_one().zip(
                    routes
                        .decision_model(Some(&project.id))
                        .map(|s| s.for_task("focus").under_ontology(asked_under.clone())),
                ) {
                    None => None,
                    Some((r, s1)) => {
                        enter(MapStep::Joining, CLASSIFYING_LINKS, None);
                        linking.set(true);
                        let decide = async |state: &str, asks: &[cc_extract::focus::FocusAsk]| {
                            if stop() {
                                return Err(stopped_entry());
                            }
                            match watched(
                                crate::reader::focus_ask(&s1, state, asks),
                                stop,
                                MAP_CALL_LIMIT,
                            )
                            .await
                            {
                                Watched::Done(said) => said,
                                Watched::Stopped | Watched::StillWriting => Err(stopped_entry()),
                            }
                        };
                        let locator = routes.locate_model(Some(&project.id));
                        // A Stop reaches a Locate request too (S443): one still waiting its turn
                        // on its host's queue is then never sent.
                        let locate = locator.as_ref().map(|m| {
                            async move |state: &str, what: &str| {
                                locate_watched(m, state, what, stop).await
                            }
                        });
                        let focus = cc_extract::focus::focus(
                            &store,
                            &ontology,
                            cc_extract::focus::FocusBy {
                                model: &r.model,
                                under: &under,
                                causes: CAUSES_BY_PAIRS,
                                // The deep map looks at the folder's passages.
                                only: None,
                            },
                            decide,
                            locate,
                            stop,
                        )
                        .await;
                        linking.set(false);
                        Some(focus.map_err(extract_error)?)
                    }
                }
            })
        };
        let focus = match summed {
            Some(_) => Box::pin(focusing()).await?,
            None => {
                let (focus, summaries) =
                    futures_util::future::join(Box::pin(focusing()), Box::pin(summarising())).await;
                summed = Some(summaries?);
                // Stopped while both ran: what the summaries left is not told from what it left.
                stopped |= stop();
                focus?
            }
        };
        let (waiting, _, folders) = summed.unwrap_or_default();
        let mut summarised = SummaryReport::default();
        for (doc, summary) in summaries_done
            .into_inner()
            .unwrap_or_else(|p| p.into_inner())
        {
            match summary.map_err(|e| AppError::Work(e.entry()))? {
                cc_extract::Summarised::Written(s) => {
                    summarised.written += 1;
                    summarised.dropped += s.dropped;
                }
                cc_extract::Summarised::Unchanged => summarised.unchanged += 1,
                // A summary a stop or a lost host kept from its call is tried next time, not failed.
                cc_extract::Summarised::Failed(s) if s.problem.as_deref() == Some(&stop_words) => {}
                cc_extract::Summarised::Failed(s) => summarised
                    .failed
                    .push((doc.path.clone(), s.problem.unwrap_or_default())),
            }
        }
        summarised.failed.sort();
        // The first host lost while documents were read; the hosts are still asked for the chapters'
        // digests below, so what is known of them stays where each call reads it.
        let lost_reading = lost
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .next()
            .cloned();
        // Where the step did not run, what it kept for passages that are gone still goes: that is
        // code's, and waits for no decision model.
        if focus.is_none() {
            cc_extract::focus::tidy(&store).map_err(extract_error)?;
        }
        let joining = if let Some(lost) = lost_reading.as_ref().filter(|_| stopped) {
            Joining::Skipped(if lost.problem == HOST_NOT_FOUND {
                "the model host could not be found first".into()
            } else {
                "the model host stopped answering first".into()
            })
        } else if stopped {
            Joining::Skipped("the extraction was stopped first".into())
        } else if decision_away {
            // Its pairs are System One's to judge first: none is handed to the chat model instead.
            Joining::Skipped("the decision model was not answering".into())
        } else if held_back || past_budget()? {
            // The folders' summaries may have carried it past the budget since.
            Joining::Skipped("the month's extraction budget was reached first".into())
        } else if own {
            // A map started on its own reads what is new or changed and nothing else: the pairs of
            // events wait, however many, for a map the person starts.
            Joining::Skipped(JOINED_BY_THE_PERSONS_MAP.into())
        } else {
            enter(MapStep::Joining, MapStep::Joining.words(), None);
            self.join_events(&store, &project.id, routes, &count, stop)
                .await?
        };
        // What a denial kept stands against is held across the names the joining just made one
        // (S382): code alone, whatever the joining did.
        cc_extract::focus::hold_denied(&store).map_err(extract_error)?;
        // A cause the person said yes to stands wherever its words now are (S428).
        cc_extract::focus::stand_answers(&store).map_err(extract_error)?;
        // What the map now holds replaces what the project gave the person-wide graph (S048); System
        // One is asked about the same things across projects unless the map ended early.
        let person_wide = self
            .feed_after_map(
                project,
                &store,
                routes,
                match &joining {
                    Joining::Skipped(why) if stopped || own || decision_away => Some(why.as_str()),
                    _ => None,
                },
                stop,
            )
            .await;
        enter(MapStep::Wiki, MapStep::Wiki.words(), None);
        let codex = Codex::new(&store)
            .map_err(codex_error)?
            .at(crate::utc_now_iso());
        // Each source page with its document's summary.
        let mut sources = cc_codex::gather_sources(&store).map_err(codex_error)?;
        let kept = cc_extract::summaries(&store).map_err(|e| AppError::Work(e.entry()))?;
        for row in &mut sources {
            row.summary = source_summary(&kept, &row.document.id);
        }
        // The project's stable parts (S052): what the map now holds is brought into its chapters,
        // and each chapter whose text changed is owed its digest again. Not after a stop, which left
        // documents unread, nor while the project is read otherwise than it is set: a place once
        // given is kept for good, and that reading is put back.
        let chapters_due = if stopped || read_otherwise {
            None
        } else {
            Some(crate::chapters::chapters_due(&store, &codex)?)
        };
        // The living wiki (S053): what the project knows, laid out from the map as it now is, each
        // page's overview owed a call only when the page's facts changed. Not after a stop nor a
        // reading that is put back, as with the chapters.
        let wiki_due = if stopped || read_otherwise {
            None
        } else {
            // Laid out as it will stand once this map's extraction pages are written, below.
            let extracted_now: Vec<&str> = rows.iter().map(|r| r.path.as_str()).collect();
            Some(crate::wiki::wiki_due(&store, &codex, &extracted_now)?)
        };
        // The plan (S298): every page this map will write, in the order it writes them, told before
        // the first model call for any of them. A document's two pages, then each digest owed, then
        // the wiki's pages, the front page last, then the index. From here the graph no longer
        // changes, so a page written now is current for as long as the map runs. The pages of the
        // documents read lead it, as they were planned and written while they were read (S300).
        let extraction_of = |doc_id: &str| rows.iter().find(|r| r.doc_id == doc_id);
        let mut planned = Vec::new();
        for row in &sources {
            let (path, title) = row.page();
            planned.push(PagePlanned::of(path, title, false));
            if let Some((path, title)) = extraction_of(&row.document.id).map(|r| r.page()) {
                planned.push(PagePlanned::of(path, title, false));
            }
        }
        // What was extracted from a document the folder no longer lists still has its page written.
        let unlisted: Vec<&cc_codex::ExtractionRow> = rows
            .iter()
            .filter(|r| !sources.iter().any(|s| s.document.id == r.doc_id))
            .collect();
        for row in &unlisted {
            let (path, title) = row.page();
            planned.push(PagePlanned::of(path, title, false));
        }
        for chapter in chapters_due.iter().flat_map(|c| &c.due) {
            planned.push(PagePlanned::of(
                cc_codex::digest_path(chapter.summary.n),
                cc_codex::digest_title(&chapter.summary),
                true,
            ));
        }
        for (page, waits) in wiki_due.iter().flat_map(|w| w.order()) {
            planned.push(PagePlanned::of(&page.path, &page.title, waits));
        }
        planned.push(PagePlanned::of(
            cc_codex::INDEX_PATH,
            cc_codex::INDEX_TITLE,
            false,
        ));
        telling.grow(planned);
        let pages = telling.plan().len();
        let through = telling.done();
        tell(&|d: &mut Doing| d.counted = Some((through, pages)));
        (progress.lock().unwrap_or_else(|e| e.into_inner()))(ExtractStep::WikiPlan(
            &telling.plan(),
            false,
        ));
        // Each page as the map gets to it, and how many of the plan it is through with.
        let page_told = |path: &str, state: PageState| {
            // A page whose file is the person's was held back, not written (S336): the map says so,
            // never that it wrote it.
            let state = match state {
                PageState::Written if codex.is_the_persons(path).unwrap_or(false) => {
                    PageState::NotWritten(format!(
                        "{path} is yours, so the map's page was not written over it."
                    ))
                }
                state => state,
            };
            let Some(told) = telling.page(path, state) else {
                return;
            };
            (progress.lock().unwrap_or_else(|e| e.into_inner()))(ExtractStep::WikiPage(&told));
            if told.state != PageState::Writing {
                tell(&|d: &mut Doing| d.counted = Some((told.done, told.total)));
            }
        };
        // A document's source page, then what extraction took from it, one document at a time. A
        // page written as its document was read is written again, untold, with what the map has
        // now: its document's summary, and the links later documents read with it (S300).
        let page_told_once = |path: &str, state: PageState| {
            if !telling.was_written(path) {
                page_told(path, state);
            }
        };
        let mut source_paths = Vec::new();
        let mut extraction_pages = 0;
        for row in &sources {
            let (path, _) = row.page();
            page_told_once(&path, PageState::Writing);
            source_paths.push(codex.write_source(&run, row).map_err(codex_error)?);
            page_told_once(&path, PageState::Written);
            if let Some(row) = extraction_of(&row.document.id) {
                let (path, _) = row.page();
                page_told_once(&path, PageState::Writing);
                codex
                    .write_extraction_page(&run, row)
                    .map_err(codex_error)?;
                page_told_once(&path, PageState::Written);
                extraction_pages += 1;
            }
        }
        for row in unlisted {
            let (path, _) = row.page();
            page_told_once(&path, PageState::Writing);
            codex
                .write_extraction_page(&run, row)
                .map_err(codex_error)?;
            page_told_once(&path, PageState::Written);
            extraction_pages += 1;
        }
        // The source pages of documents no longer listed go.
        codex.clear_sources(&source_paths).map_err(codex_error)?;
        let source_pages = source_paths.len();
        // Why a digest or an overview is not asked for: it waits, as a folder's summary does, while
        // the month's budget holds a document back or once it is reached.
        let stopped_writing = std::cell::Cell::new(false);
        let may_ask = || -> Result<Option<String>> {
            Ok(if stop() {
                stopped_writing.set(true);
                Some("the map was stopped first.".into())
            } else if hosts.is_empty() {
                Some("no chat model is set up to write it.".into())
            } else if is_lost(0) {
                Some("the model host stopped answering first.".into())
            } else if held_back || past_budget()? {
                Some(
                    "the month's budget for maps the app starts on its own was reached first."
                        .into(),
                )
            } else {
                None
            })
        };
        // The chat model that writes the Wiki's prose: none set up, and each page says it waits.
        let writer = hosts.first().map(|h| h.model.clone()).unwrap_or_default();
        // Each digest owed, as its call gives it, before the index lists the chapters.
        let chapters = match chapters_due {
            None => None,
            Some(due) => {
                let call =
                    async |system: &str, user: &str, schema: &Value, fits: cc_models::Fits<'_>| {
                        call_fitting(0, ChatPurpose::WikiDigest, system, user, schema, fits).await
                    };
                Some(
                    crate::chapters::write_digests(
                        &codex, &run, &writer, due, call, &may_ask, &page_told,
                    )
                    .await?,
                )
            }
        };
        // Each page of the wiki as its material is ready: one whose overview is owed as soon as that
        // overview is kept, the front page last. An overview that waits leaves its page saying so.
        let wiki = match &wiki_due {
            None => None,
            Some(due) => {
                let call =
                    async |system: &str, user: &str, schema: &Value, fits: cc_models::Fits<'_>| {
                        call_fitting(0, ChatPurpose::WikiOverview, system, user, schema, fits).await
                    };
                Some(
                    crate::wiki::write_wiki_pages(
                        &codex, &run, &writer, due, call, &may_ask, &page_told,
                    )
                    .await?,
                )
            }
        };
        // The index's latest map is the last that read or failed something: a map that changed
        // nothing leaves it, so the index, and every prompt that reads it, stays the same (S394).
        let latest = format!("{LATEST_MAP}.{}", project.id);
        let this = (
            run.clone(),
            format!(
                "{} parts extracted, {} failed",
                report.parts_done,
                report.failures.len()
            ),
        );
        let kept = self.person().setting(&latest).ok().flatten().and_then(|s| {
            s.split_once('\n')
                .map(|(i, o)| (i.to_string(), o.to_string()))
        });
        let (id, outcome) = match (report.parts_done, report.failures.is_empty(), kept) {
            (0, true, Some(kept)) => kept,
            _ => {
                let _ = self
                    .person()
                    .set_setting(&latest, &format!("{}\n{}", this.0, this.1));
                this
            }
        };
        let facts = cc_codex::CaseFacts {
            latest_runs: vec![RunLine {
                kind: "map".into(),
                id,
                outcome,
            }],
            // The whole project's summary, from its folders' (S128).
            summary: cc_extract::folder_summaries(&store)
                .map_err(|e| AppError::Work(e.entry()))?
                .into_iter()
                .find(|f| f.folder.is_empty())
                .map(|f| f.sentences.into_iter().map(|x| x.text).collect())
                .unwrap_or_default(),
            ..cc_codex::gather_case_facts(&store).map_err(codex_error)?
        };
        page_told(cc_codex::INDEX_PATH, PageState::Writing);
        codex.write_index(&facts, &run).map_err(codex_error)?;
        page_told(cc_codex::INDEX_PATH, PageState::Written);
        // The pages as they now are, mirrored into the person's folder, once, when every page is
        // written and never part way (S298); never failing the map (S058).
        self.mirror_after(project, &store);
        // How far the passages have come, once the map is done with them (S410).
        let backlog = match inverted {
            false => None,
            true => {
                let version = finder
                    .as_ref()
                    .map(|(r, _)| cc_extract::found::found_version(&under, &r.model));
                let read = finder
                    .as_ref()
                    .and_then(|(r, _)| causes_read(&under, &r.model));
                let put_off: Vec<(String, usize, usize)> =
                    cc_extract::reader::queue::deferred(&store, cc_extract::reader::queue::MAP)
                        .map_err(extract_error)?
                        .into_iter()
                        .map(|k| (k.doc_id, k.start, k.end))
                        .collect();
                Some(cc_extract::found::Backlog {
                    for_chat,
                    ..cc_extract::found::backlog(
                        &store,
                        &passages,
                        (version.as_deref(), read.as_deref()),
                        &put_off,
                    )
                    .map_err(extract_error)?
                })
            }
        };
        Ok(Extraction::Ran(Box::new(ExtractionRan {
            host: routed.map(|r| r.host.clone()).unwrap_or_default(),
            model: routed.map(|r| r.model.clone()).unwrap_or_default(),
            found,
            causes,
            who,
            backlog,
            estimate,
            report,
            source_pages,
            extraction_pages,
            stopped,
            wiki_stopped: stopped_writing.get().then(|| (telling.written(), pages)),
            wiki_written: telling.written(),
            lost: lost_reading,
            joining,
            categories,
            focus,
            person_wide,
            summaries: summarised,
            settings: ran_with,
            gate,
            took: began.elapsed(),
            reading,
            folders,
            waiting,
            chapters,
            wiki,
        })))
    }

    /// Joins the same events across documents: System One judges each candidate pair, and a pair it
    /// is unsure of stays two and is listed for the person (S392). With no System One model it is
    /// skipped, and says so. Where the parked chat judge is switched on ([`CHAT_JUDGES_EVENTS`]),
    /// what each of its calls cost is handed to `count`, with the characters sent and received
    /// (S047).
    pub(crate) async fn join_events(
        &self,
        store: &ProjectStore,
        project: &str,
        routes: &Routes,
        count: &dyn Fn(&cc_models::Usage, usize) -> std::result::Result<(), Entry>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Joining> {
        // The decision model comes from its role, on a host of either kind (S360).
        let Some((s1r, s1)) = routes.system_one().zip(
            routes
                .decision_model(Some(project))
                .map(|s| s.for_task("join")),
        ) else {
            return Ok(Joining::Skipped(routes.no_system_one().into()));
        };
        let chat = routes.get(Role::Extractor).map(|r| {
            (
                r.client.clone().for_project(Some(project.to_string())),
                r.model.clone(),
            )
        });
        let s1_judge = async |q: &str, a: &str, b: &str| -> std::result::Result<Judgement, Entry> {
            let qs = [(
                "same".to_string(),
                cc_models::Question::Noul {
                    instructions: q.to_string(),
                },
            )]
            .into_iter()
            .collect();
            // Stop reaches a pair not yet asked, and a request that waits its turn on the host's
            // queue (S372): neither is sent, and the pair is asked at the next map.
            if stop() {
                return Err(stopped_entry());
            }
            let state = format!("A: {a}\n\nB: {b}");
            let s1 = s1.clone().about(cc_graph::judged_pair(a, b));
            let answers = match watched(s1.decide(&state, &qs), stop, MAP_CALL_LIMIT).await {
                Watched::Done(said) => said.map_err(|e| e.entry())?,
                Watched::Stopped | Watched::StillWriting => return Err(stopped_entry()),
            };
            match answers.get("same") {
                Some(Answer::Noul { yes, .. }) => Ok(Judgement {
                    same: *yes >= 0.5,
                    confidence: yes.max(1.0 - yes),
                }),
                Some(Answer::TooLong) => Err(system_one_unanswered(
                    "the two descriptions are longer than it reads",
                )),
                _ => Err(system_one_unanswered("it gave no yes-or-no answer")),
            }
        };
        let s1_page = async |page: &cc_graph::PairsPage| -> std::result::Result<
            BTreeMap<String, Judgement>,
            Entry,
        > {
            if stop() {
                return Err(stopped_entry());
            }
            let qs = page
                .asks
                .iter()
                .map(|(name, words)| {
                    let instructions = words.clone();
                    (name.clone(), cc_models::Question::Noul { instructions })
                })
                .collect();
            let answers = match watched(s1.decide(&page.state, &qs), stop, MAP_CALL_LIMIT).await {
                Watched::Done(said) => said.map_err(|e| e.entry())?,
                Watched::Stopped | Watched::StillWriting => return Err(stopped_entry()),
            };
            if answers.values().any(|a| matches!(a, Answer::TooLong)) {
                return Err(system_one_unanswered(
                    "the descriptions asked about together are longer than it reads",
                ));
            }
            Ok(answers
                .into_iter()
                .filter_map(|(name, answer)| match answer {
                    Answer::Noul { yes, .. } => Some((
                        name,
                        Judgement {
                            same: yes >= 0.5,
                            confidence: yes.max(1.0 - yes),
                        },
                    )),
                    _ => None,
                })
                .collect())
        };
        let schema = serde_json::json!({"type": "object", "required": ["same", "confidence"],
            "properties": {"same": {"type": "boolean"}, "confidence": {"type": "number"}}});
        let chat_judge =
            async |q: &str, a: &str, b: &str| -> std::result::Result<Judgement, Entry> {
                if stop() {
                    return Err(stopped_entry());
                }
                let Some((client, model)) = &chat else {
                    return Err(Entry::new(
                        "app/no-chat-judge",
                        "No chat model is set up to judge what System One was unsure of.",
                        "Add a host with a chat model, then update the map.",
                    ));
                };
                let system = CHAT_JUDGE;
                let user = format!("{q}\n\nA: {a}\n\nB: {b}");
                let asked = system.chars().count() + user.chars().count();
                let req = ChatRequest {
                    purpose: ChatPurpose::JudgeSameEvents,
                    model: model.clone(),
                    system: Some(system.into()),
                    messages: vec![ChatMessage::user(user)],
                    format: None,
                    think: false,
                    num_ctx: 8_192,
                    max_reply: None,
                };
                let answer = client
                    .chat_json(&req, &schema)
                    .await
                    .map_err(|e| e.entry())?;
                count(
                    &answer.reply.usage,
                    asked + answer.reply.text.chars().count(),
                )?;
                let v = answer.value;
                Ok(Judgement {
                    same: v["same"].as_bool().unwrap_or(false),
                    confidence: v["confidence"].as_f64().unwrap_or(0.0),
                })
            };
        // The rule's version is kept by judge with each pair (S396): a pair is judged again only when
        // its judge's part changes (System One's model or the question; the chat model's
        // instructions), and a new line re-reads the kept judgements. With the chat judge parked
        // (S392) its part says so, so a join it made is judged again by System One.
        let graph = Graph::new(store).map_err(graph_error)?;
        let r = match CHAT_JUDGES_EVENTS {
            true => {
                graph
                    .under_rule(cc_graph::joining_rule(&s1r.model, CHAT_JUDGE))
                    .join_events_mixed(&s1_judge, &chat_judge, DEFAULT_LINE, DEFAULT_PAIR_CAP)
                    .await
            }
            false => {
                graph
                    .under_rule(cc_graph::joining_rule(&s1r.model, SYSTEM_ONE_ONLY))
                    .join_events_by_system_one(&s1_page, DEFAULT_LINE, cc_graph::PAIRS_A_PAGE)
                    .await
            }
        }
        .map_err(graph_error)?;
        // A pair a stop kept from being asked is no failure: it waits for the next map.
        let stop_words = stopped_entry().message;
        let asked = r.failures.len();
        let failures: Vec<String> = r
            .failures
            .into_iter()
            .filter(|f| !f.ends_with(&stop_words))
            .collect();
        let stopped = failures.len() < asked;
        let r = cc_graph::EventIdentityReport {
            failures,
            stopped_at_cap: r.stopped_at_cap || stopped,
            ..r
        };
        Ok(Joining::Ran(JoinedEvents {
            model: s1r.model.clone(),
            host: s1r.address.clone(),
            judged: r.judged,
            linked: r.linked.len(),
            unsure: r.unsure.len(),
            by_system_one: r.by_system_one,
            by_chat: r.by_chat,
            failures: r.failures,
            judged_again: r.judged_again,
            undone: r.undone,
            made: r.made,
            more_wait: r.stopped_at_cap,
        }))
    }

    /// What a run read, named as the person knows it (S250): the documents by their paths, across the
    /// projects this one draws on, and the Wiki's pages.
    pub fn read_named(
        &self,
        project: &ProjectEntry,
        reading: &cc_core::Reading,
    ) -> Result<ReadNamed> {
        let store = self.open_project(&project.id)?;
        let (drawn_files, _) = self.drawn_files(&project.id)?;
        let drawn = drawn_of(&drawn_files);
        let paths: BTreeMap<String, String> = cc_ingest::documents_across(&store, &drawn)?
            .into_iter()
            .map(|d| (d.id, d.path))
            .collect();
        Ok(ReadNamed {
            in_full: names_of(&paths, &reading.in_full),
            in_parts: names_of(&paths, &reading.in_parts),
            searched_only: names_of(&paths, &reading.searched_only),
            not_read: names_of(&paths, &reading.not_read),
        })
    }

    /// Asks a question of a project: a run of the core through the host, with the read tools, the
    /// Codex's index to orient it, and a performer over the routed models and the project's
    /// store. `frames` gets the step list as it happens. A delivered answer is resolved to its
    /// sources and saved as the project's last answer. It starts afresh and is kept in no chat, so the
    /// same question asks the same of the models every time (an eval's asks, a fill's slots).
    pub async fn ask(
        &self,
        project: &ProjectEntry,
        question: &str,
        routes: &Routes,
        frames: impl FnMut(Frame) + Send,
        cancel: &Cancel,
    ) -> Result<Asked> {
        Ok(self
            .ask_with(
                project,
                question,
                None,
                KindGiven::Given(TaskKind::Answer),
                routes,
                How::Afresh,
                frames,
                cancel,
            )
            .await?
            .0)
    }

    /// Asks a question of a project as the window's composer does with no kind chosen (S384): afresh,
    /// in no chat, with the kind open, so System One's route acts and, unsure, the planner picks. An
    /// eval's answer task and a plain `harness ask` ask this way, so what is measured is what a person
    /// gets; [`App::ask`] stays for code that asks for an answer, as a fill's slots do.
    pub async fn ask_as_window(
        &self,
        project: &ProjectEntry,
        question: &str,
        routes: &Routes,
        frames: impl FnMut(Frame) + Send,
        cancel: &Cancel,
    ) -> Result<Asked> {
        Ok(self
            .ask_with(
                project,
                question,
                None,
                KindGiven::Open,
                routes,
                How::Afresh,
                frames,
                cancel,
            )
            .await?
            .0)
    }

    /// Asks a question again as a probe of an improve pass (S101): once, on the harness, under the
    /// budget and the run id the probe gives, starting from the same line of the chat as the answer it
    /// is measured against. A probe is kept in no chat and never becomes the project's last answer; its
    /// answer is kept by its own run, so it can be shown beside the first.
    pub(crate) async fn ask_probe(
        &self,
        project: &ProjectEntry,
        question: &str,
        routes: &Routes,
        probe: &crate::improve::Probe,
        frames: impl FnMut(Frame) + Send,
        cancel: &Cancel,
    ) -> Result<Asked> {
        Ok(self
            .ask_with(
                project,
                question,
                None,
                if probe.open {
                    KindGiven::Open
                } else {
                    KindGiven::Given(TaskKind::Answer)
                },
                routes,
                How::Probe(probe),
                frames,
                cancel,
            )
            .await?
            .0)
    }

    /// Researches a question of a project (S082): as [`App::ask`], but the run works as research, the
    /// kind the person chose, so it is not routed. It plans an inquiry, reads the project's files as
    /// any question does and, where it is offered them, searches the web and reads pages, each call
    /// asking on its own. However it ends, what it searched, read and took is kept as a page of the
    /// project's Wiki, `research/<series>/<run>.md`, written from the run's own log, and given
    /// beside what asking gives; a page that could not be written never costs the run its answer.
    pub async fn research(
        &self,
        project: &ProjectEntry,
        question: &str,
        routes: &Routes,
        frames: impl FnMut(Frame) + Send,
        cancel: &Cancel,
    ) -> Result<crate::Researched> {
        let (asked, _, page) = self
            .ask_with(
                project,
                question,
                None,
                KindGiven::Chosen(TaskKind::Research),
                routes,
                How::Afresh,
                frames,
                cancel,
            )
            .await?;
        Ok(crate::Researched {
            asked,
            // The run worked as research, the kind it was given, so its page was written or failed.
            page: page.unwrap_or_else(|| Err("This research kept no page".to_string())),
        })
    }

    /// Asks a question in the project's chat after the turn `after` (none for a new line), its run
    /// seeded with that line's history: the earlier turns' claims, or their summary once the
    /// conversation passed 60 % of the answering model's measured context, and every handle shown so
    /// far, so a claim from an earlier turn still verifies (S028). Asking after an earlier turn than the
    /// line's last makes a branch, and both lines stay. Gives the new turn's id beside what asking gave.
    pub async fn ask_in_chat(
        &self,
        project: &ProjectEntry,
        question: &str,
        routes: &Routes,
        after: Option<u32>,
        frames: impl FnMut(Frame) + Send,
        cancel: &Cancel,
    ) -> Result<(Asked, u32)> {
        let (asked, turn, _) = self
            .ask_with(
                project,
                question,
                None,
                KindGiven::Given(TaskKind::Answer),
                routes,
                How::InChat(after),
                frames,
                cancel,
            )
            .await?;
        Ok((asked, turn.unwrap_or(0)))
    }

    /// As [`App::ask_in_chat`] for a task from the window (S184): with `kind` the kind the person chose,
    /// which is not routed; with none, the kind is open and the planner chooses it while System One's
    /// route learns in shadow. A task whose kind is open, or unchecked, needs nothing mapped (S183).
    #[allow(clippy::too_many_arguments)]
    pub async fn ask_in_chat_as(
        &self,
        project: &ProjectEntry,
        question: &str,
        routes: &Routes,
        after: Option<u32>,
        asking: Asking<'_>,
        frames: impl FnMut(Frame) + Send,
        cancel: &Cancel,
    ) -> Result<(Asked, u32)> {
        let given = asking.kind.map_or(KindGiven::Open, KindGiven::Chosen);
        let (asked, turn, _) = self
            .ask_with(
                project,
                question,
                asking.open,
                given,
                routes,
                How::InChat(after),
                frames,
                cancel,
            )
            .await?;
        Ok((asked, turn.unwrap_or(0)))
    }

    /// A question asked, with depth at question time beside it (S479, arc F1): where the fast map is
    /// on and the question settles on documents to read whole, System One reads those documents in
    /// depth while the answer is written. The answer never waits for it: once the answer is done,
    /// reading in depth is dropped where it stands. What it found by then is kept for the next
    /// question; a document is marked read in depth only once all of it is, so the rest waits for
    /// the next question, or for the app's idle time.
    #[allow(clippy::too_many_arguments)]
    async fn ask_with(
        &self,
        project: &ProjectEntry,
        question: &str,
        open: Option<&str>,
        given: KindGiven,
        routes: &Routes,
        how: How<'_>,
        frames: impl FnMut(Frame) + Send,
        cancel: &Cancel,
    ) -> Result<(Asked, Option<u32>, Option<PageKept>)> {
        use futures_util::future::Either;
        // Reading in depth in the background stops while a question is asked (S481).
        let _asking = self.asking_now();
        let began = std::time::Instant::now();
        // The documents the run settles on reading whole, handed to depth beside it; a run that
        // settles on none hands it nothing, and depth waits until the question ends.
        let (wanted, settled) = tokio::sync::oneshot::channel::<Vec<String>>();
        // Boxed: the run's future is large, and would otherwise sit on the caller's stack.
        let run = Box::pin(self.ask_with_now(
            project,
            question,
            open,
            given,
            routes,
            how,
            frames,
            cancel,
            Some(wanted),
        ));
        let deep = Box::pin(async {
            if let Ok(docs) = settled.await {
                cc_models::trace!(
                    "question: depth given {} documents after {:.1} s",
                    docs.len(),
                    began.elapsed().as_secs_f64()
                );
                let stop = || cancel.is_cancelled();
                // Depth never fails the question: what it could not do waits for the next.
                let deep = Box::pin(self.deepen(project, routes, &docs, &stop)).await;
                cc_models::trace!(
                    "question: depth done after {:.1} s: {}",
                    began.elapsed().as_secs_f64(),
                    match &deep {
                        Ok(d) => format!(
                            "{} read, {} partly, {} already; {}",
                            d.read.len(),
                            d.partly.len(),
                            d.already,
                            d.why.as_deref().unwrap_or("not ended")
                        ),
                        Err(e) => e.entry().problem.to_string(),
                    }
                );
            }
            std::future::pending::<std::convert::Infallible>().await
        });
        // The run alone decides when the question ends; depth is dropped then, mid-request or not.
        let asked = match futures_util::future::select(run, deep).await {
            Either::Left((asked, _depth)) => asked,
            Either::Right((never, _)) => match never {},
        };
        cc_models::trace!(
            "question: ended after {:.1} s",
            began.elapsed().as_secs_f64()
        );
        asked
    }

    #[allow(clippy::too_many_arguments)]
    async fn ask_with_now(
        &self,
        project: &ProjectEntry,
        question: &str,
        open: Option<&str>,
        given: KindGiven,
        routes: &Routes,
        how: How<'_>,
        frames: impl FnMut(Frame) + Send,
        cancel: &Cancel,
        mut depth: Option<tokio::sync::oneshot::Sender<Vec<String>>>,
    ) -> Result<(Asked, Option<u32>, Option<PageKept>)> {
        // The kind the run starts as: the one given or chosen, or an answer while the kind is open.
        let as_kind = given.kind();
        let kind_open = given == KindGiven::Open;
        // The line of the chat it starts from, if any, and the probe it is, if it is one.
        let (in_chat, probe) = match how {
            How::Afresh => (None, None),
            How::InChat(after) => (Some(after), None),
            How::Probe(probe) => (probe.after, Some(probe)),
        };
        // A run starts with no chat model (S411) where System One is first and on: code and System One
        // answer what they can, and a step that needs the chat model ends the run with what was found,
        // quoted, or says why not. A chat model the level holds back (one waiting for the person's yes)
        // is refused here with how to allow it, and with no System One either nothing could run.
        let planner = routes.get(Role::Planner);
        if planner.is_none()
            && (routes.system_one().is_none()
                || routes.system_one_off()
                || !matches!(
                    routes.missing(Role::Planner),
                    ModelsError::NoModelForRole { .. }
                ))
        {
            return Err(routes.missing(Role::Planner).into());
        }
        let store = self.open_project(&project.id)?;
        store.migrate(crate::MIGRATIONS)?;
        // Where each step's time goes, from here (S449).
        let spans = std::sync::Arc::new(crate::spans::Spans::default());
        spans.start(store.time_in_database(), routes.decision_spent());
        // The harness's settings, read once as the run starts (S105): the person's, each at the tighter
        // of theirs and the project's own. A change made while it runs steers the next run.
        let settings = self.settings_of(&store)?;
        // The levers the question is asked with: all on unless an eval switched one off (S097), and
        // as the settings hold them: lesson writing, and a System One use kept to shadow.
        let mut levers = crate::settings::levers_under(self.levers(), &settings, self.is_arm());
        // And read the way its project was last mapped to its end, Fast or Deep (S485).
        levers.deep_map = self.reads_deep(&project.id)?;
        // What it works with, as its report says it (S401): from the same levers, settings and routes.
        let ran_with =
            crate::effective::effective(&self.levers(), Ok(&settings), self.is_arm(), routes);
        // Work starts before anything is mapped (S185): nothing is refused for want of a map. A checked
        // kind with nothing mapped is told so, and its result says it read nothing yet.
        let mut read_any = false;
        for d in cc_ingest::documents(&store)? {
            if cc_ingest::parsed(&store, &d.id)?.is_some() {
                read_any = true;
                break;
            }
        }
        let nothing_mapped = !read_any;
        // The chat's later turns go to this host while it answers (S013).
        if let Some(planner) = planner {
            self.answered_on
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(project.id.clone(), planner.host.clone());
        }
        // The projects it draws on, each opened to read only, with no lock (S158); one that cannot be
        // opened is passed over and named beside the answer.
        let (drawn_files, mut passed_over) = self.drawn_files(&project.id)?;
        let drawn = drawn_of(&drawn_files);
        // Where it is said that a project drawn on was searched by its words alone, once the question
        // has its vector.
        let words_alone_at = passed_over.len();
        // What this question has embedded and searched already: each once (S440).
        let asked_once = crate::searched::Searched::default();
        let (index, index_from, draft, own_pages) = {
            // The run reads the Wiki as its folder now holds it (S336).
            crate::wiki_folder::read(&store);
            let codex = Codex::new(&store).map_err(codex_error)?;
            // The person's own pages search finds for the task (S219): part of the orientation, so
            // none is looked for when an eval's arm switches the orientation off.
            let own_pages = match levers.orientation {
                true => crate::know_how::candidates(&codex, question),
                false => Vec::new(),
            };
            let page = codex.page(INDEX_PATH).map_err(codex_error)?;
            let mut index_from = vec![own_index_words(page.is_some()).to_string()];
            let mut index = match page {
                Some(p) => p.body_md,
                None => codex
                    .index(&cc_codex::gather_case_facts(&store).map_err(codex_error)?)
                    .map_err(codex_error)?,
            };
            if index.trim().is_empty() {
                index_from.clear();
            }
            // Each project drawn on, by its own index, so the plan knows what it holds.
            for d in &drawn {
                let theirs = Codex::new(d.store)
                    .and_then(|c| c.page(INDEX_PATH))
                    .ok()
                    .flatten()
                    .map(|p| {
                        p.body_md
                            .chars()
                            .take(DRAWN_INDEX_CHARS)
                            .collect::<String>()
                    });
                index_from.push(match theirs.is_some() {
                    true => format!("the Wiki's index of {}", d.name),
                    false => format!("the name of {}, which holds no index yet", d.name),
                });
                index.push_str(&format!(
                    "\n\n## Also read: the project {}\n\nsearch_project and read_document reach its documents, named \"{} › path\".\n\n{}",
                    d.name,
                    d.name,
                    theirs.unwrap_or_default()
                ));
            }
            // The person's draft, read as theirs and never a source (S168).
            let draft = match crate::working::draft_context(&store)? {
                Some((draft, note)) => {
                    passed_over.extend(note);
                    Some(draft)
                }
                None => None,
            };
            (index, index_from, draft, own_pages)
        };
        let mut input = RunInput::new(as_kind, question);
        // The harness it works by: the pinned core and the base of the modules switched on (S030). A
        // probe of an improve pass runs on its candidate's harness, under what the pass has left (S101).
        input.harness = match probe {
            Some(p) => {
                input.budget = p.budget;
                p.harness.clone()
            }
            None => {
                // A scheduled task's run is asked under the task's budget (S114).
                if let Some(budget) = self.run_budget {
                    input.budget = budget;
                }
                self.harness_of(&store)?
            }
        };
        // What the run works by, kept to tell afterwards whether it worked by a promoted win (S102).
        let worked_by = input.harness.clone();
        // The tools at the turn's level: an outward one asks with its exact text from a Confidential
        // turn and is not offered to a Private one, saying so (S068).
        let level = turn_level(self.ask_level(project));
        // The web is searched only while the egress mode is "Web search on" and an engine can be asked
        // (S079); with none, the answer says what to add. A Private turn is never offered the search, so
        // nothing is looked up for it, neither the engines nor Brave's key in the keychain, and it is
        // not told to add an engine it could not use: under "Web search on" its answer says the search
        // was not offered, whatever the engines.
        let private = level == cc_tools::TurnLevel::Private;
        let (web, no_engine) = match private {
            true => (None, None),
            false => self.web_search_for(question)?,
        };
        // A page is read from the web under the same mode, and needs no engine (S080); a Private turn
        // is not offered that either.
        let pages = match private {
            true => None,
            false => self.page_reading(&project.id),
        };
        let held_back = private && self.gateway().config().mode == cc_egress::Mode::WebOn;
        let mut research = Vec::new();
        if web.is_some() || held_back {
            research.push(cc_tools::web_search_tool());
        }
        if pages.is_some() || held_back {
            research.push(cc_tools::read_page_tool());
        }
        // The file tools, where the app was opened with them and the project has a Working Folder to
        // work in (S070). They carry nothing off this computer, so a Private turn is offered them too.
        // Never a probe of an improve pass (S209): it runs a past task again to judge a candidate
        // harness, and must not ask to change the person's files over again.
        // Where they are kept for the kinds that change files, as in the window (S209), a task given
        // another kind is not offered them, and one whose kind is open loses them once it works as
        // another ([`cc_core::RunInput::for_file_kinds`]).
        let for_file_kinds = self.file_tools_for_file_kinds();
        if self.file_tools()
            && probe.is_none()
            && !(for_file_kinds && given != KindGiven::Open && !as_kind.changes_files())
            && crate::folders::working_folder(&store)?.is_some()
        {
            let files = cc_tools::file_tools();
            if for_file_kinds {
                input.for_file_kinds = files.iter().map(|t| t.name.clone()).collect();
            }
            research.extend(files);
        }
        // The command tool, on the same terms (S071): it runs in the Working Folder, inside the
        // sandbox, and reaches no network, so a Private turn is offered it too.
        let commands = match crate::folders::working_folder(&store)?.is_some() {
            true => self.commands_for(&project.id),
            false => None,
        };
        if commands.is_some() {
            research.extend(cc_tools::command_tools());
            // Which of its calls never ask is data the core and the host read too.
            input.read_only = vec![cc_tools::read_only_commands()];
            // Before the person is asked about any other, System One is: its answer may raise the
            // call to class (c), never lower it (S072).
            input.doubted = vec![cc_tools::doubted_commands()];
        }
        let tools = cc_tools::with_tools(&cc_tools::read_tool_set(), research);
        // Which of them change something: the writer's alone, never a lookup (S238).
        input.acts = cc_tools::acting(&tools);
        let offered = cc_tools::offers_at(&tools, level);
        let blocked = offered.blocked_words();
        input.tools = offered.offers;
        // A task that asks for no file is offered no tool that changes one (S464): System One's
        // judgement, asked at once rather than after the writer reached for a change it would have
        // refused. A writer that writes once is offered only those tools, so it wrote twice. Where
        // System One is not sure, away or not set up, they stay, each change asked of the person.
        let file_asker = routes
            .decision_model(Some(&project.id))
            .map(|s| s.for_task("file-asked"));
        // Only the file tools that change a file go: a command or an add-on's tool stays as it was.
        let files: Vec<String> = cc_tools::file_tools().into_iter().map(|t| t.name).collect();
        let changing: Vec<String> = input
            .acts
            .iter()
            .filter(|a| files.contains(a))
            .cloned()
            .collect();
        // Asked beside the documents' scores below (S468), never before them.
        let file_wanted = !changing.is_empty()
            && (given == KindGiven::Open || !as_kind.changes_files())
            && file_asker.is_some();
        let file_check = async {
            match file_wanted {
                true => asks_for_a_file(file_asker.as_ref(), question).await,
                false => None,
            }
        };
        // The run holds a search, or a page read, only when it was offered one.
        let web = web.filter(|_| input.tools.iter().any(|t| t.name == cc_tools::WEB_SEARCH));
        let pages = pages.filter(|_| input.tools.iter().any(|t| t.name == cc_tools::READ_PAGE));
        // A test's tool offered at another class (S069); none in the person's runs.
        for offer in &mut input.tools {
            if let Some(class) = self.offered_as.get(&offer.name) {
                offer.class = *class;
            }
        }
        // Every prompt within the answering model's measured context; a reading is half of it.
        if let Some(planner) = routes.get(Role::Planner) {
            input.limits.prompt_chars = cc_core::Limits::prompt_chars_for(planner.num_ctx());
            // The call that writes may fill the room its host serves the model at (S325): the
            // drafter's where a draft is the drafter's to write, so no prompt is sized past its writer.
            let room = routes
                .get(Role::Drafter)
                .map_or(planner.room(), |d| d.room().min(planner.room()));
            input.limits.write_chars = cc_core::Limits::prompt_chars_for(room);
            input.limits.read_chars = input.limits.prompt_chars / 2;
            // A chat is summarised once its earlier turns pass 60 % of the model's context (S028).
            input.limits.history_chars = history_chars_for(planner.num_ctx());
        }
        input.limits.no_chat_model = planner.is_none();
        // The writer's room is fitted by code (S417); the parked start reads whole, in parts, as before.
        input.limits.fit = !levers.every_summary;
        // In a chat, the run starts from its line's history (S028).
        let chat = match in_chat {
            Some(after) => {
                let chat = crate::chat::load(&store)?;
                if let Some(a) = after
                    && chat.chat.turn(a).is_none()
                {
                    return Err(AppError::Work(cc_catalogue::Entry::new(
                        "app/no-such-turn",
                        format!("This project's chat has no turn {a}."),
                        "Ask after one of the chat's turns, or start a new line.",
                    )));
                }
                input.history = chat.chat.history(after);
                Some((chat, after))
            }
            None => None,
        };
        // A folder whose every passage fits one reading is written from at once (S450): nothing is
        // searched, reordered, chosen or looked up first. Only for a question, with a chat model to
        // write it and no other project to draw on; anything else goes as before.
        let one_reading = usize::try_from(input.limits.read_chars).unwrap_or(usize::MAX);
        let may_direct = levers.direct != cc_core::DirectMode::Off
            && planner.is_some()
            && as_kind == TaskKind::Answer
            && drawn.is_empty()
            && !levers.every_summary;
        let room = {
            let turns = cc_core::history_chars(
                &input.history,
                usize::try_from(input.limits.history_chars).unwrap_or(usize::MAX),
            );
            let write = usize::try_from(input.limits.write_chars).unwrap_or(usize::MAX);
            crate::direct::room(one_reading, write, turns)
        };
        let mut direct = match may_direct {
            true => crate::direct::whole_folder(&store, room)?,
            false => None,
        };
        // A folder past one reading is written from the documents System One chooses for the
        // question, each whole, where they fit (S461).
        let mut chosen_direct = false;
        let mut follow_up_read = None;
        // What System One reads before the run is asked together (S468): whether a file was asked
        // for, beside the follow-up's reading and the documents' scores.
        // The documents the question is written from are read in depth beside it (S479), handed
        // over as soon as they are known: never after what is asked beside the choosing.
        let mut to_depth = |direct: &Option<crate::direct::Whole>| {
            if !levers.deep_map
                && let Some(w) = direct
                && let Some(depth) = depth.take()
            {
                let _ = depth.send(w.doc_ids());
            }
        };
        let choosing = async {
            if !(direct.is_none() && may_direct && levers.chosen_whole) {
                to_depth(&direct);
                return Ok::<_, AppError>(());
            }
            // A follow-up is read first, as below: one that stands alone is chosen for in its own
            // words, one bound to the question before with that question's, and one System One is
            // unsure of with both.
            let chosen_for = match input.history.turns.last() {
                Some(before) if matches!(levers.pick, cc_core::PickMode::Provisional { .. }) => {
                    let s1 = routes.decision_model(Some(&project.id));
                    let before = crate::follow_up::asked_before(before);
                    let read = crate::follow_up::read(s1.as_ref(), question, &before).await;
                    let words = match &read {
                        cc_core::FollowUp::Unread => format!("{before}\n{question}"),
                        known => crate::follow_up::searched(known, question),
                    };
                    follow_up_read = Some(read);
                    words
                }
                Some(before) => format!("{}\n{question}", crate::follow_up::asked_before(before)),
                None => question.to_string(),
            };
            direct = self
                .chosen_whole(
                    &store,
                    &project.id,
                    &chosen_for,
                    routes,
                    room,
                    (&levers, &asked_once, crate::direct::SCORED_MOST),
                )
                .await?;
            chosen_direct = direct.is_some();
            to_depth(&direct);
            Ok(())
        };
        // What needs only the question is asked beside them: which of the person's own pages bear
        // on it (S219), and the perspective it is answered from (S413).
        let (mut angles, angle_words) = crate::angles::for_turn(&self.modules, &store, question)?;
        let judge = routes.decision_model(Some(&project.id));
        let know_how = crate::know_how::chosen(judge.as_ref(), question, own_pages);
        let perspective = async {
            match levers.pick {
                cc_core::PickMode::Provisional { .. } => {
                    crate::follow_up::pick_perspective(judge.as_ref(), question, &mut angles).await
                }
                _ => None,
            }
        };
        let ((file_said, chosen), ((own_pages, unjudged), picked)) = {
            let _timed = (file_wanted || may_direct).then(|| spans.looking_up());
            futures_util::future::join(
                futures_util::future::join(file_check, choosing),
                futures_util::future::join(know_how, perspective),
            )
            .await
        };
        chosen?;
        if file_said == Some(false) {
            input.tools.retain(|t| !changing.contains(&t.name));
            input.acts.retain(|a| !changing.contains(a));
        }
        // A follow-up is read before the run (S413): System One says whether it stands on its own, and
        // one that refers back is bound by code to the question before it, and searched with its words.
        // Unsure, or with no decision model, it is left for the planner as before. Written from the
        // whole folder, the writer reads the turns before it itself.
        if let Some(read) = follow_up_read.filter(|_| direct.is_none()) {
            input.follow_up = read;
        } else if let Some(before) = input.history.turns.last()
            && matches!(levers.pick, cc_core::PickMode::Provisional { .. })
            && direct.is_none()
        {
            let s1 = routes.decision_model(Some(&project.id));
            let before = crate::follow_up::asked_before(before);
            input.follow_up = crate::follow_up::read(s1.as_ref(), question, &before).await;
        }
        let searched = crate::follow_up::searched(&input.follow_up, question);
        let searched = searched.as_str();
        // What the question starts from (S431, ADR 0141): what fits it, within one reading. Parked
        // behind its lever, every summary and the documents System One chose to read whole (S126).
        let whole = match levers.every_summary {
            true => {
                self.read_whole(
                    &levers,
                    &store,
                    &project.id,
                    searched,
                    routes,
                    one_reading.saturating_mul(WHOLE_READINGS),
                )
                .await?
            }
            false => ReadWhole::default(),
        };
        // Search's first passages, reordered by System One (S136).
        let s1 = routes
            .decision_model(Some(&project.id))
            .map(|s| s.for_task("rerank"));
        let found = match direct.is_some() {
            true => Vec::new(),
            false => {
                let _timed = spans.looking_up();
                self.fused_passages_once(
                    &asked_once,
                    &levers,
                    &store,
                    &drawn,
                    searched,
                    RERANK_DEPTH,
                )?
            }
        };
        // A project drawn on that the meaning model has not embedded is searched by its words alone,
        // and the answer says so once.
        let (embedding, models) = self.embedding();
        if direct.is_none()
            && asked_once
                .vector(levers.meaning, &embedding, &models, searched)
                .is_some()
        {
            let (model, _) = crate::embedding::embedding_model();
            let words_alone: Vec<String> = drawn
                .iter()
                .filter(|d| !cc_ingest::searchable_by_meaning(d.store, model).unwrap_or(true))
                .map(|d| format!(
                    "{} was searched by its words alone: its passages are not embedded by this app's meaning model; update its map in its own project to search it by meaning too.",
                    d.name
                ))
                .collect();
            passed_over.splice(words_alone_at..words_alone_at, words_alone);
        }
        let (passages, rerank_note) = match direct.is_some() {
            true => (found, None),
            false => rerank_as(&levers, s1.as_ref(), searched, found).await,
        };
        // System One's order is kept for the run's own search of the same words (S440).
        if levers.rerank && rerank_note.is_none() && direct.is_none() {
            asked_once.keep_order(
                searched,
                passages.iter().map(|h| h.chunk.id.clone()).collect(),
            );
        }
        // With System One first switched off, the note says so, not that no host holds a model.
        let rerank_note = rerank_note.map(|n| match routes.system_one_off() {
            true => n.replace(NO_DECISION_MODEL, SYSTEM_ONE_OFF),
            false => n,
        });
        let (opened, opened_note) = match levers.every_summary || direct.is_some() {
            true => (Vec::new(), None),
            false => {
                crate::starting::pages_that_fit(s1.as_ref(), &store, searched, &passages).await?
            }
        };
        let written_direct = direct.is_some();
        let crate::starting::Start {
            wiki: material,
            passages: held,
            mut started,
        } = match (direct, levers.every_summary) {
            (Some(whole), _) => crate::starting::Start {
                started: StartedFrom {
                    direct: Some((whole.documents, whole.material.len())),
                    chosen: chosen_direct,
                    scored: whole.scored,
                    ..StartedFrom::default()
                },
                wiki: whole.material,
                passages: Vec::new(),
            },
            (None, true) => {
                let (wiki, started) =
                    self.ask_material(&levers, &store, &drawn, searched, &whole, &passages)?;
                crate::starting::Start {
                    wiki,
                    passages: Vec::new(),
                    started,
                }
            }
            (None, false) => crate::starting::material(
                &levers,
                &store,
                &drawn,
                searched,
                &passages,
                &opened,
                one_reading,
            )?,
        };
        // A run with no chat model quotes the sources' own words (S411), and so does one whose chat
        // model does not answer when asked to write (S445): they go with every run.
        let own_words = material_words(&store, &drawn, &[&material[..], &held[..]].concat());
        drop(drawn);
        // The passages the things of a question that names none are found in (S414): search's first.
        let found_in: Vec<cc_ingest::Chunk> = passages
            .iter()
            .take(PASSAGES_FOR_THINGS)
            .map(|h| h.chunk.clone())
            .collect();
        // Reordered unless System One could not, which is said, or its reordering was switched off, which
        // the run's "Switched off for this run" names.
        started.reranked = levers.rerank && rerank_note.is_none() && !written_direct;
        started.rerank_note = rerank_note;
        // Pages System One could not be asked about are said beside what was read whole (S445).
        if opened_note.is_some() {
            started.whole_note = opened_note;
        }
        // What the map does not hold yet, said beside the answer (S046).
        let unmapped = match levers.deep_map {
            true => not_yet_mapped(&store, self.modules())?,
            false => not_yet_carded(&store)?,
        };
        // A downloaded meaning model that will not load leaves search to words alone: said, never silent.
        // With search by meaning off (S097), the reading's words say so instead.
        // A whole folder given at once was not searched (S450): the meaning model is not loaded to say
        // how a search went, which costs seconds before the first word.
        let words_only = match written_direct {
            true => None,
            false => {
                let (embedding, models) = self.embedding();
                crate::embedding::meaning_failure(&embedding, &models).filter(|_| levers.meaning)
            }
        };
        // Passages the meaning model has not embedded yet, after it changed or while new ones wait (S019).
        let meaning_behind = match levers.meaning && !written_direct {
            true => crate::embedding::behind_in(&self.data_dir().models(), &store)?,
            false => None,
        };
        started.switched_off = levers.off_words();
        input.material = material;
        input.held = held;
        input.material_words = own_words;
        // The person's own pages that bear on the task are given to every step (S219), System One
        // judging which do; what was given and what was left out is recorded with the orientation.
        let index_from = {
            let mut index_from = index_from;
            let given = crate::know_how::laid_out(&own_pages);
            if let Some(words) = given.said() {
                input.know_how = Some(given.text).filter(|t| !t.is_empty());
                index_from.push(words);
                passed_over.extend(unjudged);
            }
            index_from
        };
        // The orientation, the follow-up, the investigation after parts and routing, as the levers say.
        apply_levers(&mut input, &levers, index, index_from, draft);
        // Only where the whole folder was given is the run told to write from it at once (S450).
        if written_direct {
            input.limits.direct = levers.direct;
            input.limits.direct_chosen = chosen_direct;
        }
        // What to look up is System One's pick from what code offers (S373). With no decision model
        // set up there is nobody to pick, and the chat model plans as before; one set up that is
        // not answering is still asked, so the run says a plan was written in its place (ADR 0129).
        if s1.is_none() && routes.decision_away().is_none() {
            input.limits.pick = cc_core::PickMode::Off;
            input.limits.start = cc_core::GateMode::Off;
        }
        // The things the question names and those in the passages search finds for it (S414, S448);
        // those found and not offered are said in the run, and so is a search that found nothing.
        let (candidates, not_offered) = task_candidates_with(&store, searched, &found_in)?;
        input.candidates = candidates;
        input.candidates_left = not_offered;
        input.search_found_nothing = found_in.is_empty() && !written_direct;
        // A kind the person chose themselves is not routed (S031); one still open is the planner's to
        // choose while System One's route is in shadow (S184).
        input.open = open.map(str::to_string);
        // A task whose change goes in through the editor is offered no file tools once it works as that
        // kind (S345): the person's ruling of 1 December 2026.
        input.editor_kinds = editor_kinds(&store, question, open)?;
        // Not where the task itself asks for a file or a page to be made or changed, as System One
        // reads it (the judgement S340 makes): "write a wiki page on this" with a Word document open,
        // or "add a row to the decisions log" with a selection left from before, is about that file,
        // though it names none by its file name. With no decision model the rule above stands alone.
        if !input.editor_kinds.is_empty()
            && match file_said {
                Some(said) => Some(said),
                None => asks_for_a_file(file_asker.as_ref(), question).await,
            } == Some(true)
        {
            input.editor_kinds.clear();
        }
        if !input.editor_kinds.is_empty() {
            input.editor_tools = cc_tools::file_tools().into_iter().map(|t| t.name).collect();
            // A kind given or chosen is known now, so the run is never shown them; one still open is
            // shown them while it plans, and the core withholds them once it works as such a kind.
            if given != KindGiven::Open && input.editor_kinds.contains(&as_kind) {
                let withheld = input.editor_tools.clone();
                input.tools.retain(|t| !withheld.contains(&t.name));
                input.acts.retain(|t| !withheld.contains(t));
            }
        }
        // The files the task names that are not mapped yet (S185): an unchecked kind, or one still open,
        // reads each directly; a checked kind given or chosen says it did not read them.
        let read_them = given == KindGiven::Open || !as_kind.checked();
        let (named, named_notes) = named_files(&store, &*self.parser, question, read_them)?;
        input.named = named;
        passed_over.extend(named_notes);
        if nothing_mapped && as_kind.checked() && given != KindGiven::Open {
            passed_over.push(NOTHING_MAPPED.to_string());
        }
        match given {
            KindGiven::Chosen(_) => input.route = cc_core::RouteMode::Off,
            KindGiven::Open => input.kind_open = true,
            // A kind given by the code that asks stands: System One's reading of it is only
            // recorded, never acted on (S361).
            KindGiven::Given(_) => {
                if input.route != cc_core::RouteMode::Off {
                    input.route = cc_core::RouteMode::Shadow;
                }
            }
        }
        // Whether routing acts in this run, or only records.
        let acting = matches!(
            input.route,
            cc_core::RouteMode::Act { .. } | cc_core::RouteMode::Provisional { .. }
        );
        // The project's lessons, with lesson writing on (S100): only those out of quarantine, for every
        // run alike, an unattended one included. Off, as it is until measured to help, no run reads one,
        // so an eval's arm without lessons is not steered by the lessons its other arm wrote.
        //
        // The curator goes first (S103): a lesson no supported delivery was planned with for 30 days is
        // marked stale and still read, and one unused for 60 is archived and read no more, or the
        // days the settings give (S105). Off, nothing is read, so nothing is curated.
        let mut planned_with: Vec<String> = Vec::new();
        if levers.lessons {
            let read = cc_learning::Lessons::new(&store)
                .and_then(|l| {
                    l.curate(now_i64(), &settings.curator)?;
                    l.for_run()
                })
                .map_err(|e| AppError::Work(e.entry()))?;
            planned_with = read.iter().map(|l| l.id.clone()).collect();
            input.lessons = read.iter().map(cc_learning::Lesson::line).collect();
        }
        // The skills switched on in the project (S077): each as its name and short description, its
        // body only where the question uses it by name. One that cannot be loaded is said beside it.
        let (skills, unloaded) = self.skill_cards(&project.id, question)?;
        input.skills = skills;
        passed_over.extend(unloaded);
        // A skill used here that has a checklist gives the project one at its first use (S220). The
        // chat model draws it: with none set up the ask goes on without it, and a later one draws it.
        if probe.is_none() && planner.is_some() && crate::checklist::checklist_in(&store)?.is_none()
        {
            let (boxed, _) = self.box_skills();
            let named = boxed.into_iter().find(|s| {
                s.fields.checklist.is_some() && crate::addons::uses_skill(question, &s.name)
            });
            if let Some(skill) = named {
                let what = skill.fields.checklist.clone().unwrap_or_default();
                match self.draw_checklist(&store, routes, &skill.name, &what).await? {
                    Ok(n) => passed_over.push(format!(
                        "The {} checklist was made from the project's documents: {n} items, in the project pane.",
                        skill.name
                    )),
                    Err(words) => passed_over.push(words),
                }
            }
        }
        // The person's profile as it stands now, when the turn begins (S104): what this turn's own
        // question teaches is written after it, so it steers the next turn and never this one. Only a
        // chat's turn reads it: an ask outside a chat, an eval's or a fill's, asks the same of the
        // models every time. One that cannot be read never costs the answer: it is said beside it.
        // A probe of an improve pass is given what its first answer's run was given, so the pool
        // compares answers written to the same preferences.
        let own_turn = in_chat.is_some() && probe.is_none();
        let mut given = crate::profile::Given::default();
        match probe {
            Some(p) => input.profile = p.profile.clone(),
            None if own_turn => {
                let (lines, by_reference, unread) = self.profile_for_turn();
                input.profile = lines;
                given = by_reference;
                passed_over.extend(unread);
            }
            None => {}
        }
        // The project's angles (S119): those the question addresses by @handle answer, always; with
        // none addressed, the plan may pick one, or the default answers. One addressed whose module is
        // off is said beside the answer.
        passed_over.extend(angle_words);
        // With more than the default to pick from, System One picked where it was sure (S413), asked
        // above; unsure, the plan picks as before.
        passed_over.extend(picked);
        input.angles = angles;
        // What the run begins with beside the question, kept on its outcome: all of it is made from the
        // project's documents, and a lesson learned beside it is quarantined (S100).
        let began = (
            input.material.len() + input.held.len(),
            input.orientation.is_some(),
            !input.history.is_empty(),
        );
        let run_id = match probe {
            Some(p) => p.run.clone(),
            None => new_run_id(),
        };
        let performer = AppPerformer {
            spans: spans.clone(),
            asked_once,
            store: Mutex::new(store),
            drawn: Mutex::new(drawn_files),
            routes: routes.clone(),
            project: project.id.clone(),
            run: run_id.clone(),
            system_one: routes
                .decision_model(Some(&project.id))
                .map(|s| s.for_task("run")),
            routed: Mutex::new(None),
            web,
            pages,
            commands,
            approvals: self.approvals(),
            asking: input
                .tools
                .iter()
                .filter(|t| t.class.asks())
                .map(|t| t.name.clone())
                .collect(),
            // With an allowlist nobody is present: the list answers every ask, at the turn's level (S069).
            dialog: crate::confirm::Dialog::new(
                self.confirm(),
                input
                    .tools
                    .iter()
                    .filter(|t| t.class == cc_core::ToolClass::C)
                    .map(|t| t.name.clone())
                    .collect(),
            )
            .unattended(self.allowlist(), level)
            .with_card(self.card(), &project.id)
            .with_files_on_cards(self.file_asks_on_cards)
            .for_task(question),
            embedding: self.embedding(),
            levers,
            readers: HostSlots::of(routes, Role::PartReader),
            lost: Default::default(),
            work: Default::default(),
        };
        performer.work.began(began.0, began.1, began.2);
        // With no model measured to write better, the planner and answerer's model writes, and the
        // drafter's step says so (S189, S250): a note on the step, never a caveat of the result.
        let no_drafter = routes.get(Role::Drafter).is_none();
        let mut frames = frames;
        // The run's last frame is held until what follows the run is done (S276): a checked answer is
        // still checked fact by fact, which can take minutes, and the window may not say Done before.
        let mut ended: Option<Frame> = None;
        // With someone at the window, a change to files is asked in the dialog or not at all (ADR
        // 0124): its ask is shown as the dialog's, so the pane draws no card for it to be answered on.
        let files_in_dialog = performer.dialog.asks_about_files();
        let mut during = |f: Frame| {
            if matches!(f, Frame::Ended { .. }) {
                ended = Some(f);
                return;
            }
            // A step's span starts where the step says it does (S449): before it asks anything.
            if let Frame::StepStarted {
                step, operation, ..
            } = &f
            {
                performer.step_starts(*step, *operation);
            }
            let f = match f {
                Frame::ApprovalNeeded {
                    effect,
                    tool,
                    words,
                    ..
                } if files_in_dialog
                    && (cc_tools::writes_a_file(&tool) || tool == cc_tools::STATE_CHANGES) =>
                {
                    Frame::ApprovalNeeded {
                        effect,
                        tool,
                        class: cc_core::ToolClass::C,
                        words,
                    }
                }
                f => f,
            };
            let drafts = matches!(
                &f,
                Frame::StepStarted {
                    role: Some(cc_core::Role::Drafter),
                    ..
                }
            );
            frames(f);
            if drafts && no_drafter {
                frames(Frame::Noted {
                    words: NO_DRAFTER.to_string(),
                });
            }
        };
        // The run's time is the clock's from here, for its own ceiling and the check's (S443).
        let run_began = std::time::Instant::now();
        // Up to every part reader's slot at once, and never fewer than the host's own four.
        cc_models::trace!("question: the run begins");
        let (outcome, log) =
            Host::with_in_flight(performer.readers.total().max(Host::new().in_flight))
                .run_logged(input, &performer, &mut during, cancel)
                .await;
        cc_models::trace!(
            "question: the run ended {:?} in {:.1} s",
            outcome.ending(),
            run_began.elapsed().as_secs_f64()
        );
        // The steps after the run hold up the answer too: the trace says when each ends.
        let run_ended = std::time::Instant::now();
        let after_run = |what: &str| {
            cc_models::trace!(
                "question: {what}, {:.1} s after the run",
                run_ended.elapsed().as_secs_f64()
            )
        };
        // What follows the run's last step is the checks' own span (S449).
        performer.spans.checking(
            performer.with_store(|store, _| store.time_in_database()),
            routes.decision_spent(),
        );
        // Only a checked delivery has more to do before it is done; any other run ends here.
        let checking = matches!(
            &outcome,
            Outcome::Delivered { verification, .. } if verification.checked
        );
        if checking {
            frames(Frame::Noted {
                words: CHECKING_FACTS.to_string(),
            });
        } else if let Some(f) = ended.take() {
            frames(f);
        }
        let routing = performer
            .routed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        // A page the run read and kept is searched by meaning too once its passages are embedded, as a
        // file dropped into the chat is (S080); with no meaning model here there is nothing to do.
        // The run's Stop ends it: what is left is embedded by a later map.
        if performer.pages.as_ref().is_some_and(|p| p.kept_any()) {
            let _ = self.embed_project(project, |_, _| {}, &|| cancel.is_cancelled());
            after_run("the kept pages embedded");
        }
        let store = performer
            .store
            .into_inner()
            .unwrap_or_else(|p| p.into_inner());
        // The run as it ended, rebuilt from its log: its book, its plan and the kind it worked as.
        let ran = run_of(&log);
        // What the run leaves on record never costs the person its answer: a record that could not
        // be kept, its project's file locked or full, is said beside the answer.
        // The run's outcome ends its work graph, in this project's own file (S029), under the kind
        // it worked as: an open question the route settled as research is counted as research.
        if let Err(e) = performer
            .work
            .outcome(&store, &run_id, ran.kind(), &outcome)
            .map_err(graph_error)
        {
            passed_over.push(not_recorded(
                "This run could not be recorded in the project's work graph",
                &e,
                "the answer stands",
            ));
        }
        // The project's harness page, rebuilt from its work graph after every run, however it ended
        // (S098). It is a view of rows already kept: the next run rebuilds it from the rows.
        if let Err(e) = write_harness_page(&store, &run_id) {
            passed_over.push(not_recorded(
                "This project's harness page could not be rebuilt after this run",
                &e,
                "the next run rebuilds it",
            ));
        }
        // The run's pages, its harness page among them, mirrored into the person's folder (S058).
        self.mirror_after(project, &store);
        after_run("the harness page rebuilt and mirrored");
        let drawn_files = performer
            .drawn
            .into_inner()
            .unwrap_or_else(|p| p.into_inner());
        let drawn = drawn_of(&drawn_files);
        // What was still held back as it ended was never read: the Wiki and the map were enough (S432).
        if !ran.input().held.is_empty() {
            started.wiki_alone = true;
            started.passages = 0;
        }
        // The turn kept in the chat, with the run its answer is saved under (S028). A probe starts from
        // the chat's line and is no turn of it. It is kept now, before its claims are checked, so a run
        // whose check or what follows it fails still leaves its turn; the check updates it (S318).
        let mut recorded = match chat.filter(|_| probe.is_none()) {
            Some((mut chat, after)) => {
                let id = chat.chat.record(after, &ran, &outcome);
                // A turn that could not be kept is no turn of the chat: none is said, so none is
                // asked after.
                match chat
                    .chat
                    .turn(id)
                    .map(|t| crate::chat::keep(&store, t, &run_id))
                {
                    Some(Err(e)) => {
                        passed_over.push(not_recorded(
                            "This turn could not be kept in the chat",
                            &e,
                            "a later turn does not see it",
                        ));
                        None
                    }
                    _ => Some((chat, id)),
                }
            }
            None => None,
        };
        let turn = recorded.as_ref().map(|(_, id)| *id);
        let spent = log.spent();
        // What the run cost, kept by its run: what an improve pass on it is estimated from (S101).
        if let Err(e) = crate::improve::keep_cost(&store, &run_id, &spent) {
            passed_over.push(not_recorded(
                "What this run cost could not be recorded",
                &e,
                "the answer stands",
            ));
        }
        // The angle and modules the run worked within, kept by its run (S118): the general angle in a
        // project using no module, whose ontology is the base alone. The angle is the one that
        // answered, and every one that did is kept beside it (S119).
        let framed = self.modules.framing(&store).and_then(|mut framing| {
            framing.angles = ran.answering().iter().map(|a| a.id.clone()).collect();
            if let Some(first) = framing.angles.first() {
                framing.angle = first.clone();
            }
            crate::modules::keep_framing(&store, &run_id, &framing)
        });
        if let Err(e) = framed {
            passed_over.push(not_recorded(
                "The angle and modules this run worked within could not be recorded",
                &e,
                "the answer stands",
            ));
        }
        // The profile the turn's run was given, kept by its run and by reference alone, never in
        // words: what an improve pass on its answer gives each candidate (S104).
        if let Err(e) = crate::profile::keep_given(&store, &run_id, &given) {
            passed_over.push(not_recorded(
                "The profile this run was given could not be recorded",
                &e,
                "the answer stands",
            ));
        }
        // A research run's page (S082), written below however the run ended.
        let mut page: Option<PageKept> = None;
        let answer = match &outcome {
            Outcome::Delivered {
                delivery,
                verification,
                reading,
                ..
            } => {
                let book = ran.book().clone();
                // An unchecked kind's result holds no claims and is not checked (S182).
                let checked = verification.checked;
                let report = AnswerReport {
                    coverage: self.reading_of(&store, routes, levers.deep_map)?.coverage(),
                    settings: Some(ran_with.clone()),
                    kind: Some(cc_core::kind_key(ran.kind()).to_string()),
                    open: kind_open,
                    // Written from the open file alone, it drew on nothing in the project (S239); nor
                    // did a run that worked from the files its task names (S357).
                    drew_on: match ran.reads_none_of_the_material() {
                        true => drew_on(&store, &drawn, &book, &[])?,
                        false => drew_on(&store, &drawn, &book, ran.ledger().handles())?,
                    },
                    written: Written::of(delivery, checked).map(|w| Written {
                        acted: ran.acted_with_a_tool(),
                        ..w
                    }),
                    harness: Some(log.harness().to_string()),
                    run: run_id.clone(),
                    question: question.to_string(),
                    claims: if checked {
                        resolve(&store, &drawn, &book, delivery)?
                    } else {
                        Vec::new()
                    },
                    caveats: delivery
                        .caveats()
                        .iter()
                        .cloned()
                        .chain(unmapped.clone())
                        .chain(words_only.clone())
                        .chain(meaning_behind.clone())
                        .chain(blocked.clone())
                        .chain(no_engine.clone())
                        .chain(passed_over.clone())
                        .collect(),
                    verified: verification.verified,
                    supported: verification.supported(),
                    unsupported: verification.unsupported(),
                    verdict: if checked {
                        verdict(verification.verified, verification.supported())
                    } else {
                        format!("{}.", cc_core::NOT_SOURCE_CHECKED)
                    },
                    warnings: verification
                        .warnings
                        .iter()
                        .map(|w| w.words.clone())
                        .collect(),
                    reading: {
                        let read = match started.words() {
                            Some(from) => format!("{from} {}", reading.words()),
                            None => reading.words(),
                        };
                        // What was searched, when it draws on other projects (S158).
                        match searched_words(&project.name, &drawn) {
                            Some(searched) => format!("{searched} {read}"),
                            None => read,
                        }
                    },
                    routing: routing
                        .as_ref()
                        .and_then(|(d, took)| routing_words(d, acting.then_some(*took))),
                    support: None,
                };
                let mut report = report;
                // Each claim checked fact by fact against its sources, repaired once, then marked (S038).
                let text_of = |doc: &str| -> Option<Vec<char>> {
                    cc_ingest::parsed_across(&store, &drawn, doc)
                        .ok()
                        .flatten()
                        .map(|p| p.text.chars().collect())
                };
                let chunks_of =
                    |doc: &str| cc_ingest::chunks_across(&store, &drawn, doc).unwrap_or_default();
                // An unchecked kind has no support check, no revert, no lesson's use and no reference
                // looked up: nothing in it was checked (S182).
                if checked {
                    let caveats_before = report.caveats.len();
                    // An answer code took from the map (S367) says no model wrote it only while
                    // that stays true: the check below may correct a claim's words.
                    let from_the_map: Option<Vec<String>> = report
                        .caveats
                        .iter()
                        .any(|c| c == cc_core::FROM_THE_MAP)
                        .then(|| report.claims.iter().map(|c| c.text.clone()).collect());
                    // A fact its claim's passages do not state may be stated by another the run
                    // was shown (S483).
                    let shown = match ran.reads_none_of_the_material() {
                        true => Vec::new(),
                        false => shown_passages(&store, &drawn, &book, ran.ledger().handles())
                            .unwrap_or_default(),
                    };
                    after_run("the answer's report made, its check begins");
                    // On the heap: the ask's own frame is large enough already.
                    let checked_from = std::time::Instant::now();
                    let facts = Box::pin(crate::support::check_answer(
                        &mut report,
                        crate::support::Checkers::with_levers(routes, &project.id, &levers).map(
                            |c| {
                                // Stop and the run's budget reach the check (S443).
                                c.asked(question)
                                    .until(crate::support::Ending::new(
                                        cancel,
                                        log.input.budget,
                                        log.spent(),
                                        run_began,
                                    ))
                                    .spanned(spans.clone())
                                    .shown(shown)
                            },
                        ),
                        &text_of,
                        &chunks_of,
                    ))
                    .await;
                    cc_models::trace!(
                        "question: the check took {:.1} s",
                        checked_from.elapsed().as_secs_f64()
                    );
                    // The run is done once its claims are checked, however that check went (S276).
                    if let Some(f) = ended.take() {
                        frames(f);
                    }
                    let withdrawn = facts?;
                    if let Some(taken) = from_the_map {
                        let corrected = report
                            .claims
                            .iter()
                            .filter(|c| !taken.contains(&c.text))
                            .count();
                        if corrected > 0
                            && let Some(said) = report
                                .caveats
                                .iter_mut()
                                .find(|c| *c == cc_core::FROM_THE_MAP)
                        {
                            *said = corrected_from_the_map(corrected);
                        }
                    }
                    place_citations(&store, &drawn, &mut report.claims);
                    let checked_caveats = report.caveats.len();
                    // The first unsupported claim in a run that worked by a promoted win reverts it
                    // (S102). A candidate's run is its candidate's to answer for, not the win's, and a
                    // run asked or worked as another kind of task (S082) is not one a win was
                    // measured on. With the revert switched off in the settings (S105), no claim
                    // reverts one.
                    if probe.is_none()
                        && settings.revert
                        && as_kind == crate::adopt::ASKED
                        && ran.kind() == crate::adopt::ASKED
                        && let Err(e) = self.revert_on_harm(project, &worked_by, &report)
                    {
                        report.caveats.push(format!(
                        "A claim here is not supported by its sources, and whether a win shared with your projects should be taken back for it could not be recorded. {}",
                        e.entry().message
                    ));
                    }
                    // A supported delivery planned with a lesson is that lesson's use (S103): its count
                    // for the curator starts again, and a stale one is fresh again. Supported is the
                    // verifier's word: the check passed and a claim stood. A candidate's run is an
                    // experiment, and counts as no use. The record never costs the person their answer.
                    if probe.is_none()
                        && report.verified
                        && report.supported > 0
                        && !planned_with.is_empty()
                        && let Err(e) = cc_learning::Lessons::new(&store)
                            .and_then(|l| l.used_by(&run_id, &planned_with, now_i64()))
                    {
                        report.caveats.push(format!(
                        "That this answer was planned with the project's lessons could not be recorded, so they may go stale sooner. {}",
                        e.entry().message
                    ));
                    }
                    // Each scholarly reference the answer gives, checked against Crossref, then OpenAlex,
                    // and marked beside its claim when it is not verified (S083). A probe of an improve
                    // pass has nobody to ask, so it looks nothing up. The run's Stop stops the lookups, not
                    // the answer: it is shown and kept with what was not looked up marked.
                    let referenced_caveats = report.caveats.len();
                    self.check_references(
                        &project.id,
                        private,
                        probe.is_none(),
                        cancel,
                        &mut report,
                    )
                    .await;
                    // The turn kept in the chat is the answer as checked, its references' marks with it,
                    // so the history a later turn is given is what the window shows (S318, S314). One
                    // that could not be kept again never costs the person their answer: it is said
                    // beside it.
                    let made: Vec<String> = report
                        .caveats
                        .get(caveats_before..checked_caveats)
                        .unwrap_or_default()
                        .iter()
                        .chain(report.caveats.get(referenced_caveats..).unwrap_or_default())
                        .cloned()
                        .collect();
                    if let Some((chat, id)) = recorded.as_mut()
                        && let Some(t) = chat.chat.turns.iter_mut().find(|t| t.id == *id)
                        && let Some(why) = keep_checked(t, &withdrawn, &report.claims, &made, |t| {
                            crate::chat::keep_again(&store, t, &run_id)
                        })
                    {
                        report.caveats.push(why);
                    }
                }
                // A research run's page (S082), from its log and this checked answer. It is a record of
                // rows already kept, so one that could not be written never costs the person their
                // answer: it is said beside it.
                if ran.kind() == TaskKind::Research {
                    let kept = crate::inquiry::write_page(
                        &store,
                        &run_id,
                        question,
                        &log,
                        &ran,
                        &outcome,
                        Some(&report),
                    )
                    .map_err(|e| crate::inquiry::not_kept(&e));
                    if let Err(why) = &kept {
                        report
                            .caveats
                            .push(format!("{why}; the answer and its sources are as shown."));
                    }
                    page = Some(kept);
                }
                save_answer(&store, &report, probe.is_none())?;
                after_run("the answer saved");
                Some(report)
            }
            // A research run that ended without an answer still says what it searched and read, and
            // what it was not allowed to: its page is written all the same. One that could not be
            // written is said by whoever started the research, there being no answer to say it beside.
            _ => {
                if ran.kind() == TaskKind::Research {
                    page = Some(
                        crate::inquiry::write_page(
                            &store, &run_id, question, &log, &ran, &outcome, None,
                        )
                        .map_err(|e| crate::inquiry::not_kept(&e)),
                    );
                }
                None
            }
        };
        // The turn's question, heard for the person's profile once the turn is kept (S104): only
        // their own words, in their own chat, and never a Private project's. The turn's Stop stops
        // the hearing too.
        let taught = match turn.filter(|_| own_turn) {
            Some(id) => {
                self.hear(project, id, private, question, routes, cancel)
                    .await
            }
            None => crate::Taught::default(),
        };
        after_run("the ask is done");
        Ok((
            Asked {
                runs: vec![run_id],
                outcome,
                answer,
                spent,
                taught,
                oriented: log.oriented(),
                spans: spans.made(store.time_in_database(), routes.decision_spent()),
                sent: spans.all_sent(),
            },
            turn,
            page,
        ))
    }

    /// A delivered answer of the project, by its run.
    pub fn answer_by_run(&self, project: &ProjectEntry, run: &str) -> Result<Option<AnswerReport>> {
        let store = self.open_project(&project.id)?;
        answer_in(&store, run)
    }

    /// The project's last delivered answer, if any.
    pub fn last_answer(&self, project: &ProjectEntry) -> Result<Option<AnswerReport>> {
        let store = self.open_project(&project.id)?;
        store.migrate(crate::MIGRATIONS)?;
        let rows = store
            .db()
            .rows("SELECT answer FROM last_answer WHERE id = 1", &[])?;
        Ok(rows
            .first()
            .and_then(|r| r.text(0).ok())
            .and_then(|t| serde_json::from_str(t).ok()))
    }
}

/// A Word file drafted from an answer, and what went into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drafted {
    pub bytes: Vec<u8>,
    pub title: String,
    pub run: String,
    pub claims: usize,
    /// Distinct source spans the claims stand on.
    pub sources: usize,
    pub caveats: usize,
    /// Claims with no source span left to anchor them, moved to the caveats.
    pub unanchored: usize,
}

/// The office draft of an answer: its question as the title, each claim anchored to its source spans
/// (the document's name, the span in characters and a SHA-256 of the span's text), then the caveats.
/// A claim whose sources could not be found is not anchored: it is moved to the caveats, saying so.
/// Returns the draft and how many claims were moved. The citation map records the hash of the harness the
/// answer's run ran on (S030); `harness` stands in for an answer kept before it was recorded.
pub fn answer_draft(answer: &AnswerReport, harness: &str) -> (cc_office::DocumentDraft, usize) {
    // An unchecked kind's text is written as it is (S204): plain paragraphs, each gap as it was marked,
    // with no anchor, no citation map and no source, and no run or harness recorded in the file.
    if let Some(w) = &answer.written {
        let mut sections: Vec<cc_office::Section> = w
            .sections
            .iter()
            .map(|s| cc_office::Section {
                heading: s.heading.clone(),
                paragraphs: s
                    .paragraphs
                    .iter()
                    .enumerate()
                    .map(|(i, p)| match s.runs.get(i) {
                        // Bold and italic go into the document as Word's own (S264).
                        Some(runs) => cc_office::Paragraph {
                            spans: runs
                                .iter()
                                .map(|r| match (r.bold, r.italic) {
                                    (false, false) => cc_office::Span::Plain(r.text.clone()),
                                    (bold, italic) => cc_office::Span::Styled {
                                        text: r.text.clone(),
                                        bold,
                                        italic,
                                    },
                                })
                                .collect(),
                        },
                        None => cc_office::Paragraph::plain(p.clone()),
                    })
                    .collect(),
            })
            .collect();
        if !w.done.trim().is_empty() {
            sections.push(cc_office::Section {
                heading: String::new(),
                paragraphs: vec![cc_office::Paragraph::plain(w.done.clone())],
            });
        }
        let title = if w.title.trim().is_empty() {
            answer.question.clone()
        } else {
            w.title.clone()
        };
        // The title is written once (S264): a first heading that only says it again is left out.
        if let Some(first) = sections.first_mut() {
            let same = |a: &str, b: &str| {
                a.split_whitespace()
                    .map(str::to_lowercase)
                    .eq(b.split_whitespace().map(str::to_lowercase))
            };
            if same(&first.heading, &title) {
                first.heading.clear();
            }
        }
        let draft = cc_office::DocumentDraft {
            title,
            sections,
            run: None,
            harness: None,
        };
        return (draft, 0);
    }
    let mut claims = Vec::new();
    let mut caveats = answer.caveats.clone();
    let mut unanchored = 0;
    for c in &answer.claims {
        // A reference that was not verified is said in the document too, among its caveats (S083).
        caveats.extend(c.references.iter().cloned());
        let evidence = evidence_refs(c);
        if evidence.is_empty() {
            unanchored += 1;
            caveats.push(format!(
                "Not anchored, because its source could not be found again: {}",
                c.text
            ));
        } else {
            claims.push(cc_office::ClaimInput {
                text: c.text.clone(),
                evidence,
            });
        }
    }
    let draft = cc_office::DocumentDraft::from_answer(
        answer.question.clone(),
        &claims,
        &caveats,
        Some(answer.run.clone()),
        Some(
            answer
                .harness
                .clone()
                .unwrap_or_else(|| harness.to_string()),
        ),
    );
    (draft, unanchored)
}

/// A claim's citations as the evidence its anchor maps to: the document, the span and the snippet's hash.
fn evidence_refs(c: &CitedClaim) -> Vec<cc_office::EvidenceRef> {
    use sha2::{Digest, Sha256};
    c.citations
        .iter()
        .map(|x| cc_office::EvidenceRef {
            doc: if x.document.is_empty() {
                x.doc_id.clone()
            } else {
                x.document.clone()
            },
            start: x.start as u64,
            end: x.end as u64,
            snippet_hash: hex::encode(Sha256::digest(x.snippet.trim().as_bytes())),
        })
        .collect()
}

/// An answer's claims fit to write into a document (S148): each that cites a source and was not marked
/// by the support check as not stated by its sources, with its evidence; and the others, each said with
/// why it is left out.
pub fn supported_claims(answer: &AnswerReport) -> (Vec<cc_office::ClaimInput>, Vec<String>) {
    let mut kept = Vec::new();
    let mut left_out = Vec::new();
    for c in &answer.claims {
        let evidence = evidence_refs(c);
        if evidence.is_empty() {
            left_out.push(format!("no source to anchor it to: {}", c.text));
        } else if let Some(why) = &c.support {
            left_out.push(format!("not stated by its sources ({why}): {}", c.text));
        } else if let Some(why) = &c.open {
            // An open claim is no failed check, and no supported claim either (S456).
            left_out.push(format!("its check was not finished ({why}): {}", c.text));
        } else {
            kept.push(cc_office::ClaimInput {
                text: c.text.clone(),
                evidence,
            });
        }
    }
    (kept, left_out)
}

impl App {
    /// A Word file of the project's last answer, on `template` when one is given.
    pub fn draft_last_answer(
        &self,
        project: &ProjectEntry,
        template: Option<&[u8]>,
        harness: &str,
    ) -> Result<Drafted> {
        let answer = self
            .last_answer(project)?
            .ok_or_else(|| AppError::NoLastAnswer(project.name.clone()))?;
        let (draft, unanchored) = answer_draft(&answer, harness);
        let bytes =
            cc_office::write_docx(&draft, template).map_err(|e| AppError::Work(e.entry()))?;
        let mut spans: Vec<usize> = answer
            .claims
            .iter()
            .flat_map(|c| c.citations.iter().map(|x| x.number))
            .collect();
        spans.sort_unstable();
        spans.dedup();
        Ok(Drafted {
            bytes,
            title: answer.question.clone(),
            run: answer.run.clone(),
            claims: answer.claims.len() - unanchored,
            sources: spans.len(),
            caveats: answer.caveats.len() + unanchored,
            unanchored,
        })
    }
}

/// Whether a run worked as the kind System One chose (S361, S385).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Took {
    /// It did: the choice was past its line.
    Routed,
    /// Sure enough, but the task was in the 1 in 20 sample, so the planner chose.
    Sampled,
    /// Short of its line, so the planner chose.
    Short,
}

/// What System One read the task as, in a sentence; nothing when no decision model was asked.
/// `took` says whether the run worked as the kind it chose (S361); none when routing ran in shadow,
/// where the words say it is learning from the person's decisions (S021) and the kind given stands.
pub(crate) fn routing_words(d: &Decision, took: Option<Took>) -> Option<String> {
    match d {
        Decision::Choice { choice, .. } if took.is_some() && choice == cc_core::UNKNOWN => {
            Some("System One could not tell the task type, so it did not choose.".into())
        }
        Decision::Choice {
            choice,
            confidence,
            by,
            ..
        } => {
            let by = match by.is_empty() {
                true => String::new(),
                false => format!(", by {by}"),
            };
            let read = format!(
                "System One read this as {} ({:.2}{by})",
                task_type_words(choice),
                f64::from(*confidence) / 1000.0
            );
            Some(match took {
                Some(Took::Routed) => format!("{read}, and the run worked that way."),
                Some(Took::Sampled) => format!(
                    "{read}, sure enough to choose, but the task is in the 1 in 20 sample, so the planner chose."
                ),
                Some(Took::Short) => format!("{read}, not sure enough to choose."),
                None => format!("{read}; it is {}, not yet choosing.", cc_core::LEARNING),
            })
        }
        Decision::TooLong => Some(
            "System One could not read the task type: the task is longer than it can read.".into(),
        ),
        Decision::Failed { words } => {
            Some(format!("System One could not read the task type: {words}"))
        }
        Decision::Untrusted { .. } => Some(format!(
            "System One could not read the task type: {}.",
            d.words()
        )),
        Decision::Absent => None,
    }
}

/// A task type System One chose, in plain words.
fn task_type_words(choice: &str) -> String {
    match choice {
        "answer" => "a question to answer".into(),
        "research" => "research to do".into(),
        "fill" => "a response to fill".into(),
        "draft" => "a document to draft".into(),
        "edit" => "an edit to make".into(),
        "transform" => "material to transform".into(),
        "organise" => "files to organise".into(),
        "chat" => "a conversation".into(),
        "general" => "a general task".into(),
        other => format!("the task type {other}"),
    }
}

/// Why System One gave no judgement on a pair, so the chat model is asked.
fn system_one_unanswered(why: &str) -> Entry {
    Entry::new(
        "app/system-one-unanswered",
        format!("System One could not judge this pair: {why}."),
        "Update the map: the pair is asked about again.",
    )
}

/// The catalogue problem of a model host that is not answering.
const HOST_UNREACHABLE: &str = "models/host-unreachable";
/// The catalogue problem of a model host whose name no lookup found (S131).
const HOST_NOT_FOUND: &str = "models/host-not-found";

/// Why a part was not sent to its model: the person stopped the job.
/// What becomes of a document at its turn in a map (S047).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// The map takes it up: reads it, or summarises it.
    Take,
    /// The month's budget holds it back: it is marked and listed as waiting.
    Wait,
    /// Past the budget with nothing but what a map tried before and could not do: no model is asked
    /// about it, and it is not called waiting.
    Leave,
}

/// Whether the budget alone is what keeps a document from what it is `owed`: something no map has
/// tried, or something a stop (whose words are `stop_words`) kept from its model call. What a map
/// asked and could not do is not: mapping the document now may fail the same way, so it would wait
/// without end.
fn kept_by_the_budget(owed: &cc_extract::Owed, stop_words: &str) -> bool {
    match owed {
        cc_extract::Owed::Nothing => false,
        cc_extract::Owed::Untried => true,
        cc_extract::Owed::FailedBefore(whys) => whys.iter().any(|why| why == stop_words),
    }
}

/// What one model call counts for in a month's spend (S047): the tokens its host says it read and
/// wrote; nothing for a reply taken from the response cache; and where a host reports none, the
/// `chars` sent and received at three characters a token, as prompts are sized, so that a budget is
/// reached there too.
pub(crate) fn tokens_counted(usage: &cc_models::Usage, chars: usize) -> u64 {
    if usage.cached {
        return 0;
    }
    match u64::from(usage.tokens_in) + u64::from(usage.tokens_out) {
        0 => u64::try_from(chars.div_ceil(3)).unwrap_or(u64::MAX),
        reported => reported,
    }
}

/// The problem type of a call that was not made, as the map was stopped or its host lost.
pub(crate) const STOPPED: &str = "app/stopped";

pub(crate) fn stopped_entry() -> Entry {
    Entry::new(
        STOPPED,
        "Stopped before this part was read.",
        "Update the map to go on from here.",
    )
}

/// What a passage left over for the chat model meets where none is set up (S406): it waits, and
/// the rest of the map stands.
fn no_chat_for_left_over() -> Entry {
    Entry::new(
        "app/no-chat-for-left-over",
        "No chat model is set up to read what code and the decision model left over.",
        "Add a chat model in Hosts and update the map; what the map found stands.",
    )
}

pub(crate) fn verdict(verified: bool, supported: usize) -> String {
    if verified && supported == 0 {
        "No claims to verify: the answer is only caveats.".to_string()
    } else if verified {
        format!("Verified: each of the {supported} claims cites a source the run was shown.")
    } else {
        "Not verified: some claims cite nothing the run was shown.".to_string()
    }
}

/// A document's summary as its source page shows it, from the summaries kept.
fn source_summary(kept: &[cc_extract::Summary], doc_id: &str) -> Option<cc_codex::SourceSummary> {
    kept.iter()
        .find(|s| s.doc_id == doc_id)
        .map(|s| cc_codex::SourceSummary {
            sentences: s
                .sentences
                .iter()
                .map(|x| (x.text.clone(), x.start, x.end))
                .collect(),
            dropped: s.dropped,
            problem: s.problem.clone(),
        })
}

#[cfg(test)]
thread_local! {
    /// A test's switch to write a document's pages only at the Wiki's step, as maps did before S300,
    /// so the two orders can be compared.
    pub(crate) static PAGES_AT_THE_END: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a document's pages are written as soon as it is read (S300).
fn pages_as_read() -> bool {
    #[cfg(test)]
    if PAGES_AT_THE_END.with(|c| c.get()) {
        return false;
    }
    true
}

fn absorb(total: &mut ExtractReport, r: ExtractReport) {
    total.parts_done += r.parts_done;
    total.parts_skipped += r.parts_skipped;
    total.nodes_added += r.nodes_added;
    total.edges_added += r.edges_added;
    total.merged += r.merged;
    for (k, v) in r.drops {
        *total.drops.entry(k).or_insert(0) += v;
    }
    total.failures.extend(r.failures);
    total.parts_split += r.parts_split;
    total.parts_empty += r.parts_empty;
    total.parts_cut += r.parts_cut;
    total.retracted.absorb(r.retracted);
    total.passages += r.passages;
    total.reading_changed |= r.reading_changed;
    total.parts_deferred += r.parts_deferred;
    total.parts_by_code += r.parts_by_code;
    total.parts_waiting += r.parts_waiting;
}

pub(crate) fn extract_error(e: cc_extract::ExtractError) -> AppError {
    AppError::Work(e.entry())
}

pub(crate) fn codex_error(e: cc_codex::CodexError) -> AppError {
    AppError::Work(e.entry())
}

/// A record a run could not keep, said beside its answer: what was not kept, why, and what follows.
fn not_recorded(what: &str, e: &AppError, then: &str) -> String {
    format!(
        "{what} ({}); {then}.",
        cc_catalogue::Catalogued::entry(e)
            .message
            .trim_end_matches('.')
    )
}

pub(crate) fn graph_error(e: cc_graph::GraphError) -> AppError {
    AppError::Work(e.entry())
}

/// The run's handle book, rebuilt from its log: the core is deterministic, so feeding it the logged
/// results mints the same handles.
pub fn book_of(log: &RunLog) -> HandleBook {
    run_of(log).book().clone()
}

/// The run a log ended as, its book, ledger and summary with it.
fn run_of(log: &RunLog) -> Run {
    let mut run = Run::start(log.input.clone());
    for turn in &log.turns {
        let _ = run.next();
        run.feed(turn.results.clone());
    }
    run
}

/// The tokens a reading writes for each token of the passage it reads (S332, `assumption`: measured on
/// one folder): every thing and every link comes back with the words it rests on, so a reply runs to
/// about twice its passage.
const EXTRACT_REPLY_PER_TOKEN_READ: f64 = 2.0;
/// The least a reading's reply is taken to run to, however short its passage (`assumption`).
const EXTRACT_REPLY_LEAST: f64 = 200.0;
/// How many times faster a host reads a prompt than it writes (`assumption`).
const PROMPT_READ_FACTOR: f64 = 5.0;

/// About how many minutes an extraction takes on its hosts (S046, S332). The replies are the bulk of
/// it: about twice the passages' tokens, written at what each host writes with all its calls at once,
/// as measured ([`Abilities::tokens_per_second_at_once`]), or for a host measured before that was
/// kept, its speed alone times its slots. To that is added each call's first answer and the reading
/// of its prompt, shared across every slot. None when no host's speed is measured.
pub(crate) fn expected_minutes(estimate: &Estimate, hosts: &[&Abilities]) -> Option<u32> {
    if estimate.calls == 0 {
        return Some(0);
    }
    let calls = estimate.calls as f64;
    // Each measured host: what it writes a second with its calls at once, a call's time before it
    // writes, and its slots.
    let measured: Vec<(f64, f64, f64)> = hosts
        .iter()
        .filter_map(|a| {
            let tps = f64::from(a.tokens_per_second?).max(0.1);
            let slots = f64::from(a.parallel_slots.max(1));
            let together = a
                .tokens_per_second_at_once
                .map_or(tps * slots, |t| f64::from(t).max(0.1));
            let first = a.first_token_ms.unwrap_or(0) as f64 / 1_000.0;
            let read = estimate.input_tokens as f64 / calls / (tps * PROMPT_READ_FACTOR);
            Some((together, first + read, slots))
        })
        .collect();
    if measured.is_empty() {
        return None;
    }
    let written = (estimate.characters as f64 / 4.0 * EXTRACT_REPLY_PER_TOKEN_READ)
        .max(calls * EXTRACT_REPLY_LEAST);
    let together: f64 = measured.iter().map(|m| m.0).sum();
    let slots: f64 = measured.iter().map(|m| m.2).sum();
    let before_writing = measured.iter().map(|m| m.1 * m.2).sum::<f64>() / slots;
    let seconds = written / together + calls * before_writing / slots;
    Some((seconds / 60.0).ceil().max(1.0) as u32)
}

/// A turn's level as the egress chokepoint reads it, from the level its project is asked at (S068).
pub(crate) fn turn_level(level: Sensitivity) -> cc_tools::TurnLevel {
    match level {
        Sensitivity::Public => cc_tools::TurnLevel::Public,
        Sensitivity::Confidential => cc_tools::TurnLevel::Confidential,
        Sensitivity::Private => cc_tools::TurnLevel::Private,
    }
}

/// A model call's size in characters: its instructions, its prompt and the schema its answer must fit.
fn prompt_size(call: &ModelCall) -> usize {
    call.system.chars().count()
        + call.prompt.chars().count()
        + call
            .schema
            .as_ref()
            .map_or(0, |s| s.to_string().chars().count())
}

/// Whether a call of `size` characters fits the model with room for its reply ([`cc_core::Limits`]).
pub(crate) fn fits(size: usize, routed: &Routed) -> bool {
    size <= cc_core::Limits::prompt_chars_for(routed.room()) as usize
}

/// A step whose prompt no model in the role's hosts reads well: its size and the most any reads (S122).
fn prompt_too_long(size: usize, spread: &[&Routed]) -> Entry {
    let tokens = size.div_ceil(3);
    let largest = spread.iter().max_by_key(|r| r.room());
    let words = match largest {
        Some(r) => format!(
            "This step's prompt is about {tokens} tokens, longer than any model in your hosts reads well: the \
             most, {} at {}, reads {} with room for its reply.",
            r.model,
            r.address,
            cc_core::Limits::prompt_chars_for(r.room()) / 3
        ),
        None => format!("This step's prompt is about {tokens} tokens, and no model can take it."),
    };
    Entry::new(
        "app/prompt-too-long",
        words,
        "Add a host with a model that reads more, or ask about less at once.",
    )
}

/// The characters of earlier turns a chat holds before it is summarised: 60 % of the answering model's
/// context, at three characters a token (S028; S122's `assumption`).
pub(crate) fn history_chars_for(context_tokens: u32) -> u32 {
    context_tokens.saturating_mul(3).saturating_mul(3) / 5
}

/// How many spans one cited link or quote is shown by, at most; a node (often a bare name) by one.
const SPANS_PER_CITE: usize = 2;
const SPANS_PER_NODE: usize = 1;

/// A span key a tool showed, `span:<doc_id>:<start>:<end>` (characters of the parsed text).
fn span_key(key: &str) -> Option<(&str, usize, usize)> {
    let rest = key.strip_prefix("span:")?;
    let mut parts = rest.rsplitn(3, ':');
    let end = parts.next()?.parse().ok()?;
    let start = parts.next()?.parse().ok()?;
    let doc = parts.next()?;
    (!doc.is_empty() && start <= end).then_some((doc, start, end))
}

/// A span of a document's parsed text as evidence, or none when the document or the span is gone.
fn span_of(
    store: &ProjectStore,
    drawn: &[cc_ingest::Drawn<'_>],
    doc_id: &str,
    start: usize,
    end: usize,
) -> Result<Option<cc_graph::Evidence>> {
    let Some(parsed) = cc_ingest::parsed_across(store, drawn, doc_id)? else {
        return Ok(None);
    };
    let snippet: String = parsed.text.chars().skip(start).take(end - start).collect();
    if snippet.chars().count() != end - start {
        return Ok(None);
    }
    Ok(Some(cc_graph::Evidence {
        id: format!("span:{doc_id}:{start}:{end}"),
        doc_id: doc_id.to_string(),
        start,
        end,
        snippet,
    }))
}

/// Each claim's citations resolved through the book to evidence spans in documents. A span keeps one
/// number throughout the answer, and is listed once under a claim however many of its handles reach it.
/// What a question started from, for "How this answer was made".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StartedFrom {
    /// Whether a sentence of the whole project's summary was given, and how many subfolders' were.
    pub project: bool,
    pub folders: usize,
    pub summaries: usize,
    pub sentences: usize,
    /// How many documents have a summary, where only those that fit the question were given (S431).
    pub summarised: usize,
    /// The person's own Wiki pages read as passages, by path, and the app's pages whose overviews
    /// were given, by title (S432).
    pub own_pages: Vec<String>,
    /// The pages System One chose and the run read whole, by path (S434).
    pub opened: Vec<String>,
    pub wiki: Vec<String>,
    /// System One was sure the Wiki and the map answer the question, so search's passages were never
    /// read (S432).
    pub wiki_alone: bool,
    pub passages: usize,
    /// What was read whole, and why not more (S126).
    pub whole: Vec<String>,
    pub whole_note: Option<String>,
    /// Whether System One reordered search's passages, or why not (S136).
    pub reranked: bool,
    pub rerank_note: Option<String>,
    /// What each project drawn on put in front of the run (S171).
    pub drawn: Vec<FromDrawn>,
    /// The things the question names in this project's graph, and the quotes of their links (S126).
    pub graph_things: usize,
    pub graph_quotes: usize,
    /// The project's graph could not be read, so the run started without it.
    pub graph_unread: bool,
    /// The levers an eval switched off for the run, in words (S097).
    pub switched_off: Vec<&'static str>,
    /// The whole folder was given, as it fits one reading (S450): its documents and its passages.
    pub direct: Option<(usize, usize)>,
    /// What was given whole is the documents System One chose for the question (S461), not the
    /// whole folder.
    pub chosen: bool,
    /// System One scored only the documents search ranked first (S466): how many, of how many.
    pub scored: Option<(usize, usize)>,
}

impl StartedFrom {
    pub(crate) fn words(&self) -> Option<String> {
        let n = |k: usize, one: &str, many: &str| {
            if k == 1 {
                format!("1 {one}")
            } else {
                format!("{k} {many}")
            }
        };
        let folders = match (self.project, self.folders) {
            (false, 0) => String::new(),
            (true, 0) => "the whole project's summary, ".to_string(),
            (true, k) => format!(
                "the summaries of the whole project and {}, ",
                n(k, "folder", "folders")
            ),
            (false, 1) => "the summary of 1 folder, ".to_string(),
            (false, k) => format!("the summaries of {k} folders, "),
        };
        // Which of the summarised documents fitted, where not every one was given (S431).
        let documents = |d: usize| match self.summarised > d {
            true => format!("{d} of the {} documents summarised", self.summarised),
            false => n(d, "document", "documents"),
        };
        let words = match (self.summaries, self.passages) {
            _ if self.direct.is_some() && self.chosen => self.direct.map(|(d, p)| {
                let how = match self.scored {
                    // Search only ranked which documents System One scored (S466).
                    Some((scored, of)) => format!(
                        "System One scored the {scored} of the {of} summarised that search ranked first; the rest were not scored."
                    ),
                    None => "Nothing was searched for it.".to_string(),
                };
                format!(
                    "Started from {} System One chose for the question, each whole: {}. {how}",
                    n(d, "document", "documents"),
                    n(p, "passage", "passages"),
                )
            }),
            _ if self.direct.is_some() => self.direct.map(|(d, p)| {
                format!(
                    "Started from the whole folder: {} of {}, which fit one reading, in their documents' order. Nothing was searched for the question.",
                    n(p, "passage", "passages"),
                    n(d, "document", "documents"),
                )
            }),
            (0, 0) => None,
            (0, p) => Some(format!(
                "Started from {} search found for the question{}.",
                n(p, "passage", "passages"),
                self.reordered()
            )),
            (d, 0) => Some(format!(
                "Started from the summaries of {} ({}).",
                documents(d),
                n(self.sentences, "sentence", "sentences")
            )),
            (d, p) => Some(format!(
                "Started from the summaries of {} ({}) and {} search found for the question{}.",
                documents(d),
                n(self.sentences, "sentence", "sentences"),
                n(p, "passage", "passages"),
                self.reordered()
            )),
        };
        words
            .map(|w| {
                let mut w = match folders.is_empty() {
                    true => w,
                    false => w.replacen("Started from ", &format!("Started from {folders}"), 1),
                };
                if !self.whole.is_empty() {
                    w.push_str(&format!(
                        " Read whole, as System One chose for the question: {}.",
                        self.whole.join(", ")
                    ));
                }
                if let Some(note) = &self.whole_note {
                    w.push(' ');
                    w.push_str(note);
                }
                if let Some(note) = self.rerank_note.as_ref().filter(|_| self.passages > 0) {
                    w.push(' ');
                    w.push_str(note);
                }
                w
            })
            .into_iter()
            .chain(self.wiki_words())
            .chain(self.graph_words())
            .chain(self.drawn_words())
            .chain(self.off_words())
            .reduce(|a, b| format!("{a} {b}"))
    }

    /// The levers switched off for the run, in words (S097): "Switched off for this run: the summaries."
    fn off_words(&self) -> Option<String> {
        (!self.switched_off.is_empty()).then(|| {
            format!(
                "Switched off for this run: {}.",
                and_words(&self.switched_off)
            )
        })
    }

    /// What the Wiki's pages gave, in words (S432): "From the Wiki: your own page wiki/Terms.md, and the
    /// page Overview."
    fn wiki_words(&self) -> Option<String> {
        let list = |one: &str, many: &str, names: &[String]| {
            (!names.is_empty()).then(|| {
                let word = if names.len() == 1 { one } else { many };
                format!("{word} {}", names.join(", "))
            })
        };
        let parts: Vec<String> = [
            list("read whole", "read whole", &self.opened),
            list("your own page", "your own pages", &self.own_pages),
            list("the page", "the pages", &self.wiki),
        ]
        .into_iter()
        .flatten()
        .collect();
        let pages =
            (!parts.is_empty()).then(|| format!("From the Wiki: {}.", parts.join(", and ")));
        let alone = self.wiki_alone.then(|| {
            "System One judged that the Wiki and the map answer this, so search's passages were not read."
                .to_string()
        });
        pages
            .into_iter()
            .chain(alone)
            .reduce(|a, b| format!("{a} {b}"))
    }

    /// What the question's own project's graph gave, in words (S126).
    fn graph_words(&self) -> Option<String> {
        let n =
            |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
        if self.graph_unread {
            return Some(
                "The project's graph could not be read, so the run started without it.".into(),
            );
        }
        (self.graph_quotes > 0).then(|| {
            format!(
                "From the graph: {} the question names, with {}.",
                n(self.graph_things, "thing", "things"),
                n(self.graph_quotes, "quote", "quotes")
            )
        })
    }

    /// What each project drawn on gave, in words: "From Saltmere: 2 things, 3 quotes and 1 Wiki page." (S171)
    fn drawn_words(&self) -> Option<String> {
        let n =
            |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
        let said: Vec<String> = self
            .drawn
            .iter()
            .flat_map(|d| {
                let mut out = Vec::new();
                if d.things + d.quotes + d.pages > 0 {
                    out.push(format!(
                        "From {}: {}, {} and {}.",
                        d.project,
                        n(d.things, "thing", "things"),
                        n(d.quotes, "quote", "quotes"),
                        n(d.pages, "Wiki page", "Wiki pages")
                    ));
                }
                if !d.passed_over.is_empty() {
                    out.push(format!(
                        "From {}, {} could not be read and {} passed over.",
                        d.project,
                        d.passed_over.join(" and "),
                        if d.passed_over.len() == 1 {
                            "was"
                        } else {
                            "were"
                        }
                    ));
                }
                out
            })
            .collect();
        (!said.is_empty()).then(|| said.join(" "))
    }

    fn reordered(&self) -> &'static str {
        if self.reranked {
            ", reordered by System One"
        } else {
            ""
        }
    }
}

/// What System One is asked of each passage search finds, to reorder them (S136). Asked so,
/// pplx-decider-flash lifted the judged set's MRR@10 from 0.349 (search's own order) to 0.664.
pub const RERANK_QUESTION: &str =
    "Does this passage answer the question, or hold the fact the question asks for?";

/// "a", "a and b", "a, b and c".
fn and_words(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// How many of search's first passages System One reorders (an `assumption`): on the 17 judged
/// searches the top 30 did as well as all 50 (MRR@10 0.664), the top 20 a little worse (0.654).
pub const RERANK_DEPTH: usize = 30;

/// How many System One calls go at once: on this Mac's Ollama 8 halved the time of one at a time,
/// 50 passages in 6 s, and 16 did no better.
pub const RERANK_AT_ONCE: usize = 8;

/// Search's passages in the order the levers say (S097): reordered by System One while its reordering
/// is on, as [`rerank`] does, with why not when it could not be; off, in search's own order with no
/// note, since the run's "Switched off for this run" names it.
pub(crate) async fn rerank_as(
    levers: &crate::Levers,
    s1: Option<&OllamaSystemOne>,
    question: &str,
    hits: Vec<cc_ingest::ChunkHit>,
) -> (Vec<cc_ingest::ChunkHit>, Option<String>) {
    if !levers.rerank {
        return (hits, None);
    }
    rerank(s1, question, hits).await
}

/// Sets on a question's run what the levers switch (S097): the Wiki's index `index` orients it only while
/// the orientation is on, the person's draft going with it either way; with the follow-up off it has no
/// rounds to look for what is missing; the investigation after parts; how System One routes its kind;
/// and how it triages what the run's tools return (S081).
///
/// The run records what its orientation is made of (S054): `from` names the indexes `index` holds, the
/// project's own and each drawn on, and the draft is named when it goes too; with none, why.
pub(crate) fn apply_levers(
    input: &mut RunInput,
    levers: &crate::Levers,
    index: String,
    from: Vec<String>,
    draft: Option<String>,
) {
    let index = Some(index).filter(|i| levers.orientation && !i.trim().is_empty());
    let draft = draft.filter(|d| !d.trim().is_empty());
    input.orientation_from = match &index {
        Some(_) => from,
        None => Vec::new(),
    };
    if draft.is_some() {
        input.orientation_from.push(DRAFT_ORIENTS.into());
    }
    let why = match levers.orientation {
        false => ORIENTATION_OFF,
        true => NO_CASE_INDEX,
    };
    input.orientation_none = (index.is_none() && draft.is_none()).then(|| why.into());
    let orientation: Vec<String> = [index, draft].into_iter().flatten().collect();
    input.orientation = (!orientation.is_empty()).then(|| orientation.join("\n\n"));
    if !levers.follow_up {
        input.limits.investigate_rounds = 0;
    }
    input.limits.investigate_parts = levers.after_parts;
    input.limits.at_once = levers.at_once;
    input.limits.links_to_writer = levers.links_to_writer;
    input.limits.start_closes_look = levers.start_closes_look;
    input.limits.gate_writes_short = levers.write_think == crate::WriteThink::Judged;
    input.limits.material_once = levers.material_once;
    input.limits.list_by_item = levers.list_by_item;
    input.limits.packet_alone = levers.packet_alone;
    input.limits.material = levers.material;
    input.limits.further = levers.further;
    input.limits.pick = levers.pick;
    input.limits.gate = levers.gate;
    input.limits.start = levers.start;
    input.route = levers.route;
    input.triage = levers.triage;
}

/// Why a run had no orientation when an eval's arm switched it off (S054).
pub const ORIENTATION_OFF: &str = "the Wiki's index's orientation was switched off for this run";

/// Why a run had no orientation when the project holds no index to give it (S054).
pub const NO_CASE_INDEX: &str = "the project has no index yet";

/// What the orientation holds beside the Wiki's index when the person has a draft open (S168, S054).
pub const DRAFT_ORIENTS: &str = "the person's draft";

/// The Wiki's index a run is oriented by, named as its orientation records it (S054): the one a map
/// wrote, or one gathered from the rows for this run when no map has written it yet.
fn own_index_words(written: bool) -> &'static str {
    match written {
        true => "the Wiki's index",
        false => {
            "the Wiki's index, gathered from the rows for this run as no map has written it yet"
        }
    }
}

/// Search's first [`RERANK_DEPTH`] passages reordered by System One's yes to [`RERANK_QUESTION`],
/// the rest after them in search's order (S136). With no System One, or when it fails, search's own
/// order, and why in plain words.
pub(crate) async fn rerank(
    s1: Option<&OllamaSystemOne>,
    question: &str,
    hits: Vec<cc_ingest::ChunkHit>,
) -> (Vec<cc_ingest::ChunkHit>, Option<String>) {
    let Some(s1) = s1 else {
        return (
            hits,
            Some(format!("Search's own order: {NO_DECISION_MODEL}.")),
        );
    };
    let qs: BTreeMap<String, cc_models::Question> = [(
        "answers".to_string(),
        cc_models::Question::Noul {
            instructions: RERANK_QUESTION.to_string(),
        },
    )]
    .into_iter()
    .collect();
    let depth = hits.len().min(RERANK_DEPTH);
    let states: Vec<String> = hits[..depth]
        .iter()
        .map(|h| format!("Question: {question}\n\nPassage:\n{}", h.chunk.text))
        .collect();
    let mut asked = futures_util::stream::iter(states)
        .map(|state| {
            let (s1, qs) = (s1.clone(), qs.clone());
            async move {
                match s1.decide(&state, &qs).await {
                    Ok(a) => match a.get("answers") {
                        Some(Answer::Noul { yes, .. }) => Ok(*yes),
                        // Too long for the model: kept, at the back of the reordered head.
                        Some(Answer::TooLong) => Ok(-1.0),
                        _ => Err("it gave no yes-or-no answer".to_string()),
                    },
                    Err(e) => Err(e.entry().message),
                }
            }
        })
        .buffered(RERANK_AT_ONCE);
    let mut scores: Vec<f64> = Vec::with_capacity(depth);
    while let Some(score) = asked.next().await {
        match score {
            Ok(score) => scores.push(score),
            // One passage it could not judge leaves search's own order, so nothing more is asked of
            // a decision model that is not answering (S445).
            Err(why) => {
                drop(asked);
                return (
                    hits,
                    Some(format!(
                        "Search's own order: System One could not be asked ({}).",
                        why.trim_end_matches('.')
                    )),
                );
            }
        }
    }
    drop(asked);
    (by_scores(hits, &scores), None)
}

/// A note as it is put after a look-up's output: on a line of its own, in brackets, its braces
/// doubled as a tool's output writes them, so a host's own words in it (a refusal's) can never be
/// read as a handle.
pub(crate) fn beside_a_look_up(note: &str) -> String {
    format!("\n({})", note.replace('{', "{{").replace('}', "}}"))
}

/// The first `scores.len()` hits by score, best first (equal scores keep their order), then the rest
/// in their own order.
pub(crate) fn by_scores(
    hits: Vec<cc_ingest::ChunkHit>,
    scores: &[f64],
) -> Vec<cc_ingest::ChunkHit> {
    let depth = scores.len().min(hits.len());
    let mut hits = hits.into_iter();
    let mut head: Vec<(f64, cc_ingest::ChunkHit)> = scores
        .iter()
        .copied()
        .zip(hits.by_ref().take(depth))
        .collect();
    head.sort_by(|a, b| b.0.total_cmp(&a.0));
    head.into_iter().map(|(_, h)| h).chain(hits).collect()
}

/// What System One is asked of each document's summary, to choose what a question reads whole (S126).
/// On 22 questions over the sales folder pplx-decider-flash ranked the answering document with an MRR
/// of 0.77 asked this way, and 0.30 asked "should this document be read in full to answer the
/// question?" (Arc Q, 6 November 2026).
pub const WHOLE_QUESTION: &str = "Does this document hold what the question asks for?";

/// A document is read whole at or above this (an assumption): on the 22 questions, with at most
/// [`WHOLE_MAX`], pplx-decider-flash read whole the document that answers for 17, 1.5 documents a
/// question; at 0.1 also 17, with more read; at 0.3, 16.
pub const WHOLE_LINE: f64 = 0.2;

/// The most documents a question reads whole (an assumption). On the summaries written to the
/// document's length (S125) the trial's top three scored 0.35, 0.34 and 0.32, its strategy page third;
/// at most three, the 22 questions read the answering document for 15, against 13 at most two, about
/// 1.8 documents a question.
pub const WHOLE_MAX: usize = 3;

/// The readings the documents read whole may fill together: two, so the trial's three (45,680
/// characters) fit Flash-Next's 43,008-character reading twice over (an assumption).
pub const WHOLE_READINGS: usize = 2;

/// The documents a question reads whole, best first, and what it could not.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ReadWhole {
    /// Each document's id and path, and System One's score.
    pub docs: Vec<(String, String, f64)>,
    /// Why fewer were read whole than chosen, or none could be chosen, in plain words.
    pub note: Option<String>,
}

/// Chooses what a question reads whole from System One's scores: the best [`WHOLE_MAX`] at or above
/// [`WHOLE_LINE`], each only when it fits within `budget` characters with those chosen before it.
pub(crate) fn choose_whole(
    mut scored: Vec<(String, String, f64)>,
    lens: &BTreeMap<String, usize>,
    budget: usize,
) -> ReadWhole {
    scored.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut out = ReadWhole::default();
    let mut used = 0;
    let mut too_big = Vec::new();
    for (doc, path, yes) in scored
        .into_iter()
        .filter(|x| x.2 >= WHOLE_LINE)
        .take(WHOLE_MAX)
    {
        let len = lens.get(&doc).copied().unwrap_or(0);
        if used + len > budget {
            too_big.push(path);
            continue;
        }
        used += len;
        out.docs.push((doc, path, yes));
    }
    if !too_big.is_empty() {
        out.note = Some(format!(
            "Not read whole, too big with the rest: {}.",
            too_big.join(", ")
        ));
    }
    out
}

/// System One's score of each document for a question, from its summary (S126): whether it holds what
/// the question asks for. Asked eight at once (S461), in the summaries' order; the first call that
/// fails ends it, with its message.
pub(crate) async fn scored_documents(
    s1: &OllamaSystemOne,
    question: &str,
    summaries: &[cc_extract::Summary],
    paths: &BTreeMap<String, String>,
    cut: Option<usize>,
) -> std::result::Result<Vec<(String, String, f64)>, String> {
    use futures_util::StreamExt;
    let qs: BTreeMap<String, cc_models::Question> = [(
        "read".to_string(),
        cc_models::Question::Noul {
            instructions: WHOLE_QUESTION.to_string(),
        },
    )]
    .into_iter()
    .collect();
    let qs = &qs;
    let answers: Vec<_> = futures_util::stream::iter(summaries)
        .map(|s| async move {
            let path = paths
                .get(&s.doc_id)
                .cloned()
                .unwrap_or_else(|| s.doc_id.clone());
            let sentences: Vec<&str> = s.sentences.iter().map(|x| x.text.as_str()).collect();
            let sentences = match cut {
                Some(most) => first_sentences(&sentences, most),
                None => sentences,
            };
            let state = whole_state(question, &path, &sentences);
            (s.doc_id.clone(), path, s1.decide(&state, qs).await)
        })
        .buffered(SCORED_AT_ONCE)
        .collect()
        .await;
    let mut scored = Vec::new();
    for (doc, path, answer) in answers {
        match answer {
            Ok(a) => {
                if let Some(Answer::Noul { yes, .. }) = a.get("read") {
                    scored.push((doc, path, *yes));
                }
            }
            Err(e) => return Err(e.entry().message),
        }
    }
    Ok(scored)
}

/// How many documents System One scores at once (S461): what the decision service takes together.
const SCORED_AT_ONCE: usize = 8;

/// The most characters of a summary System One scores a document from (S467, `assumption`): its
/// first sentences, so each call reads less.
pub const SCORED_CHARS: usize = 600;

/// The first of `sentences` that come to `most` characters together; at least the first, cut at a
/// word where it alone is longer.
pub(crate) fn first_sentences<'s>(sentences: &[&'s str], most: usize) -> Vec<&'s str> {
    let mut taken = Vec::new();
    let mut used = 0;
    for s in sentences {
        let s = s.trim();
        // A space between sentences, none before the first.
        let n = s.chars().count() + usize::from(!taken.is_empty());
        if used + n > most {
            if taken.is_empty() {
                // Counted in characters; cut at the last space within them, else at the last of them.
                let within = s.char_indices().take(most + 1);
                let at_most = s.char_indices().nth(most).map_or(s.len(), |(i, _)| i);
                let end = within
                    .filter(|(_, c)| c.is_whitespace())
                    .last()
                    .map_or(at_most, |(i, _)| i);
                taken.push(&s[..end]);
            }
            break;
        }
        used += n;
        taken.push(s);
    }
    taken
}

/// The state System One reads for one document: the question, the document's path and its summary.
pub(crate) fn whole_state(question: &str, path: &str, sentences: &[&str]) -> String {
    format!(
        "Question: {question}\n\nDocument: {path}\nSummary: {}",
        sentences.join(" ")
    )
}

/// A caveat when the map is not finished: documents with parts not yet extracted, and documents with
/// no summary yet, named by how many; none when the map is complete.
pub(crate) fn not_yet_mapped(
    store: &ProjectStore,
    modules: &crate::modules::Modules,
) -> Result<Option<String>> {
    let estimate =
        cc_extract::estimate(store, &modules.ontology_of(store)?).map_err(extract_error)?;
    let parsed: Vec<String> = cc_ingest::folder_documents(store)?
        .into_iter()
        .filter_map(|d| match cc_ingest::parsed(store, &d.id) {
            Ok(Some(_)) => Some(Ok(d.id)),
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        })
        .collect::<std::result::Result<_, _>>()?;
    let summarised: Vec<String> = cc_extract::summaries(store)
        .map_err(|e| AppError::Work(e.entry()))?
        .into_iter()
        .filter(|s| s.problem.is_none())
        .map(|s| s.doc_id)
        .collect();
    let unsummarised = parsed.iter().filter(|d| !summarised.contains(d)).count();
    let n = parsed.len();
    Ok(match (estimate.documents, unsummarised) {
        (0, 0) => None,
        (0, u) => Some(format!(
            "The map is not finished: {u} of the {n} documents have no summary yet, so this answer reads them only where search found them."
        )),
        (x, 0) => Some(format!(
            "The map is not finished: {x} of the {n} documents are not yet extracted into the graph."
        )),
        (x, u) => Some(format!(
            "The map is not finished: of the {n} documents, {x} are not yet extracted into the graph and {u} have no summary yet, so this answer reads those only where search found them."
        )),
    })
}

/// [`not_yet_mapped`] for a fast map (arc F1): the documents read but without their card yet, as
/// depth is the questions' and never owed by the map.
pub(crate) fn not_yet_carded(store: &ProjectStore) -> Result<Option<String>> {
    let kept = cc_extract::card::kept_cards(store)?;
    let read: Vec<cc_ingest::Document> = cc_ingest::folder_documents(store)?
        .into_iter()
        .filter(|d| {
            matches!(
                d.state,
                cc_ingest::DocState::Parsed | cc_ingest::DocState::ReadInPart
            )
        })
        .collect();
    let n = read.len();
    let x = read
        .iter()
        .filter(|d| kept.get(&d.id).is_none_or(|k| k.sha256 != d.sha256))
        .count();
    Ok((x > 0).then(|| {
        format!(
            "The map is not finished: {x} of the {n} documents have no card yet, so this answer reads them only where search found them."
        )
    }))
}

/// Passages search brings to a question, by words and meaning together.
const ASK_PASSAGES: usize = 5;

/// A text span's key, as the read tools show one and the citations resolve it.
pub(crate) fn span(doc_id: &str, start: usize, end: usize) -> String {
    format!("span:{doc_id}:{start}:{end}")
}

/// Each passage of the material in its source's own words, by its key (S411): the document's text
/// over the span its key names, so a quoted answer never quotes a summary a model wrote or a label
/// the app added. What names no span of a document read here has none, and is not quoted.
pub(crate) fn material_words(
    store: &ProjectStore,
    drawn: &[cc_ingest::Drawn<'_>],
    material: &[cc_core::Material],
) -> BTreeMap<String, String> {
    let mut texts: BTreeMap<String, Option<Vec<char>>> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for m in material.iter().filter(|m| m.kind == HandleKind::Evidence) {
        let Some(rest) = m.key.strip_prefix("span:") else {
            continue;
        };
        let mut parts = rest.rsplitn(3, ':');
        let (Some(end), Some(start), Some(doc)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(start), Ok(end)) = (start.parse::<usize>(), end.parse::<usize>()) else {
            continue;
        };
        let text = texts.entry(doc.to_string()).or_insert_with(|| {
            cc_ingest::parsed_across(store, drawn, doc)
                .ok()
                .flatten()
                .map(|p| p.text.chars().collect())
        });
        let Some(chars) = text.as_ref().filter(|t| start < end && end <= t.len()) else {
            continue;
        };
        let words: String = chars[start..end].iter().collect();
        out.insert(
            m.key.clone(),
            words.split_whitespace().collect::<Vec<_>>().join(" "),
        );
    }
    out
}

impl App {
    /// The documents a question reads whole (S126): System One's model chosen for it scores each
    /// document's summary, and the best [`WHOLE_MAX`] at or above [`WHOLE_LINE`] are read, within
    /// `budget` characters together. System One failing, or absent, reads none and says so; it never
    /// stops the question. With its choice switched off in `levers` (S097), none is read and nothing is
    /// said here: the run's "Switched off for this run" names it.
    pub(crate) async fn read_whole(
        &self,
        levers: &crate::Levers,
        store: &ProjectStore,
        project: &str,
        question: &str,
        routes: &Routes,
        budget: usize,
    ) -> Result<ReadWhole> {
        // A document whose file is gone answers nothing, so it is never read whole (S313, ADR 0073).
        let answering = cc_ingest::answering(store)?;
        let summaries: Vec<cc_extract::Summary> = cc_extract::summaries(store)
            .map_err(|e| AppError::Work(e.entry()))?
            .into_iter()
            .filter(|s| {
                s.problem.is_none() && !s.sentences.is_empty() && answering.contains(&s.doc_id)
            })
            .collect();
        if summaries.is_empty() {
            return Ok(ReadWhole::default());
        }
        // With System One's choice switched off (S097), none is read whole.
        if !levers.read_whole {
            return Ok(ReadWhole::default());
        }
        let Some(s1) = routes
            .decision_model(Some(project))
            .map(|s| s.for_task("read-whole"))
        else {
            return Ok(ReadWhole {
                docs: Vec::new(),
                note: Some(format!(
                    "No document was read whole: {}.",
                    routes.no_decision_model()
                )),
            });
        };
        let paths: BTreeMap<String, String> = cc_ingest::documents(store)?
            .into_iter()
            .map(|d| (d.id, d.path))
            .collect();
        let scored = match scored_documents(&s1, question, &summaries, &paths, None).await {
            Ok(scored) => scored,
            Err(message) => {
                return Ok(ReadWhole {
                    docs: Vec::new(),
                    note: Some(format!(
                        "No document was read whole: System One could not be asked ({message})."
                    )),
                });
            }
        };
        let mut lens = BTreeMap::new();
        for (doc, _, _) in &scored {
            let len = cc_ingest::parsed(store, doc)?.map_or(0, |p| p.text.chars().count());
            lens.insert(doc.clone(), len);
        }
        Ok(choose_whole(scored, &lens, budget))
    }

    /// The documents System One chooses for a question about a folder past one reading, given whole
    /// (S461): each document's summary scored as for reading whole, those at or above [`WHOLE_LINE`]
    /// taken, with any document that has no summary to judge it by, where together they fit `room`.
    /// None, and the question goes as before, where System One is not set up or not answering, the
    /// folder holds more than [`crate::direct::CHOSEN_MOST`] documents, or none is chosen or they do
    /// not all fit.
    /// Past `most` summaries, System One scores only the documents whose passages the question's own
    /// search (`once`) ranks first (S466): the rest are not scored, and are said so.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn chosen_whole(
        &self,
        store: &ProjectStore,
        project: &str,
        question: &str,
        routes: &Routes,
        room: usize,
        (levers, once, most): (&crate::Levers, &crate::searched::Searched, usize),
    ) -> Result<Option<crate::direct::Whole>> {
        // With no System One to score them, nothing is chosen: said before any document is read.
        let Some(s1) = routes
            .decision_model(Some(project))
            .map(|s| s.for_task("chosen-whole"))
        else {
            return Ok(None);
        };
        let answering = cc_ingest::answering(store)?;
        let mut summaries: Vec<cc_extract::Summary> = cc_extract::summaries(store)
            .map_err(|e| AppError::Work(e.entry()))?
            .into_iter()
            .filter(|s| {
                s.problem.is_none() && !s.sentences.is_empty() && answering.contains(&s.doc_id)
            })
            .collect();
        // Whether every document is judged from its card: a project mapped only fast.
        let only_cards = summaries.is_empty();
        // A document with no summary is judged from its card (S478, arc F1): its kind, title, date,
        // names, key phrases and key sentences, as the map made them by code, for its text as it
        // is. Under the deep map such a document is read with those chosen, as before.
        let texts: BTreeMap<String, String> = cc_ingest::folder_documents(store)?
            .into_iter()
            .map(|d| (d.id, d.sha256))
            .collect();
        let cards: BTreeMap<String, cc_extract::card::Kept> = match levers.deep_map {
            true => BTreeMap::new(),
            false => cc_extract::card::kept_cards(store)?
                .into_iter()
                .filter(|(id, k)| texts.get(id) == Some(&k.sha256))
                .collect(),
        };
        // As many as will be judged, counted before any document's text is read: none, or past
        // the most, and nothing is chosen.
        let judged = summaries.len()
            + answering
                .iter()
                .filter(|id| cards.contains_key(*id) && !summaries.iter().any(|s| &s.doc_id == *id))
                .count();
        if judged == 0 || judged > crate::direct::CHOSEN_MOST {
            return Ok(None);
        }
        // How many of the question's words each card's document holds in its best sentence (S482).
        let mut overlap: BTreeMap<String, usize> = BTreeMap::new();
        for id in &answering {
            if summaries.iter().any(|s| &s.doc_id == id) {
                continue;
            }
            if let Some(k) = cards.get(id) {
                // Led by the sentences that share the question's words (arc F1's refinement).
                let brief = match levers.question_cards {
                    true => match cc_ingest::parsed(store, id)? {
                        Some(p) => {
                            overlap.insert(
                                id.clone(),
                                cc_extract::card::question_overlap(&p.text, question),
                            );
                            k.card.brief_for(&p.text, question, SCORED_CHARS)
                        }
                        None => k.card.brief(SCORED_CHARS),
                    },
                    false => k.card.brief(SCORED_CHARS),
                };
                summaries.push(cc_extract::Summary {
                    doc_id: id.clone(),
                    sentences: brief
                        .lines()
                        .map(|l| cc_extract::SummarySentence {
                            text: l.to_string(),
                            start: 0,
                            end: 0,
                        })
                        .collect(),
                    dropped: 0,
                    problem: None,
                });
            }
        }
        // The documents whose cards name what the question names: a person, a date, a file or a key
        // phrase. They are ranked first, beside search.
        let asked = question.to_lowercase();
        let named: Vec<String> = answering
            .iter()
            .filter(|id| {
                cards.get(*id).is_some_and(|k| {
                    k.card
                        .handles()
                        .iter()
                        .any(|h| h.chars().count() >= 4 && names_whole(&asked, h))
                })
            })
            .cloned()
            .collect();
        if summaries.is_empty() || summaries.len() > crate::direct::CHOSEN_MOST {
            return Ok(None);
        }
        let summarised = summaries.len();
        // A document of the folder with no summary or card cannot be judged, so it is read with those
        // chosen, never left out unread: a summary the map could not write, or a document changed
        // since the fast map carded it, is no rare thing, and the chosen path searches nothing. A
        // page a research run kept is no document of the folder, and is left to search: forced into
        // every chosen set, it would crowd out what was chosen.
        let unjudged: Vec<String> = answering
            .iter()
            .filter(|id| texts.contains_key(*id) && !summaries.iter().any(|s| &s.doc_id == *id))
            .cloned()
            .collect();
        let paths: BTreeMap<String, String> = cc_ingest::documents(store)?
            .into_iter()
            .map(|d| (d.id, d.path))
            .collect();
        // Past `most`, code ranks the documents by their first passage in the question's search, by
        // words and meaning, and System One scores the first of them; one search finds nothing of
        // stays unscored. On the fast map a card is short, so more are scored (arc F1's refinement),
        // taken in turn from search's ranking and code's by the question's words (S482); not where a
        // deep map left summaries, whose cost was not measured so.
        let fast_cards = levers.question_cards && !levers.deep_map && only_cards;
        let most = match fast_cards {
            true => most.max(crate::direct::CARDS_SCORED_MOST),
            false => most,
        };
        if summarised > most {
            let hits =
                self.fused_passages_once(once, levers, store, &[], question, cc_tools::GATHER)?;
            let judged = |d: &str| summaries.iter().any(|s| s.doc_id == d);
            let mut by_search: Vec<&str> = Vec::new();
            for hit in &hits {
                let doc = hit.chunk.doc_id.as_str();
                if !by_search.contains(&doc) && judged(doc) {
                    by_search.push(doc);
                }
            }
            // Code's ranking: the most of the question's words in one sentence first, then search's
            // order; a document sharing none is left to search.
            let mut by_words: Vec<&str> = match fast_cards {
                true => overlap
                    .iter()
                    .filter(|(d, n)| **n > 0 && judged(d))
                    .map(|(d, _)| d.as_str())
                    .collect(),
                false => Vec::new(),
            };
            let place = |d: &str| by_search.iter().position(|x| *x == d).unwrap_or(usize::MAX);
            by_words.sort_by(|a, b| {
                overlap[*b]
                    .cmp(&overlap[*a])
                    .then(place(a).cmp(&place(b)))
                    .then(a.cmp(b))
            });
            let mut ranked: Vec<&str> = named
                .iter()
                .map(String::as_str)
                .filter(|d| judged(d))
                .take(most)
                .collect();
            let (mut s, mut w) = (by_search.iter(), by_words.iter());
            while ranked.len() < most {
                let next = [s.next(), w.next()];
                if next.iter().all(Option::is_none) {
                    break;
                }
                for doc in next.into_iter().flatten() {
                    if ranked.len() < most && !ranked.contains(doc) {
                        ranked.push(doc);
                    }
                }
            }
            let ranked: Vec<String> = ranked.into_iter().map(str::to_string).collect();
            summaries.retain(|s| ranked.contains(&s.doc_id));
        }
        let cut = levers.short_scores.then_some(SCORED_CHARS);
        let Ok(mut scored) = scored_documents(&s1, question, &summaries, &paths, cut).await else {
            return Ok(None);
        };
        scored.retain(|x| x.2 >= WHOLE_LINE);
        scored.sort_by(|a, b| b.2.total_cmp(&a.2));
        let mut best: Vec<String> = scored.into_iter().map(|x| x.0).collect();
        if best.is_empty() {
            return Ok(None);
        }
        best.extend(unjudged);
        let scored = (summaries.len() < summarised).then_some((summaries.len(), summarised));
        Ok(
            crate::direct::chosen(store, &best, room)?
                .map(|w| crate::direct::Whole { scored, ..w }),
        )
    }

    /// The material a question starts from (ADR 0061): each summary sentence, shown with the handle
    /// of the passage it rests on, so a claim citing it cites that passage; then the documents chosen
    /// to be read whole, passage by passage (S126); then the passages that full-text and meaning
    /// search find for the question.
    /// Search's first passages for a question, by words and meaning fused, `limit` of them; by words
    /// alone with search by meaning switched off in `levers` (S097).
    #[cfg(test)]
    pub(crate) fn fused_passages(
        &self,
        levers: &crate::Levers,
        store: &ProjectStore,
        drawn: &[cc_ingest::Drawn<'_>],
        question: &str,
        limit: usize,
    ) -> Result<Vec<cc_ingest::ChunkHit>> {
        let once = crate::searched::Searched::default();
        self.fused_passages_once(&once, levers, store, drawn, question, limit)
    }

    /// As [`Self::fused_passages`], from the one search `once` keeps for the question (S440): made
    /// here if it was not yet, as deep as the search tool shows, so the run's own search of the same
    /// words is cut from it too.
    pub(crate) fn fused_passages_once(
        &self,
        once: &crate::searched::Searched,
        levers: &crate::Levers,
        store: &ProjectStore,
        drawn: &[cc_ingest::Drawn<'_>],
        question: &str,
        limit: usize,
    ) -> Result<Vec<cc_ingest::ChunkHit>> {
        let (embedding, models) = self.embedding();
        let found = once.gathered(
            levers.meaning,
            &embedding,
            &models,
            store,
            drawn,
            question,
            cc_tools::GATHER.max(limit),
        )?;
        Ok(found.first(store, drawn, limit)?)
    }

    pub(crate) fn ask_material(
        &self,
        levers: &crate::Levers,
        store: &ProjectStore,
        drawn: &[cc_ingest::Drawn<'_>],
        question: &str,
        whole: &ReadWhole,
        passages: &[cc_ingest::ChunkHit],
    ) -> Result<(Vec<cc_core::Material>, StartedFrom)> {
        let docs = cc_ingest::documents(store)?;
        // A passage from a project drawn on is named under it (S158).
        let paths: BTreeMap<String, String> = cc_ingest::documents_across(store, drawn)?
            .into_iter()
            .map(|d| (d.id, d.path))
            .collect();
        let labels: BTreeMap<String, String> =
            docs.iter().map(|d| (d.id.clone(), d.label())).collect();
        let path = |id: &str| paths.get(id).cloned().unwrap_or_else(|| id.to_string());
        // A summary sentence is shown with its passage's own words, so a claim citing it rests on what
        // the model read, not on the paraphrase (S125).
        let mut texts: BTreeMap<String, Vec<char>> = BTreeMap::new();
        let mut passage = |doc: &str, start: usize, end: usize| -> Result<String> {
            if !texts.contains_key(doc) {
                let t = cc_ingest::parsed_across(store, drawn, doc)?
                    .map(|p| p.text)
                    .unwrap_or_default();
                texts.insert(doc.to_string(), t.chars().collect());
            }
            let t = &texts[doc];
            let words: String = t[start.min(t.len())..end.min(t.len())].iter().collect();
            Ok(words.split_whitespace().collect::<Vec<_>>().join(" "))
        };
        let mut material = Vec::new();
        let mut started = StartedFrom::default();
        // With the summaries off in `levers` (S097), the question starts without any.
        let summaries_on = levers.summaries;
        // What matters across the whole project first, then across each folder (S128).
        let mut folders =
            cc_extract::folder_summaries(store).map_err(|e| AppError::Work(e.entry()))?;
        folders.sort_by_key(|f| (!f.folder.is_empty(), f.folder.clone()));
        folders.retain(|_| summaries_on);
        // A document whose file is gone answers nothing (S313, ADR 0073): neither its summary nor a
        // folder's sentence resting on any passage of it starts a question. Its text stays, so a
        // passage of it already cited still opens.
        let answering = cc_ingest::answering(store)?;
        for f in folders.iter().filter(|f| f.problem.is_none()) {
            let given = material.len();
            let whose = if f.folder.is_empty() {
                "the whole project".to_string()
            } else {
                format!("the folder {}", f.folder)
            };
            for x in &f.sentences {
                let Some((doc, start, end)) = x.spans.first() else {
                    continue;
                };
                if !x.spans.iter().all(|(d, _, _)| answering.contains(d)) {
                    continue;
                }
                material.push(cc_core::Material {
                    kind: HandleKind::Evidence,
                    key: span(doc, *start, *end),
                    text: format!(
                        "{} (summary of {whose}) Its passage: \"{}\"",
                        x.text,
                        passage(doc, *start, *end)?
                    ),
                });
            }
            if material.len() > given {
                match f.folder.is_empty() {
                    true => started.project = true,
                    false => started.folders += 1,
                }
            }
        }
        for s in cc_extract::summaries(store).map_err(|e| AppError::Work(e.entry()))? {
            if !summaries_on
                || s.problem.is_some()
                || s.sentences.is_empty()
                || !answering.contains(&s.doc_id)
            {
                continue;
            }
            started.summaries += 1;
            for (i, x) in s.sentences.iter().enumerate() {
                started.sentences += 1;
                // The first sentence names the document with its own date and status.
                let whose = match i {
                    0 => labels
                        .get(&s.doc_id)
                        .cloned()
                        .unwrap_or_else(|| path(&s.doc_id)),
                    _ => path(&s.doc_id),
                };
                material.push(cc_core::Material {
                    kind: HandleKind::Evidence,
                    key: span(&s.doc_id, x.start, x.end),
                    text: format!(
                        "{} (summary of {whose}) Its passage: \"{}\"",
                        x.text,
                        passage(&s.doc_id, x.start, x.end)?
                    ),
                });
            }
        }
        for (doc, p, _) in &whole.docs {
            for c in cc_ingest::chunks(store, doc)? {
                material.push(cc_core::Material {
                    kind: HandleKind::Evidence,
                    key: span(&c.doc_id, c.start, c.end),
                    text: format!("{} ({p}, read whole)", c.text),
                });
            }
            started.whole.push(p.clone());
        }
        started.whole_note = whole.note.clone();
        for h in passages.iter().take(ASK_PASSAGES).cloned() {
            let key = span(&h.chunk.doc_id, h.chunk.start, h.chunk.end);
            if material.iter().any(|m| m.key == key) {
                continue;
            }
            started.passages += 1;
            material.push(cc_core::Material {
                kind: HandleKind::Evidence,
                key,
                // The passage's section, so a requirement is read with its heading (S146).
                text: match &h.chunk.heading {
                    Some(under) => {
                        format!(
                            "{} ({}, under {under})",
                            h.chunk.text,
                            path(&h.chunk.doc_id)
                        )
                    }
                    None => format!("{} ({})", h.chunk.text, path(&h.chunk.doc_id)),
                },
            });
        }
        // The graph around the things the question names in this project (S126), up to the same share.
        let room = (material.len() / DRAWN_SHARE).max(DRAWN_LEAST);
        match graph_around(store, &answering, question, &|doc| doc.to_string(), &path) {
            Ok((quoted, things)) => {
                started.graph_things = things;
                for m in quoted.into_iter().take(room) {
                    if !material.iter().any(|x| x.key == m.key) {
                        started.graph_quotes += 1;
                        material.push(m);
                    }
                }
            }
            Err(_) => started.graph_unread = true,
        }
        // What each project drawn on knows about the question, up to a share of the starting material (S171).
        let room = (material.len() / DRAWN_SHARE).max(DRAWN_LEAST);
        for d in drawn {
            let (items, from) = drawn_knows(d, question, room, &path);
            for m in items {
                if !material.iter().any(|x| x.key == m.key) {
                    material.push(m);
                }
            }
            started.drawn.push(from);
        }
        Ok((material, started))
    }
}

/// The things `question` names in a project's graph, each with links quoted from their evidence (or its own
/// evidence when it has no link), and how many things: the asking project's (S126) and each drawn on (S171).
/// `doc_of` keys a document as the run cites it; `named` names a document's key as a quote ends.
/// Only evidence in a document `answering` holds is quoted: one whose file is gone keeps its evidence
/// until the next extraction takes it back (S306).
pub(crate) fn graph_around(
    store: &ProjectStore,
    answering: &std::collections::BTreeSet<String>,
    question: &str,
    doc_of: &dyn Fn(&str) -> String,
    named: &dyn Fn(&str) -> String,
) -> std::result::Result<(Vec<cc_core::Material>, usize), cc_graph::GraphError> {
    let g = Graph::new(store)?;
    let mut quoted = Vec::new();
    let mut things = 0;
    for node in g.named_in(question, DRAWN_THINGS)? {
        things += 1;
        let near = g.neighbourhood(&node.id, &[], DRAWN_LINKS)?;
        let mut said = false;
        for n in &near.items {
            let (a, b) = match n.direction {
                cc_graph::Direction::Out => (&node.name, &n.node.name),
                cc_graph::Direction::In => (&n.node.name, &node.name),
            };
            let ev = g.evidence(&cc_graph::EvidenceOf::Ids(n.edge.evidence_ids.clone()))?;
            if let Some(ev) = ev.into_iter().find(|e| answering.contains(&e.doc_id)) {
                let doc = doc_of(&ev.doc_id);
                quoted.push(cc_core::Material {
                    kind: HandleKind::Evidence,
                    key: span(&doc, ev.start, ev.end),
                    text: format!(
                        "{a} --{}--> {b}: \"{}\" ({})",
                        n.edge.kind,
                        ev.snippet,
                        named(&doc)
                    ),
                });
                said = true;
            }
        }
        // A thing with no link quoted is shown by its own evidence.
        if !said
            && let Some(ev) = g
                .evidence(&cc_graph::EvidenceOf::Node(node.id.clone()))?
                .into_iter()
                .find(|e| answering.contains(&e.doc_id))
        {
            let doc = doc_of(&ev.doc_id);
            quoted.push(cc_core::Material {
                kind: HandleKind::Evidence,
                key: span(&doc, ev.start, ev.end),
                text: format!("{}: \"{}\" ({})", node.name, ev.snippet, named(&doc)),
            });
        }
    }
    Ok((quoted, things))
}

/// The share of the starting material each project drawn on may add (a quarter), and the least it may.
const DRAWN_SHARE: usize = 4;
pub(crate) const DRAWN_LEAST: usize = 6;
/// The things a question names that a project drawn on is asked about, the links quoted for each, and its
/// Wiki pages.
const DRAWN_THINGS: usize = 4;
const DRAWN_LINKS: usize = 4;
const DRAWN_PAGES: usize = 2;

/// What the run started from out of one project drawn on (S171), for "How this answer was made".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FromDrawn {
    pub project: String,
    pub things: usize,
    pub quotes: usize,
    pub pages: usize,
    /// What could not be read, and was passed over: "its graph", "its Wiki".
    pub passed_over: Vec<&'static str>,
}

/// What a project drawn on knows about the question (S171): the things the question names, resolved in its
/// own graph, each with links quoted from their evidence; and its Wiki pages searched for the question, the
/// harness's own record of its work never among them (S098). Only what its own map holds is read: nothing is
/// mapped, extracted or summarised for it, and no model is called.
/// At most `room` items; a part that cannot be read is passed over and said.
pub(crate) fn drawn_knows(
    d: &cc_ingest::Drawn<'_>,
    question: &str,
    room: usize,
    path: &dyn Fn(&str) -> String,
) -> (Vec<cc_core::Material>, FromDrawn) {
    let mut from = FromDrawn {
        project: d.name.to_string(),
        ..FromDrawn::default()
    };
    let mut out: Vec<cc_core::Material> = Vec::new();
    let graph = cc_ingest::answering(d.store).map(|answering| {
        graph_around(
            d.store,
            &answering,
            question,
            &|doc| cc_ingest::qualify(d.id, doc),
            &|doc| format!("{} › {}", d.name, path(doc)),
        )
    });
    match graph {
        Ok(Ok((quoted, things))) => {
            from.things = things;
            for m in quoted.into_iter().take(room) {
                from.quotes += 1;
                out.push(m);
            }
        }
        Ok(Err(_)) | Err(_) => from.passed_over.push("its graph"),
    }
    // Never its harness's own pages: what one project's run dropped is not another's orientation (S098).
    match cc_codex::Codex::new(d.store).and_then(|c| c.search_for_runs(question, DRAWN_PAGES)) {
        Ok(hits) => {
            for h in hits.into_iter().take(room.saturating_sub(out.len())) {
                from.pages += 1;
                out.push(cc_core::Material {
                    kind: HandleKind::Page,
                    key: cc_ingest::qualify(d.id, &h.path),
                    text: format!("{} (a Wiki page of {}): {}", h.title, d.name, h.snippet),
                });
            }
        }
        Err(_) => from.passed_over.push("its Wiki"),
    }
    (out, from)
}

/// A chat turn as the window shows its answer once its claims are checked (S318): the claims left, each in
/// the words it is shown with, its mark when it has one and each of its references not verified (S314),
/// with its own handles; and the caveats the checks `made`, among them those of the claims `withdrawn`
/// by their places among the turn's claims, after the turn's own. None when the turn does not hold as
/// many claims as the answer shows plus those `withdrawn`, or a place in `withdrawn` is past its claims;
/// the claims themselves are not compared.
fn checked_turn(
    kept: &cc_core::PastTurn,
    withdrawn: &[usize],
    shown: &[CitedClaim],
    made: &[String],
) -> Option<cc_core::PastTurn> {
    if kept.claims.len() != shown.len() + withdrawn.len()
        || withdrawn.iter().any(|n| *n >= kept.claims.len())
    {
        return None;
    }
    let left = kept
        .claims
        .iter()
        .enumerate()
        .filter(|(n, _)| !withdrawn.contains(n))
        .map(|(_, c)| c);
    Some(cc_core::PastTurn {
        task: kept.task.clone(),
        claims: left
            .zip(shown)
            .map(|(c, s)| cc_core::Claim {
                text: s
                    .support
                    .iter()
                    .chain(&s.open)
                    .chain(&s.references)
                    .fold(s.text.clone(), |text, mark| format!("{text} ({mark})")),
                cites: c.cites.clone(),
            })
            .collect(),
        caveats: kept.caveats.iter().chain(made).cloned().collect(),
        bound_to: kept.bound_to.clone(),
    })
}

/// What is said beside an answer whose turn's copy in the chat could not be updated with its check.
const NOT_KEPT_AS_CHECKED: &str = "This turn's copy in the chat could not be updated with the check, so a later turn may be given its claims as they were before it.";

/// Updates the chat's copy of the turn `t` to its answer as checked (S318) and keeps it through `keep`.
/// The caveat to say beside the answer when it could not be, None when it was kept. A copy that does not
/// hold the claims the answer shows is left as it was, and said so, as one that could not be kept is.
pub(crate) fn keep_checked(
    t: &mut cc_core::ChatTurn,
    withdrawn: &[usize],
    shown: &[CitedClaim],
    made: &[String],
    keep: impl FnOnce(&cc_core::ChatTurn) -> Result<()>,
) -> Option<String> {
    let Some(as_checked) = checked_turn(&t.turn, withdrawn, shown, made) else {
        return Some(NOT_KEPT_AS_CHECKED.to_string());
    };
    t.turn = as_checked;
    keep(t)
        .err()
        .map(|e| format!("{NOT_KEPT_AS_CHECKED} {}", e.entry().message))
}

pub(crate) fn resolve(
    store: &ProjectStore,
    drawn: &[cc_ingest::Drawn<'_>],
    book: &HandleBook,
    delivery: &Delivery,
) -> Result<Vec<CitedClaim>> {
    let graph = Graph::new(store).map_err(graph_error)?;
    // A document from a project drawn on is named under it: "Company project › sales/case-studies.md";
    // one of the project's own is named under its folder when the project has more than one (S160).
    let own = crate::folders::folders(store)?;
    // The person's draft is never a source: a span of it is no citation (S168).
    let left_out = cc_ingest::left_out(store)?;
    let paths: BTreeMap<String, String> = cc_ingest::documents_across(store, drawn)?
        .into_iter()
        .map(|d| {
            // A page read from the web is in no folder: it is named by its address alone (S080).
            let path = match cc_ingest::unqualify(&d.id).0 {
                None if d.fetched.is_none() => crate::folders::shown_path(&own, &d.path),
                _ => d.path,
            };
            (d.id, path)
        })
        .collect();
    let mut numbers: BTreeMap<(String, usize, usize), usize> = BTreeMap::new();
    let mut out = Vec::new();
    for claim in delivery.claims() {
        let mut citations: Vec<Citation> = Vec::new();
        for cite in &claim.cites {
            let Some((kind, key)) = book.resolve(cite) else {
                continue;
            };
            // A node, link or quote from a project drawn on is read in its graph, and its evidence's
            // documents qualified with it (S158); a span reads from whichever file holds it.
            let (from, key) = match kind {
                HandleKind::Evidence if key.starts_with("span:") => (None, key.to_string()),
                _ => cc_ingest::unqualify_key(key),
            };
            let key = key.as_str();
            let theirs = match from {
                Some(p) => match drawn.iter().find(|d| d.id == p) {
                    Some(d) => Some((p, Graph::new(d.store).map_err(graph_error)?)),
                    None => continue,
                },
                None => None,
            };
            let g = theirs.as_ref().map_or(&graph, |(_, g)| g);
            let mut spans: Vec<cc_graph::Evidence> = match kind {
                HandleKind::Evidence => match span_key(key) {
                    Some((doc_id, start, end)) => span_of(store, drawn, doc_id, start, end)?
                        .into_iter()
                        .collect(),
                    None => g
                        .evidence(&EvidenceOf::Ids(vec![key.to_string()]))
                        .map_err(graph_error)?,
                },
                HandleKind::Node => g
                    .evidence(&EvidenceOf::Node(NodeId::from_stored(key)))
                    .map_err(graph_error)?
                    .into_iter()
                    .take(SPANS_PER_NODE)
                    .collect(),
                HandleKind::Edge => {
                    let mut parts = key.splitn(3, '|');
                    match (parts.next(), parts.next(), parts.next()) {
                        (Some(f), Some(k), Some(t)) => g
                            .evidence(&EvidenceOf::Edge {
                                from: NodeId::from_stored(f),
                                kind: k.to_string(),
                                to: NodeId::from_stored(t),
                            })
                            .map_err(graph_error)?,
                        _ => continue,
                    }
                }
                // A page orients and a command's output shows a change worked: neither has a span.
                HandleKind::Page | HandleKind::Output => continue,
            };
            if let Some((p, _)) = &theirs {
                for ev in &mut spans {
                    ev.doc_id = cc_ingest::qualify(p, &ev.doc_id);
                }
            }
            for ev in spans
                .into_iter()
                .filter(|ev| !left_out.contains(&ev.doc_id))
                .take(SPANS_PER_CITE)
            {
                let next = numbers.len() + 1;
                let number = *numbers
                    .entry((ev.doc_id.clone(), ev.start, ev.end))
                    .or_insert(next);
                if citations.iter().any(|c| c.number == number) {
                    continue;
                }
                citations.push(Citation {
                    number,
                    handle: cite.to_string(),
                    document: paths.get(&ev.doc_id).cloned().unwrap_or_default(),
                    doc_id: ev.doc_id,
                    start: ev.start,
                    end: ev.end,
                    snippet: ev.snippet,
                    place: None,
                });
            }
        }
        out.push(CitedClaim {
            text: claim.text.clone(),
            citations,
            support: None,
            open: None,
            references: Vec::new(),
        });
    }
    Ok(out)
}

/// Rebuilds the project's harness page, `harness/index.md`, from its own work graph (S098): the same
/// rows give the same bytes, and a rebuild that changes nothing leaves the page as it was.
pub(crate) fn write_harness_page(store: &ProjectStore, run: &str) -> Result<()> {
    let rows = crate::work_graph::harness_rows(store).map_err(graph_error)?;
    Codex::new(store)
        .map_err(codex_error)?
        .at(crate::utc_now_iso())
        .write_harness(&rows, run)
        .map_err(codex_error)?;
    Ok(())
}

/// A delivered answer kept in the project's store, by its run (S166).
pub(crate) fn answer_in(store: &ProjectStore, run: &str) -> Result<Option<AnswerReport>> {
    store.migrate(crate::MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT answer FROM answer WHERE run = ?1",
        &[Val::from(run.to_string())],
    )?;
    Ok(rows
        .first()
        .and_then(|r| r.text(0).ok())
        .and_then(|t| serde_json::from_str(t).ok()))
}

#[cfg(test)]
pub(crate) fn save_last_answer(store: &ProjectStore, report: &AnswerReport) -> Result<()> {
    save_answer(store, report, true)
}

/// Keeps a delivered answer by its run, and as the project's last answer when `last`: a probe's answer
/// is kept by its run alone, so it never takes the place of the answer the person was given (S101).
pub(crate) fn save_answer(store: &ProjectStore, report: &AnswerReport, last: bool) -> Result<()> {
    let json = serde_json::to_string(report).map_err(|e| {
        AppError::Work(Entry::new(
            "app/answer-not-saved",
            format!("The answer could not be saved ({e})."),
            "Ask again.",
        ))
    })?;
    if last {
        store.db().exec(
            "INSERT INTO last_answer (id, run, answer, saved_at) VALUES (1, ?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET run = excluded.run, answer = excluded.answer, saved_at = excluded.saved_at",
            &[
                Val::from(report.run.clone()),
                Val::from(json.clone()),
                Val::Int(i64::try_from(now_secs()).unwrap_or(0)),
            ],
        )?;
    }
    // Kept by its run too, so it can be put into the Working Document later in the thread (S166).
    store.db().exec(
        "INSERT INTO answer (run, answer, saved_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(run) DO UPDATE SET answer = excluded.answer, saved_at = excluded.saved_at",
        &[
            Val::from(report.run.clone()),
            Val::from(json),
            Val::Int(i64::try_from(now_secs()).unwrap_or(0)),
        ],
    )?;
    Ok(())
}

/// Performs a run's effects: model calls through the routed models, read tools over the project's
/// store, a web search through the gateway on the person's engines (S079), a web page read through it
/// and kept in the project (S080), a file of the Working Folder read or written where the run was
/// offered the file tools, each write kept so it can be undone (S070), a command run in the Working
/// Folder inside the sandbox where the run was offered the command tool (S071), and step records into
/// the project's file, each also kept in its work graph (S029). A class (c)
/// call is asked in the shell's native dialog when it gave one (S067), and so is a write that would
/// overwrite or delete a file of the person's; any other tool that needs an
/// approval stops the run, its ask kept as nobody there to answer.
pub(crate) struct AppPerformer {
    /// Where each step's time goes (S449).
    pub(crate) spans: std::sync::Arc<crate::spans::Spans>,
    pub(crate) store: Mutex<ProjectStore>,
    /// The projects the asking one draws on, read only (S158).
    pub(crate) drawn: Mutex<Vec<DrawnFile>>,
    pub(crate) routes: Routes,
    pub(crate) project: String,
    pub(crate) run: String,
    /// The System One decision model, when a host holds one the app may use.
    pub(crate) system_one: Option<OllamaSystemOne>,
    /// The route step's decision, and whether the run worked as the kind it chose, kept for the
    /// answer's "how it was made".
    pub(crate) routed: Mutex<Option<(Decision, Took)>>,
    /// What the run searches the web with, when `web_search` was offered to it (S079).
    pub(crate) web: Option<crate::search::WebSearch>,
    /// What the run reads web pages with, when `read_page` was offered to it (S080).
    pub(crate) pages: Option<crate::pages::PageReading>,
    /// What the run runs commands with, when `run_command` was offered to it (S071).
    pub(crate) commands: Option<crate::commands::Commands>,
    /// The app's approvals, which check each asking tool's approval once before it runs.
    pub(crate) approvals: std::sync::Arc<Mutex<Approvals>>,
    /// The offered tools whose class asks.
    pub(crate) asking: std::collections::BTreeSet<String>,
    /// The shell's native dialog and the run's class (c) tools, which run only on its yes (S067).
    pub(crate) dialog: crate::confirm::Dialog,
    /// The app's embedding model and where its files are, so a search finds by meaning too.
    pub(crate) embedding: (crate::Embedding, std::path::PathBuf),
    /// The levers the run was asked with (S097): search by meaning and System One's reordering of
    /// `search_project` follow them.
    pub(crate) levers: crate::Levers,
    /// What the question has embedded and searched already, so the run's own search of the same
    /// words does neither again (S440).
    pub(crate) asked_once: crate::searched::Searched,
    /// The part reader's hosts' slots, in the order of [`Routes::spread`] (S013).
    pub(crate) readers: HostSlots,
    /// The hosts lost in this run, by id: each later call goes past them (S014). A host whose name
    /// was not found keeps that name, for the step to say so rather than that it stopped answering (S131).
    pub(crate) lost: Mutex<BTreeMap<String, Option<String>>>,
    /// The run's work graph, written as its effects are performed (S029).
    pub(crate) work: crate::work_graph::Recorder,
}

/// Calls in flight on each of a role's hosts, none past the slots its host measured: a call takes the
/// least busy host with a slot free, the role's own route first when they are even, and waits while every
/// slot is taken (S013).
#[derive(Default)]
pub(crate) struct HostSlots {
    slots: Vec<u32>,
    state: Mutex<SlotState>,
}

/// Calls in flight on each host, the hosts that stopped answering, and the calls waiting for a slot.
#[derive(Default)]
struct SlotState {
    busy: Vec<u32>,
    lost: Vec<bool>,
    waiting: Vec<std::task::Waker>,
}

impl HostSlots {
    pub(crate) fn new(slots: Vec<u32>) -> Self {
        let slots: Vec<u32> = slots.into_iter().map(|n| n.max(1)).collect();
        HostSlots {
            state: Mutex::new(SlotState {
                busy: vec![0; slots.len()],
                lost: vec![false; slots.len()],
                waiting: Vec::new(),
            }),
            slots,
        }
    }

    /// The host stopped answering: no call is given its slots again in this run (S014).
    pub(crate) fn lose(&self, host: usize) {
        let waiting = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(l) = state.lost.get_mut(host) {
                *l = true;
            }
            std::mem::take(&mut state.waiting)
        };
        for w in waiting {
            w.wake();
        }
    }

    /// The slots of each host a role's work spreads across, as each measured them; one where unmeasured.
    pub(crate) fn of(routes: &Routes, role: Role) -> Self {
        HostSlots::new(
            routes
                .spread(role)
                .iter()
                .map(|r| r.abilities.as_ref().map_or(1, |a| a.parallel_slots))
                .collect(),
        )
    }

    /// The slots of every host together.
    pub(crate) fn total(&self) -> usize {
        self.slots.iter().map(|&n| n as usize).sum()
    }

    /// A slot on the least busy answering host with one free, by its place in the spread; given back when
    /// dropped. None once every host has stopped answering.
    pub(crate) async fn take(&self) -> Option<SlotTaken<'_>> {
        let host = futures_util::future::poll_fn(|cx| {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if state.lost.iter().all(|&l| l) {
                return std::task::Poll::Ready(None);
            }
            let (busy, lost) = (&state.busy, &state.lost);
            let free = (0..self.slots.len())
                .filter(|&i| !lost[i] && busy[i] < self.slots[i])
                .min_by(|&a, &b| (busy[a] * self.slots[b]).cmp(&(busy[b] * self.slots[a])));
            match free {
                Some(i) => {
                    state.busy[i] += 1;
                    std::task::Poll::Ready(Some(i))
                }
                None => {
                    state.waiting.push(cx.waker().clone());
                    std::task::Poll::Pending
                }
            }
        })
        .await?;
        Some(SlotTaken { slots: self, host })
    }
}

/// A slot taken on one host of a spread, given back when dropped, whether its call finished, failed or
/// was abandoned.
pub(crate) struct SlotTaken<'a> {
    slots: &'a HostSlots,
    pub(crate) host: usize,
}

impl Drop for SlotTaken<'_> {
    fn drop(&mut self) {
        let waiting = {
            let mut state = self.slots.state.lock().unwrap_or_else(|p| p.into_inner());
            state.busy[self.host] = state.busy[self.host].saturating_sub(1);
            std::mem::take(&mut state.waiting)
        };
        for w in waiting {
            w.wake();
        }
    }
}

/// A model call on its host, kept in the work graph if it is dropped before it ends: abandoned by the
/// host, as a sub-run's call still streaming past its share is (S032), or by a cancelled run. Its model
/// and host go on the step it is for, with one call, its time and its tokens at three characters a token
/// of what it was asked and what it streamed, as a share is counted: its host never said.
struct InFlight<'a> {
    performer: &'a AppPerformer,
    role: cc_core::Role,
    model: &'a str,
    host: &'a str,
    /// The characters it was asked: system, prompt and schema.
    asked: usize,
    streamed: &'a std::sync::atomic::AtomicUsize,
    started: std::time::Instant,
    /// It ended, whole or failed: what it cost is kept, or not, where it ended.
    ended: bool,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        let chars = self
            .asked
            .saturating_add(self.streamed.load(std::sync::atomic::Ordering::Relaxed));
        let meter = Meter {
            calls: 1,
            tokens: u64::try_from(chars.div_ceil(3)).unwrap_or(u64::MAX),
            millis: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            cached: 0,
            cached_tokens: 0,
        };
        let p = self.performer;
        p.with_store(|store, _| p.work.model(store, self.role, self.model, self.host, meter));
    }
}

/// The effort the writer thinks at, where it thinks (S459): low, unless the host's own is asked for.
/// Its other calls keep the host's.
pub(crate) fn writer_effort(
    think: bool,
    purpose: cc_core::ModelPurpose,
    write_think: crate::WriteThink,
) -> Option<cc_models::Effort> {
    use cc_core::ModelPurpose as P;
    match (think, purpose, write_think) {
        (
            true,
            P::Write | P::Investigate | P::Repair,
            crate::WriteThink::Judged | crate::WriteThink::Low,
        ) => Some(cc_models::Effort::Low),
        _ => None,
    }
}

impl AppPerformer {
    /// The run's System One, its calls traced as `purpose` (S418): a look-up's rerank, a web
    /// search's, whether a file is asked for.
    fn labelled(&self, purpose: &str) -> Option<OllamaSystemOne> {
        self.system_one.clone().map(|s| s.for_task(purpose))
    }

    /// One model call on one routed host: its reply's text and what it cost.
    async fn call_on(
        &self,
        routed: &Routed,
        call: &ModelCall,
        tokens: TokenSink<'_>,
    ) -> std::result::Result<(String, Meter), ModelsError> {
        let req = ChatRequest {
            purpose: chat_purpose(call.purpose),
            model: routed.model.clone(),
            system: Some(call.system.clone()),
            messages: vec![ChatMessage::user(call.prompt.clone())],
            format: call.schema.clone(),
            // A short answer from material judged enough is written without thinking (S434).
            think: call.purpose != cc_core::ModelPurpose::WriteShort
                && routed.abilities.as_ref().is_some_and(|a| a.think),
            // The call's room, so a reply keeps its whole cap after a long prompt (S325). A host
            // that loads at the size asked (Ollama) is asked for what it was before.
            num_ctx: routed.room(),
            max_reply: None,
        };
        let client = routed
            .client
            .clone()
            .for_project(Some(self.project.clone()));
        // Timed call by call when `harness ask --timing` turned timing on (S237).
        let mut timed = crate::timing::started(
            &format!("{:?}", call.role),
            &routed.model,
            &routed.address,
            req.think,
            &call.system,
            call.schema.as_ref(),
            &call.prompt,
        );
        // Only where the host's server takes the effort, as it was measured; else its own stands.
        let takes = |e: cc_models::Effort| {
            routed
                .abilities
                .as_ref()
                .and_then(|a| a.efforts.as_ref())
                .is_none_or(|t| t.iter().any(|k| k == e.key()))
        };
        let client = match writer_effort(req.think, call.purpose, self.levers.write_think)
            .filter(|e| takes(*e))
        {
            Some(effort) => client.with_effort(effort),
            None => client,
        };
        let mut stream = client.chat(&req).await?;
        let (mut text, mut meter) = (String::new(), Meter::default());
        while let Some(frame) = stream.next().await {
            match frame? {
                ChatFrame::Token(t) => tokens(Streamed::Text(&t)),
                ChatFrame::Thinking(t) => tokens(Streamed::Thinking(&t)),
                ChatFrame::Done { text: t, usage } => {
                    if let Some(timed) = timed.take() {
                        timed.done(Some(&usage));
                    }
                    // What the call was sent, kept with the run's result (S458).
                    self.spans.sent(
                        sent_for(call.purpose),
                        call.system.chars().count()
                            + call.prompt.chars().count()
                            + call
                                .schema
                                .as_ref()
                                .map_or(0, |s| s.to_string().chars().count()),
                        &usage,
                    );
                    text = t;
                    let spent = u64::from(usage.tokens_in) + u64::from(usage.tokens_out);
                    meter = Meter {
                        calls: 1,
                        tokens: spent,
                        millis: usage.total_ms,
                        cached: u32::from(usage.cached),
                        cached_tokens: if usage.cached { spent } else { 0 },
                    };
                }
            }
        }
        Ok((text, meter))
    }

    /// The project's Working Folder, where the file tools work (S070): only for a run that was
    /// offered them, which a run offered `write_file` was.
    fn files_root(&self, tool: &str) -> std::result::Result<std::path::PathBuf, Failure> {
        if !self.asking.contains(cc_tools::WRITE_FILE) {
            return Err(corrected(cc_tools::ToolError::UnknownTool {
                name: tool.to_string(),
            }));
        }
        self.with_store(|store, _| crate::folders::working_folder(store))
            .map_err(|e| failure(&e))?
            .ok_or_else(|| {
                Failure::from(Entry::new(
                    "tools/no-project-folder",
                    "This project has no Working Folder for the file tools to work in.",
                    "Add a folder to the project, then ask again.",
                ))
            })
    }

    /// What a `write_file` call would do now, and whether the file it names is the agent's own; none
    /// when the call cannot be taken.
    fn planned_write(&self, call: &ToolCall) -> Option<(cc_tools::PlannedWrite, bool)> {
        let root = self.files_root(&call.name).ok()?;
        let planned = cc_tools::plan_file_write(&root, call).ok()?;
        let own = self.with_store(|store, _| crate::changes::is_own(store, &planned.file));
        Some((planned, own))
    }

    /// Why the rules ask a `run_command` call as class (c), in the dialog (S072): it could destroy or
    /// send data, as the project's folder is now. None for any other call, and for a command that
    /// cannot be run as it is asked, which is never put to the person.
    fn raised_command(&self, call: &ToolCall) -> Option<cc_tools::Destructive> {
        if call.name != cc_tools::RUN_COMMAND {
            return None;
        }
        self.planned_command(call)
            .ok()
            .and_then(|(planned, _)| planned.destructive)
    }

    /// Whether `call` runs only on the person's signed yes: a tool the run was offered at a class
    /// that asks, but for a command known only to read, which is class (a) and never asked (S071).
    fn asks(&self, call: &ToolCall) -> bool {
        self.asking.contains(&call.name) && !cc_tools::read_only_command(call)
    }

    /// What a `run_command` call would run (S071), in the project's Working Folder: only for a run
    /// that was offered the tool. A call it cannot take is the model's to correct.
    fn planned_command(
        &self,
        call: &ToolCall,
    ) -> std::result::Result<(cc_tools::PlannedCommand, std::path::PathBuf), Failure> {
        if self.commands.is_none() {
            return Err(corrected(cc_tools::ToolError::UnknownTool {
                name: call.name.clone(),
            }));
        }
        let root = self
            .with_store(|store, _| crate::folders::working_folder(store))
            .map_err(|e| failure(&e))?
            .ok_or_else(|| {
                Failure::from(Entry::new(
                    "tools/no-project-folder",
                    "This project has no Working Folder for a command to run in.",
                    "Add a folder to the project, then ask again.",
                ))
            })?;
        let planned = cc_tools::plan_command(&root, call).map_err(corrected)?;
        Ok((planned, root))
    }

    /// One command (S071), run in the Working Folder inside the sandbox: under the read-only policy
    /// when it is a command known only to read, else under the project command policy, on the yes
    /// [`Performer::tool`] checked. What it wrote comes back capped, with its exit code. It runs on
    /// a thread of its own while this waits, and is stopped when the run is.
    async fn run_command(&self, call: &ToolCall) -> std::result::Result<ToolResult, Failure> {
        let (planned, root) = self.planned_command(call)?;
        match &self.commands {
            Some(commands) => commands.run(call.id, &planned, &root).await,
            None => Err(corrected(cc_tools::ToolError::UnknownTool {
                name: call.name.clone(),
            })),
        }
    }

    /// One file read (S070): a file of the Working Folder, a page of its text at a time.
    fn read_file(&self, call: &ToolCall) -> std::result::Result<ToolResult, Failure> {
        let root = self.files_root(&call.name)?;
        cc_tools::read_file(&root, call).map_err(corrected)
    }

    /// Why a change to `files` is not put to the person, when it is not (S340): one of them was
    /// refused earlier in this run, or the task asked for no file. Only where someone is present: a
    /// run on a signed allowlist is answered by its list, as before.
    async fn not_to_be_asked(&self, files: &[String]) -> Option<String> {
        if !self.dialog.attended() {
            return None;
        }
        if let Some(file) = self.dialog.refused_before(files) {
            return Some(format!(
                "a change to {file} was not allowed earlier in this task, and is not asked for again. Deliver the result without it, and say the file was not changed"
            ));
        }
        match self.file_asked_for().await {
            Some(false) => Some(
                "the task did not ask for a file to be made or changed. Deliver the result as the answer or the text that was asked for, and make no file"
                    .to_string(),
            ),
            _ => None,
        }
    }

    /// Whether the task, as the person put it, asks for a file to be made or changed (S340): System
    /// One's yes or no, asked once a run. None when there is no decision model or it did not answer:
    /// the person is then asked, as before.
    async fn file_asked_for(&self) -> Option<bool> {
        Some(self.how_sure_a_file_is_asked_for().await? >= FILE_NOT_ASKED_BELOW)
    }

    /// How sure System One is that the task asks for a file to be made or changed, judged once a run.
    async fn how_sure_a_file_is_asked_for(&self) -> Option<f64> {
        if let Some(judged) = self.dialog.file_asked() {
            return judged;
        }
        let judged = match (self.labelled("file-asked"), self.dialog.task()) {
            (Some(s1), Some(task)) => how_sure_a_file_is_asked_for(Some(&s1), task).await,
            _ => None,
        };
        self.dialog.keep_file_asked(judged);
        judged
    }

    /// Whether the person's own words in the task are the yes for a change to the file at `shown`
    /// (ADR 0132, S402): code binds it, when a clause names exactly that file and ties a change to it,
    /// and no sentence naming it is a question or holds a negation, a condition or an ask for leave
    /// ([`crate::named`]). System One may withhold it, never give it. Not with nobody at the window,
    /// and not the parked way: a task that only mentions a file, to read it or ask about it, or whose
    /// words code cannot bind, changes nothing unasked.
    async fn asked_for_in_the_task(&self, shown: &str) -> bool {
        if !self.dialog.asks_about_files() {
            return false;
        }
        let Some(task) = self.dialog.task() else {
            return false;
        };
        let names = names_for(task, shown);
        // A name two files of the folder share does not say which one is meant.
        // Nor does a name that is a link to another file name that file.
        let one_file = !names.is_empty()
            && self.files_root(cc_tools::WRITE_FILE).is_ok_and(|root| {
                !names_another(&root, task, &names, shown) && !another_files_name(&root, shown)
            });
        if cfg!(feature = "judged-file-yes") {
            // Parked (ADR 0124, S353): System One's yes at its line was the yes.
            return one_file
                && self
                    .how_sure_a_file_is_asked_for()
                    .await
                    .is_some_and(|sure| sure >= FILE_ASKED_FROM);
        }
        one_file
            && crate::named::bound(task, shown)
            && !self
                .how_sure_a_file_is_asked_for()
                .await
                .is_some_and(|sure| sure < FILE_ASKED_FROM)
    }

    /// The yes the app itself gives to `request`, signed for exactly this call in this run, and the
    /// answer that carries it with `why` no ask was needed.
    fn no_ask_needed(&self, request: &cc_host::AskRequest, why: &str) -> cc_host::Asked {
        let approval = self
            .approvals
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .grant(
                &self.run,
                &request.call,
                crate::now_millis() + cc_approvals::LIFETIME_MILLIS,
            );
        cc_host::Asked::NoAskNeeded(approval, why.to_string())
    }

    /// One file write (S070), as [`Performer::tool`] planned it and checked its approval: what it
    /// replaces is kept in the project first, with its hashes and its diff, then the file is written;
    /// the change is handed to the step list. A write that fails keeps nothing, and one that changes
    /// nothing writes nothing. With no plan, the call could not be taken, and why is said; one that
    /// could be planned only now was never judged for its class, so it does not run.
    fn write_file(
        &self,
        call: &ToolCall,
        planned: Option<cc_tools::PlannedWrite>,
    ) -> std::result::Result<ToolResult, Failure> {
        let Some(planned) = planned else {
            let root = self.files_root(&call.name)?;
            cc_tools::plan_file_write(&root, call).map_err(|e| {
                // A write with nothing to write is most often a model reading with the wrong tool:
                // the correction says what reads a file (S343).
                let mut said = corrected(e);
                if said.message.contains(cc_tools::NEITHER_TEXT_NOR_DELETION) {
                    said.message = format!(
                        "{}. {WRITES_NOT_READS}.",
                        said.message.trim_end_matches('.')
                    );
                }
                said
            })?;
            return Err(Failure::from(Entry::new(
                "tools/file-not-written",
                "The file changed while the write was being checked, so nothing was written.",
                "Ask again.",
            )));
        };
        if !planned.changes() {
            return Ok(planned.output());
        }
        // The first change to a file of the person's keeps a copy of it first (S191); one that cannot be
        // kept means the change is not made.
        let backup = self
            .with_store(|store, _| crate::changes::back_up_once(store, &planned.file))
            .map_err(|e| failure(&e))?;
        let kept = self
            .with_store(|store, _| crate::changes::keep(store, &self.run, &planned))
            .map_err(|e| failure(&e))?;
        if let Err(e) = planned.apply() {
            let _ = self.with_store(|store, _| crate::changes::forget(store, kept.id));
            return Err(corrected(e));
        }
        // A page of the Wiki changed as a file is indexed as it now stands (S338): the Wiki lists and
        // finds it at once, as the person's, since their yes wrote it.
        self.with_store(|store, _| {
            crate::wiki_folder::read(store);
        });
        self.work.changed(call.id, kept.frame());
        let mut output = planned.output();
        // What the model is to do next, said with the change (S343): without it a model states the
        // change again, or writes the file again, before it answers.
        output.text = format!("{} {CHANGE_MADE}", output.text);
        if let Some(to) = backup {
            // Named where it is, by its path in the Working Folder (S352): the copy is beside the file,
            // so a file in a folder has its copy in that folder's `Backups`.
            let shown = self
                .files_root(&call.name)
                .ok()
                .and_then(|root| to.strip_prefix(&root).ok().map(|p| p.to_path_buf()))
                .map(|p| {
                    p.components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/")
                })
                .unwrap_or_else(|| {
                    let name = to
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    format!("{}/{name}", crate::working::BACKUPS)
                });
            output.text = format!(
                "{} A copy of the file as it was is kept first: {shown}.",
                output.text
            );
        }
        Ok(output)
    }

    /// One web search (S079): only for a run that was offered it at a class that asks, so it never runs
    /// without the approval [`Performer::tool`] checked; its arguments are the query and nothing else.
    /// A call the tool cannot take is the model's to correct; a search that fails says why.
    async fn web_search(&self, call: &ToolCall) -> std::result::Result<ToolResult, Failure> {
        let Some(web) = self
            .web
            .as_ref()
            .filter(|_| self.asking.contains(cc_tools::WEB_SEARCH))
        else {
            return Err(corrected(cc_tools::ToolError::UnknownTool {
                name: call.name.clone(),
            }));
        };
        cc_tools::ToolSet::new(cc_tools::web_tools())
            .check(call)
            .map_err(corrected)?;
        // A query of white space alone is the model's to correct too: no engine is asked for nothing.
        let query = cc_tools::search_query(call).map_err(corrected)?;
        let (result, addresses) = web
            .run(&self.project, query, self.labelled("web").as_ref())
            .await
            .map_err(|e| failure(&e))?;
        // A page read at one of these addresses is kept with the query that found it (S080).
        if let Some(pages) = &self.pages {
            pages.found(query, &addresses);
        }
        Ok(result)
    }

    /// One page read (S080): only for a run that was offered it at a class that asks, so it never runs
    /// without the approval [`Performer::tool`] checked. A page fetched under 7 days ago is shown from
    /// the project with no call. Otherwise it is fetched through the gateway as a page read, at its
    /// host's pace and by its `robots.txt`; read by the app's parser; and kept as a Public document of
    /// the project, its source page written. Its text comes back a page at a time, each sentence after
    /// a quote handle the answer can cite. A page not read says why, and nothing of it is kept; where
    /// the app's parser would read it outside the sandbox it is not fetched at all.
    async fn read_page(
        &self,
        call: &ToolCall,
        book: &HandleBook,
    ) -> std::result::Result<ToolResult, Failure> {
        use crate::pages::Shown;
        let Some(pages) = self
            .pages
            .as_ref()
            .filter(|_| self.asking.contains(cc_tools::READ_PAGE))
        else {
            return Err(corrected(cc_tools::ToolError::UnknownTool {
                name: call.name.clone(),
            }));
        };
        cc_tools::ToolSet::new(vec![cc_tools::read_page_tool()])
            .check(call)
            .map_err(corrected)?;
        let given = cc_tools::page_address(call).map_err(corrected)?;
        let address = cc_research::page_address(given).map_err(|e| failure(&e))?;
        // Read once: under 7 days old, it is the project's to show.
        let kept = self
            .with_store(|store, _| cc_ingest::fetched_fresh(store, &address, pages.now))
            .map_err(|e| failure(&e))?;
        let (doc, how) = match kept {
            Some(doc) => (doc, Shown::AsKept),
            None => {
                // Read only inside the sandbox: where the app's parser would read it outside, the
                // page is not fetched, and the result says why.
                if let Some(why) = pages.parser.outside_sandbox() {
                    return Err(crate::pages::only_in_sandbox(&address, &why));
                }
                let page = cc_research::PageRead {
                    gateway: &pages.gateway,
                    pace: &pages.pace,
                    project: Some(&self.project),
                    now: pages.now,
                    max_bytes: pages.max_bytes,
                }
                .read(&address)
                .await
                .map_err(|e| failure(&e))?;
                let query = pages
                    .query_for(&page.asked)
                    .or_else(|| pages.query_for(&page.address));
                let (doc, how) = self
                    .with_store(|store, _| {
                        cc_ingest::keep_fetched(
                            store,
                            pages.parser.as_ref(),
                            &pages.scratch,
                            &cc_ingest::FetchedPage {
                                asked: &page.asked,
                                address: &page.address,
                                host: &page.host,
                                kind: &page.kind,
                                query: query.as_deref(),
                                at: pages.now,
                            },
                            page.body,
                            &cc_ingest::Caps::default(),
                        )
                    })
                    .map_err(|e| failure(&e))?;
                if how != cc_ingest::Kept::Same {
                    pages.mark_kept();
                }
                // Its source page leads with where it came from, as soon as it is kept.
                self.with_store(|store, _| {
                    let codex = Codex::new(store)?.at(crate::utc_now_iso());
                    let row = cc_codex::gather_source(store, doc.clone())?;
                    codex.write_source(&self.run, &row)
                })
                .map_err(|e| failure(&e))?;
                (doc, Shown::Fetched(how))
            }
        };
        if cc_ingest::DocState::Unreadable == doc.state {
            return Err(crate::pages::could_not_read(&doc));
        }
        // A page of its text past the end is the model's to correct, as this tool's own argument.
        let shown = self
            .with_store(|store, _| {
                cc_tools::document_shown(store, book, &doc, cc_tools::page_asked(call))
            })
            .map_err(|e| {
                corrected(match e {
                    cc_tools::ToolError::BadArguments { why, .. } => {
                        cc_tools::ToolError::BadArguments {
                            name: call.name.clone(),
                            why,
                        }
                    }
                    other => other,
                })
            })?;
        Ok(ToolResult {
            text: format!(
                "{}\n{}",
                crate::search::literal(&crate::pages::lead(&address, &doc, &how)),
                shown.text
            ),
            shown: shown.shown,
            meter: shown.meter,
        })
    }

    /// A `search_project`'s hits for `query`, as deep as the tool shows, and System One's order of
    /// the first of them where its reordering is on and it gave one: both from what the question has
    /// searched already for these words, or searched and reordered now, once (S440). None when the
    /// search fails, which the tool then says in its own words.
    async fn searched(
        &self,
        query: &str,
    ) -> Option<(
        Vec<cc_ingest::ChunkHit>,
        Option<Vec<String>>,
        Option<String>,
    )> {
        let (embedding, models) = &self.embedding;
        let found = self
            .with_store(|store, drawn| {
                self.asked_once.gathered(
                    self.levers.meaning,
                    embedding,
                    models,
                    store,
                    drawn,
                    query,
                    cc_tools::GATHER,
                )
            })
            .ok()?;
        let (order, note) = match (self.levers.rerank, self.asked_once.order(query)) {
            (false, _) => (None, None),
            (true, Some(order)) => (Some(order), None),
            (true, None) => {
                let first = self
                    .with_store(|store, drawn| found.first(store, drawn, RERANK_DEPTH))
                    .ok()?;
                // A decision model set up and not answering leaves search's own order, and the
                // look-up says so (S445); with none set up there is nothing to say.
                let s1 = self.labelled("rerank");
                match rerank(s1.as_ref(), query, first).await {
                    (hits, None) => {
                        let order: Vec<String> = hits.into_iter().map(|h| h.chunk.id).collect();
                        self.asked_once.keep_order(query, order.clone());
                        (Some(order), None)
                    }
                    (_, note) => (None, note.filter(|_| s1.is_some())),
                }
            }
        };
        let hits = self
            .with_store(|store, drawn| found.first(store, drawn, cc_tools::GATHER))
            .ok()?;
        Some((hits, order, note))
    }

    fn with_store<T>(&self, f: impl FnOnce(&ProjectStore, &[cc_ingest::Drawn<'_>]) -> T) -> T {
        let guard = self.store.lock().unwrap_or_else(|p| p.into_inner());
        let drawn = self.drawn.lock().unwrap_or_else(|p| p.into_inner());
        f(&guard, &drawn_of(&drawn))
    }

    /// Step `step` starts: its span runs from here to where the next step starts (S449).
    fn step_starts(&self, step: u32, operation: Operation) {
        let what = serde_json::to_value(operation)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let in_database = self.with_store(|store, _| store.time_in_database());
        self.spans
            .step(step, &what, in_database, self.routes.decision_spent());
    }
}

/// The most of a drawn project's index shown in the asking project's orientation.
const DRAWN_INDEX_CHARS: usize = 4_000;

/// A project the asking one draws on, its file opened to read only (S158).
pub(crate) struct DrawnFile {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) store: ProjectStore,
}

pub(crate) fn drawn_of(files: &[DrawnFile]) -> Vec<cc_ingest::Drawn<'_>> {
    files
        .iter()
        .map(|f| cc_ingest::Drawn {
            id: &f.id,
            name: &f.name,
            store: &f.store,
        })
        .collect()
}

/// "Searched Harbour reply and Company project.", when the question drew on other projects.
fn searched_words(own: &str, drawn: &[cc_ingest::Drawn<'_>]) -> Option<String> {
    if drawn.is_empty() {
        return None;
    }
    let mut names: Vec<&str> = vec![own];
    names.extend(drawn.iter().map(|d| d.name));
    let list = match names.as_slice() {
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    Some(format!("Searched {list}."))
}

impl App {
    /// The projects `project` draws on, each opened to read only, and why any could not be.
    pub(crate) fn drawn_files(&self, project: &str) -> Result<(Vec<DrawnFile>, Vec<String>)> {
        let all = self.projects()?;
        let (mut files, mut passed_over) = (Vec::new(), Vec::new());
        for (id, name) in crate::organisation::drawn_in(self.person(), project)? {
            let Some(p) = all.iter().find(|p| p.id == id) else {
                passed_over.push(format!(
                    "{name}, which this project drew on, was deleted, so it was not read."
                ));
                continue;
            };
            match self.person().open_project_to_read(&id) {
                Ok(store) => files.push(DrawnFile {
                    id,
                    name: p.name.clone(),
                    store,
                }),
                Err(e) => passed_over.push(format!(
                    "{} could not be read ({}), so it was passed over.",
                    p.name,
                    cc_catalogue::Catalogued::entry(&e)
                        .message
                        .trim_end_matches('.')
                )),
            }
        }
        Ok((files, passed_over))
    }

    /// The level a question in `project` is read at: Private when the project, or any project it
    /// draws on, the organisation's among them (S288), is Private (S158); otherwise the project's own.
    pub fn ask_level(&self, project: &ProjectEntry) -> cc_models::Sensitivity {
        let all = self.projects().unwrap_or_default();
        let drawn_private = crate::organisation::drawn_in(self.person(), &project.id)
            .unwrap_or_default()
            .iter()
            .any(|(id, _)| all.iter().any(|p| &p.id == id && p.private));
        if project.private || drawn_private {
            cc_models::Sensitivity::Private
        } else {
            self.level(project)
        }
    }
}

impl Performer for AppPerformer {
    async fn model(
        &self,
        call: ModelCall,
        tokens: TokenSink<'_>,
    ) -> std::result::Result<ModelReply, Failure> {
        let _timed = self.spans.chat();
        // With no model measured to write better, the planner and answerer's model drafts (S189).
        let role = match pool_role(call.role) {
            Role::Drafter if self.routes.spread(Role::Drafter).is_empty() => Role::Planner,
            role => role,
        };
        let spread = self.routes.spread(role);
        let Some(route) = spread.first().copied() else {
            return Err(failure(&ModelsError::NoModelForRole { role }));
        };
        // A part read goes to whichever of the part reader's hosts has a slot free (S013).
        let spreads = role == Role::PartReader && spread.len() > 1;
        let is_lost = |host: &str| {
            self.lost
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains_key(host)
        };
        let mut last: Option<ModelsError> = None;
        loop {
            let taken = if spreads {
                match self.readers.take().await {
                    Some(t) => Some(t),
                    None => break,
                }
            } else {
                None
            };
            let routed = match &taken {
                Some(t) => spread.get(t.host).copied().unwrap_or(route),
                None => match spread.iter().find(|r| !is_lost(&r.host)) {
                    Some(r) => *r,
                    None => break,
                },
            };
            // A prompt longer than the model reads well, with room for its reply, is never sent to it:
            // it goes to a model that reads more, or the step fails saying so (S122).
            let size = prompt_size(&call);
            let (routed, outgrown) = if fits(size, routed) {
                (routed, None)
            } else {
                match spread
                    .iter()
                    .copied()
                    .find(|r| !is_lost(&r.host) && fits(size, r))
                {
                    Some(bigger) => (bigger, Some(routed)),
                    None => return Err(Failure::from(prompt_too_long(size, &spread))),
                }
            };
            let started = std::time::Instant::now();
            // A call the host abandons while it streams, a sub-run's past its share (S032), still goes on
            // its step in the work graph.
            let streamed = std::sync::atomic::AtomicUsize::new(0);
            let mut in_flight = InFlight {
                performer: self,
                role: call.role,
                model: &routed.model,
                host: &routed.host,
                asked: size,
                streamed: &streamed,
                started,
                ended: false,
            };
            let mut counted = |piece: Streamed<'_>| {
                if let Streamed::Text(t) = piece {
                    streamed.fetch_add(t.chars().count(), std::sync::atomic::Ordering::Relaxed);
                }
                tokens(piece);
            };
            let asked = self.call_on(routed, &call, &mut counted).await;
            in_flight.ended = true;
            match asked {
                Ok((text, meter)) => {
                    // The model, host and meter go on the step the call is for (S029).
                    let mut spent = meter;
                    spent.calls = spent.calls.max(1);
                    spent.millis = spent
                        .millis
                        .max(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
                    self.with_store(|store, _| {
                        self.work
                            .model(store, call.role, &routed.model, &routed.host, spent)
                    });
                    // Said on the step when another model took it: the prompt outgrew its own, or the
                    // role's own host stopped answering.
                    let moved = match outgrown {
                        Some(small) => Some(format!(
                            "This step's prompt is longer than {} at {} reads well, so it ran on {} at {}.",
                            small.model, small.address, routed.model, routed.address
                        )),
                        None if routed.host != route.host => self
                            .lost
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .get(&route.host)
                            .map(|not_found| match not_found {
                                Some(name) => format!(
                                    "No computer called {name} was found, so this step ran on {} at {}.",
                                    routed.model, routed.address
                                ),
                                None => format!(
                                    "The model host {} is not answering, so this step ran on {} at {}.",
                                    route.address, routed.model, routed.address
                                ),
                            }),
                        None => None,
                    };
                    return Ok(ModelReply { text, meter, moved });
                }
                // A host that stops answering, is no longer found by its name, or cannot hold the model, hands
                // the role on (S014, S131).
                Err(
                    e @ (ModelsError::HostUnreachable { .. }
                    | ModelsError::HostNotFound { .. }
                    | ModelsError::TimedOut { .. }
                    | ModelsError::TooBigForMemory { .. }),
                ) => {
                    let not_found = match &e {
                        ModelsError::HostNotFound { name } => Some(name.clone()),
                        _ => None,
                    };
                    self.lost
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .entry(routed.host.clone())
                        .or_insert(not_found);
                    if let Some(t) = &taken {
                        self.readers.lose(t.host);
                    }
                    last = Some(e);
                }
                Err(e) => return Err(failure(&e)),
            }
        }
        Err(failure(
            &last.unwrap_or(ModelsError::NoModelForRole { role }),
        ))
    }

    async fn tool(
        &self,
        call: ToolCall,
        book: &HandleBook,
        approval: Option<&Approval>,
    ) -> std::result::Result<ToolResult, Failure> {
        // A call that changes nothing is a look-up, and its time is counted as one (S449).
        let _timed = (!cc_tools::writes_a_file(&call.name)).then(|| self.spans.looking_up());
        // What a `write_file` call would do, read once: the class it runs at is judged on this, and
        // this is what is written, so nothing changes between the judging and the write (S070).
        let write = cc_tools::writes_a_file(&call.name)
            .then(|| self.planned_write(&call))
            .flatten();
        // A tool whose class asks runs only with the person's signed yes to exactly this call in this
        // run, checked here once; any doubt refuses (ADR 0011). A command known only to read never
        // asks, and runs under the policy that writes nothing (S071).
        if self.asks(&call) {
            let refused = |e: cc_approvals::ApprovalError| failure(&e);
            let approval =
                approval.ok_or_else(|| refused(cc_approvals::ApprovalError::CheckFailed))?;
            self.approvals
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .check(approval, &self.run, &call.hash(), crate::now_millis())
                .map_err(refused)?;
            // A class (c) call runs only on the yes its dialog gave, never on a card's or a list's
            // (S067): a tool offered at class (c), a write raised to it because it overwrites or
            // deletes a file of the person's (S070), a command the rules read as destructive as
            // the folder is now, and any call this run asked as class (c), as a command System
            // One's answer raised is (S072).
            let raised = write
                .as_ref()
                .is_some_and(|(planned, own)| planned.class(*own).needs_native_dialog())
                || self.raised_command(&call).is_some()
                || self.dialog.asked_as_c(&call.hash());
            // A yes the app gave under the person's list covers exactly the change it was given for
            // (S190): the write as it now is must still be that change, or it differs from what was
            // allowed. It stands in for the dialog where the change replaces a file of the person's;
            // nothing stands in for it at a deletion.
            let now = write.as_ref().and_then(|(planned, _)| planned.stated());
            let listed = match self.dialog.listed_for(approval) {
                Some(was) if Some(&was) != now.as_ref() => {
                    return Err(refused(cc_approvals::ApprovalError::WrongCall));
                }
                Some(_) => true,
                None => false,
            };
            if (self.dialog.asks_for(&call.name) || raised)
                && !listed
                && !self.dialog.took(approval)
            {
                return Err(refused(cc_approvals::ApprovalError::NotInDialog));
            }
        }
        let (embedding, models) = &self.embedding;
        let by_meaning = self.levers.meaning;
        let meaning = |q: &str| self.asked_once.vector(by_meaning, embedding, models, q);
        // A search is made once for its words (S440): the question's own, made before the run, is
        // shown again as it was, once checked that its passages still stand. Its first passages are
        // reordered by System One before it is shown (S136); with none, when it fails, or with its
        // reordering switched off (S097), search's own order stands.
        let searched = match (call.name.as_str(), call.args["query"].as_str()) {
            ("search_project", Some(q)) if !q.trim().is_empty() => self.searched(q).await,
            _ => None,
        };
        let prepared = match &searched {
            Some((hits, order, _)) => cc_tools::Prepared {
                order: order.as_deref(),
                hits: Some(hits),
            },
            None => cc_tools::Prepared::default(),
        };
        let unordered = searched.as_ref().and_then(|(_, _, note)| note.clone());
        // A tool whose class asks acts: the file it names is hashed before and after, and the call is
        // a work-graph action under the person's yes (S029).
        let acts = self.asks(&call);
        let before = acts.then(|| match cc_tools::writes_a_file(&call.name) {
            // The file a write names is the one inside the Working Folder, or none it may read.
            true => crate::work_graph::Before::at(write.as_ref().map(|(p, _)| p.file.clone())),
            false => self.with_store(|store, _| crate::work_graph::Recorder::before(store, &call)),
        });
        let result = if call.name == cc_tools::READ_FILE {
            // A file of the Working Folder, read in place (S070).
            self.read_file(&call)
        } else if call.name == cc_tools::STATE_CHANGES {
            // The list the person allowed on its card (S190): kept for this run, and nothing written.
            // It is kept only on the yes checked above: a run not offered the tool as one that asks
            // has no list.
            self.files_root(&call.name)
                .and_then(|root| match self.asks(&call) {
                    true => Ok(root),
                    false => Err(corrected(cc_tools::ToolError::UnknownTool {
                        name: call.name.clone(),
                    })),
                })
                .and_then(|root| cc_tools::stated_changes(&root, &call).map_err(corrected))
                .map(|changes| {
                    let said = cc_tools::stated_result(&changes);
                    self.dialog.list(changes);
                    said
                })
        } else if cc_tools::writes_a_file(&call.name) {
            // A file of the Working Folder created, changed or deleted, the change kept (S070).
            self.write_file(&call, write.map(|(planned, _)| planned))
        } else if call.name == cc_tools::RUN_COMMAND {
            // A command runs in the Working Folder, inside the sandbox (S071).
            self.run_command(&call).await
        } else if call.name == cc_tools::WEB_SEARCH {
            // A web search goes out through the gateway, never over the store (S079).
            self.web_search(&call).await
        } else if call.name == cc_tools::READ_PAGE {
            // A page is read through the gateway and kept in the store (S080).
            self.read_page(&call, book).await
        } else {
            // Looked up at once, nothing makes the call again with a handle: a name that means several
            // things is looked up for each (S256). Round by round, the model is corrected and chooses.
            let read = match self.levers.at_once {
                true => cc_tools::dispatch_every,
                false => cc_tools::dispatch_across,
            };
            self.with_store(|store, drawn| {
                read(store, drawn, book, &call, Some(&meaning), prepared)
            })
            .map_err(corrected)
            .map(|mut output| {
                // Why its passages are in search's own order, said on the look-up itself (S445).
                if let Some(note) = &unordered {
                    output.text.push_str(&beside_a_look_up(note));
                }
                output
            })
        };
        if let Some(before) = before {
            self.with_store(|store, _| {
                self.work
                    .acted(store, &self.run, &call, before, &result, approval)
            });
        }
        // What the call showed, on its step: which lookups end behind a supported claim is then a count
        // over the work graph's rows (S098).
        self.with_store(|store, _| self.work.yielded(store, &call, &result));
        result
    }

    /// A class (c) call is asked in the shell's native dialog (S067), whose yes alone is signed; any other
    /// ask has nobody to answer it here, so the run stops. A run with nobody present on a signed allowlist
    /// is answered by the list (S069). The answer is kept in the work graph (S029).
    async fn ask(&self, mut request: cc_host::AskRequest) -> cc_host::Asked {
        // What the dialog is about, when the ask reaches it: a call that cannot be taken back, unless
        // it is a change to files (ADR 0124).
        let mut about = crate::About::Call;
        // Whether the ask is a list that makes a file: a no to it is a no to that file by any name.
        let mut lists_a_new_file = false;
        // A web search names who receives its query: the engines it would ask now (S079).
        if request.tool == cc_tools::WEB_SEARCH
            && let Some(web) = &self.web
        {
            request.receiver = web.receiver();
        }
        // A write that would overwrite or delete a file of the person's is asked as class (c), in the
        // dialog, which says so (S070): an ask only ever raises a call above its tool's class. The one
        // call read below it, a command known only to read, is class (a) and never asked (S071).
        // The files this call asks to change, for the two rules below (S340).
        let mut files: Vec<String> = Vec::new();
        if cc_tools::writes_a_file(&request.tool) {
            let call = ToolCall {
                id: request.id,
                name: request.tool.clone(),
                args: request.args.clone(),
            };
            let planned = self.planned_write(&call);
            if let Some((planned, _)) = &planned {
                files.push(planned.shown.clone());
            }
            // A write the tool cannot take is never put to the person (S343). One that would put text
            // into a file that is not text is blocked: the model is told why, and offered the changing
            // tools no more. Any other is the model's slip, most often a write with nothing to write,
            // reached for to read with: it needs no ask, since it can change nothing, and the tool's own
            // correction follows, so the change can still be made.
            if planned.is_none()
                && let Ok(root) = self.files_root(&call.name)
                && let Err(why) = cc_tools::plan_file_write(&root, &call).map_err(corrected)
            {
                let answer = match !why.message.contains(cc_tools::NOT_A_TEXT_FILE) {
                    true => cc_host::Asked::NoAskNeeded(
                        self.approvals
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .grant(
                                &self.run,
                                &request.call,
                                crate::now_millis() + cc_approvals::LIFETIME_MILLIS,
                            ),
                        "it cannot be taken as it is written, so it can change nothing".to_string(),
                    ),
                    false => cc_host::Asked::Blocked(why.message.trim_end_matches('.').to_string()),
                };
                self.with_store(|store, _| self.work.asked(store, &self.run, &request, &answer));
                return answer;
            }
            // A change on the list the person allowed for this task needs no further ask (S190): a
            // file created, or one there replaced, a file of theirs among them. The yes is the app's
            // own, signed for exactly this call and kept with the change it covers, which is taken
            // off the list: each is made once. A deletion is never on a list.
            if let Some(change) = planned
                .as_ref()
                .filter(|_| self.dialog.attended())
                .and_then(|(planned, _)| planned.stated())
                .filter(|change| self.dialog.take_listed(change))
            {
                let approval = self
                    .approvals
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .grant(
                        &self.run,
                        &request.call,
                        crate::now_millis() + cc_approvals::LIFETIME_MILLIS,
                    );
                self.dialog.gave_listed(&approval, change);
                let answer = cc_host::Asked::NoAskNeeded(
                    approval,
                    "it is on the list of changes you allowed".to_string(),
                );
                self.with_store(|store, _| self.work.asked(store, &self.run, &request, &answer));
                return answer;
            }
            // A file the person named in a task that asks for a change is made or changed with no
            // further ask (ADR 0124, S353): their request is the yes, for exactly that file. Only a
            // file they literally named: one the model chose, or text it read steered it to, is still
            // asked about. The yes is the app's own, signed for exactly this call and kept with the
            // change it covers, as a listed change's is. A deletion is never covered, and a change
            // refused earlier in the task stays refused.
            let named = match planned
                .as_ref()
                .and_then(|(planned, _)| Some((planned.stated()?, planned.shown.clone())))
            {
                Some((change, shown))
                    if self.dialog.refused_before(&files).is_none()
                        && self.asked_for_in_the_task(&shown).await =>
                {
                    Some(change)
                }
                _ => None,
            };
            if let Some(change) = named {
                let answer = self.no_ask_needed(&request, NAMED_IN_THE_TASK);
                if let cc_host::Asked::NoAskNeeded(approval, _) = &answer {
                    self.dialog.gave_listed(approval, change);
                }
                self.with_store(|store, _| self.work.asked(store, &self.run, &request, &answer));
                return answer;
            }
            // Before the person is asked: a change they did not allow is not asked for again, and a
            // task that asked for no file is not asked about one (S340). A change to a file the
            // Companion itself made is neither: it needs no ask at all.
            if !planned
                .as_ref()
                .is_some_and(|(planned, own)| planned.changes_own(*own))
                && let Some(why) = self.not_to_be_asked(&files).await
            {
                let answer = cc_host::Asked::Blocked(why);
                self.with_store(|store, _| self.work.asked(store, &self.run, &request, &answer));
                return answer;
            }
            // A new file the person refused is not asked for again under another name (S353): a run
            // told no would otherwise put the same note to them as `note.md`, then `Note-1.md`.
            if planned.as_ref().is_some_and(|(planned, _)| {
                self.dialog.asks_about_files()
                    && planned.before.is_none()
                    && self.dialog.refused_a_new_file()
            }) {
                let answer = cc_host::Asked::Blocked(NO_OTHER_NEW_FILE.to_string());
                self.with_store(|store, _| self.work.asked(store, &self.run, &request, &answer));
                return answer;
            }
            // With someone present, any change to a file that is not the Companion's own is asked in
            // the dialog, front and centre, a new file among them (ADR 0124): it shows the file and
            // the lines taken out and put in.
            if let Some((planned, _)) = planned.as_ref().filter(|(planned, own)| {
                self.dialog.asks_about_files() && !planned.deletes() && !planned.changes_own(*own)
            }) {
                request.class = request.class.at_least(cc_approvals::ApprovalClass::C);
                about = crate::About::File {
                    shown: planned.shown.clone(),
                    creates: planned.before.is_none(),
                    diff: planned.diff(),
                };
            }
            if let Some((planned, own)) = planned
                .as_ref()
                .filter(|(planned, own)| planned.class(*own).needs_native_dialog())
            {
                request.class = request.class.at_least(cc_approvals::ApprovalClass::C);
                request.receiver = format!(
                    "{} in the project's Working Folder: {}, which this {}",
                    planned.shown,
                    match own {
                        true => "a file the Companion made",
                        false => "a file of yours",
                    },
                    planned.does()
                );
            }
            // A change to a file the agent itself made, and alone has written, needs no ask when
            // someone is present (S190): it is still kept with what it replaced, shown and undone. The
            // yes is the app's own, signed for exactly this call; the tool reads the file again
            // before it writes, so a file the person has edited since is theirs and is refused.
            if planned
                .as_ref()
                .is_some_and(|(planned, own)| self.dialog.attended() && planned.changes_own(*own))
            {
                let approval = self
                    .approvals
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .grant(
                        &self.run,
                        &request.call,
                        crate::now_millis() + cc_approvals::LIFETIME_MILLIS,
                    );
                let answer = cc_host::Asked::NoAskNeeded(
                    approval,
                    "it changes a file the Companion itself made".to_string(),
                );
                self.with_store(|store, _| self.work.asked(store, &self.run, &request, &answer));
                return answer;
            }
        }
        // A list of changes the tool cannot take (a path outside the folder, a file named twice, a
        // deletion) is never put to the person: the model is told why (S190).
        if request.tool == cc_tools::STATE_CHANGES {
            let call = ToolCall {
                id: request.id,
                name: request.tool.clone(),
                args: request.args.clone(),
            };
            let stated = self
                .files_root(&call.name)
                .and_then(|root| cc_tools::stated_changes(&root, &call).map_err(corrected));
            match stated {
                Err(why) => {
                    let answer =
                        cc_host::Asked::Blocked(why.message.trim_end_matches('.').to_string());
                    self.with_store(|store, _| {
                        self.work.asked(store, &self.run, &request, &answer)
                    });
                    return answer;
                }
                Ok(stated) => {
                    lists_a_new_file = stated.iter().any(|c| c.does == cc_tools::Does::Create);
                    files.extend(stated.into_iter().map(|c| c.shown));
                }
            }
            if let Some(why) = self.not_to_be_asked(&files).await {
                let answer = cc_host::Asked::Blocked(why);
                self.with_store(|store, _| self.work.asked(store, &self.run, &request, &answer));
                return answer;
            }
            // A list of nothing but files the person named in the task needs no ask either (ADR
            // 0124): one file on it they did not name, and the whole list is put to them, once.
            let mut all_named = !files.is_empty();
            for file in &files {
                all_named = all_named && self.asked_for_in_the_task(file).await;
            }
            if all_named {
                let answer = self.no_ask_needed(&request, NAMED_IN_THE_TASK);
                self.with_store(|store, _| self.work.asked(store, &self.run, &request, &answer));
                return answer;
            }
            // A new file the person refused does not come back on a list (S353).
            if self.dialog.asks_about_files()
                && lists_a_new_file
                && self.dialog.refused_a_new_file()
            {
                let answer = cc_host::Asked::Blocked(NO_OTHER_NEW_FILE.to_string());
                self.with_store(|store, _| self.work.asked(store, &self.run, &request, &answer));
                return answer;
            }
            request.receiver = "files in the project's Working Folder".to_string();
            // With someone present the list is asked once, in the dialog (ADR 0124).
            if self.dialog.asks_about_files() {
                request.class = request.class.at_least(cc_approvals::ApprovalClass::C);
                about = crate::About::Files;
            }
        }
        // A command names what it runs and what it may reach (S071). One that cannot be run as it is
        // asked (no such program, the network) is never put to the person: the model is told why.
        if request.tool == cc_tools::RUN_COMMAND {
            let call = ToolCall {
                id: request.id,
                name: request.tool.clone(),
                args: request.args.clone(),
            };
            match self.planned_command(&call) {
                Ok((planned, _)) => {
                    request.receiver = format!(
                        "this computer: `{}` run in the project's Working Folder, inside the sandbox, with no network; it may write {}",
                        planned.shown,
                        match planned.writes_project {
                            true => "the project's folder and its scratch folder",
                            false => "only its scratch folder",
                        }
                    );
                    // A command the rules read as one that could destroy or send data is asked as
                    // class (c), in the dialog, which says why (S072). The rules only raise: a
                    // command System One's answer raised comes here at class (c) already.
                    if let Some(found) = &planned.destructive {
                        request.class = request.class.at_least(cc_approvals::ApprovalClass::C);
                        request.receiver = format!(
                            "{}. You are asked here because it {}",
                            request.receiver,
                            found.words()
                        );
                    }
                }
                Err(why) => {
                    let answer =
                        cc_host::Asked::Blocked(why.message.trim_end_matches('.').to_string());
                    self.with_store(|store, _| {
                        self.work.asked(store, &self.run, &request, &answer)
                    });
                    return answer;
                }
            }
        }
        let makes_a_file = matches!(about, crate::About::File { creates: true, .. })
            || (about == crate::About::Files && lists_a_new_file);
        let answer = self
            .dialog
            .ask_about(&request, about, &self.run, &self.approvals)
            .await;
        // The person's no, or an ask left to expire, is final for these files in this run (S340),
        // and a no to a new file is a no to it under any other name (S353).
        if matches!(answer, cc_host::Asked::Refused(_)) {
            self.dialog.refuse(&files);
            if makes_a_file {
                self.dialog.refuse_a_new_file();
            }
        }
        self.with_store(|store, _| self.work.asked(store, &self.run, &request, &answer));
        answer
    }

    /// A System One choice (the route step's, and the triage of what a tool returned) through the
    /// decision model; with none, absent.
    async fn decide(&self, state: &str, question: &cc_core::Question) -> Decision {
        let Some(s1) = &self.system_one else {
            // One set up whose host could not be read is not the same as none: the run says a
            // decision was not made, never that there was nobody to make it (S372, ADR 0129); one
            // on a host not trusted with the material says so (S389).
            return self.routes.no_decision();
        };
        let cc_core::Question::Choice {
            instructions,
            criteria,
        } = question;
        let qs = [(
            "q".to_string(),
            cc_models::Question::Choice {
                instructions: instructions.clone(),
                criteria: criteria.clone(),
            },
        )]
        .into_iter()
        .collect();
        // Each decision traced and kept under its step (S418): the route, the pick, a take.
        let s1 = s1.clone().for_task(cc_core::decision_purpose(question));
        match s1.decide(state, &qs).await {
            Ok(answers) => match answers.get("q") {
                Some(Answer::Choice {
                    choice,
                    probabilities,
                    confidence,
                }) => Decision::choice(choice, probabilities, *confidence)
                    .by(&self.routes.decided_by(&s1)),
                Some(Answer::TooLong) => Decision::TooLong,
                _ => Decision::Failed {
                    words: "System One gave no choice.".into(),
                },
            },
            Err(e) => Decision::Failed {
                words: e.entry().message,
            },
        }
    }

    fn changed(&self, call: cc_core::EffectId) -> Option<cc_core::FileChange> {
        self.work.take_change(call)
    }

    fn noted(&self, call: cc_core::EffectId) -> Option<String> {
        self.commands.as_ref().and_then(|c| c.take_note(call))
    }

    fn record(&self, step: &StepRecord, book: &HandleBook) -> std::result::Result<(), Failure> {
        // A work-graph write that failed since the last record ends the run here, with its words.
        if let Some(f) = self.work.take_failure() {
            return Err(f);
        }
        if step.operation == Operation::Route
            && let Some(d) = &step.decision
        {
            *self.routed.lock().unwrap_or_else(|p| p.into_inner()) = Some((
                d.clone(),
                match (step.routed, step.sampled) {
                    (true, _) => Took::Routed,
                    (false, true) => Took::Sampled,
                    (false, false) => Took::Short,
                },
            ));
        }
        // Where the step went another way than the one set up for it, its span says so (S449), in
        // words from a fixed list, never a host's or a source's.
        let fallback = match (&step.pick, &step.decision) {
            (Some(pick), _) if pick.handed_up.is_some() => Some(crate::Fallback::HandedUp),
            (_, Some(Decision::Failed { .. })) => Some(crate::Fallback::DecisionFailed),
            (_, Some(_)) if self.routes.decided_by_fallback() => {
                Some(crate::Fallback::FallbackModel)
            }
            _ => None,
        };
        if let Some(why) = fallback {
            self.spans.fell_back(step.step, why);
        }
        // A triage of what a call returned is kept on that call's step in the work graph (S081); the
        // step's own row stays as the read wrote it.
        if step.operation == Operation::Read && step.decision.is_some() {
            return self
                .with_store(|store, _| self.work.step(store, &self.run, step, book))
                .map_err(|e| failure(&e));
        }
        let used = serde_json::to_string(&step.used).unwrap_or_else(|_| "[]".into());
        let operation = serde_json::to_value(step.operation)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let role = step
            .role
            .and_then(|r| serde_json::to_value(r).ok())
            .and_then(|v| v.as_str().map(str::to_string));
        self.with_store(|store, _| {
            store.db().exec(
                "INSERT OR REPLACE INTO run_step (run, step, operation, role, after, reason, used)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                &[
                    Val::from(self.run.clone()),
                    Val::Int(i64::from(step.step)),
                    Val::from(operation),
                    role.map_or(Val::Null, Val::from),
                    step.after.map_or(Val::Null, |a| Val::Int(i64::from(a))),
                    Val::from(step.reason.clone()),
                    Val::from(used),
                ],
            )
        })
        .map_err(|e| failure(&e))?;
        // The step as a work-graph node, with what it came after, used and was decided by (S029).
        self.with_store(|store, _| self.work.step(store, &self.run, step, book))
            .map_err(|e| failure(&e))
    }
}

/// Whether `asked` names `handle` as a whole word or words, never inside another word: "port" is
/// not named by "report" (arc F1's review, finding 10). Both are lowercase.
pub(crate) fn names_whole(asked: &str, handle: &str) -> bool {
    !handle.is_empty()
        && asked.match_indices(handle).any(|(i, _)| {
            let before = asked[..i].chars().next_back();
            let after = asked[i + handle.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
}
