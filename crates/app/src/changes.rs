//! The changes the agent's `write_file` made to files of a project (S070): each is kept in the
//! project's own file with the file's hashes before and after, its diff and the bytes it replaced, so
//! the change can be shown and undone. Undo restores a file only while it is still exactly what the
//! agent's write left; once it has changed since, nothing is touched and the person is told why.
//! What is put back is the file's bytes and its permissions.
//!
//! A file is the agent's own only when the agent created it and nothing but the agent's writes has
//! touched it since ([`is_own`]); any other file that is there is the person's, and overwriting or
//! deleting it is asked as class (c). A file of the person's stays theirs after a write the person
//! allowed: each later write over it is asked as class (c) again.
//!
//! Specified on the Causal Companion wiki: Product/Tools/Built-in-Tools.md (Files, the shell and code).

use crate::work_graph::{file_key, hash_of};
use crate::{App, AppError, Result};
use cc_catalogue::Entry;
use cc_store::{ProjectStore, Val};
use cc_tools::PlannedWrite;
use std::path::{Path, PathBuf};

/// The table this module owns in a project's file. `file` is the file as the work graph names it;
/// `before` holds the bytes the change replaced, none for a file it created, and `before_mode` the
/// permissions that file had, where the system keeps them.
pub(crate) const STEP: &str = "CREATE TABLE file_change (
    id INTEGER PRIMARY KEY,
    run TEXT NOT NULL CHECK (length(trim(run)) > 0),
    file TEXT NOT NULL CHECK (length(trim(file)) > 0),
    shown TEXT NOT NULL CHECK (length(trim(shown)) > 0),
    before_hash TEXT,
    after_hash TEXT,
    before BLOB,
    before_mode INTEGER,
    diff TEXT NOT NULL,
    made_at INTEGER NOT NULL,
    undone_at INTEGER,
    CHECK (before_hash IS NOT NULL OR after_hash IS NOT NULL),
    CHECK ((before IS NULL) = (before_hash IS NULL)),
    CHECK (before_mode IS NULL OR before IS NOT NULL)
);
CREATE INDEX file_change_file ON file_change (file, id);";

/// The one backup kept of each of the person's files, made the first time the agent changes it (S191).
pub(crate) const BACKUP_STEP: &str = "CREATE TABLE file_backup (
    file TEXT PRIMARY KEY CHECK (length(trim(file)) > 0),
    backup TEXT NOT NULL CHECK (length(trim(backup)) > 0),
    made_at INTEGER NOT NULL
);";

/// Keeps one copy of the person's file `path` the first time the agent changes it (S191, ADR 0103):
/// `Backups/<name> (backup <date> <time>).<ext>` beside it, checked byte for byte, before the change. A
/// file the agent made itself, one that is not there yet, and one already backed up get none: `None`. A
/// backup that cannot be written is an error, and the change must not be made.
pub(crate) fn back_up_once(store: &ProjectStore, path: &Path) -> Result<Option<PathBuf>> {
    store.migrate(crate::MIGRATIONS)?;
    if !path.is_file() || is_own(store, path) {
        return Ok(None);
    }
    let file = file_key(path);
    let db = store.db();
    if !db
        .rows(
            "SELECT 1 FROM file_backup WHERE file = ?",
            &[Val::from(file.clone())],
        )?
        .is_empty()
    {
        return Ok(None);
    }
    let to = crate::working::back_up_beside(store, path)?;
    db.exec(
        "INSERT INTO file_backup (file, backup, made_at) VALUES (?1, ?2, ?3)",
        &[
            Val::from(file),
            Val::from(to.to_string_lossy().into_owned()),
            Val::Int(i64::try_from(crate::now_millis()).unwrap_or(i64::MAX)),
        ],
    )?;
    Ok(Some(to))
}

/// One change the agent made to a file, as it is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptChange {
    pub id: i64,
    /// The run that made it.
    pub run: String,
    /// The file, by its path in the project's Working Folder.
    pub path: String,
    /// The file's SHA-256 before the change; none when the change created it.
    pub before: Option<String>,
    /// The file's SHA-256 after the change; none when the change deleted it.
    pub after: Option<String>,
    /// The change as a unified line diff.
    pub diff: String,
    /// Whether it has been undone.
    pub undone: bool,
}

impl KeptChange {
    /// The change as the step list is sent it.
    pub(crate) fn frame(&self) -> cc_core::FileChange {
        cc_core::FileChange {
            id: self.id,
            path: self.path.clone(),
            before: self.before.clone(),
            after: self.after.clone(),
            diff: self.diff.clone(),
        }
    }
}

/// What asking to undo a change came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    /// Whether the file was put back as it was before the change.
    pub restored: bool,
    /// What happened, in the person's words: that it was undone, or why it was not.
    pub words: String,
    /// The change, as it is kept now.
    pub change: KeptChange,
}

const COLUMNS: &str = "id, run, shown, before_hash, after_hash, diff, undone_at";

fn kept(r: &cc_store::Row) -> Result<KeptChange> {
    Ok(KeptChange {
        id: r.int(0)?,
        run: r.text(1)?.to_string(),
        path: r.text(2)?.to_string(),
        before: r.opt_text(3)?.map(str::to_string),
        after: r.opt_text(4)?.map(str::to_string),
        diff: r.text(5)?.to_string(),
        undone: r.opt_int(6)?.is_some(),
    })
}

/// Keeps what `planned` is about to do for `run`, before it is written: its hashes, its diff, and the
/// bytes it replaces with the permissions their file has.
pub(crate) fn keep(store: &ProjectStore, run: &str, planned: &PlannedWrite) -> Result<KeptChange> {
    store.migrate(crate::MIGRATIONS)?;
    let db = store.db();
    let (before, after, diff) = (planned.before_hash(), planned.after_hash(), planned.diff());
    db.exec(
        "INSERT INTO file_change
             (run, file, shown, before_hash, after_hash, before, diff, made_at, before_mode)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        &[
            Val::from(run.to_string()),
            Val::from(file_key(&planned.file)),
            Val::from(planned.shown.clone()),
            Val::from(before.clone()),
            Val::from(after.clone()),
            planned.before.clone().map_or(Val::Null, Val::Blob),
            Val::from(diff.clone()),
            Val::Int(i64::try_from(crate::now_millis()).unwrap_or(i64::MAX)),
            match (&planned.before, planned.mode) {
                (Some(_), Some(mode)) => Val::Int(i64::from(mode)),
                _ => Val::Null,
            },
        ],
    )?;
    let id = db
        .rows("SELECT last_insert_rowid()", &[])?
        .first()
        .map(|r| r.int(0))
        .transpose()?
        .unwrap_or_default();
    Ok(KeptChange {
        id,
        run: run.to_string(),
        path: planned.shown.clone(),
        before,
        after,
        diff,
        undone: false,
    })
}

/// Forgets a change that was kept and then could not be written.
pub(crate) fn forget(store: &ProjectStore, id: i64) -> Result<()> {
    store
        .db()
        .exec("DELETE FROM file_change WHERE id = ?1", &[Val::Int(id)])?;
    Ok(())
}

/// Whether `file`, as it is now, is the agent's own: the agent created it, and it holds exactly what
/// the agent's writes since left. The changes kept for it and not undone are walked back from the
/// newest: the file must hold what the newest left, each change must start from what the one before
/// it left, and the walk must end at a change that created the file. So a file the person supplied
/// is never the agent's own, however often the agent has written over it with the person's yes; nor
/// is one the person has edited between two of the agent's writes, or since the last. A file never
/// written by the agent and one that cannot be read are not either.
pub(crate) fn is_own(store: &ProjectStore, file: &Path) -> bool {
    let Some(mut holds) = hash_of(file) else {
        return false;
    };
    let Ok(rows) = store.db().rows(
        "SELECT before_hash, after_hash FROM file_change WHERE file = ?1 AND undone_at IS NULL
         ORDER BY id DESC",
        &[Val::from(file_key(file))],
    ) else {
        return false;
    };
    for row in &rows {
        let (Ok(before), Ok(after)) = (row.opt_text(0), row.opt_text(1)) else {
            return false;
        };
        if after != Some(holds.as_str()) {
            // Something other than the agent's own writes put the file as this change found it.
            return false;
        }
        match before {
            // The agent created the file here, and every change since is its own.
            None => return true,
            Some(before) => holds = before.to_string(),
        }
    }
    false
}

/// The changes kept in a project, oldest first: those of `run`, or all of them.
pub fn file_changes_in(store: &ProjectStore, run: Option<&str>) -> Result<Vec<KeptChange>> {
    store.migrate(crate::MIGRATIONS)?;
    let rows = match run {
        Some(run) => store.db().rows(
            &format!("SELECT {COLUMNS} FROM file_change WHERE run = ?1 ORDER BY id"),
            &[Val::from(run.to_string())],
        )?,
        None => store.db().rows(
            &format!("SELECT {COLUMNS} FROM file_change ORDER BY id"),
            &[],
        )?,
    };
    rows.iter().map(kept).collect()
}

fn no_such_change(id: i64) -> AppError {
    AppError::Work(Entry::new(
        "changes/no-such-change",
        format!("This project keeps no change numbered {id}."),
        "Undo a change from the step that made it.",
    ))
}

fn not_restored(shown: &str, why: &str) -> AppError {
    AppError::Work(Entry::new(
        "changes/not-restored",
        format!("{shown} could not be put back ({why}), so it is as it was."),
        "Check the project's folder can be written, then choose Undo again.",
    ))
}

/// Undoes the change `id` in a project: the file is put back as it was before the change, its bytes
/// and its permissions, only while it is still exactly what the change left. A file that has changed since, is gone, or (for a
/// deletion) is there again is not touched, and the words say why. The undo is an action in the work
/// graph that changed the file, under the run that made the change.
pub fn undo_in(store: &ProjectStore, id: i64) -> Result<Undone> {
    store.migrate(crate::MIGRATIONS)?;
    let db = store.db();
    let rows = db.rows(
        &format!("SELECT {COLUMNS}, file, before, before_mode FROM file_change WHERE id = ?1"),
        &[Val::Int(id)],
    )?;
    let Some(row) = rows.first() else {
        return Err(no_such_change(id));
    };
    let mut change = kept(row)?;
    let file = PathBuf::from(row.text(7)?);
    let before: Option<Vec<u8>> = match row.get(8) {
        Some(Val::Blob(b)) => Some(b.clone()),
        _ => None,
    };
    let mode = row.opt_int(9)?.and_then(|m| u32::try_from(m).ok());
    let shown = change.path.clone();
    let refused = |words: String, change: KeptChange| {
        Ok(Undone {
            restored: false,
            words,
            change,
        })
    };
    if change.undone {
        return refused(format!("The change to {shown} was already undone."), change);
    }
    // The file as it is now: none when it is not there. One that is there but cannot be read cannot
    // be shown to be unchanged, so it counts as changed.
    let there = file.exists();
    let now = hash_of(&file);
    if !(now == change.after && there == change.after.is_some()) {
        let words = match (&change.after, there) {
            (Some(_), false) => {
                format!("{shown} is no longer there, so the agent's change to it was not undone.")
            }
            (Some(_), true) => format!(
                "{shown} has changed since the agent wrote it, so it was not undone: undoing would lose what it holds now."
            ),
            (None, _) => format!(
                "{shown} is there again since the agent deleted it, so it was not put back: that would overwrite what it holds now."
            ),
        };
        return refused(words, change);
    }
    let words = match &before {
        Some(bytes) => {
            cc_tools::put_file(&file, bytes, mode, "restoring")
                .map_err(|e| not_restored(&shown, &e.to_string()))?;
            match change.after {
                Some(_) => format!("Undone: {shown} is as it was before the agent changed it."),
                None => format!("Undone: {shown} is back as it was before the agent deleted it."),
            }
        }
        None => {
            std::fs::remove_file(&file).map_err(|e| not_restored(&shown, &e.to_string()))?;
            format!("Undone: {shown}, which the agent created, was removed.")
        }
    };
    db.exec(
        "UPDATE file_change SET undone_at = ?2 WHERE id = ?1",
        &[
            Val::Int(id),
            Val::Int(i64::try_from(crate::now_millis()).unwrap_or(i64::MAX)),
        ],
    )?;
    change.undone = true;
    // The undo changed the file too: kept, so "why did you change this file?" tells of it.
    crate::work_graph::wrote(
        store,
        &change.run,
        &format!("Undid the agent's change to {shown}"),
        "the person chose Undo on the change",
        &file,
        now,
        None,
    )
    .map_err(crate::work::graph_error)?;
    Ok(Undone {
        restored: true,
        words,
        change,
    })
}

/// For tests of what shows and undoes a change: writes `content` at `path` in the project's Working
/// Folder, or deletes the file there with none, as the agent's `write_file` does once it is allowed,
/// and keeps the change under `run`.
#[cfg(any(test, feature = "test-support"))]
pub fn write_as_agent(
    store: &ProjectStore,
    run: &str,
    path: &str,
    content: Option<&str>,
) -> Result<KeptChange> {
    use cc_catalogue::Catalogued;
    let told = |e: cc_tools::ToolError| AppError::Work(e.entry());
    let root = crate::folders::working_folder(store)?
        .ok_or_else(|| AppError::NoFolder("this project".into()))?;
    let args = match content {
        Some(text) => serde_json::json!({"path": path, "content": text}),
        None => serde_json::json!({"path": path, "delete": true}),
    };
    let call = cc_tools::ToolCall {
        id: cc_core::EffectId(0),
        name: cc_tools::WRITE_FILE.into(),
        args,
    };
    let planned = cc_tools::plan_write(&root, &call).map_err(told)?;
    let kept = keep(store, run, &planned)?;
    planned.apply().map_err(told)?;
    Ok(kept)
}

impl App {
    /// The changes the agent's file tools made in a project, oldest first: those of `run`, or all.
    pub fn file_changes(&self, project: &str, run: Option<&str>) -> Result<Vec<KeptChange>> {
        file_changes_in(&self.open_project(project)?, run)
    }

    /// Undoes one change the agent made to a file of a project ([`undo_in`]): restored only while the
    /// file is still exactly what the change left, and said in words when it is not.
    pub fn undo_change(&self, project: &str, change: i64) -> Result<Undone> {
        undo_in(&self.open_project(project)?, change)
    }
}
