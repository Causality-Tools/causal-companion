//! Exporting a project (S108): its file written again under a passphrase the person chose, with a
//! manifest of its hash beside it (Product/Security/Data-at-Rest.md, Export and erasure).
//!
//! The copy is SQLCipher's own, `sqlcipher_export` into an attached file whose key SQLCipher derives
//! from the passphrase and a salt of the file's own. The data key and the project's file key are
//! written nowhere: the export opens with the passphrase and nothing else.

use crate::{FileKey, Result, StoreError, open_encrypted};
use rusqlite::{Connection, OpenFlags, params};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// The exported project's file, inside the export's folder.
pub const EXPORT_FILE: &str = "project.db";
/// The manifest beside it.
pub const EXPORT_MANIFEST: &str = "manifest.json";
/// The fewest characters a passphrase may have. An empty one would leave the file unencrypted.
pub const EXPORT_PASSPHRASE_MIN: usize = 8;
/// What the manifest calls itself, and the version of its shape.
const FORMAT: &str = "causal-companion project export";
const FORMAT_VERSION: u32 = 1;

/// What an export wrote: a folder holding the file and its manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    pub folder: PathBuf,
    pub file: PathBuf,
    pub manifest: PathBuf,
    /// The file's SHA-256, as the manifest gives it.
    pub sha256: String,
    /// The file's size in bytes.
    pub bytes: u64,
}

/// Whether an export may be made under `passphrase`: it has [`EXPORT_PASSPHRASE_MIN`] characters at
/// least, and not spaces alone. Asked before a place is chosen, and again when the export is written.
pub fn check_export_passphrase(passphrase: &str) -> Result<()> {
    if passphrase.chars().count() >= EXPORT_PASSPHRASE_MIN && !passphrase.trim().is_empty() {
        Ok(())
    } else {
        Err(StoreError::ExportPassphrase)
    }
}

/// Writes the project file at `source` (open under `key`) into `folder`, which the caller has just
/// made and removes again if this fails. The project's own file is read and never written.
pub(crate) fn write(
    source: &Path,
    key: &FileKey,
    known_version: i64,
    folder: &Path,
    passphrase: &str,
) -> Result<Exported> {
    let file = folder.join(EXPORT_FILE);
    let manifest = folder.join(EXPORT_MANIFEST);
    let to = file.to_str().ok_or_else(|| {
        StoreError::Database("the export's path is not one the database can name".into())
    })?;

    let conn = open_encrypted(source, key)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > known_version {
        return Err(StoreError::NewerThanApp {
            found: version,
            known: known_version,
        });
    }
    conn.execute(
        "ATTACH DATABASE ?1 AS export KEY ?2",
        params![to, passphrase],
    )?;
    // One transaction, so the copy is of the project at one moment even while a job writes to it.
    conn.execute_batch("BEGIN")?;
    let things: i64 =
        conn.query_row("SELECT count(*) FROM main.sqlite_master", [], |r| r.get(0))?;
    conn.query_row("SELECT sqlcipher_export('export')", [], |_| Ok(()))?;
    // The export copies tables and rows, not the file's own version: carry it over.
    conn.pragma_update(Some("export"), "user_version", version)?;
    conn.execute_batch("COMMIT; DETACH DATABASE export;")?;
    drop(conn);

    // Read it back as whoever opens it will: with the passphrase alone.
    let check = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    check.pragma_update(None, "key", passphrase)?;
    let copied: i64 = check.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;
    if copied != things {
        return Err(StoreError::Database(format!(
            "the export holds {copied} of the project's {things} tables and indexes"
        )));
    }
    let cipher: String = check.query_row("PRAGMA cipher_version", [], |r| r.get(0))?;
    let kdf: String = check.query_row("PRAGMA cipher_kdf_algorithm", [], |r| r.get(0))?;
    let iterations: String = check.query_row("PRAGMA kdf_iter", [], |r| r.get(0))?;
    let iterations: u64 = iterations.trim().parse().map_err(|_| {
        StoreError::Database("the export did not say how its key is derived".into())
    })?;
    let at: String = check.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')", [], |r| {
        r.get(0)
    })?;
    drop(check);

    let (sha256, bytes) = hash(&file)?;
    let text = format!(
        "{{\n  \"format\": {},\n  \"format_version\": {FORMAT_VERSION},\n  \"exported_at\": {},\n  \
         \"app_version\": {},\n  \"schema_version\": {version},\n  \"encryption\": {{\n    \
         \"cipher\": {},\n    \"key\": \"a passphrase\",\n    \"kdf\": {},\n    \
         \"kdf_iterations\": {iterations}\n  }},\n  \"files\": [\n    {{ \"name\": {}, \"bytes\": {bytes}, \
         \"sha256\": {} }}\n  ]\n}}\n",
        json(FORMAT),
        json(&at),
        json(env!("CARGO_PKG_VERSION")),
        json(&format!("SQLCipher {cipher}")),
        json(&kdf),
        json(EXPORT_FILE),
        json(&sha256),
    );
    std::fs::write(&manifest, text)?;
    Ok(Exported {
        folder: folder.to_path_buf(),
        file,
        manifest,
        sha256,
        bytes,
    })
}

/// A file's SHA-256 as lower-case hex, and its size.
fn hash(path: &Path) -> Result<(String, u64)> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut bytes = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        bytes += n as u64;
    }
    Ok((hex::encode(h.finalize()), bytes))
}

/// A string as JSON writes it.
fn json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
