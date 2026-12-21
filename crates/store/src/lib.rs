//! Encrypted SQLite files, migrations, full-text and vector search. The only crate that names SQLite.
//!
//! - One file for the person (`person.db`) and one for each project (`projects/<id>/project.db`), each
//!   encrypted by SQLCipher under its own key, `HKDF-SHA256(data key, file id, salt)`.
//! - A project's salt lives in `person.db`; deleting the project deletes the salt, so its key can never be
//!   derived again (crypto-erase). `person.db`'s own salt is held beside the wrapped data key.
//! - Migrations are append-only per file kind; a file newer than the app is refused, never guessed at.
//!
//! Specified on the Causal Companion wiki: Architecture.md,
//! Privacy-and-Security.md and ADR 0052.

mod export;
mod keys;
mod migrations;
mod sql;
#[cfg(feature = "test-support")]
pub mod testing;

pub use export::{
    EXPORT_FILE, EXPORT_MANIFEST, EXPORT_PASSPHRASE_MIN, Exported, check_export_passphrase,
};
pub use keys::{FileKey, Key};
pub use migrations::Migrations;
pub use sql::{Db, Row, Tx, Val};

use cc_catalogue::{Catalogued, Entry};

use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once, Weak};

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
    #[error("an export's passphrase needs at least {EXPORT_PASSPHRASE_MIN} characters")]
    ExportPassphrase,
    #[error("{0} already exists")]
    ExportExists(PathBuf),
    #[error("a row was refused because it breaks a rule of its table: {0}")]
    Refused(String),
    #[error("column {index} did not hold {wanted}")]
    Column { index: usize, wanted: &'static str },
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
                StoreError::Refused(msg.clone())
            }
            _ => StoreError::Database(e.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

impl Catalogued for StoreError {
    fn entry(&self) -> Entry {
        match self {
            StoreError::WrongKey => Entry::new(
                "store/wrong-key",
                "This computer's key does not open this file; the file may be damaged.",
                "Restore the project from an export, or use your recovery code if the data came from another computer.",
            ),
            StoreError::NewerThanApp { .. } => Entry::new(
                "store/newer-than-app",
                "This file was written by a newer version of the app.",
                "Update the app to open this project.",
            ),
            StoreError::NoSuchProject(_) => Entry::new(
                "store/no-such-project",
                "That project is not in your list any more.",
                "Choose another project, or make a new one.",
            ),
            StoreError::ProjectInUse { holder } => Entry::new(
                "store/project-in-use",
                format!("This project is open in {holder}."),
                "Close it there, then try again.",
            ),
            StoreError::ExportPassphrase => Entry::new(
                "store/export-passphrase",
                format!(
                    "An export's passphrase needs at least {EXPORT_PASSPHRASE_MIN} characters: it is all that protects the export."
                ),
                "Nothing was written. Choose a longer passphrase, then export again.",
            ),
            StoreError::ExportExists(path) => Entry::new(
                "store/export-exists",
                format!(
                    "There is already something at {}, and an export never replaces it.",
                    path.display()
                ),
                "Nothing was written. Choose another name or place, then export again.",
            ),
            StoreError::Refused(_) => Entry::new(
                "store/refused",
                "The app refused to save something that breaks one of its rules.",
                "Nothing was changed. Try again; if it happens again, report it with the steps that led to it.",
            ),
            StoreError::Column { .. } => Entry::new(
                "store/column",
                "The app read its own data wrongly.",
                "Nothing was changed. Report it with the steps that led to it.",
            ),
            StoreError::Io(io) => Entry::new(
                "store/io",
                format!("The app could not read or write its files ({io})."),
                "Check the disk has space and the data folder can be written to, then try again.",
            ),
            StoreError::Database(why) => Entry::new(
                "store/database",
                format!("The project's file refused the change ({why})."),
                "Try again; if it keeps happening, restore the project from an export.",
            ),
        }
    }
}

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

/// The data directory's layout (Architecture.md, Data).
#[derive(Debug, Clone)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    /// The folder, made absolute against the current directory: a relative one written into a link
    /// (the embedding model's folder) points nowhere from where the link sits.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            root: std::path::absolute(&root).unwrap_or(root),
        }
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
    /// A file shared by every project, such as the shared cache (`cache.db`).
    pub fn shared(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}.db"))
    }
    /// In-app model weights, each file named by its SHA-256, shared by every project.
    pub fn models(&self) -> PathBuf {
        self.root.join("models")
    }
    /// The modules the person adds (S117), one folder each holding its `module.json`.
    pub fn added_modules(&self) -> PathBuf {
        self.root.join("modules")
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
    // Connections in one process share a file (a long job writing, a view reading): a writer waits
    // its turn rather than failing at once.
    c.busy_timeout(std::time::Duration::from_secs(10))?;
    Ok(c)
}

/// Deletes a project's row, and with it its salt, from the person's file, and says whether there was
/// one. The salt is overwritten where it lay, not left in a freed page, and the file's write-ahead
/// log, which may hold the page as it was, is emptied: after this the file holds the salt nowhere.
/// Emptying the log waits for a reader; if one outlasts the wait, the log is emptied at the file's
/// next checkpoint instead.
fn erase_project_row(conn: &Connection, id: &str) -> Result<bool> {
    conn.pragma_update(None, "secure_delete", "ON")?;
    let n = conn.execute("DELETE FROM project WHERE id = ?", [id])?;
    let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    Ok(n > 0)
}

/// A project as the person's file lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectEntry {
    pub id: String,
    pub name: String,
    /// The person marked it Private; every other project is Shared (S156, ADR 0083).
    pub private: bool,
}

/// The person's file: settings, the project list and each project's salt.
pub struct PersonStore {
    conn: Connection,
    dir: DataDir,
    data_key: Key,
    person_salt: [u8; 32],
}

impl PersonStore {
    /// Opens `person.db`, creating it on first use, and runs any missing migrations.
    pub fn open(dir: &DataDir, data_key: &Key, person_salt: &[u8; 32]) -> Result<Self> {
        let key = FileKey::derive(data_key, "person", person_salt);
        let conn = open_encrypted(&dir.person_db(), &key)?;
        // What is deleted from the person's file is overwritten in it, never left in a freed page:
        // a project's salt above all, and a secret kept as a setting.
        conn.pragma_update(None, "secure_delete", "ON")?;
        migrations::run(&conn, &migrations::PERSON)?;
        Ok(Self {
            conn,
            dir: dir.clone(),
            data_key: data_key.clone(),
            person_salt: *person_salt,
        })
    }

    /// A second connection to the same person's file, with the same keys, for another thread of this
    /// process (a connection is used by one thread at a time).
    pub fn reopen(&self) -> Result<Self> {
        Self::open(&self.dir, &self.data_key, &self.person_salt)
    }

    /// A setting the person chose, by its key, or nothing when they have not chosen.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        let mut s = self
            .conn
            .prepare("SELECT value FROM setting WHERE key = ?")?;
        let mut rows = s.query(params![key])?;
        Ok(match rows.next()? {
            Some(r) => Some(r.get(0)?),
            None => None,
        })
    }

    /// Records a setting the person chose.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO setting (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Forgets a setting, and says whether there was one. What it held is overwritten in the file,
    /// not left in a freed page ([`PersonStore::open`]): a secret kept as a setting is deleted when the
    /// person says so.
    pub fn remove_setting(&self, key: &str) -> Result<bool> {
        let removed = self
            .conn
            .execute("DELETE FROM setting WHERE key = ?", params![key])?;
        Ok(removed > 0)
    }

    pub fn projects(&self) -> Result<Vec<ProjectEntry>> {
        let mut s = self
            .conn
            .prepare("SELECT id, name, private FROM project ORDER BY created_at, id")?;
        let rows = s.query_map([], |r| {
            Ok(ProjectEntry {
                id: r.get(0)?,
                name: r.get(1)?,
                private: r.get::<_, i64>(2)? == 1,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Creates a Shared project: a fresh salt in this file, and the project's own encrypted file.
    pub fn create_project(&self, name: &str) -> Result<ProjectEntry> {
        self.create_project_as(name, false)
    }

    /// Creates a project, Private when `private`, else Shared.
    pub fn create_project_as(&self, name: &str, private: bool) -> Result<ProjectEntry> {
        let id = keys::random_hex(8);
        let salt = keys::random_bytes::<32>();
        self.conn.execute(
            "INSERT INTO project (id, name, salt, created_at, private) VALUES (?, ?, ?, datetime('now'), ?)",
            params![id, name, salt.as_slice(), i64::from(private)],
        )?;
        let project = ProjectStore::create(&self.dir, &id, &self.data_key, &salt)?;
        drop(project);
        Ok(ProjectEntry {
            id,
            name: name.to_string(),
            private,
        })
    }

    /// Makes `project` draw on `source` (S157). Both must be listed; a project never draws on itself.
    pub fn add_source(&self, project: &str, source: &str) -> Result<()> {
        let name: Option<String> = self
            .conn
            .query_row("SELECT name FROM project WHERE id = ?", [source], |r| {
                r.get(0)
            })
            .optional()?;
        let name = name.ok_or_else(|| StoreError::NoSuchProject(source.to_string()))?;
        self.conn.execute(
            "INSERT INTO project_source (project, source, source_name, added_at) VALUES (?, ?, ?, datetime('now'))
             ON CONFLICT (project, source) DO UPDATE SET source_name = excluded.source_name",
            params![project, source, name],
        )?;
        Ok(())
    }

    /// Renames a project, and the name the projects drawing on it keep for it (S167).
    pub fn rename_project(&self, id: &str, name: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let n = tx.execute(
            "UPDATE project SET name = ? WHERE id = ?",
            params![name, id],
        )?;
        if n == 0 {
            return Err(StoreError::NoSuchProject(id.to_string()));
        }
        tx.execute(
            "UPDATE project_source SET source_name = ? WHERE source = ?",
            params![name, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Stops `project` drawing on `source`; whether it did.
    pub fn remove_source(&self, project: &str, source: &str) -> Result<bool> {
        Ok(self.conn.execute(
            "DELETE FROM project_source WHERE project = ? AND source = ?",
            params![project, source],
        )? > 0)
    }

    /// The projects `project` draws on, in the order added: each one's id and its name when added.
    pub fn sources(&self, project: &str) -> Result<Vec<(String, String)>> {
        let mut s = self.conn.prepare(
            "SELECT source, source_name FROM project_source WHERE project = ? ORDER BY rowid",
        )?;
        let rows = s.query_map([project], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// The ids of the projects that draw on `source`.
    pub fn drawn_on_by(&self, source: &str) -> Result<Vec<String>> {
        let mut s = self
            .conn
            .prepare("SELECT project FROM project_source WHERE source = ? ORDER BY project")?;
        let rows = s.query_map([source], |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Marks a project Private, or Shared again.
    pub fn set_private(&self, id: &str, private: bool) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE project SET private = ? WHERE id = ?",
            params![i64::from(private), id],
        )?;
        if n == 0 {
            return Err(StoreError::NoSuchProject(id.to_string()));
        }
        Ok(())
    }

    /// A listed project's salt.
    fn salt(&self, id: &str) -> Result<[u8; 32]> {
        let salt: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT salt FROM project WHERE id = ?", [id], |r| r.get(0))
            .optional()?;
        let salt = salt.ok_or_else(|| StoreError::NoSuchProject(id.to_string()))?;
        salt.try_into()
            .map_err(|_| StoreError::Database("a project's salt is damaged".into()))
    }

    /// Opens a project's file with the key its salt gives, holding its lock for `holder`.
    pub fn open_project(&self, id: &str, holder: &str) -> Result<ProjectStore> {
        let salt = self.salt(id)?;
        ProjectStore::open(&self.dir, id, &self.data_key, &salt, holder)
    }

    /// Opens a project's file to read it from another project that draws on it (S158, ADR 0083): with
    /// no lock, so it can be mapped or asked elsewhere at the same time, and query-only, so nothing is
    /// ever written into it. SQLite's WAL mode gives each read a consistent view.
    pub fn open_project_to_read(&self, id: &str) -> Result<ProjectStore> {
        let salt = self.salt(id)?;
        if !self.dir.project_db(id).exists() {
            return Err(StoreError::NoSuchProject(id.to_string()));
        }
        let key = FileKey::derive(&self.data_key, id, &salt);
        let conn = open_encrypted(&self.dir.project_db(id), &key)?;
        migrations::run(&conn, &migrations::PROJECT)?;
        conn.pragma_update(None, "query_only", "ON")?;
        Ok(ProjectStore {
            conn,
            _lock: None,
            spent: Default::default(),
        })
    }

    /// Exports a project (S108): makes the folder `to`, and in it the project's file encrypted again
    /// under `passphrase` ([`EXPORT_FILE`]) and a manifest of its hash ([`EXPORT_MANIFEST`]). The
    /// export opens with the passphrase alone and holds neither the data key nor the file's key.
    ///
    /// The project's own file is read at one moment, with no lock, and never written. Nothing is
    /// replaced: `to` must not exist, and a failure leaves nothing there.
    pub fn export_project(&self, id: &str, to: &Path, passphrase: &str) -> Result<Exported> {
        check_export_passphrase(passphrase)?;
        let salt = self.salt(id)?;
        let source = self.dir.project_db(id);
        if !source.exists() {
            return Err(StoreError::NoSuchProject(id.to_string()));
        }
        let to = std::path::absolute(to)?;
        std::fs::create_dir(&to).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => StoreError::ExportExists(to.clone()),
            _ => StoreError::Io(e),
        })?;
        let key = FileKey::derive(&self.data_key, id, &salt);
        let known = migrations::PROJECT.steps.len() as i64;
        let written = export::write(&source, &key, known, &to, passphrase);
        if written.is_err() {
            // The folder is this call's own: it did not exist before.
            let _ = std::fs::remove_dir_all(&to);
        }
        written
    }

    /// Deletes a project: its salt first, so its key can never be derived again, then its file and scratch.
    pub fn delete_project(&self, id: &str) -> Result<()> {
        if !erase_project_row(&self.conn, id)? {
            return Err(StoreError::NoSuchProject(id.to_string()));
        }
        let dir = self.dir.project_dir(id);
        if dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    /// The SQL surface over this file, for the crates that own its tables.
    pub fn db(&self) -> Db<'_> {
        Db::new(&self.conn)
    }

    /// Opens a file every project shares, such as the shared cache, creating it and its salt on first
    /// use. It is encrypted under its own key and takes no lock: two processes may hold it at once.
    pub fn open_shared(&self, name: &str) -> Result<SharedStore> {
        let salt: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT salt FROM shared_file WHERE name = ?", [name], |r| {
                r.get(0)
            })
            .optional()?;
        let salt: [u8; 32] = match salt {
            Some(s) => s
                .try_into()
                .map_err(|_| StoreError::Database("a shared file's salt is damaged".into()))?,
            None => {
                let s = keys::random_bytes::<32>();
                self.conn.execute(
                    "INSERT INTO shared_file (name, salt) VALUES (?, ?)",
                    params![name, s.as_slice()],
                )?;
                s
            }
        };
        let key = FileKey::derive(&self.data_key, &format!("shared:{name}"), &salt);
        let conn = open_encrypted(&self.dir.shared(name), &key)?;
        migrations::run(&conn, &migrations::SHARED)?;
        Ok(SharedStore { conn })
    }

    /// Runs an owner crate's missing migrations on this file (see [`Migrations`]).
    pub fn migrate(&self, migrations: Migrations) -> Result<()> {
        migrations::run_owner(&self.conn, migrations)
    }

    /// The schema version this file is at.
    pub fn version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }
}

/// A file every project shares (the shared cache), open with no lock.
pub struct SharedStore {
    conn: Connection,
}

impl SharedStore {
    /// The SQL surface over this file, for the crate that owns its tables.
    pub fn db(&self) -> Db<'_> {
        Db::new(&self.conn)
    }

    /// Runs an owner crate's missing migrations on this file.
    pub fn migrate(&self, migrations: Migrations) -> Result<()> {
        migrations::run_owner(&self.conn, migrations)
    }
}

/// One project's file, held open under its lock.
pub struct ProjectStore {
    conn: Connection,
    _lock: Option<Arc<HeldLock>>,
    /// The time this file's statements have taken since it was opened (S449).
    spent: sql::Spent,
}

impl ProjectStore {
    fn create(dir: &DataDir, id: &str, data_key: &Key, salt: &[u8; 32]) -> Result<Self> {
        std::fs::create_dir_all(dir.scratch(id))?;
        let key = FileKey::derive(data_key, id, salt);
        let conn = open_encrypted(&dir.project_db(id), &key)?;
        migrations::run(&conn, &migrations::PROJECT)?;
        Ok(Self {
            conn,
            _lock: None,
            spent: Default::default(),
        })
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
            spent: Default::default(),
        })
    }

    /// The SQL surface over this file, for the crates that own its tables.
    pub fn db(&self) -> Db<'_> {
        Db::timed(&self.conn, &self.spent)
    }

    /// How long this file's statements have taken since it was opened (S449): what a step's time
    /// in the database is the difference of. A count only: no statement and no value is kept.
    pub fn time_in_database(&self) -> std::time::Duration {
        std::time::Duration::from_nanos(self.spent.get())
    }

    /// Runs an owner crate's missing migrations on this file. An owner calls it when it is constructed
    /// over the store (`Graph::new`, `Codex::new`, …); steps already run are skipped.
    pub fn migrate(&self, migrations: Migrations) -> Result<()> {
        migrations::run_owner(&self.conn, migrations)
    }

    /// The store's own schema version for this file (owners' steps are counted per owner).
    pub fn version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// Deletes every row of each of `tables` this file holds, in the order given, all or none, and
    /// says how many rows went: a table its owner has not made here yet is passed over. For a map
    /// made again from scratch (S486), whose owners each name the tables of their map's work. A
    /// table's own triggers run as its rows go. A name that is not a plain table name is refused.
    pub fn empty(&self, tables: &[&str]) -> Result<usize> {
        if let Some(bad) = tables.iter().find(|t| {
            t.is_empty()
                || !t
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        }) {
            return Err(StoreError::Refused(format!(
                "{bad:?} is not a table's name"
            )));
        }
        self.db().tx(|tx| -> Result<usize> {
            let mut gone = 0;
            for table in tables {
                let here = !tx
                    .rows(
                        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?",
                        &[(*table).into()],
                    )?
                    .is_empty();
                if here {
                    gone += tx.exec(&format!("DELETE FROM {table}"), &[])?;
                }
            }
            Ok(gone)
        })
    }
}

/// A project's lock, held while any connection this process opened under it is open. The lock is the
/// OS's, released when the file closes, so a crashed holder never leaves a project locked.
struct HeldLock {
    path: PathBuf,
    file: Option<File>,
}

impl Drop for HeldLock {
    /// The file is closed, and the system's lock with it, before the lock leaves [`HELD`], both under its
    /// mutex: while the lock is listed there, its file may still be open.
    fn drop(&mut self) {
        let mut held = HELD.lock().unwrap_or_else(|p| p.into_inner());
        drop(self.file.take());
        if held
            .get(&self.path)
            .is_some_and(|(_, lock)| lock.strong_count() == 0)
        {
            held.remove(&self.path);
        }
    }
}

/// How long a lock the system refuses is asked for again before the refusal stands.
const LOCK_PATIENCE: std::time::Duration = std::time::Duration::from_secs(1);

/// The project locks this process holds: by lock file, who took it, and the lock while it lives.
static HELD: Mutex<BTreeMap<PathBuf, (String, Weak<HeldLock>)>> = Mutex::new(BTreeMap::new());

/// Takes a project's lock, or says who holds it. Within one process the same holder shares the lock it
/// already holds, so a long job and a view can each have a connection (SQLite's WAL mode lets them read
/// and write side by side); another holder, or another process, is refused with the holder's name. A
/// lock this process is letting go of on another thread is waited for, never refused: its file closes a
/// moment after its last connection does. A lock the system refuses is asked for again for up to
/// [`LOCK_PATIENCE`], since a child this process is starting holds a copy of each open file, and so of
/// the lock, from its fork until its program starts.
fn take_lock(path: &Path, holder: &str) -> Result<Arc<HeldLock>> {
    let until = std::time::Instant::now() + LOCK_PATIENCE;
    loop {
        let mut held = HELD.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((who, lock)) = held.get(path) {
            let Some(lock) = lock.upgrade() else {
                // Being let go of: its drop takes the mutex to close the file and unlist it.
                drop(held);
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            };
            if who == holder {
                return Ok(lock);
            }
            let who = who.clone();
            // The mutex goes first: were this the lock's last connection, its drop would take it.
            drop(held);
            drop(lock);
            return Err(StoreError::ProjectInUse { holder: who });
        }
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        return match f.try_lock() {
            Ok(()) => {
                f.set_len(0)?;
                f.write_all(holder.as_bytes())?;
                let lock = Arc::new(HeldLock {
                    path: path.to_path_buf(),
                    file: Some(f),
                });
                held.insert(
                    path.to_path_buf(),
                    (holder.to_string(), Arc::downgrade(&lock)),
                );
                Ok(lock)
            }
            Err(TryLockError::WouldBlock) if std::time::Instant::now() < until => {
                drop(held);
                drop(f);
                std::thread::sleep(std::time::Duration::from_millis(5));
                continue;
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
        };
    }
}

#[cfg(test)]
mod tests;
