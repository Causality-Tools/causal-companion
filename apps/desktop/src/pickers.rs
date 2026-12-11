//! The system's own dialogs and the Finder's drops (S161, ADR 0084): every folder and file is chosen in
//! macOS's own dialog, opened by the core, or dragged in, and the core receives the path. The window never
//! takes or types one. Tauri-free: the app hands the commands its dialogs as a [`Pickers`], and tests a fake.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The system's own dialogs. Each blocks until the person answers, so the commands call them off the
/// async runtime's threads. `None` is Cancel.
pub trait Pickers: Send + Sync + 'static {
    /// The folder dialog.
    fn folder(&self, title: &str) -> Option<PathBuf>;
    /// The file dialog at `at`, Word files only.
    fn word_file(&self, title: &str, at: &Path) -> Option<PathBuf>;
    /// The backup warning, every time an existing file is chosen as the Working Document (S162).
    fn backup_warning(&self, name: &str) -> BackupAnswer;
    /// A question with a yes and Cancel, the yes's words given; whether the person said yes.
    fn ask(&self, title: &str, words: &str, yes: &str) -> bool;
    /// "Save changes to <name>?", with Save (the default), Don't save and Cancel (S163).
    fn unsaved(&self, name: &str) -> cc_ipc::UnsavedAnswer;
    /// A deletion asked about, Cancel the default; whether the person chose Delete (S167).
    fn confirm_delete(&self, title: &str, words: &str) -> bool;
    /// A call that cannot be taken back, asked about (S067): its buttons [`cc_app::confirm::BUTTONS`],
    /// "Don't allow" the default; whether the person chose Allow. Closed any other way, it is a no.
    fn destructive(&self, title: &str, words: &str) -> bool;
    /// A change to files of the Working Folder, asked about (ADR 0124, S353): the same two buttons,
    /// "Don't allow" the default, with Allow drawn as an ordinary yes, since the change is kept and can
    /// be undone. Asked as [`Pickers::destructive`] is unless the shell draws it otherwise.
    fn changes_files(&self, title: &str, words: &str) -> bool {
        self.destructive(title, words)
    }
}

/// The shell's native dialog, as the app confirms a class (c) call in it (S067): drawn by the system off
/// the async runtime's threads, its words the plain action, the exact text and who receives it. The
/// window's script can neither open it (its capability grants no dialog) nor answer it, and no window
/// command makes the approval: only this dialog's Allow does, inside the core.
pub struct ShellConfirm(pub std::sync::Arc<dyn Pickers>);

impl cc_app::Confirm for ShellConfirm {
    fn confirm(&self, ask: cc_app::Confirmation) -> cc_app::confirm::Answering {
        let pickers = self.0.clone();
        Box::pin(async move {
            let shown = tokio::task::spawn_blocking(move || match ask.about {
                cc_app::About::Call => pickers.destructive(&ask.title(), &ask.words()),
                // A change to files can be undone, and is not drawn as one that cannot.
                _ => pickers.changes_files(&ask.title(), &ask.words()),
            })
            .await;
            match shown {
                Ok(true) => cc_app::Confirmed::Allowed,
                Ok(false) => cc_app::Confirmed::NotAllowed,
                Err(e) => cc_app::Confirmed::Failed(if e.is_panic() {
                    "it stopped before an answer".into()
                } else {
                    "it was closed before an answer".into()
                }),
            }
        })
    }
}

/// The unsaved-changes question's buttons, in order: the first is the default.
pub const UNSAVED_BUTTONS: [&str; 3] = ["Save", "Don't save", "Cancel"];

/// The unsaved-changes question for a document.
pub fn unsaved_title(name: &str) -> String {
    format!("Save changes to {name}?")
}

/// The Working Document with unsaved edits in the window, by name, as the window last said: asked
/// about before the window closes or the app quits.
#[derive(Default)]
pub struct Unsaved(Mutex<Option<String>>);

impl Unsaved {
    pub fn set(&self, name: Option<String>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = name;
    }
    pub fn get(&self) -> Option<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// What the person answered to the backup warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupAnswer {
    /// "Make a backup copy and continue", the default.
    Make,
    /// "I have a backup".
    Have,
    Cancel,
}

/// The backup warning's words and buttons, in order: the first is the default.
pub const BACKUP_BUTTONS: [&str; 3] = [
    "Make a backup copy and continue",
    "I have a backup",
    "Cancel",
];

/// The backup warning's title for a file.
pub fn backup_title(name: &str) -> String {
    format!("Make a backup of {name} first")
}

/// What the backup warning says under its title.
pub const BACKUP_WORDS: &str = "The app saves your edits into this file, as Word does. A backup copy keeps the original as it is now.";

/// The folders and files last dropped from the Finder, held by the core under a number, so the window
/// says only where they go and never handles a path.
#[derive(Default)]
pub struct Drops(Mutex<(u32, Vec<PathBuf>)>);

impl Drops {
    /// Keeps a drop; its number, for the window to name it back.
    pub fn keep(&self, paths: Vec<PathBuf>) -> u32 {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        held.0 = held.0.wrapping_add(1);
        held.1 = paths;
        held.0
    }

    /// The drop numbered `id`, once: taken so it is added only once. `None` when a later drop replaced it.
    pub fn take(&self, id: u32) -> Option<Vec<PathBuf>> {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        (held.0 == id && !held.1.is_empty()).then(|| std::mem::take(&mut held.1))
    }
}

/// What a dropped path's name reads as, for the window: its last part.
pub fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
pub mod testing {
    use super::*;

    /// Dialogs that answer as told: a folder, a Word file, or Cancel; the backup warning's answer; yes
    /// or no to a question. Each records where it opened or what it asked.
    pub struct FakePickers {
        pub folder: Option<PathBuf>,
        pub word_file: Option<PathBuf>,
        pub backup: BackupAnswer,
        pub unsaved: cc_ipc::UnsavedAnswer,
        pub yes: bool,
        pub opened_at: Mutex<Vec<PathBuf>>,
        pub asked: Mutex<Vec<String>>,
    }

    impl Default for FakePickers {
        fn default() -> Self {
            Self {
                folder: None,
                word_file: None,
                backup: BackupAnswer::Cancel,
                unsaved: cc_ipc::UnsavedAnswer::Cancel,
                yes: false,
                opened_at: Mutex::default(),
                asked: Mutex::default(),
            }
        }
    }

    impl Pickers for FakePickers {
        fn folder(&self, _title: &str) -> Option<PathBuf> {
            self.folder.clone()
        }
        fn word_file(&self, _title: &str, at: &Path) -> Option<PathBuf> {
            self.opened_at
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(at.to_path_buf());
            self.word_file.clone()
        }
        fn backup_warning(&self, name: &str) -> BackupAnswer {
            self.asked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(backup_title(name));
            self.backup
        }
        fn ask(&self, title: &str, words: &str, yes: &str) -> bool {
            self.asked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!("{title} | {words} | {yes}"));
            self.yes
        }
        fn confirm_delete(&self, title: &str, words: &str) -> bool {
            self.asked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!("{title} | {words}"));
            self.yes
        }
        fn destructive(&self, title: &str, words: &str) -> bool {
            self.asked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!("{title} | {words}"));
            self.yes
        }
        fn changes_files(&self, title: &str, words: &str) -> bool {
            self.asked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!("files | {title} | {words}"));
            self.yes
        }
        fn unsaved(&self, name: &str) -> cc_ipc::UnsavedAnswer {
            self.asked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(unsaved_title(name));
            self.unsaved
        }
    }
}
