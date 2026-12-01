//! Where a project's Wiki is kept (ADR 0121, S336): a folder of Markdown files inside the project's
//! Working Folder, named `wiki`. The files are the truth and the project's file indexes them
//! ([`cc_codex::Codex::read_folder`]).
//!
//! - **Every project that has a Working Folder keeps its Wiki there** (the product owner's ruling of
//!   30 November 2026): the folder is started when the project is made, and for a project made
//!   before, the first time it is mapped, asked or its Wiki opened ([`start`], [`read`]), whether
//!   from the window or the `harness` command.
//! - **A folder named `wiki` already there, in any case, is taken as the Wiki**: its pages are the
//!   person's, indexed as they stand, and the app's own are written beside them.
//! - **A `wiki` that is a link is not taken**: it is another source, mapped as any link in the
//!   Working Folder is. The app writes nothing through a link, so the project's own pages then stay in
//!   rows alone and the Wiki says why.
//! - **A map passes the folder over** ([`crate::folders::roots`]): a page orients and is never
//!   evidence.
//! - **Maps and runs read it back first** ([`read`]), so a page changed in another editor is what
//!   the work reads. No folder is watched (`assumption`).
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Wiki.md (The folder).

use crate::{AppError, Result};
use cc_catalogue::Catalogued;
use cc_codex::{Codex, FolderNote, FolderRead};
use cc_store::ProjectStore;
use std::path::{Path, PathBuf};

/// The Wiki's folder in a Working Folder, when none of that name in any case is there yet.
pub const WIKI_DIR: &str = "wiki";

/// A project's Wiki folder as the window says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiFolder {
    /// Where the pages are files, when they are.
    pub folder: Option<PathBuf>,
    /// The state in the person's words.
    pub words: String,
    /// What the person should know about the folder and its files, by page.
    pub notes: Vec<FolderNote>,
    /// What this reading of the folder did.
    pub read: FolderRead,
}

fn codex_error(e: cc_codex::CodexError) -> AppError {
    AppError::Work(e.entry())
}

/// Where the Wiki of a project working in `working` is or would be: the folder there named `wiki` in
/// any case, or `wiki`. `Err` says why there can be none: the name is taken by a link, or by a file.
fn place(working: &Path) -> std::result::Result<PathBuf, String> {
    let named = std::fs::read_dir(working)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name())
        .find(|n| n.to_string_lossy().eq_ignore_ascii_case(WIKI_DIR));
    let Some(name) = named else {
        return Ok(working.join(WIKI_DIR));
    };
    let at = working.join(&name);
    match std::fs::symlink_metadata(&at) {
        Ok(m) if m.file_type().is_symlink() => Err(format!(
            "{} is a link, and the app writes nothing through a link, so this project's Wiki pages are kept in the project's file and not as files there.",
            at.display()
        )),
        Ok(m) if m.is_dir() => Ok(at),
        _ => Err(format!(
            "{} is not a folder, so this project's Wiki pages are kept in the project's file and not as files there.",
            at.display()
        )),
    }
}

/// The name at the top of `working` that a map passes over: the Wiki's folder there, when the project
/// keeps one. A link named `wiki` is not the Wiki: it is another source, read as any link in the
/// Working Folder is (the product owner's ruling of 30 November 2026).
pub(crate) fn passed_over(store: &ProjectStore, working: &Path) -> Result<Option<String>> {
    Ok(kept(store)?
        .filter(|w| w.parent() == Some(working))
        .and_then(|w| w.file_name().map(|n| n.to_string_lossy().into_owned())))
}

/// The pages the person wrote in the project's Wiki, by path in it: documents too (ADR 0123, S344).
///
/// A page the Companion itself made there, on the person's yes, and that holds only what its own writes
/// left, is not one of them: it is the app's own words, and no evidence. Once the person has edited it,
/// it is theirs.
pub(crate) fn the_persons_own(store: &ProjectStore) -> Result<Vec<String>> {
    let Some(folder) = kept(store)? else {
        return Ok(Vec::new());
    };
    Ok(Codex::new(store)
        .and_then(|c| c.the_persons_own())
        .map_err(codex_error)?
        .into_iter()
        .filter(|page| !crate::changes::is_own(store, &folder.join(page)))
        .collect())
}

/// Where the project's Wiki is kept as a folder, if it is.
pub fn kept(store: &ProjectStore) -> Result<Option<PathBuf>> {
    cc_codex::wiki_folder(store).map_err(codex_error)
}

/// The person's act (S336): keeps the project's Wiki as a folder in its Working Folder from now on,
/// and brings its index up to the folder. A project with no Working Folder keeps rows alone.
pub fn start(store: &ProjectStore) -> Result<WikiFolder> {
    let mut why_not = None;
    let folder = match crate::folders::working_folder(store)? {
        Some(working) => match place(&working) {
            Ok(folder) => Some(folder),
            Err(why) => {
                why_not = Some(why);
                None
            }
        },
        None => None,
    };
    cc_codex::keep_wiki_in(store, folder.as_deref()).map_err(codex_error)?;
    let read = Codex::new(store)
        .and_then(|c| c.read_folder())
        .map_err(codex_error)?;
    let mut state = said(store, read)?;
    if let Some(why) = why_not {
        state.words = why;
    }
    Ok(state)
}

/// After the Working Folder changed: a project that keeps its Wiki as a folder keeps it in the new
/// one, every page written there by the next reading; the old folder's files are left as they are.
pub(crate) fn follow(store: &ProjectStore) -> Result<()> {
    if kept(store)?.is_none() {
        return Ok(());
    }
    let folder = crate::folders::working_folder(store)?.and_then(|w| place(&w).ok());
    cc_codex::keep_wiki_in(store, folder.as_deref()).map_err(codex_error)?;
    Ok(())
}

/// When a project is made, and before a map or a run: its Wiki is kept as a folder in its Working
/// Folder, started now if it was not, and its index is brought up to the folder, so a page changed
/// outside the app is read as it stands. Never fails the work: a folder that cannot be made or read
/// leaves its note ([`Codex::folder_notes`]) and the work goes on.
pub(crate) fn read(store: &ProjectStore) -> Option<FolderRead> {
    start(store).ok().map(|kept| kept.read)
}

/// The folder as it stands, without reading it.
pub fn state(store: &ProjectStore) -> Result<WikiFolder> {
    said(store, FolderRead::default())
}

fn said(store: &ProjectStore, read: FolderRead) -> Result<WikiFolder> {
    let codex = Codex::new(store).map_err(codex_error)?;
    let folder = codex.folder().map(Path::to_path_buf);
    let words = match &folder {
        Some(f) => format!(
            "The Wiki is the folder {}: each page is a Markdown file there, yours to read and change in any editor.",
            f.display()
        ),
        None => {
            "This project's Wiki pages are kept in the project's file, not as files in a folder."
                .to_string()
        }
    };
    Ok(WikiFolder {
        folder,
        words,
        notes: codex.folder_notes().map_err(codex_error)?,
        read,
    })
}
