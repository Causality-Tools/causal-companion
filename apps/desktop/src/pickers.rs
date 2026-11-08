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
}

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

    /// Dialogs that answer as told: a folder, a Word file, or Cancel. Each records where it opened.
    #[derive(Default)]
    pub struct FakePickers {
        pub folder: Option<PathBuf>,
        pub word_file: Option<PathBuf>,
        pub opened_at: Mutex<Vec<PathBuf>>,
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
    }
}
