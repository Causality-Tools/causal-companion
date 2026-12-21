//! Folder walking, the parser worker, OCR order and chunking. Owns the document, parsed text and chunk
//! tables (with their FTS5 index) in a project's file.
//!
//! The parsers run under caps (file size, pages, characters, chunks, time): text and Markdown, Word
//! (`.docx`), email (`.eml`), PDF, Excel (`.xlsx`) and PowerPoint (`.pptx`), a span a page, a sheet or a
//! slide. Any other format is listed as not read yet, never dropped quietly. The app reads each file in
//! the parser worker (S042), a process of its own in the sandbox with no network ([`ParserWorker`]); a
//! [`Parser`] in process reads for tests and for tools that map a folder of their own. A PDF's pages with
//! no text layer are listed ([`unread_pages`]) and read again when asked ([`read_again`]). They are read by
//! OCR (S043) only with the crate's `ocr` feature, which is off (ADR 0098): then, on macOS, by Apple Vision
//! in the OCR worker, a second process in a sandbox of its own. Without it, as the app and `harness` are
//! built, no scan is read on any system ([`reads_scans`]). A page read from the web is kept as a document too, of origin "fetched"
//! ([`keep_fetched`], S080): read by the same parser under the same caps, cited like a file, and never
//! the map's to mark missing, extract or summarise.
//!
//! Specified on the Causal Companion wiki: Reading-a-Folder.md.

mod chunk;
mod fetched;
mod ocr;
mod parse;
mod pdf;
mod preview;
mod sheet;
mod vtt;
mod worker;

pub use chunk::{Headings, MAX_CHUNK_CHARS, chunk_text};
pub use fetched::{
    FETCHED, Fetched, FetchedPage, Kept, PUBLIC, READ_AGAIN_SECS, fetched_fresh, fetched_since,
    keep_fetched,
};
pub use ocr::Unread;
pub use parse::{ParseOut, parse_date};
pub use preview::{PREVIEW_VERSION, Preview, PreviewOf, PreviewRange, preview, slice_chars};
pub use vtt::Cue;
pub use worker::{PARSE_MODE, ParseFn, ParserWorker, serve_parse, serve_parser_if_asked};

mod meaning;
use cc_catalogue::{Catalogued, Entry};
use cc_store::{Migrations, ProjectStore, Row, StoreError, Val};
pub use meaning::{
    Drawn, Embed, EmbedReport, Gathered, Meaning, chunks_across, document_vectors,
    documents_across, embed_chunks, file_of, gather_across, meaning_of, parsed_across, qualify,
    qualify_key, search_across, search_by_meaning, search_hybrid, searchable_by_meaning, unqualify,
    unqualify_key,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Ingest's own migrations. Append a step; never edit one.
pub const MIGRATIONS: Migrations = (
    "ingest",
    &[
        "CREATE TABLE document (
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
        END;",
        "ALTER TABLE document ADD COLUMN doc_date TEXT;",
        // Each chunk's vector by meaning (S044), with the model that made it, as little-endian f32.
        "CREATE TABLE chunk_vector (
            chunk_n INTEGER NOT NULL,
            model TEXT NOT NULL CHECK (length(trim(model)) > 0),
            vector BLOB NOT NULL CHECK (length(vector) > 0 AND length(vector) % 4 = 0),
            PRIMARY KEY (chunk_n, model)
        );
        CREATE TRIGGER chunk_vd AFTER DELETE ON chunk BEGIN
            DELETE FROM chunk_vector WHERE chunk_n = old.n;
        END;",
        // What the document says it is, and the rules its date and status were last read with (S125).
        "ALTER TABLE document ADD COLUMN doc_status TEXT;
        ALTER TABLE document ADD COLUMN stated INTEGER;",
        // The version of the reader that read each document (S149); none, before versions were kept, is 1.
        "ALTER TABLE document ADD COLUMN reader INTEGER;",
        // Something about how a document was read that its source page says (S152).
        "ALTER TABLE document ADD COLUMN note TEXT;",
        // The model the project's passages were last all embedded with (S019).
        "CREATE TABLE meaning_model (
            one INTEGER PRIMARY KEY CHECK (one = 1),
            model TEXT NOT NULL CHECK (length(trim(model)) > 0)
        );",
        // Each address a page was read from the web at (S080): the document its content is kept as (of
        // origin 'fetched', its path the first address it was read at), the host, when it was fetched
        // (seconds since 1970) and the search that found it. A page read from the web is Public.
        "CREATE TABLE fetched_page (
            url TEXT PRIMARY KEY CHECK (length(trim(url)) > 0),
            doc_id TEXT NOT NULL REFERENCES document (id),
            host TEXT NOT NULL CHECK (length(trim(host)) > 0),
            fetched_at INTEGER NOT NULL CHECK (fetched_at >= 0),
            query TEXT,
            level TEXT NOT NULL DEFAULT 'public' CHECK (level = 'public')
        );
        CREATE INDEX fetched_page_doc ON fetched_page (doc_id);",
        // The pages no OCR engine read (S043), as JSON: `pages`, numbered from 1, and `why`, the reason
        // they share ([`Unread`]); none when every page was read.
        "ALTER TABLE document ADD COLUMN unread_pages TEXT CHECK (unread_pages IS NULL OR json_valid(unread_pages));",
    ],
);

/// The rules a document's own date and status are read from its text with; a change reads them again
/// for every mapped document, with no new parse (S125).
const STATED_RULES: i64 = 1;

/// The caps carried from causality-tools: characters a document, chunks a document, folder depth.
pub const MAX_CHARS: usize = 1_000_000;
pub const MAX_CHUNKS: usize = 4_000;
pub const MAX_DEPTH: usize = 16;

/// The caps a mapping runs under, recorded in its report. A file over the size or time cap is not read;
/// one over the page, character or chunk cap is read in part. Either way the report says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caps {
    pub max_file_bytes: u64,
    pub max_pages: usize,
    pub max_chars: usize,
    pub max_chunks: usize,
    pub parse_seconds: u64,
    /// The seconds OCR may take on one file's pages, inside the parse's own time (S043); none where OCR is
    /// not run, as in the parser worker, whose sandbox gives the engine nothing. The OCR worker reads a
    /// file with a time of its own ([`ocr_seconds`]).
    pub ocr_seconds: Option<u64>,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            max_file_bytes: 100 * 1024 * 1024,
            max_pages: 200,
            max_chars: MAX_CHARS,
            max_chunks: MAX_CHUNKS,
            parse_seconds: 30,
            ocr_seconds: Some(20),
        }
    }
}

/// Whether this build reads scans: only with the `ocr` feature, on macOS (ADR 0098). Without it a PDF's
/// page with no text layer says the app does not read scans yet, and no OCR worker is started.
pub const fn reads_scans() -> bool {
    ocr::has_engine()
}

/// The seconds the OCR worker may take over `pages` pages: the parse's own time, and three seconds a page
/// (an `assumption`, to be checked on real scans: the engine read a page of the samples in under one).
pub fn ocr_seconds(caps: &Caps, pages: usize) -> u64 {
    caps.parse_seconds
        .saturating_add(3 * u64::try_from(pages.min(caps.max_pages)).unwrap_or(u64::MAX))
}

fn size_words(bytes: u64) -> String {
    match bytes {
        b if b >= 1024 * 1024 => format!("{} MB", b / (1024 * 1024)),
        b if b >= 1024 => format!("{} KB", b / 1024),
        b => format!("{b} bytes"),
    }
}

/// "page 4, which has", "pages 2 and 5, which have", "pages 2, 3 and 9, which have"; past six, the first
/// five and how many more.
fn page_list(pages: &[u32]) -> String {
    match pages {
        [_] => format!("{}, which has", pages_named(pages)),
        _ => format!("{}, which have", pages_named(pages)),
    }
}

/// "page 4", "pages 2 and 5", "pages 2, 3 and 9"; past six, the first five and how many more.
pub fn pages_named(pages: &[u32]) -> String {
    let n = pages.len();
    let shown: Vec<String> = pages
        .iter()
        .take(if n > 6 { 5 } else { n })
        .map(u32::to_string)
        .collect();
    match shown.as_slice() {
        [one] => format!("page {one}"),
        _ if n > 6 => format!("pages {} and {} more", shown.join(", "), n - 5),
        [rest @ .., last] => format!("pages {} and {last}", rest.join(", ")),
        [] => "no page".to_string(),
    }
}

/// Why a file was not read, or read only in part. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileProblem {
    CouldNotOpen(String),
    TooLarge {
        bytes: u64,
        cap: u64,
    },
    TooSlow {
        seconds: u64,
    },
    NotReadYet {
        kind: String,
    },
    NotText,
    Damaged {
        kind: String,
        why: String,
    },
    /// Locked with a password the app does not have, or encrypted in a way it cannot undo.
    Locked {
        kind: String,
    },
    /// No page was read: none has a text layer, as a scan has none, and OCR read no words on any (S043).
    NeedsOcr {
        pages: usize,
        why: Unread,
    },
    /// Read, but not these pages (numbered from 1): they have no text layer, and OCR read no words on them.
    /// Where a cap cut the reading short as well, `cut` is that cap's problem: the pages stay named beside
    /// it, so they are still read by OCR, listed and read again when asked.
    PagesNeedOcr {
        pages: Vec<u32>,
        why: Unread,
        #[serde(default)]
        cut: Option<Box<FileProblem>>,
    },
    TooManyPages {
        pages: usize,
        cap: usize,
    },
    TooLong {
        chars: usize,
        cap: usize,
    },
    TooManyChunks {
        cap: usize,
    },
}

impl FileProblem {
    /// What a reading cut short by `cap` says, after what it said `before`: pages OCR did not read stay
    /// named, the cap beside them; anything else gives way to the cap, as one cap does to the next.
    pub(crate) fn cut_short(before: Option<FileProblem>, cap: FileProblem) -> FileProblem {
        match before {
            Some(FileProblem::PagesNeedOcr { pages, why, .. }) => FileProblem::PagesNeedOcr {
                pages,
                why,
                cut: Some(Box::new(cap)),
            },
            _ => cap,
        }
    }
}

impl Catalogued for FileProblem {
    fn entry(&self) -> Entry {
        let again = "It is kept on the list; try again after changing the file.";
        let part = "The rest of it is not in the project; split the file to read it all.";
        match self {
            FileProblem::CouldNotOpen(why) => Entry::new(
                "ingest/could-not-open",
                format!("Couldn't open this file ({why})."),
                "Check the app may read it, then map the folder again.",
            ),
            FileProblem::TooLarge { bytes, cap } => Entry::new(
                "ingest/too-large",
                format!(
                    "Couldn't open this file: it is {}, over the {} a file may be.",
                    size_words(*bytes),
                    size_words(*cap)
                ),
                again,
            ),
            FileProblem::TooSlow { seconds } => Entry::new(
                "ingest/too-slow",
                format!("Couldn't open this file: reading it took longer than {seconds} seconds."),
                again,
            ),
            FileProblem::NotReadYet { kind } => Entry::new(
                "ingest/not-read-yet",
                if kind.is_empty() {
                    "Couldn't open this file: files without an extension are not read yet."
                        .to_string()
                } else {
                    format!("Couldn't open this file: .{kind} files are not read yet.")
                },
                "It is kept on the list and will be read when the app can read its format.",
            ),
            FileProblem::NotText => Entry::new(
                "ingest/not-text",
                "Couldn't open this file: it is not plain text (UTF-8).",
                again,
            ),
            FileProblem::Damaged { kind, why } => Entry::new(
                "ingest/damaged",
                format!("Couldn't open this .{kind} file: {why}."),
                again,
            ),
            FileProblem::Locked { kind } => Entry::new(
                "ingest/locked",
                format!("Couldn't open this .{kind} file: it is locked with a password."),
                "Save a copy without the password in the folder, then update the map.",
            ),
            FileProblem::NeedsOcr { pages, why } => Entry::new(
                "ingest/needs-ocr",
                format!(
                    "Couldn't read this file: {} text the app can read, and {} (it may be a scan).",
                    if *pages == 1 {
                        "its page has no".to_string()
                    } else {
                        format!("none of its {pages} pages has")
                    },
                    why.words(*pages)
                ),
                unread_fix(why, "It is kept on the list"),
            ),
            FileProblem::PagesNeedOcr { pages, why, cut } => {
                let unread = format!(
                    "Read in part: couldn't read {} no text the app can read, and {}",
                    page_list(pages),
                    why.words(pages.len())
                );
                let fix = unread_fix(why, "The other pages are in the project");
                match cut.as_deref().map(Catalogued::entry) {
                    None => Entry::new("ingest/pages-need-ocr", format!("{unread}."), fix),
                    // Both are said, the cap after the pages: "...; and the file has 450 pages and the
                    // first 200 were read."
                    Some(cap) => Entry::new(
                        "ingest/pages-need-ocr",
                        format!(
                            "{unread}; and {}",
                            cap.message
                                .strip_prefix("Read in part: ")
                                .unwrap_or(&cap.message)
                        ),
                        format!("{fix} {}", cap.next_step),
                    ),
                }
            }
            FileProblem::TooManyPages { pages, cap } => Entry::new(
                "ingest/too-many-pages",
                format!("Read in part: the file has {pages} pages and the first {cap} were read."),
                part,
            ),
            FileProblem::TooLong { chars, cap } => Entry::new(
                "ingest/too-long",
                format!(
                    "Read in part: the file has {chars} characters and the first {cap} were read."
                ),
                part,
            ),
            FileProblem::TooManyChunks { cap } => Entry::new(
                "ingest/too-many-chunks",
                format!(
                    "Read in part: the file made more than {cap} chunks and the first {cap} were kept."
                ),
                part,
            ),
        }
    }
}

/// What to do about pages OCR did not read, after `kept`.
fn unread_fix(why: &Unread, kept: &str) -> String {
    match why {
        Unread::NoEngine => {
            format!("{kept}, and will be read once the app reads scans.")
        }
        Unread::Stored => {
            format!("{kept}, and will be read once the app reads pictures kept this way.")
        }
        _ => format!("{kept}. Try again reads it once more."),
    }
}

/// Folders a walk never enters: dependencies and build output, and the backups made of a Working
/// Document beside it (S162), which are never read.
const SKIPPED_FOLDERS: &[&str] = &[
    "Backups",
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
    #[error("more than one document ends with {path}")]
    AmbiguousPath { path: String, matches: Vec<String> },
    #[error("the project lists no document {0} in its folders")]
    NoSuchDocument(String),
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The embedding model failed, in its own words.
    #[error("{}", .0.message)]
    Embed(Entry),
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
            IngestError::AmbiguousPath { path, matches } => Entry::new(
                "ingest/ambiguous-path",
                format!(
                    "More than one document ends with {path}: {}.",
                    matches.join(", ")
                ),
                "Give more of the path, so that only one matches.",
            ),
            IngestError::NoSuchDocument(path) => Entry::new(
                "ingest/no-such-document",
                format!("{path} is not a document in this project's folders."),
                "Map the folder again, then try once more.",
            ),
            IngestError::Store(e) => e.entry(),
            IngestError::Embed(e) => e.clone(),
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
    /// The document's own date, `YYYY-MM-DD`, when it states one (an email's `Date:`, a `Date:` or
    /// `Last updated:` field, an Office file's properties).
    pub date: Option<String>,
    /// What the document says it is, from a `Status:` field near its top (S125).
    pub status: Option<String>,
    /// Something about how it was read that its source page says: "1 table nested more than two deep is read
    /// flattened into its cell" (S152).
    pub note: Option<String>,
    /// Where it came from, when it is a page read from the web (S080): its path is then its address,
    /// and it is Public. None for a folder's file.
    pub fetched: Option<Fetched>,
}

/// One page's place in the parsed text, in characters. Text and Markdown are one page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageSpan {
    pub number: u32,
    pub start: usize,
    pub end: usize,
    pub kind: PageKind,
}

/// What a page is: a numbered page (a PDF's), one whose words OCR read from its picture (S043), a
/// workbook's sheet by its name, a deck's slide, or a meeting transcript with its cues' times (S151).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageKind {
    Page,
    Scan,
    Sheet(String),
    Slide,
    Transcript(Vec<Cue>),
}

/// Where a span is, as a person cites it: a workbook's cell or cells (`Costs!C14`, `Costs!B3:C4`), else
/// its sheet (`sheet Costs`); a deck's slide (`slide 4`); a PDF's page (`page 3`), one read by OCR saying so
/// (`page 3, read by OCR`), since its words are the engine's reading of a picture; a transcript's moment
/// (`00:14:32, Sam`). None in a document of one numbered page.
pub fn place(parsed: &Parsed, start: usize, end: usize) -> Option<String> {
    let page = parsed
        .pages
        .iter()
        .find(|p| (p.start..p.end).contains(&start))
        .or_else(|| parsed.pages.iter().find(|p| p.end == start))?;
    let name = match &page.kind {
        PageKind::Page => {
            return (parsed.pages.len() > 1).then(|| format!("page {}", page.number));
        }
        PageKind::Scan => return Some(format!("page {}, read by OCR", page.number)),
        PageKind::Slide => return Some(format!("slide {}", page.number)),
        PageKind::Transcript(cues) => {
            let last = end.saturating_sub(1).max(start);
            return vtt::place(cues, start - page.start, last.saturating_sub(page.start));
        }
        PageKind::Sheet(name) => name,
    };
    let text: String = parsed
        .text
        .chars()
        .skip(page.start)
        .take(page.end - page.start)
        .collect();
    let last = end
        .saturating_sub(1)
        .max(start)
        .min(page.end.saturating_sub(1));
    let cells = (
        sheet::cell_at(&text, start - page.start),
        sheet::cell_at(&text, last.saturating_sub(page.start)),
    );
    let sheet = sheet::sheet_ref(name);
    Some(match cells {
        (Some(a), Some(b)) if a == b => format!("{sheet}!{a}"),
        (Some(a), Some(b)) => format!("{sheet}!{a}:{b}"),
        (Some(a), None) => format!("{sheet}!{a}"),
        // A span that begins at the sheet's heading or letters is the sheet, not its last cell.
        (None, _) => format!("sheet {name}"),
    })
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
    /// The headings it is under in its document (`2 Requirements > 2.1 Security`), worked out from the
    /// document's text when it is read (S146).
    pub heading: Option<String>,
}

/// Sets each chunk's heading path from its document's headings, reading each document once.
pub(crate) fn with_headings<'a>(
    store: &ProjectStore,
    chunks: impl IntoIterator<Item = &'a mut Chunk>,
) -> Result<()> {
    let mut docs: std::collections::HashMap<String, Headings> = std::collections::HashMap::new();
    for c in chunks {
        if !docs.contains_key(&c.doc_id) {
            let h = parsed(store, &c.doc_id)?
                .map(|p| Headings::of(&p.text))
                .unwrap_or_default();
            docs.insert(c.doc_id.clone(), h);
        }
        c.heading = docs.get(&c.doc_id).and_then(|h| h.path_at(c.start));
    }
    Ok(())
}

/// A chunk a search found, with the matching words marked `[` `]` in its snippet.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkHit {
    pub chunk: Chunk,
    pub snippet: String,
    /// FTS5's bm25 score: lower is better.
    pub rank: f64,
}

/// A file named in the report: what went wrong, and its words (the catalogue entry's message).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileNote {
    pub path: String,
    pub problem: FileProblem,
    pub why: String,
}

impl FileNote {
    fn new(path: &str, problem: FileProblem) -> Self {
        Self {
            path: path.to_string(),
            why: problem.entry().message,
            problem,
        }
    }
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
    /// The caps this mapping ran under.
    pub caps: Caps,
    /// Stopped before every file was mapped: what was mapped is kept, nothing was marked missing, and
    /// the next mapping picks up (unchanged files are skipped).
    pub stopped: bool,
    /// Folders passed over because they are gone or cannot be read; their documents are kept.
    pub folders_unread: Vec<FolderNote>,
    /// Files left out of the evidence: the Working Document, read as the person's draft (S168).
    pub left_out: Vec<String>,
    /// Unchanged files read again because their format's reader is newer than the one that read them (S149),
    /// by path with their kind.
    pub read_again: Vec<(String, String)>,
    /// Files the newer reader could not read, which keep their older reading, with why.
    pub kept_older: Vec<FileNote>,
    /// Why the files this mapping read were read outside the sandbox, when they were (S042).
    pub unconfined: Option<String>,
}

impl MapReport {
    /// The files read again by a newer reader, in words: "12 Word files and 1 PDF read again by a newer
    /// reader." (S149)
    pub fn read_again_words(&self) -> Option<String> {
        if self.read_again.is_empty() {
            return None;
        }
        let mut by: std::collections::BTreeMap<&'static str, usize> =
            std::collections::BTreeMap::new();
        for (_, kind) in &self.read_again {
            *by.entry(kind_name(kind)).or_insert(0) += 1;
        }
        let parts: Vec<String> = by
            .iter()
            .map(|(name, n)| match (*n, *name) {
                (1, "PDF") => "1 PDF".to_string(),
                (n, "PDF") => format!("{n} PDFs"),
                (1, name) => format!("1 {name} file"),
                (n, name) => format!("{n} {name} files"),
            })
            .collect();
        let list = match parts.as_slice() {
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
            [] => String::new(),
        };
        Some(format!("{list} read again by a newer reader."))
    }
}

/// A format's name as a person says it.
fn kind_name(kind: &str) -> &'static str {
    match kind {
        "docx" => "Word",
        "xlsx" | "xlsm" => "Excel",
        "pdf" => "PDF",
        "pptx" => "PowerPoint",
        "html" | "htm" => "web page",
        "eml" => "email",
        "vtt" => "transcript",
        _ => "text",
    }
}

/// Who reads a file into text (S042): the parser worker, a process of its own in the sandbox, for the app;
/// [`InProcess`] for tests and tools that map a folder of their own.
pub trait Parser: Send + Sync {
    /// Reads the file at `path`, a file of `kind` whose bytes the map has read as `bytes`, under `caps`. A
    /// parser that crashes, overruns or is refused something is a [`FileProblem`], never a failure of the
    /// map: the next file is read.
    fn parse(
        &self,
        kind: &str,
        path: &Path,
        bytes: Vec<u8>,
        caps: &Caps,
    ) -> std::result::Result<ParseOut, FileProblem>;

    /// Why files are read outside the sandbox, when they are, in words the map's report says.
    fn unconfined(&self) -> Option<String> {
        None
    }

    /// The same asked before anything is read, for what is read only inside the sandbox (a page from
    /// the web, S080): why this parser would read it outside, in words that follow "and". None when
    /// it reads inside the sandbox, or says nothing of where it reads.
    fn outside_sandbox(&self) -> Option<String> {
        self.unconfined()
            .map(|_| "the app's parser reads outside it now".to_string())
    }

    /// Forgets a check of the OCR engine that failed, so the next scan checks it again (S043): called as
    /// a map begins and before "Try again", which could otherwise never read a page in a session whose
    /// first check failed. A check that passed is kept.
    fn check_again(&self) {}
}

/// The parsers in this process, each file on a thread under the time cap: for tests, and for tools that map
/// a folder of their own. A thread that overruns cannot be stopped, only abandoned.
#[derive(Debug, Clone, Copy, Default)]
pub struct InProcess;

impl Parser for InProcess {
    fn parse(
        &self,
        kind: &str,
        _path: &Path,
        bytes: Vec<u8>,
        caps: &Caps,
    ) -> std::result::Result<ParseOut, FileProblem> {
        parse::parse_with_limit(kind, bytes, caps)
    }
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
    progress: impl FnMut(&Progress<'_>),
) -> Result<MapReport> {
    map_folder_with(folder, store, &Caps::default(), progress)
}

/// [`map_folder`] under the given caps.
pub fn map_folder_with(
    folder: &Path,
    store: &ProjectStore,
    caps: &Caps,
    progress: impl FnMut(&Progress<'_>),
) -> Result<MapReport> {
    map_folder_until(folder, store, caps, progress, &|| false)
}

/// [`map_folder_with`], asking `stop` before each file: once it says yes, mapping ends there with
/// `stopped` set. What was mapped is kept and nothing is marked missing, so the next mapping picks up.
pub fn map_folder_until(
    folder: &Path,
    store: &ProjectStore,
    caps: &Caps,
    progress: impl FnMut(&Progress<'_>),
    stop: &dyn Fn() -> bool,
) -> Result<MapReport> {
    if !folder.exists() {
        return Err(IngestError::NoSuchFolder(folder.to_path_buf()));
    }
    if !folder.is_dir() {
        return Err(IngestError::NotAFolder(folder.to_path_buf()));
    }
    let root = Root {
        path: folder.to_path_buf(),
        prefix: String::new(),
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
    };
    map_roots_until(std::slice::from_ref(&root), store, caps, progress, stop)
}

/// One folder a project maps, and what its documents' paths begin with: nothing for the project's
/// first folder, its name and " › " for each added after (S160), so two folders' files never share a
/// path and a document names its folder ("Company › policies/leave.md").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub path: PathBuf,
    pub prefix: String,
    /// Names at the folder's top that a map passes over, whatever their case: the project's Wiki,
    /// kept as a folder in its Working Folder (ADR 0121), is never read as a document. A folder of
    /// the same name further down is read as any other.
    pub skip: Vec<String>,
    /// Whether a link found in the folder is followed, one level (S339): the Working Folder's, where
    /// the person links in a reference file or folder kept elsewhere. A link found inside a linked
    /// folder is never followed, nor one that leads back into the folder or to a folder that holds it.
    pub links: bool,
    /// Files inside a name passed over that are read all the same, each by its path under the folder
    /// ("wiki/Decisions-Log.md"): the pages the person wrote in the project's Wiki, which are
    /// documents too (ADR 0123, S344). No link is followed on the way to one.
    pub keep: Vec<String>,
}

impl Root {
    /// Whether a document's path is this folder's, given every folder's prefixes: a prefixed folder's
    /// paths start with its prefix; the unprefixed folder holds every path no other prefix claims.
    pub fn holds(&self, path: &str, roots: &[Root]) -> bool {
        if self.prefix.is_empty() {
            !roots
                .iter()
                .any(|r| !r.prefix.is_empty() && path.starts_with(&r.prefix))
        } else {
            path.starts_with(&self.prefix)
        }
    }
}

/// A folder mapping passed over, and why, in plain words. Its documents are kept as they were.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderNote {
    pub folder: PathBuf,
    pub why: String,
}

/// Maps several folders into a project, in order, as [`map_folder_until`] maps one. A folder gone or
/// unreadable is passed over and named in the report's `folders_unread`; its documents are kept as
/// they were, never marked missing. A document whose folder was removed from the project is marked
/// missing, its text kept.
pub fn map_roots_until(
    roots: &[Root],
    store: &ProjectStore,
    caps: &Caps,
    progress: impl FnMut(&Progress<'_>),
    stop: &dyn Fn() -> bool,
) -> Result<MapReport> {
    map_roots_with(roots, store, caps, &InProcess, progress, stop)
}

/// [`map_roots_until`], each file read by `parser`: the app's is the parser worker (S042).
pub fn map_roots_with(
    roots: &[Root],
    store: &ProjectStore,
    caps: &Caps,
    parser: &dyn Parser,
    mut progress: impl FnMut(&Progress<'_>),
    stop: &dyn Fn() -> bool,
) -> Result<MapReport> {
    store.migrate(MIGRATIONS)?;
    parser.check_again();
    let mut files = Vec::new();
    let mut unread: Vec<&Root> = Vec::new();
    let mut folders_unread = Vec::new();
    for root in roots {
        let why = if !root.path.exists() {
            Some(IngestError::NoSuchFolder(root.path.clone()))
        } else if !root.path.is_dir() {
            Some(IngestError::NotAFolder(root.path.clone()))
        } else {
            let mut walking = Walking::of(root);
            match walk(&mut walking, &root.path, 0, false) {
                Ok(()) => {
                    files.extend(
                        walking
                            .out
                            .into_iter()
                            .map(|(path, rel)| (path, format!("{}{rel}", root.prefix))),
                    );
                    None
                }
                Err(e) => Some(e),
            }
        };
        if let Some(e) = why {
            folders_unread.push(FolderNote {
                folder: root.path.clone(),
                why: e.entry().message,
            });
            unread.push(root);
        }
    }
    let mut report = MapReport {
        files_seen: files.len(),
        caps: caps.clone(),
        folders_unread,
        ..MapReport::default()
    };
    let db = store.db();
    let mut seen = BTreeSet::new();
    for (i, (path, rel)) in files.iter().enumerate() {
        if stop() {
            report.stopped = true;
            return Ok(report);
        }
        seen.insert(rel.clone());
        map_file(store, path, rel, caps, parser, &mut report)?;
        progress(&Progress {
            done: i + 1,
            total: files.len(),
            path: rel,
        });
    }
    // A page read from the web is in no folder: it is never the map's to mark missing (S080).
    for r in db.rows(
        "SELECT path FROM document WHERE state <> 'missing' AND origin <> ?1 ORDER BY path",
        &[FETCHED.into()],
    )? {
        let path = r.text(0)?;
        if seen.contains(path) || unread.iter().any(|root| root.holds(path, roots)) {
            continue;
        }
        db.exec(
            "UPDATE document SET state = 'missing' WHERE path = ?",
            &[path.into()],
        )?;
        report.missing.push(path.to_string());
    }
    Ok(report)
}

/// A name the system or an office program keeps beside the person's own files, never theirs to read:
/// one starting with a dot (`.DS_Store`), the lock file Word, Excel and PowerPoint keep while a file is
/// open (`~$report.docx`), Windows' `Thumbs.db` and `desktop.ini`, and the Finder's custom-icon file.
/// Such a file coming and going is no change to the folder.
fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.')
        || name.starts_with("~$")
        || matches!(name, "Thumbs.db" | "desktop.ini" | "Icon\r")
}

/// Whether the system hides the file or folder from the person: on macOS, the Finder's hidden flag.
#[cfg(target_os = "macos")]
fn is_flagged_hidden(meta: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    hides(meta.st_flags())
}

/// Whether a file's flags hold macOS's hidden flag (`UF_HIDDEN`).
#[cfg(target_os = "macos")]
fn hides(flags: u32) -> bool {
    const UF_HIDDEN: u32 = 0x8000;
    flags & UF_HIDDEN != 0
}

#[cfg(not(target_os = "macos"))]
fn is_flagged_hidden(_: &std::fs::Metadata) -> bool {
    false
}

/// One folder being walked: what is passed over at its top, whether its links are followed, where
/// the links followed so far led, and the files found, each with its path under the folder.
struct Walking<'a> {
    root: &'a Path,
    /// The folder with every link on the way to it followed, to tell a link that leads back into it.
    real_root: PathBuf,
    skip: &'a [String],
    /// The files read inside a name passed over, each by its path under the folder (S344).
    keep: &'a [String],
    links: bool,
    followed: BTreeSet<PathBuf>,
    out: Vec<(PathBuf, String)>,
}

impl<'a> Walking<'a> {
    fn of(root: &'a Root) -> Self {
        Walking {
            root: &root.path,
            real_root: std::fs::canonicalize(&root.path).unwrap_or_else(|_| root.path.clone()),
            skip: &root.skip,
            keep: &root.keep,
            links: root.links,
            followed: BTreeSet::new(),
            out: Vec::new(),
        }
    }

    /// A file found at `path`, named by its path under the folder. Inside a name passed over
    /// (`kept_only`), only a file the folder names to keep is taken.
    fn found(&mut self, path: PathBuf, name: String, kept_only: bool) {
        let rel = path
            .strip_prefix(self.root)
            .map(|p| {
                p.components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or(name);
        if kept_only && !self.keep.contains(&rel) {
            return;
        }
        self.out.push((path, rel));
    }

    /// Whether anything is kept under `name`, a name passed over at the folder's top.
    fn keeps_under(&self, name: &str) -> bool {
        self.keep.iter().any(|k| {
            k.split_once('/')
                .is_some_and(|(top, _)| top.eq_ignore_ascii_case(name))
        })
    }
}

/// Every file under `dir`. What the folder names to pass over is passed over at its own top, in any
/// case. A link is passed over, unless the folder's links are followed (S339): then a link to a file
/// gives that file and a link to a folder is walked, each named by where the link is, one level only:
/// `linked` says the walk is already inside a linked folder, where no further link is followed. A link
/// that leads back into the folder, to it or to a folder that holds it would add nothing or never end,
/// and is passed over, as is a second link to the same place and one that leads nowhere.
fn walk(w: &mut Walking<'_>, dir: &Path, depth: usize, linked: bool) -> Result<()> {
    walk_in(w, dir, depth, linked, false)
}

/// [`walk`], with `kept_only` inside a name the folder passes over: there only the files it names to
/// keep are taken (S344), and no link is followed.
fn walk_in(
    w: &mut Walking<'_>,
    dir: &Path,
    depth: usize,
    linked: bool,
    kept_only: bool,
) -> Result<()> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_hidden_name(&name) {
            continue;
        }
        // A name passed over is still walked for the files kept inside it, and for nothing else.
        let passed_over = depth == 0 && w.skip.iter().any(|s| s.eq_ignore_ascii_case(&name));
        if passed_over && !w.keeps_under(&name) {
            continue;
        }
        let kept_only = kept_only || passed_over;
        let Ok(mut meta) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        let mut through_link = linked;
        if meta.file_type().is_symlink() {
            if !w.links || linked || kept_only {
                continue;
            }
            let Ok(target) = std::fs::canonicalize(e.path()) else {
                continue;
            };
            if target.starts_with(&w.real_root)
                || w.real_root.starts_with(&target)
                || !w.followed.insert(target.clone())
            {
                continue;
            }
            let Ok(of_target) = std::fs::metadata(&target) else {
                continue;
            };
            meta = of_target;
            through_link = true;
        }
        if is_flagged_hidden(&meta) {
            continue;
        }
        if meta.is_dir() {
            if !SKIPPED_FOLDERS.contains(&name.as_str()) {
                walk_in(w, &e.path(), depth + 1, through_link, kept_only)?;
            }
        } else if meta.is_file() {
            w.found(e.path(), name, kept_only);
        }
    }
    Ok(())
}

fn is_left_out(store: &ProjectStore, id: &str) -> Result<bool> {
    Ok(!store
        .db()
        .rows(
            "SELECT 1 FROM document WHERE id = ? AND excluded_at IS NOT NULL",
            &[id.into()],
        )?
        .is_empty())
}

/// Leaves a document out of the evidence (S168): the person's Working Document is read as their draft,
/// never searched, read as a source or cited. Its passages go from the index, it leaves the project's
/// list of documents, and mapping passes over it, even before it was ever mapped.
pub fn leave_out(store: &ProjectStore, path: &str) -> Result<()> {
    store.migrate(MIGRATIONS)?;
    let id = doc_id(path);
    let kind = Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let db = store.db();
    db.exec(
        "INSERT INTO document (id, path, kind, sha256, bytes, state, excluded_at)
         VALUES (?1, ?2, ?3, '', 0, 'unreadable', datetime('now'))
         ON CONFLICT (id) DO UPDATE SET excluded_at = datetime('now')",
        &[id.as_str().into(), path.into(), kind.as_str().into()],
    )?;
    db.exec("DELETE FROM chunk WHERE doc_id = ?", &[id.as_str().into()])?;
    db.exec(
        "DELETE FROM parsed_document WHERE doc_id = ?",
        &[id.as_str().into()],
    )?;
    Ok(())
}

/// Brings a document left out back into the evidence: the next mapping reads it again.
pub fn bring_back(store: &ProjectStore, path: &str) -> Result<()> {
    store.migrate(MIGRATIONS)?;
    store.db().exec(
        "UPDATE document SET excluded_at = NULL, sha256 = '' WHERE id = ?",
        &[doc_id(path).as_str().into()],
    )?;
    Ok(())
}

/// The ids of the documents left out of the evidence.
pub fn left_out(store: &ProjectStore) -> Result<BTreeSet<String>> {
    store.migrate(MIGRATIONS)?;
    store
        .db()
        .rows("SELECT id FROM document WHERE excluded_at IS NOT NULL", &[])?
        .iter()
        .map(|r| Ok(r.text(0)?.to_string()))
        .collect()
}

/// The documents left out of the evidence, by id with their paths (S174).
pub fn left_out_documents(store: &ProjectStore) -> Result<Vec<(String, String)>> {
    store.migrate(MIGRATIONS)?;
    store
        .db()
        .rows(
            "SELECT id, path FROM document WHERE excluded_at IS NOT NULL ORDER BY path",
            &[],
        )?
        .iter()
        .map(|r| Ok((r.text(0)?.to_string(), r.text(1)?.to_string())))
        .collect()
}

/// Whether the app reads files of this kind (their extension, lowercase).
pub fn reads_kind(kind: &str) -> bool {
    parse::reads(kind)
}

/// A document's id: stable for its path in the project, so a changed file keeps its id.
pub fn doc_id(rel_path: &str) -> String {
    format!(
        "doc_{}",
        &hex::encode(Sha256::digest(rel_path.as_bytes()))[..12]
    )
}

fn map_file(
    store: &ProjectStore,
    path: &Path,
    rel: &str,
    caps: &Caps,
    parser: &dyn Parser,
    report: &mut MapReport,
) -> Result<()> {
    let kind = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let id = doc_id(rel);
    let db = store.db();
    if is_left_out(store, &id)? {
        // The person's Working Document: read as their draft, never mapped as a source (S168).
        report.left_out.push(rel.to_string());
        return Ok(());
    }
    // Over the size cap: listed, never read into memory.
    if size > caps.max_file_bytes {
        let problem = FileProblem::TooLarge {
            bytes: size,
            cap: caps.max_file_bytes,
        };
        record(store, &id, rel, &kind, "", size, &problem)?;
        report.unreadable.push(FileNote::new(rel, problem));
        return Ok(());
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            report
                .unreadable
                .push(FileNote::new(rel, FileProblem::CouldNotOpen(e.to_string())));
            return Ok(());
        }
    };
    let sha = hex::encode(Sha256::digest(&bytes));
    let known = db.rows(
        "SELECT sha256, state, COALESCE(reader, 1), COALESCE(unread_pages, '') FROM document WHERE id = ?",
        &[id.as_str().into()],
    )?;
    // A scan no page of which OCR read, unchanged since and read by this reader (S043): where the engine
    // had its turn, another reading would come to the same and take the OCR worker's time again, at every
    // map. It stays listed as it is, and "Try again" reads it ([`read_again`]). One OCR was never run on
    // is read again here, like any file not read before.
    if let Some(r) = known.first()
        && r.text(0)? == sha
        && r.text(1)? == "unreadable"
        && r.int(2)? >= parse::reader_version(&kind)
        && let Some(kept) = KeptUnread::of(r.text(3)?)
        && kept.why.settled()
    {
        let problem = FileProblem::NeedsOcr {
            pages: kept.pages.len(),
            why: kept.why,
        };
        report.unreadable.push(FileNote::new(rel, problem));
        return Ok(());
    }
    // Read before, unchanged, by a reader older than its format's now (S149): read again.
    let mut again = false;
    if let Some(r) = known.first()
        && r.text(0)? == sha
        && matches!(r.text(1)?, "parsed" | "read_in_part")
    {
        if r.int(2)? >= parse::reader_version(&kind) {
            // Unchanged and read: skipped, its date and status read again if their rules changed. A
            // file not read before is tried again, since a newer parser may read it now.
            restate(store, &id)?;
            report.unchanged += 1;
            return Ok(());
        }
        again = true;
    }
    let out = if parse::reads(&kind) {
        let out = parser.parse(&kind, path, bytes, caps);
        if report.unconfined.is_none() {
            report.unconfined = parser.unconfined();
        }
        out
    } else {
        Err(FileProblem::NotReadYet { kind: kind.clone() })
    };
    let out = match out {
        Ok(out) => out,
        Err(problem) if again => {
            // The newer reader could not read it: its older reading stands, and it is named.
            restate(store, &id)?;
            report.unchanged += 1;
            report.kept_older.push(FileNote::new(rel, problem));
            return Ok(());
        }
        Err(problem) => {
            record(store, &id, rel, &kind, &sha, size, &problem)?;
            report.unreadable.push(FileNote::new(rel, problem));
            return Ok(());
        }
    };
    if again {
        report.read_again.push((rel.to_string(), kind.clone()));
    }
    let mut chunks = chunk_text(&out.text);
    let mut in_part = out.in_part.clone();
    if chunks.len() > caps.max_chunks {
        chunks.truncate(caps.max_chunks);
        in_part = Some(FileProblem::cut_short(
            in_part,
            FileProblem::TooManyChunks {
                cap: caps.max_chunks,
            },
        ));
    }
    let parsed = Parsed {
        doc_id: id.clone(),
        text: out.text,
        pages: out.pages,
    };
    let problem = in_part.clone();
    record_parsed(
        store,
        &id,
        rel,
        &kind,
        &sha,
        size,
        problem.as_ref(),
        &parsed,
        &chunks,
        out.date,
        out.note.as_deref(),
    )?;
    restate(store, &id)?;
    report.parsed += 1;
    report.chunks += chunks.len();
    if let Some(p) = in_part {
        report.read_in_part.push(FileNote::new(rel, p));
    }
    Ok(())
}

/// Records a file that was not read: listed with its problem, and no text or chunks.
#[allow(clippy::too_many_arguments)]
fn record(
    store: &ProjectStore,
    id: &str,
    rel: &str,
    kind: &str,
    sha: &str,
    size: u64,
    problem: &FileProblem,
) -> Result<()> {
    write_doc(
        store,
        id,
        rel,
        kind,
        sha,
        size,
        DocState::Unreadable,
        Some(problem),
        None,
        &[],
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn record_parsed(
    store: &ProjectStore,
    id: &str,
    rel: &str,
    kind: &str,
    sha: &str,
    size: u64,
    problem: Option<&FileProblem>,
    parsed: &Parsed,
    chunks: &[(usize, usize, String)],
    date: Option<String>,
    note: Option<&str>,
) -> Result<()> {
    let state = if problem.is_some() {
        DocState::ReadInPart
    } else {
        DocState::Parsed
    };
    write_doc(
        store,
        id,
        rel,
        kind,
        sha,
        size,
        state,
        problem,
        Some(parsed),
        chunks,
        date,
        note,
    )
}

/// Writes a folder's file as a document: its row, its text and its chunks, in one transaction.
#[allow(clippy::too_many_arguments)]
fn write_doc(
    store: &ProjectStore,
    id: &str,
    rel: &str,
    kind: &str,
    sha: &str,
    size: u64,
    state: DocState,
    problem: Option<&FileProblem>,
    parsed: Option<&Parsed>,
    chunks: &[(usize, usize, String)],
    date: Option<String>,
    note: Option<&str>,
) -> Result<()> {
    let words = problem.map(|p| p.entry().message);
    // The pages no OCR engine read, kept by number with why, so they can be listed and read again (S043).
    let unread: Option<String> = match problem {
        Some(FileProblem::PagesNeedOcr { pages, why, .. }) => Some(KeptUnread {
            pages: pages.clone(),
            why: why.clone(),
        }),
        Some(FileProblem::NeedsOcr { pages, why }) => Some(KeptUnread {
            pages: (1..=u32::try_from(*pages).unwrap_or(u32::MAX)).collect(),
            why: why.clone(),
        }),
        _ => None,
    }
    .and_then(|kept| serde_json::to_string(&kept).ok());
    store.db().tx(|tx| {
        write_doc_in(
            tx, id, rel, kind, sha, size, state, words, parsed, chunks, date, note, "folder",
            unread,
        )
    })?;
    Ok(())
}

/// A document's row, text and chunks, written inside a transaction the caller holds: `words` is why it
/// was not read or read in part, `origin` where it came from (`folder`, or [`FETCHED`]), and `unread` the
/// pages no OCR engine read with why, as JSON (S043), which only a folder's file keeps.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_doc_in(
    tx: &cc_store::Tx<'_>,
    id: &str,
    rel: &str,
    kind: &str,
    sha: &str,
    size: u64,
    state: DocState,
    words: Option<String>,
    parsed: Option<&Parsed>,
    chunks: &[(usize, usize, String)],
    date: Option<String>,
    note: Option<&str>,
    origin: &str,
    unread: Option<String>,
) -> std::result::Result<(), StoreError> {
    tx.exec(
        "INSERT INTO document (id, path, kind, sha256, bytes, state, problem, doc_date, reader, note, origin,
             unread_pages)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (id) DO UPDATE SET sha256 = excluded.sha256, bytes = excluded.bytes,
             kind = excluded.kind, state = excluded.state, problem = excluded.problem,
             doc_date = excluded.doc_date, reader = excluded.reader, note = excluded.note, stated = NULL,
             origin = excluded.origin, unread_pages = excluded.unread_pages, mapped_at = datetime('now')",
        &[
            id.into(),
            rel.into(),
            kind.into(),
            sha.into(),
            Val::Int(i64::try_from(size).unwrap_or(i64::MAX)),
            state.as_str().into(),
            words.clone().into(),
            date.clone().into(),
            Val::Int(parse::reader_version(kind)),
            note.into(),
            origin.into(),
            unread.into(),
        ],
    )?;
    tx.exec("DELETE FROM chunk WHERE doc_id = ?", &[id.into()])?;
    tx.exec("DELETE FROM parsed_document WHERE doc_id = ?", &[id.into()])?;
    if let Some(p) = parsed {
        let pages = serde_json::Value::Array(
            p.pages
                .iter()
                .map(|s| {
                    let mut page =
                        serde_json::json!({ "number": s.number, "start": s.start, "end": s.end });
                    match &s.kind {
                        PageKind::Page => {}
                        PageKind::Scan => page["kind"] = "scan".into(),
                        PageKind::Sheet(name) => {
                            page["kind"] = "sheet".into();
                            page["name"] = name.as_str().into();
                        }
                        PageKind::Slide => page["kind"] = "slide".into(),
                        PageKind::Transcript(cues) => {
                            page["kind"] = "transcript".into();
                            page["cues"] = cues
                                .iter()
                                .map(|c| serde_json::json!([c.at, c.seconds, c.speaker]))
                                .collect();
                        }
                    }
                    page
                })
                .collect(),
        )
        .to_string();
        tx.exec(
            "INSERT INTO parsed_document (doc_id, text, pages) VALUES (?, ?, ?)",
            &[id.into(), p.text.as_str().into(), pages.into()],
        )?;
        for (seq, (start, end, body)) in chunks.iter().enumerate() {
            tx.exec(
                "INSERT INTO chunk (id, doc_id, seq, start_char, end_char, text) VALUES (?, ?, ?, ?, ?, ?)",
                &[
                    format!("{id}.{seq}").into(),
                    id.into(),
                    seq.into(),
                    (*start).into(),
                    (*end).into(),
                    body.as_str().into(),
                ],
            )?;
        }
    }
    Ok(())
}

impl Document {
    /// The document as a summary or a question names it: its path, then its own date and status when
    /// it states them: "plan.md, dated 2026-10-21, status: plan" (S125).
    pub fn label(&self) -> String {
        let mut s = self.path.clone();
        if let Some(d) = &self.date {
            s.push_str(&format!(", dated {d}"));
        }
        if let Some(st) = &self.status {
            s.push_str(&format!(", status: {st}"));
        }
        s
    }
}

/// Reads a mapped document's own date and status from its parsed text, unless they were read with
/// today's rules: a date field and a `Status:` field near its top. A date the parse took from an email
/// header or the file's properties stays when the text states none.
fn restate(store: &ProjectStore, id: &str) -> Result<()> {
    let rows = store
        .db()
        .rows("SELECT stated FROM document WHERE id = ?", &[id.into()])?;
    if rows.first().map(|r| r.opt_int(0)).transpose()?.flatten() == Some(STATED_RULES) {
        return Ok(());
    }
    let Some(p) = parsed(store, id)? else {
        return Ok(());
    };
    store.db().exec(
        "UPDATE document SET doc_date = COALESCE(?1, doc_date), doc_status = ?2, stated = ?3 WHERE id = ?4",
        &[
            parse::date_line(&p.text).into(),
            parse::status_line(&p.text).into(),
            Val::Int(STATED_RULES),
            id.into(),
        ],
    )?;
    Ok(())
}

/// Every document the project lists, by path.
pub fn documents(store: &ProjectStore) -> Result<Vec<Document>> {
    store.migrate(MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT id, path, kind, sha256, state, problem, doc_date, doc_status, note, origin FROM document
         WHERE excluded_at IS NULL ORDER BY path",
        &[],
    )?;
    // Where each page read from the web came from, looked up only when the project holds one.
    let mut from = match rows.iter().any(|r| r.text(9).is_ok_and(|o| o == FETCHED)) {
        true => fetched::fetched_by_document(store)?,
        false => Default::default(),
    };
    rows.iter()
        .map(|r| {
            let id = r.text(0)?.to_string();
            let fetched = match r.text(9)? == FETCHED {
                true => Some(from.remove(&id).unwrap_or_else(|| Fetched {
                    host: String::new(),
                    at: 0,
                    at_words: String::new(),
                    query: None,
                    also_at: Vec::new(),
                })),
                false => None,
            };
            Ok(Document {
                id,
                path: r.text(1)?.to_string(),
                kind: r.text(2)?.to_string(),
                sha256: r.text(3)?.to_string(),
                state: DocState::parse(r.text(4)?),
                problem: r.opt_text(5)?.map(str::to_string),
                date: r.opt_text(6)?.map(str::to_string),
                status: r.opt_text(7)?.map(str::to_string),
                note: r.opt_text(8)?.map(str::to_string),
                fetched,
            })
        })
        .collect()
}

/// The documents the project's folders hold: every document but the pages read from the web (S080).
/// These are what the map extracts, summarises and counts as its own; a page read is cited like them
/// and is none of the map's.
pub fn folder_documents(store: &ProjectStore) -> Result<Vec<Document>> {
    Ok(documents(store)?
        .into_iter()
        .filter(|d| d.fetched.is_none())
        .collect())
}

/// The pages of a document no OCR engine read, as its row keeps them (S043).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct KeptUnread {
    /// Numbered from 1.
    pages: Vec<u32>,
    /// The reason they share.
    why: Unread,
}

impl KeptUnread {
    /// What a row's `unread_pages` holds; none when it holds none.
    fn of(kept: &str) -> Option<Self> {
        serde_json::from_str(kept).ok()
    }
}

/// A document with pages no OCR engine read (S043): what the window lists as "couldn't read".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadPages {
    pub doc_id: String,
    pub path: String,
    /// The pages not read, numbered from 1.
    pub pages: Vec<u32>,
    /// None of the file was read: every page it has is among them.
    pub whole: bool,
    /// Why, in the words the file is listed with.
    pub why: String,
}

/// The documents with pages no OCR engine read, by path. One whose file is gone, or left out of the
/// evidence, is not among them.
pub fn unread_pages(store: &ProjectStore) -> Result<Vec<UnreadPages>> {
    store.migrate(MIGRATIONS)?;
    store
        .db()
        .rows(
            "SELECT id, path, unread_pages, state, COALESCE(problem, '') FROM document
             WHERE unread_pages IS NOT NULL AND excluded_at IS NULL AND state <> 'missing'
             ORDER BY path",
            &[],
        )?
        .iter()
        .map(|r| {
            Ok(UnreadPages {
                doc_id: r.text(0)?.to_string(),
                path: r.text(1)?.to_string(),
                pages: KeptUnread::of(r.text(2)?)
                    .map(|k| k.pages)
                    .unwrap_or_default(),
                whole: DocState::parse(r.text(3)?) == DocState::Unreadable,
                why: r.text(4)?.to_string(),
            })
        })
        .collect()
}

/// Reads one document again, whatever was read of it before (S043's "Try again" on a page OCR could not
/// read): its file under `roots` is read by `parser` as a map reads a changed file, its pages with no
/// text layer by OCR, and its text, chunks and problem replaced by this reading. The report is the
/// one file's.
pub fn read_again(
    roots: &[Root],
    store: &ProjectStore,
    caps: &Caps,
    parser: &dyn Parser,
    path: &str,
) -> Result<MapReport> {
    store.migrate(MIGRATIONS)?;
    let id = doc_id(path);
    let listed = store.db().rows(
        "SELECT 1 FROM document WHERE id = ? AND path = ? AND excluded_at IS NULL",
        &[id.as_str().into(), path.into()],
    )?;
    let root = roots.iter().find(|r| r.holds(path, roots));
    let (Some(root), false) = (root, listed.is_empty()) else {
        return Err(IngestError::NoSuchDocument(path.to_string()));
    };
    let file = root
        .path
        .join(path.strip_prefix(root.prefix.as_str()).unwrap_or(path));
    if !file.is_file() {
        return Err(IngestError::NoSuchDocument(path.to_string()));
    }
    parser.check_again();
    // As a file never read: the map's own steps then read it, whatever its hash.
    store.db().exec(
        "UPDATE document SET sha256 = '' WHERE id = ?",
        &[id.as_str().into()],
    )?;
    let mut report = MapReport {
        files_seen: 1,
        caps: caps.clone(),
        ..MapReport::default()
    };
    map_file(store, &file, path, caps, parser, &mut report)?;
    Ok(report)
}

/// A document by its path in the project, or by the end of its path (`minutes.docx`, `notes/memo.md`)
/// when only one document's path ends that way. `None` when none does.
pub fn document_by_path(store: &ProjectStore, path: &str) -> Result<Option<Document>> {
    let wanted = path.trim().trim_start_matches("./").replace('\\', "/");
    let docs = documents(store)?;
    if let Some(d) = docs.iter().find(|d| d.path == wanted) {
        return Ok(Some(d.clone()));
    }
    let tail = format!("/{wanted}");
    let mut found: Vec<&Document> = docs.iter().filter(|d| d.path.ends_with(&tail)).collect();
    if found.is_empty() {
        // Some tools save names percent-encoded (a wiki's `26%2D27.md` for `26-27.md`): a path asked
        // in either spelling finds the file in the other.
        let decoded = percent_decoded(&wanted);
        let decoded_tail = format!("/{decoded}");
        found = docs
            .iter()
            .filter(|d| {
                let p = percent_decoded(&d.path);
                p == decoded || p.ends_with(&decoded_tail)
            })
            .collect();
    }
    match found.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some((*one).clone())),
        many => Err(IngestError::AmbiguousPath {
            path: wanted,
            matches: many.iter().map(|d| d.path.clone()).collect(),
        }),
    }
}

/// `%XX` escapes decoded, where they make UTF-8; anything else is kept as written.
fn percent_decoded(path: &str) -> String {
    let b = path.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(u8::try_from(h * 16 + l).unwrap_or(b'%'));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| path.to_string())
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
            // A sheet stored before pages had kinds has its name alone.
            kind: match (p["kind"].as_str(), p["name"].as_str()) {
                (Some("slide"), _) => PageKind::Slide,
                (Some("scan"), _) => PageKind::Scan,
                (Some("transcript"), _) => PageKind::Transcript(
                    p["cues"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|c| {
                            Some(Cue {
                                at: usize::try_from(c[0].as_u64()?).ok()?,
                                seconds: u32::try_from(c[1].as_u64()?).ok()?,
                                speaker: c[2].as_str().map(str::to_string),
                            })
                        })
                        .collect(),
                ),
                (Some("sheet") | None, Some(name)) => PageKind::Sheet(name.to_string()),
                _ => PageKind::Page,
            },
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
    let mut out = store
        .db()
        .rows(
            "SELECT id, doc_id, start_char, end_char, text FROM chunk WHERE doc_id = ? ORDER BY seq",
            &[doc_id.into()],
        )?
        .iter()
        .map(chunk_from)
        .collect::<Result<Vec<_>>>()?;
    with_headings(store, out.iter_mut())?;
    Ok(out)
}

/// What a `document` row named `d` holds to when its passages may answer a question (S306): one no
/// longer in the folder keeps its text and its vectors, so evidence pointing at it still opens, but
/// nothing of it answers (ADR 0073). One left out of the evidence (S168) answers nothing either, though
/// a summary written before it was left out is kept (S316). Each search over passages joins
/// `document d` and holds to this.
pub(crate) const ANSWERS: &str = "d.state <> 'missing' AND d.excluded_at IS NULL";

/// The ids of the documents that may answer a question ([`ANSWERS`]), so what is gathered for a
/// question beside search, such as a document's summary, holds to the same test (S313).
pub fn answering(store: &ProjectStore) -> Result<BTreeSet<String>> {
    store.migrate(MIGRATIONS)?;
    store
        .db()
        .rows(&format!("SELECT d.id FROM document d WHERE {ANSWERS}"), &[])?
        .iter()
        .map(|r| Ok(r.text(0)?.to_string()))
        .collect()
}

/// Full-text search over every chunk that may answer ([`ANSWERS`]), best first. Each word of the
/// query is matched as written (any of them), so no query syntax reaches FTS5.
pub fn search(store: &ProjectStore, query: &str, limit: usize) -> Result<Vec<ChunkHit>> {
    let mut hits = search_unheaded(store, query, limit)?;
    with_headings(store, hits.iter_mut().map(|h| &mut h.chunk))?;
    Ok(hits)
}

/// [`search`]'s hits before their headings are worked out, which reads each hit's document: a list
/// gathered deeper than it is shown is given them only for what is shown (S440).
pub(crate) fn search_unheaded(
    store: &ProjectStore,
    query: &str,
    limit: usize,
) -> Result<Vec<ChunkHit>> {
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
            &format!(
                "SELECT c.id, c.doc_id, c.start_char, c.end_char, c.text,
                        snippet(chunk_fts, 0, '[', ']', '…', 12), bm25(chunk_fts)
                 FROM chunk_fts JOIN chunk c ON c.n = chunk_fts.rowid
                 JOIN document d ON d.id = c.doc_id
                 WHERE chunk_fts MATCH ? AND {ANSWERS}
                 ORDER BY bm25(chunk_fts), c.id
                 LIMIT ?"
            ),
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
        .collect::<Result<Vec<_>>>()
}

fn chunk_from(r: &Row) -> Result<Chunk> {
    let at = |i: usize| -> Result<usize> { Ok(usize::try_from(r.int(i)?).unwrap_or(0)) };
    Ok(Chunk {
        id: r.text(0)?.to_string(),
        doc_id: r.text(1)?.to_string(),
        start: at(2)?,
        end: at(3)?,
        text: r.text(4)?.to_string(),
        heading: None,
    })
}

#[cfg(test)]
mod tests;
