//! Reference, Practice and casebooks; the case index; staleness; the retrieval seam.
//!
//! Pages are rows in the project's file, each with `description`, `as_of` and `written_by_run` from its
//! first write. Agents pull through `index`, `list`, `page` and `search`; nothing here composes a prompt.
//! A Codex page orients and is never evidence.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Codex.md.

use cc_catalogue::{Catalogued, Entry};
use cc_store::{Migrations, ProjectStore, Row, StoreError, Val};

/// The Codex's own migrations. Append a step; never edit one.
pub const MIGRATIONS: Migrations = (
    "codex",
    &["CREATE TABLE codex_page (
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
        );"],
);

/// The case index's path.
pub const INDEX_PATH: &str = "index.md";
/// The most lines a section of the case index lists before it says how many it left out.
pub const SECTION_BUDGET: usize = 20;

/// Why the Codex refused a page or could not answer.
#[derive(Debug, thiserror::Error)]
pub enum CodexError {
    #[error("the page path {0} is not a relative path ending in .md")]
    BadPath(String),
    #[error("a page had no {0}")]
    EmptyField(&'static str),
    #[error(transparent)]
    Store(#[from] StoreError),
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
            CodexError::Store(e) => e.entry(),
        }
    }
}

pub type Result<T> = std::result::Result<T, CodexError>;

/// One Codex page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Relative, ending in `.md`, such as `entities/ada-byron.md`.
    pub path: String,
    pub title: String,
    /// One line saying what the page holds, shown in lists and the index.
    pub description: String,
    pub body_md: String,
    /// The run that wrote it.
    pub written_by_run: String,
    /// What the page describes as of: the graph's fingerprint, or the run it reflects.
    pub as_of: String,
}

/// A page as a list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSummary {
    pub path: String,
    pub title: String,
    pub description: String,
    pub written_by_run: String,
    pub as_of: String,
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

/// A run, as the case index lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunLine {
    pub kind: String,
    pub id: String,
    pub outcome: String,
}

/// The rows the case index is built from, gathered by the crates that own them (documents from
/// `ingest`, counts from `graph`, runs from the host), so the Codex reads no other crate's tables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaseFacts {
    pub brief: Option<String>,
    pub documents_listed: usize,
    pub documents_read: usize,
    pub documents_read_in_part: usize,
    pub documents_missing: usize,
    pub documents_excluded: usize,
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
}

/// A project's Codex, over its store.
pub struct Codex<'s> {
    store: &'s ProjectStore,
}

impl<'s> Codex<'s> {
    /// The Codex over a project's store. Runs the Codex's migrations.
    pub fn new(store: &'s ProjectStore) -> Result<Self> {
        store.migrate(MIGRATIONS)?;
        Ok(Self { store })
    }

    /// Writes a page, replacing any at its path, and indexes it for search.
    pub fn write(&self, page: &Page) -> Result<()> {
        check_path(&page.path)?;
        for (name, value) in [
            ("title", &page.title),
            ("description", &page.description),
            ("run", &page.written_by_run),
            ("as-of mark", &page.as_of),
        ] {
            if value.trim().is_empty() {
                return Err(CodexError::EmptyField(name));
            }
        }
        self.store.db().tx(|tx| -> Result<()> {
            tx.exec(
                "INSERT INTO codex_page (path, title, description, body_md, written_by_run, as_of)
                 VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT (path) DO UPDATE SET title = excluded.title,
                     description = excluded.description, body_md = excluded.body_md,
                     written_by_run = excluded.written_by_run, as_of = excluded.as_of,
                     written_at = datetime('now')",
                &[
                    page.path.as_str().into(),
                    page.title.as_str().into(),
                    page.description.as_str().into(),
                    page.body_md.as_str().into(),
                    page.written_by_run.as_str().into(),
                    page.as_of.as_str().into(),
                ],
            )?;
            tx.exec(
                "DELETE FROM codex_fts WHERE path = ?",
                &[page.path.as_str().into()],
            )?;
            tx.exec(
                "INSERT INTO codex_fts (path, title, description, body_md) VALUES (?, ?, ?, ?)",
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

    /// One page, or `None` when there is none at that path.
    pub fn page(&self, path: &str) -> Result<Option<Page>> {
        let rows = self.store.db().rows(
            "SELECT path, title, description, body_md, written_by_run, as_of FROM codex_page WHERE path = ?",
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
        }))
    }

    /// Every page, by path.
    pub fn list(&self) -> Result<Vec<PageSummary>> {
        self.store
            .db()
            .rows(
                "SELECT path, title, description, written_by_run, as_of FROM codex_page ORDER BY path",
                &[],
            )?
            .iter()
            .map(summary_from)
            .collect()
    }

    /// Full-text search over titles, descriptions and bodies, best first. Each word of the query is
    /// matched as written (any of them), so no query syntax reaches FTS5.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>> {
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
                "SELECT path, title, snippet(codex_fts, 3, '[', ']', '…', 12), bm25(codex_fts)
                 FROM codex_fts WHERE codex_fts MATCH ? ORDER BY bm25(codex_fts), path LIMIT ?",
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

    /// The case index: what the agent loads first, built from rows, never from page prose. The same
    /// facts and pages always give the same bytes; every list stops at its budget and says what it left out.
    pub fn index(&self, facts: &CaseFacts) -> Result<String> {
        let pages: Vec<PageSummary> = self
            .list()?
            .into_iter()
            .filter(|p| p.path != INDEX_PATH)
            .collect();
        let mut out = String::from(
            "# Case index\n\n_A map of this project, built from its records. It is not evidence: never cite it, \
             quote it or state a count or name from it as fact unless the evidence carries it._\n\n## State now\n\n",
        );
        match &facts.brief {
            Some(b) if !b.trim().is_empty() => out.push_str(&format!("- Brief: {}\n", b.trim())),
            _ => out.push_str("- No brief yet.\n"),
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
        out.push_str("\n## Pages\n");
        section(
            &mut out,
            "Codex pages",
            &pages
                .iter()
                .map(|p| format!("`{}`: {}. {}", p.path, p.title, p.description))
                .collect::<Vec<_>>(),
            "No pages yet.",
        );
        Ok(out)
    }

    /// Builds the case index and writes it as the page `index.md`.
    pub fn write_index(&self, facts: &CaseFacts, run: &str, as_of: &str) -> Result<Page> {
        let page = Page {
            path: INDEX_PATH.into(),
            title: "Case index".into(),
            description: "What the project holds and what is not known, built from its records."
                .into(),
            body_md: self.index(facts)?,
            written_by_run: run.into(),
            as_of: as_of.into(),
        };
        self.write(&page)?;
        Ok(page)
    }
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
    })
}

#[cfg(test)]
mod tests;
