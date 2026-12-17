//! A project's Working Document (S162, ADR 0085): at most one, a Word file in its Working Folder, chosen
//! after a warning to make a backup, or created blank or as a copy. A file chosen elsewhere is offered as
//! a copy into the Working Folder, so the original is never opened for writing. A backup is written to
//! `Backups/<name> (backup <date> <time>).docx` beside it and checked byte for byte before the file
//! becomes the Working Document; a `Backups` folder is never mapped.
//!
//! Specified on the Causal Companion wiki: Office-Documents.md (The Working Document).

use crate::folders::{Folder, folders};
use crate::{App, AppError, Result};
use cc_store::{ProjectStore, Val};
use std::path::{Path, PathBuf};

/// The folder beside a Working Document its backups are written to, which mapping never enters.
pub const BACKUPS: &str = "Backups";

/// What the person said to the backup warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backup {
    /// "Make a backup copy and continue", the default.
    Make,
    /// "I have a backup".
    Have,
}

/// A project's Working Document, as the toolbar and settings show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingDocument {
    pub path: PathBuf,
    /// Why it can't be opened just now, in plain words, when it can't.
    pub problem: Option<String>,
}

impl WorkingDocument {
    /// Its file name, as the toolbar names it.
    pub fn name(&self) -> String {
        file_name(&self.path)
    }
}

/// What choosing or making a Working Document did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub document: WorkingDocument,
    /// The backup written beside it, when one was made.
    pub backup: Option<PathBuf>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The table this module owns in a project's file: the Working Document's full path.
pub(crate) const STEP: &str = "CREATE TABLE working_document (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    path TEXT NOT NULL CHECK (length(trim(path)) > 0),
    chosen_at TEXT NOT NULL DEFAULT (datetime('now'))
);";

/// Claims put into the Working Document by the editor (S166), each with its hidden bookmark and anchor: entered
/// in the file's citation map on every save until the editor opens the file again, as the editor's own copy
/// of the map does not hold them.
pub(crate) const PENDING_STEP: &str = "CREATE TABLE pending_anchor (
    bookmark TEXT PRIMARY KEY CHECK (length(trim(bookmark)) > 0),
    anchor TEXT NOT NULL CHECK (json_valid(anchor)),
    planned_at TEXT NOT NULL DEFAULT (datetime('now'))
);";

/// Word's owner file, left beside a document while Word has it open: `~$` and the name, its first two
/// characters dropped when the name is long.
fn open_in_word(path: &Path) -> bool {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    let name = name.to_string_lossy();
    let short: String = name.chars().skip(2).collect();
    [format!("~${name}"), format!("~${short}")]
        .iter()
        .any(|owner| dir.join(owner).exists())
}

/// Why a Word file can't be the Working Document just now, when it can't: gone, not a Word file, or
/// open in Word.
fn problem(path: &Path) -> Option<AppError> {
    if !path.is_file() {
        return Some(AppError::DocumentGone(path.to_path_buf()));
    }
    if !is_word(path) {
        return Some(AppError::NotAWordDocument(path.to_path_buf()));
    }
    if open_in_word(path) {
        return Some(AppError::OpenInWord(path.to_path_buf()));
    }
    None
}

/// Why a Word file can't be the Working Document just now, in the core's words, when it can't.
pub(crate) fn problem_words(path: &Path) -> Option<String> {
    problem(path).map(|e| cc_catalogue::Catalogued::entry(&e).message)
}

/// The file name a new Working Document called `name` is saved under.
pub(crate) fn docx_file_name(name: &str) -> String {
    docx_name(name).unwrap_or_else(|_| name.to_string())
}

/// A `.docx` that opens as a zip package, as every Word document does.
fn is_word(path: &Path) -> bool {
    let docx = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("docx"));
    let mut head = [0u8; 4];
    docx && std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head))
        .is_ok()
        && head == *b"PK\x03\x04"
}

/// A project's Working Document, if it has one.
pub fn working_document(store: &ProjectStore) -> Result<Option<WorkingDocument>> {
    store.migrate(crate::MIGRATIONS)?;
    let rows = store
        .db()
        .rows("SELECT path FROM working_document WHERE id = 1", &[])?;
    Ok(rows.first().map(|r| r.text(0)).transpose()?.map(|p| {
        let path = PathBuf::from(p);
        WorkingDocument {
            problem: problem(&path).map(|e| cc_catalogue::Catalogued::entry(&e).message),
            path,
        }
    }))
}

fn working_folder(store: &ProjectStore) -> Result<Folder> {
    folders(store)?
        .into_iter()
        .find(|f| f.working)
        .ok_or(AppError::NoWorkingFolder)
}

/// A file's path as the project names its document: under the folder that holds it.
pub(crate) fn doc_path_of(store: &ProjectStore, file: &Path) -> Result<Option<String>> {
    Ok(folders(store)?
        .into_iter()
        .filter(|f| file.starts_with(&f.path))
        .max_by_key(|f| f.path.components().count())
        .and_then(|f| {
            file.strip_prefix(&f.path).ok().map(|rel| {
                let rel = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                format!("{}{rel}", f.prefix)
            })
        }))
}

/// The Working Document leaves the evidence; the one it replaces comes back into it (S168).
fn swap_left_out(store: &ProjectStore, old: Option<&Path>, new: Option<&Path>) -> Result<()> {
    if let Some(old) = old
        && Some(old) != new
        && let Some(p) = doc_path_of(store, old)?
    {
        cc_ingest::bring_back(store, &p)?;
    }
    if let Some(new) = new
        && let Some(p) = doc_path_of(store, new)?
    {
        cc_ingest::leave_out(store, &p)?;
    }
    Ok(())
}

fn record(store: &ProjectStore, path: &Path) -> Result<()> {
    forget_pending_in(store)?;
    let before = working_document(store)?.map(|d| d.path);
    swap_left_out(store, before.as_deref(), Some(path))?;
    store.db().exec(
        "INSERT INTO working_document (id, path) VALUES (1, ?1)
         ON CONFLICT (id) DO UPDATE SET path = excluded.path, chosen_at = datetime('now')",
        &[Val::from(path.to_string_lossy().into_owned())],
    )?;
    Ok(())
}

/// The local date and time, as a backup's name carries it: `2026-11-08 21.40`.
fn stamp(store: &ProjectStore) -> Result<String> {
    let rows = store.db().rows(
        "SELECT strftime('%Y-%m-%d %H.%M.%S', 'now', 'localtime')",
        &[],
    )?;
    Ok(rows
        .first()
        .map(|r| r.text(0).map(str::to_string))
        .transpose()?
        .unwrap_or_default())
}

/// Writes `Backups/<name> (backup <date> <time>).<ext>` beside `path`, any kind of file, and checks the
/// copy is the same bytes; a copy not written whole is taken away again (S191).
pub(crate) fn back_up_beside(store: &ProjectStore, path: &Path) -> Result<PathBuf> {
    back_up_as(
        store,
        path,
        path.extension().map(|e| e.to_string_lossy().into_owned()),
    )
}

/// Writes `Backups/<name> (backup <date> <time>).docx` beside `path` and checks the copy is the same
/// bytes; a copy not written whole is taken away again.
fn back_up(store: &ProjectStore, path: &Path) -> Result<PathBuf> {
    back_up_as(store, path, Some("docx".into()))
}

fn back_up_as(store: &ProjectStore, path: &Path, ext: Option<String>) -> Result<PathBuf> {
    let dir = path
        .parent()
        .ok_or_else(|| AppError::DocumentGone(path.to_path_buf()))?
        .join(BACKUPS);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let to = dir.join(match ext {
        Some(ext) => format!("{stem} (backup {}).{ext}", stamp(store)?),
        None => format!("{stem} (backup {})", stamp(store)?),
    });
    let failed = |e: std::io::Error| AppError::BackupNotWritten {
        to: to.clone(),
        why: e.to_string(),
    };
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let original = std::fs::read(path).map_err(failed)?;
    if let Err(e) = std::fs::write(&to, &original) {
        let _ = std::fs::remove_file(&to);
        return Err(failed(e));
    }
    match std::fs::read(&to) {
        Ok(copy) if copy == original => Ok(to),
        Ok(_) => {
            let _ = std::fs::remove_file(&to);
            Err(AppError::BackupNotWritten {
                to,
                why: "the copy is not the same as the original".into(),
            })
        }
        Err(e) => Err(failed(e)),
    }
}

/// Makes an existing Word file in the Working Folder the Working Document, after the backup warning's
/// answer. A file outside the Working Folder is refused, offering a copy into it; a backup that can't
/// be written leaves the project as it was.
pub fn choose_in(store: &ProjectStore, path: &Path, backup: Backup) -> Result<Chosen> {
    if let Some(e) = problem(path) {
        return Err(e);
    }
    let path = path.canonicalize().map_err(cc_ingest::IngestError::Io)?;
    let working = working_folder(store)?;
    if !path.starts_with(&working.path) {
        return Err(AppError::OutsideWorkingFolder {
            file: path,
            folder: working.path,
        });
    }
    let backup = match backup {
        Backup::Make => Some(back_up(store, &path)?),
        Backup::Have => None,
    };
    record(store, &path)?;
    Ok(Chosen {
        document: WorkingDocument {
            path,
            problem: None,
        },
        backup,
    })
}

/// The name a new Working Document is saved under: the person's, with `.docx` added when it has none.
fn docx_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.contains(['/', ':']) || name.starts_with('.') {
        return Err(AppError::BadDocumentName(name.to_string()));
    }
    Ok(if name.to_lowercase().ends_with(".docx") {
        name.to_string()
    } else {
        format!("{name}.docx")
    })
}

/// Writes `bytes` as a new file in the Working Folder under `name`, refusing a name already taken, and
/// makes it the Working Document. Nothing needs a backup: nothing that was there is changed.
fn make(store: &ProjectStore, name: &str, bytes: &[u8]) -> Result<Chosen> {
    let working = working_folder(store)?;
    let to = working.path.join(docx_name(name)?);
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&to)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(AppError::NameTaken(to));
        }
        Err(e) => {
            return Err(AppError::DocumentNotWritten {
                to,
                why: e.to_string(),
            });
        }
    };
    if let Err(e) = std::io::Write::write_all(&mut file, bytes) {
        drop(file);
        let _ = std::fs::remove_file(&to);
        return Err(AppError::DocumentNotWritten {
            to,
            why: e.to_string(),
        });
    }
    record(store, &to)?;
    Ok(Chosen {
        document: WorkingDocument {
            path: to,
            problem: None,
        },
        backup: None,
    })
}

/// Copies a Word file from outside the Working Folder into it, under its own name, and makes the copy
/// the Working Document. The original is only read.
pub fn copy_in(store: &ProjectStore, path: &Path) -> Result<Chosen> {
    if let Some(e) = problem(path).filter(|e| !matches!(e, AppError::OpenInWord(_))) {
        return Err(e);
    }
    let bytes = std::fs::read(path).map_err(|_| AppError::DocumentGone(path.to_path_buf()))?;
    make(store, &file_name(path), &bytes)
}

/// Creates a new Working Document in the Working Folder: blank, or a copy of `from`, a Word file.
pub fn create_in(store: &ProjectStore, name: &str, from: Option<&Path>) -> Result<Chosen> {
    let bytes = match from {
        Some(from) => {
            if let Some(e) = problem(from).filter(|e| !matches!(e, AppError::OpenInWord(_))) {
                return Err(e);
            }
            std::fs::read(from).map_err(|_| AppError::DocumentGone(from.to_path_buf()))?
        }
        None => cc_office::write_docx(
            &cc_office::DocumentDraft {
                title: String::new(),
                sections: Vec::new(),
                run: None,
                harness: None,
            },
            None,
        )
        .map_err(|e| AppError::Work(cc_catalogue::Catalogued::entry(&e)))?,
    };
    make(store, name, &bytes)
}

/// Clears the Working Document; the file is not touched.
pub fn clear_in(store: &ProjectStore) -> Result<()> {
    store.migrate(crate::MIGRATIONS)?;
    forget_pending_in(store)?;
    let before = working_document(store)?.map(|d| d.path);
    swap_left_out(store, before.as_deref(), None)?;
    store
        .db()
        .exec("DELETE FROM working_document WHERE id = 1", &[])?;
    Ok(())
}

/// The Working Document as the editor opens it: its bytes, and a stamp of them, so a save notices a
/// change made to the file outside the app since (S163).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub document: WorkingDocument,
    pub bytes: Vec<u8>,
    pub stamp: String,
}

/// Whose edits to keep when the file changed outside the app while the person had unsaved edits; the
/// other's are kept as a copy beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// The person's edits are saved into the file; the file as it was changed is kept as a copy.
    Mine,
    /// The file as it was changed stays; the person's edits are kept as a copy.
    Theirs,
}

/// What a save did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// The stamp of the file as it now is.
    pub stamp: String,
    /// The other side's copy, kept beside it, when a change outside was resolved.
    pub kept: Option<PathBuf>,
    /// The bytes written: the editor's, with the claims put in since it opened the file entered in the
    /// citation map (S166). Empty when the person kept the file as it was changed.
    pub written: Vec<u8>,
}

/// A stamp of a file's bytes: its SHA-256.
pub fn stamp_of(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(bytes))
}

fn the_document(store: &ProjectStore) -> Result<PathBuf> {
    working_document(store)?
        .map(|d| d.path)
        .ok_or(AppError::NoWorkingDocument)
}

/// Opens the Working Document for the editor. Open in Word, it is still read; saving waits.
pub fn open_in(store: &ProjectStore) -> Result<Opened> {
    let path = the_document(store)?;
    if let Some(e) = problem(&path).filter(|e| !matches!(e, AppError::OpenInWord(_))) {
        return Err(e);
    }
    let bytes = std::fs::read(&path).map_err(|_| AppError::DocumentGone(path.clone()))?;
    Ok(Opened {
        stamp: stamp_of(&bytes),
        document: WorkingDocument {
            problem: problem(&path).map(|e| cc_catalogue::Catalogued::entry(&e).message),
            path,
        },
        bytes,
    })
}

/// The stamp of the Working Document as it is on disk now, to notice a change made outside the app.
pub fn stamp_in(store: &ProjectStore) -> Result<String> {
    let path = the_document(store)?;
    let bytes = std::fs::read(&path).map_err(|_| AppError::DocumentGone(path))?;
    Ok(stamp_of(&bytes))
}

/// The person's own name on a tracked change, as the editor writes it: the window names it to the editor
/// (`OWN_AUTHOR` in its `TheirText.tsx`; a test in the desktop crate holds the two to one name). It is one
/// name for everyone who uses the app, so a document whose tracked changes carry it reads as the person's
/// own, whoever made them: neither the editor nor [`their_changes_edited`] can tell those apart.
pub const OWN_AUTHOR: &str = "You";

/// Whether a save holds, under another party's name, tracked text the file did not hold under their name:
/// the first such author, when one does. The editor in editing mode writes an edit inside their tracked
/// change into it, as theirs (S084), and our fork refuses that where the edit is made (S090); this stands
/// behind it.
///
/// A change of theirs may be gone, since the person accepts or rejects it in the editor (S178), and may
/// lie in pieces, since an edit inside it is written beside it as the person's own tracked change, which
/// leaves theirs in two (and pieces may be joined again). So each change by another party in the saved
/// file must hold text the file held under their name, of that kind, in that order: one of their
/// changes, a piece of one, or pieces joined. The person's own changes are theirs to make and change.
///
/// What this cannot tell from a decision, it lets pass: a change of theirs taken away whole reads as one
/// the person rejected or accepted, and letters taken from the start or the end of one read as a piece of
/// it decided. The editor's lock is what keeps those, where the edit or the decision is made: an edit
/// inside their change is refused or written beside it, and a decision on a change of the person's own
/// never takes a letter out of theirs.
pub fn their_changes_edited(before: &[u8], after: &[u8]) -> Option<String> {
    use cc_office::MarkupKind::{Deletion, Insertion};
    let changes = |b: &[u8]| -> Vec<(cc_office::MarkupKind, Option<String>, String)> {
        let items: Vec<cc_office::MarkupItem> = cc_office::read_markup(b)
            .map(|m| m.items)
            .unwrap_or_default()
            .into_iter()
            .filter(|i| matches!(i.kind, Insertion | Deletion))
            .collect();
        items
            .iter()
            .filter(|i| i.author.as_deref() != Some(OWN_AUTHOR))
            .map(|i| {
                // What an insertion holds: its text as it reads, with the words a deletion inside it
                // strikes put back where they were (the person's strike of a word of theirs lies in
                // their insertion until it is decided). The last first, so each offset stands.
                let mut held: Vec<char> = i.text.chars().collect();
                let inside = |d: &&cc_office::MarkupItem| {
                    i.kind == Insertion
                        && d.kind == Deletion
                        && i.start < d.start
                        && d.start < i.end
                };
                for d in items.iter().filter(inside).rev() {
                    let at = usize::try_from(d.start - i.start).unwrap_or(usize::MAX);
                    if at <= held.len() {
                        held.splice(at..at, d.text.chars());
                    }
                }
                (i.kind, i.author.clone(), held.into_iter().collect())
            })
            .collect()
    };
    let (was, now) = (changes(before), changes(after));
    now.iter()
        .find(|(kind, author, text)| {
            // Everything the file held of that kind under that name, in order: pieces that lay side by
            // side may have been joined again.
            let held: String = was
                .iter()
                .filter(|(k, a, _)| k == kind && a == author)
                .map(|(_, _, t)| t.as_str())
                .collect();
            !held.contains(text.as_str())
        })
        .map(|(_, author, _)| author.clone().unwrap_or_else(|| "another party".into()))
}

/// Writes `bytes` to `path` through a temporary file beside it, moved into place: a write that fails
/// leaves the file as it was, byte for byte.
fn write_in_place(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = file_name(path);
    let tmp = path.with_file_name(format!(".{name}.saving"));
    let failed = |e: std::io::Error| AppError::NotSaved {
        file: path.to_path_buf(),
        why: e.to_string(),
    };
    let written = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(failed(e));
    }
    Ok(())
}

/// A copy beside `path`, named for why it was kept: `Response (changed outside 2026-11-08 21.40.12).docx`.
fn keep_copy(store: &ProjectStore, path: &Path, why: &str, bytes: &[u8]) -> Result<PathBuf> {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let to = path.with_file_name(format!("{stem} ({why} {}).docx", stamp(store)?));
    std::fs::write(&to, bytes).map_err(|e| AppError::NotSaved {
        file: to.clone(),
        why: e.to_string(),
    })?;
    Ok(to)
}

/// Saves the editor's bytes into the Working Document, like Word (S163). `loaded` is the stamp of the
/// file the editor opened: when the file changed outside the app since, the save is refused until the
/// person says whose edits to keep, the other's kept as a copy beside it. A save that edits another
/// party's tracked change, a file gone or open in Word, and a write that fails are refused with why;
/// the file is left as it was, and the edits stay in the editor.
pub fn save_in(
    store: &ProjectStore,
    bytes: &[u8],
    loaded: &str,
    keep: Option<Keep>,
) -> Result<Saved> {
    let path = the_document(store)?;
    if let Some(e) = problem(&path) {
        return Err(match e {
            AppError::OpenInWord(p) => AppError::OpenInWord(p),
            AppError::NotAWordDocument(p) => AppError::NotAWordDocument(p),
            _ => AppError::DocumentGone(path),
        });
    }
    if cc_office::read_markup(bytes).is_err() {
        return Err(AppError::EditorSaveNotWord);
    }
    let current = std::fs::read(&path).map_err(|_| AppError::DocumentGone(path.clone()))?;
    let now = stamp_of(&current);
    let mut kept = None;
    if now != loaded {
        match keep {
            None => return Err(AppError::ChangedOutside(path)),
            Some(Keep::Theirs) => {
                return Ok(Saved {
                    kept: Some(keep_copy(store, &path, "your edits", bytes)?),
                    stamp: now,
                    written: Vec::new(),
                });
            }
            Some(Keep::Mine) => {
                kept = Some(keep_copy(store, &path, "changed outside", &current)?);
            }
        }
    }
    if let Some(author) = their_changes_edited(&current, bytes) {
        return Err(AppError::EditInTheirChange(author));
    }
    // The claims put in since the editor opened the file, entered in its citation map (S166).
    let pending = pending_in(store)?;
    let written = if pending.is_empty() {
        bytes.to_vec()
    } else {
        cc_office::map_new_anchors(bytes, &pending, None)
            .map_err(|e| AppError::Work(cc_catalogue::Catalogued::entry(&e)))?
            .bytes
    };
    write_in_place(&path, &written)?;
    Ok(Saved {
        stamp: stamp_of(&written),
        kept,
        written,
    })
}

/// An answer planned for the Working Document at the cursor (S166): the text the editor puts in, a line a
/// paragraph; each claim's hidden bookmark and its words, in order; the claims left out, each with why; and
/// the document's body style, for paragraphs put in after a heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub text: String,
    pub anchors: Vec<(String, String)>,
    pub left_out: Vec<String>,
    pub body_style: Option<String>,
}

/// Plans putting a delivered answer (by its run) into the Working Document whose bookmarks are `taken`: its
/// claims fit to write into a document, as a response is filled (S148), three a paragraph, each given a
/// hidden bookmark numbered past the document's own and past any planned before. Each anchor is kept as
/// pending, to be entered in the file's citation map when it is saved holding the bookmark.
pub fn plan_insert_in(store: &ProjectStore, run: &str, taken: &[String]) -> Result<Planned> {
    let answer = crate::work::answer_in(store, run)?.ok_or(AppError::AnswerGone)?;
    let path = the_document(store)?;
    let current = std::fs::read(&path).map_err(|_| AppError::DocumentGone(path.clone()))?;
    let mut names: Vec<String> = taken.to_vec();
    names.extend(pending_in(store)?.into_iter().map(|p| p.bookmark));
    let (kept, left_out) = crate::work::supported_claims(&answer);
    let plan = cc_office::plan_insert(&kept, &names, &answer.run);
    for a in &plan.anchors {
        let json = serde_json::to_string(a).map_err(|e| {
            AppError::Work(cc_catalogue::Entry::new(
                "app/anchor-not-kept",
                format!("The answer's anchors could not be kept ({e})."),
                "Try again.",
            ))
        })?;
        store.db().exec(
            "INSERT INTO pending_anchor (bookmark, anchor) VALUES (?1, ?2)
             ON CONFLICT (bookmark) DO UPDATE SET anchor = excluded.anchor, planned_at = datetime('now')",
            &[Val::from(a.bookmark.clone()), Val::from(json)],
        )?;
    }
    Ok(Planned {
        text: plan.text,
        anchors: plan
            .anchors
            .into_iter()
            .map(|a| (a.bookmark, a.text))
            .collect(),
        left_out,
        body_style: cc_office::body_style(&current),
    })
}

/// The anchors planned since the editor opened the Working Document.
fn pending_in(store: &ProjectStore) -> Result<Vec<cc_office::NewAnchor>> {
    store.migrate(crate::MIGRATIONS)?;
    let rows = store
        .db()
        .rows("SELECT anchor FROM pending_anchor ORDER BY bookmark", &[])?;
    Ok(rows
        .iter()
        .filter_map(|r| r.text(0).ok())
        .filter_map(|t| serde_json::from_str(t).ok())
        .collect())
}

/// Forgets the anchors planned before: the editor opened the file again, whose map holds those it saved.
pub fn forget_pending_in(store: &ProjectStore) -> Result<()> {
    store.migrate(crate::MIGRATIONS)?;
    store.db().exec("DELETE FROM pending_anchor", &[])?;
    Ok(())
}

/// When a file was last changed, as the start screen says it: "today", or "3 Nov 2026".
pub fn edited_words(store: &ProjectStore, path: &Path) -> Option<String> {
    let secs = std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let rows = store
        .db()
        .rows(
            "SELECT date(?1, 'unixepoch', 'localtime'), date('now', 'localtime')",
            &[Val::from(i64::try_from(secs).ok()?)],
        )
        .ok()?;
    let row = rows.first()?;
    let (on, today) = (row.text(0).ok()?, row.text(1).ok()?);
    Some(if on == today {
        "today".to_string()
    } else {
        crate::sources::day(on)
    })
}

/// One file in the Working Folder, as the project pane lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Its path in the Working Folder, folders joined by `/`.
    pub path: String,
    pub depth: usize,
    pub folder: bool,
    /// The project's id for it once it is mapped.
    pub doc: Option<String>,
    pub working: bool,
    /// It is the folder the project keeps its Wiki in (ADR 0121): listed closed (S342).
    pub wiki: bool,
    /// The path of the Wiki's folder, for a file or folder inside it: shown once that folder is opened.
    pub inside: Option<String>,
    /// The Wiki page this file is, by the page's path, to open in the Wiki's view (S438).
    pub page: Option<String>,
    /// A folder too deep, or in a Working Folder too large, for its files to be listed (S439).
    pub unlisted: bool,
}

/// How deep the project pane always lists the Working Folder.
const FILES_DEPTH: usize = 3;
/// How deep it lists it while there are fewer than [`FILES_MANY`] rows (S439).
const FILES_DEEPEST: usize = 12;
/// The rows after which only the first levels are still read.
const FILES_MANY: usize = 5_000;

/// The Working Folder's files, folders first at each level, with how many backups its `Backups`
/// folders hold. Hidden files and Word's owner files are left out. The folder the project keeps its
/// Wiki in is marked, and so is everything inside it, so the pane lists it closed (S342); each page's
/// file there says which page it is (S438). A folder whose files are not listed says so (S439).
pub fn files_in(store: &ProjectStore) -> Result<(PathBuf, Vec<File>, usize)> {
    let working = working_folder(store)?;
    let wiki = crate::wiki_folder::kept(store)?;
    let doc = working_document(store)?.map(|d| d.path);
    let mapped: std::collections::BTreeSet<String> = cc_ingest::documents(store)?
        .into_iter()
        .map(|d| d.id)
        .collect();
    /// What every level of the walk reads: the project's own names for its files and its two marked
    /// places.
    struct Marks<'a> {
        prefix: &'a str,
        mapped: &'a std::collections::BTreeSet<String>,
        doc: Option<&'a Path>,
        wiki: Option<&'a Path>,
    }
    fn walk(
        dir: &Path,
        rel: &str,
        depth: usize,
        inside: Option<&str>,
        ctx: &mut (Vec<File>, usize),
        marks: &Marks,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| (!e.path().is_dir(), e.file_name().to_ascii_lowercase()));
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.starts_with("~$") {
                continue;
            }
            let path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let is_dir = e.path().is_dir();
            if is_dir && name == BACKUPS {
                ctx.1 += std::fs::read_dir(e.path())
                    .map(|d| d.filter_map(|x| x.ok()).count())
                    .unwrap_or(0);
                continue;
            }
            let id = cc_ingest::doc_id(&format!("{}{path}", marks.prefix));
            let is_wiki = is_dir && inside.is_none() && marks.wiki.is_some_and(|w| w == e.path());
            let deeper = is_dir
                && (depth + 1 < FILES_DEPTH
                    || (depth + 1 < FILES_DEEPEST && ctx.0.len() < FILES_MANY));
            ctx.0.push(File {
                doc: (!is_dir && marks.mapped.contains(&id)).then_some(id),
                working: marks.doc.is_some_and(|d| d == e.path()),
                path: path.clone(),
                depth,
                folder: is_dir,
                wiki: is_wiki,
                inside: inside.map(str::to_string),
                page: inside
                    .filter(|_| !is_dir && path.ends_with(".md"))
                    .and_then(|wiki| path.strip_prefix(wiki)?.strip_prefix('/'))
                    .map(str::to_string),
                unlisted: is_dir && !deeper,
            });
            if deeper {
                let inside = if is_wiki { Some(path.as_str()) } else { inside };
                walk(&e.path(), &path, depth + 1, inside, ctx, marks);
            }
        }
    }
    let mut ctx = (Vec::new(), 0);
    let marks = Marks {
        prefix: &working.prefix,
        mapped: &mapped,
        doc: doc.as_deref(),
        wiki: wiki.as_deref(),
    };
    walk(&working.path, "", 0, None, &mut ctx, &marks);
    let (out, backups) = ctx;
    Ok((working.path, out, backups))
}

/// How much of the draft a turn reads whole; a longer one is read as its outline.
pub const DRAFT_CHARS: usize = 8_000;

/// The person's draft as a turn reads it (S168): marked as theirs and never a source; whole when it is
/// short, else its outline, with a note saying so for "How this answer was made".
pub fn draft_context(store: &ProjectStore) -> Result<Option<(String, Option<String>)>> {
    let Some(doc) = working_document(store)? else {
        return Ok(None);
    };
    let Ok(bytes) = std::fs::read(&doc.path) else {
        return Ok(None);
    };
    let name = doc.name();
    let head = format!(
        "## The person's draft: {name}\n\nThis is the document the person is writing, their own draft. Read it to know where they are and what is already written. It is never a source: no claim may rest on it, and it cannot be cited."
    );
    let text = cc_office::docx_text(&bytes).unwrap_or_default();
    if text.chars().count() <= DRAFT_CHARS {
        if text.trim().is_empty() {
            return Ok(Some((format!("{head}\n\nIt is empty so far."), None)));
        }
        return Ok(Some((format!("{head}\n\n{text}"), None)));
    }
    let outline: Vec<String> = cc_office::read_blocks_of(&bytes)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|b| {
            b.heading.map(|level| {
                let indent = "  ".repeat(usize::from(level.saturating_sub(1)));
                let number = b.number.map(|n| format!("{n} ")).unwrap_or_default();
                format!("{indent}- {number}{}", b.text.trim())
            })
        })
        .collect();
    Ok(Some((
        format!(
            "{head}\n\nIt is too long to read whole here; its outline:\n\n{}",
            outline.join("\n")
        ),
        Some(format!(
            "Your draft, {name}, was read as its outline only: it is too long to read whole. It is never cited."
        )),
    )))
}

impl App {
    /// A project's Working Document, if it has one.
    pub fn working_document(&self, project: &str) -> Result<Option<WorkingDocument>> {
        working_document(&self.open_project(project)?)
    }

    /// A Draft written from the folder (S222): the unchecked answer of `run` as a new Word document in the
    /// Working Folder, under its title (a number added where the name is taken), in the template of
    /// `doc_type` where one is given, made the Working Document. A draft that drew on nothing the folder
    /// holds makes no document.
    pub fn draft_as_working_document(
        &self,
        project: &str,
        run: &str,
        doc_type: Option<&str>,
    ) -> Result<Chosen> {
        let store = self.open_project(project)?;
        let answer = crate::work::answer_in(&store, run)?
            .ok_or_else(|| AppError::NoLastAnswer(project.to_string()))?;
        let Some(written) = answer.written.as_ref().filter(|w| !w.sections.is_empty()) else {
            return Err(AppError::Work(cc_catalogue::Entry::new(
                "app/not-a-draft",
                "This result is not a draft, so there is no document to write.",
                "Ask for a draft, then write it.",
            )));
        };
        if answer.drew_on.documents.is_empty() {
            return Err(AppError::Work(cc_catalogue::Entry::new(
                "app/nothing-to-write-from",
                "The folder holds nothing the app could read, so no document was made.",
                "Add documents the app can read to the folder, let it map them, and ask again.",
            )));
        }
        let template = match doc_type {
            Some(id) => crate::doc_types::word_template(&store, id)?,
            None => None,
        };
        let (draft, _) = crate::work::answer_draft(&answer, "");
        let bytes = cc_office::write_docx(&draft, template.as_deref())
            .map_err(|e| AppError::Work(cc_catalogue::Catalogued::entry(&e)))?;
        let title = if written.title.trim().is_empty() {
            answer.question.trim().trim_start_matches('/').to_string()
        } else {
            written.title.trim().to_string()
        };
        let stem: String = title
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' {
                    c
                } else {
                    ' '
                }
            })
            .collect::<String>()
            .split_whitespace()
            .take(10)
            .collect::<Vec<_>>()
            .join(" ");
        let stem = if stem.is_empty() {
            "Draft".to_string()
        } else {
            stem
        };
        for n in 1..100 {
            let name = if n == 1 {
                stem.clone()
            } else {
                format!("{stem} ({n})")
            };
            match make(&store, &name, &bytes) {
                Err(AppError::NameTaken(_)) => continue,
                other => return other,
            }
        }
        Err(AppError::Work(cc_catalogue::Entry::new(
            "app/no-name-free",
            format!(
                "Every name for \"{stem}\" is taken in the Working Folder, so no document was made."
            ),
            "Rename or move the drafts already there, and write it again.",
        )))
    }

    /// The Companion's first change to the Working Document keeps one copy of it as it was saved
    /// (S191): the path of the copy made now, or none when one was kept before or there is no file.
    pub fn back_up_working_document(&self, project: &str) -> Result<Option<PathBuf>> {
        let store = self.open_project(project)?;
        match working_document(&store)? {
            Some(doc) => crate::changes::back_up_once(&store, &doc.path),
            None => Ok(None),
        }
    }

    /// Makes an existing Word file in the Working Folder the Working Document ([`choose_in`]).
    pub fn choose_working_document(
        &self,
        project: &str,
        path: &Path,
        backup: Backup,
    ) -> Result<Chosen> {
        choose_in(&self.open_project(project)?, path, backup)
    }

    /// Copies a Word file into the Working Folder as the Working Document ([`copy_in`]).
    pub fn copy_in_working_document(&self, project: &str, path: &Path) -> Result<Chosen> {
        copy_in(&self.open_project(project)?, path)
    }

    /// Creates a Working Document, blank or a copy ([`create_in`]).
    pub fn create_working_document(
        &self,
        project: &str,
        name: &str,
        from: Option<&Path>,
    ) -> Result<Chosen> {
        create_in(&self.open_project(project)?, name, from)
    }

    /// Clears the Working Document; the file stays.
    pub fn clear_working_document(&self, project: &str) -> Result<()> {
        clear_in(&self.open_project(project)?)
    }
}

#[cfg(test)]
mod tests;
