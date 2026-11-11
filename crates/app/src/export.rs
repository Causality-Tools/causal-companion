//! Exporting a project (S108): its file encrypted again under a passphrase the person chooses, in a
//! new folder where they say, with a manifest of its hash. It takes no key of the app's with it, and
//! writes nowhere a project reads: the person's own folders are left as they are.
//!
//! Specified on the Causal Companion wiki: Product/Security/Data-at-Rest.md (Export and erasure).

use crate::{App, AppError, Result, folders};
use cc_store::{PersonStore, ProjectEntry};
use std::path::{Path, PathBuf};

/// What an export wrote, for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectExport {
    /// The project's name.
    pub project: String,
    /// The folder made for the export.
    pub folder: PathBuf,
    /// The project's file in it, encrypted under the passphrase.
    pub file: PathBuf,
    /// The manifest beside it.
    pub manifest: PathBuf,
    /// The file's SHA-256, as the manifest gives it.
    pub sha256: String,
    /// The file's size in bytes.
    pub bytes: u64,
}

impl ProjectExport {
    /// What was written and what it rests on, in a sentence or two.
    pub fn words(&self) -> String {
        format!(
            "{} was exported to {}. It opens only with the passphrase you chose, which is kept nowhere: keep it with the export.",
            self.project,
            self.folder.display()
        )
    }
}

/// Whether an export may be made under a passphrase typed twice: the two are the same, and long
/// enough. Asked before the person is asked where to save.
pub fn check_passphrase(passphrase: &str, again: &str) -> Result<()> {
    cc_store::check_export_passphrase(passphrase)?;
    if passphrase != again {
        return Err(AppError::PassphrasesDiffer);
    }
    Ok(())
}

/// The folder an export is made in, by the project's name and the day: "Demo export 2026-11-10".
/// A name's characters a folder can't carry become hyphens.
fn folder_name(project: &str, day: &str) -> String {
    let name: String = project
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    format!("{} export {day}", name.trim_start_matches('.'))
}

/// The project's folder that holds `place`, if one does: its name and the folder.
fn read_by(person: &PersonStore, place: &Path) -> Result<Option<(String, PathBuf)>> {
    for p in person.projects()? {
        let Ok(store) = person.open_project_to_read(&p.id) else {
            continue;
        };
        if let Some(f) = folders::read_folders(&store)?
            .into_iter()
            .find(|f| place.starts_with(&f.path))
        {
            return Ok(Some((p.name, f.path)));
        }
    }
    Ok(None)
}

impl App {
    /// Exports a project into a new folder inside `into`, named by the project and the day, under
    /// `passphrase`. `into` must be a folder no project reads, so no folder of the person's work is
    /// written to; nothing already there is replaced, a name taken having a number added.
    pub fn export_project(&self, id: &str, into: &Path, passphrase: &str) -> Result<ProjectExport> {
        let entry: ProjectEntry = self
            .projects()?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| cc_store::StoreError::NoSuchProject(id.to_string()))?;
        cc_store::check_export_passphrase(passphrase)?;
        let into = folders::checked(into)?;
        if let Some((project, folder)) = read_by(&self.person, &into)? {
            return Err(AppError::ExportInsideFolder {
                to: into,
                folder,
                project,
            });
        }
        let day = self
            .person
            .db()
            .rows("SELECT strftime('%Y-%m-%d', 'now', 'localtime')", &[])?
            .first()
            .map(|r| r.text(0).map(str::to_string))
            .transpose()?
            .unwrap_or_default();
        let name = folder_name(&entry.name, &day);
        let mut to = into.join(&name);
        let mut n = 2;
        while to.exists() && n < 1000 {
            to = into.join(format!("{name} {n}"));
            n += 1;
        }
        let out = self.person.export_project(id, &to, passphrase)?;
        Ok(ProjectExport {
            project: entry.name,
            folder: out.folder,
            file: out.file,
            manifest: out.manifest,
            sha256: out.sha256,
            bytes: out.bytes,
        })
    }
}
