//! The look line's dialogs (S236). A development window started with the look line on answers the system's
//! dialogs from a script, so a script can drive the whole window without a person at it. A question no script
//! answers is asked in the window's takeover, as a person meets it (S278); a folder or file dialog is not. The answers wait in
//! `<look>/answers.json`, a list taken from the front, each naming the dialog it is for; every dialog shown,
//! answered or not, is a line of `<look>/dialogs.jsonl`. A dialog with no answer waiting, or one for another
//! dialog, is cancelled and logged as unexpected, which `scripts/look.mjs` reports.
//!
//! The confirmation of a call that cannot be taken back (S067) is never scripted: it is the core's own
//! approval, so here it is always "Don't allow", logged. None of this is in a release build.

use crate::pickers::{BackupAnswer, Pickers};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The look line's folder, beside its token, when the line is on in a development build.
pub fn folder() -> Option<PathBuf> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let token = PathBuf::from(std::env::var_os("LOOK_TOKEN_FILE")?);
    token.parent().map(Path::to_path_buf)
}

/// Dialogs answered from `<look>/answers.json`.
pub struct ScriptedPickers {
    dir: PathBuf,
    lock: Mutex<()>,
    /// Where a question with no scripted answer is asked: the window's takeover (S278). The system's
    /// folder and file dialogs, and a call that cannot be taken back, never go there from a script.
    window: Option<std::sync::Arc<dyn Pickers>>,
}

impl ScriptedPickers {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            lock: Mutex::new(()),
            window: None,
        }
    }

    /// As [`ScriptedPickers::new`], with the window to ask a question no script answers.
    pub fn with_window(dir: PathBuf, window: std::sync::Arc<dyn Pickers>) -> Self {
        Self {
            window: Some(window),
            ..Self::new(dir)
        }
    }

    /// The next answer for a question, or the window to ask it in when no script answers it.
    fn question(&self, dialog: &str, title: &str) -> Result<Value, Option<&dyn Pickers>> {
        match self.next(dialog, title, self.window.is_some()) {
            Some(answer) => Ok(answer),
            None => Err(self.window.as_deref()),
        }
    }

    /// The next answer, if it is for `dialog`; the dialog logged either way, with what it was answered.
    fn answer(&self, dialog: &str, title: &str) -> Option<Value> {
        self.next(dialog, title, false)
    }

    /// As [`ScriptedPickers::answer`]; `in_window` when a dialog no script answers is asked in the
    /// window instead of cancelled, which is then logged as such and is no surprise.
    fn next(&self, dialog: &str, title: &str, in_window: bool) -> Option<Value> {
        let _held = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let file = self.dir.join("answers.json");
        let mut waiting: Vec<Value> = fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let next = waiting.first().filter(|a| a["dialog"] == dialog).cloned();
        if next.is_some() {
            waiting.remove(0);
            let _ = fs::write(&file, Value::Array(waiting).to_string());
        }
        let line = json!({
            "dialog": dialog,
            "title": title,
            "answer": next.as_ref().map(|a| a["answer"].clone()),
            "unexpected": next.is_none() && !in_window,
            "in_window": next.is_none() && in_window,
        });
        let _ = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("dialogs.jsonl"))
            .and_then(|mut f| std::io::Write::write_all(&mut f, format!("{line}\n").as_bytes()));
        next.map(|a| a["answer"].clone())
    }

    fn path(&self, dialog: &str, title: &str) -> Option<PathBuf> {
        self.answer(dialog, title)?.as_str().map(PathBuf::from)
    }
}

impl Pickers for ScriptedPickers {
    fn folder(&self, title: &str) -> Option<PathBuf> {
        self.path("folder", title)
    }
    fn word_file(&self, title: &str, _at: &Path) -> Option<PathBuf> {
        self.path("word_file", title)
    }
    fn backup_warning(&self, name: &str) -> BackupAnswer {
        match self.question("backup", name) {
            Ok(a) => match a.as_str() {
                Some("make") => BackupAnswer::Make,
                Some("have") => BackupAnswer::Have,
                _ => BackupAnswer::Cancel,
            },
            Err(Some(window)) => window.backup_warning(name),
            Err(None) => BackupAnswer::Cancel,
        }
    }
    fn ask(&self, title: &str, words: &str, yes: &str) -> bool {
        match self.question("ask", title) {
            Ok(a) => a.as_bool() == Some(true),
            Err(Some(window)) => window.ask(title, words, yes),
            Err(None) => false,
        }
    }
    fn unsaved(&self, name: &str) -> cc_ipc::UnsavedAnswer {
        match self.question("unsaved", name) {
            Ok(a) => match a.as_str() {
                Some("save") => cc_ipc::UnsavedAnswer::Save,
                Some("dont_save") => cc_ipc::UnsavedAnswer::DontSave,
                _ => cc_ipc::UnsavedAnswer::Cancel,
            },
            Err(Some(window)) => window.unsaved(name),
            Err(None) => cc_ipc::UnsavedAnswer::Cancel,
        }
    }
    fn confirm_delete(&self, title: &str, words: &str) -> bool {
        match self.question("delete", title) {
            Ok(a) => a.as_bool() == Some(true),
            Err(Some(window)) => window.confirm_delete(title, words),
            Err(None) => false,
        }
    }
    fn destructive(&self, title: &str, _words: &str) -> bool {
        // Logged, never answered from a script: the core's approval is a person's.
        let _ = self.answer("destructive", title);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(dir: &Path, n: usize) -> Value {
        let text = fs::read_to_string(dir.join("dialogs.jsonl")).unwrap();
        serde_json::from_str(text.lines().nth(n).unwrap()).unwrap()
    }

    #[test]
    fn dialogs_take_their_answers_in_order_and_an_unexpected_one_is_cancelled_and_logged() {
        let dir = cc_store::testing::TempDir::new("look-dialogs").unwrap();
        fs::write(
            dir.path().join("answers.json"),
            json!([
                {"dialog": "folder", "answer": "/somewhere/demo"},
                {"dialog": "backup", "answer": "have"},
                {"dialog": "ask", "answer": true},
            ])
            .to_string(),
        )
        .unwrap();
        let p = ScriptedPickers::new(dir.path().to_path_buf());
        assert_eq!(
            p.folder("Choose a folder"),
            Some(PathBuf::from("/somewhere/demo"))
        );
        // The next answer is for the backup warning, so a Word file dialog now is unexpected: cancelled.
        assert_eq!(p.word_file("Choose the Word file", Path::new("/")), None);
        assert_eq!(p.backup_warning("Report.docx"), BackupAnswer::Have);
        assert!(p.ask("Copy it in?", "", "Copy it in"));
        assert!(!p.ask("Copy it in?", "", "Copy it in"));
        assert_eq!(line(dir.path(), 0)["answer"], "/somewhere/demo");
        assert_eq!(line(dir.path(), 1)["unexpected"], true);
        assert_eq!(line(dir.path(), 1)["dialog"], "word_file");
        assert_eq!(line(dir.path(), 4)["unexpected"], true);
    }

    #[test]
    fn the_confirmation_of_what_cannot_be_taken_back_is_never_scripted() {
        let dir = cc_store::testing::TempDir::new("look-destructive").unwrap();
        fs::write(
            dir.path().join("answers.json"),
            json!([{"dialog": "destructive", "answer": true}]).to_string(),
        )
        .unwrap();
        let p = ScriptedPickers::new(dir.path().to_path_buf());
        assert!(!p.destructive("Send the email?", "to someone"));
        assert_eq!(line(dir.path(), 0)["dialog"], "destructive");
    }
}
