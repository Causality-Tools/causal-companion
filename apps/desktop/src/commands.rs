//! What the window's commands do, Tauri-free: each runs on the core's thread and maps the crates' types
//! to the `cc-ipc` views, in Rust, so the window only draws. Every failure is a catalogue entry.

use crate::core::Core;
use crate::jobs;
use cc_app::{App, AppError};
use cc_catalogue::{Catalogued, Entry};
use cc_ipc::{Failure, JobFrame, ProjectSummary};
use cc_store::ProjectEntry;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Why a command could not answer. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    NoSuchProject(String),
    NoSuchPage(String),
    NoSuchDocument(String),
}

impl Catalogued for CommandError {
    fn entry(&self) -> Entry {
        match self {
            CommandError::NoSuchProject(_) => Entry::new(
                "desktop/no-such-project",
                "That project is not in your list any more.",
                "Choose another project, or make a new one.",
            ),
            CommandError::NoSuchPage(path) => Entry::new(
                "desktop/no-such-page",
                format!("The Codex has no page {path}."),
                "Choose a page from the Codex's list.",
            ),
            CommandError::NoSuchDocument(_) => Entry::new(
                "desktop/no-such-document",
                "That document is not in this project any more.",
                "Map the project's folder again, then open it from a new citation.",
            ),
        }
    }
}

fn fail(e: impl Catalogued) -> Failure {
    e.entry().into()
}

fn entry_of(app: &App, id: &str) -> Result<ProjectEntry, Failure> {
    app.projects()
        .map_err(fail)?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| fail(CommandError::NoSuchProject(id.to_string())))
}

fn summary(app: &App, p: ProjectEntry) -> Result<ProjectSummary, Failure> {
    let store = app.open_project(&p.id).map_err(fail)?;
    let folder = cc_app::folder(&store).map_err(fail)?;
    let documents = cc_ingest::documents(&store).map_err(fail)?.len();
    Ok(ProjectSummary {
        id: p.id,
        name: p.name,
        folder: folder.map(|f| f.display().to_string()),
        documents: u32::try_from(documents).unwrap_or(u32::MAX),
        mapped: documents > 0,
    })
}

/// Every project, in the order made, with its folder and how many documents it holds.
pub async fn list_projects(core: &Core) -> Result<Vec<ProjectSummary>, Failure> {
    core.call(|app, _| {
        app.projects()
            .map_err(fail)?
            .into_iter()
            .map(|p| summary(app, p))
            .collect()
    })
    .await
}

/// Makes a project over a folder; refuses an empty or repeated name, or a folder that is not there.
pub async fn new_project(
    core: &Core,
    name: String,
    folder: String,
) -> Result<ProjectSummary, Failure> {
    core.call(move |app, _| {
        let made = app
            .new_project(&name, &PathBuf::from(folder))
            .map_err(fail)?;
        summary(
            app,
            ProjectEntry {
                id: made.id,
                name: made.name,
            },
        )
    })
    .await
}

/// Maps a project's folder as job `job`, streaming a frame after each file over `send`; the last frame
/// is `finished` with a note for each file read in part, not read, or gone, or `failed` with the entry.
///
/// Cancelling is recorded but cannot stop a mapping part way yet: `cc_app::App::map` takes no way to stop.
pub async fn map_project(
    core: &Core,
    job: u32,
    project: String,
    cancel: Arc<AtomicBool>,
    send: impl Fn(JobFrame) -> bool + Send + 'static,
) -> Result<JobFrame, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let words = format!("mapping {}", entry.name);
        let mut started = false;
        let mut window_here = true;
        let mapped = app.map(&entry, |p| {
            let total = u32::try_from(p.total).unwrap_or(u32::MAX);
            if !started {
                started = true;
                window_here &= send(JobFrame::Started {
                    job,
                    words: words.clone(),
                    total,
                });
            }
            let done = u32::try_from(p.done).unwrap_or(u32::MAX);
            window_here &= send(JobFrame::Progress { done, total });
        });
        let last = match mapped {
            Ok(m) => {
                let r = &m.report;
                let mut notes: Vec<String> = r
                    .read_in_part
                    .iter()
                    .chain(&r.unreadable)
                    .map(|n| format!("{}: {}", n.path, n.why))
                    .collect();
                notes.extend(r.missing.iter().map(|p| format!("{p}: the file is gone; what was read from it is kept.")));
                let stopped_late = if cancel.load(Ordering::Relaxed) {
                    " It finished before it could be stopped."
                } else {
                    ""
                };
                JobFrame::Finished {
                    words: format!(
                        "Mapped {}: {} files seen, {} read, {} unchanged, {} passages indexed.{stopped_late}",
                        entry.name, r.files_seen, r.parsed, r.unchanged, r.chunks
                    ),
                    notes,
                }
            }
            Err(e) => JobFrame::Failed {
                failure: fail(e),
            },
        };
        if !window_here {
            return Ok(JobFrame::Failed {
                failure: fail(jobs::JobError::WindowGone),
            });
        }
        send(last.clone());
        Ok(last)
    })
    .await
}

/// The app's own failure to open, as the window shows it.
pub fn open_failure(e: AppError) -> Failure {
    fail(e)
}

#[cfg(test)]
mod tests;
