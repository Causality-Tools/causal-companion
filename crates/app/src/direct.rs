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
}

/// Every passage of the project's documents that may answer, where together they fit `room`
/// characters and [`DIRECT_CHARS`]; none where they do not, or there is nothing read yet.
pub(crate) fn whole_folder(store: &ProjectStore, room: usize) -> Result<Option<Whole>> {
    let room = room.min(DIRECT_CHARS);
    let answering = cc_ingest::answering(store)?;
    let mut docs: Vec<cc_ingest::Document> = cc_ingest::documents(store)?
        .into_iter()
        .filter(|d| answering.contains(&d.id))
        .collect();
    docs.sort_by(|a, b| a.path.cmp(&b.path).then(a.id.cmp(&b.id)));
    let (mut material, mut used, mut documents) = (Vec::new(), 0, 0);
    for d in &docs {
        let chunks = cc_ingest::chunks(store, &d.id)?;
        if chunks.is_empty() {
            continue;
        }
        documents += 1;
        for c in chunks {
            let text = match &c.heading {
                Some(under) => format!("{} ({}, under {under})", c.text, d.path),
                None => format!("{} ({})", c.text, d.path),
            };
            used += text.chars().count() + A_LINE;
            if used > room {
                return Ok(None);
            }
            material.push(Material {
                kind: HandleKind::Evidence,
                key: crate::work::span(&c.doc_id, c.start, c.end),
                text,
            });
        }
    }
    Ok((!material.is_empty()).then_some(Whole {
        material,
        documents,
    }))
}
