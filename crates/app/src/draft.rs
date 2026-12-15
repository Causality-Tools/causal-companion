//! A new project as the three-step sheet builds it (S165): its name and sources, its Working Document,
//! and Shared or Private. The window holds the draft as the person fills it; the core checks each step,
//! saying what is missing and what is wrong in plain words, and makes the project only when every step
//! passes, in one go. A part that fails while it is made undoes the whole: nothing is left half made.
//!
//! Specified on the Causal Companion wiki: Window-and-Screens.md (New project).

use crate::folders::{self, folder_name};
use crate::working::{self, Backup};
use crate::{App, AppError, Result, Sharing};
use cc_catalogue::Catalogued;
use std::path::{Path, PathBuf};

/// One folder in the draft: the person may keep a folder another project reads, rather than drawing on
/// that project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftFolder {
    pub path: PathBuf,
    pub keep: bool,
}

/// The draft's Working Document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftDocument {
    /// Not chosen yet.
    Undecided,
    /// An existing Word file, with the backup warning's answer.
    Choose { path: PathBuf, backup: Backup },
    /// A new one, blank or a copy of a Word file.
    Create { name: String, from: Option<PathBuf> },
    /// None: the project only holds knowledge.
    Skip,
}

/// A new project as the sheet holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    pub folders: Vec<DraftFolder>,
    /// Which folder is the Working Folder, by its place in `folders`; the first by default.
    pub working: usize,
    pub draw_on: Vec<String>,
    pub document: DraftDocument,
    pub private: bool,
}

/// What the core found of one folder in the draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderCheck {
    pub path: PathBuf,
    pub name: String,
    /// Why it can't be added, in the core's words.
    pub problem: Option<String>,
    /// The project that already reads it, offered as "Use the project" or "Keep the folder".
    pub project: Option<(String, String)>,
}

/// One step: whether it is complete, and if not, what is missing or wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepCheck {
    pub complete: bool,
    pub missing: Option<String>,
}

/// What the core found of the whole draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftCheck {
    pub steps: [StepCheck; 3],
    pub folders: Vec<FolderCheck>,
    /// A project to draw on that cannot be, by id, with why.
    pub draw_on_problems: Vec<(String, String)>,
    /// What being Shared or Private means for this project, in the core's words.
    pub sharing_words: String,
    /// What drawing on a Private project changes, for a draft that is not Private.
    pub private_warnings: Vec<String>,
}

fn step(missing: Option<String>) -> StepCheck {
    StepCheck {
        complete: missing.is_none(),
        missing,
    }
}

/// A draft's project as made, or the step a failure belongs to and the failure.
pub type Made = std::result::Result<crate::NewProject, (usize, AppError)>;

impl App {
    /// Checks a draft, step by step, without making anything.
    pub fn check_draft(&self, d: &Draft) -> Result<DraftCheck> {
        let all = self.projects()?;
        let name = d.name.trim();
        let name_problem = if name.is_empty() {
            Some("Give the project a name.".to_string())
        } else if all
            .iter()
            .any(|p| p.name.to_lowercase() == name.to_lowercase())
        {
            Some(AppError::ProjectExists(name.to_string()).entry().message)
        } else {
            None
        };
        let mut checks = Vec::new();
        for (i, f) in d.folders.iter().enumerate() {
            let mut problem = None;
            let mut project = None;
            if !f.path.exists() {
                problem = Some(AppError::NoSuchFolder(f.path.clone()).entry().message);
            } else if !f.path.is_dir() {
                problem = Some(AppError::NotAFolder(f.path.clone()).entry().message);
            } else if let Some(other) = d.folders[..i]
                .iter()
                .find(|o| o.path.starts_with(&f.path) || f.path.starts_with(&o.path))
            {
                problem = Some(
                    AppError::FolderOverlaps {
                        folder: f.path.clone(),
                        other: other.path.clone(),
                    }
                    .entry()
                    .message,
                );
            } else if !f.keep
                && let Err(AppError::FolderIsProject { project: p, .. }) =
                    folders::precheck(&self.person, &f.path)
            {
                let id = all
                    .iter()
                    .find(|e| e.name == p)
                    .map(|e| e.id.clone())
                    .unwrap_or_default();
                project = Some((id, p));
            }
            checks.push(FolderCheck {
                name: folder_name(&f.path),
                path: f.path.clone(),
                problem,
                project,
            });
        }
        let draw_on_problems: Vec<(String, String)> = d
            .draw_on
            .iter()
            .filter(|id| !all.iter().any(|p| &p.id == *id))
            .map(|id| {
                (
                    id.clone(),
                    "That project has been deleted since; remove it from the list.".to_string(),
                )
            })
            .collect();
        // The folder first: it names the project (S425).
        let step1 = d
            .folders
            .is_empty()
            .then(|| "Add a folder: the first is the Working Folder.".to_string())
            .or(name_problem)
            .or_else(|| checks.iter().find_map(|c| c.problem.clone()))
            .or_else(|| {
                checks
                    .iter()
                    .find_map(|c| c.project.as_ref().map(|(_, p)| format!("{} is already the project {p}'s folder: use the project or keep the folder.", c.name)))
            })
            .or_else(|| draw_on_problems.first().map(|(_, why)| why.clone()));
        let working = d.folders.get(d.working).map(|f| f.path.clone());
        let step2 = match &d.document {
            DraftDocument::Undecided => {
                Some("Choose a Word file, create a new one, or skip.".to_string())
            }
            DraftDocument::Skip => None,
            DraftDocument::Choose { path, .. } => match &working {
                Some(w) if !path.starts_with(w) => Some(
                    AppError::OutsideWorkingFolder {
                        file: path.clone(),
                        folder: w.clone(),
                    }
                    .entry()
                    .message,
                ),
                _ => working::problem_words(path),
            },
            DraftDocument::Create { name, from } => {
                let bad = name.trim().is_empty()
                    || name.contains(['/', ':'])
                    || name.trim().starts_with('.');
                if bad {
                    Some("Give the new document a name without / or :.".to_string())
                } else if let Some(w) = &working
                    && w.join(working::docx_file_name(name)).exists()
                {
                    Some(
                        AppError::NameTaken(w.join(working::docx_file_name(name)))
                            .entry()
                            .message,
                    )
                } else {
                    from.as_deref().and_then(working::problem_words)
                }
            }
        };
        let sharing = Sharing::of(d.private);
        let shown = if name.is_empty() { "The project" } else { name };
        let private_warnings = if d.private {
            Vec::new()
        } else {
            all.iter()
                .filter(|p| p.private && d.draw_on.contains(&p.id))
                .map(|p| {
                    format!(
                        "{} is Private. Answers in {shown} that use it become Private too: only this computer and hosts you trust with Private will read them.",
                        p.name
                    )
                })
                .collect()
        };
        Ok(DraftCheck {
            steps: [step(step1), step(step2), step(None)],
            folders: checks,
            draw_on_problems,
            sharing_words: sharing.change_words(shown),
            private_warnings,
        })
    }

    /// Makes the draft's project, only once every step passes; a part that fails undoes the whole, and the
    /// failure is handed back with its step (0, 1 or 2), so the sheet says it there.
    pub fn make_draft(&self, d: &Draft) -> Result<Made> {
        let check = self.check_draft(d)?;
        if let Some((i, s)) = check.steps.iter().enumerate().find(|(_, s)| !s.complete) {
            return Ok(Err((
                i,
                AppError::DraftIncomplete(s.missing.clone().unwrap_or_default()),
            )));
        }
        let first = &d.folders[0];
        let made = if first.keep {
            self.new_project_keeping(&d.name, &first.path, Sharing::of(d.private))
        } else {
            self.new_project_as(&d.name, &first.path, Sharing::of(d.private))
        };
        let made = match made {
            Ok(m) => m,
            Err(e) => return Ok(Err((0, e))),
        };
        let undo = |step: usize, e: AppError| -> Result<Made> {
            self.delete_project(&made.id)?;
            Ok(Err((step, e)))
        };
        for f in &d.folders[1..] {
            let added = if f.keep {
                self.keep_folder(&made.id, &f.path)
            } else {
                self.add_folder(&made.id, &f.path)
            };
            if let Err(e) = added {
                return undo(0, e);
            }
        }
        if d.working != 0
            && let Err(e) = self.set_working_folder(&made.id, &d.folders[d.working].path)
        {
            return undo(0, e);
        }
        for other in &d.draw_on {
            if let Err(e) = self.draw_on(&made.id, other) {
                return undo(0, e);
            }
        }
        let doc = match &d.document {
            DraftDocument::Choose { path, backup } => {
                self.choose_working_document(&made.id, path, *backup)
            }
            DraftDocument::Create { name, from } => {
                self.create_working_document(&made.id, name, from.as_deref())
            }
            DraftDocument::Skip | DraftDocument::Undecided => Ok(working::Chosen {
                document: working::WorkingDocument {
                    path: PathBuf::new(),
                    problem: None,
                },
                backup: None,
            }),
        };
        if let Err(e) = doc {
            return undo(1, e);
        }
        Ok(Ok(made))
    }

    /// [`App::new_project_as`], keeping a folder another project reads as this one's too.
    pub fn new_project_keeping(
        &self,
        name: &str,
        folder: &Path,
        sharing: Sharing,
    ) -> Result<crate::NewProject> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::EmptyName);
        }
        if self
            .projects()?
            .iter()
            .any(|p| p.name.to_lowercase() == name.to_lowercase())
        {
            return Err(AppError::ProjectExists(name.to_string()));
        }
        let entry = self.person.create_project_as(name, sharing.is_private())?;
        let store = self.open_project(&entry.id)?;
        let folder = match folders::add_in(&self.person, &entry.id, &store, folder, true) {
            Ok(f) => f.path,
            Err(e) => {
                drop(store);
                self.person.delete_project(&entry.id)?;
                return Err(e);
            }
        };
        crate::wiki_folder::read(&store);
        Ok(crate::NewProject {
            id: entry.id,
            name: entry.name,
            folder,
            sharing,
        })
    }
}

#[cfg(test)]
mod tests;
