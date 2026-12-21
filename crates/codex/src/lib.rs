//! Reference, Practice and casebooks; the Wiki's index; staleness; the retrieval seam.
//!
//! Pages are rows in the project's file, each with `description`, `as_of`, `written_by_run` and
//! `written_at` from its write. The written-at time comes from the caller ([`Codex::at`]): the Wiki
//! reads no clock. Agents pull through `index`, `list`, `page` and `search`; nothing here composes a prompt.
//! A Wiki page orients and is never evidence. The harness's own pages (`harness/`) are the person's
//! alone: whatever puts a page in front of a run asks [`shown_to_runs`] or [`Codex::search_for_runs`].
//!
//! Specified on the Causal Companion wiki: Project-Wiki.md.

mod annotation;
mod blocks;
mod digest;
mod folder;
mod gather;
mod harness;
mod inquiry;
mod mirror;
mod reference;
mod wiki;
mod writer;

pub use annotation::{Act, Annotation};
pub use blocks::{Block, blocks};
pub use digest::{DIGEST_MIN_CHARS, DigestWritten, digest_path, digest_says_enough, digest_title};
pub use folder::{
    BY_HAND, FolderNote, FolderRead, NoteKind, PAGE_BYTES, PERSON, keep_wiki_in, wiki_folder,
};
pub use gather::{gather_case_facts, gather_source, gather_sources};
pub use harness::{DroppedClaim, HARNESS_PATH, HarnessRows, ReadBehind, ToolReads, harness_body};
pub use inquiry::{Inquiry, NotDone, Taken, inquiry_body, inquiry_path, series_of};
pub use mirror::{Mirrored, folder_name};
pub use reference::{
    REFERENCE_DIR, REFERENCE_MIGRATIONS, Reference, ReferencePage, Rendered, reference_dir,
};
pub use wiki::{
    Told, ToldFrom, WIKI_ENTITY_MIN_LINKS, WIKI_ENTITY_PAGES, WIKI_MIN_CHARS, WIKI_OVERVIEW_PATH,
    WikiPage, WikiPageWritten, WikiPlan, WikiQuestion, WikiRows, WikiWritten, gather_wiki,
    overview_says_enough, plan_wiki, told_by_overview,
};
pub use writer::{
    Extracted, ExtractionRow, SourceRow, SourceSummary, Writer, app_writes, card_path,
};

use cc_catalogue::{Catalogued, Entry};
use cc_graph::{Graph, GraphError};
use cc_ingest::IngestError;
use cc_store::{Migrations, ProjectStore, Row, StoreError, Val};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

/// The Wiki's own migrations. Append a step; never edit one.
pub const MIGRATIONS: Migrations = (
    "codex",
    &[
        "CREATE TABLE codex_page (
            path TEXT PRIMARY KEY CHECK (length(path) > 0 AND substr(path, 1, 1) <> '/'),
            title TEXT NOT NULL CHECK (length(trim(title)) > 0),
            description TEXT NOT NULL CHECK (length(trim(description)) > 0),
            body_md TEXT NOT NULL,
            written_by_run TEXT NOT NULL CHECK (length(trim(written_by_run)) > 0),
            as_of TEXT NOT NULL CHECK (length(trim(as_of)) > 0),
            written_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE VIRTUAL TABLE codex_fts USING fts5(
            path UNINDEXED, title, description, body_md, tokenize = 'unicode61 remove_diacritics 2'
        );",
        "ALTER TABLE codex_page ADD COLUMN basis TEXT NOT NULL DEFAULT 'none';",
        // The overview a model wrote for a page of the wiki (S053), kept with the fingerprint of the
        // question it answers, so a page whose facts are as they were is not asked for again.
        "CREATE TABLE codex_wiki_overview (
            path TEXT PRIMARY KEY,
            asked TEXT NOT NULL CHECK (length(asked) > 0),
            words TEXT NOT NULL CHECK (length(trim(words)) > 0),
            model TEXT NOT NULL
        );",
        // A person's typed acts beside a page or a finding on it (S057): never an edit to the page, and
        // kept apart from it, so writing or clearing pages never touches one.
        "CREATE TABLE codex_annotation (
            id INTEGER PRIMARY KEY,
            path TEXT NOT NULL CHECK (length(path) > 0),
            target TEXT,
            act TEXT NOT NULL CHECK (act IN ('confirm', 'dispute', 'explain', 'exclude', 'note')),
            author TEXT NOT NULL CHECK (length(trim(author)) > 0),
            text TEXT NOT NULL CHECK (length(trim(text)) > 0),
            at TEXT NOT NULL CHECK (length(trim(at)) > 0)
        );
        CREATE INDEX codex_annotation_path ON codex_annotation (path, id);",
        // What the workspace folder was last given of each page (S058): the file and the SHA-256 of
        // what was written there, so a file whose bytes differ was edited by hand and is left alone.
        "CREATE TABLE codex_mirror (
            file TEXT PRIMARY KEY CHECK (length(file) > 0),
            sha256 TEXT NOT NULL CHECK (length(sha256) = 64)
        );",
        // The Wiki as a folder of Markdown files (ADR 0121, S335): where the folder is; what each
        // page's file held when the index last took it, so a file changed or removed since is seen;
        // and what the person should know about a file, by page.
        "CREATE TABLE codex_wiki_folder (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            path TEXT NOT NULL CHECK (length(path) > 0)
        );
        CREATE TABLE codex_file (
            path TEXT PRIMARY KEY CHECK (length(path) > 0),
            sha256 TEXT NOT NULL CHECK (length(sha256) = 64)
        );
        CREATE TABLE codex_folder_note (
            path TEXT NOT NULL,
            kind TEXT NOT NULL CHECK (kind IN ('held', 'unwritten', 'unread', 'folder')),
            why TEXT NOT NULL CHECK (length(trim(why)) > 0),
            PRIMARY KEY (path, kind)
        );",
        // The harness's own pages are searched apart (S394): a run's hits are ranked on the pages a
        // run may be shown alone, so the record that grows with every run never reorders them.
        "CREATE VIRTUAL TABLE codex_own_fts USING fts5(
            path UNINDEXED, title, description, body_md, tokenize = 'unicode61 remove_diacritics 2'
        );
        INSERT INTO codex_own_fts (path, title, description, body_md)
            SELECT path, title, description, body_md FROM codex_fts
            WHERE substr(path, 1, length('harness/')) = 'harness/';
        DELETE FROM codex_fts WHERE substr(path, 1, length('harness/')) = 'harness/';",
    ],
);

/// The hits in one search table for the query `?1`: path, title, snippet and rank.
fn hits_in(table: &str) -> String {
    format!(
        "SELECT path, title, snippet({table}, 3, '[', ']', '…', 12), bm25({table})
         FROM {table} WHERE {table} MATCH ?1"
    )
}

/// The search table a page is kept in: a run's, or the harness's own (S394).
pub(crate) fn search_table(path: &str) -> &'static str {
    if shown_to_runs(path) {
        "codex_fts"
    } else {
        "codex_own_fts"
    }
}

/// The Wiki's index's path.
pub const INDEX_PATH: &str = "index.md";
/// The most lines a section of the Wiki's index lists before it says how many it left out.
pub const SECTION_BUDGET: usize = 20;

/// Why the Wiki refused a page or could not answer.
#[derive(Debug, thiserror::Error)]
pub enum CodexError {
    #[error("the page path {0} is not a relative path ending in .md")]
    BadPath(String),
    #[error("a page had no {0}")]
    EmptyField(&'static str),
    #[error("the {writer} may not write {path}")]
    NotYours { writer: &'static str, path: String },
    #[error("an annotation had no {0}")]
    EmptyAnnotation(&'static str),
    #[error("{0} is not an act an annotation can take")]
    UnknownAct(String),
    #[error("there is no page at {0}")]
    NoPage(String),
    #[error("the Wiki's folder {folder} could not be written: {why}")]
    Mirror { folder: String, why: String },
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error(transparent)]
    Ingest(#[from] IngestError),
}

impl Catalogued for CodexError {
    fn entry(&self) -> Entry {
        match self {
            CodexError::BadPath(p) => Entry::new(
                "codex/bad-path",
                format!(
                    "A page could not be saved at {p}: pages live at relative paths ending in .md."
                ),
                "The page was not saved. Report it with the run that wrote it.",
            ),
            CodexError::EmptyField(f) => Entry::new(
                "codex/empty-field",
                format!("A page could not be saved because it had no {f}."),
                "The page was not saved. Report it with the run that wrote it.",
            ),
            CodexError::NotYours { writer, path } => Entry::new(
                "codex/not-yours",
                format!(
                    "A page could not be saved at {path}: the {writer} writes only its own pages."
                ),
                "The page was not saved. Report it with the run that wrote it.",
            ),
            CodexError::EmptyAnnotation(f) => Entry::new(
                "codex/empty-annotation",
                format!("The note could not be kept because it had no {f}."),
                "Say what the note is, a dispute's reason among it, and keep it again.",
            ),
            CodexError::UnknownAct(a) => Entry::new(
                "codex/unknown-act",
                format!(
                    "The note could not be kept: {a} is not confirm, dispute, explain, exclude or note."
                ),
                "Choose one of the five, and keep it again.",
            ),
            CodexError::NoPage(p) => Entry::new(
                "codex/no-page",
                format!("The note could not be kept: the Wiki has no page {p}."),
                "Open the page again from the Wiki, and keep the note there.",
            ),
            CodexError::Mirror { folder, why } => Entry::new(
                "codex/mirror",
                format!("The Wiki's folder {folder} could not be written ({why})."),
                "Check the folder is there and can be written, or choose another in Settings. Your \
                 work and the Wiki itself are kept either way.",
            ),
            CodexError::Store(e) => e.entry(),
            CodexError::Graph(e) => e.entry(),
            CodexError::Ingest(e) => e.entry(),
        }
    }
}

pub type Result<T> = std::result::Result<T, CodexError>;

/// What rows a page was written from, so a later read can tell whether they have changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Basis {
    /// Not written from rows the Wiki can check (a run's own record); never reported stale by rows.
    #[default]
    None,
    /// The project's map: its nodes and edges.
    Graph,
    /// One document's row, and the map extracted from it.
    Document(String),
    /// One document's row, and what it alone gives the map (S300): each link with only this
    /// document's own evidence, and no join. Another document read later in the same map leaves it
    /// as it was, so a document's pages can be written as soon as it is read.
    DocumentAlone(String),
    /// What the Wiki's index is built from: the documents, the map and the other pages.
    Index,
    /// One chapter's text (S052), by the chapter's number: what its digest was written from.
    Chapter(i64),
}

impl Basis {
    fn to_text(&self) -> String {
        match self {
            Basis::None => "none".into(),
            Basis::Graph => "graph".into(),
            Basis::Document(id) => format!("document:{id}"),
            Basis::DocumentAlone(id) => format!("document-alone:{id}"),
            Basis::Index => "index".into(),
            Basis::Chapter(n) => format!("chapter:{n}"),
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "graph" => Basis::Graph,
            "index" => Basis::Index,
            s => match s.strip_prefix("chapter:").map(str::parse) {
                Some(Ok(n)) => Basis::Chapter(n),
                _ if s.starts_with("document-alone:") => {
                    Basis::DocumentAlone(s["document-alone:".len()..].to_string())
                }
                _ => s
                    .strip_prefix("document:")
                    .map_or(Basis::None, |id| Basis::Document(id.to_string())),
            },
        }
    }
}

/// One Wiki page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    /// Relative, ending in `.md`, such as `entities/ada-byron.md`.
    pub path: String,
    pub title: String,
    /// One line saying what the page holds, shown in lists and the index.
    pub description: String,
    pub body_md: String,
    /// The run that wrote it.
    pub written_by_run: String,
    /// What the page describes as of: a mark, not a time. For a page with a [`Basis`], the fingerprint
    /// of its rows when it was written, set by [`Codex::write`]; otherwise the run it reflects.
    pub as_of: String,
    /// The rows it was written from.
    pub basis: Basis,
    /// Read back only: when it was written, an ISO 8601 UTC date and time (`2026-11-05T01:02:03Z`),
    /// given by the writer's caller through [`Codex::at`]. Ignored when writing.
    pub written_at: String,
    /// Read back only: plain words saying the page is out of date and why, when its rows have changed.
    /// Ignored when writing.
    pub stale: Option<String>,
    /// Read back only: the person's annotations beside the page, oldest first (S057). Kept apart from
    /// the page, so a write neither sets nor loses one. Ignored when writing.
    pub annotations: Vec<Annotation>,
}

/// A page as a list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSummary {
    pub path: String,
    pub title: String,
    pub description: String,
    pub written_by_run: String,
    pub as_of: String,
    /// When it was written, an ISO 8601 UTC date and time.
    pub written_at: String,
    /// Plain words saying the page is out of date and why, when it is.
    pub stale: Option<String>,
}

/// A page a search found, with the matching words marked `[` `]` in its snippet.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub title: String,
    pub snippet: String,
    /// FTS5's bm25 score: lower is better.
    pub rank: f64,
}

/// A run, as the Wiki's index lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunLine {
    pub kind: String,
    pub id: String,
    pub outcome: String,
}

/// The rows the Wiki's index is built from, gathered by the crates that own them (documents from
/// `ingest`, counts from `graph`, runs from the host), so the Wiki reads no other crate's tables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaseFacts {
    pub brief: Option<String>,
    pub documents_listed: usize,
    pub documents_read: usize,
    pub documents_read_in_part: usize,
    pub documents_missing: usize,
    pub documents_excluded: usize,
    /// Pages read from the web, kept as documents beside the folders' (S080).
    pub pages_read: usize,
    /// Files no parser read, each with why.
    pub not_read: Vec<String>,
    /// Documents never extracted into the map.
    pub never_extracted: Vec<String>,
    pub graph_nodes: Option<i64>,
    pub graph_edges: Option<i64>,
    /// The newest run of each kind.
    pub latest_runs: Vec<RunLine>,
    pub failed_runs: Vec<RunLine>,
    pub checks_never_run: Vec<String>,
    pub last_output: Option<String>,
    /// The chapters, each with its size, so a planner can choose what to read.
    pub chapters: Vec<String>,
    /// The whole project's summary, sentence by sentence, from its folders' (S128).
    pub summary: Vec<String>,
}

/// A project's Wiki, over its store.
pub struct Codex<'s> {
    store: &'s ProjectStore,
    /// When pages written through this Codex are written, from the caller; writing refuses without it.
    written_at: Option<String>,
    /// The person's Reference, which `reference/` paths resolve to ([`Codex::up_to`]).
    reference: Option<Reference<'s>>,
    /// The folder the Wiki's pages are files in (ADR 0121), when one is kept for the project
    /// ([`keep_wiki_in`]): a page's file is then written before its row.
    folder: Option<std::path::PathBuf>,
}

impl<'s> Codex<'s> {
    /// The Wiki over a project's store, for reading. Runs the Wiki's migrations. To write, give the
    /// time with [`Codex::at`].
    pub fn new(store: &'s ProjectStore) -> Result<Self> {
        store.migrate(MIGRATIONS)?;
        Ok(Self {
            store,
            written_at: None,
            reference: None,
            folder: folder::wiki_folder_of(store)?,
        })
    }

    /// The same Codex, writing its pages as written at `written_at`: an ISO 8601 UTC date and time
    /// the caller reads from its clock (`2026-11-05T01:02:03Z`).
    #[must_use]
    pub fn at(mut self, written_at: impl Into<String>) -> Self {
        self.written_at = Some(written_at.into());
        self
    }

    /// Writes a page as `by`, replacing any at its path, and indexes it for search. A writer may write
    /// only under its own prefix ([`Writer::owns`]). A page with a [`Basis`] has its `as_of` set to the
    /// fingerprint of those rows now, so a later read can say when they have changed. A chapter's
    /// digest carries the fingerprint of the text it was written from instead: a model's call lies
    /// between reading that text and writing the page.
    pub fn write(&self, by: Writer, page: &Page) -> Result<()> {
        check_path(&page.path)?;
        // Reference is the person's, rendered from the modules: no run writes it into a project.
        if by == Writer::Reference || !by.owns(&page.path) {
            return Err(CodexError::NotYours {
                writer: by.words(),
                path: page.path.clone(),
            });
        }
        let as_of = match page.basis {
            Basis::None => page.as_of.clone(),
            Basis::Chapter(_) if !page.as_of.trim().is_empty() => page.as_of.clone(),
            ref basis => Marks::new(self.store).mark(basis)?.unwrap_or_default(),
        };
        let written_at = self.written_at.clone().unwrap_or_default();
        for (name, value) in [
            ("title", &page.title),
            ("description", &page.description),
            ("run", &page.written_by_run),
            ("as-of mark", &as_of),
            ("written-at time", &written_at),
        ] {
            if value.trim().is_empty() {
                return Err(CodexError::EmptyField(name));
            }
        }
        let row = Page {
            as_of,
            written_at,
            ..page.clone()
        };
        // The file first, then its row (ADR 0121): a file that is the person's is never written over.
        match self.file(&row)? {
            folder::Filed::Go => self.put_row(&row),
            folder::Filed::Held => Ok(()),
        }
    }

    /// [`Codex::write`], unless the page has no [`Basis`], its row holds these words already and its
    /// file, where it has one, is as the Wiki last wrote it: a Wiki written again from the same cards
    /// leaves each page it would only stamp again as it was, its file and its time with it. Whether
    /// it was written.
    pub fn write_changed(&self, by: Writer, page: &Page) -> Result<bool> {
        if page.basis == Basis::None
            && by != Writer::Reference
            && by.owns(&page.path)
            && let Some(row) = self.row(&page.path)?
            && row.title == page.title
            && row.description == page.description
            && row.body_md == page.body_md
            && self.file_as_written(&page.path)?
        {
            return Ok(false);
        }
        self.write(by, page).map(|()| true)
    }

    /// A page's row, replacing any at its path, and its place in the search: the index of its file.
    /// `page.as_of` and `page.written_at` are kept as given.
    pub(crate) fn put_row(&self, page: &Page) -> Result<()> {
        self.store.db().tx(|tx| -> Result<()> {
            tx.exec(
                "INSERT INTO codex_page
                     (path, title, description, body_md, written_by_run, as_of, basis, written_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (path) DO UPDATE SET title = excluded.title,
                     description = excluded.description, body_md = excluded.body_md,
                     written_by_run = excluded.written_by_run, as_of = excluded.as_of,
                     basis = excluded.basis, written_at = excluded.written_at",
                &[
                    page.path.as_str().into(),
                    page.title.as_str().into(),
                    page.description.as_str().into(),
                    page.body_md.as_str().into(),
                    page.written_by_run.as_str().into(),
                    page.as_of.as_str().into(),
                    page.basis.to_text().into(),
                    page.written_at.as_str().into(),
                ],
            )?;
            for table in ["codex_fts", "codex_own_fts"] {
                tx.exec(
                    &format!("DELETE FROM {table} WHERE path = ?"),
                    &[page.path.as_str().into()],
                )?;
            }
            tx.exec(
                &format!(
                    "INSERT INTO {} (path, title, description, body_md) VALUES (?, ?, ?, ?)",
                    search_table(&page.path)
                ),
                &[
                    page.path.as_str().into(),
                    page.title.as_str().into(),
                    page.description.as_str().into(),
                    page.body_md.as_str().into(),
                ],
            )?;
            Ok(())
        })
    }

    /// A page's row as kept, with no check of whether it is out of date.
    pub(crate) fn row(&self, path: &str) -> Result<Option<Page>> {
        let rows = self.store.db().rows(
            "SELECT path, title, description, body_md, written_by_run, as_of, basis, written_at
             FROM codex_page WHERE path = ?",
            &[path.into()],
        )?;
        let Some(r) = rows.first() else {
            return Ok(None);
        };
        Ok(Some(Page {
            path: r.text(0)?.to_string(),
            title: r.text(1)?.to_string(),
            description: r.text(2)?.to_string(),
            body_md: r.text(3)?.to_string(),
            written_by_run: r.text(4)?.to_string(),
            as_of: r.text(5)?.to_string(),
            basis: Basis::parse(r.text(6)?),
            written_at: r.text(7)?.to_string(),
            ..Page::default()
        }))
    }

    /// One page, or `None` when there is none at that path, marked stale when its rows have changed,
    /// with the person's annotations beside it appended ([`Codex::annotations`]).
    pub fn page(&self, path: &str) -> Result<Option<Page>> {
        let Some(mut page) = self.page_alone(path)? else {
            return Ok(None);
        };
        page.annotations = self.annotations(path)?;
        Ok(Some(page))
    }

    /// One page as written, without its annotations.
    fn page_alone(&self, path: &str) -> Result<Option<Page>> {
        if Writer::Reference.owns(path) {
            return match &self.reference {
                Some(r) => r.page(path),
                None => Ok(None),
            };
        }
        let rows = self.store.db().rows(
            "SELECT path, title, description, body_md, written_by_run, as_of, basis, written_at
             FROM codex_page WHERE path = ?",
            &[path.into()],
        )?;
        let Some(r) = rows.first() else {
            return Ok(None);
        };
        let basis = Basis::parse(r.text(6)?);
        let as_of = r.text(5)?.to_string();
        let stale = Marks::new(self.store).stale(&basis, &as_of)?;
        Ok(Some(Page {
            path: r.text(0)?.to_string(),
            title: r.text(1)?.to_string(),
            description: r.text(2)?.to_string(),
            body_md: r.text(3)?.to_string(),
            written_by_run: r.text(4)?.to_string(),
            as_of,
            basis,
            written_at: iso_8601(r.text(7)?),
            stale,
            annotations: Vec::new(),
        }))
    }

    /// Every page, by path, each marked stale when its rows have changed; then, when this Codex reaches
    /// up to the person's Reference ([`Codex::up_to`]), every Reference page.
    pub fn list(&self) -> Result<Vec<PageSummary>> {
        let mut marks = Marks::for_every_page(self.store);
        let mut pages = self
            .rows_listed()?
            .into_iter()
            .map(|(mut p, basis)| {
                p.stale = marks.stale(&basis, &p.as_of)?;
                Ok(p)
            })
            .collect::<Result<Vec<_>>>()?;
        if let Some(r) = &self.reference {
            pages.extend(r.list()?);
        }
        Ok(pages)
    }

    /// Every page with its basis, by path, without the staleness check.
    fn rows_listed(&self) -> Result<Vec<(PageSummary, Basis)>> {
        self.store
            .db()
            .rows(
                "SELECT path, title, description, written_by_run, as_of, basis, written_at
                 FROM codex_page ORDER BY path",
                &[],
            )?
            .iter()
            .map(|r| Ok((summary_from(r)?, Basis::parse(r.text(5)?))))
            .collect()
    }

    /// Deletes the pages `by` owns that are not in `keep`, and returns how many it deleted. A writer
    /// never deletes another writer's pages.
    pub fn clear(&self, by: Writer, keep: &[String]) -> Result<usize> {
        let mut gone: Vec<String> = Vec::new();
        for (p, _) in self.rows_listed()? {
            // A page whose file is the person's stays, with its row (ADR 0121).
            if by.owns(&p.path) && !keep.contains(&p.path) && self.unfile(&p.path)? {
                gone.push(p.path);
            }
        }
        self.store.db().tx(|tx| -> Result<()> {
            for path in &gone {
                tx.exec(
                    "DELETE FROM codex_page WHERE path = ?",
                    &[path.as_str().into()],
                )?;
                tx.exec(
                    &format!("DELETE FROM {} WHERE path = ?", search_table(path)),
                    &[path.as_str().into()],
                )?;
            }
            Ok(())
        })?;
        Ok(gone.len())
    }

    /// Full-text search over titles, descriptions and bodies, best first. Each word of the query is
    /// matched as written (any of them), so no query syntax reaches FTS5. Every page is searched, the
    /// harness's own among them: this is the person's search. What a run is handed comes from
    /// [`Codex::search_for_runs`].
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>> {
        self.search_among(query, limit, true)
    }

    /// [`Codex::search`] for what is put in front of a run: the harness's own pages are passed over,
    /// and take none of the limit, so what a run dropped never comes back to a model as a hit (S098).
    /// They are kept in a table of their own, so they weigh nothing in a run's ranking either (S394).
    pub fn search_for_runs(&self, query: &str, limit: usize) -> Result<Vec<Hit>> {
        self.search_among(query, limit, false)
    }

    /// The search of the pages a run may be shown, and with `own` the harness's own pages too, each
    /// ranked within its own table.
    fn search_among(&self, query: &str, limit: usize, own: bool) -> Result<Vec<Hit>> {
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(|t| format!("\"{t}\""))
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        self.store
            .db()
            .rows(
                &format!(
                    "SELECT * FROM ({}{}) ORDER BY 4, 1 LIMIT ?2",
                    hits_in("codex_fts"),
                    if own {
                        format!(" UNION ALL {}", hits_in("codex_own_fts"))
                    } else {
                        String::new()
                    }
                ),
                &[terms.join(" OR ").into(), Val::from(limit)],
            )?
            .iter()
            .map(|r| {
                Ok(Hit {
                    path: r.text(0)?.to_string(),
                    title: r.text(1)?.to_string(),
                    snippet: r.text(2)?.to_string(),
                    rank: r.real(3)?,
                })
            })
            .collect()
    }

    /// The Wiki's index: what the agent loads first, built from rows, never from page prose. The same
    /// facts and pages always give the same bytes; every list stops at its budget and says what it left out.
    /// The harness's own pages are not listed: they are its record for the person, not the project's
    /// knowledge, so a run that only answers changes neither the index nor its mark (S098).
    pub fn index(&self, facts: &CaseFacts) -> Result<String> {
        let pages: Vec<PageSummary> = self
            .rows_listed()?
            .into_iter()
            .map(|(p, _)| p)
            .filter(|p| in_index(&p.path))
            .collect();
        let mut out = String::from(
            "# Case index\n\n_A map of this project, built from its records. It is not evidence: never cite it, \
             quote it or state a count or name from it as fact unless the evidence carries it._\n\n## State now\n\n",
        );
        match &facts.brief {
            Some(b) if !b.trim().is_empty() => out.push_str(&format!("- Brief: {}\n", b.trim())),
            _ => out.push_str("- No brief yet.\n"),
        }
        // What the whole project says, from its folders' summaries (S128).
        if !facts.summary.is_empty() {
            out.push_str(&format!(
                "- What the project says, in brief: {}\n",
                facts.summary.join(" ")
            ));
        }
        out.push_str(&format!(
            "- Documents: {} listed; {} read, {} read in part, {} not read, {} missing, {} excluded.\n",
            facts.documents_listed,
            facts.documents_read,
            facts.documents_read_in_part,
            facts.not_read.len(),
            facts.documents_missing,
            facts.documents_excluded,
        ));
        // Pages read from the web are documents too, searched and cited with the rest (S080).
        if facts.pages_read > 0 {
            out.push_str(&format!(
                "- Web pages read during research: {}, kept as documents; search_project finds their \
                 passages and read_document reads one by its address.\n",
                facts.pages_read
            ));
        }
        match (facts.graph_nodes, facts.graph_edges) {
            (Some(n), Some(e)) => out.push_str(&format!("- Map: {n} things, {e} links.\n")),
            _ => out.push_str("- The map has not been built yet.\n"),
        }
        match &facts.last_output {
            Some(o) => out.push_str(&format!("- Last output: {o}\n")),
            None => out.push_str("- No output yet.\n"),
        }
        section(
            &mut out,
            "Latest runs",
            &facts
                .latest_runs
                .iter()
                .map(|r| format!("{} `{}`: {}", r.kind, r.id, r.outcome))
                .collect::<Vec<_>>(),
            "No runs yet.",
        );
        out.push_str("\n## Not known\n");
        section(
            &mut out,
            "Not read",
            &facts.not_read,
            "Every file was read.",
        );
        section(
            &mut out,
            "Never extracted",
            &facts.never_extracted,
            "Every read document was extracted.",
        );
        section(
            &mut out,
            "Checks never run",
            &facts.checks_never_run,
            "Every check has run.",
        );
        section(
            &mut out,
            "Failed runs",
            &facts
                .failed_runs
                .iter()
                .map(|r| format!("{} `{}`: {}", r.kind, r.id, r.outcome))
                .collect::<Vec<_>>(),
            "No run failed.",
        );
        out.push_str("\n## Chapters\n");
        section(
            &mut out,
            "Chapters",
            &facts.chapters,
            "No chapters yet: the project has not been divided into parts.",
        );
        out.push_str("\n## Pages\n");
        // A card a document is one line in all, first, so the other pages are never cut for them.
        let (cards, others): (Vec<&PageSummary>, Vec<&PageSummary>) =
            pages.iter().partition(|p| Writer::Cards.owns(&p.path));
        let mut lines: Vec<String> = Vec::new();
        if !cards.is_empty() {
            lines.push(format!(
                "`{DOCUMENTS_FOLDER}/<document id>/card.md`: each document's card, {} in all.",
                cards.len()
            ));
        }
        lines.extend(
            others
                .iter()
                .map(|p| format!("`{}`: {}. {}", p.path, p.title, p.description)),
        );
        section(&mut out, "Wiki pages", &lines, "No pages yet.");
        Ok(out)
    }

    /// Builds the Wiki's index and writes it as the page `index.md`, the one page [`Writer::Index`]
    /// owns. When the same rows give the same bytes, the page is left as it was, so a run that only
    /// answers does not change it.
    pub fn write_index(&self, facts: &CaseFacts, run: &str) -> Result<Page> {
        let body = self.index(facts)?;
        let mark = Marks::new(self.store)
            .mark(&Basis::Index)?
            .unwrap_or_default();
        if let Some(old) = self.page(INDEX_PATH)?
            && old.body_md == body
            && old.as_of == mark
        {
            return Ok(old);
        }
        let page = Page {
            path: INDEX_PATH.into(),
            title: INDEX_TITLE.into(),
            description: "What the project holds and what is not known, built from its records."
                .into(),
            body_md: body,
            written_by_run: run.into(),
            as_of: mark,
            basis: Basis::Index,
            written_at: self.written_at.clone().unwrap_or_default(),
            stale: None,
            annotations: Vec::new(),
        };
        self.write(Writer::Index, &page)?;
        Ok(page)
    }
}

/// The title of the Wiki's index page.
pub const INDEX_TITLE: &str = "Case index";

/// The folder of the Wiki's tree that holds each document's source and extraction pages.
pub const DOCUMENTS_FOLDER: &str = "documents";

/// The folder of the Wiki's tree a page is shown under: its path's first part, or "Pages" for a
/// page at the Wiki's top.
pub fn tree_folder(path: &str) -> &str {
    path.split_once('/').map_or("Pages", |(folder, _)| folder)
}

/// Whether the Wiki's index lists a page: every page but itself and the harness's own.
fn in_index(path: &str) -> bool {
    path != INDEX_PATH && shown_to_runs(path)
}

/// Whether a run may be shown a Wiki page: every page but the harness's own record (`harness/`), which
/// is the person's to read. What a run dropped, or a lesson waiting for the person's review, never comes
/// back to a model as orientation, in the project it was written in or in one that draws on it (S098).
pub fn shown_to_runs(path: &str) -> bool {
    !Writer::Harness.owns(path)
}

fn section(out: &mut String, heading: &str, lines: &[String], none: &str) {
    out.push_str(&format!("\n### {heading}\n\n"));
    if lines.is_empty() {
        out.push_str(&format!("{none}\n"));
        return;
    }
    for l in lines.iter().take(SECTION_BUDGET) {
        out.push_str(&format!("- {l}\n"));
    }
    if lines.len() > SECTION_BUDGET {
        out.push_str(&format!(
            "- … and {} more, not shown.\n",
            lines.len() - SECTION_BUDGET
        ));
    }
}

fn check_path(path: &str) -> Result<()> {
    let bad = path.is_empty()
        || path.starts_with('/')
        || !path.ends_with(".md")
        || path
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        || path.chars().any(|c| c.is_control() || c == '\\');
    if bad {
        Err(CodexError::BadPath(path.to_string()))
    } else {
        Ok(())
    }
}

fn summary_from(r: &Row) -> Result<PageSummary> {
    Ok(PageSummary {
        path: r.text(0)?.to_string(),
        title: r.text(1)?.to_string(),
        description: r.text(2)?.to_string(),
        written_by_run: r.text(3)?.to_string(),
        as_of: r.text(4)?.to_string(),
        written_at: iso_8601(r.text(6)?),
        stale: None,
    })
}

/// A stored written-at time as ISO 8601. Pages written before the caller gave the time hold SQLite's
/// UTC `YYYY-MM-DD HH:MM:SS`, which reads as `YYYY-MM-DDTHH:MM:SSZ`.
fn iso_8601(stored: &str) -> String {
    match stored.split_once(' ') {
        Some((date, time)) if !stored.contains('T') => format!("{date}T{time}Z"),
        _ => stored.to_string(),
    }
}

/// The fingerprints of the rows pages are written from, read once per call and kept.
struct Marks<'s> {
    store: &'s ProjectStore,
    graph: Option<String>,
    documents: Option<HashMap<String, String>>,
    chapters: Option<BTreeMap<i64, String>>,
    /// Whether every document's facts are read in one pass over the map (S327), as a list of every
    /// page wants; one page alone reads its own document's.
    every: bool,
    facts: Option<HashMap<String, cc_graph::DocumentFacts>>,
    own: Option<HashMap<String, std::collections::BTreeSet<String>>>,
}

impl<'s> Marks<'s> {
    fn new(store: &'s ProjectStore) -> Self {
        Marks {
            store,
            graph: None,
            documents: None,
            chapters: None,
            every: false,
            facts: None,
            own: None,
        }
    }

    /// The marks for a list of every page (S327): the map is read once for all the documents, where
    /// a read for each document's page made the list wait on every link as many times as it has pages.
    fn for_every_page(store: &'s ProjectStore) -> Self {
        Marks {
            every: true,
            ..Self::new(store)
        }
    }

    /// What a document's evidence cites, as [`Graph::cited_by_document`] gives it, or with `alone` as
    /// [`Graph::cited_by_document_alone`] does: read for this document, or taken from the one read of
    /// them all.
    fn cited(&mut self, id: &str, alone: bool) -> Result<cc_graph::DocumentFacts> {
        let graph = Graph::new(self.store)?;
        if !self.every {
            return Ok(if alone {
                graph.cited_by_document_alone(id)?
            } else {
                graph.cited_by_document(id)?
            });
        }
        if self.facts.is_none() {
            self.facts = Some(graph.cited_by_every_document()?);
        }
        let mut facts = self
            .facts
            .as_ref()
            .and_then(|f| f.get(id).cloned())
            .unwrap_or_default();
        if alone {
            if self.own.is_none() {
                self.own = Some(graph.evidence_by_document()?);
            }
            let own = self.own.as_ref().and_then(|o| o.get(id));
            for e in &mut facts.edges {
                e.evidence_ids
                    .retain(|ev| own.is_some_and(|o| o.contains(ev)));
            }
        }
        Ok(facts)
    }

    /// Each chapter's fingerprint as the map now makes its text, whatever was last rendered.
    fn chapter(&mut self, n: i64) -> Result<Option<String>> {
        if self.chapters.is_none() {
            self.chapters = Some(Graph::new(self.store)?.chapter_fingerprints()?);
        }
        Ok(self.chapters.as_ref().and_then(|c| c.get(&n).cloned()))
    }

    fn graph(&mut self) -> Result<String> {
        if let Some(g) = &self.graph {
            return Ok(g.clone());
        }
        let g = Graph::new(self.store)?.fingerprint()?;
        self.graph = Some(g.clone());
        Ok(g)
    }

    /// Each document's row as one string: what its source page states.
    fn documents(&mut self) -> Result<&HashMap<String, String>> {
        if self.documents.is_none() {
            let rows = cc_ingest::documents(self.store)?
                .into_iter()
                .map(|d| {
                    let row = format!(
                        "{}\0{}\0{}\0{:?}\0{}\0{}",
                        d.path,
                        d.kind,
                        d.sha256,
                        d.state,
                        d.problem.unwrap_or_default(),
                        d.date.unwrap_or_default()
                    );
                    (d.id, row)
                })
                .collect();
            self.documents = Some(rows);
        }
        Ok(self.documents.get_or_insert_with(HashMap::new))
    }

    /// The fingerprint of a basis's rows now, or `None` when they are gone (a document no longer listed).
    fn mark(&mut self, basis: &Basis) -> Result<Option<String>> {
        let mut h = Sha256::new();
        match basis {
            Basis::None => return Ok(None),
            Basis::Graph => return self.graph().map(Some),
            Basis::Chapter(n) => return self.chapter(*n),
            Basis::Document(id) | Basis::DocumentAlone(id) => {
                let Some(row) = self.documents()?.get(id).cloned() else {
                    return Ok(None);
                };
                h.update(row.as_bytes());
                h.update([1]);
                // Only what this document supports: another document's change leaves it current.
                // The same events joined across documents are not its own: a map joins them afresh
                // each time, and its pages read "out of date" though nothing they say had changed.
                let mut facts = self.cited(id, matches!(basis, Basis::DocumentAlone(_)))?;
                facts.edges.retain(|e| e.kind != "SAME_AS");
                h.update(format!("{facts:?}").as_bytes());
            }
            Basis::Index => {
                let mut docs: Vec<(String, String)> = self
                    .documents()?
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                docs.sort();
                for (id, row) in docs {
                    h.update(id.as_bytes());
                    h.update(row.as_bytes());
                    h.update([1]);
                }
                h.update(self.graph()?.as_bytes());
                for (p, _) in (Codex {
                    store: self.store,
                    written_at: None,
                    reference: None,
                    folder: None,
                })
                .rows_listed()?
                {
                    if in_index(&p.path) {
                        for part in [&p.path, &p.title, &p.description] {
                            h.update(part.as_bytes());
                            h.update([0]);
                        }
                    }
                }
            }
        }
        Ok(Some(hex::encode(h.finalize())[..16].to_string()))
    }

    /// Plain words saying why a page written as of `as_of` from `basis` is out of date, if it is.
    fn stale(&mut self, basis: &Basis, as_of: &str) -> Result<Option<String>> {
        let words = match (basis, self.mark(basis)?) {
            (Basis::None, _) => None,
            (_, Some(now)) if now == as_of => None,
            (Basis::Graph, _) => Some("The map has changed since this page was written."),
            (Basis::Document(_) | Basis::DocumentAlone(_), None) => {
                Some("Its document is no longer in the project.")
            }
            (Basis::Document(_) | Basis::DocumentAlone(_), Some(_)) => Some(
                "Its document, or what the map took from it, has changed since this page was written.",
            ),
            (Basis::Chapter(_), None) => Some("Its chapter is no longer one of the project's."),
            (Basis::Chapter(_), Some(_)) => {
                Some("Its chapter has changed since this digest was written.")
            }
            (Basis::Index, _) => Some(
                "The project's documents, map or pages have changed since this index was built.",
            ),
        };
        Ok(words.map(str::to_string))
    }
}

#[cfg(test)]
mod tests;
