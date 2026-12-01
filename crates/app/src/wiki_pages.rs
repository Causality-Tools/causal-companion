//! The person's own pages in the Wiki's folder, written and changed from the Wiki's view (S216).
//!
//! A page the person writes is a Markdown file in the project's Wiki folder (ADR 0121), with no seal: it
//! is theirs, indexed as it stands, and no map writes over it at a path of its own. Here the window's
//! New page and Edit write that file and bring the index up to it at once.
//!
//! - **Only a page of the person's is changed here.** A page the app writes from the map would be
//!   written again by the next map, so it is not opened for editing; a note goes beside it instead.
//! - **A new page is a file at the top of the Wiki's folder**, named from its title. A name already
//!   there, in any case, is refused, an app's own page among them.
//! - **Nothing is written outside the folder or through a link.**
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Wiki.md (The Wiki view, Who writes what).

use crate::{AppError, Result};
use cc_catalogue::{Catalogued, Entry};
use cc_codex::Codex;
use cc_store::ProjectStore;
use std::path::{Path, PathBuf};

/// A page of the person's as its file holds it, for the view's editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSource {
    /// The page's path in the Wiki, its file's path inside the folder.
    pub path: String,
    /// The file's whole text, as it stands.
    pub text: String,
}

fn refused(problem: &'static str, message: String, next: &'static str) -> AppError {
    AppError::Work(Entry::new(problem, message, next))
}

fn codex_error(e: cc_codex::CodexError) -> AppError {
    AppError::Work(e.entry())
}

/// The Wiki's folder, started and read if it was not, and there to write into.
fn folder(store: &ProjectStore) -> Result<PathBuf> {
    crate::wiki_folder::read(store);
    let none = || {
        refused(
            "wiki/no-folder",
            "This project's Wiki is not kept as a folder, so a page cannot be written here."
                .to_string(),
            "Give the project a Working Folder, or see what the Wiki's view says of its folder.",
        )
    };
    let folder = crate::wiki_folder::kept(store)?.ok_or_else(none)?;
    // Made inside a Working Folder that is there, never the Working Folder with it.
    if !folder.is_dir() {
        if !folder.parent().is_some_and(Path::is_dir) {
            return Err(none());
        }
        std::fs::create_dir(&folder).map_err(|e| unwritten(&folder, &e))?;
    }
    Ok(folder)
}

fn unwritten(file: &Path, e: &std::io::Error) -> AppError {
    refused(
        "wiki/page-unwritten",
        format!("{} could not be written: {e}.", file.display()),
        "Your text is still in the editor: check the folder can be written to, then save again.",
    )
}

/// The file a page at `path` is, inside the folder and led out of it by no link.
fn file_of(folder: &Path, path: &str) -> Result<PathBuf> {
    let confined =
        cc_tools::confined(folder, path, "wiki").map_err(|e| AppError::Work(e.entry()))?;
    Ok(confined.file)
}

/// A page's file name from its title: its letters and digits, each run of spaces or dashes a dash.
fn file_name(title: &str) -> Option<String> {
    let mut name = String::new();
    for c in title.trim().chars() {
        if c.is_alphanumeric() {
            name.push(c);
        } else if (c.is_whitespace() || c == '-' || c == '_') && !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name.trim_matches('-');
    (!name.is_empty()).then(|| format!("{name}.md"))
}

fn checked(text: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(refused(
            "wiki/page-empty",
            "A page needs some text.".to_string(),
            "Write the page, then save it.",
        ));
    }
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > cc_codex::PAGE_BYTES {
        return Err(refused(
            "wiki/page-too-long",
            "This page is over a megabyte, which is more than the Wiki reads as a page."
                .to_string(),
            "Split it into shorter pages.",
        ));
    }
    Ok(())
}

/// Writes the file whole through one beside it, so a failed save leaves the page as it was.
fn put(file: &Path, text: &str) -> Result<()> {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let beside = file.with_file_name(format!(".{name}.saving"));
    let mut text = text.to_string();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    std::fs::write(&beside, text).map_err(|e| unwritten(file, &e))?;
    std::fs::rename(&beside, file).map_err(|e| {
        let _ = std::fs::remove_file(&beside);
        unwritten(file, &e)
    })
}

/// New page (S216): a page of the person's, written as a file at the top of the Wiki's folder and
/// indexed at once. Its path is returned. Refused with no title, with no text, or when a file of that
/// name, in any case, is already there.
pub fn write_new(store: &ProjectStore, title: &str, text: &str) -> Result<String> {
    let title = title.trim();
    let name = file_name(title).ok_or_else(|| {
        refused(
            "wiki/page-untitled",
            "A page needs a title with at least one letter or digit.".to_string(),
            "Give the page a title.",
        )
    })?;
    checked(text)?;
    let folder = folder(store)?;
    let taken = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(&name));
    if taken {
        return Err(refused(
            "wiki/page-exists",
            format!("The Wiki already has a page named {name}."),
            "Give this page another title, or open that page and change it.",
        ));
    }
    // The title heads the page unless the person's text already opens with a heading of its own.
    let headed = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| l.trim_start().starts_with("# "));
    let whole = match headed {
        true => text.to_string(),
        false => format!("# {title}\n\n{}", text.trim_start_matches('\n')),
    };
    put(&file_of(&folder, &name)?, &whole)?;
    crate::wiki_folder::read(store);
    Ok(name)
}

/// The page at `path` when it is the person's, or why it is not opened for editing.
fn theirs(store: &ProjectStore, path: &str) -> Result<PathBuf> {
    let folder = folder(store)?;
    let codex = Codex::new(store).map_err(codex_error)?;
    if !codex.is_the_persons(path).map_err(codex_error)? {
        return Err(refused(
            "wiki/page-not-yours",
            format!(
                "{path} is written by the app from the project's map, and the next map would write it again."
            ),
            "Add a note under the page, or write a page of your own.",
        ));
    }
    file_of(&folder, path)
}

/// A page of the person's as its file holds it, to edit (S216).
pub fn source(store: &ProjectStore, path: &str) -> Result<PageSource> {
    let file = theirs(store, path)?;
    let text = std::fs::read_to_string(&file).map_err(|e| {
        refused(
            "wiki/page-unread",
            format!("{} could not be read: {e}.", file.display()),
            "Check the file is still there and is text.",
        )
    })?;
    Ok(PageSource {
        path: path.to_string(),
        text,
    })
}

/// Save (S216): the person's page takes `text` as its file's whole text, and is indexed at once.
pub fn save(store: &ProjectStore, path: &str, text: &str) -> Result<()> {
    checked(text)?;
    put(&theirs(store, path)?, text)?;
    crate::wiki_folder::read(store);
    Ok(())
}
