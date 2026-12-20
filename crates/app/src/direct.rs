//! The direct path (S450, ADR 0145): a question about a folder whose every passage fits one reading is
//! written from all of it at once.
//!
//! - **What is given**: every passage of every document that may answer, in the order of the
//!   documents' paths and of each document's passages, each under its span's key as a page opened
//!   whole is, so the verifier and the support check read them as they read any passage.
//! - **What is skipped**: the search, System One's reordering of it, its choice of pages, the Wiki's
//!   and the map's lines, the pick and every look-up. The core writes at once
//!   ([`cc_core::DirectMode`]).
//! - **The same words whatever is asked**: nothing here reads the question, so the writer's prompt
//!   opens the same way for every question about the folder as it stands.
//! - **When not**: the lever off, no chat model, a project that draws on another, or a folder past
//!   [`DIRECT_CHARS`] or its [`room`]. The question then goes as before.
//! - **A folder past one reading** (S461): System One chooses the documents the question bears on,
//!   from their summaries, and those are given whole, in the same way, within [`CHOSEN_CHARS`]; where
//!   none is chosen, or they do not fit, the question goes as before.
//! - **A kind still open** (S455): the folder is given whole all the same, and System One settles the
//!   kind first. An answer is then written at once; anything else goes on as its kind does, with the
//!   whole folder as what it starts from, and says that nothing was searched.

use crate::Result;
use cc_core::{HandleKind, Material};
use cc_store::ProjectStore;

/// The most characters of a folder that is written from at once (S458, `assumption`): set where the
/// wait to the first word, on a folder read for the first time, stays under the usual path's on the
/// smallest folder. Measured once a size on the tested hosts, the kind left open as the window
/// leaves it: 2.5 s at 16,000 characters of folder, 3.0 s at 32,000, 3.4 s at 41,000, 4.0 s at
/// 53,000, 7.7 s at 96,000 and 9.3 s at 139,000; the usual path gave its first word after 13.6 to
/// 21.3 s on folders of 15,000 to 38,000. Past this the prompt nears what the host serves a call.
pub(crate) const DIRECT_CHARS: usize = 150_000;

/// The most characters of the documents System One chooses for a question about a folder past one
/// reading (S461, `assumption`): where the first word, on the measure above, came after about 4 s.
pub(crate) const CHOSEN_CHARS: usize = 60_000;

/// The most documents a folder may hold for System One to choose among for a question (S461,
/// `assumption`): each is one call on its summary, eight at once; past this the question goes as
/// before.
pub(crate) const CHOSEN_MOST: usize = 200;

/// The most documents System One scores for a question past one reading (S466, `assumption`): those
/// whose passages the question's own search ranks first. Each is one call; past this, a cold ask
/// waited on rounds of eight.
pub(crate) const SCORED_MOST: usize = 24;

/// The most cards System One scores for a question on the fast map (S482, `assumption`): five rounds
/// of eight, so a cold first word stays under 10 s; past this, search and the question's words rank
/// them, in turn.
pub(crate) const CARDS_SCORED_MOST: usize = 40;

/// The characters a passage's handle and line end add to it in the prompt, at the most.
const A_LINE: usize = 12;

/// The room a folder given whole has, in characters: half of what the call that writes may send, the
/// rest left for the answer's own room, and never less than one reading; less the `turns` of a chat
/// the prompt carries (S455), so a folder that fitted a first question may not fit beside a long chat,
/// and the question then goes as it did before.
pub(crate) fn room(one_reading: usize, write_chars: usize, turns: usize) -> usize {
    one_reading.max(write_chars / 2).saturating_sub(turns)
}

/// A folder that fits one reading: its passages as the run's material, and how many documents they
/// are from.
pub(crate) struct Whole {
    pub material: Vec<Material>,
    pub documents: usize,
    /// Where System One scored only those search ranked first (S466): how many, of how many
    /// summarised.
    pub scored: Option<(usize, usize)>,
}

impl Whole {
    /// The documents the material is of, by id, each once, in the material's order (S479).
    pub(crate) fn doc_ids(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for m in &self.material {
            let Some(rest) = m.key.strip_prefix("span:") else {
                continue;
            };
            let mut back = rest.rsplitn(3, ':');
            let (_, _, doc) = (back.next(), back.next(), back.next());
            if let Some(doc) = doc
                && !out.iter().any(|d| d == doc)
            {
                out.push(doc.to_string());
            }
        }
        out
    }
}

/// Every passage of the project's documents that may answer, where together they fit `room`
/// characters and [`DIRECT_CHARS`]; none where they do not, or there is nothing read yet.
pub(crate) fn whole_folder(store: &ProjectStore, room: usize) -> Result<Option<Whole>> {
    let room = room.min(DIRECT_CHARS);
    let mut docs = answering(store)?;
    docs.sort_by(|a, b| a.path.cmp(&b.path).then(a.id.cmp(&b.id)));
    let (mut lines, mut used) = (Vec::new(), 0);
    for d in &docs {
        let passages = passages(store, d)?;
        used += passages
            .iter()
            .map(|m| m.text.chars().count() + A_LINE)
            .sum::<usize>();
        // Past the room, the rest of a large folder is not read.
        if used > room {
            return Ok(None);
        }
        if !passages.is_empty() {
            lines.push(passages);
        }
    }
    Ok(within(lines, room))
}

/// The documents System One chose for a question, each given whole (S461), laid out in their paths'
/// order as a whole folder is. None, and the question goes as before, where they do not all fit
/// `room` and [`CHOSEN_CHARS`] together: a chosen document is never left out unread.
pub(crate) fn chosen(
    store: &ProjectStore,
    best_first: &[String],
    room: usize,
) -> Result<Option<Whole>> {
    let room = room.min(CHOSEN_CHARS);
    let docs = answering(store)?;
    let mut taken: Vec<(&cc_ingest::Document, Vec<Material>)> = Vec::new();
    let mut used = 0;
    for id in best_first {
        let Some(d) = docs.iter().find(|d| &d.id == id) else {
            continue;
        };
        let passages = passages(store, d)?;
        let size: usize = passages
            .iter()
            .map(|m| m.text.chars().count() + A_LINE)
            .sum();
        if passages.is_empty() {
            continue;
        }
        if used + size > room {
            return Ok(None);
        }
        used += size;
        taken.push((d, passages));
    }
    taken.sort_by(|a, b| a.0.path.cmp(&b.0.path).then(a.0.id.cmp(&b.0.id)));
    Ok(within(taken.into_iter().map(|(_, p)| p).collect(), room))
}

/// The documents that may answer: those whose files are still there.
fn answering(store: &ProjectStore) -> Result<Vec<cc_ingest::Document>> {
    let answering = cc_ingest::answering(store)?;
    Ok(cc_ingest::documents(store)?
        .into_iter()
        .filter(|d| answering.contains(&d.id))
        .collect())
}

/// One document's passages, in order, each under its span's key and named with its path.
fn passages(store: &ProjectStore, d: &cc_ingest::Document) -> Result<Vec<Material>> {
    Ok(cc_ingest::chunks(store, &d.id)?
        .into_iter()
        .map(|c| Material {
            kind: HandleKind::Evidence,
            key: crate::work::span(&c.doc_id, c.start, c.end),
            text: match &c.heading {
                Some(under) => format!("{} ({}, under {under})", c.text, d.path),
                None => format!("{} ({})", c.text, d.path),
            },
        })
        .collect())
}

/// The documents' passages as one whole, where together they fit `room`; none where they do not.
fn within(documents: Vec<Vec<Material>>, room: usize) -> Option<Whole> {
    let used: usize = documents
        .iter()
        .flatten()
        .map(|m| m.text.chars().count() + A_LINE)
        .sum();
    let count = documents.len();
    let material: Vec<Material> = documents.into_iter().flatten().collect();
    (used <= room && !material.is_empty()).then_some(Whole {
        material,
        documents: count,
        scored: None,
    })
}
