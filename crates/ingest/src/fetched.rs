//! Pages read from the web, kept as documents of the project (S080): a document of origin "fetched"
//! whose path is the page's address, with the host it came from, when it was fetched and the search
//! that found it. Its bytes are read by the same [`Parser`] under the same caps as a file's, then
//! chunked and indexed like one, so its spans are cited like any file's. It is Public, as a page read
//! from the web is, whatever its project's level.
//!
//! - **Read once.** An address fetched under [`READ_AGAIN_SECS`] ago is answered from the project
//!   ([`fetched_fresh`]); fetched again with the same bytes, its document is kept as it is.
//! - **The same content at another address is the same document**: both addresses are kept for it.
//! - **An address has one document.** One that now reads as another document (its content became
//!   another page's, or it redirects to a page of other content) leaves none of its own behind: the
//!   document whose path it was is dropped with its passages, and any other address that shared it is
//!   fetched afresh.
//! - **Never the folder's.** Mapping a folder never marks a fetched document missing, and the map does
//!   not extract or summarise one ([`crate::folder_documents`]).
//!
//! Nothing here fetches: the bytes arrive from the caller, which read them through the egress gateway.

use crate::{
    Caps, DocState, Document, FileProblem, Parsed, Parser, Result, chunk_text, doc_id, parse,
};
use cc_catalogue::Catalogued;
use cc_store::{ProjectStore, StoreError, Val};
use sha2::{Digest, Sha256};
use std::path::Path;

/// The origin of a document read from the web; a folder's file is of origin `folder`.
pub const FETCHED: &str = "fetched";

/// How long a page read is kept before its address is fetched again: 7 days.
pub const READ_AGAIN_SECS: u64 = 7 * 24 * 60 * 60;

/// The level of a page read from the web, as the sensitivity levels name it.
pub const PUBLIC: &str = "public";

/// Where a document of origin "fetched" came from. Its address is its document's path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// The host it was read from, with its port when that is not the scheme's own.
    pub host: String,
    /// When it was last fetched, in seconds since 1970 by the clock of whoever fetched it.
    pub at: u64,
    /// The same, as `2026-11-10 14:02 UTC`.
    pub at_words: String,
    /// The search that found it, when one did.
    pub query: Option<String>,
    /// Other addresses the same content was read at.
    pub also_at: Vec<String>,
}

/// A page as it was fetched, to keep: the address asked for and the address it was read at (another
/// after a redirect), its host, what kind of file its bytes are, the search that found it and when it
/// was fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedPage<'a> {
    pub asked: &'a str,
    pub address: &'a str,
    pub host: &'a str,
    pub kind: &'a str,
    pub query: Option<&'a str>,
    pub at: u64,
}

/// What keeping a fetched page did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// A new document: nothing in the project held this address or this content.
    New,
    /// The content is a document's already (this address's as it was, or another address's): the
    /// document is kept as it is, with this address and the time it was fetched.
    Same,
    /// The address's document was read again, its content having changed.
    Changed,
}

/// A document's problem in a page's words: what the catalogue says of a file, said of a page.
fn page_words(problem: &FileProblem) -> String {
    if let FileProblem::NotReadYet { kind } = problem {
        let what = match kind.as_str() {
            "" => "a kind of file the app could not tell".to_string(),
            k if k.contains('/') => format!("a file of type {k}"),
            k => format!("a .{k} file"),
        };
        return format!("Couldn't read this page: it is {what}, which the app does not read yet.");
    }
    let said = problem.entry().message;
    for (file, page) in [
        ("Couldn't open this file", "Couldn't read this page"),
        ("Couldn't open this .", "Couldn't read this page, a ."),
        (
            "Couldn't read this file's text",
            "Couldn't read this page's text",
        ),
        ("Read in part: the file ", "Read in part: the page "),
    ] {
        if let Some(rest) = said.strip_prefix(file) {
            return format!("{page}{rest}");
        }
    }
    said
}

fn secs(at: u64) -> Val {
    Val::Int(i64::try_from(at).unwrap_or(i64::MAX))
}

/// The document kept for a page address, when it was fetched at or after `since` (seconds since 1970):
/// what a read within [`READ_AGAIN_SECS`] is answered from, with no call.
pub fn fetched_since(store: &ProjectStore, address: &str, since: u64) -> Result<Option<Document>> {
    store.migrate(crate::MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT doc_id FROM fetched_page WHERE url = ?1 AND fetched_at >= ?2",
        &[address.into(), secs(since)],
    )?;
    let Some(id) = rows.first().map(|r| r.text(0)).transpose()? else {
        return Ok(None);
    };
    Ok(crate::documents(store)?.into_iter().find(|d| d.id == id))
}

/// The document kept for a page address fetched under [`READ_AGAIN_SECS`] before `now`: read once, it
/// is answered from the project until then.
pub fn fetched_fresh(store: &ProjectStore, address: &str, now: u64) -> Result<Option<Document>> {
    fetched_since(store, address, now.saturating_sub(READ_AGAIN_SECS - 1))
}

/// Keeps a fetched page as a document of the project. Its bytes are written to `scratch` for `parser`
/// to read under `caps` (the app's is the parser worker, in the sandbox under the parser's policy), and
/// removed once read. Content the project already holds from the web keeps its document; an address
/// whose content changed has its document read again, and one that now reads as another document
/// leaves none of its own behind. A page that cannot be read is kept listed with why, like a file that
/// cannot; so is one given to a parser that would read it outside the sandbox
/// ([`Parser::outside_sandbox`]), which is handed none of its bytes.
pub fn keep_fetched(
    store: &ProjectStore,
    parser: &dyn Parser,
    scratch: &Path,
    page: &FetchedPage<'_>,
    bytes: Vec<u8>,
    caps: &Caps,
) -> Result<(Document, Kept)> {
    store.migrate(crate::MIGRATIONS)?;
    let db = store.db();
    let sha = hex::encode(Sha256::digest(&bytes));
    let size = bytes.len() as u64;
    let kept = |id: &str, how: Kept| -> Result<(Document, Kept)> {
        let doc = crate::documents(store)?
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| StoreError::Database(format!("the fetched document {id} is gone")))?;
        Ok((doc, how))
    };

    // The same content, read before at this address or another: the same document.
    let same = db.rows(
        "SELECT id FROM document WHERE origin = ?1 AND sha256 = ?2 AND excluded_at IS NULL
         ORDER BY mapped_at, id LIMIT 1",
        &[FETCHED.into(), sha.as_str().into()],
    )?;
    if let Some(id) = same.first().map(|r| r.text(0)).transpose()? {
        db.tx(|tx| {
            drop_left(tx, id, page)?;
            note_addresses(tx, id, page)
        })?;
        return kept(id, Kept::Same);
    }

    // New content. The address's own document is read again; an address that shared another's
    // document, or a new one, gets a document of its own.
    let id = doc_id(page.address);
    let before = db.rows(
        "SELECT 1 FROM document WHERE id = ?1 AND origin = ?2",
        &[id.as_str().into(), FETCHED.into()],
    )?;
    let how = if before.is_empty() {
        Kept::New
    } else {
        Kept::Changed
    };
    let read = if !parse::reads(page.kind) {
        Err(FileProblem::NotReadYet {
            kind: page.kind.to_string(),
        })
    } else if let Some(why) = parser.outside_sandbox() {
        // Bytes from the web are read only inside the sandbox: a parser that would read them
        // outside it is given none. The app asks before it fetches, so it keeps no such page.
        Err(FileProblem::CouldNotOpen(format!(
            "a page from the web is read only inside the sandbox, and {why}"
        )))
    } else {
        read_through(parser, scratch, page.kind, &sha, bytes, caps)
    };
    let (state, words, parsed, chunks, date, note) = match read {
        Err(problem) => (
            DocState::Unreadable,
            Some(page_words(&problem)),
            None,
            Vec::new(),
            None,
            None,
        ),
        Ok(out) => {
            let mut chunks = chunk_text(&out.text);
            let mut in_part = out.in_part;
            if chunks.len() > caps.max_chunks {
                chunks.truncate(caps.max_chunks);
                in_part = Some(FileProblem::TooManyChunks {
                    cap: caps.max_chunks,
                });
            }
            let state = match in_part {
                Some(_) => DocState::ReadInPart,
                None => DocState::Parsed,
            };
            let parsed = Parsed {
                doc_id: id.clone(),
                text: out.text,
                pages: out.pages,
            };
            (
                state,
                in_part.as_ref().map(page_words),
                Some(parsed),
                chunks,
                out.date,
                out.note,
            )
        }
    };
    db.tx(|tx| -> std::result::Result<(), StoreError> {
        crate::write_doc_in(
            tx,
            &id,
            page.address,
            page.kind,
            &sha,
            size,
            state,
            words.clone(),
            parsed.as_ref(),
            &chunks,
            date.clone(),
            note.as_deref(),
            FETCHED,
            // Try again reads a folder's file: a page from the web lists no unread pages (S043).
            None,
        )?;
        // Whatever other address shared this document read other content: it is fetched afresh.
        tx.exec(
            "DELETE FROM fetched_page WHERE doc_id = ?",
            &[id.as_str().into()],
        )?;
        drop_left(tx, &id, page)?;
        note_addresses(tx, &id, page)
    })?;
    crate::restate(store, &id)?;
    kept(&id, how)
}

/// The addresses a page was read at: the one it was read at and, after a redirect, the one asked for.
fn addresses<'a>(page: &FetchedPage<'a>) -> Vec<&'a str> {
    let mut addresses = vec![page.address];
    if page.asked != page.address {
        addresses.push(page.asked);
    }
    addresses
}

/// Drops the document an address of this page had of its own, when the page is kept as another (`id`):
/// the address no longer says what that document holds, so nothing is kept under it. Its text and
/// passages go with it (and their place in the index, by the passages' own triggers), and whatever
/// other address shared it is fetched afresh. Only a document of origin "fetched" is ever dropped.
fn drop_left(
    tx: &cc_store::Tx<'_>,
    id: &str,
    page: &FetchedPage<'_>,
) -> std::result::Result<(), StoreError> {
    for address in addresses(page) {
        let own = doc_id(address);
        if own == id {
            continue;
        }
        let fetched = tx.rows(
            "SELECT 1 FROM document WHERE id = ?1 AND origin = ?2",
            &[own.as_str().into(), FETCHED.into()],
        )?;
        if fetched.is_empty() {
            continue;
        }
        for gone in [
            "DELETE FROM fetched_page WHERE doc_id = ?",
            "DELETE FROM chunk WHERE doc_id = ?",
            "DELETE FROM parsed_document WHERE doc_id = ?",
            "DELETE FROM document WHERE id = ?",
        ] {
            tx.exec(gone, &[own.as_str().into()])?;
        }
    }
    Ok(())
}

/// Records the addresses a page was read at (the one asked for and, after a redirect, the one it was
/// read at) against its document, with its host and when; a search that found it is kept, and one
/// kept before stays when this read has none.
fn note_addresses(
    tx: &cc_store::Tx<'_>,
    id: &str,
    page: &FetchedPage<'_>,
) -> std::result::Result<(), StoreError> {
    for address in addresses(page) {
        tx.exec(
            "INSERT INTO fetched_page (url, doc_id, host, fetched_at, query) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (url) DO UPDATE SET doc_id = excluded.doc_id, host = excluded.host,
                 fetched_at = excluded.fetched_at, query = COALESCE(excluded.query, query)",
            &[
                address.into(),
                id.into(),
                page.host.into(),
                secs(page.at),
                page.query.into(),
            ],
        )?;
    }
    Ok(())
}

/// Reads a page's bytes through `parser`, which reads a file: the bytes are written under `scratch`,
/// read there and removed.
fn read_through(
    parser: &dyn Parser,
    scratch: &Path,
    kind: &str,
    sha: &str,
    bytes: Vec<u8>,
    caps: &Caps,
) -> std::result::Result<parse::ParseOut, FileProblem> {
    let size = bytes.len() as u64;
    if size > caps.max_file_bytes {
        return Err(FileProblem::TooLarge {
            bytes: size,
            cap: caps.max_file_bytes,
        });
    }
    let file = scratch.join(format!("{sha}.{kind}"));
    std::fs::create_dir_all(scratch)
        .and_then(|()| std::fs::write(&file, &bytes))
        .map_err(|e| {
            FileProblem::CouldNotOpen(format!("it could not be put by for its reader: {e}"))
        })?;
    let out = parser.parse(kind, &file, bytes, caps);
    let _ = std::fs::remove_file(&file);
    out
}

/// What each fetched document's row says, by document id, for [`crate::documents`].
pub(crate) fn fetched_by_document(
    store: &ProjectStore,
) -> Result<std::collections::BTreeMap<String, Fetched>> {
    let rows = store.db().rows(
        "SELECT d.id, d.path, f.url, f.host, f.fetched_at,
                strftime('%Y-%m-%d %H:%M UTC', f.fetched_at, 'unixepoch'), f.query
         FROM fetched_page f JOIN document d ON d.id = f.doc_id
         ORDER BY d.id, f.url",
        &[],
    )?;
    let mut out: std::collections::BTreeMap<String, Fetched> = Default::default();
    for r in &rows {
        let (id, path, url) = (r.text(0)?, r.text(1)?, r.text(2)?);
        let entry = out.entry(id.to_string()).or_insert_with(|| Fetched {
            host: String::new(),
            at: 0,
            at_words: String::new(),
            query: None,
            also_at: Vec::new(),
        });
        if url == path {
            entry.host = r.text(3)?.to_string();
            entry.at = u64::try_from(r.int(4)?).unwrap_or(0);
            entry.at_words = r.opt_text(5)?.unwrap_or_default().to_string();
            entry.query = r.opt_text(6)?.map(str::to_string);
        } else {
            entry.also_at.push(url.to_string());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
