//! Reference, the Codex's first level (S055): what each module's terms and checks mean, rendered into
//! the person's file, never a project's. Each module's pages live under `reference/<module>/` and are
//! stamped with the hash of what they were rendered from; a module whose hash changed has its pages
//! replaced whole, so a kind it no longer declares leaves no page behind. Runs never write here: the
//! app renders it from the modules it carries, and a project's Codex reads it through [`Codex::up_to`].

use cc_store::{Migrations, PersonStore, Row};

use crate::{Codex, CodexError, Page, PageSummary, Result, Writer, check_path, iso_8601};

/// Reference's migrations, run on the person's file. Append a step; never edit one.
pub const REFERENCE_MIGRATIONS: Migrations = (
    "codex-reference",
    &["CREATE TABLE reference_page (
            path TEXT PRIMARY KEY CHECK (substr(path, 1, 10) = 'reference/'),
            module TEXT NOT NULL CHECK (length(trim(module)) > 0),
            title TEXT NOT NULL CHECK (length(trim(title)) > 0),
            description TEXT NOT NULL CHECK (length(trim(description)) > 0),
            body_md TEXT NOT NULL,
            rendered_by TEXT NOT NULL CHECK (length(trim(rendered_by)) > 0),
            module_hash TEXT NOT NULL CHECK (length(trim(module_hash)) > 0),
            written_at TEXT NOT NULL
        );
        CREATE INDEX reference_page_module ON reference_page (module);"],
);

/// The folder every Reference page is under.
pub const REFERENCE_DIR: &str = "reference/";

/// The folder of one module's Reference.
pub fn reference_dir(module: &str) -> String {
    format!("{REFERENCE_DIR}{module}/")
}

/// One page of a module's Reference, as the app renders it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferencePage {
    /// Under `reference/<module>/`, ending in `.md`.
    pub path: String,
    pub title: String,
    pub description: String,
    pub body_md: String,
}

/// What rendering a module's Reference did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rendered {
    /// Its pages were rendered from the same hash already, and were left as they were.
    Unchanged,
    /// Its pages were written: the module is new here, or its hash changed and they were replaced whole.
    Written(usize),
}

/// The Reference in the person's file.
pub struct Reference<'s> {
    store: &'s PersonStore,
}

impl<'s> Reference<'s> {
    /// The Reference over the person's file. Runs its migrations.
    pub fn new(store: &'s PersonStore) -> Result<Self> {
        store.migrate(REFERENCE_MIGRATIONS)?;
        Ok(Self { store })
    }

    /// The hash a module's pages were rendered from, or `None` when it has none.
    pub fn hash_of(&self, module: &str) -> Result<Option<String>> {
        let rows = self.store.db().rows(
            "SELECT module_hash FROM reference_page WHERE module = ? LIMIT 1",
            &[module.into()],
        )?;
        Ok(match rows.first() {
            Some(r) => Some(r.text(0)?.to_string()),
            None => None,
        })
    }

    /// The modules that have a Reference, by name.
    pub fn modules(&self) -> Result<Vec<String>> {
        self.store
            .db()
            .rows(
                "SELECT DISTINCT module FROM reference_page ORDER BY module",
                &[],
            )?
            .iter()
            .map(|r| Ok(r.text(0)?.to_string()))
            .collect()
    }

    /// Renders one module's Reference from `pages`, rendered from `hash` by `rendered_by` (the module and
    /// its version, in words) at `written_at`. The same hash leaves its pages as they were; any other
    /// replaces them whole in one transaction, so a page the module no longer gives is gone. Every page
    /// must be under the module's own folder: one outside it, or a bad path, refuses the whole render
    /// and leaves the old pages standing.
    pub fn render(
        &self,
        module: &str,
        hash: &str,
        rendered_by: &str,
        written_at: &str,
        pages: &[ReferencePage],
    ) -> Result<Rendered> {
        if module.trim().is_empty() || module.contains('/') {
            return Err(CodexError::BadPath(reference_dir(module)));
        }
        if self.hash_of(module)?.as_deref() == Some(hash) {
            return Ok(Rendered::Unchanged);
        }
        let dir = reference_dir(module);
        for p in pages {
            check_path(&p.path)?;
            if !p.path.starts_with(&dir) || !Writer::Reference.owns(&p.path) {
                return Err(CodexError::NotYours {
                    writer: Writer::Reference.words(),
                    path: p.path.clone(),
                });
            }
            for (name, value) in [
                ("title", &p.title),
                ("description", &p.description),
                ("module hash", &hash.to_string()),
                ("renderer", &rendered_by.to_string()),
                ("written-at time", &written_at.to_string()),
            ] {
                if value.trim().is_empty() {
                    return Err(CodexError::EmptyField(name));
                }
            }
        }
        self.store.db().tx(|tx| -> Result<()> {
            tx.exec(
                "DELETE FROM reference_page WHERE module = ?",
                &[module.into()],
            )?;
            for p in pages {
                tx.exec(
                    "INSERT INTO reference_page
                         (path, module, title, description, body_md, rendered_by, module_hash, written_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                    &[
                        p.path.as_str().into(),
                        module.into(),
                        p.title.as_str().into(),
                        p.description.as_str().into(),
                        p.body_md.as_str().into(),
                        rendered_by.into(),
                        hash.into(),
                        written_at.into(),
                    ],
                )?;
            }
            Ok(())
        })?;
        Ok(Rendered::Written(pages.len()))
    }

    /// Removes a module's Reference, as when the app no longer carries it, and says how many pages went.
    pub fn remove(&self, module: &str) -> Result<usize> {
        Ok(self.store.db().exec(
            "DELETE FROM reference_page WHERE module = ?",
            &[module.into()],
        )?)
    }

    /// One Reference page, or `None` when there is none at that path. A Reference page is never stale:
    /// it is replaced whole when its module changes.
    pub fn page(&self, path: &str) -> Result<Option<Page>> {
        let rows = self.store.db().rows(
            "SELECT path, title, description, body_md, rendered_by, module_hash, written_at
             FROM reference_page WHERE path = ?",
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
            basis: crate::Basis::None,
            written_at: iso_8601(r.text(6)?),
            stale: None,
            annotations: Vec::new(),
        }))
    }

    /// Every Reference page, by path.
    pub fn list(&self) -> Result<Vec<PageSummary>> {
        self.store
            .db()
            .rows(
                "SELECT path, title, description, rendered_by, module_hash, written_at
                 FROM reference_page ORDER BY path",
                &[],
            )?
            .iter()
            .map(summary_from)
            .collect()
    }
}

fn summary_from(r: &Row) -> Result<PageSummary> {
    Ok(PageSummary {
        path: r.text(0)?.to_string(),
        title: r.text(1)?.to_string(),
        description: r.text(2)?.to_string(),
        written_by_run: r.text(3)?.to_string(),
        as_of: r.text(4)?.to_string(),
        written_at: iso_8601(r.text(5)?),
        stale: None,
    })
}

impl<'s> Codex<'s> {
    /// The same Codex, with Reference paths resolving to the person's file (S055): [`Codex::page`] of a
    /// `reference/` path reads it there, and [`Codex::list`] lists its pages after the project's. A
    /// Codex without it finds no Reference page; a project's file never holds one.
    pub fn up_to(mut self, person: &'s PersonStore) -> Result<Self> {
        self.reference = Some(Reference::new(person)?);
        Ok(self)
    }
}
