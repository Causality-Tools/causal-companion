//! Checks the window runs at launch: each passes calmly, saying what it checked, or fails with its catalogue
//! entry. Tauri-free, so it can move to the shared wiring crate in Phase 2.

use cc_catalogue::{Catalogued, Entry};
use cc_ipc::Checked;
use std::path::Path;

/// Why the data folder check failed. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataFolderError {
    /// The system named no folder for the app's data.
    NoFolder(String),
    /// The folder could not be made, written or read back.
    NotWritable { path: String, why: String },
}

impl Catalogued for DataFolderError {
    fn entry(&self) -> Entry {
        match self {
            DataFolderError::NoFolder(why) => Entry::new(
                "desktop/no-data-folder",
                format!("This computer gave the app no folder for its data ({why})."),
                "Restart the app; if it happens again, report it with what you were doing.",
            ),
            DataFolderError::NotWritable { path, why } => Entry::new(
                "desktop/data-folder-not-writable",
                format!("The app can't write to its data folder, {path} ({why})."),
                "Check the disk has space and that you can write to that folder, then restart the app.",
            ),
        }
    }
}

/// The data folder exists, or can be made, and a file written there reads back the same.
pub fn data_folder(dir: &Path) -> Result<Checked, DataFolderError> {
    let fail = |e: std::io::Error| DataFolderError::NotWritable {
        path: dir.display().to_string(),
        why: e.to_string(),
    };
    std::fs::create_dir_all(dir).map_err(fail)?;
    let probe = dir.join(".write-check");
    std::fs::write(&probe, b"ok").map_err(fail)?;
    let back = std::fs::read(&probe).map_err(fail)?;
    std::fs::remove_file(&probe).map_err(fail)?;
    if back != b"ok" {
        return Err(DataFolderError::NotWritable {
            path: dir.display().to_string(),
            why: "what was written did not read back the same".into(),
        });
    }
    Ok(Checked {
        what: format!("The data folder can be written to: {}", dir.display()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("cc-desktop-{name}-{}", std::process::id()))
    }

    #[test]
    fn a_writable_folder_passes_saying_what_was_checked() {
        let dir = temp("ok").join("data");
        let checked = data_folder(&dir).expect("passes");
        assert_eq!(
            checked.what,
            format!("The data folder can be written to: {}", dir.display())
        );
        assert!(!dir.join(".write-check").exists(), "the probe is removed");
        let _ = std::fs::remove_dir_all(temp("ok"));
    }

    #[test]
    fn a_folder_that_cannot_be_made_fails_with_its_words() {
        // A file where the folder should be: the folder can never be made.
        let file = temp("blocked");
        std::fs::write(&file, b"not a folder").expect("file");
        let err = data_folder(&file.join("data")).expect_err("fails");
        let e = err.entry();
        assert_eq!(e.problem, "desktop/data-folder-not-writable");
        assert!(
            e.message.starts_with(&format!(
                "The app can't write to its data folder, {}",
                file.join("data").display()
            )),
            "{}",
            e.message
        );
        assert_eq!(
            e.next_step,
            "Check the disk has space and that you can write to that folder, then restart the app."
        );
        let _ = std::fs::remove_file(&file);
    }
}
