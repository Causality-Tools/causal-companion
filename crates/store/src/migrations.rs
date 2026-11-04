//! Append-only migrations, one list per file kind. A file records the last step it ran (`user_version`); a
//! file newer than this app is refused, never opened and guessed at (Product/Knowledge/Stores-and-Migrations.md).

use crate::{Result, StoreError};
use rusqlite::Connection;

pub(crate) struct Kind {
    pub steps: &'static [&'static str],
}

pub(crate) const PERSON: Kind = Kind {
    steps: &["CREATE TABLE project (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL CHECK (length(trim(name)) > 0),
                salt BLOB NOT NULL CHECK (length(salt) = 32),
                created_at TEXT NOT NULL
            );
            CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);"],
};

pub(crate) const PROJECT: Kind = Kind {
    steps: &["CREATE TABLE graph_node (
                id TEXT PRIMARY KEY,
                layer TEXT NOT NULL CHECK (layer = 'project'),
                type TEXT NOT NULL,
                props TEXT NOT NULL DEFAULT '{}',
                first_seen TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE graph_edge (
                from_id TEXT NOT NULL REFERENCES graph_node (id),
                type TEXT NOT NULL,
                to_id TEXT NOT NULL REFERENCES graph_node (id),
                reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
                deterministic INTEGER NOT NULL DEFAULT 0 CHECK (deterministic IN (0, 1)),
                evidence_ids TEXT NOT NULL DEFAULT '[]' CHECK (deterministic = 1 OR evidence_ids <> '[]'),
                PRIMARY KEY (from_id, type, to_id)
            );
            CREATE INDEX graph_edge_to ON graph_edge (to_id);"],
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
