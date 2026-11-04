//! Encrypted SQLite files, migrations, full-text and vector search. The only crate that names SQLite.
//!
//! - One file for the person (`person.db`) and one for each project (`projects/<id>/project.db`), each
//!   encrypted by SQLCipher under its own key, `HKDF-SHA256(data key, file id, salt)`.
//! - A project's salt lives in `person.db`; deleting the project deletes the salt, so its key can never be
//!   derived again (crypto-erase). `person.db`'s own salt is held beside the wrapped data key.
//! - Migrations are append-only per file kind; a file newer than the app is refused, never guessed at.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Stores-and-Migrations.md,
//! Product/Security/Data-at-Rest.md and ADR 0052.

mod keys;
mod migrations;

pub use keys::{FileKey, Key};

use rusqlite::{Connection, OptionalExtension, params};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Once;

/// Why the store could not do what was asked. Each maps to an entry in the error catalogue.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the data could not be unlocked with this key")]
    WrongKey,
    #[error(
        "the file was written by a newer version of the app (version {found}; this app knows {known})"
    )]
    NewerThanApp { found: i64, known: i64 },
    #[error("no project with id {0}")]
    NoSuchProject(String),
    #[error("the project is open in {holder}")]
    ProjectInUse { holder: String },
    #[error("an edge was refused: {0}")]
    EdgeRefused(String),
    #[error("the store could not read or write its files: {0}")]
    Io(#[from] std::io::Error),
    #[error("the database refused the operation: {0}")]
    Database(String),
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        match &e {
            rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::NotADatabase => {
                StoreError::WrongKey
            }
            rusqlite::Error::SqliteFailure(f, Some(msg))
                if f.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                StoreError::EdgeRefused(msg.clone())
            }
            _ => StoreError::Database(e.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

static VECTOR_EXTENSION: Once = Once::new();

/// Registers sqlite-vec with every connection opened after this call. Safe to call more than once.
pub fn register_vector_extension() {
    VECTOR_EXTENSION.call_once(|| {
        #[allow(unsafe_code)]
        // SAFETY: `sqlite3_vec_init` is sqlite-vec's documented extension entry point with the signature
        // SQLite expects of an auto-extension; registering it only adds functions and virtual tables.
        unsafe {
            rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute::<
                *const (),
                unsafe extern "C" fn(
                    *mut rusqlite::ffi::sqlite3,
                    *mut *mut std::os::raw::c_char,
                    *const rusqlite::ffi::sqlite3_api_routines,
                ) -> std::os::raw::c_int,
            >(
                sqlite_vec::sqlite3_vec_init as *const (),
            )));
        }
    });
}

/// The data directory's layout (Product/Architecture.md, Data).
#[derive(Debug, Clone)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn person_db(&self) -> PathBuf {
        self.root.join("person.db")
    }
    pub fn project_dir(&self, id: &str) -> PathBuf {
        self.root.join("projects").join(id)
    }
    pub fn project_db(&self, id: &str) -> PathBuf {
        self.project_dir(id).join("project.db")
    }
    pub fn scratch(&self, id: &str) -> PathBuf {
        self.project_dir(id).join("scratch")
    }
}

fn open_encrypted(path: &Path, key: &FileKey) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    register_vector_extension();
    let c = Connection::open(path)?;
    c.pragma_update(None, "key", key.sqlcipher_pragma())?;
    // The first read proves the key: SQLCipher answers a wrong one with "file is not a database".
    c.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })?;
    c.pragma_update(None, "journal_mode", "WAL")?;
    c.pragma_update(None, "synchronous", "NORMAL")?;
    c.pragma_update(None, "foreign_keys", "ON")?;
    Ok(c)
}

/// A project as the person's file lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectEntry {
    pub id: String,
    pub name: String,
}

/// The person's file: settings, the project list and each project's salt.
pub struct PersonStore {
    conn: Connection,
    dir: DataDir,
    data_key: Key,
}

impl PersonStore {
    /// Opens `person.db`, creating it on first use, and runs any missing migrations.
    pub fn open(dir: &DataDir, data_key: &Key, person_salt: &[u8; 32]) -> Result<Self> {
        let key = FileKey::derive(data_key, "person", person_salt);
        let conn = open_encrypted(&dir.person_db(), &key)?;
        migrations::run(&conn, &migrations::PERSON)?;
        Ok(Self {
            conn,
            dir: dir.clone(),
            data_key: data_key.clone(),
        })
    }

    pub fn projects(&self) -> Result<Vec<ProjectEntry>> {
        let mut s = self
            .conn
            .prepare("SELECT id, name FROM project ORDER BY created_at, id")?;
        let rows = s.query_map([], |r| {
            Ok(ProjectEntry {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Creates a project: a fresh salt in this file, and the project's own encrypted file.
    pub fn create_project(&self, name: &str) -> Result<ProjectEntry> {
        let id = keys::random_hex(8);
        let salt = keys::random_bytes::<32>();
        self.conn.execute(
            "INSERT INTO project (id, name, salt, created_at) VALUES (?, ?, ?, datetime('now'))",
            params![id, name, salt.as_slice()],
        )?;
        let project = ProjectStore::create(&self.dir, &id, &self.data_key, &salt)?;
        drop(project);
        Ok(ProjectEntry {
            id,
            name: name.to_string(),
        })
    }

    /// Opens a project's file with the key its salt gives, holding its lock for `holder`.
    pub fn open_project(&self, id: &str, holder: &str) -> Result<ProjectStore> {
        let salt: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT salt FROM project WHERE id = ?", [id], |r| r.get(0))
            .optional()?;
        let salt = salt.ok_or_else(|| StoreError::NoSuchProject(id.to_string()))?;
        let salt: [u8; 32] = salt
            .try_into()
            .map_err(|_| StoreError::Database("a project's salt is damaged".into()))?;
        ProjectStore::open(&self.dir, id, &self.data_key, &salt, holder)
    }

    /// Deletes a project: its salt first, so its key can never be derived again, then its file and scratch.
    pub fn delete_project(&self, id: &str) -> Result<()> {
        let n = self
            .conn
            .execute("DELETE FROM project WHERE id = ?", [id])?;
        if n == 0 {
            return Err(StoreError::NoSuchProject(id.to_string()));
        }
        let dir = self.dir.project_dir(id);
        if dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    /// The schema version this file is at.
    pub fn version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }
}

/// An edge as the store takes it: every edge has a reason; a non-deterministic edge cites evidence.
#[derive(Debug, Clone)]
pub struct NewEdge<'a> {
    pub from: &'a str,
    pub kind: &'a str,
    pub to: &'a str,
    pub reason: &'a str,
    pub deterministic: bool,
    pub evidence_ids: &'a [&'a str],
}

/// One project's file, held open under its lock.
pub struct ProjectStore {
    conn: Connection,
    _lock: Option<File>,
}

impl ProjectStore {
    fn create(dir: &DataDir, id: &str, data_key: &Key, salt: &[u8; 32]) -> Result<Self> {
        std::fs::create_dir_all(dir.scratch(id))?;
        let key = FileKey::derive(data_key, id, salt);
        let conn = open_encrypted(&dir.project_db(id), &key)?;
        migrations::run(&conn, &migrations::PROJECT)?;
        Ok(Self { conn, _lock: None })
    }

    fn open(
        dir: &DataDir,
        id: &str,
        data_key: &Key,
        salt: &[u8; 32],
        holder: &str,
    ) -> Result<Self> {
        if !dir.project_db(id).exists() {
            return Err(StoreError::NoSuchProject(id.to_string()));
        }
        let lock = take_lock(&dir.project_dir(id).join("open.lock"), holder)?;
        let key = FileKey::derive(data_key, id, salt);
        let conn = open_encrypted(&dir.project_db(id), &key)?;
        migrations::run(&conn, &migrations::PROJECT)?;
        Ok(Self {
            conn,
            _lock: Some(lock),
        })
    }

    /// Adds a graph node, or leaves an existing one as it is.
    pub fn add_node(&self, id: &str, kind: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO graph_node (id, layer, type, props) VALUES (?, 'project', ?, '{}')",
            params![id, kind],
        )?;
        Ok(())
    }

    /// Adds an edge; the database refuses one with an empty reason, or a non-deterministic one with no evidence.
    pub fn add_edge(&self, e: &NewEdge<'_>) -> Result<()> {
        let evidence = format!(
            "[{}]",
            e.evidence_ids
                .iter()
                .map(|x| format!("\"{}\"", x.replace('"', "")))
                .collect::<Vec<_>>()
                .join(",")
        );
        self.conn.execute(
            "INSERT INTO graph_edge (from_id, type, to_id, reason, deterministic, evidence_ids) VALUES (?, ?, ?, ?, ?, ?)",
            params![e.from, e.kind, e.to, e.reason, e.deterministic, evidence],
        )?;
        Ok(())
    }

    pub fn edge_count(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT count(*) FROM graph_edge", [], |r| r.get(0))?)
    }

    pub fn version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }
}

/// Takes a project's lock, or says who holds it. The lock is the OS's, released when the file closes,
/// so a crashed holder never leaves a project locked.
fn take_lock(path: &Path, holder: &str) -> Result<File> {
    let mut f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    match f.try_lock() {
        Ok(()) => {
            f.set_len(0)?;
            f.write_all(holder.as_bytes())?;
            Ok(f)
        }
        Err(TryLockError::WouldBlock) => {
            let holder = std::fs::read_to_string(path).unwrap_or_default();
            let holder = if holder.trim().is_empty() {
                "another process".to_string()
            } else {
                holder
            };
            Err(StoreError::ProjectInUse { holder })
        }
        Err(TryLockError::Error(e)) => Err(StoreError::Io(e)),
    }
}

#[cfg(test)]
mod tests;
