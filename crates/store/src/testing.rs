//! For owner crates' tests: a project file in a temporary folder under a fresh test key. Never the real
//! keychain, never the real data directory. Behind the `test-support` feature.

use crate::{DataDir, Key, PersonStore, ProjectStore, Result, SharedStore, keys};
use std::path::{Path, PathBuf};

/// A temporary folder, removed when dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(name: &str) -> std::io::Result<Self> {
        let p = std::env::temp_dir().join(format!(
            "cc-{name}-{}-{}",
            std::process::id(),
            keys::random_hex(4)
        ));
        std::fs::create_dir_all(&p)?;
        Ok(Self(p))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fresh project opened under a test key. Keep the `TempDir` alive as long as the store.
pub fn temp_project(name: &str) -> Result<(TempDir, ProjectStore)> {
    let t = TempDir::new(name)?;
    let dir = DataDir::new(t.path().join("data"));
    let person = PersonStore::open(&dir, &Key::generate(), &keys::random_bytes::<32>())?;
    let p = person.create_project(name)?;
    let store = person.open_project(&p.id, "a test")?;
    Ok((t, store))
}

/// An exported project's file, opened with its passphrase and nothing else, to read what it holds.
pub fn open_export(file: &Path, passphrase: &str) -> Result<SharedStore> {
    crate::register_vector_extension();
    let conn =
        rusqlite::Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.pragma_update(None, "key", passphrase)?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })?;
    Ok(SharedStore { conn })
}
