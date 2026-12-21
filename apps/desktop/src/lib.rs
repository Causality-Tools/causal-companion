//! The Causal Companion app: the composition root. It wires the crates together and hands the window
//! only the typed commands, events and channels in `cc-ipc` (ADR 0044).

pub mod asking;
pub mod cards;
pub mod checks;
pub mod commands;
pub mod core;
pub mod help;
pub mod jobs;
pub mod keys;
mod look;
pub mod notices;
pub mod pickers;
pub mod questions;
pub mod recovery;
pub mod streaming;
pub mod tasks;
#[cfg(test)]
mod testing;
pub mod updates;

use cc_catalogue::Catalogued;
use cc_ipc::{
    AnswerView, AppInfo, AskResult, Checked, CodexPageView, CodexTree, DocumentText, Failure,
    GraphSlice, HostView, JobFrame, MapFrame, ProjectSummary, TurnFrame,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::Manager;
use tauri::ipc::Channel;
use tauri_specta::{Builder, Event, collect_commands, collect_events};

/// Says what the app is.
#[tauri::command]
#[specta::specta]
fn app_info() -> AppInfo {
    AppInfo {
        name: "Causal Companion".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    }
}

/// The data folder the app opened at launch, if one was found or named.
pub struct DataRoot(pub Option<std::path::PathBuf>);

/// Checks the app can write to the data folder it opened; the window shows what was checked, or the failure.
#[tauri::command]
#[specta::specta]
fn check_data_folder(root: tauri::State<'_, DataRoot>) -> Result<Checked, Failure> {
    let dir = root.0.as_ref().ok_or_else(|| {
        Failure::from(checks::DataFolderError::NoFolder("no data folder was named".into()).entry())
    })?;
    checks::data_folder(dir).map_err(|e| e.entry().into())
}

/// Counts to `to`, a step every tenth of a second, streaming each over `on_frame`: the shape every long job
/// takes. Returns the job's id at once, for `cancel_job`.
#[tauri::command]
#[specta::specta]
fn start_count(
    to: u32,
    on_frame: Channel<JobFrame>,
    state: tauri::State<'_, Arc<jobs::Jobs>>,
) -> u32 {
    let jobs = state.inner().clone();
    let (id, cancel) = jobs.start();
    std::thread::spawn(move || {
        let pace = |_| {
            std::thread::sleep(jobs::STEP_LIMIT);
            Ok(())
        };
        jobs::run(
            id,
            &format!("counting to {to}"),
            to,
            &cancel,
            |f| on_frame.send(f).is_ok(),
            pace,
        );
        jobs.end(id);
    });
    id
}

/// Stops a running job within a second; its channel's last frame says "stopped". False if it had ended.
#[tauri::command]
#[specta::specta]
fn cancel_job(job: u32, state: tauri::State<'_, Arc<jobs::Jobs>>) -> bool {
    state.cancel(job)
}

/// Every project, with its folder and how many documents it holds.
#[tauri::command]
#[specta::specta]
async fn list_projects(core: tauri::State<'_, core::Core>) -> Result<Vec<ProjectSummary>, Failure> {
    commands::list_projects(&core).await
}

/// Makes a project over a folder, given as a full path: Shared, unless `private`.
#[tauri::command]
#[specta::specta]
async fn new_project(
    name: String,
    folder: String,
    is_private: bool,
    draw_on: Vec<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<ProjectSummary, Failure> {
    commands::new_project_drawing_on(&core, name, folder, is_private, draw_on).await
}

/// The projects a project draws on.
#[tauri::command]
#[specta::specta]
async fn project_sources(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::SourceView>, Failure> {
    commands::project_sources(&core, project).await
}

/// A project's folders, the Working Folder marked.
#[tauri::command]
#[specta::specta]
async fn project_folders(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::FolderView>, Failure> {
    commands::project_folders(&core, project).await
}

/// Removes one of a project's folders, or with `working` makes it the Working Folder; returns them.
#[tauri::command]
#[specta::specta]
async fn change_folder(
    project: String,
    path: String,
    working: bool,
    confirmed: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::FolderView>, Failure> {
    commands::change_folder(&core, project, path, working, confirmed).await
}

/// Whether the person chose the dark theme. The windows' own title bars are given it too, as the window
/// asks it on opening: a light title bar stood over the dark window (round 2's look).
#[tauri::command]
#[specta::specta]
async fn theme(app: tauri::AppHandle, core: tauri::State<'_, core::Core>) -> Result<bool, Failure> {
    let dark = commands::theme(&core).await?;
    title_bars(&app, dark);
    Ok(dark)
}

/// Gives every window's title bar the theme the person chose.
fn title_bars(app: &tauri::AppHandle, dark: bool) {
    let theme = if dark {
        tauri::Theme::Dark
    } else {
        tauri::Theme::Light
    };
    for window in app.webview_windows().values() {
        let _ = window.set_theme(Some(theme));
    }
}

/// Keeps the theme the person chose and tells every window.
#[tauri::command]
#[specta::specta]
async fn set_theme(
    dark: bool,
    app: tauri::AppHandle,
    core: tauri::State<'_, core::Core>,
) -> Result<bool, Failure> {
    let dark = commands::set_theme(&core, dark).await?;
    title_bars(&app, dark);
    let _ = ThemeChanged { dark }.emit(&app);
    Ok(dark)
}

/// Settings (⌘,), in a window of its own (S167): opened, or brought to the front.
#[tauri::command]
#[specta::specta]
fn open_settings(app: tauri::AppHandle) -> Result<(), Failure> {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.set_focus();
        return Ok(());
    }
    tauri::WebviewWindowBuilder::new(
        &app,
        "settings",
        tauri::WebviewUrl::App("index.html#settings".into()),
    )
    .title("Settings")
    .inner_size(760.0, 680.0)
    .min_inner_size(560.0, 420.0)
    .on_navigation(|url| is_own_origin(url.as_str()))
    .build()
    .map(|_| ())
    .map_err(|e| commands::not_opened(std::path::Path::new(&format!("Settings ({e})"))))
}

/// The web pages saved into a project.
#[tauri::command]
#[specta::specta]
async fn web_pages(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::WebPageView>, Failure> {
    commands::web_pages(&core, project).await
}

/// "Add a web address…", or with `again` Fetch again after asking.
#[tauri::command]
#[specta::specta]
async fn add_web_address(
    project: String,
    url: String,
    again: bool,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<Vec<cc_ipc::WebPageView>, Failure> {
    commands::add_web_address(&core, pickers.inner().clone(), project, url, again).await
}

/// Stops listing a web page; its file stays.
#[tauri::command]
#[specta::specta]
async fn remove_web_page(
    project: String,
    url: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::WebPageView>, Failure> {
    commands::remove_web_page(&core, project, url).await
}

/// The documents with pages the app couldn't read (S043).
#[tauri::command]
#[specta::specta]
async fn unread_pages(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::UnreadView>, Failure> {
    commands::unread_pages(&core, project).await
}

/// "Try again" on a document with pages the app couldn't read: read again, by OCR (S043).
#[tauri::command]
#[specta::specta]
async fn read_again(
    project: String,
    path: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ReadAgainView, Failure> {
    commands::read_again(&core, project, path).await
}

/// Renames a project.
#[tauri::command]
#[specta::specta]
async fn rename_project(
    project: String,
    name: String,
    core: tauri::State<'_, core::Core>,
) -> Result<ProjectSummary, Failure> {
    commands::rename_project(&core, project, name).await
}

/// "Delete project…": the native dialog naming the project and those that draw on it, Cancel the
/// default; whether it was deleted.
#[tauri::command]
#[specta::specta]
async fn delete_project(
    project: String,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<bool, Failure> {
    commands::delete_project(&core, pickers.inner().clone(), project).await
}

/// "Export…": the project's file under a passphrase, in a new folder where the person says in the
/// system's folder dialog; nothing when they cancel it (S108).
#[tauri::command]
#[specta::specta]
async fn export_project(
    project: String,
    passphrase: String,
    again: String,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<Option<cc_ipc::ProjectExported>, Failure> {
    commands::export_project(&core, pickers.inner().clone(), project, passphrase, again).await
}

/// The system's dialogs, through Tauri's official dialog plugin (S161).
struct TauriPickers(tauri::AppHandle);

impl pickers::Pickers for TauriPickers {
    fn folder(&self, title: &str) -> Option<std::path::PathBuf> {
        use tauri_plugin_dialog::DialogExt;
        self.0
            .dialog()
            .file()
            .set_title(title)
            .blocking_pick_folder()
            .and_then(|p| p.into_path().ok())
    }

    fn word_file(&self, title: &str, at: &std::path::Path) -> Option<std::path::PathBuf> {
        use tauri_plugin_dialog::DialogExt;
        self.0
            .dialog()
            .file()
            .set_title(title)
            .set_directory(at)
            .add_filter("Word document", &["docx"])
            .blocking_pick_file()
            .and_then(|p| p.into_path().ok())
    }

    fn key_file(&self, title: &str) -> Option<std::path::PathBuf> {
        use tauri_plugin_dialog::DialogExt;
        self.0
            .dialog()
            .file()
            .set_title(title)
            .blocking_pick_file()
            .and_then(|p| p.into_path().ok())
    }

    fn backup_warning(&self, name: &str) -> pickers::BackupAnswer {
        use questions::{Choice, ChoiceKind};
        let [make, have, cancel] = pickers::BACKUP_BUTTONS;
        let answer = self.question(
            &pickers::backup_title(name),
            pickers::BACKUP_WORDS,
            vec![
                Choice::of(cancel, ChoiceKind::Plain),
                Choice::of(have, ChoiceKind::Plain),
                Choice::of(make, ChoiceKind::Primary),
            ],
            cancel,
        );
        match answer.as_str() {
            a if a == make => pickers::BackupAnswer::Make,
            a if a == have => pickers::BackupAnswer::Have,
            _ => pickers::BackupAnswer::Cancel,
        }
    }

    fn unsaved(&self, name: &str) -> cc_ipc::UnsavedAnswer {
        use questions::{Choice, ChoiceKind};
        let [save, dont, cancel] = pickers::UNSAVED_BUTTONS;
        let answer = self.question(
            &pickers::unsaved_title(name),
            "Your edits are lost if you don't save them.",
            vec![
                Choice::of(cancel, ChoiceKind::Plain),
                Choice::of(dont, ChoiceKind::Plain),
                Choice::of(save, ChoiceKind::Primary),
            ],
            cancel,
        );
        match answer.as_str() {
            a if a == save => cc_ipc::UnsavedAnswer::Save,
            a if a == dont => cc_ipc::UnsavedAnswer::DontSave,
            _ => cc_ipc::UnsavedAnswer::Cancel,
        }
    }

    fn confirm_delete(&self, title: &str, words: &str) -> bool {
        use questions::{Choice, ChoiceKind};
        // Cancel changes nothing and is Escape's; only the Delete button deletes.
        self.question(
            title,
            words,
            vec![
                Choice::of("Cancel", ChoiceKind::Plain),
                Choice::of("Delete", ChoiceKind::Danger),
            ],
            "Cancel",
        ) == "Delete"
    }

    fn destructive(&self, title: &str, words: &str) -> bool {
        use questions::{Choice, ChoiceKind};
        // "Don't allow" changes nothing and is Escape's; only the Allow button allows (S067, S278).
        let [dont, allow] = cc_app::confirm::BUTTONS;
        self.question(
            title,
            words,
            vec![
                Choice::of(dont, ChoiceKind::Plain),
                Choice::of(allow, ChoiceKind::Danger),
            ],
            dont,
        ) == allow
    }

    fn changes_files(&self, title: &str, words: &str) -> bool {
        use questions::{Choice, ChoiceKind};
        // The same two answers, Escape still "Don't allow"; Allow is an ordinary yes (S353).
        let [dont, allow] = cc_app::confirm::BUTTONS;
        self.question(
            title,
            words,
            vec![
                Choice::of(dont, ChoiceKind::Plain),
                Choice::of(allow, ChoiceKind::Primary),
            ],
            dont,
        ) == allow
    }

    fn ask(&self, title: &str, words: &str, yes: &str) -> bool {
        use questions::{Choice, ChoiceKind};
        self.question(
            title,
            words,
            vec![
                Choice::of("Cancel", ChoiceKind::Plain),
                Choice::of(yes, ChoiceKind::Primary),
            ],
            "Cancel",
        ) == yes
    }
}

impl TauriPickers {
    /// Asks the person in the window (S278): a takeover over the page that waits until it is answered.
    /// The window is brought forward first, so a question is never asked behind it or from the tray.
    fn question(
        &self,
        title: &str,
        words: &str,
        choices: Vec<questions::Choice>,
        cancel: &str,
    ) -> String {
        let Some(questions) = self.0.try_state::<Arc<questions::Questions>>() else {
            return cancel.to_string();
        };
        let questions = questions.inner().clone();
        let app = self.0.clone();
        questions.ask(title, words, choices, cancel, move |asked| {
            show_main(&app);
            let _ = asked.clone().emit(&app);
        })
    }
}

/// The dialogs the commands open, as the app holds them.
type SharedPickers = Arc<dyn pickers::Pickers>;

/// The person's answer to a question the app asked in the window (S278): which question, and which of
/// its choices. False when that question was not waiting or never offered the choice.
#[tauri::command]
#[specta::specta]
async fn answer_question(
    id: u32,
    choice: String,
    questions: tauri::State<'_, Arc<questions::Questions>>,
) -> Result<bool, Failure> {
    Ok(questions.answer(id, &choice))
}

/// The questions waiting for the person, for a window that opens after one was asked (S278).
#[tauri::command]
#[specta::specta]
async fn questions_waiting(
    questions: tauri::State<'_, Arc<questions::Questions>>,
) -> Result<Vec<questions::QuestionAsked>, Failure> {
    Ok(questions.waiting())
}

/// "Add a folder…": the system's folder dialog; the folder chosen is added. Cancel changes nothing.
#[tauri::command]
#[specta::specta]
async fn add_folder(
    project: String,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<Vec<cc_ipc::FolderView>, Failure> {
    commands::add_folder(&core, pickers.inner().clone(), project).await
}

/// The folders of drop `id`, dragged in from the Finder, added to the project.
#[tauri::command]
#[specta::specta]
async fn add_dropped(
    project: String,
    id: u32,
    core: tauri::State<'_, core::Core>,
    drops: tauri::State<'_, Arc<pickers::Drops>>,
) -> Result<cc_ipc::AddedFolders, Failure> {
    commands::add_dropped(&core, &drops, project, id).await
}

/// The files of drop `id`, dropped into the composer, made the project's documents on the person's yes
/// (S028): a line of words for each.
#[tauri::command]
#[specta::specta]
async fn add_dropped_documents(
    project: String,
    id: u32,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
    drops: tauri::State<'_, Arc<pickers::Drops>>,
) -> Result<Vec<String>, Failure> {
    commands::add_dropped_documents(&core, pickers.inner().clone(), &drops, project, id).await
}

/// A project's Working Document, if it has one.
#[tauri::command]
#[specta::specta]
async fn working_document(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Option<cc_ipc::WorkingDocumentView>, Failure> {
    commands::working_document(&core, project).await
}

/// "Choose a Word file…": the file dialog at the Working Folder, then the backup warning.
#[tauri::command]
#[specta::specta]
async fn choose_working_document(
    project: String,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<Option<cc_ipc::WorkingDocumentView>, Failure> {
    commands::choose_working_document(&core, pickers.inner().clone(), project).await
}

/// "Create a new one", blank or with `copy` a copy of a Word file chosen in the dialog.
#[tauri::command]
#[specta::specta]
async fn create_working_document(
    project: String,
    name: String,
    copy: bool,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<Option<cc_ipc::WorkingDocumentView>, Failure> {
    commands::create_working_document(&core, pickers.inner().clone(), project, name, copy).await
}

/// Clears the Working Document; the file stays.
#[tauri::command]
#[specta::specta]
async fn clear_working_document(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<(), Failure> {
    commands::clear_working_document(&core, project).await
}

/// The Working Document opened for the editor, with its stamp and claims.
#[tauri::command]
#[specta::specta]
async fn open_working_document(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::OpenedDocumentView, Failure> {
    commands::open_working_document(&core, project).await
}

/// A draft written from the folder as a new Word document in the Working Folder, made the Working
/// Document and opened at the centre (S222). One that drew on nothing makes none, saying why.
#[tauri::command]
#[specta::specta]
async fn draft_working_document(
    project: String,
    run: String,
    doc_type: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::WorkingDocumentView, Failure> {
    commands::draft_working_document(&core, project, run, doc_type).await
}

/// Keeps one copy of the Working Document as it was saved, at the Companion's first change to it (S191):
/// the copy's name in `Backups`, or none when one was kept before.
#[tauri::command]
#[specta::specta]
async fn back_up_working_document(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Option<String>, Failure> {
    // Beside any long job (S274): a change is put in while a map runs, so its backup may not wait for it.
    core.ask_call(move |app, _| {
        let entry = commands::entry_of(app, &project)?;
        Ok(app
            .back_up_working_document(&entry.id)
            .map_err(commands::fail)?
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())))
    })
    .await
}

/// The stamp of the Working Document on disk, to notice a change made outside the app.
#[tauri::command]
#[specta::specta]
async fn working_document_stamp(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<String, Failure> {
    commands::working_document_stamp(&core, project).await
}

/// Saves the editor's bytes into the Working Document itself.
#[tauri::command]
#[specta::specta]
async fn save_working_document(
    project: String,
    bytes: Vec<u8>,
    stamp: String,
    keep: Option<cc_ipc::KeepView>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::SavedDocumentView, Failure> {
    commands::save_working_document(&core, project, bytes, stamp, keep).await
}

/// Plans putting a delivered answer into the Working Document at the cursor (S166).
#[tauri::command]
#[specta::specta]
async fn plan_answer_insert(
    project: String,
    run: String,
    taken: Vec<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::AnswerInsertView, Failure> {
    commands::plan_answer_insert(&core, project, run, taken).await
}

/// Opens the Working Document in Word.
#[tauri::command]
#[specta::specta]
async fn open_working_in_word(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<(), Failure> {
    let path = commands::working_document_file(&core, project).await?;
    cc_sandbox::open_in_app(&path, "Microsoft Word")
        .map_err(|_| commands::not_opened_in_word(&path))
}

/// The Working Folder's files, for the project pane.
#[tauri::command]
#[specta::specta]
async fn working_files(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::WorkingFilesView, Failure> {
    commands::working_files(&core, project).await
}

/// The panes as the person last left them.
#[tauri::command]
#[specta::specta]
async fn window_layout(core: tauri::State<'_, core::Core>) -> Result<cc_ipc::LayoutView, Failure> {
    commands::window_layout(&core).await
}

/// Keeps the panes' state.
#[tauri::command]
#[specta::specta]
async fn set_window_layout(
    layout: cc_ipc::LayoutView,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::LayoutView, Failure> {
    commands::set_window_layout(&core, layout).await
}

/// The window says which document has unsaved edits, or none: asked about before it closes or the app
/// quits.
#[tauri::command]
#[specta::specta]
fn set_unsaved(name: Option<String>, unsaved: tauri::State<'_, Arc<pickers::Unsaved>>) {
    unsaved.set(name);
}

/// "Save changes to <name>?" in the system's dialog: Save, Don't save or Cancel.
#[tauri::command]
#[specta::specta]
async fn ask_unsaved(
    name: String,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<cc_ipc::UnsavedAnswer, Failure> {
    commands::ask_unsaved(pickers.inner().clone(), name).await
}

/// The window has saved, or the person chose Don't save: it closes, or with `quit` the app quits.
#[tauri::command]
#[specta::specta]
fn close_after_save(
    quit: bool,
    app: tauri::AppHandle,
    unsaved: tauri::State<'_, Arc<pickers::Unsaved>>,
) {
    unsaved.set(None);
    if quit {
        app.exit(0);
    } else if let Some(w) = app.get_webview_window("main") {
        to_the_tray(&w, false);
    }
}

/// The main window closed: hidden, so the app goes on in the tray and runs its scheduled tasks (S114),
/// until the person quits. With `let_go`, edits the person chose not to save are let go by loading the
/// window afresh.
fn to_the_tray(w: &tauri::WebviewWindow, let_go: bool) {
    let _ = w.hide();
    if let_go {
        let _ = w.eval("window.location.reload()");
    }
}

/// The main window shown again and brought to the front, from the tray or the Dock (S114).
fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// The tray's icon and menu (S114): "Open Causal Companion" shows the window, and "Quit" quits, so
/// scheduled tasks go on running while the window is closed.
fn tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    let open = MenuItem::with_id(app, "open", "Open Causal Companion", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Causal Companion", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let mut tray = tauri::tray::TrayIconBuilder::with_id("main")
        .tooltip("Causal Companion")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main(app),
            "quit" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app).map(|_| ())
}

/// Asks "Save changes to <name>?" off the event loop when the window would close, or the app quit,
/// with unsaved edits: Save asks the window to save and then close; Don't save closes; Cancel stays.
fn ask_before_leaving(app: &tauri::AppHandle, name: String, quit: bool) {
    let app = app.clone();
    std::thread::spawn(move || {
        let answer = pickers::Pickers::unsaved(&TauriPickers(app.clone()), &name);
        match answer {
            cc_ipc::UnsavedAnswer::Save => {
                let _ = SaveThenClose { quit }.emit(&app);
            }
            cc_ipc::UnsavedAnswer::DontSave => {
                if let Some(u) = app.try_state::<Arc<pickers::Unsaved>>() {
                    u.set(None);
                }
                if quit {
                    app.exit(0);
                } else if let Some(w) = app.get_webview_window("main") {
                    to_the_tray(&w, true);
                }
            }
            cc_ipc::UnsavedAnswer::Cancel => {}
        }
    });
}

/// Checks the new-project sheet's draft, step by step.
#[tauri::command]
#[specta::specta]
async fn check_new_project(
    draft: cc_ipc::NewProjectDraft,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::DraftCheckView, Failure> {
    commands::check_new_project(&core, draft).await
}

/// Makes the sheet's project in one go, or nothing, saying the step that failed.
#[tauri::command]
#[specta::specta]
async fn make_new_project(
    draft: cc_ipc::NewProjectDraft,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::NewProjectMade, Failure> {
    commands::make_new_project(&core, draft).await
}

/// A Word file chosen in the system's dialog at a folder the core named; none on Cancel.
#[tauri::command]
#[specta::specta]
async fn pick_word_file(
    at: String,
    title: String,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<Option<cc_ipc::PickedFolder>, Failure> {
    commands::pick_word_file(pickers.inner().clone(), at, title).await
}

/// The backup warning, in the system's dialog.
#[tauri::command]
#[specta::specta]
async fn ask_backup(
    name: String,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<cc_ipc::BackupAnswerView, Failure> {
    commands::ask_backup(pickers.inner().clone(), name).await
}

/// The folders of a drop, for the new-project sheet.
#[tauri::command]
#[specta::specta]
fn dropped_folders(
    id: u32,
    drops: tauri::State<'_, Arc<pickers::Drops>>,
) -> Result<cc_ipc::DroppedView, Failure> {
    commands::dropped_folders(&drops, id)
}

/// A folder chosen in the system's dialog for a project not made yet; none on Cancel.
#[tauri::command]
#[specta::specta]
async fn pick_folder(
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<Option<cc_ipc::PickedFolder>, Failure> {
    commands::pick_folder(pickers.inner().clone()).await
}

/// What drawing on another project would change, said before it is added.
#[tauri::command]
#[specta::specta]
async fn draw_on_warning(
    project: String,
    other: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Option<String>, Failure> {
    commands::draw_on_warning(&core, project, other).await
}

/// Makes a project draw on another, or stop; returns its sources.
#[tauri::command]
#[specta::specta]
async fn draw_on(
    project: String,
    other: String,
    on: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::SourceView>, Failure> {
    commands::draw_on(&core, project, other, on).await
}

/// What marking a project Private, or Shared again, changes, said before it is saved.
#[tauri::command]
#[specta::specta]
async fn sharing_words(
    project: String,
    is_private: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<String, Failure> {
    commands::sharing_words(&core, project, is_private).await
}

/// The saved model replies: how long each is kept, how many and their size.
#[tauri::command]
#[specta::specta]
async fn cache_settings(
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::CacheSettingsView, Failure> {
    commands::cache_settings(&core).await
}

/// Keeps each saved model reply `days` days, 1 to 365.
#[tauri::command]
#[specta::specta]
async fn set_cache_life(
    days: u32,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::CacheSettingsView, Failure> {
    commands::set_cache_life(&core, days).await
}

/// Removes every saved model reply, or one project's; says how many went.
#[tauri::command]
#[specta::specta]
async fn clear_cache(
    project: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<String, Failure> {
    commands::clear_cache(&core, project).await
}

/// One project's saved model replies, and where they are kept.
#[tauri::command]
#[specta::specta]
async fn project_cache(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ProjectCacheView, Failure> {
    commands::project_cache(&core, project).await
}

/// Whether a project is mapped Deep (S485): the person's choice, else Fast.
#[tauri::command]
#[specta::specta]
async fn map_deep(project: String, core: tauri::State<'_, core::Core>) -> Result<bool, Failure> {
    commands::map_deep(&core, project).await
}

/// Keeps the person's choice of Fast or Deep for a project (S485); returns it as kept.
#[tauri::command]
#[specta::specta]
async fn set_map_deep(
    project: String,
    deep: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<bool, Failure> {
    commands::set_map_deep(&core, project, deep).await
}

/// Marks a project Private, or Shared again; returns it as the rail lists it.
#[tauri::command]
#[specta::specta]
async fn set_sharing(
    project: String,
    is_private: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<ProjectSummary, Failure> {
    commands::set_sharing(&core, project, is_private).await
}

/// Maps a project's folder, streaming a frame after each file over `on_frame`; returns the job's id at
/// once. The last frame is `finished`, with a note for each file read in part or not read, or `failed`.
/// What the map is doing meanwhile is told over `on_doing`, a channel of the map's own (S296): its
/// step in plain words, the documents being read, the things and links so far.
#[tauri::command]
#[specta::specta]
fn map_project(
    project: String,
    on_frame: Channel<JobFrame>,
    on_doing: Channel<MapFrame>,
    core: tauri::State<'_, core::Core>,
    state: tauri::State<'_, Arc<jobs::Jobs>>,
) -> u32 {
    let jobs = state.inner().clone();
    let core = core.inner().clone();
    let (id, cancel) = jobs.start();
    tauri::async_runtime::spawn(async move {
        let frames = on_frame.clone();
        let sent = commands::map_project_told(
            &core,
            id,
            project,
            cancel,
            move |f| frames.send(f).is_ok(),
            move |f| on_doing.send(f).is_ok(),
        )
        .await;
        if let Err(failure) = sent {
            let _ = on_frame.send(JobFrame::Failed { failure });
        }
        jobs.end(id);
    });
    id
}

/// Map again (S486): what the project's map made is taken away, then its folder is mapped from
/// scratch, as `map_project` maps it, Fast or Deep as the project is. Returns the job's id at once.
#[tauri::command]
#[specta::specta]
fn map_again(
    project: String,
    on_frame: Channel<JobFrame>,
    on_doing: Channel<MapFrame>,
    core: tauri::State<'_, core::Core>,
    state: tauri::State<'_, Arc<jobs::Jobs>>,
) -> u32 {
    let jobs = state.inner().clone();
    let core = core.inner().clone();
    let (id, cancel) = jobs.start();
    tauri::async_runtime::spawn(async move {
        let frames = on_frame.clone();
        let sent = commands::map_again_told(
            &core,
            id,
            project,
            cancel,
            move |f| frames.send(f).is_ok(),
            move |f| on_doing.send(f).is_ok(),
        )
        .await;
        if let Err(failure) = sent {
            let _ = on_frame.send(JobFrame::Failed { failure });
        }
        jobs.end(id);
    });
    id
}

/// Maps a project the app has mapped before, on its own, as the project is opened (S047): the files
/// added or changed since are read up to the project's budget in tokens a month. Returns the job's id at
/// once; a project never mapped sends no frame, and neither does one whose own map is already running.
/// `on_doing` is told what the map is doing (S296), and nothing until it has something to read.
#[tauri::command]
#[specta::specta]
fn map_new_files(
    project: String,
    on_frame: Channel<JobFrame>,
    on_doing: Channel<MapFrame>,
    core: tauri::State<'_, core::Core>,
    state: tauri::State<'_, Arc<jobs::Jobs>>,
) -> u32 {
    let jobs = state.inner().clone();
    let core = core.inner().clone();
    let (id, cancel) = jobs.start();
    if !jobs.begin_own_map(&project) {
        jobs.end(id);
        return id;
    }
    tauri::async_runtime::spawn(async move {
        let frames = on_frame.clone();
        let sent = commands::map_new_files_told(
            &core,
            id,
            project.clone(),
            cancel,
            move |f| frames.send(f).is_ok(),
            move |f| on_doing.send(f).is_ok(),
        )
        .await;
        if let Err(failure) = sent {
            let _ = on_frame.send(JobFrame::Failed { failure });
        }
        jobs.end_own_map(&project);
        jobs.end(id);
    });
    id
}

/// The extraction budget (S047): with no project the figure every project follows (S287); with one,
/// that project's month so far and the files waiting past it.
#[tauri::command]
#[specta::specta]
async fn extraction_budget(
    project: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ExtractionBudgetView, Failure> {
    commands::extraction_budget(&core, project).await
}

/// Sets the extraction budget every project follows, in tokens a month (S287).
#[tauri::command]
#[specta::specta]
async fn set_extraction_budget(
    tokens: u32,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ExtractionBudgetView, Failure> {
    commands::set_extraction_budget(&core, tokens).await
}

/// What the person is told about the in-app models this session, or none (S017).
#[tauri::command]
#[specta::specta]
async fn in_app_models_notice(
    core: tauri::State<'_, core::Core>,
) -> Result<Option<String>, Failure> {
    commands::in_app_models_notice(&core).await
}

/// Why add-ons and project commands are off, when the sandbox failed its self-check, or none (S063).
#[tauri::command]
#[specta::specta]
async fn sandbox_off(core: tauri::State<'_, core::Core>) -> Result<Option<String>, Failure> {
    commands::sandbox_off(&core).await
}

/// What protects the data key on this computer, for Settings › Security (S106).
#[tauri::command]
#[specta::specta]
async fn key_protection(
    core: tauri::State<'_, core::Core>,
    guard: tauri::State<'_, keys::KeyGuard>,
) -> Result<cc_ipc::KeyProtectionView, Failure> {
    keys::key_protection(&core, &guard).await
}

/// What the window does about the recovery code as it opens (S107): a code just made, to show once,
/// or the offer to type one where this computer cannot unlock the data.
#[tauri::command]
#[specta::specta]
async fn recovery(
    core: tauri::State<'_, core::Core>,
    guard: tauri::State<'_, keys::KeyGuard>,
    root: tauri::State<'_, DataRoot>,
) -> Result<cc_ipc::RecoveryView, Failure> {
    recovery::recovery(&core, &guard, root.0.clone()).await
}

/// Restores the data with the recovery code the person typed, and gives the new code that replaces it,
/// to show once (S107). Off the event loop: the recovery key takes a moment to derive.
#[tauri::command(async)]
#[specta::specta]
fn recover(
    code: String,
    guard: tauri::State<'_, keys::KeyGuard>,
    root: tauri::State<'_, DataRoot>,
    unlocker: tauri::State<'_, recovery::Unlocker>,
) -> Result<String, Failure> {
    recovery::recover(
        root.0.as_deref(),
        &code,
        unlocker.keychain.as_ref(),
        unlocker.hardware.as_deref(),
        &guard,
    )
}

/// Starts the app again, so it opens the data a recovery code just restored (S107).
#[tauri::command]
#[specta::specta]
fn restart_app(app: tauri::AppHandle) {
    app.restart();
}

/// What the project's search by meaning cannot reach yet, in words, or none (S019).
#[tauri::command]
#[specta::specta]
async fn meaning_behind(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Option<String>, Failure> {
    commands::meaning_behind(&core, project).await
}

/// Embeds the project's passages that wait for the meaning model, streaming progress over `on_frame`;
/// returns the job's id at once, for `cancel_job` (S019).
#[tauri::command]
#[specta::specta]
fn embed_project(
    project: String,
    on_frame: Channel<JobFrame>,
    core: tauri::State<'_, core::Core>,
    state: tauri::State<'_, Arc<jobs::Jobs>>,
) -> u32 {
    let jobs = state.inner().clone();
    let core = core.inner().clone();
    let (id, cancel) = jobs.start();
    tauri::async_runtime::spawn(async move {
        let frames = on_frame.clone();
        let sent =
            commands::embed_project(&core, id, project, cancel, move |f| frames.send(f).is_ok())
                .await;
        if let Err(failure) = sent {
            let _ = on_frame.send(JobFrame::Failed { failure });
        }
        jobs.end(id);
    });
    id
}

/// Each in-app model on offer, with its name, purpose, size and licence (S018).
#[tauri::command]
#[specta::specta]
async fn models_offered(
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::ModelOfferView>, Failure> {
    commands::models_offered(&core).await
}

/// Downloads an in-app model the person said yes to, streaming its progress over `on_frame`; returns the
/// job's id at once, for `cancel_job` (S018).
#[tauri::command]
#[specta::specta]
fn download_model(
    model: String,
    on_frame: Channel<JobFrame>,
    core: tauri::State<'_, core::Core>,
    state: tauri::State<'_, Arc<jobs::Jobs>>,
) -> u32 {
    let jobs = state.inner().clone();
    let core = core.inner().clone();
    let (id, cancel) = jobs.start();
    tauri::async_runtime::spawn(async move {
        let frames = on_frame.clone();
        let sent =
            commands::download_model(&core, id, model, cancel, move |f| frames.send(f).is_ok())
                .await;
        if let Err(failure) = sent {
            let _ = on_frame.send(JobFrame::Failed { failure });
        }
        jobs.end(id);
    });
    id
}

/// What a model is before it is pulled onto an Ollama host: its size, licence and what the licence limits
/// (S015). Nothing is pulled.
#[tauri::command]
#[specta::specta]
async fn pull_offer(
    model: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::PullOfferView, Failure> {
    commands::pull_offer(&core, model).await
}

/// Pulls a model the person said yes to onto an Ollama host, streaming its progress over `on_frame` against
/// `mb`, the size its offer said; returns the job's id at once, for `cancel_job` (S015).
#[tauri::command]
#[specta::specta]
fn pull_model(
    host: String,
    model: String,
    mb: u32,
    on_frame: Channel<JobFrame>,
    core: tauri::State<'_, core::Core>,
    state: tauri::State<'_, Arc<jobs::Jobs>>,
) -> u32 {
    let jobs = state.inner().clone();
    let core = core.inner().clone();
    let (id, cancel) = jobs.start();
    tauri::async_runtime::spawn(async move {
        let frames = on_frame.clone();
        let sent = commands::pull_model(&core, id, host, model, mb, cancel, move |f| {
            frames.send(f).is_ok()
        })
        .await;
        if let Err(failure) = sent {
            let _ = on_frame.send(JobFrame::Failed { failure });
        }
        jobs.end(id);
    });
    id
}

/// The saved model hosts at once, none asked: each as last read, or marked as being read (S322).
#[tauri::command]
#[specta::specta]
async fn saved_hosts(core: tauri::State<'_, core::Core>) -> Result<Vec<HostView>, Failure> {
    commands::saved_hosts(&core).await
}

/// Every saved model host, with its models and what each was measured to do.
#[tauri::command]
#[specta::specta]
async fn list_hosts(core: tauri::State<'_, core::Core>) -> Result<Vec<HostView>, Failure> {
    commands::list_hosts(&core).await
}

/// Marks whether a host is trusted with Private projects (only a trusted host reads them); returns the
/// hosts again. `agreed` is the person's yes to the warning about the app's own Tailscale connection,
/// asked once before a host reached through it over plain HTTP is trusted (S132).
#[tauri::command]
#[specta::specta]
async fn set_host_trust(
    id: String,
    trusted: bool,
    agreed: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<HostView>, Failure> {
    commands::set_host_trust(&core, id, trusted, agreed).await
}

/// Adds a model host in one step (S423): its address, its key, pasted or in a file chosen before, and the
/// person's trust; each measure of its models is told as it starts.
#[tauri::command]
#[specta::specta]
async fn add_host(
    host: cc_ipc::NewHostView,
    on_step: Channel<cc_ipc::HostStepView>,
    core: tauri::State<'_, core::Core>,
    keys: tauri::State<'_, pickers::KeyFiles>,
) -> Result<cc_ipc::AddedHostView, Failure> {
    commands::add_model_host(&core, host, &keys, move |step| {
        let _ = on_step.send(step);
    })
    .await
}

/// Removes a model host with its key, its measurements and its pins, and lists the hosts again.
#[tauri::command]
#[specta::specta]
async fn remove_host(
    id: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<HostView>, Failure> {
    commands::remove_host(&core, id).await
}

/// Whether the app has the models it needs, from what it keeps: no host is asked (S422).
#[tauri::command]
#[specta::specta]
async fn readiness(core: tauri::State<'_, core::Core>) -> Result<cc_ipc::ReadinessView, Failure> {
    commands::readiness(&core).await
}

/// Asks each job's model on its host whether it answers (S424).
#[tauri::command]
#[specta::specta]
async fn check_models(
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::CheckedModelsView, Failure> {
    commands::check_models(&core).await
}

/// A server's key in a file chosen in the system's dialog: the core keeps the key, the window its name.
#[tauri::command]
#[specta::specta]
async fn pick_key_file(
    pickers: tauri::State<'_, SharedPickers>,
    keys: tauri::State<'_, pickers::KeyFiles>,
) -> Result<Option<cc_ipc::KeyFileView>, Failure> {
    commands::pick_key_file(pickers.inner().clone(), &keys).await
}

/// Pins a role (its key, such as `planner`) to a measured model on a host, and lists the hosts again.
#[tauri::command]
#[specta::specta]
async fn set_role_pin(
    role: String,
    host_id: String,
    model: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<HostView>, Failure> {
    commands::set_role_pin(&core, role, host_id, model).await
}

/// Sets how hard a model on an SGLang or vLLM host thinks (`low`, `medium`, `high`, `xhigh`, `model`),
/// and lists the hosts again.
#[tauri::command]
#[specta::specta]
async fn set_model_effort(
    host_id: String,
    model: String,
    effort: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<HostView>, Failure> {
    commands::set_model_effort(&core, host_id, model, effort).await
}

/// Unpins a role, so it is routed by what each model measured, and lists the hosts again.
#[tauri::command]
#[specta::specta]
async fn clear_role_pin(
    role: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<HostView>, Failure> {
    commands::clear_role_pin(&core, role).await
}

/// Sets a host's API key, pasted, or removes it with none, and lists the hosts again.
#[tauri::command]
#[specta::specta]
async fn set_host_key(
    id: String,
    api_key: Option<String>,
    key_file: Option<u32>,
    core: tauri::State<'_, core::Core>,
    keys: tauri::State<'_, pickers::KeyFiles>,
) -> Result<Vec<HostView>, Failure> {
    commands::set_host_key(&core, id, api_key, key_file, &keys).await
}

/// Reads an add-on from a pinned source without running it, for the install dialog (S074).
#[tauri::command]
#[specta::specta]
async fn inspect_addon(
    source: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::AddonView, Failure> {
    commands::inspect_addon(&core, source).await
}

/// Installs an add-on by copy, exactly as the dialog showed it and with the hosts approved (S074), and a
/// skill with the short description the person kept (S077).
#[tauri::command]
#[specta::specta]
async fn install_addon(
    source: String,
    content: String,
    hosts: Vec<String>,
    short: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::InstalledAddonView>, Failure> {
    commands::install_addon(&core, source, content, hosts, short).await
}

/// The add-ons installed (S074).
#[tauri::command]
#[specta::specta]
async fn addons(
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::InstalledAddonView>, Failure> {
    commands::addons(&core).await
}

/// Where the Wiki is mirrored as plain files, with what this session's mirrors said (S058).
#[tauri::command]
#[specta::specta]
async fn codex_folder(
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::WorkspaceFolderView, Failure> {
    commands::codex_folder(&core).await
}

/// The person's answer to where the Wiki is mirrored: with `choose`, a folder chosen in the system's
/// dialog and proven writable; without, "Not now" (S058).
#[tauri::command]
#[specta::specta]
async fn set_codex_folder(
    choose: bool,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<cc_ipc::WorkspaceFolderView, Failure> {
    commands::set_codex_folder(&core, pickers.inner().clone(), choose).await
}

/// The organisation's folder, which every project draws on, as Settings shows it (S288).
#[tauri::command]
#[specta::specta]
async fn organisation(
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::OrganisationView, Failure> {
    commands::organisation(&core).await
}

/// Chooses the organisation's folder in the system's dialog, or with no `choose` removes the choice
/// (S288).
#[tauri::command]
#[specta::specta]
async fn set_organisation(
    choose: bool,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<cc_ipc::OrganisationView, Failure> {
    commands::set_organisation(&core, pickers.inner().clone(), choose).await
}

/// Dismisses the notice of a mirror that failed, for this session (S058).
#[tauri::command]
#[specta::specta]
async fn dismiss_codex_folder_notice(
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::WorkspaceFolderView, Failure> {
    commands::dismiss_codex_folder_notice(&core).await
}

/// The search engines the web is researched on: which are on, and whether Brave has its key (S079).
#[tauri::command]
#[specta::specta]
async fn search_engines(
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::SearchEnginesView, Failure> {
    commands::search_engines(&core).await
}

/// Switches a search engine on or off, by its key, and lists them again; a scraped engine is refused.
#[tauri::command]
#[specta::specta]
async fn set_search_engine(
    engine: String,
    on: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::SearchEnginesView, Failure> {
    commands::set_search_engine(&core, engine, on).await
}

/// Sets the address of the SearXNG instance the person runs, or forgets it with none.
#[tauri::command]
#[specta::specta]
async fn set_searxng(
    address: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::SearchEnginesView, Failure> {
    commands::set_searxng(&core, address).await
}

/// Keeps Brave's API key, pasted, in the keychain, or removes it with none. The key is never handed back.
#[tauri::command]
#[specta::specta]
async fn set_search_key(
    api_key: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::SearchEnginesView, Failure> {
    commands::set_search_key(&core, api_key).await
}

/// Every module, carried or added to the data folder, for Settings › Add-ons: those that load, those
/// installed but off and those the validator refused, with why (S116, S117).
#[tauri::command]
#[specta::specta]
async fn add_on_modules(
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::AddOnModuleView>, Failure> {
    commands::add_on_modules(&core).await
}

/// The modules a project may switch on, each saying whether it is on (S139).
#[tauri::command]
#[specta::specta]
async fn project_modules(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::ModuleView>, Failure> {
    commands::project_modules(&core, project).await
}

/// Makes a module the project's Main pack; the one before stays on as Also used (S118).
#[tauri::command]
#[specta::specta]
async fn set_main_module(
    project: String,
    name: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::ModuleView>, Failure> {
    commands::set_main_module(&core, project, name).await
}

/// What the project's suggestion card shows now (S118); nothing is asked.
#[tauri::command]
#[specta::specta]
async fn module_suggestion(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ModuleSuggestionView, Failure> {
    commands::module_suggestion(&core, project).await
}

/// Asks System One which packs fit the project's files, once files have arrived (S118).
#[tauri::command]
#[specta::specta]
async fn suggest_modules(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ModuleSuggestionView, Failure> {
    commands::suggest_modules(&core, project).await
}

/// Accepts packs from the suggestion card (S118).
#[tauri::command]
#[specta::specta]
async fn accept_modules(
    project: String,
    names: Vec<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::ModuleView>, Failure> {
    commands::accept_modules(&core, project, names).await
}

/// Declines the suggestion card; its packs are never offered to the project again (S118).
#[tauri::command]
#[specta::specta]
async fn decline_modules(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ModuleSuggestionView, Failure> {
    commands::decline_modules(&core, project).await
}

/// A project's perspectives and the rest of the person's library, for the composer's picker (S119).
#[tauri::command]
#[specta::specta]
async fn project_angles(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ProjectAnglesView, Failure> {
    commands::project_angles(&core, project).await
}

/// Takes a perspective into the project; at its cap, `out` names the one that goes (S119).
#[tauri::command]
#[specta::specta]
async fn swap_angle(
    project: String,
    id: String,
    out: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ProjectAnglesView, Failure> {
    commands::swap_angle(&core, project, id, out).await
}

/// Switches a module on or off for a project; the next map reads every document again with it.
#[tauri::command]
#[specta::specta]
async fn set_project_module(
    project: String,
    name: String,
    on: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::ModuleView>, Failure> {
    commands::set_project_module(&core, project, name, on).await
}

/// The lessons the person's projects hold, for Memory: those waiting for review first (S100).
#[tauri::command]
#[specta::specta]
async fn lessons(core: tauri::State<'_, core::Core>) -> Result<cc_ipc::MemoryView, Failure> {
    commands::lessons(&core).await
}

/// Keeps or discards a lesson waiting for the person's review, and lists Memory again (S100).
#[tauri::command]
#[specta::specta]
async fn review_lesson(
    project: String,
    id: String,
    keep: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::MemoryView, Failure> {
    commands::review_lesson(&core, project, id, keep).await
}

/// Go back: a project's adopted harness returns to the version before (S102), and Memory is listed
/// again.
#[tauri::command]
#[specta::specta]
async fn go_back(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::MemoryView, Failure> {
    commands::go_back(&core, project).await
}

/// Pins or unpins a lesson, and lists Memory again (S103): a pinned lesson is never retired for want of
/// use, and pinning an archived one brings it back.
#[tauri::command]
#[specta::specta]
async fn pin_lesson(
    project: String,
    id: String,
    pinned: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::MemoryView, Failure> {
    commands::pin_lesson(&core, project, id, pinned).await
}

/// The person's profile, for Memory's About you (S104).
#[tauri::command]
#[specta::specta]
async fn profile(core: tauri::State<'_, core::Core>) -> Result<cc_ipc::ProfileView, Failure> {
    commands::profile(&core).await
}

/// The person's own choice of a typed preference, or of none (S104).
#[tauri::command]
#[specta::specta]
async fn set_preference(
    field: String,
    value: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ProfileView, Failure> {
    commands::set_preference(&core, field, value).await
}

/// Removes one of the person's own sentences from their profile (S104).
#[tauri::command]
#[specta::specta]
async fn forget_preference(
    id: u32,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ProfileView, Failure> {
    commands::forget_preference(&core, id).await
}

/// Keep learning, on or off: off, nothing new is remembered from what the person says (S104).
#[tauri::command]
#[specta::specta]
async fn keep_learning(
    on: bool,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ProfileView, Failure> {
    commands::keep_learning(&core, on).await
}

/// Undoes one thing a turn taught the person's profile, on its own (S104).
#[tauri::command]
#[specta::specta]
async fn undo_remembered(
    id: u32,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ProfileView, Failure> {
    commands::undo_remembered(&core, id).await
}

/// The harness's settings (S105): the person's own, for Settings › Harness, or one project's, each
/// gate with its default and the value in force.
#[tauri::command]
#[specta::specta]
async fn harness_settings(
    project: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::HarnessSettingsView, Failure> {
    commands::harness_settings(&core, project).await
}

/// Sets one of the harness's settings (S105): the person's own, or a project's own value of it, which
/// may only tighten the person's; no value puts the default back, or clears the project's own.
#[tauri::command]
#[specta::specta]
async fn set_harness_setting(
    project: Option<String>,
    key: String,
    value: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::HarnessSettingsView, Failure> {
    commands::set_harness_setting(&core, project, key, value).await
}

/// Start fresh: archives every lesson of a project and sets its adopted harness aside, in one write
/// that can be undone (S103), and lists Memory again.
#[tauri::command]
#[specta::specta]
async fn start_fresh(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::MemoryView, Failure> {
    commands::start_fresh(&core, project).await
}

/// Undoes one write of a project's ledger on its own (S103), and lists Memory again.
#[tauri::command]
#[specta::specta]
async fn undo_change(
    project: String,
    id: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::MemoryView, Failure> {
    commands::undo_change(&core, project, id).await
}

/// A project's writes beyond the newest Memory lists first (S103), each with whether it can be undone.
#[tauri::command]
#[specta::specta]
async fn earlier_changes(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::ChangeView>, Failure> {
    commands::earlier_changes(&core, project).await
}

/// What each saved host is doing now: answering, busy or idle, and whether it can be stopped (S141).
#[tauri::command]
#[specta::specta]
async fn host_states(
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::HostStateView>, Failure> {
    commands::host_states(&core).await
}

/// The app's own tailnet connection now (S130): off, signing in with its link and code, on with its
/// name and address, or unreachable.
#[tauri::command]
#[specta::specta]
async fn tailnet_status(
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::TailnetView, Failure> {
    commands::tailnet_status(&core).await
}

/// Joins a tailnet from the app: a link and its QR code to sign in on another device, or an auth key
/// pasted, used once and kept nowhere.
#[tauri::command]
#[specta::specta]
async fn join_tailnet(
    auth_key: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::TailnetView, Failure> {
    commands::join_tailnet(&core, auth_key).await
}

/// Leaves the tailnet: stops the app's own connection and deletes its keys.
#[tauri::command]
#[specta::specta]
async fn leave_tailnet(core: tauri::State<'_, core::Core>) -> Result<cc_ipc::TailnetView, Failure> {
    commands::leave_tailnet(&core).await
}

/// Stops everything a host runs, where its server can, and says how many requests were running.
#[tauri::command]
#[specta::specta]
async fn stop_all_on_host(
    id: String,
    core: tauri::State<'_, core::Core>,
) -> Result<String, Failure> {
    commands::stop_all_on_host(&core, id).await
}

/// Measures each chat model on a saved host again (after a measurement failed, say) and returns the host.
#[tauri::command]
#[specta::specta]
async fn remeasure_host(
    id: String,
    on_step: Channel<cc_ipc::HostStepView>,
    core: tauri::State<'_, core::Core>,
) -> Result<HostView, Failure> {
    commands::remeasure_host(&core, id, move |step| {
        let _ = on_step.send(step);
    })
    .await
}

/// Part of a project's graph, around a node or over its dated nodes, each edge with its reason and spans.
#[tauri::command]
#[specta::specta]
async fn graph_slice(
    project: String,
    around: Option<String>,
    limit: u32,
    core: tauri::State<'_, core::Core>,
) -> Result<GraphSlice, Failure> {
    commands::graph_slice(&core, project, around, limit).await
}

/// What was stored in a project's graph and what was taken back after a number of its record of
/// changes, or with no number the newest one alone (S292): how a view grows with a map.
#[tauri::command]
#[specta::specta]
async fn graph_growth(
    project: String,
    since: Option<u32>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::GraphGrowth, Failure> {
    commands::graph_growth(&core, project, since).await
}

/// The work view of a project's graph (S061): the newest runs' work graph over the things it used.
#[tauri::command]
#[specta::specta]
async fn work_graph(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::WorkGraphView, Failure> {
    commands::work_graph(&core, project).await
}

/// Where the project's Wiki is kept, its index brought up to its folder first (ADR 0121).
#[tauri::command]
#[specta::specta]
async fn wiki_folder(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::WikiFolderView, Failure> {
    commands::wiki_folder(&core, project).await
}

/// The project's Wiki as folders of pages, each marked when out of date.
#[tauri::command]
#[specta::specta]
async fn codex_tree(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<CodexTree, Failure> {
    commands::codex_tree(&core, project).await
}

/// The causes System One found that wait for the person, with those they answered (S428).
#[tauri::command]
#[specta::specta]
async fn causes_to_check(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::CauseToCheckView>, Failure> {
    commands::causes_to_check(&core, project).await
}

/// The person's yes or no to one of them, or their answer taken back (S428).
#[tauri::command]
#[specta::specta]
async fn check_cause(
    project: String,
    from: String,
    to: String,
    yes: Option<bool>,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::CauseToCheckView>, Failure> {
    commands::check_cause(&core, project, from, to, yes).await
}

/// Undoes a change the agent made to a file of the project (S070): restored only while the file is
/// still as the change left it, and said in words when it is not.
#[tauri::command]
#[specta::specta]
async fn undo_file_change(
    project: String,
    change: u32,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::UndoneView, Failure> {
    commands::undo_file_change(&core, project, change).await
}

/// Answers the approval card of one ask of a run in the window (S190): "Allow once" or "Don't allow".
/// It carries only the answer: the approval is signed inside the app for exactly the call that asked,
/// and a call that cannot be taken back is never on a card. False when nothing was waiting, as for a
/// card that expired.
#[tauri::command]
#[specta::specta]
async fn answer_approval(
    project: String,
    effect: u32,
    allow: bool,
    cards: tauri::State<'_, Arc<cards::Cards>>,
) -> Result<bool, Failure> {
    Ok(cards.answer(&project, effect, allow))
}

/// Writes an answer as a Word document into the project's outputs folder, asking first (S086); none on No.
/// With `doc_type`, one of the project's document types, it is built from that type's template (S120).
#[tauri::command]
#[specta::specta]
async fn create_document(
    project: String,
    run: String,
    doc_type: Option<String>,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<Option<String>, Failure> {
    commands::create_document(&core, pickers.inner().clone(), project, run, doc_type).await
}

/// A project's document types, the rest of the person's library, and each document's type (S120).
#[tauri::command]
#[specta::specta]
async fn document_types(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::DocumentTypesView, Failure> {
    commands::document_types(&core, project).await
}

/// Copies a document type from the library into the project, or takes its library entry's update (S120).
#[tauri::command]
#[specta::specta]
async fn take_document_type(
    project: String,
    id: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::DocumentTypesView, Failure> {
    commands::take_document_type(&core, project, id).await
}

/// The person's choice of a document's type, outranking System One's suggestion; none takes it back (S120).
#[tauri::command]
#[specta::specta]
async fn choose_document_type(
    project: String,
    document: String,
    type_id: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::DocumentTypesView, Failure> {
    commands::choose_document_type(&core, project, document, type_id).await
}

/// What the app ships that is not its own, the Word editor's fonts, the window's fonts and the 3D graph's
/// libraries, each with its licence and the licence's text, for Settings › About (S090, S302).
#[tauri::command]
#[specta::specta]
fn notices() -> Vec<cc_ipc::NoticeGroupView> {
    notices::notices()
}

/// The words of Settings › Help, in the core's order (S429).
#[tauri::command]
#[specta::specta]
fn help() -> Vec<cc_ipc::HelpSectionView> {
    help::help()
}

/// How a project's graph was last shown (S060).
#[tauri::command]
#[specta::specta]
async fn graph_view(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::GraphViewChoice, Failure> {
    commands::graph_view(&core, project).await
}

/// Keeps how a project's graph is shown (S060).
#[tauri::command]
#[specta::specta]
async fn set_graph_view(
    project: String,
    choice: cc_ipc::GraphViewChoice,
    core: tauri::State<'_, core::Core>,
) -> Result<(), Failure> {
    commands::set_graph_view(&core, project, choice).await
}

/// The Wiki pages search finds for a query, best first (S062).
#[tauri::command]
#[specta::specta]
async fn codex_search(
    project: String,
    query: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::CodexHitView>, Failure> {
    commands::codex_search(&core, project, query).await
}

/// One Wiki page with its body as blocks, and why it is out of date when it is.
#[tauri::command]
#[specta::specta]
async fn codex_page(
    project: String,
    path: String,
    core: tauri::State<'_, core::Core>,
) -> Result<CodexPageView, Failure> {
    commands::codex_page(&core, project, path).await
}

/// The Wiki page of a graph node's thing, when it has one of its own (S062).
#[tauri::command]
#[specta::specta]
async fn codex_node_page(
    project: String,
    node: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Option<CodexPageView>, Failure> {
    commands::codex_node_page(&core, project, node).await
}

/// Keeps the person's typed act (confirm, dispute, explain, exclude or note) beside a Wiki page, and
/// returns the page as it now reads (S057).
#[tauri::command]
#[specta::specta]
async fn annotate_codex_page(
    project: String,
    path: String,
    act: cc_ipc::CodexAct,
    text: String,
    core: tauri::State<'_, core::Core>,
) -> Result<CodexPageView, Failure> {
    commands::annotate_codex_page(&core, project, path, act, text).await
}

/// A page of the person's own as its file holds it, to edit in the Wiki's view (S216).
#[tauri::command]
#[specta::specta]
async fn wiki_page_source(
    project: String,
    path: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::WikiSourceView, Failure> {
    commands::wiki_page_source(&core, project, path).await
}

/// New page in the Wiki's view (S216): the person's own page, written as a file in the Wiki's folder.
#[tauri::command]
#[specta::specta]
async fn write_wiki_page(
    project: String,
    title: String,
    text: String,
    core: tauri::State<'_, core::Core>,
) -> Result<CodexPageView, Failure> {
    commands::write_wiki_page(&core, project, title, text).await
}

/// Save in the Wiki's view (S216): the person's page takes the text as its file's whole text.
#[tauri::command]
#[specta::specta]
async fn save_wiki_page(
    project: String,
    path: String,
    text: String,
    core: tauri::State<'_, core::Core>,
) -> Result<CodexPageView, Failure> {
    commands::save_wiki_page(&core, project, path, text).await
}

/// A document's parsed text, for the document view.
#[tauri::command]
#[specta::specta]
async fn document_text(
    project: String,
    doc: String,
    core: tauri::State<'_, core::Core>,
) -> Result<DocumentText, Failure> {
    commands::document_text(&core, project, doc).await
}

/// A project's Word document for the editor, with the claims the app anchored in it (S090).
#[tauri::command]
#[specta::specta]
async fn word_document(
    project: String,
    doc: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::WordDocumentView, Failure> {
    commands::word_document(&core, project, doc).await
}

/// A deck's slides for the window: each slide's text, pictures, notes and sources, and the slide a
/// citation opened it at (S090).
#[tauri::command]
#[specta::specta]
async fn deck_slides(
    project: String,
    doc: String,
    at: Option<u32>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::DeckSlides, Failure> {
    commands::deck_slides(&core, project, doc, at).await
}

/// Saves the editor's bytes as a new version beside the original, its claims read again (S090).
#[tauri::command]
#[specta::specta]
async fn save_word_version(
    project: String,
    doc: String,
    bytes: Vec<u8>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::SavedWordView, Failure> {
    commands::save_word_version(&core, project, doc, bytes).await
}

/// A font the editor uses, from the app's own bundled files: nothing is fetched (S084, S090).
#[tauri::command]
#[specta::specta]
async fn editor_font(file: String, app: tauri::AppHandle) -> Result<Vec<u8>, Failure> {
    if !commands::is_font_name(&file) {
        return Err(commands::no_such_font(&file));
    }
    let font = app
        .asset_resolver()
        .get(format!("/assets/{file}"))
        .map(|a| a.bytes);
    #[cfg(debug_assertions)]
    let font = font.or_else(|| commands::dev_font(&file));
    font.ok_or_else(|| commands::no_such_font(&file))
}

/// Opens a project's Word document in Word, one click from the editor (S090).
#[tauri::command]
#[specta::specta]
async fn open_in_word(
    project: String,
    doc: String,
    core: tauri::State<'_, core::Core>,
) -> Result<(), Failure> {
    let path = commands::word_file(&core, project, doc).await?;
    cc_sandbox::open_in_app(&path, "Microsoft Word")
        .map_err(|_| commands::not_opened_in_word(&path))
}

/// Opens a cited document's file in the app the system gives its kind (S166).
#[tauri::command]
#[specta::specta]
async fn open_document_file(
    project: String,
    doc: String,
    core: tauri::State<'_, core::Core>,
) -> Result<(), Failure> {
    let path = commands::document_file(&core, project, doc).await?;
    cc_sandbox::open_file(&path).map_err(|_| commands::not_opened(&path))
}

/// The Word editor's settings (ADR 0080).
#[tauri::command]
#[specta::specta]
async fn editor_settings(
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::EditorSettingsView, Failure> {
    commands::editor_settings(&core).await
}

/// Updates as Settings › About shows them (S112): whether this build can update, the person's choice to
/// check automatically, and where the last check left things.
#[tauri::command]
#[specta::specta]
async fn updates(
    core: tauri::State<'_, core::Core>,
    updates: tauri::State<'_, Arc<updates::Updates>>,
) -> Result<cc_ipc::UpdatesView, Failure> {
    updates.view(&core).await
}

/// Records whether the app checks for updates when it starts; off until the person turns it on.
#[tauri::command]
#[specta::specta]
async fn set_update_checks(
    automatic: bool,
    core: tauri::State<'_, core::Core>,
    updates: tauri::State<'_, Arc<updates::Updates>>,
) -> Result<cc_ipc::UpdatesView, Failure> {
    updates.set_automatic(&core, automatic).await
}

/// "Check now": the feed read through the egress gateway, which logs the check.
#[tauri::command]
#[specta::specta]
async fn check_for_update(
    core: tauri::State<'_, core::Core>,
    updates: tauri::State<'_, Arc<updates::Updates>>,
) -> Result<cc_ipc::UpdatesView, Failure> {
    updates.check_now(&core).await
}

/// "Download and check": the offered version downloaded through the gateway, checked as signed with this
/// build's key and the version inside it read; one not so signed, or older, is refused and said.
#[tauri::command]
#[specta::specta]
async fn download_update(
    core: tauri::State<'_, core::Core>,
    updates: tauri::State<'_, Arc<updates::Updates>>,
) -> Result<cc_ipc::UpdatesView, Failure> {
    updates.fetch_offered(&core).await
}

/// The scheduled tasks, for the Scheduled tasks screen (S114).
#[tauri::command]
#[specta::specta]
async fn scheduled_tasks(
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::ScheduledTaskView>, Failure> {
    tasks::scheduled_tasks(&core).await
}

/// Saves a scheduled task as new, or over task `id`, which voids its approval until it is approved again.
#[tauri::command]
#[specta::specta]
async fn save_task(
    id: Option<u32>,
    draft: cc_ipc::TaskDraftView,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::ScheduledTaskView>, Failure> {
    tasks::save_task(&core, id, draft).await
}

/// Asks, in the shell's own dialog, whether a scheduled task may run on its own: only the person's yes
/// there approves it, as it was shown, under the egress mode the app is in (S114, S067).
#[tauri::command]
#[specta::specta]
async fn ask_to_schedule(
    id: u32,
    core: tauri::State<'_, core::Core>,
    pickers: tauri::State<'_, SharedPickers>,
) -> Result<Vec<cc_ipc::ScheduledTaskView>, Failure> {
    tasks::ask_to_schedule(&core, pickers.inner().clone(), id).await
}

/// Deletes a scheduled task.
#[tauri::command]
#[specta::specta]
async fn delete_task(
    id: u32,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::ScheduledTaskView>, Failure> {
    tasks::delete_task(&core, id).await
}

/// Records the Word editor's settings, and reloads the window so its content security policy takes them.
#[tauri::command]
#[specta::specta]
async fn set_editor_settings(
    settings: cc_ipc::EditorSettingsView,
    core: tauri::State<'_, core::Core>,
    shared: tauri::State<'_, SharedEditorSettings>,
    window: tauri::WebviewWindow,
) -> Result<cc_ipc::EditorSettingsView, Failure> {
    let saved = commands::set_editor_settings(&core, settings).await?;
    if let Ok(mut s) = shared.0.write() {
        *s = EditorSettings {
            pictures: saved.pictures,
            harfbuzz: saved.harfbuzz,
        };
    }
    let _ = window.eval("location.reload()");
    Ok(saved)
}

/// The editor's settings as the window's pages load with them.
#[derive(Default, Clone)]
struct SharedEditorSettings(Arc<std::sync::RwLock<EditorSettings>>);

/// The project's checklist, given by a skill at its first use (S220, S226); none when it has none.
#[tauri::command]
#[specta::specta]
async fn checklist(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Option<cc_ipc::ChecklistView>, Failure> {
    core.read(move |reader| {
        let store = reader.open_project(&project).map_err(commands::fail)?;
        Ok(cc_app::checklist::checklist_in(&store)
            .map_err(commands::fail)?
            .map(|c| cc_ipc::ChecklistView {
                progress: c.progress(),
                skill: c.skill,
                items: c
                    .items
                    .into_iter()
                    .map(|i| cc_ipc::ChecklistItemView {
                        title: i.title,
                        weight: i.weight,
                        done: i.done,
                    })
                    .collect(),
            }))
    })
    .await
}

/// The skills in the box a person can start (S220), each with the kind starting it sets.
#[tauri::command]
#[specta::specta]
async fn start_skills(
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::StartSkillView>, Failure> {
    core.call(|app, _| Ok(start_views(app))).await
}

/// The skill a project was made to start and has not been asked with yet (S253): the project opens
/// with it started and its kind chosen, however often it is closed and opened before the first question.
/// None once a question is asked, the person takes it off, or the skill is no longer in the box.
#[tauri::command]
#[specta::specta]
async fn started_with(
    core: tauri::State<'_, core::Core>,
    project: String,
) -> Result<Option<cc_ipc::StartSkillView>, Failure> {
    core.call(move |app, _| {
        let name = app.started_with(&project).map_err(commands::fail)?;
        Ok(name.and_then(|n| start_views(app).into_iter().find(|s| s.name == n)))
    })
    .await
}

/// Keeps the skill a project opens started with (S253), or none when the person takes it off.
#[tauri::command]
#[specta::specta]
async fn start_project_with(
    core: tauri::State<'_, core::Core>,
    project: String,
    skill: Option<String>,
) -> Result<(), Failure> {
    core.call(move |app, _| {
        app.set_started_with(&project, skill.as_deref())
            .map_err(commands::fail)
    })
    .await
}

fn start_views(app: &cc_app::App) -> Vec<cc_ipc::StartSkillView> {
    {
        let (skills, _) = app.box_skills();
        skills
            .into_iter()
            .filter_map(|s| {
                let kind = s
                    .fields
                    .kind
                    .as_deref()
                    .map(|k| asking::kind_view(Some(k)))?;
                let words = asking::skill_words(&s.name);
                let asks = asking::skill_asks(&kind.key).to_string();
                Some(cc_ipc::StartSkillView {
                    name: s.name,
                    words,
                    description: s.short,
                    kind,
                    asks,
                })
            })
            .collect()
    }
}

/// The kinds a person can choose for a task, in order, each with whether it is source-checked (S184).
#[tauri::command]
#[specta::specta]
fn task_kinds() -> Vec<cc_ipc::KindView> {
    asking::kind_views()
}

/// Asks a question of a project, streaming each step over `on_frame` as it happens; returns how it
/// ended and, when delivered, the answer with numbered sources and how it was made.
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
async fn ask(
    project: String,
    question: String,
    after: Option<u32>,
    kind: Option<String>,
    open: Option<cc_ipc::OpenFileView>,
    on_frame: Channel<TurnFrame>,
    core: tauri::State<'_, core::Core>,
    asks: tauri::State<'_, Arc<asking::Asks>>,
    after_answer: tauri::State<'_, Arc<asking::AfterAnswer>>,
) -> Result<AskResult, Failure> {
    // A new question stops the review of an earlier answer (S099), and any improve pass still running
    // (S101): both work on the asker's thread, and a question never waits for them.
    after_answer.stop();
    let cancel = asks.start(&project);
    let answer = asking::ask(
        &core,
        project.clone(),
        question,
        after,
        kind,
        open,
        cancel,
        move |f| {
            let _ = on_frame.send(f);
        },
    )
    .await;
    asks.end(&project);
    // A delivered answer's run is reviewed in the background, once this command has handed the answer
    // to the window; the review asks nothing while lesson writing is off.
    if let Ok(AskResult {
        answer: Some(shown),
        ..
    }) = &answer
    {
        let (core, run, cancel) = (
            core.inner().clone(),
            shown.run.clone(),
            after_answer.reviews.switch(),
        );
        tauri::async_runtime::spawn(async move {
            let _ = asking::review(&core, project, run, cancel).await;
        });
    }
    answer
}

/// What ticking "Improve the harness with this task" would cost, for the tip beside the box (S101).
#[tauri::command]
#[specta::specta]
async fn improve_estimate(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ImproveEstimateView, Failure> {
    asking::improve_estimate(&core, project).await
}

/// Runs the improve pass on a delivered answer, by its run, streaming each stage over `on_frame`
/// (S101): a job of its own, with its own Stop and its own budget. Returns what it came to, with the
/// chosen output to show beside the first answer.
#[tauri::command]
#[specta::specta]
async fn improve(
    project: String,
    run: String,
    on_frame: Channel<cc_ipc::ImproveFrame>,
    core: tauri::State<'_, core::Core>,
    after_answer: tauri::State<'_, Arc<asking::AfterAnswer>>,
) -> Result<cc_ipc::ImprovedView, Failure> {
    let passes = &after_answer.passes;
    let (id, cancel) = passes.start(&project);
    let pass = asking::improve(&core, project.clone(), run, cancel, move |f| {
        let _ = on_frame.send(f);
    })
    .await;
    passes.end(&project, id);
    pass
}

/// Stops the improve pass running on a project; the first result stands. False if none runs (S101).
#[tauri::command]
#[specta::specta]
fn cancel_improve(
    project: String,
    after_answer: tauri::State<'_, Arc<asking::AfterAnswer>>,
) -> bool {
    after_answer.passes.cancel(&project)
}

/// Stops the question running on a project; its run ends "Stopped" within a second. False if none runs.
#[tauri::command]
#[specta::specta]
fn cancel_ask(project: String, asks: tauri::State<'_, Arc<asking::Asks>>) -> bool {
    asks.cancel(&project)
}

/// The project's chat on the line through a turn to its newest, or the newest line: each turn's question,
/// its answer and its branches (S028).
#[tauri::command]
#[specta::specta]
async fn chat(
    project: String,
    through: Option<u32>,
    core: tauri::State<'_, core::Core>,
) -> Result<Vec<cc_ipc::ChatTurnView>, Failure> {
    asking::chat(&core, project, through).await
}

/// Searches the person's chats (S115): in the open project, or in every project with `all`. A hit opens
/// the chat at its turn through `chat`; a Private project not open shows its title and name only.
#[tauri::command]
#[specta::specta]
async fn search_chats(
    words: String,
    all: bool,
    opened: Option<String>,
    core: tauri::State<'_, core::Core>,
) -> Result<cc_ipc::ChatSearchView, Failure> {
    asking::search_chats(&core, words, all, opened).await
}

/// The project's last delivered answer, for reopening it.
#[tauri::command]
#[specta::specta]
async fn last_answer(
    project: String,
    core: tauri::State<'_, core::Core>,
) -> Result<Option<AnswerView>, Failure> {
    asking::last_answer(&core, project).await
}

/// Opens the data folder for the window: the app's own with the system keychain, or, in a `dev-keychain`
/// build, the folder named by `CC_DATA_DIR` with keys in plain files there (refused without it). The keys
/// are unlocked here, in the shell, and handed to the app in memory; what protects the data key is kept
/// for Settings (S106). A class (c) call is confirmed in `shell`'s native dialog (S067), and a class (b)
/// call is answered on `cards`, the window's approval cards (S190).
fn open_data(
    app: &tauri::AppHandle,
    shell: SharedPickers,
    cards: Arc<cards::Cards>,
) -> (core::Core, DataRoot, keys::KeyGuard, recovery::Unlocker) {
    #[cfg(feature = "dev-keychain")]
    let (root, keychain): (Option<std::path::PathBuf>, Box<dyn cc_keychain::Keychain>) = {
        let root = std::env::var_os("CC_DATA_DIR").map(std::path::PathBuf::from);
        let kc = cc_keychain::DevKeychain::new(root.as_deref(), "CC_DATA_DIR");
        eprintln!("{}", kc.warning());
        (root, Box::new(kc))
    };
    #[cfg(not(feature = "dev-keychain"))]
    let (root, keychain) = (
        app.path().app_data_dir().ok(),
        cc_keychain::system_keychain(),
    );
    let _ = app;
    // The computer's hardware key wraps the data key where there is one; a development build's plain
    // files are never wrapped.
    let hardware = if cfg!(feature = "dev-keychain") {
        None
    } else {
        cc_keychain::system_hardware_key()
    };
    // The keychain is kept, so a search engine's API key is read from it when a search runs (S079).
    let keychain: Arc<dyn cc_keychain::Keychain> = Arc::from(keychain);
    let hardware: Option<Arc<dyn cc_keychain::HardwareKey>> = hardware.map(Arc::from);
    // Both are kept too for a recovery code's keys, which are put into them (S107).
    let unlocker = recovery::Unlocker {
        keychain: keychain.clone(),
        hardware: hardware.clone(),
    };
    let named = DataRoot(root.clone());
    let guard = keys::KeyGuard::default();
    let found = guard.clone();
    let core = core::Core::start(move || {
        let root = root.ok_or_else(|| {
            Failure::from(
                checks::DataFolderError::NoFolder("no data folder was named".into()).entry(),
            )
        })?;
        // The window's app (`for_the_window`), with the keychain a search engine's API key is read from
        // when a search runs (S079), behind the search's own port.
        keys::open(root, keychain.as_ref(), hardware.as_deref(), &found).map(|a| {
            for_the_window(a, shell)
                .with_card(Arc::new(cards::ShellCard(cards)))
                .with_search_keys(Arc::new(keys::SearchKeys::new(keychain.clone())))
        })
    });
    (core, named, guard, unlocker)
}

/// The app as the window runs it: a class (c) call is confirmed in the shell's own dialog, never by the
/// window (S067), each mapped file is read in the parser worker, this program started again in the
/// sandbox (S042), the tier B module code this build compiles in is registered (S117), and its runs
/// are offered the file tools (S209). Public for
/// the test that maps through it with a program that is a worker (`tests/window_map_in_worker.rs`).
pub fn for_the_window(app: cc_app::App, shell: Arc<dyn pickers::Pickers>) -> cc_app::App {
    app.with_confirm(Arc::new(pickers::ShellConfirm(shell)))
        .parsing_in_worker()
        .with_tier_b(tier_b())
        // A run in the window is offered the file tools (S209, S338), whatever its kind (the product
        // owner's ruling of 30 November 2026): it reads a file of the Working Folder, a Wiki page among
        // them, and changes one only on the person's yes. Keeping them for the kinds that change files
        // ([`cc_app::App::with_file_tools_for_file_kinds`]) is built and left off.
        .with_file_tools()
}

/// The tier B module crates this build compiles in, each registered under its module's id (S117): only
/// a composition root names one. None ships yet, so a tier B manifest is installed but off.
pub fn tier_b() -> cc_app::modules::Registry {
    cc_app::modules::Registry::new()
}

/// Folders and files dropped from the Finder onto the window, held by the core as drop `id` (S161): the
/// window says where they go with `add_dropped`, naming them only by their names.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct FoldersDropped {
    pub id: u32,
    pub names: Vec<String>,
    /// Where in the window it was dropped, in the window's own pixels, so a view can tell a drop onto
    /// itself, such as the composer's (S028).
    pub x: f64,
    pub y: f64,
}

/// The person chose Save when the window was closing or the app quitting with unsaved edits: the window
/// saves, then calls `close_after_save` (S163).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, Event)]
pub struct SaveThenClose {
    pub quit: bool,
}

/// The person chose the light or the dark theme, in Settings: every window follows (S167).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, Event)]
pub struct ThemeChanged {
    pub dark: bool,
}

/// A scheduled task's run paused, or could not run (S114): every window shows a notice naming the task and
/// why, with "Review".
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, Event)]
pub struct TaskPaused {
    pub paused: cc_ipc::TaskPausedView,
}

/// Sent once the app's window is ready.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, Event)]
pub struct Ready {
    pub version: String,
}

/// The typed IPC surface: every command and event the window may use.
pub fn ipc() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            app_info,
            check_data_folder,
            start_count,
            cancel_job,
            list_projects,
            new_project,
            sharing_words,
            set_sharing,
            map_deep,
            set_map_deep,
            project_sources,
            project_folders,
            change_folder,
            add_folder,
            add_dropped,
            pick_folder,
            working_document,
            choose_working_document,
            create_working_document,
            clear_working_document,
            open_working_document,
            working_document_stamp,
            back_up_working_document,
            draft_working_document,
            save_working_document,
            plan_answer_insert,
            open_working_in_word,
            set_unsaved,
            ask_unsaved,
            close_after_save,
            open_document_file,
            rename_project,
            delete_project,
            export_project,
            theme,
            set_theme,
            open_settings,
            web_pages,
            unread_pages,
            read_again,
            add_web_address,
            remove_web_page,
            working_files,
            window_layout,
            set_window_layout,
            check_new_project,
            make_new_project,
            pick_word_file,
            ask_backup,
            dropped_folders,
            draw_on_warning,
            draw_on,
            cache_settings,
            set_cache_life,
            clear_cache,
            project_cache,
            map_project,
            map_again,
            map_new_files,
            extraction_budget,
            set_extraction_budget,
            add_on_modules,
            project_modules,
            set_project_module,
            set_main_module,
            module_suggestion,
            suggest_modules,
            accept_modules,
            decline_modules,
            project_angles,
            swap_angle,
            lessons,
            review_lesson,
            go_back,
            pin_lesson,
            start_fresh,
            undo_change,
            earlier_changes,
            profile,
            set_preference,
            forget_preference,
            keep_learning,
            undo_remembered,
            harness_settings,
            set_harness_setting,
            saved_hosts,
            list_hosts,
            models_offered,
            download_model,
            pull_offer,
            pull_model,
            chat,
            search_chats,
            add_dropped_documents,
            codex_search,
            graph_view,
            set_graph_view,
            create_document,
            document_types,
            take_document_type,
            choose_document_type,
            undo_file_change,
            causes_to_check,
            check_cause,
            answer_approval,
            answer_question,
            questions_waiting,
            notices,
            help,
            meaning_behind,
            in_app_models_notice,
            sandbox_off,
            key_protection,
            recovery,
            recover,
            restart_app,
            embed_project,
            add_host,
            remeasure_host,
            remove_host,
            readiness,
            check_models,
            pick_key_file,
            host_states,
            stop_all_on_host,
            tailnet_status,
            join_tailnet,
            leave_tailnet,
            set_host_trust,
            set_host_key,
            inspect_addon,
            install_addon,
            addons,
            codex_folder,
            set_codex_folder,
            organisation,
            set_organisation,
            dismiss_codex_folder_notice,
            search_engines,
            set_search_engine,
            set_searxng,
            set_search_key,
            set_role_pin,
            clear_role_pin,
            set_model_effort,
            graph_slice,
            graph_growth,
            work_graph,
            codex_tree,
            wiki_folder,
            codex_page,
            codex_node_page,
            annotate_codex_page,
            wiki_page_source,
            write_wiki_page,
            save_wiki_page,
            document_text,
            word_document,
            deck_slides,
            save_word_version,
            editor_font,
            open_in_word,
            editor_settings,
            set_editor_settings,
            updates,
            set_update_checks,
            check_for_update,
            download_update,
            scheduled_tasks,
            save_task,
            ask_to_schedule,
            delete_task,
            ask,
            task_kinds,
            start_skills,
            started_with,
            start_project_with,
            checklist,
            cancel_ask,
            improve_estimate,
            improve,
            cancel_improve,
            last_answer
        ])
        .events(collect_events![
            Ready,
            FoldersDropped,
            SaveThenClose,
            ThemeChanged,
            TaskPaused,
            questions::QuestionAsked
        ])
        // The views' types, exported ahead of the commands that will carry them (Phase 2), so the
        // window can be built against them now.
        .typ::<cc_ipc::ProjectSummary>()
        .typ::<cc_ipc::HostView>()
        .typ::<cc_ipc::TurnFrame>()
        .typ::<cc_ipc::AnswerView>()
        .typ::<cc_ipc::GraphSlice>()
        .typ::<cc_ipc::CodexTree>()
        .typ::<cc_ipc::CodexPageView>()
        .typ::<cc_ipc::Failure>()
        .typ::<cc_ipc::EditorSettingsView>()
        .typ::<cc_ipc::CacheSettingsView>()
        .typ::<cc_ipc::KeyProtectionView>()
        .typ::<cc_ipc::SourceView>()
        .typ::<cc_ipc::FolderView>()
        .typ::<cc_ipc::ProjectCacheView>()
}

/// Writes the window's TypeScript, generated from the IPC surface, to `path`.
pub fn write_bindings(path: &std::path::Path) -> Result<(), String> {
    // The window makes a job's channel through the bindings too, so they stay its only way to the core.
    let ts = specta_typescript::Typescript::default()
        .header("export { Channel } from \"@tauri-apps/api/core\";");
    ipc()
        .export(ts, path)
        .map_err(|e| format!("could not generate the bindings: {e}"))
}

/// The Word editor's two settings (ADR 0080): pictures in documents, on by default, and HarfBuzz text
/// shaping, off by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorSettings {
    pub pictures: bool,
    pub harfbuzz: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            pictures: true,
            harfbuzz: false,
        }
    }
}

/// The window's content security policy with the editor's settings applied (ADR 0080): pictures add
/// `blob:` to `img-src`; HarfBuzz adds `'wasm-unsafe-eval'` to `script-src` and `'self'` to
/// `connect-src`. Nothing else changes, and a setting turned off adds nothing.
pub fn editor_csp(csp: &str, settings: EditorSettings) -> String {
    let mut directives: Vec<String> = csp
        .split(';')
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty())
        .collect();
    let mut add = |name: &str, source: &str| match directives
        .iter_mut()
        .find(|d| d.split_whitespace().next() == Some(name))
    {
        Some(d) if !d.split_whitespace().any(|s| s == source) => {
            d.push(' ');
            d.push_str(source);
        }
        Some(_) => {}
        None => directives.push(format!("{name} {source}")),
    };
    if settings.pictures {
        add("img-src", "blob:");
    }
    if settings.harfbuzz {
        add("script-src", "'wasm-unsafe-eval'");
        add("connect-src", "'self'");
    }
    directives.join("; ")
}

/// Whether the window may navigate to `url`: only its own origin, never an outside page (ADR 0044). The
/// development server's origin is allowed only in a debug build.
pub fn is_own_origin(url: &str) -> bool {
    is_own_origin_in(url, cfg!(debug_assertions))
}

/// [`is_own_origin`] for a debug build (`dev`) or a release one.
pub fn is_own_origin_in(url: &str, dev: bool) -> bool {
    const APP: [&str; 2] = ["tauri://localhost", "http://tauri.localhost"];
    const DEV_SERVER: &str = "http://localhost:5173";
    APP.iter()
        .copied()
        .chain(dev.then_some(DEV_SERVER))
        .any(|origin| {
            url == origin
                || url
                    .strip_prefix(origin)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
}

/// Starts the app.
pub fn run() {
    let ipc = ipc();
    let editor = SharedEditorSettings::default();
    let drops = Arc::new(pickers::Drops::default());
    let unsaved = Arc::new(pickers::Unsaved::default());
    let leaving = unsaved.clone();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::new(jobs::Jobs::default()))
        .manage(drops.clone())
        .manage(pickers::KeyFiles::default())
        .manage(unsaved.clone())
        .manage(Arc::new(asking::Asks::default()))
        .manage(Arc::new(questions::Questions::default()))
        .manage(Arc::new(asking::AfterAnswer::default()))
        .manage(editor.clone())
        .manage(Arc::new(updates::Updates::for_this_build()))
        .invoke_handler(ipc.invoke_handler())
        .setup(move |app| {
            ipc.mount_events(app);
            // The look line (S236): a development window started with it on answers its dialogs from a script.
            let shell: SharedPickers = match look::folder() {
                // A question with no scripted answer is asked in the window, as a person meets it (S278).
                Some(dir) => Arc::new(look::ScriptedPickers::with_window(
                    dir,
                    Arc::new(TauriPickers(app.handle().clone())),
                )),
                None => Arc::new(TauriPickers(app.handle().clone())),
            };
            app.manage::<SharedPickers>(shell.clone());
            // The window's approval cards (S190): the app asks on them, and `answer_approval` answers.
            let cards = Arc::new(cards::Cards::default());
            app.manage(cards.clone());
            let (core, root, guard, unlocker) = open_data(app.handle(), shell, cards);
            app.manage(core);
            app.manage(root);
            app.manage(guard);
            app.manage(unlocker);
            // The person's editor settings, read before the window's first page loads.
            if let Some(core) = app.try_state::<core::Core>()
                && let Ok(s) = tauri::async_runtime::block_on(commands::editor_settings(&core))
                && let Ok(mut shared) = editor.0.write()
            {
                *shared = EditorSettings {
                    pictures: s.pictures,
                    harfbuzz: s.harfbuzz,
                };
            }
            // Scheduled tasks run while the app is open, its window shown or closed to the tray (S114); a
            // run that pauses is told to every window.
            if let Some(core) = app.try_state::<core::Core>() {
                let handle = app.handle().clone();
                tasks::start(core.inner().clone(), move |paused| {
                    let _ = TaskPaused { paused }.emit(&handle);
                });
            }
            if let Err(e) = tray(app) {
                eprintln!("Causal Companion: the tray icon could not be made ({e}).");
            }
            // Updates are checked at launch only when the person's setting allows it (S112).
            if let Some(core) = app.try_state::<core::Core>() {
                let core = core.inner().clone();
                let updates = app.state::<Arc<updates::Updates>>().inner().clone();
                tauri::async_runtime::spawn(async move {
                    let _ = updates.at_launch(&core).await;
                });
            }
            let settings = editor.clone();
            let main = tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
                .title("Causal Companion")
                .inner_size(1280.0, 800.0)
                .min_inner_size(900.0, 600.0)
                .on_navigation(|url| is_own_origin(url.as_str()))
                // Each page loads under the app's CSP with the editor's settings applied (ADR 0080).
                .on_web_resource_request(move |_request, response| {
                    let s = settings.0.read().map(|s| *s).unwrap_or_default();
                    let header = tauri::http::header::CONTENT_SECURITY_POLICY;
                    if let Some(csp) = response
                        .headers()
                        .get(&header)
                        .and_then(|v| v.to_str().ok())
                        && let Ok(v) = tauri::http::HeaderValue::from_str(&editor_csp(csp, s))
                    {
                        response.headers_mut().insert(header, v);
                    }
                });
            // The look line (S236): a development window started with it on keeps running while other windows
            // cover it, so a script can look at it without the person bringing it forward (macOS 14 and later).
            let main = if cfg!(debug_assertions) && std::env::var_os("LOOK_TOKEN_FILE").is_some() {
                main.background_throttling(
                    tauri::utils::config::BackgroundThrottlingPolicy::Disabled,
                )
            } else {
                main
            };
            main.build()?;
            // A drop from the Finder reaches the core through the shell's own event, with its paths (S161).
            let handle = app.handle().clone();
            if let Some(window) = app.get_webview_window("main") {
                let scaled = window.clone();
                window.on_window_event(move |event| match event {
                    tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop {
                        paths,
                        position,
                    }) if !paths.is_empty() => {
                        let names = paths.iter().map(|p| pickers::name_of(p)).collect();
                        let id = drops.keep(paths.clone());
                        let at = position.to_logical::<f64>(scaled.scale_factor().unwrap_or(1.0));
                        let _ = FoldersDropped {
                            id,
                            names,
                            x: at.x,
                            y: at.y,
                        }
                        .emit(&handle);
                    }
                    // Closing with unsaved edits asks first (S163).
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        match unsaved.get() {
                            Some(name) => ask_before_leaving(&handle, name, false),
                            // Closed, the app goes on in the tray (S114).
                            None => {
                                if let Some(w) = handle.get_webview_window("main") {
                                    to_the_tray(&w, false);
                                }
                            }
                        }
                    }
                    _ => {}
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| panic!("Causal Companion could not start: {e}"))
        .run(move |app, event| match event {
            // Quitting with unsaved edits asks first (S163).
            tauri::RunEvent::ExitRequested { api, code, .. } if code.is_none() => {
                if let Some(name) = leaving.get() {
                    api.prevent_exit();
                    ask_before_leaving(app, name, true);
                }
            }
            // The Dock's icon clicked shows the window closed to the tray (S114).
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => show_main(app),
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A parser that reads in this process and says its files were read outside the sandbox, as the
    /// parser worker says when it or the sandbox fails its check.
    struct Outside;

    impl cc_ingest::Parser for Outside {
        fn parse(
            &self,
            kind: &str,
            path: &std::path::Path,
            bytes: Vec<u8>,
            caps: &cc_ingest::Caps,
        ) -> Result<cc_ingest::ParseOut, cc_ingest::FileProblem> {
            cc_ingest::InProcess.parse(kind, path, bytes, caps)
        }

        fn unconfined(&self) -> Option<String> {
            Some("Files were read in the app itself, outside the sandbox: a test's parser.".into())
        }
    }

    /// A map whose files were read outside the sandbox tells the window so, with why, in its last frame
    /// (S042). The words are the parser's: the parser worker's own, where it or the sandbox fails its
    /// check, are tested in `cc-ingest`, and that the window's app reads through that worker in
    /// `tests/window_map_in_worker.rs`.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_map_read_outside_the_sandbox_says_so_in_its_last_frame() {
        use std::sync::atomic::AtomicBool;
        let t = cc_store::testing::TempDir::new("window-outside").expect("temp");
        let folder = t.path().join("folder");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("memo.md"), "# Memo\n\nThe parts arrived late.").expect("memo");
        let root = t.path().join("data");
        let core = core::Core::start(move || {
            cc_app::App::open(
                root,
                &cc_app::Keys::generate(),
                cc_app::IfMissing::Create,
                core::HOLDER,
            )
            .map(|a| a.with_parser(Arc::new(Outside)))
            .map_err(commands::open_failure)
        });
        let p = commands::new_project(&core, "Demo".into(), folder.display().to_string())
            .await
            .expect("made");
        let last =
            commands::map_project(&core, 1, p.id, Arc::new(AtomicBool::new(false)), |_| true)
                .await
                .expect("mapped");
        let cc_ipc::JobFrame::Finished { words, notes, .. } = last else {
            panic!("expected Finished, got {last:?}");
        };
        assert!(
            words.starts_with("Mapped Demo: 1 files seen, 1 read, 0 unchanged,"),
            "{words}"
        );
        assert!(
            notes
                .iter()
                .any(|n| n
                    == "Files were read in the app itself, outside the sandbox: a test's parser."),
            "{notes:?}"
        );
    }

    #[test]
    fn the_window_navigates_only_within_its_own_origin() {
        assert!(is_own_origin("tauri://localhost"));
        assert!(is_own_origin("tauri://localhost/index.html"));
        assert!(is_own_origin("http://tauri.localhost/"));
        assert!(!is_own_origin("https://example.com/"));
        assert!(!is_own_origin("http://localhost:5173.evil.example/"));
        assert!(!is_own_origin("tauri://localhost.evil/"));
        assert!(!is_own_origin("file:///etc/passwd"));
    }

    #[test]
    fn the_development_server_is_allowed_only_in_a_debug_build() {
        assert!(is_own_origin_in("http://localhost:5173/", true));
        assert!(!is_own_origin_in("http://localhost:5173/", false));
        assert!(!is_own_origin_in("http://localhost:5173", false));
        assert!(is_own_origin_in("tauri://localhost/index.html", false));
        assert_eq!(
            is_own_origin("http://localhost:5173/"),
            cfg!(debug_assertions),
            "the window's own rule follows the build"
        );
    }

    /// The content security policy is proportionate (ADR 0117): text never runs as script (no inline or outside
    /// script, no eval, Trusted Types required), and nothing reaches outside; the 3D libraries may add their own
    /// styles, so Tauri is told not to add a nonce to `style-src`, which would void `'unsafe-inline'`.
    #[test]
    fn the_csp_runs_no_text_as_script() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        let security = &conf["app"]["security"];
        let csp = &security["csp"];
        let all = csp.to_string();
        assert!(
            !all.contains("http://*") && !all.contains("https:") && !all.contains("'*'"),
            "no outside source: {all}"
        );
        assert_eq!(csp["script-src"], "'self'");
        assert_eq!(csp["style-src"], "'self' 'unsafe-inline'");
        let unsafe_in: Vec<&str> = csp
            .as_object()
            .expect("csp as directives")
            .iter()
            .filter(|(_, v)| v.as_str().unwrap_or_default().contains("unsafe-"))
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            unsafe_in,
            ["style-src"],
            "an unsafe-* source in style-src alone"
        );
        assert_eq!(
            security["dangerousDisableAssetCspModification"],
            serde_json::json!(["style-src"]),
            "Tauri still hashes and nonces scripts"
        );
        assert_ne!(security["freezePrototype"], true);
        assert_eq!(csp["object-src"], "'none'");
        assert_eq!(csp["frame-ancestors"], "'none'");
        assert_eq!(csp["connect-src"], "ipc: http://ipc.localhost");
        assert_eq!(csp["require-trusted-types-for"], "'script'");
        assert_eq!(conf["app"]["withGlobalTauri"], false);
    }

    /// S090: a save whose edit falls inside another party's tracked change is refused, since the editor
    /// writes it as theirs (S084's finding); an unedited save, and an edit elsewhere, pass.
    #[test]
    fn an_edit_inside_another_partys_change_is_refused() {
        let read = |name: &str| {
            std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../samples/docx/editor-spike")
                    .join(name),
            )
            .expect("fixture")
        };
        let original = read("structured-marked.docx");
        assert_eq!(
            commands::their_changes_edited(&original, &read("structured-marked.edited.docx"))
                .as_deref(),
            Some("Other Side (invented)")
        );
        assert_eq!(
            commands::their_changes_edited(&original, &read("structured-marked.unedited.docx")),
            None
        );
        let answer = read("drafted-answer.docx");
        assert_eq!(
            commands::their_changes_edited(&answer, &read("drafted-answer.edited.docx")),
            None,
            "a file with no one's tracked changes"
        );
    }

    /// ADR 0080: by default the editor's pictures widen `img-src` by `blob:` alone; HarfBuzz, when turned
    /// on, adds WebAssembly and the app's own files, and nothing reaches outside.
    #[test]
    fn the_editors_settings_widen_the_csp_by_their_own_sources_only() {
        let csp = "default-src 'self'; script-src 'self' 'sha256-abc'; img-src 'self' data:; connect-src ipc: http://ipc.localhost; object-src 'none'";
        let pictures = editor_csp(csp, EditorSettings::default());
        assert_eq!(
            pictures,
            "default-src 'self'; script-src 'self' 'sha256-abc'; img-src 'self' data: blob:; connect-src ipc: http://ipc.localhost; object-src 'none'"
        );
        let both = editor_csp(
            csp,
            EditorSettings {
                pictures: true,
                harfbuzz: true,
            },
        );
        assert!(both.contains("script-src 'self' 'sha256-abc' 'wasm-unsafe-eval'"));
        assert!(both.contains("connect-src ipc: http://ipc.localhost 'self'"));
        let none = editor_csp(
            csp,
            EditorSettings {
                pictures: false,
                harfbuzz: false,
            },
        );
        assert_eq!(none, csp);
        assert!(!both.contains("unsafe-eval'") || both.contains("'wasm-unsafe-eval'"));
        assert!(!both.contains("https:") && !both.contains('*'));
        assert_eq!(
            editor_csp(&pictures, EditorSettings::default()),
            pictures,
            "applied once"
        );
    }

    /// Spike S4's window (the `editor_spike` example) runs under the app's own security settings, so
    /// what it reports the CSP refusing as script is what the app would refuse. The spike kept the stricter
    /// styles and frozen prototype of its day (ADR 0117 loosened only those in the app), so it refuses no
    /// less than the app does.
    #[test]
    fn the_editor_spike_has_the_apps_csp() {
        let read = |s: &str| serde_json::from_str::<serde_json::Value>(s).expect("config");
        let app = read(include_str!("../tauri.conf.json"));
        let spike = read(include_str!("../editor-spike/tauri.conf.json"));
        let directives = |conf: &serde_json::Value| {
            let mut csp = conf["app"]["security"]["csp"]
                .as_object()
                .expect("csp")
                .clone();
            let style = csp.remove("style-src");
            (csp, style)
        };
        let (app_csp, app_style) = directives(&app);
        let (spike_csp, spike_style) = directives(&spike);
        assert_eq!(app_csp, spike_csp, "every directive but style-src");
        assert_eq!(app_style, Some(serde_json::json!("'self' 'unsafe-inline'")));
        assert_eq!(spike_style, Some(serde_json::json!("'self'")));
        assert_eq!(
            app["app"]["withGlobalTauri"],
            spike["app"]["withGlobalTauri"]
        );
    }

    /// The window's capability grants core defaults only: no file system, shell or HTTP plugin.
    #[test]
    fn the_capability_grants_no_plugins() {
        let cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/main.json")).expect("capability");
        let perms = cap["permissions"].as_array().expect("permissions");
        for p in perms {
            let p = p.as_str().unwrap_or_default();
            assert!(p.starts_with("core:"), "only core permissions: {p}");
        }
    }

    /// The window's bindings must match the Rust types. `UPDATE_BINDINGS=1 cargo test -p causal-companion`
    /// rewrites them; the gate fails until the window follows any change.
    #[test]
    fn bindings_are_current() {
        let path = std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../ui/src/bindings.ts"
        ));
        if std::env::var_os("UPDATE_BINDINGS").is_some() {
            write_bindings(path).expect("write bindings");
            return;
        }
        let fresh = std::env::temp_dir().join(format!("cc-bindings-{}.ts", std::process::id()));
        write_bindings(&fresh).expect("bindings");
        let generated = std::fs::read_to_string(&fresh).expect("read generated bindings");
        let _ = std::fs::remove_file(&fresh);
        let committed = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            committed == generated,
            "apps/ui/src/bindings.ts is out of date: run `UPDATE_BINDINGS=1 cargo test -p causal-companion bindings`"
        );
    }
}
