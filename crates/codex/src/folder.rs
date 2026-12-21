//! The Wiki as a folder of Markdown files (ADR 0121, S335). A page is one file, `<folder>/<path>`, and
//! the files are the truth: the rows of `codex_page` are an index of them, written after the file and
//! rebuilt from the folder at any time. Where the two differ, the file wins.
//!
//! - **A page the app writes** carries its title, its description, who wrote it, what it was written
//!   from and when in front matter, and a `seal`: the SHA-256 of all of that and its body. A file whose
//!   seal still holds is the app's own, as it left it, and a run may write it again.
//! - **Any other file is the person's**: one with no seal (a page they wrote), or one whose seal no
//!   longer holds (a page of the app's they changed). It is indexed as they wrote it and never removed.
//!   The folder is the project's, taken over (the product owner's ruling of 30 November 2026): at a
//!   path a run writes, the run's page takes the place of theirs, after a copy of theirs is kept under
//!   `Backups/wiki` in the Working Folder and the page says so in the notes ([`Codex::folder_notes`]).
//!   A page at any other path stays theirs, untouched.
//! - **A file added, changed or removed outside the app** is indexed again by [`Codex::read_folder`],
//!   which also writes out any page the index holds and the folder never had: a project made before
//!   the folder was, or a page whose file could not be written.
//!
//! A project with no folder kept ([`keep_wiki_in`]) has its pages in rows alone, as before. Only
//! `codex_page` rows reach the folder: a chapter's text, the evidence and the person's typed notes stay
//! rows.
//!
//! Specified on the Causal Companion wiki: Project-Wiki.md (The folder).

use crate::{Basis, Codex, CodexError, Page, Result, Writer, check_path, iso_8601};
use cc_store::ProjectStore;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Who wrote a page whose file carries no seal that holds: the person.
pub const PERSON: &str = "the person";
/// What a page of the person's describes as of: it is theirs, and no row makes it out of date.
pub const BY_HAND: &str = "by hand";
/// What a page of the person's is described as when it says nothing a description can be taken from.
const NO_DESCRIPTION: &str = "A page written by hand.";
/// The most characters a description taken from a page's first words holds.
const DESCRIPTION_CHARS: usize = 160;
/// The largest file indexed as a page, in bytes (`assumption`): a larger one is named and left.
pub const PAGE_BYTES: u64 = 1_048_576;
/// How deep the folder is read.
const DEPTH: usize = 12;
/// The line the app's own pages open their front matter with, for whoever opens the file.
const SAID: &str = "# Written by Causal Companion. Change it and your words are read as you wrote them; when a map writes this page again, yours are kept as a copy under Backups/wiki.";

/// What a note beside the folder is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteKind {
    /// The file was the person's at a path a run writes: the run's page took its place and a copy of
    /// theirs was kept, or, the copy not kept, the run's page was held back.
    Held,
    /// The page's file could not be written; the page is kept in the index and written out later.
    Unwritten,
    /// A file in the folder could not be indexed as a page.
    Unread,
    /// The folder itself could not be read or made.
    Folder,
}

impl NoteKind {
    fn key(self) -> &'static str {
        match self {
            NoteKind::Held => "held",
            NoteKind::Unwritten => "unwritten",
            NoteKind::Unread => "unread",
            NoteKind::Folder => "folder",
        }
    }
    fn of(key: &str) -> Self {
        match key {
            "held" => NoteKind::Held,
            "unwritten" => NoteKind::Unwritten,
            "unread" => NoteKind::Unread,
            _ => NoteKind::Folder,
        }
    }
}

/// Something the person should know about a page's file, in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderNote {
    /// The page's path in the Wiki; empty for a note about the folder itself.
    pub path: String,
    pub kind: NoteKind,
    pub why: String,
}

/// What one reading of the folder did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderRead {
    /// Files indexed: added or changed outside the app, or found again after the index was lost.
    pub indexed: usize,
    /// Pages written out because the folder never had them.
    pub written_out: usize,
    /// Pages taken out of the index because their file was removed.
    pub removed: usize,
    /// Files already as the index has them.
    pub unchanged: usize,
}

impl FolderRead {
    /// Whether the reading changed the index or the folder.
    pub fn changed(&self) -> bool {
        self.indexed + self.written_out + self.removed > 0
    }
}

/// Keeps where a project's Wiki is: a folder, or `None` for rows alone. Whether it changed. A folder
/// that changes forgets what the old one held, so every page is written out into the new one by the
/// next [`Codex::read_folder`]; the old folder's files are left as they are, the person's to keep.
pub fn keep_wiki_in(store: &ProjectStore, folder: Option<&Path>) -> Result<bool> {
    store.migrate(crate::MIGRATIONS)?;
    let now = wiki_folder_of(store)?;
    if now.as_deref() == folder {
        return Ok(false);
    }
    store.db().tx(|tx| -> Result<()> {
        tx.exec("DELETE FROM codex_wiki_folder", &[])?;
        if let Some(folder) = folder {
            tx.exec(
                "INSERT INTO codex_wiki_folder (id, path) VALUES (1, ?)",
                &[folder.display().to_string().into()],
            )?;
        }
        tx.exec("DELETE FROM codex_file", &[])?;
        tx.exec("DELETE FROM codex_folder_note", &[])?;
        Ok(())
    })?;
    Ok(true)
}

/// Where a project's Wiki is kept, if in a folder ([`keep_wiki_in`]).
pub fn wiki_folder(store: &ProjectStore) -> Result<Option<PathBuf>> {
    store.migrate(crate::MIGRATIONS)?;
    wiki_folder_of(store)
}

pub(crate) fn wiki_folder_of(store: &ProjectStore) -> Result<Option<PathBuf>> {
    let rows = store
        .db()
        .rows("SELECT path FROM codex_wiki_folder WHERE id = 1", &[])?;
    Ok(match rows.first() {
        Some(r) => Some(PathBuf::from(r.text(0)?)),
        None => None,
    })
}

/// A value as a YAML double-quoted scalar.
fn yaml(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A front-matter value as written: a double-quoted scalar with its escapes undone, a single-quoted
/// one, or plain words.
fn unyaml(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(inner) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        out.push(c);
                    }
                }
                Some(c) => out.push(c),
                None => {}
            }
        }
        return out;
    }
    if let Some(inner) = raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        return inner.replace("''", "'");
    }
    raw.to_string()
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The seal of a page as the app writes it: one hash over where its file is and everything it says.
fn seal(page: &Page, basis: &str, written_at: &str) -> String {
    let mut h = Sha256::new();
    for part in [
        // Its path too: a copy of the app's page under another name is the person's, not the app's.
        page.path.as_str(),
        page.title.as_str(),
        page.description.as_str(),
        page.written_by_run.as_str(),
        page.as_of.as_str(),
        basis,
        written_at,
        page.body_md.as_str(),
    ] {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part.as_bytes());
    }
    hex::encode(h.finalize())
}

/// A page as its file holds it. `page.as_of` is the mark the row keeps and `page.written_at` when it
/// was written.
fn render(page: &Page) -> String {
    let basis = page.basis.to_text();
    let written_at = iso_8601(&page.written_at);
    format!(
        "---\n{SAID}\ntitle: {}\ndescription: {}\nwritten_by: {}\nas_of: {}\nwritten_from: {}\nwritten_at: {}\nseal: {}\n---\n\n{}",
        yaml(&page.title),
        yaml(&page.description),
        yaml(&page.written_by_run),
        yaml(&page.as_of),
        yaml(&basis),
        yaml(&written_at),
        yaml(&seal(page, &basis, &written_at)),
        page.body_md
    )
}

/// A file's front matter, by key, and the text after it. A file with none gives no keys and all of
/// its text.
fn front_matter(text: &str) -> (BTreeMap<String, String>, &str) {
    let mut keys = BTreeMap::new();
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (keys, text);
    };
    let mut at = 0;
    let mut closed = None;
    for line in rest.split_inclusive('\n') {
        let said = line.trim_end_matches(['\n', '\r']);
        at += line.len();
        if said == "---" {
            closed = Some(at);
            break;
        }
        if said.starts_with('#') || said.starts_with([' ', '\t', '-']) {
            continue;
        }
        if let Some((key, value)) = said.split_once(':') {
            keys.insert(key.trim().to_string(), unyaml(value));
        }
    }
    match closed {
        Some(end) => {
            let body = &rest[end..];
            // The one blank line the app leaves after its front matter is not the page's.
            let body = body
                .strip_prefix("\r\n")
                .or_else(|| body.strip_prefix('\n'))
                .unwrap_or(body);
            (keys, body)
        }
        // Front matter never closed is no front matter: the whole file is the page.
        None => (BTreeMap::new(), text),
    }
}

/// A file's name as a title: its stem, with the hyphens and underscores a file name stands words
/// apart with read as spaces.
fn title_of(path: &str) -> String {
    let stem = path
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .trim_end_matches(".md");
    let words = stem.replace(['-', '_'], " ");
    let words = words.trim();
    if words.is_empty() {
        path.to_string()
    } else {
        words.to_string()
    }
}

/// The first words of a page that say something: its first line that is no heading, rule, table,
/// picture or fence, cut to [`DESCRIPTION_CHARS`].
fn first_words(body: &str) -> Option<String> {
    let line = body.lines().map(str::trim).find(|l| {
        !l.is_empty()
            && !l.starts_with(['#', '|', '!', '<', '`', '~', '['])
            && !l.chars().all(|c| matches!(c, '-' | '*' | '_' | '=' | ' '))
    })?;
    let mut said: String = line.chars().take(DESCRIPTION_CHARS).collect();
    if line.chars().count() > DESCRIPTION_CHARS {
        said.push('…');
    }
    Some(said)
}

/// A count of seconds since 1970 as an ISO 8601 UTC date and time.
fn iso_of(secs: u64) -> String {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // The civil date of a day number (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// A file read as a page, and whether it is the app's own as the app left it.
fn page_of(path: &str, text: &str, modified: &str) -> (Page, bool) {
    let (keys, body) = front_matter(text);
    let get = |k: &str| keys.get(k).map(String::as_str).unwrap_or_default();
    let sealed = Page {
        path: path.to_string(),
        title: get("title").to_string(),
        description: get("description").to_string(),
        body_md: body.to_string(),
        written_by_run: get("written_by").to_string(),
        as_of: get("as_of").to_string(),
        basis: Basis::parse(get("written_from")),
        written_at: get("written_at").to_string(),
        ..Page::default()
    };
    let whole = !sealed.title.trim().is_empty()
        && !sealed.description.trim().is_empty()
        && !sealed.written_by_run.trim().is_empty()
        && !sealed.as_of.trim().is_empty()
        && !sealed.written_at.trim().is_empty();
    if whole && get("seal") == seal(&sealed, get("written_from"), &sealed.written_at) {
        return (sealed, true);
    }
    // The person's: a page they wrote, or one of the app's they changed.
    let title = Some(get("title").trim())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .or_else(|| {
            body.lines()
                .find_map(|l| l.trim().strip_prefix("# "))
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
        })
        .unwrap_or_else(|| title_of(path));
    let description = Some(get("description").trim())
        .filter(|d| !d.is_empty())
        .map(str::to_string)
        .or_else(|| first_words(body))
        .unwrap_or_else(|| NO_DESCRIPTION.to_string());
    (
        Page {
            path: path.to_string(),
            title,
            description,
            body_md: body.to_string(),
            written_by_run: PERSON.to_string(),
            as_of: BY_HAND.to_string(),
            basis: Basis::None,
            written_at: modified.to_string(),
            ..Page::default()
        },
        false,
    )
}

/// The folder a copy of a file is kept in beside it before the Companion first changes it: never a
/// page, wherever it is in the Wiki's folder (S352).
const BACKUPS: &str = "Backups";

/// Every Markdown file under `dir`, by its path in the Wiki. Hidden files and folders (version
/// control's among them), links, and the copies kept in a `Backups` folder are passed over.
fn walk(root: &Path, dir: &Path, depth: usize, out: &mut BTreeMap<String, PathBuf>) {
    if depth > DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if name != BACKUPS {
                walk(root, &e.path(), depth + 1, out);
            }
        } else if meta.is_file() && name.ends_with(".md") {
            let rel = e
                .path()
                .strip_prefix(root)
                .map(|p| {
                    p.components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/")
                })
                .unwrap_or(name);
            out.insert(rel, e.path());
        }
    }
}

/// What a write of a page's file came to.
pub(crate) enum Filed {
    /// No folder is kept, or the file is written: the row follows.
    Go,
    /// The file is the person's: their page is indexed as it stands, and the row is not the run's.
    Held,
}

impl Codex<'_> {
    /// The folder this project's Wiki is kept in, if one is.
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// Writes a page's file before its row (S335). The page carries the mark and the time its row
    /// will. A file there that is the person's is copied aside first and then written over (S337);
    /// only when the copy cannot be kept is the run's page held back and theirs indexed as it stands. A file that cannot be written is noted, and the row
    /// is still written, to be written out by the next [`Codex::read_folder`].
    pub(crate) fn file(&self, page: &Page) -> Result<Filed> {
        let Some(folder) = &self.folder else {
            return Ok(Filed::Go);
        };
        let file = folder.join(&page.path);
        // Where the person's own page was kept, when this write takes its place.
        let mut replaced: Option<String> = None;
        // The folder is made inside a Working Folder that is there, never the Working Folder with it:
        // one on a disk not here just now is not made again somewhere else.
        if !folder.parent().is_some_and(Path::is_dir) {
            self.note(&page.path, NoteKind::Unwritten, &no_place(&file))?;
            return Ok(Filed::Go);
        }
        // Nothing is written through a link: what it points at is not the Wiki's to write.
        if through_a_link(folder, &page.path) {
            self.note(&page.path, NoteKind::Unwritten, &by_a_link(&file))?;
            return Ok(Filed::Go);
        }
        match std::fs::read(&file) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                let (theirs, ours) = page_of(&page.path, &text, &modified(&file));
                if !ours {
                    // The Wiki's folder is the project's, taken over (the product owner's ruling of
                    // 30 November 2026): at a path a run writes, the run's page takes the place of
                    // the person's. Their words are kept as a copy first; were that copy not kept,
                    // the page would be held back and stay theirs.
                    match keep_copy(folder, &page.path, &bytes) {
                        Ok(copy) => replaced = Some(copy),
                        Err(e) => {
                            self.put_row(&theirs)?;
                            self.keep_file_hash(&page.path, &sha256(&bytes))?;
                            self.note(
                                &page.path,
                                NoteKind::Held,
                                &format!(
                                    "{} is yours, and a copy of it could not be kept ({e}), so what a run wrote for it was not written over it.",
                                    page.path
                                ),
                            )?;
                            return Ok(Filed::Held);
                        }
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                self.note(&page.path, NoteKind::Unwritten, &unwritten(&file, &e))?;
                return Ok(Filed::Go);
            }
        }
        let bytes = render(page).into_bytes();
        match crate::mirror::write_whole(&file, &bytes) {
            Ok(()) => {
                self.keep_file_hash(&page.path, &sha256(&bytes))?;
                self.store.db().exec(
                    "DELETE FROM codex_folder_note WHERE path = ? AND kind = 'unwritten'",
                    &[page.path.as_str().into()],
                )?;
                if let Some(copy) = replaced {
                    self.note(
                        &page.path,
                        NoteKind::Held,
                        &format!(
                            "{} was yours: a run wrote its own page in its place, and yours is kept as {copy}.",
                            page.path
                        ),
                    )?;
                }
            }
            Err(e) => self.note(&page.path, NoteKind::Unwritten, &unwritten(&file, &e))?,
        }
        Ok(Filed::Go)
    }

    /// Whether a page that is going may take its row with it: its file is removed when it is the
    /// app's own, and a file that is the person's stays, with its row.
    pub(crate) fn unfile(&self, path: &str) -> Result<bool> {
        let Some(folder) = &self.folder else {
            return Ok(true);
        };
        let file = folder.join(path);
        // What lies behind a link is never removed: the row goes, the file is not looked at.
        if through_a_link(folder, path) {
            self.store
                .db()
                .exec("DELETE FROM codex_file WHERE path = ?", &[path.into()])?;
            self.clear_notes(path)?;
            return Ok(true);
        }
        match std::fs::read(&file) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                let (theirs, ours) = page_of(path, &text, &modified(&file));
                if !ours {
                    self.put_row(&theirs)?;
                    self.keep_file_hash(path, &sha256(&bytes))?;
                    return Ok(false);
                }
                if let Err(e) = std::fs::remove_file(&file) {
                    self.note(path, NoteKind::Unwritten, &unwritten(&file, &e))?;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => self.note(path, NoteKind::Unwritten, &unwritten(&file, &e))?,
        }
        self.store
            .db()
            .exec("DELETE FROM codex_file WHERE path = ?", &[path.into()])?;
        self.clear_notes(path)?;
        Ok(true)
    }

    /// Brings the index up to the folder (S335): a file added or changed outside the app is indexed
    /// as it stands, a page whose file was removed leaves the index, and a page the folder never had
    /// is written out. Does nothing for a project with no folder kept. Never fails for a file: one
    /// that cannot be read as a page is noted and the rest are read.
    pub fn read_folder(&self) -> Result<FolderRead> {
        let mut done = FolderRead::default();
        let Some(folder) = &self.folder else {
            return Ok(done);
        };
        let rows: BTreeSet<String> = self
            .store
            .db()
            .rows("SELECT path FROM codex_page", &[])?
            .iter()
            .map(|r| r.text(0).map(str::to_string))
            .collect::<std::result::Result<_, _>>()?;
        let mut kept: BTreeMap<String, String> = BTreeMap::new();
        for r in &self
            .store
            .db()
            .rows("SELECT path, sha256 FROM codex_file", &[])?
        {
            kept.insert(r.text(0)?.to_string(), r.text(1)?.to_string());
        }
        self.store.db().exec(
            "DELETE FROM codex_folder_note WHERE kind IN ('unread', 'folder')",
            &[],
        )?;
        if !folder.is_dir() {
            if rows.is_empty() {
                return Ok(done);
            }
            // A folder that held pages and is gone is not read as every page removed: it may be on a
            // disk not here just now. The index keeps its pages and says so.
            if !kept.is_empty() {
                self.note(
                    "",
                    NoteKind::Folder,
                    &format!(
                        "The Wiki's folder {} is not there. Its pages are kept in the project's file; put the folder back, or update the map to write them there.",
                        folder.display()
                    ),
                )?;
                return Ok(done);
            }
            let made = if folder.parent().is_some_and(Path::is_dir) {
                std::fs::create_dir(folder)
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "the folder it belongs in is not there",
                ))
            };
            if let Err(e) = made {
                self.note(
                    "",
                    NoteKind::Folder,
                    &format!(
                        "The Wiki's folder {} could not be made ({e}). Its pages are kept in the project's file.",
                        folder.display()
                    ),
                )?;
                return Ok(done);
            }
        }
        let mut files = BTreeMap::new();
        walk(folder, folder, 0, &mut files);
        for (path, file) in &files {
            if check_path(path).is_err() || Writer::Reference.owns(path) {
                continue;
            }
            let unread = |why: String| self.note(path, NoteKind::Unread, &why);
            match std::fs::metadata(file) {
                Ok(meta) if meta.len() > PAGE_BYTES => {
                    unread(format!(
                        "{path} is not read as a page: it is larger than a megabyte."
                    ))?;
                    continue;
                }
                _ => {}
            }
            let bytes = match std::fs::read(file) {
                Ok(bytes) => bytes,
                Err(e) => {
                    unread(format!("{path} could not be read ({e})."))?;
                    continue;
                }
            };
            let sha = sha256(&bytes);
            if kept.get(path) == Some(&sha) && rows.contains(path) {
                done.unchanged += 1;
                continue;
            }
            let Ok(text) = std::str::from_utf8(&bytes) else {
                unread(format!("{path} is not read as a page: it is not text."))?;
                continue;
            };
            let (page, ours) = page_of(path, text, &modified(file));
            self.put_row(&page)?;
            self.keep_file_hash(path, &sha)?;
            if ours {
                self.clear_notes(path)?;
            }
            done.indexed += 1;
        }
        for path in &rows {
            if files.contains_key(path) || Writer::Reference.owns(path) {
                continue;
            }
            if kept.contains_key(path) {
                // Its file was there and is gone: the person removed the page.
                self.drop_row(path)?;
                done.removed += 1;
                continue;
            }
            // The folder never had it: a page from before the folder, or one that could not be written.
            let Some(page) = self.row(path)? else {
                continue;
            };
            if through_a_link(folder, path) {
                self.note(path, NoteKind::Unwritten, &by_a_link(&folder.join(path)))?;
                continue;
            }
            let bytes = render(&page).into_bytes();
            match crate::mirror::write_whole(&folder.join(path), &bytes) {
                Ok(()) => {
                    self.keep_file_hash(path, &sha256(&bytes))?;
                    self.clear_notes(path)?;
                    done.written_out += 1;
                }
                Err(e) => self.note(
                    path,
                    NoteKind::Unwritten,
                    &unwritten(&folder.join(path), &e),
                )?,
            }
        }
        for path in kept.keys() {
            if !files.contains_key(path) && !rows.contains(path) {
                self.store.db().exec(
                    "DELETE FROM codex_file WHERE path = ?",
                    &[path.as_str().into()],
                )?;
            }
        }
        Ok(done)
    }

    /// Rebuilds the index from the folder alone (ADR 0121): every page's row is dropped and every
    /// file indexed again. The person's typed notes, the overviews kept and everything that is not a
    /// page stay. Refused for a project with no folder, or whose folder is not there: there would be
    /// nothing to rebuild from.
    pub fn rebuild_from_folder(&self) -> Result<FolderRead> {
        if !self.folder.as_ref().is_some_and(|f| f.is_dir()) {
            return Err(CodexError::Mirror {
                folder: self
                    .folder
                    .as_ref()
                    .map_or("(none)".to_string(), |f| f.display().to_string()),
                why: "it is not there, so there is nothing to rebuild the index from".into(),
            });
        }
        self.store.db().tx(|tx| -> Result<()> {
            tx.exec("DELETE FROM codex_page", &[])?;
            tx.exec("DELETE FROM codex_fts", &[])?;
            tx.exec("DELETE FROM codex_own_fts", &[])?;
            tx.exec("DELETE FROM codex_file", &[])?;
            Ok(())
        })?;
        self.read_folder()
    }

    /// What the person should know about the folder and its pages' files, by page.
    pub fn folder_notes(&self) -> Result<Vec<FolderNote>> {
        self.store
            .db()
            .rows(
                "SELECT path, kind, why FROM codex_folder_note ORDER BY path, kind",
                &[],
            )?
            .iter()
            .map(|r| {
                Ok(FolderNote {
                    path: r.text(0)?.to_string(),
                    kind: NoteKind::of(r.text(1)?),
                    why: r.text(2)?.to_string(),
                })
            })
            .collect()
    }

    /// The pages the person wrote, by path: each the person's ([`Codex::is_the_persons`]) at a path no
    /// writer of the app's owns. These are documents too, mapped and cited (ADR 0123, S344); a page
    /// the app writes never is, the person's changes to one among them.
    pub fn the_persons_own(&self) -> Result<Vec<String>> {
        // The rows alone: whether a page is out of date is not asked here.
        Ok(self
            .rows_listed()?
            .into_iter()
            .map(|(p, _)| p)
            .filter(|p| p.written_by_run == PERSON && p.as_of == BY_HAND)
            .map(|p| p.path)
            .filter(|path| !crate::app_writes(path))
            .collect())
    }

    /// Whether the page at `path` is the person's: its file carries no seal that holds.
    pub fn is_the_persons(&self, path: &str) -> Result<bool> {
        Ok(self
            .row(path)?
            .is_some_and(|p| p.written_by_run == PERSON && p.as_of == BY_HAND))
    }

    fn note(&self, path: &str, kind: NoteKind, why: &str) -> Result<()> {
        self.store.db().exec(
            "INSERT INTO codex_folder_note (path, kind, why) VALUES (?, ?, ?)
             ON CONFLICT (path, kind) DO UPDATE SET why = excluded.why",
            &[path.into(), kind.key().into(), why.into()],
        )?;
        Ok(())
    }

    fn clear_notes(&self, path: &str) -> Result<()> {
        self.store.db().exec(
            "DELETE FROM codex_folder_note WHERE path = ?",
            &[path.into()],
        )?;
        Ok(())
    }

    /// Whether the page's file is as the Wiki last wrote it: there is no folder, or the file's bytes
    /// are those the Wiki kept the hash of when it wrote them.
    pub(crate) fn file_as_written(&self, path: &str) -> Result<bool> {
        let Some(folder) = &self.folder else {
            return Ok(true);
        };
        let Ok(bytes) = std::fs::read(folder.join(path)) else {
            return Ok(false);
        };
        let kept = self.store.db().rows(
            "SELECT sha256 FROM codex_file WHERE path = ?",
            &[path.into()],
        )?;
        let now = sha256(&bytes);
        Ok(kept
            .first()
            .map(|r| r.text(0).map(|h| h == now))
            .transpose()?
            .unwrap_or(false))
    }

    fn keep_file_hash(&self, path: &str, sha: &str) -> Result<()> {
        self.store.db().exec(
            "INSERT INTO codex_file (path, sha256) VALUES (?, ?)
             ON CONFLICT (path) DO UPDATE SET sha256 = excluded.sha256",
            &[path.into(), sha.into()],
        )?;
        Ok(())
    }

    /// A page's row and its place in the search, with whatever its file kept, gone.
    fn drop_row(&self, path: &str) -> Result<()> {
        self.store.db().tx(|tx| -> Result<()> {
            tx.exec("DELETE FROM codex_page WHERE path = ?", &[path.into()])?;
            tx.exec(
                &format!("DELETE FROM {} WHERE path = ?", crate::search_table(path)),
                &[path.into()],
            )?;
            tx.exec("DELETE FROM codex_file WHERE path = ?", &[path.into()])?;
            tx.exec(
                "DELETE FROM codex_folder_note WHERE path = ?",
                &[path.into()],
            )?;
            Ok(())
        })
    }
}

/// When a file was last written, as an ISO 8601 UTC date and time; the start of 1970 when it does not
/// say.
fn modified(file: &Path) -> String {
    let secs = std::fs::metadata(file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    iso_of(secs)
}

/// The folder of the Working Folder that copies of the person's pages are kept in before a run's page
/// takes their place: beside the Wiki's folder, and never entered by a map.
pub const COPIES: &str = "Backups/wiki";

/// Keeps `bytes`, the person's page at `path`, as a copy under [`COPIES`] in the Working Folder, at a
/// name nothing holds yet. Gives where, as a path in the Working Folder. Nothing is kept through a link.
fn keep_copy(folder: &Path, path: &str, bytes: &[u8]) -> std::io::Result<String> {
    let working = folder
        .parent()
        .ok_or_else(|| std::io::Error::other("the Wiki's folder is in no Working Folder"))?;
    let copies = working.join(COPIES);
    if through_a_link(working, &format!("{COPIES}/{path}")) {
        return Err(std::io::Error::other("its place lies behind a link"));
    }
    let stem = path.trim_end_matches(".md");
    let mut n = 0;
    let name = loop {
        let name = match n {
            0 => path.to_string(),
            n => format!("{stem}.{n}.md"),
        };
        if !copies.join(&name).exists() {
            break name;
        }
        n += 1;
    };
    crate::mirror::write_whole(&copies.join(&name), bytes)?;
    Ok(format!("{COPIES}/{name}"))
}

/// Whether the folder, or any folder on the way from it to the page's file, or the file itself, is a
/// symbolic link.
fn through_a_link(folder: &Path, path: &str) -> bool {
    let is_link = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    if is_link(folder) {
        return true;
    }
    let mut at = folder.to_path_buf();
    path.split('/').any(|part| {
        at.push(part);
        is_link(&at)
    })
}

fn by_a_link(file: &Path) -> String {
    format!(
        "{} was not written: it lies behind a link, and the app writes nothing through one. The page is kept in the project's file.",
        file.display()
    )
}

fn no_place(file: &Path) -> String {
    format!(
        "{} could not be written: the Working Folder is not there. The page is kept in the project's file and is written there once it can be.",
        file.display()
    )
}

fn unwritten(file: &Path, e: &std::io::Error) -> String {
    format!(
        "{} could not be written ({e}). The page is kept in the project's file and is written there once it can be.",
        file.display()
    )
}

#[cfg(test)]
mod tests;
