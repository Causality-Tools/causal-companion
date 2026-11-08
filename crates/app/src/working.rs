//! A project's Working Document (S162, ADR 0085): at most one, a Word file in its Working Folder, chosen
//! after a warning to make a backup, or created blank or as a copy. A file chosen elsewhere is offered as
//! a copy into the Working Folder, so the original is never opened for writing. A backup is written to
//! `Backups/<name> (backup <date> <time>).docx` beside it and checked byte for byte before the file
//! becomes the Working Document; a `Backups` folder is never mapped.
//!
//! Specified on the Causal Companion wiki: Product/Experience/Outputs.md (The Working Document).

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

fn record(store: &ProjectStore, path: &Path) -> Result<()> {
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

/// Writes `Backups/<name> (backup <date> <time>).docx` beside `path` and checks the copy is the same
/// bytes; a copy not written whole is taken away again.
fn back_up(store: &ProjectStore, path: &Path) -> Result<PathBuf> {
    let dir = path
        .parent()
        .ok_or_else(|| AppError::DocumentGone(path.to_path_buf()))?
        .join(BACKUPS);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let to = dir.join(format!("{stem} (backup {}).docx", stamp(store)?));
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
    store
        .db()
        .exec("DELETE FROM working_document WHERE id = 1", &[])?;
    Ok(())
}

impl App {
    /// A project's Working Document, if it has one.
    pub fn working_document(&self, project: &str) -> Result<Option<WorkingDocument>> {
        working_document(&self.open_project(project)?)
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
