//! Where a project's Wiki is kept (ADR 0121, S336): a folder of Markdown files inside the project's
//! Working Folder, named `wiki`. The files are the truth and the project's file indexes them
//! ([`cc_codex::Codex::read_folder`]).
//!
//! - **The folder is started by the person's act in the window**, never by a map or a run: making a
//!   project, or opening its Wiki ([`start`]). A project the `harness` command made, and has only
//!   ever worked, keeps its pages in rows alone until then (`assumption`, the product owner's to
//!   decide). Once started it is the project's, whoever writes: the window, a map or `harness`.
//! - **A folder named `wiki` already there, in any case, is taken as the Wiki**: its pages are the
//!   person's, indexed as they stand, and the app's own are written beside them.
//! - **A `wiki` that is a link is not taken** (`assumption`): the app writes nothing through a link,
//!   so the pages stay in rows alone and the Wiki says why.
//! - **A map passes the folder over** ([`crate::folders::roots`]): a page orients and is never
//!   evidence.
//! - **Maps and runs read it back first** ([`read_kept`]), so a page changed in another editor is what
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
/// keeps one; or a link named `wiki`, in any case, which is not taken as the Wiki and is not read as
/// documents either (`assumption`, until the product owner rules on a linked wiki): what it leads to
/// may be someone's own wiki, which orients and is never evidence.
pub(crate) fn passed_over(store: &ProjectStore, working: &Path) -> Result<Option<String>> {
    if let Some(name) = kept(store)?
        .filter(|w| w.parent() == Some(working))
        .and_then(|w| w.file_name().map(|n| n.to_string_lossy().into_owned()))
    {
        return Ok(Some(name));
    }
    Ok(std::fs::read_dir(working)
        .into_iter()
        .flatten()
        .flatten()
        .find(|e| {
            e.file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(WIKI_DIR)
                && e.file_type().is_ok_and(|t| t.is_symlink())
        })
        .map(|e| e.file_name().to_string_lossy().into_owned()))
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

/// Before a map or a run: the index of a project that keeps a folder is brought up to it, so a page
/// changed outside the app is read as it stands. Never starts a folder and never fails the work: a
/// folder that cannot be read leaves its note ([`Codex::folder_notes`]) and the work goes on.
pub(crate) fn read_kept(store: &ProjectStore) -> Option<FolderRead> {
    Codex::new(store).and_then(|c| c.read_folder()).ok()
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
