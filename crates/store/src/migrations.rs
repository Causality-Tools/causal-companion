//! Append-only migrations. The store's own steps for each file kind are counted in `user_version`; each
//! owner crate (`graph`, `codex`, `ingest`, …) registers its own ordered list, counted per owner in the
//! `store_migration` table. A file newer than this app, for the store or for any owner, is refused, never
//! opened and guessed at (Product/Knowledge/Stores-and-Migrations.md).

use crate::{Result, StoreError};
use rusqlite::{Connection, OptionalExtension};

/// An owner crate's migrations: its name and its steps, in order. Append a step; never edit or remove one.
pub type Migrations = (&'static str, &'static [&'static str]);

pub(crate) struct Kind {
    pub steps: &'static [&'static str],
}

const OWNER_TABLE: &str = "CREATE TABLE store_migration (
                owner TEXT PRIMARY KEY CHECK (length(trim(owner)) > 0),
                step INTEGER NOT NULL CHECK (step >= 0)
            );";

pub(crate) const PERSON: Kind = Kind {
    steps: &[
        "CREATE TABLE project (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL CHECK (length(trim(name)) > 0),
                salt BLOB NOT NULL CHECK (length(salt) = 32),
                created_at TEXT NOT NULL
            );
            CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        OWNER_TABLE,
        // Every project is Shared unless the person marks it Private (S156, ADR 0083): projects made
        // before this step are Shared.
        "ALTER TABLE project ADD COLUMN private INTEGER NOT NULL DEFAULT 0 CHECK (private IN (0, 1));",
        // A shared file's salt, such as the shared cache's (S153, ADR 0082).
        "CREATE TABLE shared_file (
                name TEXT PRIMARY KEY CHECK (length(trim(name)) > 0),
                salt BLOB NOT NULL CHECK (length(salt) = 32)
            );",
        // The projects each project draws on (S157, ADR 0083). A source deleted later keeps its row and
        // its name, so the project drawing on it shows it as gone.
        "CREATE TABLE project_source (
                project TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
                source TEXT NOT NULL,
                source_name TEXT NOT NULL,
                added_at TEXT NOT NULL,
                PRIMARY KEY (project, source),
                CHECK (project != source)
            );",
    ],
};

/// A shared file's own baseline holds only the owners' ledger, as a project file's does.
pub(crate) const SHARED: Kind = Kind {
    steps: &[OWNER_TABLE],
};

/// A project file's own baseline holds only the owners' ledger: every table in it belongs to an owner
/// crate and arrives through that crate's migrations (the graph's, the Codex's, ingest's).
pub(crate) const PROJECT: Kind = Kind {
    steps: &[OWNER_TABLE],
};

/// Runs every step the file has not run yet, each in its own transaction.
pub(crate) fn run(conn: &Connection, kind: &Kind) -> Result<()> {
    let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let known = kind.steps.len() as i64;
    if found > known {
        return Err(StoreError::NewerThanApp { found, known });
    }
    for (i, step) in kind.steps.iter().enumerate().skip(found as usize) {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(step)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

/// Runs an owner's missing steps, each with its ledger row in one transaction. A step that fails leaves
/// the file as it was.
pub(crate) fn run_owner(conn: &Connection, (owner, steps): Migrations) -> Result<()> {
    if owner.trim().is_empty() {
        return Err(StoreError::Database(
            "a migration list has no owner name".into(),
        ));
    }
    let found: i64 = conn
        .query_row(
            "SELECT step FROM store_migration WHERE owner = ?",
            [owner],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    let known = steps.len() as i64;
    if found > known {
        return Err(StoreError::NewerThanApp { found, known });
    }
    for (i, step) in steps.iter().enumerate().skip(found as usize) {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(step)?;
        tx.execute(
            "INSERT INTO store_migration (owner, step) VALUES (?1, ?2)
             ON CONFLICT (owner) DO UPDATE SET step = excluded.step",
            rusqlite::params![owner, (i + 1) as i64],
        )?;
        tx.commit()?;
    }
    Ok(())
}
