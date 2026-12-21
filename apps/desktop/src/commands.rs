//! What the window's commands do, Tauri-free: each runs on the core's thread and maps the crates' types
//! to the `cc-ipc` views, in Rust, so the window only draws. Every failure is a catalogue entry.

use crate::core::{Core, Reader};
use crate::jobs;
use cc_app::{App, AppError, ExtractStep, Extraction, HostReport, ModelKind};
use cc_catalogue::{Catalogued, Entry};
use cc_codex::{Act, Block, Codex};
use cc_graph::{EvidenceOf, Graph, NodeId};
use cc_ipc::{
    AddOnModuleView, CitationView, CodexAct, CodexAnnotationView, CodexBlock, CodexEntryView,
    CodexFolderView, CodexPageView, CodexTree, DocumentText, EffortChoice, Failure, GraphEdgeView,
    GraphGrowth, GraphNodeView, GraphSlice, HostView, JobFrame, MapFrame, ModelView, ModuleView,
    PinChoice, ProjectSummary,
};
use cc_models::{Effort, Role};
use cc_store::{PersonStore, ProjectEntry, ProjectStore, StoreError};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The most nodes a graph slice holds when the window asks for more.
pub const MAX_SLICE: u32 = 500;

/// Why a command could not answer. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    NoSuchProject(String),
    NoSuchPage(String),
    NoSuchDocument(String),
    /// The editor opens Word files only.
    NotAWordFile(String),
    /// A deck's slides are shown for a PowerPoint file only.
    NotADeck(String),
    /// The file could not be read or written.
    FileUnreadable(String),
    FileUnwritten(String),
    /// A save whose edit falls inside another party's tracked change, which the editor would write as
    /// theirs (S084's finding).
    EditInTheirChange(String),
    /// Word did not open the file.
    NotOpenedInWord(String),
    /// The system's dialog could not be shown.
    DialogFailed,
    /// No app opened the file.
    NotOpened(String),
    /// A drop the window named was replaced by a later one, or already added.
    DropGone,
    /// A search engine the app does not know of.
    NoSuchSearchEngine(String),
    /// A document that is a page read from the web has no file to open (S080): its address.
    WebPageHasNoFile(String),
}

impl Catalogued for CommandError {
    fn entry(&self) -> Entry {
        match self {
            CommandError::NoSuchProject(_) => Entry::new(
                "desktop/no-such-project",
                "That project is not in your list any more.",
                "Choose another project, or make a new one.",
            ),
            CommandError::NotOpened(path) => Entry::new(
                "desktop/not-opened",
                format!("No app on this computer opened {path}."),
                "Open it from the Finder, or install an app that reads that kind of file.",
            ),
            CommandError::DialogFailed => Entry::new(
                "desktop/dialog-failed",
                "The system's dialog could not be shown, so nothing was chosen.",
                "Try again; if it happens again, restart the app.",
            ),
            CommandError::DropGone => Entry::new(
                "desktop/drop-gone",
                "Those folders were dropped before a later drop, so they were not added.",
                "Drag them in again.",
            ),
            CommandError::NoSuchSearchEngine(name) => Entry::new(
                "desktop/no-such-search-engine",
                format!("The app knows of no search engine called {name}."),
                "Choose one from the list in Settings.",
            ),
            CommandError::NoSuchPage(path) => Entry::new(
                "desktop/no-such-page",
                format!("The Wiki has no page {path}."),
                "Choose a page from the Wiki's list.",
            ),
            CommandError::NoSuchDocument(_) => Entry::new(
                "desktop/no-such-document",
                "That document is not in this project any more.",
                "Map the project's folder again, then open it from a new citation.",
            ),
            CommandError::WebPageHasNoFile(address) => Entry::new(
                "desktop/web-page-has-no-file",
                format!(
                    "{address} is a web page read during research: it is kept in the project, not as a file."
                ),
                "Read it here from its citation, or open its address in your browser.",
            ),
            CommandError::NotAWordFile(name) => Entry::new(
                "desktop/not-a-word-file",
                format!("{name} is not a Word file, so the editor cannot open it."),
                "Open it from its citation to read it, or open it in its own app.",
            ),
            CommandError::NotADeck(name) => Entry::new(
                "desktop/not-a-deck",
                format!("{name} is not a PowerPoint deck, so it has no slides to show."),
                "Open it from its citation to read it, or open it in its own app.",
            ),
            CommandError::FileUnreadable(why) => Entry::new(
                "desktop/file-unreadable",
                format!("The file could not be read ({why})."),
                "Check it is still in the project's folder, then try again.",
            ),
            CommandError::FileUnwritten(why) => Entry::new(
                "desktop/file-unwritten",
                format!("The new version could not be written ({why}); nothing was saved."),
                "Check the project's folder can be written to, then save again.",
            ),
            CommandError::NotOpenedInWord(file) => Entry::new(
                "desktop/not-opened-in-word",
                format!("{file} could not be opened in Word."),
                "Check Word is installed, or open the file from its folder.",
            ),
            CommandError::EditInTheirChange(author) => Entry::new(
                "desktop/edit-in-their-change",
                format!(
                    "Not saved: an edit falls inside {author}'s tracked change, and the editor would write it as theirs."
                ),
                "Undo that edit here, then accept or reject their change in the margin first, or make the edit in Word.",
            ),
        }
    }
}

pub(crate) fn fail(e: impl Catalogued) -> Failure {
    e.entry().into()
}

pub(crate) fn entry_of(app: &App, id: &str) -> Result<ProjectEntry, Failure> {
    app.projects()
        .map_err(fail)?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| fail(CommandError::NoSuchProject(id.to_string())))
}

/// Opens a project on the reader, sharing the lock of any job of this app that holds it.
fn open(reader: &Reader, id: &str) -> Result<ProjectStore, Failure> {
    reader
        .projects()?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| fail(CommandError::NoSuchProject(id.to_string())))?;
    reader.open_project(id).map_err(fail)
}

/// A project as the rail lists it: a project another process holds, or one that won't open, is still
/// listed, saying why.
fn summary(
    opened: std::result::Result<ProjectStore, StoreError>,
    p: ProjectEntry,
) -> Result<ProjectSummary, Failure> {
    let store = match opened {
        Ok(store) => store,
        Err(e) => {
            let why = match &e {
                StoreError::ProjectInUse { holder } => format!("Open in {holder}."),
                other => other.entry().message,
            };
            return Ok(ProjectSummary {
                id: p.id,
                name: p.name,
                folder: None,
                documents: 0,
                mapped: false,
                private: p.private,
                mapped_on: None,
                unavailable: Some(why),
                working_document: None,
                edited: None,
            });
        }
    };
    let folder = cc_app::folder(&store).map_err(fail)?;
    let documents = cc_ingest::documents(&store).map_err(fail)?.len();
    let working = cc_app::working::working_document(&store).map_err(fail)?;
    Ok(ProjectSummary {
        edited: working
            .as_ref()
            .and_then(|d| cc_app::working::edited_words(&store, &d.path)),
        working_document: working.map(|d| d.name()),
        id: p.id,
        name: p.name,
        folder: folder.map(|f| f.display().to_string()),
        documents: u32::try_from(documents).unwrap_or(u32::MAX),
        mapped: documents > 0,
        private: p.private,
        mapped_on: if documents > 0 {
            cc_app::mapped_on(&store)
        } else {
            None
        },
        unavailable: None,
    })
}

/// Every project, in the order made, with its folder and how many documents it holds.
pub async fn list_projects(core: &Core) -> Result<Vec<ProjectSummary>, Failure> {
    core.read(|reader| {
        reader
            .projects()?
            .into_iter()
            .map(|p| summary(reader.open_project(&p.id), p))
            .collect()
    })
    .await
}

/// Makes a Shared project over a folder ([`new_project_as`]).
pub async fn new_project(
    core: &Core,
    name: String,
    folder: String,
) -> Result<ProjectSummary, Failure> {
    new_project_as(core, name, folder, false).await
}

/// What marking a project Private, or Shared again, changes, in the person's words, said before it
/// is saved (S156).
pub async fn sharing_words(core: &Core, project: String, private: bool) -> Result<String, Failure> {
    core.read(move |reader| {
        let entry = reader
            .projects()?
            .into_iter()
            .find(|p| p.id == project)
            .ok_or_else(|| fail(CommandError::NoSuchProject(project.clone())))?;
        Ok(cc_app::Sharing::of(private).change_words(&entry.name))
    })
    .await
}

/// Whether a project is mapped Deep (S485): the person's choice for it, else the app's own way,
/// Fast. Read beside any long job, so the toggle beside the map's buttons never waits on a map.
pub async fn map_deep(core: &Core, project: String) -> Result<bool, Failure> {
    core.read(move |reader| {
        let chosen = cc_app::chosen_deep_in(reader.person(), &project).map_err(fail)?;
        Ok(chosen.unwrap_or(cc_app::DEEP_MAP))
    })
    .await
}

/// Keeps the person's choice of Fast or Deep for a project (S485), beside any long job: its next
/// map and question follow it, and nothing is read again for it. Returns the choice as kept.
pub async fn set_map_deep(core: &Core, project: String, deep: bool) -> Result<bool, Failure> {
    core.read(move |reader| {
        if !reader.projects()?.iter().any(|p| p.id == project) {
            return Err(fail(CommandError::NoSuchProject(project.clone())));
        }
        cc_app::choose_deep_in(reader.person(), &project, deep).map_err(fail)?;
        Ok(deep)
    })
    .await
}

/// Marks a project Private, or Shared again, beside any long job; returns it as the rail lists it.
/// A change that cannot be saved leaves the project as it was, and says why.
pub async fn set_sharing(
    core: &Core,
    project: String,
    private: bool,
) -> Result<ProjectSummary, Failure> {
    core.read(move |reader| {
        let mut entry = reader
            .projects()?
            .into_iter()
            .find(|p| p.id == project)
            .ok_or_else(|| fail(CommandError::NoSuchProject(project.clone())))?;
        // Its saved replies move with it: into its own file, or back to the shared cache (S153).
        let cache = reader_cache(reader)?;
        cc_app::apply_sharing(
            reader.person(),
            &cache,
            &entry.id,
            cc_app::Sharing::of(private),
        )
        .map_err(fail)?;
        entry.private = private;
        summary(reader.open_project(&entry.id), entry)
    })
    .await
}

fn source_views(reader: &Reader, project: &str) -> Result<Vec<cc_ipc::SourceView>, Failure> {
    Ok(
        cc_app::sources_of(reader.person(), crate::core::HOLDER, project)
            .map_err(fail)?
            .into_iter()
            .map(|s| cc_ipc::SourceView {
                words: s.words(),
                id: s.id,
                name: s.name,
                private: s.private,
                documents: u32::try_from(s.documents).unwrap_or(u32::MAX),
                gone: s.gone,
                organisation: s.organisation,
            })
            .collect(),
    )
}

/// The projects a project draws on, each with its level, documents and when it was mapped (S157).
pub async fn project_sources(
    core: &Core,
    project: String,
) -> Result<Vec<cc_ipc::SourceView>, Failure> {
    core.read(move |reader| source_views(reader, &project))
        .await
}

fn folder_views(reader: &Reader, project: &str) -> Result<Vec<cc_ipc::FolderView>, Failure> {
    let store = reader.open_project(project).map_err(fail)?;
    Ok(cc_app::folders::folders(&store)
        .map_err(fail)?
        .into_iter()
        .map(|f| cc_ipc::FolderView {
            words: f.words(),
            name: f.name(),
            path: f.path.display().to_string(),
            working: f.working,
            unreadable: f.problem.is_some(),
        })
        .collect())
}

/// A project's folders, in the order added, the Working Folder marked (S160).
pub async fn project_folders(
    core: &Core,
    project: String,
) -> Result<Vec<cc_ipc::FolderView>, Failure> {
    core.read(move |reader| folder_views(reader, &project))
        .await
}

/// Adds `path` to `project` on the reader, beside any long job.
fn add_path(reader: &Reader, project: &str, path: &std::path::Path) -> Result<(), Failure> {
    let store = reader.open_project(project).map_err(fail)?;
    cc_app::folders::add_in(reader.person(), project, &store, path, false).map_err(fail)?;
    Ok(())
}

/// "Add a folder…": the system's folder dialog, opened by the core; the folder chosen is added to the
/// project (S161). Cancel changes nothing. Returns its folders.
pub async fn add_folder(
    core: &Core,
    pickers: Arc<dyn crate::pickers::Pickers>,
    project: String,
) -> Result<Vec<cc_ipc::FolderView>, Failure> {
    let chosen = tokio::task::spawn_blocking(move || pickers.folder("Add a folder"))
        .await
        .map_err(|_| fail(CommandError::DialogFailed))?;
    core.read(move |reader| {
        if let Some(path) = chosen {
            add_path(reader, &project, &path)?;
        }
        folder_views(reader, &project)
    })
    .await
}

/// The folders dropped from the Finder as drop `id`, added to `project`; each one refused (a file, a
/// folder already read) is said, and the rest are added (S161).
pub async fn add_dropped(
    core: &Core,
    drops: &crate::pickers::Drops,
    project: String,
    id: u32,
) -> Result<cc_ipc::AddedFolders, Failure> {
    let paths = drops.take(id).ok_or_else(|| fail(CommandError::DropGone))?;
    core.read(move |reader| {
        let refused = paths
            .iter()
            .filter_map(|p| add_path(reader, &project, p).err())
            .collect();
        Ok(cc_ipc::AddedFolders {
            folders: folder_views(reader, &project)?,
            refused,
        })
    })
    .await
}

fn document_view(
    d: cc_app::WorkingDocument,
    backup: Option<PathBuf>,
) -> cc_ipc::WorkingDocumentView {
    cc_ipc::WorkingDocumentView {
        name: d.name(),
        path: d.path.display().to_string(),
        problem: d.problem,
        backup: backup.map(|b| crate::pickers::name_of(&b)),
    }
}

fn current_document(
    reader: &Reader,
    project: &str,
) -> Result<Option<cc_ipc::WorkingDocumentView>, Failure> {
    let store = reader.open_project(project).map_err(fail)?;
    Ok(cc_app::working::working_document(&store)
        .map_err(fail)?
        .map(|d| document_view(d, None)))
}

/// A project's Working Document, if it has one (S162).
pub async fn working_document(
    core: &Core,
    project: String,
) -> Result<Option<cc_ipc::WorkingDocumentView>, Failure> {
    core.read(move |reader| current_document(reader, &project))
        .await
}

/// The Working Folder, for a dialog to open at.
async fn working_folder_of(core: &Core, project: String) -> Result<PathBuf, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        cc_app::folder(&store)
            .map_err(fail)?
            .ok_or_else(|| fail(AppError::NoWorkingFolder))
    })
    .await
}

/// Runs a dialog off the async runtime's threads.
async fn dialog<T: Send + 'static>(
    pickers: Arc<dyn crate::pickers::Pickers>,
    f: impl FnOnce(&dyn crate::pickers::Pickers) -> T + Send + 'static,
) -> Result<T, Failure> {
    tokio::task::spawn_blocking(move || f(pickers.as_ref()))
        .await
        .map_err(|_| fail(CommandError::DialogFailed))
}

/// "Choose a Word file…": the system's file dialog at the Working Folder, Word files only. A file there
/// is made the Working Document after the backup warning, every time; one from elsewhere is offered as
/// a copy into the Working Folder, the original left as it is. Cancel anywhere changes nothing. Returns
/// the Working Document after (S162).
pub async fn choose_working_document(
    core: &Core,
    pickers: Arc<dyn crate::pickers::Pickers>,
    project: String,
) -> Result<Option<cc_ipc::WorkingDocumentView>, Failure> {
    use crate::pickers::BackupAnswer;
    let folder = working_folder_of(core, project.clone()).await?;
    let at = folder.clone();
    let Some(file) = dialog(pickers.clone(), move |p| {
        p.word_file("Choose the Word file you are writing", &at)
    })
    .await?
    else {
        return working_document(core, project).await;
    };
    let name = crate::pickers::name_of(&file);
    let inside = file
        .canonicalize()
        .map(|f| f.starts_with(&folder))
        .unwrap_or(false);
    if !inside {
        let words = format!(
            "{name} is outside the Working Folder, {}. Copy it in to write it there? The original is left as it is.",
            folder.display()
        );
        if !dialog(pickers, move |p| {
            p.ask("Copy it into the Working Folder?", &words, "Copy it in")
        })
        .await?
        {
            return working_document(core, project).await;
        }
        return core
            .read(move |reader| {
                let store = reader.open_project(&project).map_err(fail)?;
                let chosen = cc_app::working::copy_in(&store, &file).map_err(fail)?;
                Ok(Some(document_view(chosen.document, None)))
            })
            .await;
    }
    let warned = name.clone();
    let backup = match dialog(pickers, move |p| p.backup_warning(&warned)).await? {
        BackupAnswer::Make => cc_app::Backup::Make,
        BackupAnswer::Have => cc_app::Backup::Have,
        BackupAnswer::Cancel => return working_document(core, project).await,
    };
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        let chosen = cc_app::working::choose_in(&store, &file, backup).map_err(fail)?;
        Ok(Some(document_view(chosen.document, chosen.backup)))
    })
    .await
}

/// "Create a new one": a blank Word document under `name` in the Working Folder, or with `copy` a copy
/// of a Word file chosen in the system's dialog; Cancel there changes nothing (S162).
/// A draft written from the folder as a new Working Document (S222), opened at the centre.
pub async fn draft_working_document(
    core: &Core,
    project: String,
    run: String,
    doc_type: Option<String>,
) -> Result<cc_ipc::WorkingDocumentView, Failure> {
    // Beside any long job (S274): a draft opens at the centre while a map runs.
    core.ask_call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let made = app
            .draft_as_working_document(&entry.id, &run, doc_type.as_deref())
            .map_err(fail)?;
        Ok(document_view(made.document, None))
    })
    .await
}

pub async fn create_working_document(
    core: &Core,
    pickers: Arc<dyn crate::pickers::Pickers>,
    project: String,
    name: String,
    copy: bool,
) -> Result<Option<cc_ipc::WorkingDocumentView>, Failure> {
    let from = if copy {
        let at = working_folder_of(core, project.clone()).await?;
        match dialog(pickers, move |p| {
            p.word_file("Choose the Word file to copy", &at)
        })
        .await?
        {
            Some(f) => Some(f),
            None => return working_document(core, project).await,
        }
    } else {
        None
    };
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        let made = cc_app::working::create_in(&store, &name, from.as_deref()).map_err(fail)?;
        Ok(Some(document_view(made.document, None)))
    })
    .await
}

/// The Working Document opened for the editor: its bytes, their stamp and its claims (S163).
pub async fn open_working_document(
    core: &Core,
    project: String,
) -> Result<cc_ipc::OpenedDocumentView, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        let opened = cc_app::working::open_in(&store).map_err(fail)?;
        // The editor opens the file as it is: its map holds every claim saved into it (S166).
        cc_app::working::forget_pending_in(&store).map_err(fail)?;
        Ok(cc_ipc::OpenedDocumentView {
            name: opened.document.name(),
            claims: word_claims_in(Some(&store), &opened.bytes),
            problem: opened.document.problem,
            bytes: opened.bytes,
            stamp: opened.stamp,
        })
    })
    .await
}

/// Plans putting a delivered answer, by its run, into the Working Document at the cursor (S166): the text,
/// each claim's hidden bookmark numbered past the document's own (`taken`), the claims left out with why,
/// and the body style. The anchors are kept until the file is saved holding them.
pub async fn plan_answer_insert(
    core: &Core,
    project: String,
    run: String,
    taken: Vec<String>,
) -> Result<cc_ipc::AnswerInsertView, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        let planned = cc_app::working::plan_insert_in(&store, &run, &taken).map_err(fail)?;
        Ok(cc_ipc::AnswerInsertView {
            text: planned.text,
            anchors: planned
                .anchors
                .into_iter()
                .map(|(name, text)| cc_ipc::PlannedAnchorView { name, text })
                .collect(),
            left_out: planned.left_out,
            body_style: planned.body_style,
        })
    })
    .await
}

/// The stamp of the Working Document as it is on disk, to notice a change made outside the app.
pub async fn working_document_stamp(core: &Core, project: String) -> Result<String, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        cc_app::working::stamp_in(&store).map_err(fail)
    })
    .await
}

/// Saves the editor's bytes into the Working Document itself (S163): through a temporary file moved
/// into place, refused when the file changed outside since `stamp` until the person says whose edits to
/// `keep`; its claims read again.
pub async fn save_working_document(
    core: &Core,
    project: String,
    bytes: Vec<u8>,
    stamp: String,
    keep: Option<cc_ipc::KeepView>,
) -> Result<cc_ipc::SavedDocumentView, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        let keep = keep.map(|k| match k {
            cc_ipc::KeepView::Mine => cc_app::Keep::Mine,
            cc_ipc::KeepView::Theirs => cc_app::Keep::Theirs,
        });
        let saved = cc_app::working::save_in(&store, &bytes, &stamp, keep).map_err(fail)?;
        let now = match keep {
            Some(cc_app::Keep::Theirs) => cc_app::working::open_in(&store)
                .map(|o| o.bytes)
                .unwrap_or_default(),
            _ => saved.written.clone(),
        };
        Ok(cc_ipc::SavedDocumentView {
            stamp: saved.stamp,
            claims: word_claims_in(Some(&store), &now),
            kept: saved.kept.map(|k| crate::pickers::name_of(&k)),
        })
    })
    .await
}

/// Where the Working Document is, for opening it in Word.
pub async fn working_document_file(core: &Core, project: String) -> Result<PathBuf, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        cc_app::working::working_document(&store)
            .map_err(fail)?
            .map(|d| d.path)
            .ok_or_else(|| fail(AppError::NoWorkingDocument))
    })
    .await
}

/// "Save changes to <name>?", asked in the system's dialog before the window leaves a document with
/// unsaved edits (S163).
pub async fn ask_unsaved(
    pickers: Arc<dyn crate::pickers::Pickers>,
    name: String,
) -> Result<cc_ipc::UnsavedAnswer, Failure> {
    dialog(pickers, move |p| p.unsaved(&name)).await
}

/// The Working Folder's files for the project pane, and how many backups it holds (S164).
pub async fn working_files(
    core: &Core,
    project: String,
) -> Result<cc_ipc::WorkingFilesView, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        let (folder, files, backups) = cc_app::working::files_in(&store).map_err(fail)?;
        Ok(cc_ipc::WorkingFilesView {
            folder: crate::pickers::name_of(&folder),
            files: files
                .into_iter()
                .map(|f| cc_ipc::FileView {
                    name: f.path.rsplit('/').next().unwrap_or(&f.path).to_string(),
                    depth: u32::try_from(f.depth).unwrap_or(0),
                    folder: f.folder,
                    doc: f.doc,
                    working: f.working,
                    wiki: f.wiki,
                    inside: f.inside,
                    page: f.page,
                    unlisted: f.unlisted,
                    path: f.path,
                })
                .collect(),
            backups: u32::try_from(backups).unwrap_or(u32::MAX),
        })
    })
    .await
}

const THEME: &str = "window.theme";

/// Whether the person chose the dark theme (ADR 0020); light until chosen.
pub async fn theme(core: &Core) -> Result<bool, Failure> {
    core.read(|reader| Ok(reader.person().setting(THEME).map_err(fail)?.as_deref() == Some("dark")))
        .await
}

/// Keeps the theme the person chose, for every window.
pub async fn set_theme(core: &Core, dark: bool) -> Result<bool, Failure> {
    core.read(move |reader| {
        reader
            .person()
            .set_setting(THEME, if dark { "dark" } else { "light" })
            .map_err(fail)?;
        Ok(dark)
    })
    .await
}

const LAYOUT: &str = "window.layout";

/// The panes as the person last left them; both open, at their usual widths, until changed (S164).
pub async fn window_layout(core: &Core) -> Result<cc_ipc::LayoutView, Failure> {
    core.read(|reader| {
        let kept = reader.person().setting(LAYOUT).map_err(fail)?;
        Ok(kept
            .and_then(|k| serde_json::from_str(&k).ok())
            .unwrap_or(cc_ipc::LayoutView {
                project_open: true,
                companion_open: true,
                project_width: 268,
                companion_width: 372,
            }))
    })
    .await
}

/// Keeps the panes' state, each width held between 200 and 640 pixels.
pub async fn set_window_layout(
    core: &Core,
    layout: cc_ipc::LayoutView,
) -> Result<cc_ipc::LayoutView, Failure> {
    core.read(move |reader| {
        let held = cc_ipc::LayoutView {
            project_width: layout.project_width.clamp(200, 640),
            companion_width: layout.companion_width.clamp(200, 640),
            ..layout
        };
        let words = serde_json::to_string(&held)
            .map_err(|e| fail(CommandError::FileUnwritten(e.to_string())))?;
        reader.person().set_setting(LAYOUT, &words).map_err(fail)?;
        Ok(held)
    })
    .await
}

/// Renames a project; returns it as the window lists it (S167).
pub async fn rename_project(
    core: &Core,
    project: String,
    name: String,
) -> Result<ProjectSummary, Failure> {
    core.read(move |reader| {
        cc_app::folders::rename_in(reader.person(), &project, &name).map_err(fail)?;
        let entry = reader
            .projects()?
            .into_iter()
            .find(|p| p.id == project)
            .ok_or_else(|| fail(CommandError::NoSuchProject(project.clone())))?;
        summary(reader.open_project(&entry.id), entry)
    })
    .await
}

/// What deleting a project means, said in the native dialog before it is deleted: its folders and
/// files are not touched, and the projects drawing on it are named.
pub async fn delete_words(core: &Core, project: String) -> Result<(String, String), Failure> {
    core.read(move |reader| {
        let all = reader.projects()?;
        let p = all
            .iter()
            .find(|p| p.id == project)
            .ok_or_else(|| fail(CommandError::NoSuchProject(project.clone())))?;
        let by: Vec<String> = reader
            .person()
            .drawn_on_by(&project)
            .map_err(fail)?
            .into_iter()
            .filter_map(|id| all.iter().find(|q| q.id == id).map(|q| q.name.clone()))
            .collect();
        let mut words = "Its folders and files are not touched: what goes is its map, its Wiki, its chats and the saved model replies only it used. This cannot be undone.".to_string();
        match by.as_slice() {
            [] => {}
            [one] => words.push_str(&format!(" {one} draws on it: its claims that cite it will show their source is gone.")),
            many => words.push_str(&format!(" {} draw on it: their claims that cite it will show their source is gone.", many.join(", "))),
        }
        Ok((format!("Delete {}?", p.name), words))
    })
    .await
}

/// Deletes a project after the native dialog, Cancel its default; whether it was deleted (S167).
pub async fn delete_project(
    core: &Core,
    pickers: Arc<dyn crate::pickers::Pickers>,
    project: String,
) -> Result<bool, Failure> {
    let (title, words) = delete_words(core, project.clone()).await?;
    if !dialog(pickers, move |p| p.confirm_delete(&title, &words)).await? {
        return Ok(false);
    }
    core.call(move |app, _| app.delete_project(&project).map_err(fail))
        .await?;
    Ok(true)
}

/// "Export…" (S108): the project's file encrypted again under the passphrase typed twice, in a new
/// folder where the person says in the system's folder dialog, with a manifest of its hash. The
/// passphrase is checked before the dialog opens; Cancel writes nothing and gives nothing back.
pub async fn export_project(
    core: &Core,
    pickers: Arc<dyn crate::pickers::Pickers>,
    project: String,
    passphrase: String,
    again: String,
) -> Result<Option<cc_ipc::ProjectExported>, Failure> {
    cc_app::export::check_passphrase(&passphrase, &again).map_err(fail)?;
    let Some(into) = dialog(pickers, |p| p.folder("Choose where to save the export")).await? else {
        return Ok(None);
    };
    let out = core
        .call(move |app, _| {
            app.export_project(&project, &into, &passphrase)
                .map_err(fail)
        })
        .await?;
    Ok(Some(cc_ipc::ProjectExported {
        folder: out.folder.display().to_string(),
        words: out.words(),
    }))
}

fn page_views(pages: Vec<cc_app::web::WebPage>) -> Vec<cc_ipc::WebPageView> {
    pages
        .into_iter()
        .map(|p| cc_ipc::WebPageView {
            file: crate::pickers::name_of(&p.file),
            url: p.url,
            saved: p.saved,
        })
        .collect()
}

/// The web pages saved into a project's Working Folder (S169).
pub async fn web_pages(core: &Core, project: String) -> Result<Vec<cc_ipc::WebPageView>, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        Ok(page_views(cc_app::web::pages_in(&store).map_err(fail)?))
    })
    .await
}

/// "Add a web address…": fetched once through the gateway as an agreed download and saved into the
/// Working Folder; with `again`, after the native question, a page saved before is fetched again and
/// replaced (S169). Returns the project's web pages.
pub async fn add_web_address(
    core: &Core,
    pickers: Arc<dyn crate::pickers::Pickers>,
    project: String,
    url: String,
    again: bool,
) -> Result<Vec<cc_ipc::WebPageView>, Failure> {
    if again {
        let words = format!(
            "{url} is fetched again as it is now, and replaces the file saved from it before."
        );
        if !dialog(pickers, move |p| {
            p.ask("Fetch it again?", &words, "Fetch again")
        })
        .await?
        {
            return web_pages(core, project).await;
        }
    }
    core.call(move |app, rt| {
        rt.block_on(app.add_web_address(&project, &url, again))
            .map_err(fail)?;
        Ok(page_views(app.web_pages(&project).map_err(fail)?))
    })
    .await
}

/// Stops listing a web page as a source; its file stays in the Working Folder.
pub async fn remove_web_page(
    core: &Core,
    project: String,
    url: String,
) -> Result<Vec<cc_ipc::WebPageView>, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        cc_app::web::remove_in(&store, &url).map_err(fail)?;
        Ok(page_views(cc_app::web::pages_in(&store).map_err(fail)?))
    })
    .await
}

fn unread_views(unread: Vec<cc_ingest::UnreadPages>) -> Vec<cc_ipc::UnreadView> {
    unread
        .into_iter()
        .map(|u| cc_ipc::UnreadView {
            name: u.path.rsplit('/').next().unwrap_or(&u.path).to_string(),
            pages: match (u.whole, u.pages.len()) {
                (true, 1) => "its one page".to_string(),
                (true, n) => format!("all {n} pages"),
                _ => cc_ingest::pages_named(&u.pages),
            },
            path: u.path,
            why: u.why,
        })
        .collect()
}

/// The documents with pages the app couldn't read: no text layer, and no words from OCR (S043).
pub async fn unread_pages(
    core: &Core,
    project: String,
) -> Result<Vec<cc_ipc::UnreadView>, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        Ok(unread_views(cc_ingest::unread_pages(&store).map_err(fail)?))
    })
    .await
}

/// "Try again" on one of them: the file is read again, its pages with no text layer by OCR (S043).
/// Returns what is still not read, and what the reading came to in words.
pub async fn read_again(
    core: &Core,
    project: String,
    path: String,
) -> Result<cc_ipc::ReadAgainView, Failure> {
    core.call(move |app, _rt| {
        let report = app.read_again(&project, &path).map_err(fail)?;
        let words = match (report.read_in_part.first(), report.unreadable.first()) {
            (Some(note), _) | (None, Some(note)) => note.why.clone(),
            (None, None) => {
                "Read: every page of it is in the project now. The next map adds it to the graph."
                    .to_string()
            }
        };
        Ok(cc_ipc::ReadAgainView {
            unread: unread_views(app.unread_pages(&project).map_err(fail)?),
            words,
        })
    })
    .await
}

/// Clears the Working Document; the file is left as it is.
pub async fn clear_working_document(core: &Core, project: String) -> Result<(), Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        cc_app::working::clear_in(&store).map_err(fail)
    })
    .await
}

fn draft_of(d: cc_ipc::NewProjectDraft) -> cc_app::draft::Draft {
    use cc_app::draft::{DraftDocument, DraftFolder};
    let doc = d.document;
    cc_app::draft::Draft {
        name: d.name,
        folders: d
            .folders
            .into_iter()
            .map(|f| DraftFolder {
                path: PathBuf::from(f.path),
                keep: f.keep,
            })
            .collect(),
        working: d.working as usize,
        draw_on: d.draw_on,
        document: match doc.kind.as_str() {
            "choose" => match doc.path {
                Some(p) => DraftDocument::Choose {
                    path: PathBuf::from(p),
                    backup: if doc.backup.unwrap_or(true) {
                        cc_app::Backup::Make
                    } else {
                        cc_app::Backup::Have
                    },
                },
                None => DraftDocument::Undecided,
            },
            "create" => DraftDocument::Create {
                name: doc.name.unwrap_or_default(),
                from: doc.from.map(PathBuf::from),
            },
            "skip" => DraftDocument::Skip,
            _ => DraftDocument::Undecided,
        },
        private: d.private,
    }
}

/// Checks the new-project sheet's draft, step by step; nothing is made (S165).
pub async fn check_new_project(
    core: &Core,
    draft: cc_ipc::NewProjectDraft,
) -> Result<cc_ipc::DraftCheckView, Failure> {
    core.call(move |app, _| {
        let c = app.check_draft(&draft_of(draft)).map_err(fail)?;
        Ok(cc_ipc::DraftCheckView {
            steps: c
                .steps
                .into_iter()
                .map(|s| cc_ipc::StepView {
                    complete: s.complete,
                    missing: s.missing,
                })
                .collect(),
            folders: c
                .folders
                .into_iter()
                .map(|f| {
                    let (project, project_name) = f.project.unzip();
                    cc_ipc::DraftFolderCheck {
                        path: f.path.display().to_string(),
                        name: f.name,
                        problem: f.problem,
                        project,
                        project_name,
                    }
                })
                .collect(),
            gone: c.draw_on_problems.into_iter().map(|(id, _)| id).collect(),
            sharing_words: c.sharing_words,
            private_warnings: c.private_warnings,
        })
    })
    .await
}

/// Makes the sheet's project in one go, only once every step passes; a part that fails undoes it, and
/// the failure comes back with its step (S165).
pub async fn make_new_project(
    core: &Core,
    draft: cc_ipc::NewProjectDraft,
) -> Result<cc_ipc::NewProjectMade, Failure> {
    core.call(
        move |app, _| match app.make_draft(&draft_of(draft)).map_err(fail)? {
            Ok(made) => {
                start_wiki_folder(app, &made.id);
                Ok(cc_ipc::NewProjectMade {
                    project: Some(summary(
                        app.person().open_project(&made.id, app.holder()),
                        ProjectEntry {
                            id: made.id,
                            name: made.name,
                            private: made.sharing.is_private(),
                        },
                    )?),
                    step: None,
                    failure: None,
                })
            }
            Err((step, e)) => Ok(cc_ipc::NewProjectMade {
                project: None,
                step: Some(u32::try_from(step).unwrap_or(0)),
                failure: Some(fail(e)),
            }),
        },
    )
    .await
}

/// A Word file chosen in the system's dialog at `at`, for a project not made yet; `None` on Cancel.
pub async fn pick_word_file(
    pickers: Arc<dyn crate::pickers::Pickers>,
    at: String,
    title: String,
) -> Result<Option<cc_ipc::PickedFolder>, Failure> {
    let chosen = dialog(pickers, move |p| {
        p.word_file(&title, std::path::Path::new(&at))
    })
    .await?;
    Ok(chosen.map(|p| cc_ipc::PickedFolder {
        name: crate::pickers::name_of(&p),
        path: p.display().to_string(),
    }))
}

/// The backup warning, shown every time an existing file is chosen (S162).
pub async fn ask_backup(
    pickers: Arc<dyn crate::pickers::Pickers>,
    name: String,
) -> Result<cc_ipc::BackupAnswerView, Failure> {
    use crate::pickers::BackupAnswer;
    Ok(
        match dialog(pickers, move |p| p.backup_warning(&name)).await? {
            BackupAnswer::Make => cc_ipc::BackupAnswerView::Make,
            BackupAnswer::Have => cc_ipc::BackupAnswerView::Have,
            BackupAnswer::Cancel => cc_ipc::BackupAnswerView::Cancel,
        },
    )
}

/// The folders of drop `id`, for the new-project sheet: each a folder, a file refused saying so.
pub fn dropped_folders(
    drops: &crate::pickers::Drops,
    id: u32,
) -> Result<cc_ipc::DroppedView, Failure> {
    let paths = drops.take(id).ok_or_else(|| fail(CommandError::DropGone))?;
    let (folders, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.is_dir());
    Ok(cc_ipc::DroppedView {
        folders: folders
            .into_iter()
            .map(|p| cc_ipc::PickedFolder {
                name: crate::pickers::name_of(&p),
                path: p.display().to_string(),
            })
            .collect(),
        refused: files
            .into_iter()
            .map(|p| fail(AppError::NotAFolder(p)))
            .collect(),
    })
}

/// A folder chosen in the system's dialog for a project not made yet; `None` on Cancel (S161).
pub async fn pick_folder(
    pickers: Arc<dyn crate::pickers::Pickers>,
) -> Result<Option<cc_ipc::PickedFolder>, Failure> {
    let chosen = tokio::task::spawn_blocking(move || pickers.folder("Choose the project's folder"))
        .await
        .map_err(|_| fail(CommandError::DialogFailed))?;
    Ok(chosen.map(|p| cc_ipc::PickedFolder {
        name: crate::pickers::name_of(&p),
        path: p.display().to_string(),
    }))
}

/// Removes one of a project's folders, named by the path the core gave the window, or makes it the
/// Working Folder; returns its folders. The Working Folder is refused until another is named.
pub async fn change_folder(
    core: &Core,
    project: String,
    path: String,
    working: bool,
    confirmed: bool,
) -> Result<Vec<cc_ipc::FolderView>, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(fail)?;
        let path = PathBuf::from(path);
        if working {
            cc_app::folders::set_working_in(&store, &path, confirmed).map_err(fail)?;
        } else {
            cc_app::folders::remove_in(&store, &path).map_err(fail)?;
        }
        drop(store);
        folder_views(reader, &project)
    })
    .await
}

/// What drawing on `other` would change for `project`, said before it is added: only when `other` is
/// Private and `project` is not.
pub async fn draw_on_warning(
    core: &Core,
    project: String,
    other: String,
) -> Result<Option<String>, Failure> {
    core.read(move |reader| {
        cc_app::draw_on_warning_in(reader.person(), &project, &other).map_err(fail)
    })
    .await
}

/// Makes `project` draw on `other`, or with `on` false stop; returns its sources.
pub async fn draw_on(
    core: &Core,
    project: String,
    other: String,
    on: bool,
) -> Result<Vec<cc_ipc::SourceView>, Failure> {
    core.read(move |reader| {
        if on {
            cc_app::draw_on_in(reader.person(), &project, &other).map_err(fail)?;
        } else {
            reader
                .person()
                .remove_source(&project, &other)
                .map_err(fail)?;
        }
        source_views(reader, &project)
    })
    .await
}

/// The response cache over the reader's own connection, beside any long job (S153).
fn reader_cache(reader: &Reader) -> Result<cc_models::ResponseCache, Failure> {
    let person = reader.person().reopen().map_err(fail)?;
    cc_models::ResponseCache::open(person, crate::core::HOLDER).map_err(fail)
}

fn cache_view(cache: &cc_models::ResponseCache) -> Result<cc_ipc::CacheSettingsView, Failure> {
    let size = cache.size().map_err(fail)?;
    Ok(cc_ipc::CacheSettingsView {
        life_days: cache.life_days(),
        replies: u32::try_from(size.replies).unwrap_or(u32::MAX),
        words: size.words(),
    })
}

/// The saved model replies: how long each is kept, how many and their size (S153).
pub async fn cache_settings(core: &Core) -> Result<cc_ipc::CacheSettingsView, Failure> {
    core.read(|reader| cache_view(&reader_cache(reader)?)).await
}

/// Keeps each saved reply `days` days, 1 to 365.
pub async fn set_cache_life(core: &Core, days: u32) -> Result<cc_ipc::CacheSettingsView, Failure> {
    core.read(move |reader| {
        let cache = reader_cache(reader)?;
        cache.set_life_days(days).map_err(fail)?;
        cache_view(&cache)
    })
    .await
}

/// Removes every saved reply, or one project's; says how many went.
pub async fn clear_cache(core: &Core, project: Option<String>) -> Result<String, Failure> {
    core.read(move |reader| {
        let cache = reader_cache(reader)?;
        let n = cache.clear(project.as_deref()).map_err(fail)?;
        let replies = if n == 1 {
            "1 saved reply".to_string()
        } else {
            format!("{n} saved replies")
        };
        Ok(match project {
            Some(_) => format!("Removed {replies}: those in its own file and those only it used."),
            None => format!("Removed {replies}; each call will be asked of its host again."),
        })
    })
    .await
}

/// One project's saved replies, and where they are kept.
pub async fn project_cache(
    core: &Core,
    project: String,
) -> Result<cc_ipc::ProjectCacheView, Failure> {
    core.read(move |reader| {
        let entry = reader
            .projects()?
            .into_iter()
            .find(|p| p.id == project)
            .ok_or_else(|| fail(CommandError::NoSuchProject(project.clone())))?;
        let size = reader_cache(reader)?.project_size(&entry.id).map_err(fail)?;
        let place = if entry.private {
            "kept in this project's own file; deleted with it."
        } else {
            "in your shared saved replies: a call another project already made is never made again. Deleting this project removes those only it used."
        };
        Ok(cc_ipc::ProjectCacheView {
            replies: u32::try_from(size.replies).unwrap_or(u32::MAX),
            words: format!("{}, {place}", size.words()),
        })
    })
    .await
}

/// Makes a project over a folder, Private when `private`, else Shared; refuses an empty or repeated
/// name, or a folder that is not there.
pub async fn new_project_as(
    core: &Core,
    name: String,
    folder: String,
    private: bool,
) -> Result<ProjectSummary, Failure> {
    new_project_drawing_on(core, name, folder, private, Vec::new()).await
}

/// Makes a project over a folder, drawing on `draw_on`, the person's other projects it reads beside
/// its own folder (S157).
pub async fn new_project_drawing_on(
    core: &Core,
    name: String,
    folder: String,
    private: bool,
    draw_on: Vec<String>,
) -> Result<ProjectSummary, Failure> {
    core.call(move |app, _| {
        let made = app
            .new_project_as(&name, &PathBuf::from(folder), cc_app::Sharing::of(private))
            .map_err(fail)?;
        for other in &draw_on {
            app.draw_on(&made.id, other).map_err(fail)?;
        }
        start_wiki_folder(app, &made.id);
        summary(
            app.person().open_project(&made.id, app.holder()),
            ProjectEntry {
                id: made.id,
                name: made.name,
                private: made.sharing.is_private(),
            },
        )
    })
    .await
}

/// Maps a project's folder as job `job`, then extracts it into the graph, streaming frames over `send`:
/// `started` and a `progress` per file; then, if a chat model routes to the extractor, a second `started`
/// with the estimate in words and a `progress` per document. The last frame is `finished`, with a note for
/// each file read in part, not read or gone and each part that failed, or `failed` with the entry.
///
/// Cancelling is recorded but cannot stop mapping or extraction part way yet: `cc_app` takes no way to stop.
///
/// This is the map the person starts (Map, Map them now, a project just made): it reads every new and
/// changed file whatever the month has spent (S047).
pub async fn map_project(
    core: &Core,
    job: u32,
    project: String,
    cancel: Arc<AtomicBool>,
    send: impl Fn(JobFrame) -> bool + Send + 'static,
) -> Result<JobFrame, Failure> {
    map_project_told(core, job, project, cancel, send, |_| true).await
}

/// [`map_project`], also telling what the map is doing over `tell`, a channel of the map's own (S296):
/// the step in plain words, the documents being read now, the things and links the graph holds so
/// far, and how far a step that can be counted has got. Each frame stands in place of the last. Once
/// `tell` says the window has gone nothing more is told, and the map goes on.
pub async fn map_project_told(
    core: &Core,
    job: u32,
    project: String,
    cancel: Arc<AtomicBool>,
    send: impl Fn(JobFrame) -> bool + Send + 'static,
    tell: impl Fn(MapFrame) -> bool + Send + 'static,
) -> Result<JobFrame, Failure> {
    map_as(core, job, project, false, false, cancel, send, tell).await
}

/// Map again (S486): [`map_project_told`] from scratch. What the project's map made is taken away
/// first, its graph, its Wiki pages, its cards and what was read in depth, and the folder is mapped
/// as the project is, Fast or Deep (S485); the files' passages, the saved model replies and
/// everything of the person's are kept.
pub async fn map_again_told(
    core: &Core,
    job: u32,
    project: String,
    cancel: Arc<AtomicBool>,
    send: impl Fn(JobFrame) -> bool + Send + 'static,
    tell: impl Fn(MapFrame) -> bool + Send + 'static,
) -> Result<JobFrame, Failure> {
    map_as(core, job, project, false, true, cancel, send, tell).await
}

/// The map the app starts on its own when a project is opened (S047), so files added or changed since
/// are read without asking: [`map_project`], its extraction held to the project's budget in tokens a
/// month, the files past it left waiting and said so in the last frame. A project never mapped, or with
/// no folder, is left for the person to map first: none, and no frame. Opening a project is the trigger
/// (an `assumption`): no folder is watched.
pub async fn map_new_files(
    core: &Core,
    job: u32,
    project: String,
    cancel: Arc<AtomicBool>,
    send: impl Fn(JobFrame) -> bool + Send + 'static,
) -> Result<Option<JobFrame>, Failure> {
    map_new_files_told(core, job, project, cancel, send, |_| true).await
}

/// [`map_new_files`], also telling what the map is doing over `tell` (S296), as [`map_project_told`]
/// does, and as quietly as its frames: nothing is told until it has something to read.
pub async fn map_new_files_told(
    core: &Core,
    job: u32,
    project: String,
    cancel: Arc<AtomicBool>,
    send: impl Fn(JobFrame) -> bool + Send + 'static,
    tell: impl Fn(MapFrame) -> bool + Send + 'static,
) -> Result<Option<JobFrame>, Failure> {
    let id = project.clone();
    let mapped = core
        .read(move |reader| {
            let store = open(reader, &id)?;
            Ok(cc_app::folder(&store).map_err(fail)?.is_some()
                && !cc_ingest::folder_documents(&store)
                    .map_err(fail)?
                    .is_empty())
        })
        .await?;
    if !mapped {
        return Ok(None);
    }
    map_as(core, job, project, true, false, cancel, send, tell)
        .await
        .map(Some)
}

fn budget_view(store: &ProjectStore) -> Result<cc_ipc::ExtractionBudgetView, Failure> {
    let state = cc_app::budget_state(store).map_err(fail)?;
    Ok(cc_ipc::ExtractionBudgetView {
        tokens: u32::try_from(state.tokens).unwrap_or(u32::MAX),
        words: state.words(),
        waiting_words: state.waiting_words(),
        waiting: state.waiting,
    })
}

/// The budget every project follows, as the app's settings show it (S287): no month and no files,
/// which are a project's.
fn app_budget_view(
    person: &cc_store::PersonStore,
) -> Result<cc_ipc::ExtractionBudgetView, Failure> {
    let tokens = cc_app::app_budget(person).map_err(fail)?;
    Ok(cc_ipc::ExtractionBudgetView {
        tokens: u32::try_from(tokens).unwrap_or(u32::MAX),
        words: cc_app::app_budget_words(tokens),
        waiting_words: None,
        waiting: Vec::new(),
    })
}

/// The extraction budget (S047): the tokens a month new and changed files are read with on their own.
/// With no project it is the figure every project follows, as the app's settings show it (S287). With
/// one it is that project's month so far and the files waiting past the budget, read beside a running
/// map.
pub async fn extraction_budget(
    core: &Core,
    project: Option<String>,
) -> Result<cc_ipc::ExtractionBudgetView, Failure> {
    core.read(move |reader| match project {
        None => app_budget_view(reader.person()),
        Some(project) => {
            let store = open(reader, &project)?;
            cc_app::follow_app_budget(reader.person(), &store).map_err(fail)?;
            budget_view(&store)
        }
    })
    .await
}

/// Sets the extraction budget every project follows, in tokens a month (S287); 0 reads nothing on its
/// own. Nothing is read here: each project takes the figure up when it is next mapped or looked at.
pub async fn set_extraction_budget(
    core: &Core,
    tokens: u32,
) -> Result<cc_ipc::ExtractionBudgetView, Failure> {
    core.read(move |reader| {
        cc_app::set_app_budget(reader.person(), u64::from(tokens)).map_err(fail)?;
        app_budget_view(reader.person())
    })
    .await
}

/// A map's step as the window is handed it.
fn map_step(step: cc_app::MapStep) -> cc_ipc::MapStep {
    match step {
        cc_app::MapStep::Files => cc_ipc::MapStep::Files,
        cc_app::MapStep::Passages => cc_ipc::MapStep::Passages,
        cc_app::MapStep::Choosing => cc_ipc::MapStep::Choosing,
        cc_app::MapStep::Reading => cc_ipc::MapStep::Reading,
        cc_app::MapStep::Summarising => cc_ipc::MapStep::Summarising,
        cc_app::MapStep::Joining => cc_ipc::MapStep::Joining,
        cc_app::MapStep::Wiki => cc_ipc::MapStep::Wiki,
    }
}

/// What a map is doing, as the window is handed it (S296).
fn map_frame(doing: &cc_app::Doing) -> MapFrame {
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    MapFrame::Doing {
        step: map_step(doing.step),
        words: doing.words.clone(),
        reading: doing.reading.clone(),
        things: count(doing.things),
        links: count(doing.links),
        counted: doing.counted.map(|(done, total)| cc_ipc::Counted {
            done: count(done),
            total: count(total),
        }),
    }
}

/// The pages a map is about to write to the Wiki, as the window is handed them (S298): in the
/// folders of the Wiki's tree, laid out as [`codex_tree`] lays the pages out once they are written,
/// each page with its place in the order of writing.
fn wiki_plan_frame(pages: &[cc_app::PagePlanned], growing: bool) -> MapFrame {
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let mut folders: BTreeMap<&str, Vec<cc_ipc::WikiPlanPage>> = BTreeMap::new();
    for (at, p) in pages.iter().enumerate() {
        folders
            .entry(p.folder.as_str())
            .or_default()
            .push(cc_ipc::WikiPlanPage {
                path: p.path.clone(),
                title: p.title.clone(),
                number: count(at + 1),
                waits: p.waits,
            });
    }
    MapFrame::WikiPlan {
        folders: folders
            .into_iter()
            .map(|(name, mut pages)| {
                if name == cc_codex::DOCUMENTS_FOLDER {
                    // The documents' pages in the order they are written, so that each document
                    // read joins the tree at its end rather than somewhere in its middle.
                    pages.sort_by_key(|p| p.number);
                } else {
                    // By path, the front page leading the pages at the Wiki's top.
                    pages.sort_by(|a, b| {
                        (a.path != cc_codex::WIKI_OVERVIEW_PATH, &a.path)
                            .cmp(&(b.path != cc_codex::WIKI_OVERVIEW_PATH, &b.path))
                    });
                }
                cc_ipc::WikiPlanFolder {
                    name: name.to_string(),
                    pages,
                }
            })
            .collect(),
        total: count(pages.len()),
        growing,
    }
}

/// One page of a map's plan as the map gets to it, as the window is handed it (S298).
fn wiki_page_frame(page: &cc_app::PageTold) -> MapFrame {
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let (state, why) = match &page.state {
        cc_app::PageState::Writing => (cc_ipc::WikiPageState::Writing, None),
        cc_app::PageState::Written => (cc_ipc::WikiPageState::Written, None),
        cc_app::PageState::NotWritten(why) => {
            (cc_ipc::WikiPageState::NotWritten, Some(why.clone()))
        }
    };
    MapFrame::WikiPage {
        path: page.path.clone(),
        title: page.title.clone(),
        state,
        why,
        number: count(page.number),
        done: count(page.done),
        written: count(page.written),
        total: count(page.total),
    }
}

/// `failure`, naming the step of the map that failed (S296).
fn failed_while(step: Option<cc_app::MapStep>, mut failure: Failure) -> Failure {
    if let Some(step) = step {
        failure.message = format!("The map failed while {}: {}", step.words(), failure.message);
    }
    failure
}

/// [`map_project`], started by the person, or by the app on its own (`own`), which holds its extraction
/// to the month's budget.
#[allow(clippy::too_many_arguments)]
async fn map_as(
    core: &Core,
    job: u32,
    project: String,
    own: bool,
    fresh: bool,
    cancel: Arc<AtomicBool>,
    send: impl Fn(JobFrame) -> bool + Send + 'static,
    tell: impl Fn(MapFrame) -> bool + Send + 'static,
) -> Result<JobFrame, Failure> {
    core.call(move |app, rt| {
        let entry = entry_of(app, &project)?;
        // Map again (S486): what the map made goes before anything is read.
        let words = match fresh {
            true => {
                // Refused before anything goes when the project maps Deep and no model may read it.
                let routes = rt.block_on(app.routes(app.level(&entry))).map_err(fail)?;
                app.clear_map(&entry, &routes).map_err(fail)?;
                format!("mapping {} again from scratch", entry.name)
            }
            false => format!("mapping {}", entry.name),
        };
        let mut started = false;
        let mut window_here = true;
        let stop = || cancel.load(Ordering::Relaxed);
        // The map's own channel (S296). The step it is in is kept whoever listens, to name in a
        // failure. A map the app started on its own is quiet until it has something to read, and a
        // window that has gone is told nothing more: the map goes on.
        let at = std::cell::Cell::new(None::<cc_app::MapStep>);
        let quiet = std::cell::Cell::new(own);
        let listening = std::cell::Cell::new(true);
        let frame = |frame: MapFrame| {
            if !quiet.get() && listening.get() {
                listening.set(tell(frame));
            }
        };
        let told = |doing: &cc_app::Doing| {
            at.set(Some(doing.step));
            frame(map_frame(doing));
        };
        // What the graph holds as the map begins: nothing in a first map, and in a later one what
        // the steps before the reading have beside them.
        let held = || {
            app.open_project(&entry.id)
                .ok()
                .and_then(|store| Graph::new(&store).and_then(|g| g.stats()).ok())
                .map_or((0, 0), |s| {
                    (
                        usize::try_from(s.nodes).unwrap_or(0),
                        usize::try_from(s.edges).unwrap_or(0),
                    )
                })
        };
        let (things, links) = held();
        let entering = |step| cc_app::Doing::entering(step, things, links);
        told(&entering(cc_app::MapStep::Files));
        let (mut files_done, mut files_total) = (0u32, 0u32);
        let mapped = app.map_until(&entry, |p| {
            let total = u32::try_from(p.total).unwrap_or(u32::MAX);
            files_total = total;
            let done = u32::try_from(p.done).unwrap_or(u32::MAX);
            files_done = done;
            told(&entering(cc_app::MapStep::Files).counted(p.done, p.total));
            // A map the app starts on its own shows nothing until it has something to read.
            if own {
                return;
            }
            if !started {
                started = true;
                window_here &= send(JobFrame::Started {
                    job,
                    words: words.clone(),
                    total,
                });
            }
            window_here &= send(JobFrame::Progress { done, total });
        }, &stop);
        let m = match mapped {
            Ok(m) => m,
            Err(e) => {
                let last = JobFrame::Failed {
                    failure: failed_while(at.get(), fail(e)),
                };
                send(last.clone());
                return Ok(last);
            }
        };
        let r = &m.report;
        if r.stopped {
            let last = JobFrame::Stopped {
                done: files_done,
                total: files_total,
                words: Some(format!(
                    "Stopped after mapping {files_done} of {files_total} files. What was mapped is kept; update the map to go on."
                )),
            };
            send(last.clone());
            return Ok(last);
        }
        let mut notes: Vec<String> = r
            .read_in_part
            .iter()
            .chain(&r.unreadable)
            .map(|n| format!("{}: {}", n.path, n.why))
            .collect();
        notes.extend(
            r.missing
                .iter()
                .map(|p| format!("{p}: the file is gone; what was read from it is kept.")),
        );
        let mut summary = format!(
            "Mapped {}: {} files seen, {} read, {} unchanged, {} passages indexed.",
            entry.name, r.files_seen, r.parsed, r.unchanged, r.chunks
        );
        // The person's own Wiki pages among them, read as documents (S344).
        if let Some(words) = m.own_pages_words() {
            summary = format!("{summary} {words}");
        }
        // Unchanged files read again by a newer reader, and those it could not read (S149).
        if let Some(words) = r.read_again_words() {
            summary.push(' ');
            summary.push_str(&words);
        }
        notes.extend(r.kept_older.iter().map(|f| {
            format!(
                "{}: the newer reader could not read it ({}); its older reading is kept.",
                f.path, f.problem.entry().message
            )
        }));
        // Files read outside the sandbox, when they were, and why (S042).
        notes.extend(r.unconfined.clone());

        // Every passage by meaning too, once the model is here (S044).
        told(&entering(cc_app::MapStep::Passages));
        let embedding = app.embed_project(
            &entry,
            |done, total| told(&entering(cc_app::MapStep::Passages).counted(done, total)),
            &stop,
        );
        match embedding {
            Ok(Some(e)) => summary.push_str(&format!(
                " {} passages embedded by meaning ({} already).",
                e.embedded, e.already
            )),
            Ok(None) => notes.push(
                "Search by meaning waits for its model: download it in Settings, Models, then update the map."
                    .into(),
            ),
            Err(e) => notes.push(format!(
                "The passages were not embedded by meaning: {}",
                fail(e).message
            )),
        }
        // A map started on its own with no document to read ends here: no model is asked anything
        // and nothing is shown. What an earlier map left unwritten waits for a map the person starts.
        if own && app.nothing_to_read(&entry).map_err(fail)? {
            summary.push_str(" Nothing new to read.");
            return Ok(JobFrame::Finished {
                words: summary,
                notes,
                short: Some(map_short(&entry.name, r.files_seen, None, 0, false)),
                needs_models: false,
            });
        }
        let (documents, paths) = {
            let store = app.open_project(&entry.id).map_err(fail)?;
            let docs = cc_ingest::documents(&store).map_err(fail)?;
            let mut n = 0u32;
            for d in &docs {
                if cc_ingest::parsed(&store, &d.id).map_err(fail)?.is_some() {
                    n += 1;
                }
            }
            let paths: HashMap<String, String> = docs.into_iter().map(|d| (d.id, d.path)).collect();
            (n, paths)
        };
        let mut docs_done = 0u32;
        // Whether the window was shown this map, and whether it has documents to read. A map the app
        // started on its own with nothing to read shows nothing, from its first frame to its last.
        let mut shown = !own;
        let mut reading = false;
        // Finding the model that will read is part of choosing what to read.
        told(&entering(cc_app::MapStep::Choosing));
        // Where the reading stands once the map has ended (S369): read after it, and never a reason
        // the map fails.
        let mut stands: Option<cc_app::ReadingState> = None;
        let extracted = rt.block_on(async {
            let routes = app.routes(app.level(&entry)).await?;
            let said = |step: ExtractStep<'_>| match step {
                ExtractStep::Estimated {
                    estimate,
                    model,
                    host,
                    minutes,
                } => {
                    reading = estimate.documents > 0;
                    if reading {
                        shown = true;
                        quiet.set(false);
                        let time = minutes
                            .map(|m| format!(", about {m} min"))
                            .unwrap_or_default();
                        window_here &= send(JobFrame::Started {
                            job,
                            words: format!(
                                "extracting the map: {} documents to read, {} model calls on {model} at {host}{time}",
                                estimate.documents, estimate.calls
                            ),
                            total: documents,
                        });
                    } else if shown {
                        window_here &= send(JobFrame::Started {
                            job,
                            words: format!("nothing new to read; {FINISHING_THE_MAP}"),
                            total: 0,
                        });
                    }
                }
                ExtractStep::Part { done, total, .. } => {
                    if done == total && reading {
                        docs_done += 1;
                        window_here &= send(JobFrame::Progress {
                            done: docs_done.min(documents),
                            total: documents,
                        });
                        // Every document is read: what follows has no count to show.
                        if docs_done >= documents {
                            window_here &= send(JobFrame::Started {
                                job,
                                words: FINISHING_THE_MAP.to_string(),
                                total: 0,
                            });
                        }
                    }
                }
                ExtractStep::Doing(doing) => told(doing),
                // The Wiki's plan, then each of its pages as the map gets to it (S298).
                // Each call's tokens and time are the command line's to log (S326).
                ExtractStep::Call { .. } => {}
                ExtractStep::WikiPlan(pages, growing) => frame(wiki_plan_frame(pages, growing)),
                ExtractStep::WikiPage(page) => frame(wiki_page_frame(page)),
            };
            let ran = if own {
                app.extract_on_its_own(&entry, &routes, said, &stop).await
            } else {
                app.extract_until(&entry, &routes, said, &stop).await
            };
            stands = app.reading_state(&entry, &routes).ok();
            ran
        });
        // What this map added to the graph, for its short line: none when the graph was not built.
        let mut added: Option<(usize, usize)> = None;
        let mut wiki_written = 0usize;
        // Whether extraction left anything out: items it dropped, or parts it could not read.
        let mut left_out = false;
        let needs_models = matches!(extracted, Ok(Extraction::NoChatModel));
        match extracted {
            // A fast map stopped part way (arc F2's review): what it made is kept, and the steps it
            // did not reach are left for the next map, so it is never said to have finished.
            Ok(Extraction::Fast(fast)) if fast.stopped => {
                let last = JobFrame::Stopped {
                    done: documents,
                    total: documents,
                    words: Some(format!(
                        "{} What was made is kept; update the map to finish.",
                        fast.words()
                    )),
                };
                send(last.clone());
                return Ok(last);
            }
            // A fast map (arc F1): what it made, and each step's time.
            Ok(Extraction::Fast(fast)) => {
                // The cards' things count as the graph built, so the short line says what it holds.
                added = Some((fast.things, 0));
                wiki_written = fast.pages;
                summary.push_str(&format!(" {} Steps: {}.", fast.words(), fast.timings()));
            }
            Ok(Extraction::NoChatModel) => summary.push_str(
                " No model is set up that may read it, so no graph or Wiki was built. Add your model hosts in Settings, Models, then update the map.",
            ),
            Ok(Extraction::Ran(ran)) if ran.stopped => {
                let done = docs_done.min(documents);
                let parts = ran.report.parts_done;
                // The Wiki's pages written so far stay (S300): a document's pages as it was read,
                // said once anything was read.
                let pages = match ran.wiki_written {
                    _ if parts == 0 => String::new(),
                    0 => String::new(),
                    1 => "1 Wiki page is written. ".to_string(),
                    n => format!("{n} Wiki pages are written. "),
                };
                let words = match &ran.lost {
                    Some(lost) => {
                        let kept = match parts {
                            0 => "No parts were extracted before it stopped.".to_string(),
                            1 => "1 part was extracted before it stopped, and is kept.".to_string(),
                            n => format!("{n} parts were extracted before it stopped, and are kept."),
                        };
                        format!(
                            "Extraction stopped: {} {kept} {pages}{} Then update the map to go on.",
                            lost.message, lost.next_step
                        )
                    }
                    None => format!(
                        "Stopped after extracting {done} of {documents} documents ({parts} parts). What was extracted is kept. {pages}Update the map to go on."
                    ),
                };
                let last = JobFrame::Stopped {
                    done,
                    total: documents,
                    words: Some(words),
                };
                send(last.clone());
                return Ok(last);
            }
            // Stopped while the Wiki was written (S297): every document is read, so the count is
            // whole, and the line says what of the Wiki is there.
            Ok(Extraction::Ran(ran)) if ran.wiki_stopped.is_some() => {
                let (written, pages) = ran.wiki_stopped.unwrap_or_default();
                let last = JobFrame::Stopped {
                    done: documents,
                    total: documents,
                    words: Some(format!(
                        "Stopped while the Wiki was being written: {written} of {pages} pages are written. Every document was read and the graph is kept; update the map to write the rest."
                    )),
                };
                send(last.clone());
                return Ok(last);
            }
            Ok(Extraction::Ran(ran)) => {
                let x = &ran.report;
                wiki_written = ran.wiki_written;
                added = Some(map_added(&ran));
                let dropped: usize = x.drops.values().sum();
                left_out = dropped > 0 || !x.failures.is_empty() || !x.left_out.failed.is_empty();
                summary.push_str(&format!(
                    " Extracted {} parts ({} unchanged): {} things and {} links added, {} links merged, {} dropped.",
                    x.parts_done, x.parts_skipped, x.nodes_added, x.edges_added, x.merged, dropped
                ));
                // As the command line says it (arc I2): parts code and System One mapped are not
                // the chat model's reading, so "Extracted 0 parts" alone read as a map that skipped them.
                if x.parts_by_code > 0 {
                    summary.push_str(&format!(
                        " {} mapped by code and the decision model, with no chat reading.",
                        match x.parts_by_code {
                            1 => "1 part".to_string(),
                            n => format!("{n} parts"),
                        }
                    ));
                }
                if x.parts_split > 0 {
                    summary.push_str(&format!(
                        " {} parts answered empty and were asked again in halves; {} still empty.",
                        x.parts_split, x.parts_empty
                    ));
                }
                if x.parts_cut > 0 {
                    summary.push_str(&format!(
                        " {} parts too long to answer at once were asked again in halves.",
                        x.parts_cut
                    ));
                }
                if let Some(words) = x.left_out.words() {
                    summary.push(' ');
                    summary.push_str(&words);
                }
                notes.extend(x.left_out.failed.iter().cloned());
                let r = &x.retracted;
                if r.evidence_links + r.edges + r.nodes > 0 {
                    summary.push_str(&format!(
                        " Taken back what newer readings replaced: {} things and {} links ({} ties to passages).",
                        r.nodes, r.edges, r.evidence_links
                    ));
                }
                summary.push(' ');
                summary.push_str(&ran.summaries.words());
                if let Some(folders) = &ran.folders {
                    summary.push(' ');
                    summary.push_str(&folders.words());
                    notes.extend(folders.failed.iter().map(|(name, why)| {
                        format!("The summary of {name} was not written: {why} It is tried again next time.")
                    }));
                }
                notes.extend(ran.summaries.failed.iter().map(|(path, why)| {
                    format!("{path} was not summarised: {why} It is tried again next time.")
                }));
                summary.push(' ');
                summary.push_str(&ran.joining.words());
                // The folder's own categories, when the map found any to ask about (S365).
                if let Some(words) = ran.categories.as_ref().and_then(|c| c.words()) {
                    summary.push(' ');
                    summary.push_str(&words);
                }
                // Things found by code and the decision model (S405), then links by decision,
                // when each step looked at anything (S366).
                if let Some(words) = ran.found.as_ref().and_then(|f| f.words()) {
                    summary.push(' ');
                    summary.push_str(&words);
                }
                if let Some(words) = ran.causes.as_ref().and_then(|c| c.words()) {
                    summary.push(' ');
                    summary.push_str(&words);
                }
                if let Some(words) = ran.who.as_ref().and_then(|w| w.words()) {
                    summary.push(' ');
                    summary.push_str(&words);
                }
                if let Some(words) = ran.focus.as_ref().and_then(|f| f.words()) {
                    summary.push(' ');
                    summary.push_str(&words);
                }
                // How far the passages have come (S410), with the map inverted.
                if let Some(b) = &ran.backlog {
                    summary.push(' ');
                    summary.push_str(&b.words());
                }
                // The project's chapters and their digests (S052).
                if let Some(chapters) = &ran.chapters {
                    summary.push(' ');
                    summary.push_str(&chapters.words());
                }
                // The living wiki, written from the map as it now is (S053).
                if let Some(wiki) = &ran.wiki {
                    summary.push(' ');
                    summary.push_str(&wiki.words());
                }
                summary.push(' ');
                summary.push_str(&ran.gate.words());
                // What the reader's queue took and what it left for a later map (S363).
                if let Some(reading) = &ran.reading {
                    summary.push(' ');
                    summary.push_str(&reading.words());
                }
                // How long the map took, and where the reading now stands (S369): the app's words.
                summary.push(' ');
                summary.push_str(&cc_app::map_took(ran.took));
                for line in stands.iter().flat_map(|s| s.lines()) {
                    summary.push(' ');
                    summary.push_str(&line);
                }
                if let cc_app::Joining::Ran(j) = &ran.joining {
                    notes.extend(j.failures.iter().map(|f| format!("A pair of events was not judged: {f}")));
                }
                // The same people and organisations across Shared projects (S048), when any were judged or wait.
                if let Some(words) = ran.person_wide.note() {
                    summary.push(' ');
                    summary.push_str(&words);
                }
                notes.extend(ran.person_wide.unjudged());
                notes.extend(x.drops.iter().map(|(key, n)| drop_note(key, *n)));
                notes.extend(x.failures.iter().map(|f| {
                    let doc = paths.get(&f.doc_id).unwrap_or(&f.doc_id);
                    format!("A part of {doc} (characters {} to {}) was not extracted: {} It is tried again next time.", f.start, f.end, f.why)
                }));
                // The files the month's budget held back (S047), in the words Sources shows.
                if !ran.waiting.is_empty() {
                    let store = app.open_project(&entry.id).map_err(fail)?;
                    if let Some(words) = cc_app::budget_state(&store).map_err(fail)?.waiting_words() {
                        summary.push_str(&format!(
                            " {words} Map them now from Sources, or raise the budget in Settings, under Harness."
                        ));
                    }
                }
            }
            Err(e) => {
                let last = JobFrame::Failed {
                    failure: failed_while(at.get(), fail(e)),
                };
                send(last.clone());
                return Ok(last);
            }
        }
        if cancel.load(Ordering::Relaxed) {
            summary.push_str(" It finished before it could be stopped.");
        }
        if !window_here {
            return Ok(JobFrame::Failed {
                failure: fail(jobs::JobError::WindowGone),
            });
        }
        // The status bar's one line (S254); the account above and the notes are behind Details.
        // The line counts what the graph holds, as the stage and the strip do; a later map says
        // what of it is new.
        let counts = added.map(|added| MapCounts {
            added,
            held: held(),
            before: (things, links),
        });
        let short = match needs_models {
            true => map_waits(r.files_seen),
            false => map_short(&entry.name, r.files_seen, counts, wiki_written, left_out),
        };
        let last = JobFrame::Finished {
            words: summary,
            notes,
            short: Some(short),
            needs_models,
        };
        if shown {
            send(last.clone());
        }
        Ok(last)
    })
    .await
}

/// The things and links a map added: the chat model's reading, and the things code and System One
/// found and the links focus wrote before it (arc I2), which in an inverted map are most of them. Counting
/// the reading alone, a map that built the graph read "no new things or links" (I2's look).
fn map_added(ran: &cc_app::ExtractionRan) -> (usize, usize) {
    let x = &ran.report;
    map_added_from(
        (
            usize::try_from(x.nodes_added).unwrap_or(0),
            usize::try_from(x.edges_added).unwrap_or(0),
        ),
        ran.found.as_ref().map_or(0, |f| f.written)
            + ran.causes.as_ref().map_or(0, |c| c.things)
            + ran.who.as_ref().map_or(0, |w| w.things),
        ran.focus.as_ref().map_or(0, |f| f.written)
            + ran.causes.as_ref().map_or(0, |c| c.written)
            + ran.who.as_ref().map_or(0, |w| w.written),
    )
}

/// The reading's things and links, with the things found and the links focus wrote.
fn map_added_from(reading: (usize, usize), found: usize, linked: usize) -> (usize, usize) {
    (reading.0 + found, reading.1 + linked)
}

/// What a map did to the graph, for its short line: what extraction added, and what the graph held
/// once the map ended and before it began.
#[derive(Debug, Clone, Copy, Default)]
struct MapCounts {
    added: (usize, usize),
    held: (usize, usize),
    before: (usize, usize),
}

/// A map's end in one short line (S254): the documents seen and what the graph now holds, as the
/// stage and the strip count it (arc V3's look), and in a later map what of it is new, with "some
/// left out" when anything was, which Details then lists. Without a graph built it says so. A map
/// that added nothing to the graph but wrote Wiki pages says how many, as the Wiki panel counts
/// them: "nothing new" read as a map that did nothing.
fn map_short(
    name: &str,
    documents: usize,
    counts: Option<MapCounts>,
    wiki_written: usize,
    left_out: bool,
) -> String {
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let docs = count(documents, "document", "documents");
    let gained = match counts {
        // A map that read nothing new added nothing: said so, since "0 things" reads as an empty map.
        Some(MapCounts { added: (0, 0), .. }) if wiki_written > 0 => format!(
            "{docs}, no new things or links; {} written",
            count(wiki_written, "Wiki page", "Wiki pages")
        ),
        Some(MapCounts { added: (0, 0), .. }) => {
            format!("{docs}, nothing new since the last map")
        }
        Some(MapCounts {
            held: (things, links),
            before,
            ..
        }) => {
            let held = format!(
                "{docs}, {}, {}",
                count(things, "thing", "things"),
                count(links, "link", "links")
            );
            if before == (0, 0) {
                held
            } else {
                let new_things = things.saturating_sub(before.0);
                let new_links = links.saturating_sub(before.1);
                format!(
                    "{held} ({} and {} new)",
                    count(new_things, "thing", "things"),
                    count(new_links, "link", "links")
                )
            }
        }
        None => format!("{docs}; no things or links added"),
    };
    format!(
        "Mapped {name}: {gained}{}.",
        if left_out { "; some left out" } else { "" }
    )
}

/// The short line of a map that had no model to read with (S422): what was done, and what waits.
fn map_waits(documents: usize) -> String {
    let docs = match documents {
        1 => "1 document".to_string(),
        n => format!("{n} documents"),
    };
    format!("Read {docs}. The graph and Wiki wait: no model is set up that may read this project.")
}

/// What the map's strip says once every document is read, while the steps with no count run.
const FINISHING_THE_MAP: &str = "finishing the map: summaries, the same events and the Wiki";

/// One map note for the items extraction left out for one reason, in the person's words.
fn drop_note(key: &str, n: usize) -> String {
    let words = cc_app::drop_words(key);
    let mut first = words.chars();
    let words = first
        .next()
        .map(|c| c.to_uppercase().chain(first).collect::<String>())
        .unwrap_or_default();
    format!("{words}: {n} left out.")
}

/// What a model on a host does for the person, in one line (S423); its measures are in its details.
fn model_does(m: &cc_app::ModelReport) -> String {
    let name = cc_app::ready::model_name(&m.name);
    let did = |words: &str| m.decision.iter().any(|l| l.starts_with(words));
    match &m.kind {
        ModelKind::SystemOne if cc_models::listed(&m.name).is_none() => {
            format!("{name} is not used: it is not one of the app's decision models")
        }
        ModelKind::SystemOne if did("answers decisions") => match did("finds exact spans") {
            true => format!("{name} makes decisions and finds the exact words"),
            false => format!("{name} makes decisions"),
        },
        ModelKind::SystemOne => format!("{name} has not been seen to make decisions here"),
        ModelKind::Chat if m.abilities.is_none() => format!("{name} is not measured yet"),
        ModelKind::Chat => match Role::ALL.iter().filter(|r| !m.fits.contains(r)).count() {
            0 => format!("{name} reads and writes"),
            n if n == Role::ALL.len() => format!("{name} measured too weak for any of the work"),
            _ => format!(
                "{name} does part of the reading and writing: {}",
                m.fits
                    .iter()
                    .map(|r| r.words())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        ModelKind::Embedding | ModelKind::Other(_) => format!("{name} is not used"),
    }
}

fn host_view(r: HostReport) -> HostView {
    let server = match (r.kind, &r.version) {
        (cc_models::HostKind::Ollama, Some(v)) => format!("Ollama {v}"),
        (cc_models::HostKind::Ollama, None) => "Ollama".to_string(),
        (cc_models::HostKind::OpenAi, Some(v)) => v.clone(),
        (cc_models::HostKind::OpenAi, None) => "an OpenAI-compatible server".to_string(),
    };
    HostView {
        server,
        can_pull: r.kind == cc_models::HostKind::Ollama,
        reachable: r.problem.is_none(),
        problem: r.problem,
        reading: r.reading,
        // The person's own choice, kept with the host: only a trusted host reads Private projects.
        trusted_for_private: r.trusted_for_private,
        // The warning to agree to before Private projects reach it through the app's own connection.
        preview_warning: r
            .private_waits
            .then(|| cc_app::preview_warning(&r.base_url)),
        has_api_key: r.has_api_key,
        id: r.id,
        name: cc_app::ready::host_name(&r.base_url),
        base_url: r.base_url,
        models: r
            .models
            .into_iter()
            .map(|m| {
                let does = model_does(&m);
                let mut abilities = match &m.kind {
                    ModelKind::Chat => vec!["chat".to_string()],
                    ModelKind::SystemOne => {
                        let mut lines = vec!["System One decisions".to_string()];
                        lines.extend(m.decision.iter().cloned());
                        lines
                    }
                    ModelKind::Embedding => {
                        vec!["embeddings (not used: the app makes its own)".to_string()]
                    }
                    ModelKind::Other(what) => what.clone(),
                };
                let needs_measuring = matches!(m.kind, ModelKind::Chat)
                    && (m.abilities.is_none() || m.problem.is_some());
                if let Some(a) = &m.abilities {
                    if a.think {
                        abilities.push("thinks first".into());
                    }
                    if a.format_schemas {
                        abilities.push("structured output".into());
                    }
                    if a.tool_calls {
                        abilities.push("tool calls".into());
                    }
                    abilities.push(format!("{}k context", a.context_length / 1024));
                    if a.parallel_slots > 1 {
                        abilities.push(format!("{} calls at once", a.parallel_slots));
                    }
                    // The writing measure in plain words (S189).
                    match &a.writing {
                        Some(w) if w.passed => abilities.push("writes at length".into()),
                        Some(w) => abilities.push(match &w.why {
                            Some(why) if why.starts_with("Couldn't measure") => {
                                "Couldn't measure its writing".to_string()
                            }
                            Some(why) => format!("not the drafter: {why}"),
                            None => "not the drafter".to_string(),
                        }),
                        None => {}
                    }
                }
                // Where a draft is written when the drafter has no pin of its own (S341).
                if m.drafts_with_planner {
                    abilities.push(
                        "writes your drafts too, as the model pinned to plan and answer".into(),
                    );
                }
                if let Some(p) = m.problem {
                    abilities.push(format!("not measured: {p}; measure it again"));
                }
                // Only a measured chat model is in the pool, so only it can be pinned; a decision
                // model on the app's list can be pinned to System One's roles (S420).
                let pins = if matches!(m.kind, ModelKind::Chat) && m.abilities.is_some() {
                    Role::ALL
                        .into_iter()
                        .map(|r| PinChoice {
                            role: r.key().to_string(),
                            words: r.words().to_string(),
                            pinned: m.pinned.contains(&r),
                        })
                        .collect()
                } else {
                    m.decision_pins
                        .iter()
                        .map(|(r, pinned)| PinChoice {
                            role: r.key().to_string(),
                            words: r.words().to_string(),
                            pinned: *pinned,
                        })
                        .collect()
                };
                // Only the levels the server says it takes, where it said (S134).
                let taken = m.abilities.as_ref().and_then(|a| a.efforts.clone());
                let efforts = match m.effort {
                    Some(now) => Effort::ALL
                        .into_iter()
                        .filter(|e| {
                            *e == Effort::Model
                                || taken
                                    .as_ref()
                                    .is_none_or(|t| t.iter().any(|k| k == e.key()))
                        })
                        .map(|e| EffortChoice {
                            effort: e.key().to_string(),
                            words: e.words().to_string(),
                            chosen: e == now,
                        })
                        .collect(),
                    None => Vec::new(),
                };
                ModelView {
                    name: m.name,
                    does,
                    roles: m.fits.iter().map(|r| r.words().to_string()).collect(),
                    abilities,
                    needs_measuring,
                    pins,
                    efforts,
                }
            })
            .collect(),
    }
}

/// What each saved host is doing now (S141), read side by side.
pub async fn host_states(core: &Core) -> Result<Vec<cc_ipc::HostStateView>, Failure> {
    core.host_call(|app, rt| {
        let states = rt.block_on(app.host_states()).map_err(fail)?;
        Ok(states
            .into_iter()
            .map(|(id, _, s)| cc_ipc::HostStateView {
                relist: app.relist_due(&id, s.answering),
                id,
                answering: s.answering,
                unread: s.unread,
                words: s.words(),
                running: s.running,
                can_stop_all: s.can_stop_all,
                stop_all_why_not: s.stop_all_why_not,
            })
            .collect())
    })
    .await
}

/// Stops everything a host runs, where its server can (S141), and says how many were running.
pub async fn stop_all_on_host(core: &Core, id: String) -> Result<String, Failure> {
    core.host_call(move |app, rt| {
        Ok(match rt.block_on(app.stop_all(&id)).map_err(fail)? {
            Some(n) => format!(
                "Asked the host to stop everything it runs: {n} {} running just before.",
                if n == 1 {
                    "request was"
                } else {
                    "requests were"
                }
            ),
            None => "Asked the host to stop everything it runs.".to_string(),
        })
    })
    .await
}

// ---- S130 the app's own tailnet connection ----

/// The app's own tailnet connection. It is taken on the core's thread and asked from here, off that
/// thread: it has a thread of its own, so a tailnet slow to answer never holds the core.
async fn tailnet_of(core: &Core) -> Result<cc_app::Tailnet, Failure> {
    // Kept once the data folder is open, so its state never waits for a turn on the core's thread.
    match core.tailnet() {
        Some(tailnet) => Ok(tailnet),
        None => core.call(|app, _| Ok(app.tailnet())).await,
    }
}

fn tailnet_view(report: cc_app::TailnetReport, said: Option<&str>) -> cc_ipc::TailnetView {
    cc_ipc::TailnetView {
        available: report.available,
        joined: report.joined,
        state: report.state.to_string(),
        words: report.words,
        name: report.name,
        address: report.address,
        link: report.link,
        code: report.code,
        said: said.map(str::to_string),
    }
}

/// The connection's state now (S130): a joined one is started, a sign-in looked at again, and a node
/// that stopped or lost its control connection made again from its kept keys.
pub async fn tailnet_status(core: &Core) -> Result<cc_ipc::TailnetView, Failure> {
    let tailnet = tailnet_of(core).await?;
    Ok(tailnet_view(tailnet.refresh().await.into(), None))
}

/// Joins a tailnet (S130): with no auth key the answer carries the link and its QR code, to open on a
/// device already signed in; with one pasted, the app is signed in by it. The key goes to the core
/// once and is kept nowhere.
pub async fn join_tailnet(
    core: &Core,
    auth_key: Option<String>,
) -> Result<cc_ipc::TailnetView, Failure> {
    let key = auth_key
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    let tailnet = tailnet_of(core).await?;
    let view = tailnet
        .join(key)
        .await
        .map_err(|e| fail(cc_app::AppError::from(e)))?;
    Ok(tailnet_view(view.into(), None))
}

/// Leaves the tailnet (S130): stops the connection and deletes its keys.
pub async fn leave_tailnet(core: &Core) -> Result<cc_ipc::TailnetView, Failure> {
    let tailnet = tailnet_of(core).await?;
    let view = tailnet
        .leave()
        .await
        .map_err(|e| fail(cc_app::AppError::from(e)))?;
    Ok(tailnet_view(view.into(), Some(cc_app::tailnet::LEFT)))
}

/// Every saved host with its models and what each was measured to do.
/// The saved hosts at once, none asked (S322): each as last read, or marked as being read.
pub async fn saved_hosts(core: &Core) -> Result<Vec<HostView>, Failure> {
    core.host_call(|app, rt| {
        let reports = rt.block_on(app.saved_hosts()).map_err(fail)?;
        Ok(reports.into_iter().map(host_view).collect())
    })
    .await
}

pub async fn list_hosts(core: &Core) -> Result<Vec<HostView>, Failure> {
    core.host_call(|app, rt| {
        let reports = rt.block_on(app.list_hosts()).map_err(fail)?;
        Ok(reports.into_iter().map(host_view).collect())
    })
    .await
}

/// The role with this key, or the failure that names the roles there are.
fn role_of(key: &str) -> Result<Role, Failure> {
    Role::from_key(key).ok_or_else(|| {
        fail(cc_models::ModelsError::NoSuchRole {
            key: key.to_string(),
        })
    })
}

/// Pins a role to a measured model on a host, in place of any pin it had (S013), and lists the
/// hosts again.
pub async fn set_role_pin(
    core: &Core,
    role: String,
    host_id: String,
    model: String,
) -> Result<Vec<HostView>, Failure> {
    // One of System One's roles goes to a decision model on the app's list (S420).
    if let Some(decision) = cc_models::DecisionRole::from_key(&role) {
        return core
            .host_call(move |app, rt| {
                app.set_decision_pin(decision, &host_id, &model)
                    .map_err(fail)?;
                let reports = rt.block_on(app.hosts_as_known()).map_err(fail)?;
                Ok(reports.into_iter().map(host_view).collect())
            })
            .await;
    }
    let role = role_of(&role)?;
    core.host_call(move |app, rt| {
        app.set_role_pin(role, &host_id, &model).map_err(fail)?;
        let reports = rt.block_on(app.hosts_as_known()).map_err(fail)?;
        Ok(reports.into_iter().map(host_view).collect())
    })
    .await
}

/// Sets how hard a model on an OpenAI-compatible host thinks (S134), and lists the hosts again.
pub async fn set_model_effort(
    core: &Core,
    host_id: String,
    model: String,
    effort: String,
) -> Result<Vec<HostView>, Failure> {
    let effort = Effort::from_key(&effort).ok_or_else(|| {
        fail(cc_models::ModelsError::NoSuchEffort {
            key: effort.clone(),
        })
    })?;
    core.host_call(move |app, rt| {
        app.set_model_effort(&host_id, &model, effort)
            .map_err(fail)?;
        let reports = rt.block_on(app.hosts_as_known()).map_err(fail)?;
        Ok(reports.into_iter().map(host_view).collect())
    })
    .await
}

/// Unpins a role, so it is routed by measurement again, and lists the hosts again.
pub async fn clear_role_pin(core: &Core, role: String) -> Result<Vec<HostView>, Failure> {
    if let Some(decision) = cc_models::DecisionRole::from_key(&role) {
        return core
            .host_call(move |app, rt| {
                app.clear_decision_pin(decision).map_err(fail)?;
                let reports = rt.block_on(app.hosts_as_known()).map_err(fail)?;
                Ok(reports.into_iter().map(host_view).collect())
            })
            .await;
    }
    let role = role_of(&role)?;
    core.host_call(move |app, rt| {
        app.clear_role_pin(role).map_err(fail)?;
        let reports = rt.block_on(app.hosts_as_known()).map_err(fail)?;
        Ok(reports.into_iter().map(host_view).collect())
    })
    .await
}

/// Sets a host's API key from a pasted one or a file chosen before (S423), or removes it with neither
/// (S133), and lists the hosts again.
pub async fn set_host_key(
    core: &Core,
    id: String,
    api_key: Option<String>,
    key_file: Option<u32>,
    keys: &crate::pickers::KeyFiles,
) -> Result<Vec<HostView>, Failure> {
    let api_key = match key_file {
        Some(file) => Some(keys.get(file).map_err(fail)?),
        None => api_key,
    };
    keys.forget();
    core.host_call(move |app, rt| {
        app.set_host_key(&id, api_key.as_deref()).map_err(fail)?;
        let reports = rt.block_on(app.hosts_reading_again(&id)).map_err(fail)?;
        Ok(reports.into_iter().map(host_view).collect())
    })
    .await
}

/// Marks whether a host is trusted with Private projects, and lists the hosts again. A host reached over
/// plain HTTP through the app's own Tailscale connection is trusted only with `agreed`, the person's yes
/// to that connection's warning (S132): without it the warning is the failure, and nothing is changed.
pub async fn set_host_trust(
    core: &Core,
    id: String,
    trusted: bool,
    agreed: bool,
) -> Result<Vec<HostView>, Failure> {
    core.host_call(move |app, rt| {
        rt.block_on(app.set_host_trust(&id, trusted, agreed))
            .map_err(fail)?;
        let reports = rt.block_on(app.hosts_as_known()).map_err(fail)?;
        Ok(reports.into_iter().map(host_view).collect())
    })
    .await
}

/// Adds a model host and measures its models, telling no one how far it is: as the tests add one.
pub async fn add_host(
    core: &Core,
    url: String,
    accept_plain_http: bool,
    api_key: Option<String>,
) -> Result<HostView, Failure> {
    let new = cc_ipc::NewHostView {
        url,
        accept_plain_http,
        api_key,
        key_file: None,
        trust: false,
    };
    let keys = crate::pickers::KeyFiles::default();
    Ok(add_model_host(core, new, &keys, |_| {}).await?.host)
}

/// Adds a model host in one step (S423): its address, its key, pasted or from a file chosen before, and
/// the person's trust, then its models measured, each measure told as it starts. Plain HTTP beyond a
/// private network needs the person's yes. It runs on a thread of its own, so nothing else in the window
/// waits the minutes a chat model takes.
pub async fn add_model_host(
    core: &Core,
    new: cc_ipc::NewHostView,
    keys: &crate::pickers::KeyFiles,
    send: impl Fn(cc_ipc::HostStepView) + Send + 'static,
) -> Result<cc_ipc::AddedHostView, Failure> {
    let api_key = match new.key_file {
        Some(id) => Some(keys.get(id).map_err(fail)?),
        None => new.api_key,
    };
    let added = on_its_own_thread(core, move |app, rt| {
        let host = cc_app::NewHost {
            url: &new.url,
            accept_plain_http: new.accept_plain_http,
            api_key: api_key.as_deref(),
            trust: new.trust,
        };
        rt.block_on(app.add_new_host(host, |step| send(host_step(step))))
            .map_err(fail)
    })
    .await?;
    keys.forget();
    Ok(cc_ipc::AddedHostView {
        host: host_view(added.host),
        trust_asks: added.trust_asks,
    })
}

/// A step of adding or measuring a host, in the window's words.
fn host_step(step: cc_app::HostStep<'_>) -> cc_ipc::HostStepView {
    use cc_app::ready::model_name;
    let uncounted = |words: String| cc_ipc::HostStepView {
        words,
        done: 0,
        total: 0,
    };
    match step {
        cc_app::HostStep::Found { models, .. } => uncounted(match models {
            1 => "It answered, with 1 model.".to_string(),
            n => format!("It answered, with {n} models."),
        }),
        cc_app::HostStep::Measuring { model } => {
            uncounted(format!("Testing {}", model_name(model)))
        }
        cc_app::HostStep::Part { model, what } => {
            let all = cc_models::Measure::ALL;
            let at = all.iter().position(|m| *m == what).unwrap_or_default();
            cc_ipc::HostStepView {
                words: format!("Measuring {}: {}", model_name(model), what.words()),
                done: u32::try_from(at).unwrap_or_default(),
                total: u32::try_from(all.len()).unwrap_or_default(),
            }
        }
    }
}

/// Runs `f` on a thread and runtime of its own, over a twin of the app with connections of its own, so
/// the minutes it takes hold up neither the core nor the hosts' other commands.
async fn on_its_own_thread<T: Send + 'static>(
    core: &Core,
    f: impl FnOnce(&App, &tokio::runtime::Runtime) -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    let twin = core
        .host_call(|app, _| app.twin_with_own_connections().map_err(fail))
        .await?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let done = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| fail(crate::core::CoreError::NoRuntime(e.to_string())))
            .and_then(|rt| f(&twin, &rt));
        let _ = tx.send(done);
    });
    rx.await
        .map_err(|_| Failure::from(crate::core::CoreError::Gone.entry()))?
}

/// Measures each chat model on a saved host again, as adding it did, and returns the host: for a
/// model whose measurement failed (the host was busy, say). A model that fails again says why.
pub async fn remeasure_host(
    core: &Core,
    id: String,
    send: impl Fn(cc_ipc::HostStepView) + Send + 'static,
) -> Result<HostView, Failure> {
    let report = on_its_own_thread(core, move |app, rt| {
        rt.block_on(app.remeasure_host(&id, |step| send(host_step(step))))
            .map_err(fail)
    })
    .await?;
    Ok(host_view(report))
}

/// Removes a model host with its key, its measurements and the roles pinned to it (S423), and lists the
/// hosts again. The models on it are untouched.
pub async fn remove_host(core: &Core, id: String) -> Result<Vec<HostView>, Failure> {
    core.host_call(move |app, rt| {
        app.remove_host(&id).map_err(fail)?;
        let reports = rt.block_on(app.hosts_as_known()).map_err(fail)?;
        Ok(reports.into_iter().map(host_view).collect())
    })
    .await
}

/// Whether the app can work, from what it keeps (S422): no host is asked.
pub async fn readiness(core: &Core) -> Result<cc_ipc::ReadinessView, Failure> {
    core.host_call(|app, rt| {
        let r = rt.block_on(app.readiness()).map_err(fail)?;
        Ok(cc_ipc::ReadinessView {
            ready: r.ready,
            lines: r
                .lines
                .into_iter()
                .map(|l| cc_ipc::ReadyLineView {
                    name: l.name,
                    ready: l.ready,
                    optional: l.optional,
                    words: l.words,
                })
                .collect(),
            private: r.private,
        })
    })
    .await
}

/// Asks each job's model on its host, never from a saved reply (S424).
pub async fn check_models(core: &Core) -> Result<cc_ipc::CheckedModelsView, Failure> {
    let checked = on_its_own_thread(core, |app, rt| {
        rt.block_on(app.check_models_in_words()).map_err(fail)
    })
    .await?;
    let line = |l: cc_app::check::CheckedLine| cc_ipc::CheckedLineView {
        name: l.name,
        passed: l.passed,
        words: l.words,
    };
    Ok(cc_ipc::CheckedModelsView {
        lines: checked.lines.into_iter().map(line).collect(),
        private: line(checked.private),
    })
}

/// A server's key in a file chosen in the system's dialog (S423): the core reads it and keeps the key,
/// and the window gets only the file's name. `None` on Cancel.
pub async fn pick_key_file(
    pickers: Arc<dyn crate::pickers::Pickers>,
    keys: &crate::pickers::KeyFiles,
) -> Result<Option<cc_ipc::KeyFileView>, Failure> {
    let Some(path) = dialog(pickers, |p| {
        p.key_file("Choose the file that holds the key")
    })
    .await?
    else {
        return Ok(None);
    };
    let id = keys.read(&path).map_err(fail)?;
    Ok(Some(cc_ipc::KeyFileView {
        id,
        name: crate::pickers::name_of(&path),
    }))
}

/// Each document's path in the project's folder, by its id: a citation's title.
fn titles(store: &ProjectStore) -> Result<HashMap<String, String>, Failure> {
    Ok(cc_ingest::documents(store)
        .map_err(fail)?
        .into_iter()
        .map(|d| (d.id, d.path))
        .collect())
}

/// Each document's parsed text, read once, for naming where its spans are.
type ParsedDocs = HashMap<String, Option<cc_ingest::Parsed>>;

fn citations(
    store: &ProjectStore,
    graph: &Graph<'_>,
    titles: &HashMap<String, String>,
    docs: &mut ParsedDocs,
    ids: &[String],
) -> Result<Vec<CitationView>, Failure> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(graph
        .evidence(&EvidenceOf::Ids(ids.to_vec()))
        .map_err(fail)?
        .into_iter()
        .map(|e| {
            let parsed = docs
                .entry(e.doc_id.clone())
                .or_insert_with(|| cc_ingest::parsed(store, &e.doc_id).ok().flatten());
            CitationView {
                title: titles.get(&e.doc_id).cloned(),
                place: parsed
                    .as_ref()
                    .and_then(|p| cc_ingest::place(p, e.start, e.end)),
                doc: e.doc_id,
                start: u32::try_from(e.start).unwrap_or(u32::MAX),
                end: u32::try_from(e.end).unwrap_or(u32::MAX),
                snippet: e.snippet,
                number: None,
                found: None,
            }
        })
        .collect())
}

/// Part of a project's graph, up to `limit` nodes: around a node (it and what touches it), or else the
/// best-connected nodes, so a folder with few dated events still shows its structure. Every edge among
/// the nodes it holds comes with it, each with its reason and the spans behind it.
pub async fn graph_slice(
    core: &Core,
    project: String,
    around: Option<String>,
    limit: u32,
) -> Result<GraphSlice, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        let graph = Graph::new(&store).map_err(fail)?;
        let titles = titles(&store)?;
        let mut docs = ParsedDocs::new();
        let limit = limit.clamp(1, MAX_SLICE) as usize;
        let picked = match &around {
            Some(id) => {
                let seed = NodeId::from_stored(id.clone());
                let near = graph.neighbourhood(&seed, &[], limit).map_err(fail)?;
                graph
                    .node(&seed)
                    .map_err(fail)?
                    .into_iter()
                    .chain(near.items.into_iter().map(|nb| nb.node))
                    .collect()
            }
            None => graph.best_connected(limit).map_err(fail)?.items,
        };
        let drawn = graph.drawn_ids().map_err(fail)?;
        let mut nodes: BTreeMap<String, GraphNodeView> = BTreeMap::new();
        for n in picked {
            if nodes.len() >= limit {
                break;
            }
            let id = n.id.to_string();
            nodes.entry(id.clone()).or_insert(GraphNodeView {
                drawn: Some(drawn.contains(&id)),
                id,
                label: n.name,
                kind: n.kind,
                date: n.occurred_at,
            });
        }
        let ids: Vec<NodeId> = nodes.keys().cloned().map(NodeId::from_stored).collect();
        let mut edges: BTreeMap<String, GraphEdgeView> = BTreeMap::new();
        for e in graph.edges_among(&ids).map_err(fail)? {
            let view = edge_view(&store, &graph, &titles, &mut docs, e)?;
            edges.insert(view.id.clone(), view);
        }
        Ok(GraphSlice {
            nodes: nodes.into_values().collect(),
            edges: edges.into_values().collect(),
        })
    })
    .await
}

/// What changed in a project's graph after `since`, a number of the graph's record of changes (S292),
/// read on the views' own connection so a running map never makes it wait. With no number it hands only
/// the newest one: where a view that draws what is stored starts watching from. With one it hands what
/// was stored and what was taken back after it, netted by the graph, over at most
/// [`cc_graph::GROWTH_READ`] changes; from 0 that replays the graph in the order it was written. A link
/// comes without its evidence: this read opens no document and walks only the record.
pub async fn graph_growth(
    core: &Core,
    project: String,
    since: Option<u32>,
) -> Result<GraphGrowth, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        let graph = Graph::new(&store).map_err(fail)?;
        let Some(since) = since else {
            return Ok(GraphGrowth {
                nodes: Vec::new(),
                edges: Vec::new(),
                gone_nodes: Vec::new(),
                gone_edges: Vec::new(),
                newest: graph.newest_change().map_err(fail)?,
                more: false,
                restart: false,
                hidden: graph.not_drawn().map_err(fail)?,
            });
        };
        let grown = graph.growth(since, cc_graph::GROWTH_READ).map_err(fail)?;
        Ok(GraphGrowth {
            nodes: grown
                .nodes
                .into_iter()
                .map(|n| GraphNodeView {
                    id: n.id.to_string(),
                    label: n.name,
                    kind: n.kind,
                    date: n.occurred_at,
                    drawn: Some(true),
                })
                .collect(),
            edges: grown
                .edges
                .into_iter()
                .map(|e| GraphEdgeView {
                    id: format!("{}|{}|{}", e.from, e.kind, e.to),
                    from: e.from.to_string(),
                    to: e.to.to_string(),
                    kind: e.kind,
                    reason: e.reason,
                    evidence: Vec::new(),
                })
                .collect(),
            gone_nodes: grown.gone_nodes.iter().map(NodeId::to_string).collect(),
            gone_edges: grown
                .gone_edges
                .iter()
                .map(|(from, kind, to)| format!("{from}|{kind}|{to}"))
                .collect(),
            newest: grown.newest,
            more: grown.more,
            restart: grown.restart,
            hidden: grown.hidden,
        })
    })
    .await
}

/// A link of the map as a view draws it, keyed `from|TYPE|to`, with its reason and the spans behind it.
fn edge_view(
    store: &ProjectStore,
    graph: &Graph<'_>,
    titles: &HashMap<String, String>,
    docs: &mut ParsedDocs,
    e: cc_graph::Edge,
) -> Result<GraphEdgeView, Failure> {
    let evidence = citations(store, graph, titles, docs, &e.evidence_ids)?;
    Ok(GraphEdgeView {
        id: format!("{}|{}|{}", e.from, e.kind, e.to),
        from: e.from.to_string(),
        to: e.to.to_string(),
        kind: e.kind,
        reason: e.reason.as_str().to_string(),
        evidence,
    })
}

/// The work view of a project's graph (S061): the newest runs' steps, actions, approvals, decisions and
/// outcomes, each edge with its reason, a step with its number in its turn's step list, and the things
/// and links in the map the steps used, drawn even where the map's own slice leaves them out.
pub async fn work_graph(core: &Core, project: String) -> Result<cc_ipc::WorkGraphView, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        let view = cc_app::work_view(&store, cc_app::WORK_VIEW_RUNS).map_err(fail)?;
        let graph = Graph::new(&store).map_err(fail)?;
        let titles = titles(&store)?;
        let mut docs = ParsedDocs::new();
        let mut links = Vec::new();
        for e in view.links {
            links.push(edge_view(&store, &graph, &titles, &mut docs, e)?);
        }
        Ok(cc_ipc::WorkGraphView {
            nodes: view
                .nodes
                .into_iter()
                .map(|n| cc_ipc::WorkNodeView {
                    id: n.id.to_string(),
                    run: n.run,
                    kind: n.kind.key().to_string(),
                    words: n.words,
                    reason: n.reason.as_str().to_string(),
                    step: match n.kind {
                        cc_graph::WorkKind::Step => {
                            n.props["step"].as_u64().and_then(|s| u32::try_from(s).ok())
                        }
                        _ => None,
                    },
                })
                .collect(),
            edges: view
                .edges
                .into_iter()
                .enumerate()
                .map(|(i, e)| cc_ipc::WorkEdgeView {
                    id: format!("{}-{i}", e.edge.from),
                    from: e.edge.from.to_string(),
                    to: match &e.edge.to {
                        cc_graph::WorkTarget::Work(id) => Some(id.to_string()),
                        _ => e.in_map,
                    },
                    link: e.edge.link.key().to_string(),
                    far: e.far,
                    reason: e.edge.reason.as_str().to_string(),
                })
                .collect(),
            used: GraphSlice {
                nodes: view
                    .things
                    .into_iter()
                    .map(|n| GraphNodeView {
                        id: n.id.to_string(),
                        label: n.name,
                        kind: n.kind,
                        date: n.occurred_at,
                        drawn: None,
                    })
                    .collect(),
                edges: links,
            },
            runs_left_out: u32::try_from(view.runs_left_out).unwrap_or(u32::MAX),
        })
    })
    .await
}

/// A project the window has just made keeps its Wiki as a folder in its Working Folder from the
/// start (ADR 0121, S336), before its first map, so a `wiki` folder already there is taken as the
/// Wiki and never mapped as documents. Making the project never fails for it: what the folder could
/// not be is said in the Wiki's view.
fn start_wiki_folder(app: &cc_app::App, project: &str) {
    if let Ok(store) = app.person().open_project(project, app.holder()) {
        let _ = cc_app::wiki_folder::start(&store);
    }
}

fn wiki_folder_view(f: cc_app::wiki_folder::WikiFolder) -> cc_ipc::WikiFolderView {
    cc_ipc::WikiFolderView {
        folder: f.folder.map(|p| p.display().to_string()),
        words: f.words,
        notes: f.notes.into_iter().map(|n| n.why).collect(),
        changed: f.read.changed(),
    }
}

/// Opening a project's Wiki (ADR 0121, S336): its pages are kept as files in a `wiki` folder in its
/// Working Folder from then on, and its index is brought up to that folder, so a page changed, added
/// or removed in another editor is listed as it stands. Says where the folder is and what the person
/// should know about its files.
pub async fn wiki_folder(core: &Core, project: String) -> Result<cc_ipc::WikiFolderView, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        cc_app::wiki_folder::start(&store)
            .map(wiki_folder_view)
            .map_err(fail)
    })
    .await
}

/// The project's Wiki as folders of pages, each marked when out of date: first the Reference of each
/// module the project has switched on (S055), from the person's file, its front page first; then the
/// project's own folders.
pub async fn codex_tree(core: &Core, project: String) -> Result<CodexTree, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        let mut tree = Vec::new();
        let reference = cc_codex::Reference::new(reader.person()).map_err(fail)?;
        let listed = reference.list().map_err(fail)?;
        for module in cc_app::modules::active(&store).map_err(fail)? {
            let dir = cc_codex::reference_dir(&module);
            let front = format!("{dir}index.md");
            let mut pages: Vec<CodexEntryView> = listed
                .iter()
                .filter(|p| p.path.starts_with(&dir))
                .map(|p| CodexEntryView {
                    path: p.path.clone(),
                    title: p.title.clone(),
                    stale: false,
                    pages: Vec::new(),
                    folder: false,
                })
                .collect();
            pages.sort_by_key(|p| p.path != front);
            if !pages.is_empty() {
                tree.push(CodexFolderView {
                    name: format!("Reference: {module}"),
                    pages,
                });
            }
        }
        let pages = Codex::new(&store).map_err(fail)?.list().map_err(fail)?;
        let mut folders: BTreeMap<String, Vec<CodexEntryView>> = BTreeMap::new();
        let mut own = Vec::new();
        for p in pages {
            let folder = cc_codex::tree_folder(&p.path).to_string();
            let theirs = !cc_codex::app_writes(&p.path);
            let entry = CodexEntryView {
                path: p.path,
                title: p.title,
                stale: p.stale.is_some(),
                pages: Vec::new(),
                folder: false,
            };
            if theirs {
                own.push(entry);
            } else {
                folders.entry(folder).or_default().push(entry);
            }
        }
        // The person's own pages stand as they keep them, a page's folder under the page (S439).
        let own = own.into_iter().map(|p| (place_of(&p.path), p)).collect();
        for entry in in_folders("", own) {
            if entry.folder {
                folders.entry(entry.path).or_default().extend(entry.pages);
            } else {
                let top = cc_codex::tree_folder(&entry.path).to_string();
                folders.entry(top).or_default().push(entry);
            }
        }
        // Each document where its file is, not in the order of the documents' ids.
        if let Some(docs) = folders.get_mut(cc_codex::DOCUMENTS_FOLDER) {
            *docs = documents_in_folders(std::mem::take(docs));
        }
        // The front page the living wiki writes leads the pages at the Wiki's top, and the Wiki
        // opens on it (S062).
        let mut front = None;
        if let Some(top) = folders.get_mut("Pages") {
            top.sort_by_cached_key(|p| {
                (
                    p.path != cc_codex::WIKI_OVERVIEW_PATH,
                    p.path.to_lowercase(),
                )
            });
            front = top
                .first()
                .filter(|p| p.path == cc_codex::WIKI_OVERVIEW_PATH)
                .map(|p| p.path.clone());
        }
        tree.extend(
            folders
                .into_iter()
                .map(|(name, pages)| CodexFolderView { name, pages }),
        );
        Ok(CodexTree {
            folders: tree,
            front,
        })
    })
    .await
}

/// Pages as folders hold them (S439), each given with where it stands, its folders first: a page with
/// the pages of the folder beside it under it, and a folder with no page of its own as an entry that
/// opens none, named `at` and its place. In the order of their names, whatever is under them.
fn in_folders(at: &str, pages: Vec<(Vec<String>, CodexEntryView)>) -> Vec<CodexEntryView> {
    type Here = (Vec<CodexEntryView>, Vec<(Vec<String>, CodexEntryView)>);
    let mut here: BTreeMap<(String, String), Here> = BTreeMap::new();
    for (mut place, page) in pages {
        let name = if place.is_empty() {
            page.title.clone()
        } else {
            place.remove(0)
        };
        let (own, under) = here.entry((name.to_lowercase(), name)).or_default();
        if place.is_empty() {
            own.push(page);
        } else {
            under.push((place, page));
        }
    }
    let mut out = Vec::new();
    for ((_, name), (own, under)) in here {
        let path = format!("{at}{name}");
        let mut under = in_folders(&format!("{path}/"), under);
        if own.is_empty() {
            out.push(CodexEntryView {
                path,
                title: name,
                stale: false,
                pages: under,
                folder: true,
            });
            continue;
        }
        for mut page in own {
            page.pages.append(&mut under);
            out.push(page);
        }
    }
    out
}

/// Where a page of the person's own stands: its path, without the `.md` a page's folder leaves out.
fn place_of(path: &str) -> Vec<String> {
    let path = path.strip_suffix(".md").unwrap_or(path);
    path.split('/').map(str::to_string).collect()
}

/// The documents' pages, in the folders the documents are in (S439): each document by its file's name,
/// opening its source page, with its other pages under it.
fn documents_in_folders(mut pages: Vec<CodexEntryView>) -> Vec<CodexEntryView> {
    documents_by_name(&mut pages);
    let mut placed: Vec<(Vec<String>, CodexEntryView)> = Vec::new();
    // The document whose pages are being gathered: its folder in the Wiki and its own path.
    let mut of: Option<(String, String)> = None;
    for mut page in pages {
        if let Some(dir) = page.path.strip_suffix("source.md") {
            of = Some((dir.to_string(), page.title.clone()));
            let place: Vec<String> = page.title.split('/').map(str::to_string).collect();
            page.title = place.last().cloned().unwrap_or_default();
            placed.push((place, page));
            continue;
        }
        match (&of, placed.last_mut()) {
            (Some((dir, name)), Some((_, source))) if page.path.starts_with(dir.as_str()) => {
                if let Some(short) = page.title.strip_suffix(&format!(" of {name}")) {
                    page.title = short.to_string();
                }
                source.pages.push(page);
            }
            _ => placed.push((vec![page.title.clone()], page)),
        }
    }
    in_folders(&format!("{}/", cc_codex::DOCUMENTS_FOLDER), placed)
}

/// The documents' pages of the Wiki's tree in the order of the documents' names (each named as its
/// source page is titled), a document's source page before its other pages.
fn documents_by_name(pages: &mut [CodexEntryView]) {
    let dir = |path: &str| {
        path.rsplit_once('/')
            .map_or(path, |(dir, _)| dir)
            .to_string()
    };
    let source = |path: &str| path.ends_with("/source.md");
    let names: BTreeMap<String, String> = pages
        .iter()
        .filter(|p| source(&p.path))
        .map(|p| (dir(&p.path), p.title.to_lowercase()))
        .collect();
    pages.sort_by_cached_key(|p| {
        let at = dir(&p.path);
        let name = names
            .get(&at)
            .cloned()
            .unwrap_or_else(|| p.title.to_lowercase());
        (name, at, !source(&p.path), p.path.clone())
    });
}

fn block(b: Block) -> CodexBlock {
    match b {
        Block::Heading { level, text } => CodexBlock::Heading { level, text },
        Block::Paragraph { text } => CodexBlock::Paragraph { text },
        Block::ListItem { text } => CodexBlock::ListItem { text },
        Block::Quote { text } => CodexBlock::Quote { text },
        Block::Code { text } => CodexBlock::Code { text },
        Block::Diagram { kind, source } => CodexBlock::Diagram {
            language: kind,
            source,
        },
    }
}

/// The Wiki pages search finds for `query`, best first (S062).
pub async fn codex_search(
    core: &Core,
    project: String,
    query: String,
) -> Result<Vec<cc_ipc::CodexHitView>, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        Ok(Codex::new(&store)
            .map_err(fail)?
            .search(&query, 20)
            .map_err(fail)?
            .into_iter()
            .map(|h| cc_ipc::CodexHitView {
                path: h.path,
                title: h.title,
                snippet: h.snippet,
            })
            .collect())
    })
    .await
}

/// One Wiki page, its body as typed blocks, why it is out of date when it is, and the person's
/// annotations beside it.
pub async fn codex_page(
    core: &Core,
    project: String,
    path: String,
) -> Result<CodexPageView, Failure> {
    core.read(move |reader| page_view(reader, &project, &path))
        .await
}

/// The Wiki page of a graph node's thing, as the living wiki lays it out from the map now (S062):
/// none when the thing has no page of its own, as only the best-connected do, or when the wiki has
/// not been written since.
pub async fn codex_node_page(
    core: &Core,
    project: String,
    node: String,
) -> Result<Option<CodexPageView>, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        let plan = cc_codex::plan_wiki(&cc_codex::gather_wiki(&store).map_err(fail)?);
        let Some(path) = plan.entity_page(&cc_graph::NodeId::from_stored(node)) else {
            return Ok(None);
        };
        if Codex::new(&store)
            .map_err(fail)?
            .page(path)
            .map_err(fail)?
            .is_none()
        {
            return Ok(None);
        }
        page_view(reader, &project, path).map(Some)
    })
    .await
}

/// Who an annotation made in the window is by: the person, on their own desktop (ADR 0078).
const ANNOTATION_AUTHOR: &str = "You";

/// Keeps the person's typed act beside a Wiki page, without editing the page, and returns the page
/// as it now reads (S057).
pub async fn annotate_codex_page(
    core: &Core,
    project: String,
    path: String,
    act: CodexAct,
    text: String,
) -> Result<CodexPageView, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        Codex::new(&store)
            .and_then(|c| c.up_to(reader.person()))
            .map_err(fail)?
            .at(cc_app::utc_now_iso())
            .annotate(&path, None, codex_act(act), ANNOTATION_AUTHOR, &text)
            .map_err(fail)?;
        page_view(reader, &project, &path)
    })
    .await
}

/// A page of the person's as its file holds it, to edit in the Wiki's view (S216). A page the app
/// writes from the map is refused, saying why.
pub async fn wiki_page_source(
    core: &Core,
    project: String,
    path: String,
) -> Result<cc_ipc::WikiSourceView, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        let source = cc_app::wiki_pages::source(&store, &path).map_err(fail)?;
        Ok(cc_ipc::WikiSourceView {
            path: source.path,
            text: source.text,
        })
    })
    .await
}

/// New page (S216): the person's own page, written as a file in the Wiki's folder and returned as it
/// now reads. No title, no text, or a name already there is refused, and nothing is written.
pub async fn write_wiki_page(
    core: &Core,
    project: String,
    title: String,
    text: String,
) -> Result<CodexPageView, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        let path = cc_app::wiki_pages::write_new(&store, &title, &text).map_err(fail)?;
        drop(store);
        page_view(reader, &project, &path)
    })
    .await
}

/// Save (S216): the person's page takes the text as its file's whole text, and is returned as it now
/// reads. A save that fails changes nothing, and the view keeps what was typed.
pub async fn save_wiki_page(
    core: &Core,
    project: String,
    path: String,
    text: String,
) -> Result<CodexPageView, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        cc_app::wiki_pages::save(&store, &path, &text).map_err(fail)?;
        drop(store);
        page_view(reader, &project, &path)
    })
    .await
}

fn codex_act(act: CodexAct) -> Act {
    match act {
        CodexAct::Confirm => Act::Confirm,
        CodexAct::Dispute => Act::Dispute,
        CodexAct::Explain => Act::Explain,
        CodexAct::Exclude => Act::Exclude,
        CodexAct::Note => Act::Note,
    }
}

fn act_view(act: Act) -> CodexAct {
    match act {
        Act::Confirm => CodexAct::Confirm,
        Act::Dispute => CodexAct::Dispute,
        Act::Explain => CodexAct::Explain,
        Act::Exclude => CodexAct::Exclude,
        Act::Note => CodexAct::Note,
    }
}

/// One Wiki page as the window reads it.
fn page_view(reader: &Reader, project: &str, path: &str) -> Result<CodexPageView, Failure> {
    let store = open(reader, project)?;
    // A Reference path reads the person's file (S055).
    let page = Codex::new(&store)
        .and_then(|c| c.up_to(reader.person()))
        .map_err(fail)?
        .page(path)
        .map_err(fail)?
        .ok_or_else(|| fail(CommandError::NoSuchPage(path.to_string())))?;
    let some = |s: String| if s.trim().is_empty() { None } else { Some(s) };
    // A page of the person's own is offered for editing (S216).
    let yours = Codex::new(&store)
        .and_then(|c| c.is_the_persons(path))
        .map_err(fail)?;
    Ok(CodexPageView {
        yours,
        blocks: cc_codex::blocks(&page.body_md)
            .into_iter()
            .map(block)
            .collect(),
        path: page.path,
        title: page.title,
        body_md: page.body_md,
        written_by_run: some(page.written_by_run),
        as_of: page.written_at,
        description: some(page.description),
        stale: page.stale,
        annotations: page
            .annotations
            .into_iter()
            .map(|a| CodexAnnotationView {
                act: act_view(a.act),
                author: a.author,
                text: a.text,
                at: a.at,
                target: a.target,
            })
            .collect(),
    })
}

/// The modules that can run here, each saying whether the project has it on (S139).
fn module_views(
    modules: &cc_app::modules::Modules,
    store: &ProjectStore,
) -> Result<Vec<ModuleView>, Failure> {
    let on = cc_app::modules::active(store).map_err(fail)?;
    let primary = cc_app::modules::primary(store).map_err(fail)?;
    Ok(modules
        .available()
        .map_err(fail)?
        .into_iter()
        .map(|m| ModuleView {
            on: on.contains(&m.name),
            primary: primary.as_deref() == Some(m.name.as_str()),
            name: m.name,
            title: m.title,
            about: m.about,
            kinds: m.kinds,
        })
        .collect())
}

/// Every module, for Settings › Add-ons (S116, S117): those the app carries and those the person added
/// to the data folder, read again now; each loads, is installed but off with why, or was refused by the
/// validator with every problem it found.
pub async fn add_on_modules(core: &Core) -> Result<Vec<AddOnModuleView>, Failure> {
    core.read(|reader| {
        Ok(reader
            .modules()
            .listing()
            .into_iter()
            .map(|m| AddOnModuleView {
                name: m.name,
                title: m.title,
                about: m.about,
                version: m.version,
                tier: m.tier,
                kinds: m.kinds,
                refused: m.refused,
                off: m.off,
                added: m.added,
            })
            .collect())
    })
    .await
}

/// The modules a project may switch on, and which it has (S139).
pub async fn project_modules(core: &Core, project: String) -> Result<Vec<ModuleView>, Failure> {
    core.read(move |reader| module_views(reader.modules(), &open(reader, &project)?))
        .await
}

/// Switches a module on or off for a project, and lists the modules again. The next map reads every
/// document again under the project's new ontology (its extraction version changes).
pub async fn set_project_module(
    core: &Core,
    project: String,
    name: String,
    on: bool,
) -> Result<Vec<ModuleView>, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        app.modules().set(&store, &name, on).map_err(fail)?;
        module_views(app.modules(), &store)
    })
    .await
}

/// Makes a module the project's Main pack, switching it on when it is not; the one before stays on as
/// Also used (S118). Lists the modules again.
pub async fn set_main_module(
    core: &Core,
    project: String,
    name: String,
) -> Result<Vec<ModuleView>, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        app.modules().set_primary(&store, &name).map_err(fail)?;
        module_views(app.modules(), &store)
    })
    .await
}

fn suggestion_view(s: &cc_app::modules::Suggestion) -> cc_ipc::ModuleSuggestionView {
    use cc_app::modules::Suggestion;
    let (kind, modules) = match s {
        Suggestion::Nothing => ("nothing", Vec::new()),
        Suggestion::Offer { modules, adds } => (
            if *adds { "adds" } else { "offer" },
            modules
                .iter()
                .map(|m| cc_ipc::OfferedModuleView {
                    name: m.name.clone(),
                    title: m.title.clone(),
                    about: m.about.clone(),
                })
                .collect(),
        ),
        Suggestion::NoneFits => ("none-fits", Vec::new()),
        Suggestion::Cannot { .. } => ("cannot", Vec::new()),
    };
    cc_ipc::ModuleSuggestionView {
        kind: kind.to_string(),
        words: s.words(),
        modules,
    }
}

/// What the project's suggestion card shows now (S118), read beside any long job; nothing is asked.
pub async fn module_suggestion(
    core: &Core,
    project: String,
) -> Result<cc_ipc::ModuleSuggestionView, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        cc_app::modules::suggestion(reader.modules(), &store)
            .map(|s| suggestion_view(&s))
            .map_err(fail)
    })
    .await
}

/// Asks System One which packs fit the project's files, when files have arrived since it was last
/// asked, and gives the card (S118). Nothing is switched on.
pub async fn suggest_modules(
    core: &Core,
    project: String,
) -> Result<cc_ipc::ModuleSuggestionView, Failure> {
    core.call(move |app, rt| {
        let entry = entry_of(app, &project)?;
        rt.block_on(app.suggest_modules(&entry.id))
            .map(|s| suggestion_view(&s))
            .map_err(fail)
    })
    .await
}

/// Accepts packs from the suggestion card (S118): the best accepted becomes the Main pack when the
/// project has none, the rest Also used; any other on the card is declined and never offered again.
/// Lists the modules again.
pub async fn accept_modules(
    core: &Core,
    project: String,
    names: Vec<String>,
) -> Result<Vec<ModuleView>, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        cc_app::modules::accept(app.modules(), &store, &names).map_err(fail)?;
        module_views(app.modules(), &store)
    })
    .await
}

/// A project's perspectives as the picker shows them, with the rest of the person's library.
fn angles_view(
    app: &cc_app::App,
    held: Vec<cc_app::angles::ProjectAngle>,
) -> Result<cc_ipc::ProjectAnglesView, Failure> {
    let library = cc_app::angles::library(app.modules(), app.person()).map_err(fail)?;
    let view =
        |a: &cc_app::angles::AngleCopy, default: bool, off: Option<String>| cc_ipc::AngleView {
            id: a.id.clone(),
            handle: a.handle.clone(),
            name: a.name.clone(),
            module: a.module.clone(),
            default,
            off,
        };
    Ok(cc_ipc::ProjectAnglesView {
        library: library
            .iter()
            .filter(|l| !held.iter().any(|h| h.angle.id == l.id))
            .map(|l| view(l, false, None))
            .collect(),
        held: held
            .iter()
            .map(|h| view(&h.angle, h.default, h.off.clone()))
            .collect(),
        cap: cc_app::angles::ANGLE_CAP as u32,
    })
}

/// A project's perspectives and the rest of the person's library (S119), for the composer's picker.
pub async fn project_angles(
    core: &Core,
    project: String,
) -> Result<cc_ipc::ProjectAnglesView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        let held = cc_app::angles::project_angles(app.modules(), &store).map_err(fail)?;
        angles_view(app, held)
    })
    .await
}

/// Takes a perspective from the library into the project (S119). With the project holding its cap
/// and no `out` named, it is refused in words naming those held, so the window asks which one goes;
/// `out` named, that one goes.
pub async fn swap_angle(
    core: &Core,
    project: String,
    id: String,
    out: Option<String>,
) -> Result<cc_ipc::ProjectAnglesView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        let held =
            cc_app::angles::swap_in(app.modules(), app.person(), &store, &id, out.as_deref())
                .map_err(fail)?;
        angles_view(app, held)
    })
    .await
}

/// A document type as the window shows it (S120).
fn document_type_view(
    t: &cc_app::doc_types::DocumentType,
    update: bool,
) -> cc_ipc::DocumentTypeView {
    use cc_app::doc_types::TemplateKind;
    cc_ipc::DocumentTypeView {
        id: t.id.clone(),
        name: t.name.clone(),
        module: t.module.clone(),
        recognise: t.recognise.clone(),
        fields: t
            .fields
            .iter()
            .map(|f| cc_ipc::TypeFieldView {
                name: f.name.clone(),
                kind: f.kind.word(),
                required: f.required,
            })
            .collect(),
        summary: t.summary.clone(),
        sensitivity: t.sensitivity.map(|s| s.words().to_string()),
        sources: t.sources.key().to_string(),
        marking: t.marking.key().to_string(),
        template: t.template.as_ref().map(|tp| tp.name.clone()),
        writes: t
            .template
            .as_ref()
            .and_then(|tp| tp.kind())
            .map(|k| match k {
                TemplateKind::Word => "word".to_string(),
                TemplateKind::PowerPoint => "powerpoint".to_string(),
            }),
        update,
    }
}

/// A project's document types, the rest of the person's library and each document's type (S120).
fn document_types_view(
    app: &cc_app::App,
    store: &cc_store::ProjectStore,
) -> Result<cc_ipc::DocumentTypesView, Failure> {
    use cc_app::doc_types as dt;
    let held = dt::project_types(app.modules(), app.person(), store).map_err(fail)?;
    let library = dt::library(app.modules(), app.person()).map_err(fail)?;
    let documents = dt::types_of(store).map_err(fail)?;
    Ok(cc_ipc::DocumentTypesView {
        library: library
            .iter()
            .filter(|l| !held.iter().any(|h| h.doc_type.id == l.id))
            .map(|l| document_type_view(l, false))
            .collect(),
        held: held
            .iter()
            .map(|h| document_type_view(&h.doc_type, h.update))
            .collect(),
        documents: documents
            .iter()
            .map(|d| cc_ipc::DocumentTypeOfView {
                document: d.document.clone(),
                suggested: d.detected.clone(),
                chosen: d.chosen.clone(),
                type_id: d.type_id().map(str::to_string),
                too_long: d.too_long,
            })
            .collect(),
    })
}

/// A project's document types and the rest of the person's library, with each document's type (S120).
pub async fn document_types(
    core: &Core,
    project: String,
) -> Result<cc_ipc::DocumentTypesView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        document_types_view(app, &store)
    })
    .await
}

/// Copies a type from the person's library into the project, its template with it; one the project
/// holds takes its library entry's changes, "Review the changes" (S120).
pub async fn take_document_type(
    core: &Core,
    project: String,
    id: String,
) -> Result<cc_ipc::DocumentTypesView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        cc_app::doc_types::take_in(app.modules(), app.person(), &store, &id).map_err(fail)?;
        document_types_view(app, &store)
    })
    .await
}

/// The person's choice of a document's type, which outranks System One's suggestion; none takes the
/// choice back (S120).
pub async fn choose_document_type(
    core: &Core,
    project: String,
    document: String,
    type_id: Option<String>,
) -> Result<cc_ipc::DocumentTypesView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        cc_app::doc_types::choose(&store, &document, type_id.as_deref()).map_err(fail)?;
        document_types_view(app, &store)
    })
    .await
}

/// Declines the suggestion card (S118): each pack on it is remembered as declined and never offered to
/// the project again. Gives the card, now empty.
pub async fn decline_modules(
    core: &Core,
    project: String,
) -> Result<cc_ipc::ModuleSuggestionView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        cc_app::modules::decline(&store).map_err(fail)?;
        cc_app::modules::suggestion(app.modules(), &store)
            .map(|s| suggestion_view(&s))
            .map_err(fail)
    })
    .await
}

/// What Memory says of every lesson (S099, S105), by the person's own settings of the harness: with
/// lesson writing off, as it is until it is measured to help, the app's runs neither write nor read
/// one, and the curator, which runs before a run reads its project's lessons, retires none (S103).
/// And what a setting other than automatic means for the wins shared across projects.
fn memory_note(settings: &cc_app::HarnessSettings) -> String {
    let mut note = match settings.lessons {
        false => "Lesson writing is off until it is measured to help, so the app's questions write no lesson and read none. It is yours to turn on in Settings, under Harness. A lesson listed here was written while it was on, or by a run of the harness command, and while lesson writing is off none is retired for want of use.",
        true => "Lesson writing is on, in Settings under Harness: after an answer a review may write one lesson, and a project's questions read the lessons it keeps, unless the project turned it off for itself.",
    }
    .to_string();
    match settings.promotion {
        cc_app::PromotionMode::Automatic => {}
        cc_app::PromotionMode::AskFirst => note.push_str(
            " Promotion to your level is set to ask you first, which is not built yet: until it is, no win is shared and no question works by one shared before.",
        ),
        cc_app::PromotionMode::Off => note.push_str(
            " Promotion to your level is off: no win is shared, and no question works by one shared before.",
        ),
    }
    note
}

/// One of the harness's settings as a view (S105): `settings` are those in force here, `floor` the
/// person's own when this is a project's, which a project's choices are held to, and `own` whether
/// the project holds a value of its own.
fn harness_setting_view(
    gate: cc_app::HarnessGate,
    settings: &cc_app::HarnessSettings,
    floor: Option<&cc_app::HarnessSettings>,
    own: bool,
) -> cc_ipc::HarnessSettingView {
    // A value a project may choose: one at least as tight as the person's.
    let offered = |value: &str| match floor {
        None => true,
        Some(floor) => floor
            .with(gate, value)
            .is_ok_and(|with| with.tightness(gate) >= floor.tightness(gate)),
    };
    let (choices, min, max, unit) = match gate.shape() {
        cc_app::HarnessShape::Choice(choices) => (
            choices
                .iter()
                .filter(|(value, _)| offered(value))
                .map(|(value, words)| cc_ipc::HarnessChoiceView {
                    value: (*value).to_string(),
                    words: (*words).to_string(),
                })
                .collect(),
            None,
            None,
            None,
        ),
        cc_app::HarnessShape::Number { min, max, unit } => {
            let theirs = floor.and_then(|f| f.value(gate).parse::<u32>().ok());
            // Which way the gate tightens is the gate's own, whatever the person's value: at its
            // most or its least, the person's value is still offered with all that is tighter.
            let more_is_tighter = floor.is_some_and(|f| {
                let at = |n: u32| {
                    f.with(gate, &n.to_string())
                        .map(|with| with.tightness(gate))
                };
                matches!((at(min), at(max)), (Ok(least), Ok(most)) if most > least)
            });
            let (min, max) = match theirs {
                Some(theirs) if more_is_tighter => (theirs, max),
                Some(theirs) => (min, theirs),
                None => (min, max),
            };
            (Vec::new(), Some(min), Some(max), Some(unit.1.to_string()))
        }
    };
    cc_ipc::HarnessSettingView {
        key: gate.key().to_string(),
        label: gate.label().to_string(),
        note: gate.note().to_string(),
        value: settings.value(gate),
        words: settings.words(gate),
        default_words: cc_app::HarnessSettings::default().words(gate),
        choices,
        min,
        max,
        unit,
        risk: settings.risk(gate).map(str::to_string),
        inherited: floor.map(|f| f.words(gate)),
        own,
    }
}

/// How many of the newest changes to the person's settings Settings › Harness lists.
const SETTING_CHANGES_LISTED: usize = 5;

fn person_harness_view(person: &PersonStore) -> Result<cc_ipc::HarnessSettingsView, Failure> {
    let settings = cc_app::harness_settings_in(person).map_err(fail)?;
    Ok(cc_ipc::HarnessSettingsView {
        settings: cc_app::HarnessGate::ALL
            .into_iter()
            .map(|gate| harness_setting_view(gate, &settings, None, false))
            .collect(),
        note: "Every gate on what the harness learns and shares is yours to set. A change steers the next question, never one under way, and is kept in a ledger, its newest changes below. A project can tighten any of these for itself, in its own settings. None of them reaches the citation contract, the checking of claims or the approval rules.".to_string(),
        changes: cc_app::harness_changes_in(person)
            .map_err(fail)?
            .iter()
            .take(SETTING_CHANGES_LISTED)
            .map(|c| format!("{} {}", c.day, c.words()))
            .collect(),
    })
}

fn project_harness_view(harness: &cc_app::ProjectHarness) -> cc_ipc::HarnessSettingsView {
    cc_ipc::HarnessSettingsView {
        settings: cc_app::HarnessGate::ALL
            .into_iter()
            .map(|gate| {
                harness_setting_view(
                    gate,
                    &harness.effective,
                    Some(&harness.person),
                    harness.own.contains_key(&gate),
                )
            })
            .collect(),
        note: "This project can tighten any of the harness's settings for itself, never loosen one. A change steers its next question, never one under way, and is kept in its ledger, listed in Memory, where it can be undone.".to_string(),
        changes: Vec::new(),
    }
}

/// The harness's settings (S105): the person's own, for Settings › Harness, or one project's, for its
/// settings, each gate with its default and the value in force.
pub async fn harness_settings(
    core: &Core,
    project: Option<String>,
) -> Result<cc_ipc::HarnessSettingsView, Failure> {
    core.read(move |reader| match project {
        None => person_harness_view(reader.person()),
        Some(project) => {
            let store = open(reader, &project)?;
            cc_app::project_harness_in(reader.person(), &store)
                .map(|h| project_harness_view(&h))
                .map_err(fail)
        }
    })
    .await
}

/// Sets one of the harness's settings (S105), and gives them as they now stand. With no project it
/// is the person's own, for every project, and no value puts its default back. With a project it is
/// that project's own value, refused in words when it would loosen the person's, and no value clears
/// it, so the project follows the person's again. The change is kept in the ledger of the file it is
/// in and steers the next question.
pub async fn set_harness_setting(
    core: &Core,
    project: Option<String>,
    key: String,
    value: Option<String>,
) -> Result<cc_ipc::HarnessSettingsView, Failure> {
    core.read(move |reader| match project {
        None => {
            let value = match (value, cc_app::HarnessGate::of(key.trim())) {
                (Some(value), _) => value,
                (None, Some(gate)) => cc_app::HarnessSettings::default().value(gate),
                (None, None) => String::new(),
            };
            cc_app::set_harness_setting_in(reader.person(), &key, &value).map_err(fail)?;
            person_harness_view(reader.person())
        }
        Some(project) => {
            let store = open(reader, &project)?;
            cc_app::tighten_harness_in(reader.person(), &store, &key, value.as_deref())
                .map(|h| project_harness_view(&h))
                .map_err(fail)
        }
    })
    .await
}

fn lesson_view(
    held: cc_app::HeldLesson,
    archived: bool,
    curator: &cc_app::Curator,
) -> cc_ipc::LessonView {
    let l = held.lesson;
    let standing = match (archived, l.quarantined, held.waiting) {
        (true, _, _) => "Archived: no run reads it. Pin it to bring it back.".to_string(),
        (false, true, false) => {
            "Waiting for your review. It steers nothing until you keep it.".to_string()
        }
        (false, true, true) => {
            "Waiting for your review, and past this project's cap. It steers nothing until you keep it and there is room.".to_string()
        }
        (false, false, true) => {
            "Waiting: this project's lessons are full, and nothing was cut to fit it.".to_string()
        }
        (false, false, false) if held.stale => format!(
            "Kept, and stale: no supported answer was planned with it for {} days. It still steers, and is archived at {} unless you pin it.",
            curator.stale_days, curator.archive_days
        ),
        (false, false, false) => "Kept.".to_string(),
    };
    let standing = match held.pinned {
        true => format!("{standing} Pinned: it is never retired for want of use."),
        false => standing,
    };
    let source = l.source_words();
    let mut chars = source.chars();
    let source = match chars.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
        None => source,
    };
    cc_ipc::LessonView {
        confidence: l.confidence.key().to_string(),
        quarantined: l.quarantined,
        source,
        standing,
        pinned: held.pinned,
        id: l.id,
        cue: l.cue,
        lesson: l.lesson,
    }
}

/// How many of a project's newest writes Memory lists first; the rest are counted, and listed when the
/// person asks ([`earlier_changes`]).
const CHANGES_LISTED: usize = 20;

fn change_view(change: cc_app::LedgerChange) -> cc_ipc::ChangeView {
    cc_ipc::ChangeView {
        words: change.words,
        can_undo: change.can_undo,
        id: change.entry.id,
        day: change.entry.day,
    }
}

/// The harness a project works by, when it adopted one (S102): the version, when and on what
/// evidence, and what Go back restores.
fn adopted_view(versions: &[cc_app::HarnessVersion]) -> Option<cc_ipc::AdoptedView> {
    let v = versions
        .iter()
        .find(|v| v.state == cc_app::HarnessVersionState::Current)?;
    let paths: Vec<&str> = v.edit.changes.keys().map(String::as_str).collect();
    let day = v.at.split(' ').next().unwrap_or(&v.at);
    Some(cc_ipc::AdoptedView {
        words: format!(
            "This project works by version {} of its harness, adopted on {day}: {}'s change to {}, chosen blind among {} answers with the first answer in the pool.",
            v.number,
            v.evidence.editor.words(),
            paths.join(", "),
            v.evidence.pool
        ),
        back: match v.previous {
            Some(n) => format!("Go back restores version {n}."),
            None => "Go back returns this project to the harness it inherits.".to_string(),
        },
    })
}

/// A win shared across the person's projects, or one that was (S102): what it is, the wins it rests
/// on and in which projects, and, once it is no longer shared, why and the run that showed harm.
fn shared_view(p: cc_app::Promotion, projects: &[ProjectEntry]) -> cc_ipc::SharedWinView {
    let name_of = |id: &str| {
        projects
            .iter()
            .find(|e| e.id == id)
            .map_or_else(|| "a project since deleted".to_string(), |e| e.name.clone())
    };
    let mut names: Vec<String> = Vec::new();
    for w in &p.wins {
        let name = name_of(&w.project);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let count = |n: usize, one: &str, many: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    let measured = format!(
        "measured in {} across {} ({})",
        count(p.wins.len(), "win", "wins"),
        count(cc_app::projects_of(&p.wins), "project", "projects"),
        names.join(", ")
    );
    let day = p.at.split(' ').next().unwrap_or(&p.at);
    let promoted = p.state == cc_app::PromotionState::Promoted;
    let words = match promoted {
        true => format!(
            "Shared with every project since {day}: how {}, {measured}.",
            p.form.words()
        ),
        false => format!("No longer shared: how {}, {measured}.", p.form.words()),
    };
    let why = (!promoted).then(|| {
        let why = p.why.clone().unwrap_or_default();
        match &p.harm {
            Some(harm) => format!(
                "{why} The run that showed it: {} in {}.",
                harm.run,
                name_of(&harm.project)
            ),
            None => why,
        }
    });
    cc_ipc::SharedWinView {
        id: p.id.to_string(),
        state: p.state.key().to_string(),
        words,
        why,
    }
}

/// Memory's list (S100, S102, S103): each project that holds a lesson, works by an adopted harness or
/// has a write in its ledger, the lessons waiting for review first in each, then those archived and
/// the ledger's newest writes, each saying whether it can be undone; then the wins shared across
/// projects. A project that
/// cannot be opened just now, or whose lessons cannot be read, is listed saying why, since it may hold
/// some: one project's fault never hides the others'.
fn memory_view(
    person: &PersonStore,
    projects: Vec<ProjectEntry>,
    open: impl Fn(&str) -> std::result::Result<ProjectStore, StoreError>,
) -> Result<cc_ipc::MemoryView, Failure> {
    let shared = cc_app::promotions_in(person)
        .map_err(fail)?
        .into_iter()
        .map(|p| shared_view(p, &projects))
        .collect();
    // The person's settings of the harness (S105): what Memory says of lesson writing and of the
    // wins shared, and with each project's own, the days its curator keeps.
    let settings = cc_app::harness_settings_in(person).map_err(fail)?;
    let mut listed = Vec::new();
    for p in projects {
        let read = match open(&p.id) {
            Ok(store) => cc_app::lessons_in(&store)
                .and_then(|lessons| {
                    Ok((
                        lessons,
                        cc_app::harness_versions_in(&store)?,
                        cc_app::changes_in(&store)?,
                        cc_app::project_harness_in(person, &store)?
                            .effective
                            .curator,
                    ))
                })
                .map_err(|e| fail(e).message),
            Err(StoreError::ProjectInUse { holder }) => Err(format!("Open in {holder}.")),
            Err(other) => Err(other.entry().message),
        };
        let mut view = cc_ipc::ProjectLessonsView {
            project: p.id,
            name: p.name,
            lessons: Vec::new(),
            usage: String::new(),
            unavailable: None,
            adopted: None,
            archived: Vec::new(),
            changes: Vec::new(),
            earlier_changes: 0,
            can_start_fresh: false,
        };
        match read {
            Ok((lessons, versions, changes, curator)) => {
                view.adopted = adopted_view(&versions);
                // A project that learned nothing is not listed. One that started fresh is: its
                // ledger holds the write that undoes it.
                if lessons.held.is_empty()
                    && lessons.archived.is_empty()
                    && view.adopted.is_none()
                    && changes.is_empty()
                {
                    continue;
                }
                view.can_start_fresh = !lessons.held.is_empty()
                    || versions
                        .iter()
                        .any(|v| v.state != cc_app::HarnessVersionState::SetAside);
                view.lessons = lessons
                    .held
                    .into_iter()
                    .map(|held| lesson_view(held, false, &curator))
                    .collect();
                view.archived = lessons
                    .archived
                    .into_iter()
                    .map(|held| lesson_view(held, true, &curator))
                    .collect();
                view.usage = lessons.usage;
                view.earlier_changes =
                    u32::try_from(changes.len().saturating_sub(CHANGES_LISTED)).unwrap_or(u32::MAX);
                view.changes = changes
                    .into_iter()
                    .take(CHANGES_LISTED)
                    .map(change_view)
                    .collect();
            }
            Err(why) => view.unavailable = Some(why),
        }
        listed.push(view);
    }
    Ok(cc_ipc::MemoryView {
        note: memory_note(&settings),
        projects: listed,
        shared,
    })
}

/// The lessons the person's projects hold, for Memory's "From your projects" (S100): those learned
/// beside untrusted text first, waiting for review. With them, the harness each project adopted and
/// the wins shared across projects (S102).
pub async fn lessons(core: &Core) -> Result<cc_ipc::MemoryView, Failure> {
    core.read(|reader| {
        memory_view(reader.person(), reader.projects()?, |id| {
            reader.open_project(id)
        })
    })
    .await
}

/// The person's review of a quarantined lesson (S100): kept, the project's runs may read it; discarded,
/// it is set aside and never written again. Gives Memory's list as it now stands.
pub async fn review_lesson(
    core: &Core,
    project: String,
    id: String,
    keep: bool,
) -> Result<cc_ipc::MemoryView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        cc_app::review_lesson(&store, &id, keep).map_err(fail)?;
        drop(store);
        memory_view(app.person(), app.projects().map_err(fail)?, |id| {
            app.person().open_project(id, app.holder())
        })
    })
    .await
}

/// Go back (S102): the project's adopted harness returns to the version before, or to what the project
/// inherits when there is none, and its next question runs on that. Gives Memory's list as it now
/// stands.
pub async fn go_back(core: &Core, project: String) -> Result<cc_ipc::MemoryView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        app.go_back(&entry).map_err(fail)?;
        memory_view(app.person(), app.projects().map_err(fail)?, |id| {
            app.person().open_project(id, app.holder())
        })
    })
    .await
}

/// The person's profile as About you shows it (S104): each typed field with what it holds and may
/// hold, their own sentences, and how it stands, every word the core's.
fn profile_view(state: cc_app::ProfileState) -> cc_ipc::ProfileView {
    let held = state.notes.len();
    cc_ipc::ProfileView {
        learning: state.learning,
        fields: state
            .typed
            .into_iter()
            .map(|(field, value)| cc_ipc::ProfileFieldView {
                key: field.key().to_string(),
                label: field.label().to_string(),
                value: value.map(|v| v.key().to_string()),
                options: field
                    .values()
                    .into_iter()
                    .map(|v| cc_ipc::ProfileOptionView {
                        key: v.key().to_string(),
                        label: v.label().to_string(),
                    })
                    .collect(),
            })
            .collect(),
        notes: state
            .notes
            .into_iter()
            .map(|n| cc_ipc::ProfileNoteView {
                id: u32::try_from(n.id).unwrap_or(u32::MAX),
                text: n.text,
            })
            .collect(),
        note: match state.learning {
            true => "How you like work done, remembered from what you say in a chat: never from what your documents say, and nothing from a Private project. Each thing remembered is shown in the thread with Undo, and steers answers from your next question on.".into(),
            false => "Paused: nothing new is remembered from what you say. What is listed here still steers answers, and is yours to change or remove.".into(),
        },
        room: format!(
            "{held} of {} preferences kept in your own words.",
            cc_app::PROFILE_NOTES_CAP
        ),
    }
}

/// The person's profile, for Memory's About you (S104).
pub async fn profile(core: &Core) -> Result<cc_ipc::ProfileView, Failure> {
    core.call(move |app, _| app.profile().map(profile_view).map_err(fail))
        .await
}

/// The person's own choice of a typed preference, or of none (S104), and the profile as it now stands.
pub async fn set_preference(
    core: &Core,
    field: String,
    value: Option<String>,
) -> Result<cc_ipc::ProfileView, Failure> {
    core.call(move |app, _| {
        app.set_preference(&field, value.as_deref())
            .map(profile_view)
            .map_err(fail)
    })
    .await
}

/// Removes one of the person's own sentences from their profile (S104), and gives it as it now stands.
pub async fn forget_preference(core: &Core, id: u32) -> Result<cc_ipc::ProfileView, Failure> {
    core.call(move |app, _| {
        app.forget_preference(i64::from(id))
            .map(profile_view)
            .map_err(fail)
    })
    .await
}

/// Keep learning, on or off (S104): off, nothing new is remembered from what the person says.
pub async fn keep_learning(core: &Core, on: bool) -> Result<cc_ipc::ProfileView, Failure> {
    core.call(move |app, _| app.keep_learning(on).map(profile_view).map_err(fail))
        .await
}

/// Undoes one thing a turn taught the profile, on its own (S104): from the next question it steers
/// nothing. Gives the profile as it now stands.
pub async fn undo_remembered(core: &Core, id: u32) -> Result<cc_ipc::ProfileView, Failure> {
    core.call(move |app, _| {
        app.undo_remembered(i64::from(id)).map_err(fail)?;
        app.profile().map(profile_view).map_err(fail)
    })
    .await
}

/// Pins a lesson, or unpins it (S103): pinned, the curator never retires it, and an archived one comes
/// back as it stood. Gives Memory's list as it now stands.
pub async fn pin_lesson(
    core: &Core,
    project: String,
    id: String,
    pinned: bool,
) -> Result<cc_ipc::MemoryView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let store = app
            .person()
            .open_project(&entry.id, app.holder())
            .map_err(fail)?;
        cc_app::pin_lesson(&store, &id, pinned).map_err(fail)?;
        drop(store);
        memory_view(app.person(), app.projects().map_err(fail)?, |id| {
            app.person().open_project(id, app.holder())
        })
    })
    .await
}

/// Start fresh (S103): every lesson of the project is archived and its adopted harness set aside, in
/// one write the person can undo; its next question is planned as if it had learned nothing. Gives
/// Memory's list as it now stands.
pub async fn start_fresh(core: &Core, project: String) -> Result<cc_ipc::MemoryView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        app.start_fresh(&entry).map_err(fail)?;
        memory_view(app.person(), app.projects().map_err(fail)?, |id| {
            app.person().open_project(id, app.holder())
        })
    })
    .await
}

/// Undoes one write of a project's ledger on its own (S103): what it changed is put back as it was,
/// and refused, with nothing changed, when it has been changed again since. Gives Memory's list as it
/// now stands.
pub async fn undo_change(
    core: &Core,
    project: String,
    id: String,
) -> Result<cc_ipc::MemoryView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        app.undo(&entry, &id).map_err(fail)?;
        memory_view(app.person(), app.projects().map_err(fail)?, |id| {
            app.person().open_project(id, app.holder())
        })
    })
    .await
}

/// A project's writes beyond the newest that Memory lists first (S103), the newest first, each saying
/// whether it can be undone now: no write of the ledger is out of the person's reach.
pub async fn earlier_changes(
    core: &Core,
    project: String,
) -> Result<Vec<cc_ipc::ChangeView>, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        Ok(cc_app::changes_in(&store)
            .map_err(fail)?
            .into_iter()
            .skip(CHANGES_LISTED)
            .map(change_view)
            .collect())
    })
    .await
}

/// A document's parsed text, which every citation's span counts characters in.
pub async fn document_text(
    core: &Core,
    project: String,
    doc: String,
) -> Result<DocumentText, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        let missing = || fail(CommandError::NoSuchDocument(doc.clone()));
        // A citation from a project this one draws on names it in its id (S158): that project's file
        // is opened to read only, and the document titled under its name. It stays readable after the
        // project is removed from the sources (S157), while the project exists.
        let (store, doc_id, under) = match cc_ingest::unqualify(&doc) {
            (Some(other), id) => {
                let name = reader
                    .projects()?
                    .into_iter()
                    .find(|p| p.id == other)
                    .map(|p| p.name)
                    .ok_or_else(missing)?;
                let theirs = reader.person().open_project_to_read(other).map_err(fail)?;
                (theirs, id.to_string(), Some(name))
            }
            (None, id) => (store, id.to_string(), None),
        };
        let mut listed = cc_ingest::documents(&store)
            .map_err(fail)?
            .into_iter()
            .find(|d| d.id == doc_id)
            .ok_or_else(missing)?;
        if let Some(name) = under {
            listed.path = format!("{name} › {}", listed.path);
        }
        let parsed = cc_ingest::parsed(&store, &doc_id)
            .map_err(fail)?
            .ok_or_else(missing)?;
        let at = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Ok(DocumentText {
            title: listed.path,
            text: parsed.text,
            pages: parsed
                .pages
                .iter()
                .map(|p| cc_ipc::PageMark {
                    number: p.number,
                    start: at(p.start),
                    end: at(p.end),
                })
                .collect(),
        })
    })
    .await
}

/// A project's Word document for the editor (S090): its name and its bytes.
pub async fn word_document(
    core: &Core,
    project: String,
    doc: String,
) -> Result<cc_ipc::WordDocumentView, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        let path = word_path(&store, &doc)?;
        let bytes =
            std::fs::read(&path).map_err(|e| fail(CommandError::FileUnreadable(e.to_string())))?;
        let anchors = word_claims(&bytes);
        Ok(cc_ipc::WordDocumentView {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            bytes,
            claims: anchors,
        })
    })
    .await
}

/// Where a project's Word document is on disk, for opening it in Word (S090).
pub async fn word_file(core: &Core, project: String, doc: String) -> Result<PathBuf, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        word_path(&store, &doc)
    })
    .await
}

/// A font file's name as the editor asks for one: letters, digits, `-`, `_` and `.`, ending `.ttf` or
/// `.otf`, so it can name nothing but a bundled font.
pub fn is_font_name(file: &str) -> bool {
    !file.is_empty()
        && file
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !file.contains("..")
        && (file.ends_with(".ttf") || file.ends_with(".otf"))
}

/// No app opened a file.
pub fn not_opened(path: &std::path::Path) -> Failure {
    fail(CommandError::NotOpened(path.display().to_string()))
}

/// Word did not open a file.
pub fn not_opened_in_word(path: &std::path::Path) -> Failure {
    fail(CommandError::NotOpenedInWord(path.display().to_string()))
}

/// A font file as our fork's fonts package holds it, for a development run: the window is then served
/// by the dev server, the app holds no built window, and the editor asks by the file's plain name.
#[cfg(debug_assertions)]
pub fn dev_font(file: &str) -> Option<Vec<u8>> {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/eigenpal-base/packages/fonts/assets/"
    );
    is_font_name(file)
        .then(|| std::fs::read(std::path::Path::new(dir).join(file)).ok())
        .flatten()
}

/// A font the window asked for that the app does not bundle.
pub fn no_such_font(file: &str) -> Failure {
    fail(CommandError::FileUnreadable(format!(
        "the app bundles no font {file}"
    )))
}

/// The file behind a project's Word document, refusing any other kind.
fn word_path(store: &ProjectStore, doc: &str) -> Result<PathBuf, Failure> {
    let listed = cc_ingest::documents(store)
        .map_err(fail)?
        .into_iter()
        .find(|d| d.id == doc)
        .ok_or_else(|| fail(CommandError::NoSuchDocument(doc.to_string())))?;
    if !listed.path.to_lowercase().ends_with(".docx") {
        return Err(fail(CommandError::NotAWordFile(listed.path)));
    }
    cc_app::folders::file_for(store, &listed.path)
        .map_err(fail)?
        .ok_or_else(|| fail(CommandError::NoSuchDocument(doc.to_string())))
}

/// Where a cited document's file is, in this project or a project it draws on, for Open the file.
pub async fn document_file(core: &Core, project: String, doc: String) -> Result<PathBuf, Failure> {
    core.read(move |reader| file_of(reader, &project, &doc).map(|(_, file)| file))
        .await
}

/// A cited document's file, with the store of the project that holds it: this one, or one it draws on.
fn file_of(reader: &Reader, project: &str, doc: &str) -> Result<(ProjectStore, PathBuf), Failure> {
    let (store, id) = match cc_ingest::unqualify(doc) {
        (None, id) => (open(reader, project)?, id.to_string()),
        (Some(other), id) => (
            reader.person().open_project_to_read(other).map_err(fail)?,
            id.to_string(),
        ),
    };
    let listed = cc_ingest::documents(&store)
        .map_err(fail)?
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| fail(CommandError::NoSuchDocument(doc.to_string())))?;
    // A page read from the web is kept in the project's file, in no folder (S080).
    if listed.fetched.is_some() {
        return Err(fail(CommandError::WebPageHasNoFile(listed.path)));
    }
    let file = cc_app::folders::file_in(&store, &listed.path)
        .map_err(fail)?
        .filter(|f| f.is_file())
        .ok_or_else(|| fail(AppError::DocumentGone(PathBuf::from(&listed.path))))?;
    Ok((store, file))
}

/// The most of a deck's pictures handed to the window at once; those past it are named, not shown.
const DECK_PICTURES_LIMIT: usize = 32 * 1024 * 1024;

/// A deck's slides for the window (S090): each slide's text, pictures, notes and sources, and the slide
/// that holds the passage a citation opened it at (`at`, a character of the deck's parsed text). The
/// deck is in this project or one it draws on; any other kind of file is refused.
pub async fn deck_slides(
    core: &Core,
    project: String,
    doc: String,
    at: Option<u32>,
) -> Result<cc_ipc::DeckSlides, Failure> {
    core.read(move |reader| {
        let (store, file) = file_of(reader, &project, &doc)?;
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !name.to_lowercase().ends_with(".pptx") {
            return Err(fail(CommandError::NotADeck(name)));
        }
        let bytes =
            std::fs::read(&file).map_err(|e| fail(CommandError::FileUnreadable(e.to_string())))?;
        let slides = cc_office::deck_view(&bytes).map_err(fail)?;
        // A source is opened by its id in this project: a deck of a project this one draws on names its
        // sources, with nothing to open.
        let (other, id) = cc_ingest::unqualify(&doc);
        // The cited slide is the page of the deck's parsed text that holds the citation's first character.
        let cited = at.and_then(|at| {
            let at = at as usize;
            cc_ingest::parsed(&store, id)
                .ok()
                .flatten()?
                .pages
                .iter()
                .find(|p| p.start <= at && at < p.end)
                .map(|p| p.number)
        });
        let mut view = deck_slides_view(other.is_none().then_some(&store), name, slides);
        view.cited = cited.filter(|n| view.slides.iter().any(|s| s.number == *n));
        Ok(view)
    })
    .await
}

/// The slides as the window takes them: each picture file once, a picture the window cannot show or
/// that is past the limit named with why, and each claim's sources resolved to `store`'s documents.
fn deck_slides_view(
    store: Option<&ProjectStore>,
    name: String,
    slides: Vec<cc_office::DeckSlide>,
) -> cc_ipc::DeckSlides {
    let mut media: Vec<cc_ipc::DeckMediaView> = Vec::new();
    let mut held = 0usize;
    let slides = slides
        .into_iter()
        .map(|s| {
            let pictures = s
                .pictures
                .into_iter()
                .map(|p| {
                    let shown = matches!(
                        p.media_type.as_str(),
                        "image/png" | "image/jpeg" | "image/gif" | "image/bmp" | "image/webp"
                    );
                    let known = media
                        .iter()
                        .position(|m| m.media_type == p.media_type && m.bytes == p.bytes);
                    let (at, left_out) = if p.bytes.is_empty() {
                        (
                            None,
                            Some("the deck does not hold it, or it is too large to show".into()),
                        )
                    } else if !shown {
                        (
                            None,
                            Some(format!(
                                "the app does not show this kind of picture ({})",
                                p.media_type
                            )),
                        )
                    } else if let Some(at) = known {
                        (Some(at), None)
                    } else if held + p.bytes.len() > DECK_PICTURES_LIMIT {
                        (
                            None,
                            Some("the deck's pictures are too large to show all of them".into()),
                        )
                    } else {
                        held += p.bytes.len();
                        media.push(cc_ipc::DeckMediaView {
                            media_type: p.media_type,
                            bytes: p.bytes,
                        });
                        (Some(media.len() - 1), None)
                    };
                    cc_ipc::SlidePictureView {
                        name: p.name,
                        description: p.description,
                        media: at.map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
                        left_out,
                    }
                })
                .collect();
            let claims = s
                .claims
                .into_iter()
                .map(|c| {
                    let (id, state) = match c.state {
                        cc_office::AnchorState::Standing { id } => (id, "standing"),
                        cc_office::AnchorState::Edited { id } => (id, "edited"),
                        cc_office::AnchorState::Gone { id } => (id, "gone"),
                    };
                    cc_ipc::ClaimStateView {
                        id,
                        state: state.into(),
                        text: c.text,
                        bookmark: String::new(),
                        sources: c.evidence.iter().map(|e| source_view(store, e)).collect(),
                    }
                })
                .collect();
            cc_ipc::SlideView {
                number: s.number,
                hidden: s.hidden,
                title: s.title,
                lines: s.lines,
                notes: s.notes,
                pictures,
                claims,
            }
        })
        .collect();
    cc_ipc::DeckSlides {
        name,
        slides,
        media,
        cited: None,
    }
}

/// A span a claim stands on, as the window opens it: its document found in `store` by its path, or
/// named with nothing to open.
fn source_view(store: Option<&ProjectStore>, e: &cc_office::EvidenceRef) -> cc_ipc::CitationView {
    let doc = store
        .and_then(|s| cc_ingest::document_by_path(s, &e.doc).ok().flatten())
        .map(|d| d.id)
        .unwrap_or_default();
    cc_ipc::CitationView {
        doc,
        start: u32::try_from(e.start).unwrap_or(u32::MAX),
        end: u32::try_from(e.end).unwrap_or(u32::MAX),
        snippet: String::new(),
        title: Some(e.doc.clone()),
        number: None,
        found: None,
        place: None,
    }
}

/// The claims the app anchored in a Word file, each standing, edited or gone, with its words.
fn word_claims(bytes: &[u8]) -> Vec<cc_ipc::ClaimStateView> {
    word_claims_in(None, bytes)
}

/// A Word file's anchored claims, each with its sources resolved to the project's documents when `store`
/// is given, so the margin opens them over the Companion pane (S166); a source not found in it is named,
/// with no document to open.
fn word_claims_in(store: Option<&ProjectStore>, bytes: &[u8]) -> Vec<cc_ipc::ClaimStateView> {
    cc_office::read_anchored_claims(bytes)
        .map(|claims| {
            claims
                .into_iter()
                .map(|c| {
                    let (id, state) = match c.state {
                        cc_office::AnchorState::Standing { id } => (id, "standing"),
                        cc_office::AnchorState::Edited { id } => (id, "edited"),
                        cc_office::AnchorState::Gone { id } => (id, "gone"),
                    };
                    let sources = c.evidence.iter().map(|e| source_view(store, e)).collect();
                    cc_ipc::ClaimStateView {
                        id,
                        state: state.into(),
                        text: c.text,
                        bookmark: c.bookmark,
                        sources,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a save holds, under another party's name, tracked text the file did not hold under their name:
/// the first such author (S084). A change of theirs decided in the editor, or left in pieces by the
/// person's own change beside it, passes (S178).
pub fn their_changes_edited(before: &[u8], after: &[u8]) -> Option<String> {
    cc_app::working::their_changes_edited(before, after)
}

/// Saves the editor's bytes as a new version beside the original (S090), refusing one that wrote into
/// another party's tracked change; returns where it went and its claims read again.
pub async fn save_word_version(
    core: &Core,
    project: String,
    doc: String,
    bytes: Vec<u8>,
) -> Result<cc_ipc::SavedWordView, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        let path = word_path(&store, &doc)?;
        let original =
            std::fs::read(&path).map_err(|e| fail(CommandError::FileUnreadable(e.to_string())))?;
        if cc_office::read_markup(&bytes).is_err() {
            return Err(fail(CommandError::NotAWordFile("The editor's save".into())));
        }
        if let Some(author) = their_changes_edited(&original, &bytes) {
            return Err(fail(CommandError::EditInTheirChange(author)));
        }
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document".into());
        let out = (1..)
            .map(|n| {
                path.with_file_name(if n == 1 {
                    format!("{stem} (edited).docx")
                } else {
                    format!("{stem} (edited {n}).docx")
                })
            })
            .find(|p| !p.exists())
            .unwrap_or_else(|| path.with_file_name(format!("{stem} (edited).docx")));
        std::fs::write(&out, &bytes)
            .map_err(|e| fail(CommandError::FileUnwritten(e.to_string())))?;
        Ok(cc_ipc::SavedWordView {
            file: out.display().to_string(),
            claims: word_claims(&bytes),
        })
    })
    .await
}

/// The Word editor's settings as the person chose them, each at its default until chosen (ADR 0080).
pub async fn editor_settings(core: &Core) -> Result<cc_ipc::EditorSettingsView, Failure> {
    core.read(|reader| read_editor_settings(reader.person()))
        .await
}

fn read_editor_settings(
    person: &cc_store::PersonStore,
) -> Result<cc_ipc::EditorSettingsView, Failure> {
    let on = |key: &str, default: bool| -> Result<bool, Failure> {
        Ok(match person.setting(key).map_err(fail)?.as_deref() {
            Some("on") => true,
            Some("off") => false,
            _ => default,
        })
    };
    let d = crate::EditorSettings::default();
    Ok(cc_ipc::EditorSettingsView {
        pictures: on(EDITOR_PICTURES, d.pictures)?,
        harfbuzz: on(EDITOR_HARFBUZZ, d.harfbuzz)?,
    })
}

const EDITOR_PICTURES: &str = "editor.pictures";
const EDITOR_HARFBUZZ: &str = "editor.harfbuzz";

/// Records the Word editor's settings; the window takes them when it next loads.
pub async fn set_editor_settings(
    core: &Core,
    settings: cc_ipc::EditorSettingsView,
) -> Result<cc_ipc::EditorSettingsView, Failure> {
    core.read(move |reader| {
        let word = |b: bool| if b { "on" } else { "off" };
        let person = reader.person();
        person
            .set_setting(EDITOR_PICTURES, word(settings.pictures))
            .map_err(fail)?;
        person
            .set_setting(EDITOR_HARFBUZZ, word(settings.harfbuzz))
            .map_err(fail)?;
        read_editor_settings(person)
    })
    .await
}

// ---- S079 the search engines the web is researched on ----

fn search_engines_view(listed: cc_app::SearchEngines) -> cc_ipc::SearchEnginesView {
    cc_ipc::SearchEnginesView {
        engines: listed
            .engines
            .into_iter()
            .map(|e| cc_ipc::SearchEngineView {
                id: engine_id(e.engine),
                name: e.name,
                on: e.on,
                runs: e.runs,
                scraped: e.scraped,
                words: e.words,
            })
            .collect(),
        has_brave_key: listed.has_brave_key,
        searxng: listed.searxng,
        key_note: listed.key_note,
    }
}

/// An engine's key, as the window names it.
fn engine_id(engine: cc_app::SearchEngine) -> String {
    serde_json::to_value(engine)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The search engines as Settings shows them: which are on, whether Brave has its key, never the key.
pub async fn search_engines(core: &Core) -> Result<cc_ipc::SearchEnginesView, Failure> {
    core.call(|app, _| app.search_engines().map(search_engines_view).map_err(fail))
        .await
}

/// Switches a search engine on or off, by its key, and lists them again. A scraped engine is refused.
pub async fn set_search_engine(
    core: &Core,
    engine: String,
    on: bool,
) -> Result<cc_ipc::SearchEnginesView, Failure> {
    core.call(move |app, _| {
        let known = serde_json::from_value::<cc_app::SearchEngine>(serde_json::Value::String(
            engine.clone(),
        ))
        .map_err(|_| fail(CommandError::NoSuchSearchEngine(engine)))?;
        app.set_search_engine(known, on)
            .map(search_engines_view)
            .map_err(fail)
    })
    .await
}

/// Sets the address of the SearXNG instance the person runs, or forgets it with none, and lists the
/// engines again.
pub async fn set_searxng(
    core: &Core,
    address: Option<String>,
) -> Result<cc_ipc::SearchEnginesView, Failure> {
    core.call(move |app, _| {
        app.set_searxng(address.as_deref())
            .map(search_engines_view)
            .map_err(fail)
    })
    .await
}

/// Keeps Brave's API key, pasted, in the keychain, or removes it with none, and lists the engines again.
/// The key is never handed back.
pub async fn set_search_key(
    core: &Core,
    api_key: Option<String>,
) -> Result<cc_ipc::SearchEnginesView, Failure> {
    core.call(move |app, _| {
        app.set_search_key(api_key.as_deref())
            .map(search_engines_view)
            .map_err(fail)
    })
    .await
}

// ---- S074 add-ons from pinned sources ----

fn addon_view(given: &str, staged: &cc_app::addons::StagedAddon) -> cc_ipc::AddonView {
    let i = &staged.inspection;
    cc_ipc::AddonView {
        given: given.trim().to_string(),
        source: staged.source.words(),
        name: i.name.clone(),
        what: i.kind.words().to_string(),
        version: i.version.clone(),
        description: i.description.clone(),
        hosts: i.hosts.clone(),
        tools: i
            .tools
            .iter()
            .map(|t| {
                let c = t.class == cc_app::ApprovalClass::C;
                cc_ipc::AddonToolView {
                    name: t.name.clone(),
                    description: t.description.clone(),
                    class: if c { "c" } else { "b" }.into(),
                    asks: if c {
                        "asks every time, in the app's own dialog"
                    } else {
                        "asks every time"
                    }
                    .into(),
                }
            })
            .collect(),
        scripts: i.scripts.clone(),
        files: i.files.clone(),
        not_used: i.not_used.clone(),
        catalogue: i.skill.as_ref().and_then(|s| s.short.clone()),
        offered: i.skill.as_ref().and_then(|s| s.offered.clone()),
        not_honoured: i
            .skill
            .as_ref()
            .map(|s| s.not_honoured.clone())
            .unwrap_or_default(),
        content: i.content.clone(),
    }
}

fn installed_addon_view(r: cc_app::addons::InstalledAddon) -> cc_ipc::InstalledAddonView {
    cc_ipc::InstalledAddonView {
        what: r.kind.words().to_string(),
        name: r.name,
        version: r.version,
        pin: r.pin,
        hosts: r.hosts,
        tools: u32::try_from(r.tools.len()).unwrap_or(u32::MAX),
        files: u32::try_from(r.files).unwrap_or(u32::MAX),
    }
}

/// Reads the add-on a source names, running nothing: what the install dialog shows. An archive at a web
/// address is downloaded through the gateway, and its SHA-256 checked before it is unpacked.
pub async fn inspect_addon(core: &Core, source: String) -> Result<cc_ipc::AddonView, Failure> {
    core.call(move |app, rt| {
        let staged = rt.block_on(app.stage_addon(&source)).map_err(fail)?;
        Ok(addon_view(&source, &staged))
    })
    .await
}

/// Installs the add-on a source names, as the dialog showed it: `content` is the hash of the files shown,
/// and `hosts` those the person approved; `short` is a skill's description for the catalogue where its own
/// is longer (S077). One that changed since is not installed. Lists them all after.
pub async fn install_addon(
    core: &Core,
    source: String,
    content: String,
    hosts: Vec<String>,
    short: Option<String>,
) -> Result<Vec<cc_ipc::InstalledAddonView>, Failure> {
    core.call(move |app, rt| {
        let staged = rt.block_on(app.stage_addon(&source)).map_err(fail)?;
        let approval = cc_app::addons::Approval {
            content,
            hosts,
            short,
        };
        app.install_addon(&staged, &approval).map_err(fail)?;
        Ok(app
            .addons()
            .map_err(fail)?
            .into_iter()
            .map(installed_addon_view)
            .collect())
    })
    .await
}

/// The add-ons installed, each version its own.
pub async fn addons(core: &Core) -> Result<Vec<cc_ipc::InstalledAddonView>, Failure> {
    core.call(|app, _| {
        Ok(app
            .addons()
            .map_err(fail)?
            .into_iter()
            .map(installed_addon_view)
            .collect())
    })
    .await
}

/// The app's own failure to open, as the window shows it.
pub fn open_failure(e: AppError) -> Failure {
    fail(e)
}

#[cfg(test)]
mod tests;

// ---- S018 an in-app model offered, and downloaded only with the person's yes ----

/// Each in-app model on offer: its name, purpose, size and licence, and whether it is here.
pub async fn models_offered(core: &Core) -> Result<Vec<cc_ipc::ModelOfferView>, Failure> {
    core.call(|app, _| Ok(app.models_offered().into_iter().map(offer_view).collect()))
        .await
}

fn offer_view(m: cc_app::ModelOffer) -> cc_ipc::ModelOfferView {
    cc_ipc::ModelOfferView {
        id: m.id,
        name: m.name,
        purpose: m.purpose,
        size: cc_app::size_words(m.size),
        licence: m.licence,
        licence_limits: m.licence_limits,
        here: m.here,
    }
}

/// Downloads an in-app model the person said yes to in the window's offer, through the egress gateway,
/// streaming its megabytes so far; a stop keeps what arrived. The last frame says how it ended.
pub async fn download_model(
    core: &Core,
    job: u32,
    model: String,
    cancel: Arc<AtomicBool>,
    send: impl Fn(JobFrame) -> bool + Send + 'static,
) -> Result<JobFrame, Failure> {
    core.call(move |app, rt| {
        let offer = app
            .models_offered()
            .into_iter()
            .find(|m| m.id == model)
            .ok_or_else(|| fail(AppError::NoSuchModel(model.clone())))?;
        let mb = |bytes: u64| u32::try_from(bytes / 1_000_000).unwrap_or(u32::MAX);
        let total = mb(offer.size).max(1);
        send(JobFrame::Started {
            job,
            words: format!("Downloading {}, in MB", offer.name),
            total,
        });
        let mut each: BTreeMap<String, u64> = BTreeMap::new();
        let mut done = 0;
        let stop = || cancel.load(Ordering::Relaxed);
        let got = rt.block_on(app.download_model(
            &model,
            true,
            |file, bytes, _| {
                each.insert(file.to_string(), bytes);
                done = mb(each.values().sum()).min(total);
                send(JobFrame::Progress { done, total });
            },
            &stop,
        ));
        let last = match got {
            Ok(_) => JobFrame::Finished {
                words: format!("{} is on this computer.", offer.name),
                notes: Vec::new(),
                short: None,
                needs_models: false,
            },
            Err(e) if e.entry().problem == "local-models/stopped" => JobFrame::Stopped {
                done,
                total,
                words: Some(format!(
                    "Stopped with {done} of {total} MB here. What arrived is kept; download again to go on."
                )),
            },
            Err(e) => JobFrame::Failed { failure: fail(e) },
        };
        send(last.clone());
        Ok(last)
    })
    .await
}

// ---- S015 a model pulled onto an Ollama host with the person's yes ----

/// Bytes as whole megabytes, for a pull's progress.
fn whole_mb(bytes: u64) -> u32 {
    u32::try_from(bytes / 1_000_000).unwrap_or(u32::MAX)
}

/// What a model is before it is pulled (S015): its name, size and licence from Ollama's registry, and what the
/// licence limits in plain words. Nothing is pulled.
pub async fn pull_offer(core: &Core, model: String) -> Result<cc_ipc::PullOfferView, Failure> {
    core.call(move |app, rt| {
        let offer = rt.block_on(app.pull_offer(model.trim())).map_err(fail)?;
        Ok(cc_ipc::PullOfferView {
            model: offer.model,
            size: cc_app::size_words(offer.size),
            mb: whole_mb(offer.size).max(1),
            licence: offer.licence.as_deref().map(cc_models::licence_name),
            licence_text: offer.licence,
            licence_limits: offer.limits,
        })
    })
    .await
}

/// Pulls a model the person said yes to onto a saved Ollama host, streaming its megabytes so far against `mb`,
/// the size its offer told them, from the first frame on; a stop keeps what arrived on the host, so pulling
/// again goes on from there. Once it is there the host's models are measured again, the new one with them.
/// The last frame says how it ended.
///
/// The pull runs on a thread of its own, over a twin of the app with connections of its own, so the core's
/// other commands (the tab's state read, Stop all, adding a host) answer while gigabytes arrive.
pub async fn pull_model(
    core: &Core,
    job: u32,
    host: String,
    model: String,
    mb: u32,
    cancel: Arc<AtomicBool>,
    send: impl Fn(JobFrame) -> bool + Send + 'static,
) -> Result<JobFrame, Failure> {
    let model = model.trim().to_string();
    let total = mb.max(1);
    send(JobFrame::Started {
        job,
        words: format!("Pulling {model}, in MB"),
        total,
    });
    let twin = match core
        .call(|app, _| app.twin_with_own_connections().map_err(fail))
        .await
    {
        Ok(twin) => twin,
        Err(failure) => {
            let last = JobFrame::Failed { failure };
            send(last.clone());
            return Ok(last);
        }
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let last = pull_on(&twin, &host, &model, total, &cancel, &send);
        send(last.clone());
        let _ = tx.send(last);
    });
    rx.await
        .map_err(|_| Failure::from(crate::core::CoreError::Gone.entry()))
}

/// The pull itself, on the calling thread with a runtime of its own; its last frame.
fn pull_on(
    app: &App,
    host: &str,
    model: &str,
    total: u32,
    cancel: &AtomicBool,
    send: &impl Fn(JobFrame) -> bool,
) -> JobFrame {
    let stopped = |done: u32| JobFrame::Stopped {
        done,
        total,
        words: Some(format!(
            "Stopped with {done} of {total} MB on the host. What arrived is kept; pull again to go on."
        )),
    };
    let stop = || cancel.load(Ordering::Relaxed);
    // Stopped while it waited for the core: nothing was asked of the host.
    if stop() {
        return stopped(0);
    }
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            return JobFrame::Failed {
                failure: crate::core::CoreError::NoRuntime(e.to_string())
                    .entry()
                    .into(),
            };
        }
    };
    let mut done = 0;
    let got = rt.block_on(app.pull_model(
        host,
        model,
        true,
        |bytes, _| {
            done = whole_mb(bytes).min(total);
            send(JobFrame::Progress { done, total });
        },
        &stop,
    ));
    match got {
        Ok(report) => JobFrame::Finished {
            words: format!(
                "{model} is on {}, measured with the host's other models.",
                report.base_url
            ),
            notes: Vec::new(),
            short: None,
            needs_models: false,
        },
        Err(e) if e.entry().problem == "models/pull-stopped" => stopped(done),
        Err(e) => JobFrame::Failed { failure: fail(e) },
    }
}

// ---- S017 the model worker ----

/// What the person is told about the in-app models this session, for the status bar: that they are off
/// after their worker stopped twice within a minute, or that it runs without its sandbox; none while all is
/// well. Read beside any long job.
pub async fn in_app_models_notice(core: &Core) -> Result<Option<String>, Failure> {
    core.read(|reader| Ok(reader.in_app_models().notice()))
        .await
}

// ---- S063 the macOS sandbox ----

/// What Settings says when the sandbox failed its self-check: add-ons and project commands are installed
/// but off, with why. None while it holds. Checked once a session.
pub async fn sandbox_off(core: &Core) -> Result<Option<String>, Failure> {
    core.read(|reader| Ok(reader.sandbox().off())).await
}

// ---- S019 a project's passages embedded again when its meaning model changes ----

/// What the project's search by meaning cannot reach yet, in words; none when it reaches every passage or
/// the meaning model is not downloaded.
pub async fn meaning_behind(core: &Core, project: String) -> Result<Option<String>, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        app.meaning_behind(&entry).map_err(fail)
    })
    .await
}

/// Embeds the project's passages that wait for the meaning model's vectors, streaming the passages done;
/// a stop keeps what was embedded. The last frame says how it ended.
pub async fn embed_project(
    core: &Core,
    job: u32,
    project: String,
    cancel: Arc<AtomicBool>,
    send: impl Fn(JobFrame) -> bool + Send + 'static,
) -> Result<JobFrame, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let mut started = false;
        let mut total = 0u32;
        let stop = || cancel.load(Ordering::Relaxed);
        let embedded = app.embed_project(
            &entry,
            |done, to_do| {
                let (done, to_do) = (
                    u32::try_from(done).unwrap_or(u32::MAX),
                    u32::try_from(to_do).unwrap_or(u32::MAX),
                );
                total = to_do;
                if !started {
                    started = true;
                    send(JobFrame::Started {
                        job,
                        words: format!("Embedding {}'s passages by meaning", entry.name),
                        total: to_do,
                    });
                }
                send(JobFrame::Progress { done, total: to_do });
            },
            &stop,
        );
        let last = match embedded {
            Ok(Some(r)) if r.stopped => JobFrame::Stopped {
                done: u32::try_from(r.embedded).unwrap_or(u32::MAX),
                total,
                words: Some(format!(
                    "Stopped with {} of {total} passages embedded. They are kept; the rest are embedded next time.",
                    r.embedded
                )),
            },
            Ok(Some(r)) => JobFrame::Finished {
                words: format!(
                    "Search by meaning reaches every passage of {}: {} embedded now.",
                    entry.name, r.embedded
                ),
                notes: Vec::new(),
                short: None,
                needs_models: false,
            },
            Ok(None) => JobFrame::Finished {
                words: "Search by meaning waits for its model: download it in Settings › On this computer.".into(),
                notes: Vec::new(),
                short: None,
                needs_models: false,
            },
            Err(e) => JobFrame::Failed { failure: fail(e) },
        };
        send(last.clone());
        Ok(last)
    })
    .await
}

// ---- S028 a file dropped into the composer becomes one of the project's documents ----

/// Each file of drop `id`, dropped into the composer: copied into the project's Working Folder on the
/// person's yes, then read so the next question can cite it. A line of words for each: what became of it,
/// or why not; a file the person said no to is left out.
pub async fn add_dropped_documents(
    core: &Core,
    pickers: Arc<dyn crate::pickers::Pickers>,
    drops: &crate::pickers::Drops,
    project: String,
    id: u32,
) -> Result<Vec<String>, Failure> {
    let paths = drops.take(id).ok_or_else(|| fail(CommandError::DropGone))?;
    let name = core
        .call({
            let project = project.clone();
            move |app, _| Ok(entry_of(app, &project)?.name)
        })
        .await?;
    let mut said = Vec::new();
    for path in paths {
        if !path.is_dir() {
            let words = format!(
                "Copy {} into {name}'s Working Folder, so it is one of its documents? The original is left as it is.",
                crate::pickers::name_of(&path)
            );
            let yes = dialog(pickers.clone(), move |p| {
                p.ask(
                    "Make it one of the project's documents?",
                    &words,
                    "Copy it in",
                )
            })
            .await?;
            if !yes {
                continue;
            }
        }
        let project = project.clone();
        let line = core
            .call(move |app, _| {
                let entry = entry_of(app, &project)?;
                Ok(match app.add_document(&entry, &path) {
                    Ok(words) => words,
                    Err(e) => fail(e).message,
                })
            })
            .await?;
        said.push(line);
    }
    Ok(said)
}

// ---- S060 how a project's graph is shown, kept by the core ----

const GRAPH_MODES: [&str; 3] = ["2d", "3d", "work"];
const GRAPH_LAYOUTS: [&str; 3] = ["gravity", "sphere", "time"];
/// The view a graph opens in until the person chooses another (ADR 0115).
const GRAPH_MODE_UNCHOSEN: &str = "3d";

/// How the project's graph was last shown: 3D and gravity until chosen.
pub async fn graph_view(core: &Core, project: String) -> Result<cc_ipc::GraphViewChoice, Failure> {
    core.read(move |reader| {
        let kept = reader
            .person()
            .setting(&format!("graph_view:{project}"))
            .map_err(fail)?
            .unwrap_or_default();
        let (mode, layout) = kept
            .split_once(' ')
            .unwrap_or((GRAPH_MODE_UNCHOSEN, "gravity"));
        Ok(cc_ipc::GraphViewChoice {
            mode: if GRAPH_MODES.contains(&mode) {
                mode
            } else {
                GRAPH_MODE_UNCHOSEN
            }
            .into(),
            layout: if GRAPH_LAYOUTS.contains(&layout) {
                layout
            } else {
                "gravity"
            }
            .into(),
        })
    })
    .await
}

/// Keeps how the project's graph is shown; an unknown mode or layout is kept as the default.
pub async fn set_graph_view(
    core: &Core,
    project: String,
    choice: cc_ipc::GraphViewChoice,
) -> Result<(), Failure> {
    core.read(move |reader| {
        let mode = if GRAPH_MODES.contains(&choice.mode.as_str()) {
            choice.mode.as_str()
        } else {
            GRAPH_MODE_UNCHOSEN
        };
        let layout = if GRAPH_LAYOUTS.contains(&choice.layout.as_str()) {
            choice.layout.as_str()
        } else {
            "gravity"
        };
        reader
            .person()
            .set_setting(
                &format!("graph_view:{project}"),
                &format!("{mode} {layout}"),
            )
            .map_err(fail)
    })
    .await
}

// ---- S428 the causes that wait for the person ----

/// The causes System One found that the policy held: each with why it waits and the words it rests on,
/// those still to answer first.
pub async fn causes_to_check(
    core: &Core,
    project: String,
) -> Result<Vec<cc_ipc::CauseToCheckView>, Failure> {
    core.read(move |reader| {
        let store = open(reader, &project)?;
        causes_waiting(&store)
    })
    .await
}

/// Keeps the person's answer to one of them, or takes it back with none; gives the list as it then is.
pub async fn check_cause(
    core: &Core,
    project: String,
    from: String,
    to: String,
    yes: Option<bool>,
) -> Result<Vec<cc_ipc::CauseToCheckView>, Failure> {
    core.call(move |app, _| {
        let store = app.open_project(&project).map_err(fail)?;
        let props = cc_graph::Proposals::open(&store).map_err(fail)?;
        let (from, to) = (
            cc_graph::NodeId::from_stored(&from),
            cc_graph::NodeId::from_stored(&to),
        );
        match yes {
            // A cause that no longer waits (a map answered it meanwhile) changes nothing: the list says so.
            Some(yes) => {
                props.answer(&from, &to, yes).map_err(fail)?;
            }
            None => props.unanswer(&from, &to).map_err(fail)?,
        }
        causes_waiting(&store)
    })
    .await
}

fn causes_waiting(store: &ProjectStore) -> Result<Vec<cc_ipc::CauseToCheckView>, Failure> {
    let titles = titles(store)?;
    let mut docs = ParsedDocs::new();
    Ok(cc_graph::Proposals::open(store)
        .map_err(fail)?
        .to_check()
        .map_err(fail)?
        .into_iter()
        .map(|c| {
            let q = c.quote;
            let parsed = docs
                .entry(q.doc_id.clone())
                .or_insert_with(|| cc_ingest::parsed(store, &q.doc_id).ok().flatten());
            let [(_, cause), (_, effect)] = c.ends;
            cc_ipc::CauseToCheckView {
                from: c.from.to_string(),
                to: c.to.to_string(),
                cause,
                effect,
                why: c.why.to_string(),
                quote: CitationView {
                    title: titles.get(&q.doc_id).cloned(),
                    place: parsed
                        .as_ref()
                        .and_then(|d| cc_ingest::place(d, q.start, q.end)),
                    doc: q.doc_id,
                    start: u32::try_from(q.start).unwrap_or(u32::MAX),
                    end: u32::try_from(q.end).unwrap_or(u32::MAX),
                    snippet: q.snippet,
                    number: None,
                    found: None,
                },
                answer: c.answer,
            }
        })
        .collect())
}

// ---- S070 a change the agent made to a file, undone ----

/// Undoes one change the agent made to a file of a project, by the number its step showed: the file is
/// put back only while it is still exactly what the change left, and the words say why when it is not.
pub async fn undo_file_change(
    core: &Core,
    project: String,
    change: u32,
) -> Result<cc_ipc::UndoneView, Failure> {
    core.call(move |app, _| {
        let undone = app.undo_change(&project, i64::from(change)).map_err(fail)?;
        Ok(cc_ipc::UndoneView {
            restored: undone.restored,
            words: undone.words,
        })
    })
    .await
}

// ---- S086 an answer written as Word into the project's outputs folder ----

/// Writes the answer of `run` as a Word document into the project's outputs folder, on the person's yes in
/// the native dialog (class b); says where it went and what it holds, or nothing on No. With `doc_type`,
/// one of the project's document types, it is built from that type's template (S120).
pub async fn create_document(
    core: &Core,
    pickers: Arc<dyn crate::pickers::Pickers>,
    project: String,
    run: String,
    doc_type: Option<String>,
) -> Result<Option<String>, Failure> {
    let (name, checked) = core
        .call({
            let (project, run) = (project.clone(), run.clone());
            move |app, _| {
                let entry = entry_of(app, &project)?;
                let checked = app.answer_checked(&entry, &run).map_err(fail)?;
                Ok((entry.name, checked))
            }
        })
        .await?;
    // An unchecked kind's text is written with no sources, and the question says so (S204).
    let words = if checked {
        format!(
            "Write this answer as a Word document in {name}'s outputs folder, each claim anchored to its sources?"
        )
    } else {
        format!(
            "Write this as a Word document in {name}'s outputs folder? It is not source-checked, and carries no sources."
        )
    };
    let asked = words.clone();
    if !dialog(pickers, move |p| {
        p.ask("Create a Word document?", &asked, "Create it")
    })
    .await?
    {
        return Ok(None);
    }
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        // The write is kept in the work graph under the person's yes to these words (S029).
        let made = app
            .create_document(
                &entry,
                &run,
                doc_type.as_deref(),
                concat!("Causal Companion ", env!("CARGO_PKG_VERSION")),
                Some(&words),
            )
            .map_err(fail)?;
        let file = made
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(Some(if checked {
            format!(
                "Written to outputs/{file}: {} claims, each anchored to its sources.",
                made.drafted.claims
            )
        } else {
            format!(
                "Written to outputs/{file}. {}: it carries no sources.",
                cc_core::NOT_SOURCE_CHECKED
            )
        }))
    })
    .await
}

fn codex_folder_view(f: cc_app::CodexFolder) -> cc_ipc::WorkspaceFolderView {
    let (state, folder) = match f.choice {
        cc_app::FolderChoice::NotAsked => (cc_ipc::WorkspaceFolderState::NotAsked, None),
        cc_app::FolderChoice::Declined => (cc_ipc::WorkspaceFolderState::Declined, None),
        cc_app::FolderChoice::At(p) => (
            cc_ipc::WorkspaceFolderState::Chosen,
            Some(p.display().to_string()),
        ),
    };
    cc_ipc::WorkspaceFolderView {
        state,
        folder,
        words: f.words,
        notice: f.notice,
        edited: f.edited,
    }
}

/// Where the Wiki is mirrored as plain files, with what this session's mirrors said (S058). Read
/// beside a long job.
pub async fn codex_folder(core: &Core) -> Result<cc_ipc::WorkspaceFolderView, Failure> {
    core.read(|reader| {
        cc_app::codex_folder::folder(reader.person(), reader.mirror_notes())
            .map(codex_folder_view)
            .map_err(fail)
    })
    .await
}

fn organisation_view(person: &cc_store::PersonStore) -> Result<cc_ipc::OrganisationView, Failure> {
    Ok(
        match cc_app::organisation_words_in(person, crate::core::HOLDER).map_err(fail)? {
            Some((name, words)) => cc_ipc::OrganisationView {
                name: Some(name),
                words,
            },
            None => cc_ipc::OrganisationView {
                name: None,
                words: "No folder is chosen. Choose your organisation's folder once, and every project draws on it."
                    .into(),
            },
        },
    )
}

/// The organisation's folder (S288): the one folder every project draws on, as Settings shows it.
pub async fn organisation(core: &Core) -> Result<cc_ipc::OrganisationView, Failure> {
    core.read(|reader| organisation_view(reader.person())).await
}

/// Chooses the organisation's folder in the system's dialog (S288), or with no `choose` stops every
/// project drawing on it. The folder becomes the project that already reads it, or a new one made
/// over it; nothing is mapped here. Cancel in the dialog changes nothing.
pub async fn set_organisation(
    core: &Core,
    pickers: Arc<dyn crate::pickers::Pickers>,
    choose: bool,
) -> Result<cc_ipc::OrganisationView, Failure> {
    let chosen = if choose {
        match dialog(pickers, |p| p.folder("Choose your organisation's folder")).await? {
            Some(path) => Some(path),
            None => return organisation(core).await,
        }
    } else {
        None
    };
    core.call(move |app, _| {
        match &chosen {
            Some(path) => {
                app.set_organisation(path).map_err(fail)?;
            }
            None => {
                app.clear_organisation().map_err(fail)?;
            }
        }
        organisation_view(app.person())
    })
    .await
}

/// The person's answer to where the Wiki is mirrored (S058): with `choose`, the folder is chosen in the
/// system's dialog, proven writable by a probe file and every project mirrored into it, Cancel changing
/// nothing; without, "Not now".
pub async fn set_codex_folder(
    core: &Core,
    pickers: Arc<dyn crate::pickers::Pickers>,
    choose: bool,
) -> Result<cc_ipc::WorkspaceFolderView, Failure> {
    let chosen = if choose {
        match dialog(pickers, |p| p.folder("Choose where the Wiki's folder goes")).await? {
            Some(path) => Some(path),
            None => return codex_folder(core).await,
        }
    } else {
        None
    };
    core.read(move |reader| {
        cc_app::codex_folder::choose(
            reader.person(),
            reader.holder(),
            reader.mirror_notes(),
            chosen.as_deref(),
        )
        .map(codex_folder_view)
        .map_err(fail)
    })
    .await
}

/// Dismisses the notice of a mirror that failed: it is not said again this session (S058).
pub async fn dismiss_codex_folder_notice(
    core: &Core,
) -> Result<cc_ipc::WorkspaceFolderView, Failure> {
    core.read(|reader| {
        reader.mirror_notes().dismiss();
        cc_app::codex_folder::folder(reader.person(), reader.mirror_notes())
            .map(codex_folder_view)
            .map_err(fail)
    })
    .await
}
