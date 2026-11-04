//! Folder walking, the parser worker, OCR order and chunking. Owns the document, parsed text and chunk
//! tables (with their FTS5 index) in a project's file.
//!
//! Tonight: text and Markdown are read in process; every other format is listed as not read yet, never
//! dropped quietly. The sandboxed parser worker and the other formats come with Track D.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Ingest.md.

mod chunk;

pub use chunk::{MAX_CHUNK_CHARS, chunk_text};

use cc_catalogue::{Catalogued, Entry};
use cc_store::{Migrations, ProjectStore, Row, StoreError, Val};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Ingest's own migrations. Append a step; never edit one.
pub const MIGRATIONS: Migrations = (
    "ingest",
    &["CREATE TABLE document (
            id TEXT PRIMARY KEY,
            path TEXT NOT NULL UNIQUE,
            kind TEXT NOT NULL,
            sha256 TEXT NOT NULL,
            bytes INTEGER NOT NULL,
            origin TEXT NOT NULL DEFAULT 'folder',
            state TEXT NOT NULL CHECK (state IN ('parsed', 'read_in_part', 'unreadable', 'missing')),
            problem TEXT,
            excluded_at TEXT,
            mapped_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE TABLE parsed_document (
            doc_id TEXT PRIMARY KEY REFERENCES document (id),
            text TEXT NOT NULL,
            pages TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(pages))
        );
        CREATE TABLE chunk (
            n INTEGER PRIMARY KEY,
            id TEXT NOT NULL UNIQUE,
            doc_id TEXT NOT NULL REFERENCES document (id),
            seq INTEGER NOT NULL,
            start_char INTEGER NOT NULL CHECK (start_char >= 0),
            end_char INTEGER NOT NULL CHECK (end_char > start_char),
            text TEXT NOT NULL
        );
        CREATE INDEX chunk_doc ON chunk (doc_id, seq);
        CREATE VIRTUAL TABLE chunk_fts USING fts5(
            text, content = 'chunk', content_rowid = 'n', tokenize = 'unicode61 remove_diacritics 2'
        );
        CREATE TRIGGER chunk_ai AFTER INSERT ON chunk BEGIN
            INSERT INTO chunk_fts (rowid, text) VALUES (new.n, new.text);
        END;
        CREATE TRIGGER chunk_ad AFTER DELETE ON chunk BEGIN
            INSERT INTO chunk_fts (chunk_fts, rowid, text) VALUES ('delete', old.n, old.text);
        END;"],
);

/// The caps carried from causality-tools: characters a document, chunks a document, folder depth.
pub const MAX_CHARS: usize = 1_000_000;
pub const MAX_CHUNKS: usize = 4_000;
pub const MAX_DEPTH: usize = 16;

/// Folders a walk never enters: dependencies and build output.
const SKIPPED_FOLDERS: &[&str] = &[
    "node_modules",
    "target",
    "vendor",
    "__pycache__",
    "venv",
    "bower_components",
];

/// Why mapping a folder could not start or finish. A single file that cannot be read is not an error:
/// it is listed in the [`MapReport`].
#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error("the folder {0} does not exist")]
    NoSuchFolder(PathBuf),
    #[error("{0} is not a folder")]
    NotAFolder(PathBuf),
    #[error("the folder could not be read: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl Catalogued for IngestError {
    fn entry(&self) -> Entry {
        match self {
            IngestError::NoSuchFolder(p) => Entry::new(
                "ingest/no-such-folder",
                format!("The folder {} could not be found.", p.display()),
                "Check it has not been moved or renamed, then choose it again.",
            ),
            IngestError::NotAFolder(p) => Entry::new(
                "ingest/not-a-folder",
                format!("{} is a file, not a folder.", p.display()),
                "Choose the folder that holds it instead.",
            ),
            IngestError::Io(_) => Entry::new(
                "ingest/io",
                "The folder could not be read.",
                "Check the app may read it (System Settings, Privacy and Security, Files and Folders), then try again.",
            ),
            IngestError::Store(e) => e.entry(),
        }
    }
}

pub type Result<T> = std::result::Result<T, IngestError>;

/// Where a document stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocState {
    Parsed,
    ReadInPart,
    Unreadable,
    Missing,
}

impl DocState {
    fn as_str(self) -> &'static str {
        match self {
            DocState::Parsed => "parsed",
            DocState::ReadInPart => "read_in_part",
            DocState::Unreadable => "unreadable",
            DocState::Missing => "missing",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "parsed" => DocState::Parsed,
            "read_in_part" => DocState::ReadInPart,
            "missing" => DocState::Missing,
            _ => DocState::Unreadable,
        }
    }
}

/// A document as the project lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub id: String,
    /// The path relative to the mapped folder, with `/` between parts.
    pub path: String,
    /// The file's extension, lower case (`txt`, `md`, `pdf`), or empty.
    pub kind: String,
    pub sha256: String,
    pub state: DocState,
    /// Why it was read in part or not read, in plain words.
    pub problem: Option<String>,
}

/// One page's place in the parsed text, in characters. Text and Markdown are one page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSpan {
    pub number: u32,
    pub start: usize,
    pub end: usize,
}

/// A document's parsed text. Every offset in the project (chunks, evidence) counts characters in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub doc_id: String,
    pub text: String,
    pub pages: Vec<PageSpan>,
}

/// A verbatim slice of a document's parsed text, indexed by FTS5.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub id: String,
    pub doc_id: String,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// A chunk a search found, with the matching words marked `[` `]` in its snippet.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkHit {
    pub chunk: Chunk,
    pub snippet: String,
    /// FTS5's bm25 score: lower is better.
    pub rank: f64,
}

/// A file named in the report, with why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileNote {
    pub path: String,
    pub why: String,
}

/// What one mapping did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MapReport {
    pub files_seen: usize,
    pub parsed: usize,
    pub unchanged: usize,
    pub chunks: usize,
    pub read_in_part: Vec<FileNote>,
    pub unreadable: Vec<FileNote>,
    /// Documents listed before whose files are gone; their text and evidence are kept.
    pub missing: Vec<String>,
}

/// Where mapping is, after each file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress<'a> {
    pub done: usize,
    pub total: usize,
    pub path: &'a str,
}

/// Maps a folder into a project: walks it, hashes each file, skips what is unchanged, parses, chunks
/// and indexes the rest. Never changes a source file.
pub fn map_folder(
    folder: &Path,
    store: &ProjectStore,
    mut progress: impl FnMut(&Progress<'_>),
) -> Result<MapReport> {
    if !folder.exists() {
        return Err(IngestError::NoSuchFolder(folder.to_path_buf()));
    }
    if !folder.is_dir() {
        return Err(IngestError::NotAFolder(folder.to_path_buf()));
    }
    store.migrate(MIGRATIONS)?;
    let mut files = Vec::new();
    walk(folder, folder, 0, &mut files)?;
    let mut report = MapReport {
        files_seen: files.len(),
        ..MapReport::default()
    };
    let db = store.db();
    let mut seen = BTreeSet::new();
    for (i, (path, rel)) in files.iter().enumerate() {
        seen.insert(rel.clone());
        map_file(store, path, rel, &mut report)?;
        progress(&Progress {
            done: i + 1,
            total: files.len(),
            path: rel,
        });
    }
    for r in db.rows(
        "SELECT path FROM document WHERE state <> 'missing' ORDER BY path",
        &[],
    )? {
        let path = r.text(0)?;
        if !seen.contains(path) {
            db.exec(
                "UPDATE document SET state = 'missing' WHERE path = ?",
                &[path.into()],
            )?;
            report.missing.push(path.to_string());
        }
    }
    Ok(report)
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(PathBuf, String)>) -> Result<()> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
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
            if !SKIPPED_FOLDERS.contains(&name.as_str()) {
                walk(root, &e.path(), depth + 1, out)?;
            }
        } else if meta.is_file() {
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
            out.push((e.path(), rel));
        }
    }
    Ok(())
}

/// A document's id: stable for its path in the project, so a changed file keeps its id.
pub fn doc_id(rel_path: &str) -> String {
    format!(
        "doc_{}",
        &hex::encode(Sha256::digest(rel_path.as_bytes()))[..12]
    )
}

fn map_file(store: &ProjectStore, path: &Path, rel: &str, report: &mut MapReport) -> Result<()> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            report.unreadable.push(FileNote {
                path: rel.to_string(),
                why: format!("it could not be opened ({e})"),
            });
            return Ok(());
        }
    };
    let sha = hex::encode(Sha256::digest(&bytes));
    let id = doc_id(rel);
    let db = store.db();
    let known = db.rows(
        "SELECT sha256, state FROM document WHERE id = ?",
        &[id.as_str().into()],
    )?;
    if let Some(r) = known.first()
        && r.text(0)? == sha
        && matches!(r.text(1)?, "parsed" | "read_in_part")
    {
        // Unchanged and read: skipped. A file not read before is tried again, since a newer parser
        // may read it now.
        report.unchanged += 1;
        return Ok(());
    }
    let kind = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let (state, problem, text) = parse(&kind, &bytes);
    let chunks = text.as_deref().map(chunk_text).unwrap_or_default();
    let (chunks, state, problem) = if chunks.len() > MAX_CHUNKS {
        (
            chunks[..MAX_CHUNKS].to_vec(),
            DocState::ReadInPart,
            Some(format!(
                "it made more than {MAX_CHUNKS} chunks; the first {MAX_CHUNKS} were kept"
            )),
        )
    } else {
        (chunks, state, problem)
    };
    db.tx(|tx| -> std::result::Result<(), StoreError> {
        tx.exec(
            "INSERT INTO document (id, path, kind, sha256, bytes, state, problem) VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET sha256 = excluded.sha256, bytes = excluded.bytes,
                 kind = excluded.kind, state = excluded.state, problem = excluded.problem,
                 mapped_at = datetime('now')",
            &[
                id.as_str().into(),
                rel.into(),
                kind.as_str().into(),
                sha.as_str().into(),
                bytes.len().into(),
                state.as_str().into(),
                problem.clone().into(),
            ],
        )?;
        tx.exec("DELETE FROM chunk WHERE doc_id = ?", &[id.as_str().into()])?;
        tx.exec("DELETE FROM parsed_document WHERE doc_id = ?", &[id.as_str().into()])?;
        if let Some(text) = &text {
            let n = text.chars().count();
            let pages = format!("[{{\"number\":1,\"start\":0,\"end\":{n}}}]");
            tx.exec(
                "INSERT INTO parsed_document (doc_id, text, pages) VALUES (?, ?, ?)",
                &[id.as_str().into(), text.as_str().into(), pages.into()],
            )?;
            for (seq, (start, end, body)) in chunks.iter().enumerate() {
                tx.exec(
                    "INSERT INTO chunk (id, doc_id, seq, start_char, end_char, text) VALUES (?, ?, ?, ?, ?, ?)",
                    &[
                        format!("{id}.{seq}").into(),
                        id.as_str().into(),
                        seq.into(),
                        (*start).into(),
                        (*end).into(),
                        body.as_str().into(),
                    ],
                )?;
            }
        }
        Ok(())
    })?;
    let note = |why: Option<String>| FileNote {
        path: rel.to_string(),
        why: why.unwrap_or_default(),
    };
    match state {
        DocState::Parsed => report.parsed += 1,
        DocState::ReadInPart => {
            report.parsed += 1;
            report.read_in_part.push(note(problem));
        }
        DocState::Unreadable | DocState::Missing => report.unreadable.push(note(problem)),
    }
    report.chunks += chunks.len();
    Ok(())
}

/// Reads a file's text. Text and Markdown only tonight; other formats are listed as not read yet.
fn parse(kind: &str, bytes: &[u8]) -> (DocState, Option<String>, Option<String>) {
    if !matches!(kind, "txt" | "text" | "md" | "markdown" | "log") {
        let shown = if kind.is_empty() {
            "files without an extension".to_string()
        } else {
            format!(".{kind} files")
        };
        return (
            DocState::Unreadable,
            Some(format!("{shown} are not read yet")),
            None,
        );
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return (
            DocState::Unreadable,
            Some("it is not plain text (UTF-8)".into()),
            None,
        );
    };
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n");
    if text.chars().count() > MAX_CHARS {
        let cut: String = text.chars().take(MAX_CHARS).collect();
        return (
            DocState::ReadInPart,
            Some(format!(
                "it is longer than {MAX_CHARS} characters; the first {MAX_CHARS} were read"
            )),
            Some(cut),
        );
    }
    (DocState::Parsed, None, Some(text))
}

/// Every document the project lists, by path.
pub fn documents(store: &ProjectStore) -> Result<Vec<Document>> {
    store.migrate(MIGRATIONS)?;
    store
        .db()
        .rows(
            "SELECT id, path, kind, sha256, state, problem FROM document ORDER BY path",
            &[],
        )?
        .iter()
        .map(|r| {
            Ok(Document {
                id: r.text(0)?.to_string(),
                path: r.text(1)?.to_string(),
                kind: r.text(2)?.to_string(),
                sha256: r.text(3)?.to_string(),
                state: DocState::parse(r.text(4)?),
                problem: r.opt_text(5)?.map(str::to_string),
            })
        })
        .collect()
}

/// A document's parsed text, or `None` when it has none.
pub fn parsed(store: &ProjectStore, doc_id: &str) -> Result<Option<Parsed>> {
    store.migrate(MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT text, pages FROM parsed_document WHERE doc_id = ?",
        &[doc_id.into()],
    )?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let text = r.text(0)?.to_string();
    let n = text.chars().count();
    let pages = serde_json::from_str::<Vec<serde_json::Value>>(r.text(1)?)
        .unwrap_or_default()
        .iter()
        .map(|p| PageSpan {
            number: p["number"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(1),
            start: p["start"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0),
            end: p["end"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(n),
        })
        .collect();
    Ok(Some(Parsed {
        doc_id: doc_id.to_string(),
        text,
        pages,
    }))
}

/// A document's chunks, in order.
pub fn chunks(store: &ProjectStore, doc_id: &str) -> Result<Vec<Chunk>> {
    store.migrate(MIGRATIONS)?;
    store
        .db()
        .rows(
            "SELECT id, doc_id, start_char, end_char, text FROM chunk WHERE doc_id = ? ORDER BY seq",
            &[doc_id.into()],
        )?
        .iter()
        .map(chunk_from)
        .collect()
}

/// Full-text search over every chunk, best first. Each word of the query is matched as written
/// (any of them), so no query syntax reaches FTS5.
pub fn search(store: &ProjectStore, query: &str, limit: usize) -> Result<Vec<ChunkHit>> {
    store.migrate(MIGRATIONS)?;
    let terms: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\""))
        .collect();
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    store
        .db()
        .rows(
            "SELECT c.id, c.doc_id, c.start_char, c.end_char, c.text,
                    snippet(chunk_fts, 0, '[', ']', '…', 12), bm25(chunk_fts)
             FROM chunk_fts JOIN chunk c ON c.n = chunk_fts.rowid
             WHERE chunk_fts MATCH ?
             ORDER BY bm25(chunk_fts), c.id
             LIMIT ?",
            &[terms.join(" OR ").into(), Val::from(limit)],
        )?
        .iter()
        .map(|r| {
            Ok(ChunkHit {
                chunk: chunk_from(r)?,
                snippet: r.text(5)?.to_string(),
                rank: r.real(6)?,
            })
        })
        .collect()
}

fn chunk_from(r: &Row) -> Result<Chunk> {
    let at = |i: usize| -> Result<usize> { Ok(usize::try_from(r.int(i)?).unwrap_or(0)) };
    Ok(Chunk {
        id: r.text(0)?.to_string(),
        doc_id: r.text(1)?.to_string(),
        start: at(2)?,
        end: at(3)?,
        text: r.text(4)?.to_string(),
    })
}

#[cfg(test)]
mod tests;
