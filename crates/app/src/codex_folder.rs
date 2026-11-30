//! Parked by ADR 0121 (S336): the Wiki is now a folder of files in each project's Working Folder
//! ([`crate::wiki_folder`]), so the first launch asks nothing, Settings shows no folder and no work
//! mirrors afterwards. What follows is kept as built, switched off, not deleted.
//!
//! The workspace folder (S058): where the Wiki is mirrored as plain files, a setting of the person's
//! with three states: not asked yet, declined ("Not now"), or a folder. The first launch asks; nothing
//! makes the folder without that yes, and a chosen folder is proven by writing a probe file and taking
//! it out, a folder that cannot be written refused. Each map, and each run that writes pages, mirrors
//! its project's pages there afterwards ([`cc_codex::Codex::mirror_to`]); a mirror never fails the work:
//! a failure is said once in a session, naming the folder, until it is fixed or dismissed, and a page
//! edited by hand in the folder is named, never read back.
//!
//! Every project is mirrored, Private ones among them: the folder is on the person's own desktop, the
//! boundary every project already sits inside (ADR 0078) `assumption`.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Codex.md (the workspace folder).

use crate::{App, AppError, Result};
use cc_catalogue::{Catalogued, Entry};
use cc_store::{PersonStore, ProjectEntry, ProjectStore};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The person's setting the choice is kept under: [`DECLINED`], or the folder's path.
const SETTING: &str = "codex.folder";
/// What the setting holds when the person said "Not now".
const DECLINED: &str = "declined";
/// The person's setting that has work which wrote pages mirror them afterwards into the folder chosen
/// at first launch, when it holds "on". Nothing in the app sets it since the Wiki became a folder of
/// files in each project's Working Folder (ADR 0121): the mirror is parked behind it, not deleted.
pub const MIRRORS: &str = "codex.folder.mirrors";
/// The file written into a chosen folder, and taken out, to prove it can be written.
pub const PROBE: &str = ".causal-companion-probe";

/// Where the person said the Wiki is mirrored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChoice {
    /// Not asked yet: the first launch asks.
    NotAsked,
    /// "Not now": nothing is mirrored until a folder is chosen in Settings.
    Declined,
    /// This folder.
    At(PathBuf),
}

/// The workspace folder as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexFolder {
    pub choice: FolderChoice,
    /// The state in the person's words.
    pub words: String,
    /// A mirror that failed, naming the folder: said once in a session, until fixed or dismissed.
    pub notice: Option<String>,
    /// Files edited by hand in the folder, by their path inside it: left as made, never read back.
    pub edited: Vec<String>,
}

/// What the mirrors of this session said, shared by the app's twins and the window's reader.
#[derive(Debug, Clone, Default)]
pub struct MirrorNotes(Arc<Mutex<Notes>>);

#[derive(Debug, Default)]
struct Notes {
    failure: Option<String>,
    /// Folders whose failure has been said this session: said once, never again.
    said: BTreeSet<PathBuf>,
    /// By project id, its files edited by hand at its last mirror.
    edited: BTreeMap<String, Vec<String>>,
}

impl MirrorNotes {
    fn with<T>(&self, f: impl FnOnce(&mut Notes) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(|p| p.into_inner()))
    }

    fn failed(&self, root: &Path, words: String) {
        self.with(|n| {
            if n.said.insert(root.to_path_buf()) {
                n.failure = Some(words);
            }
        });
    }

    fn mirrored(&self, project: &str, edited: Vec<String>) {
        self.with(|n| {
            n.failure = None;
            if edited.is_empty() {
                n.edited.remove(project);
            } else {
                n.edited.insert(project.to_string(), edited);
            }
        });
    }

    fn forget(&self) {
        self.with(|n| {
            n.failure = None;
            n.edited.clear();
        });
    }

    /// The failure notice dismissed: not said again this session.
    pub fn dismiss(&self) {
        self.with(|n| n.failure = None);
    }
}

/// The person's choice, as kept.
pub fn choice(person: &PersonStore) -> Result<FolderChoice> {
    Ok(match person.setting(SETTING)? {
        None => FolderChoice::NotAsked,
        Some(v) if v == DECLINED => FolderChoice::Declined,
        Some(v) => FolderChoice::At(PathBuf::from(v)),
    })
}

/// The workspace folder as it stands, with what this session's mirrors said.
pub fn folder(person: &PersonStore, notes: &MirrorNotes) -> Result<CodexFolder> {
    let choice = choice(person)?;
    let words = match &choice {
        FolderChoice::NotAsked => "No folder is chosen for the Wiki yet.".to_string(),
        FolderChoice::Declined => {
            "The Wiki is not mirrored into a folder. Choose one to have its pages as plain files."
                .to_string()
        }
        FolderChoice::At(p) => format!(
            "The Wiki is mirrored into {}, one way: its pages are written there after each map and run, and nothing there is read back.",
            p.display()
        ),
    };
    let (notice, edited) = notes.with(|n| {
        (
            n.failure.clone(),
            n.edited.values().flatten().cloned().collect(),
        )
    });
    Ok(CodexFolder {
        choice,
        words,
        notice,
        edited,
    })
}

fn unwritable(folder: &Path, why: &std::io::Error) -> AppError {
    AppError::Work(Entry::new(
        "app/codex-folder-unwritable",
        format!(
            "The Wiki was not mirrored into {}: a file could not be written there ({why}).",
            folder.display()
        ),
        "Choose a folder you can write to.",
    ))
}

/// Proves `folder` can be written, making it if it is not there: the person's yes makes it. A file
/// is written into it and taken out.
fn probe(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder).map_err(|e| unwritable(folder, &e))?;
    let file = folder.join(PROBE);
    std::fs::write(&file, b"The Causal Companion checks it can write here.\n")
        .map_err(|e| unwritable(folder, &e))?;
    std::fs::remove_file(&file).map_err(|e| unwritable(folder, &e))
}

/// Keeps the person's answer: `None` is "Not now", a folder is proven by its probe and refused when it
/// cannot be written, the choice then left as it was. A folder chosen has every project mirrored into
/// it at once. `holder` names this process in each project's lock.
pub fn choose(
    person: &PersonStore,
    holder: &str,
    notes: &MirrorNotes,
    chosen: Option<&Path>,
) -> Result<CodexFolder> {
    match chosen {
        None => {
            person.set_setting(SETTING, DECLINED)?;
            notes.forget();
        }
        Some(path) => {
            let path = std::path::absolute(path).map_err(|e| unwritable(path, &e))?;
            probe(&path)?;
            person.set_setting(SETTING, &path.display().to_string())?;
            notes.forget();
            for project in person.projects()? {
                match person.open_project(&project.id, holder) {
                    Ok(store) => mirror(person, notes, &project, &store),
                    Err(e) => notes.failed(
                        &path,
                        format!(
                            "{} was not mirrored into {}: {}",
                            project.name,
                            path.display(),
                            e.entry().message
                        ),
                    ),
                }
            }
        }
    }
    folder(person, notes)
}

/// Mirrors one project's pages into the chosen folder, if one is chosen. Never fails: a failure is
/// kept to be said, once in this session, naming the folder.
pub fn mirror(
    person: &PersonStore,
    notes: &MirrorNotes,
    project: &ProjectEntry,
    store: &ProjectStore,
) {
    let Ok(FolderChoice::At(root)) = choice(person) else {
        return;
    };
    let dir = cc_codex::folder_name(&project.name, &project.id);
    match cc_codex::Codex::new(store).and_then(|c| c.mirror_to(&root, &dir)) {
        Ok(m) => notes.mirrored(
            &project.id,
            m.edited.iter().map(|p| format!("{dir}/{p}")).collect(),
        ),
        Err(e) => notes.failed(&root, e.entry().message),
    }
}

impl App {
    /// The workspace folder as it stands, with what this session's mirrors said.
    pub fn codex_folder(&self) -> Result<CodexFolder> {
        folder(self.person(), &self.mirror_notes)
    }

    /// The person's answer to where the Wiki is mirrored ([`choose`]).
    pub fn set_codex_folder(&self, chosen: Option<&Path>) -> Result<CodexFolder> {
        choose(self.person(), self.holder, &self.mirror_notes, chosen)
    }

    /// Dismisses the notice of a mirror that failed: it is not said again this session.
    pub fn dismiss_codex_folder_notice(&self) -> Result<CodexFolder> {
        self.mirror_notes.dismiss();
        self.codex_folder()
    }

    /// What this session's mirrors said, for the window's reader to share.
    pub fn mirror_notes(&self) -> MirrorNotes {
        self.mirror_notes.clone()
    }

    /// After work that wrote a project's pages. Parked (ADR 0121, S336): the Wiki is now a folder in
    /// the project's Working Folder, each page's file written as the page is, so nothing is mirrored
    /// afterwards. The one-way mirror ([`mirror`]) is kept, switched off here, not deleted.
    pub(crate) fn mirror_after(&self, project: &ProjectEntry, store: &ProjectStore) {
        if self.person().setting(MIRRORS).ok().flatten().as_deref() == Some("on") {
            mirror(self.person(), &self.mirror_notes, project, store);
        }
    }
}
