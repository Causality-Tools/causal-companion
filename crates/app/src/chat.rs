//! A project's chat (S028, ADR 0038): its turns with their parents, kept in the project's own file, each
//! with the run its answer is saved under. Asking after an earlier turn than the latest makes a branch, and
//! both lines stay. The turns' data and rules are the core's ([`cc_core::Chat`]).

use crate::{App, AppError, Result};
use cc_catalogue::Entry;
use cc_core::{Chat, ChatTurn};
use cc_store::{ProjectEntry, ProjectStore, Val};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(crate) const STEP: &str = "CREATE TABLE chat_turn (
    id INTEGER PRIMARY KEY CHECK (id > 0),
    parent INTEGER,
    run TEXT NOT NULL CHECK (length(trim(run)) > 0),
    turn TEXT NOT NULL CHECK (json_valid(turn))
);";

/// The turns a scheduled task's runs asked (S114): the task, and whether its run was late.
pub(crate) const SCHEDULED_STEP: &str = "CREATE TABLE scheduled_turn (
    turn INTEGER PRIMARY KEY CHECK (turn > 0),
    task INTEGER NOT NULL,
    late INTEGER NOT NULL CHECK (late IN (0, 1))
);";

/// A project's chat as kept: its turns, and the run each turn's answer is saved under.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectChat {
    pub chat: Chat,
    runs: BTreeMap<u32, String>,
    /// The turns a scheduled task asked, each with whether its run was late (S114).
    scheduled: BTreeMap<u32, bool>,
}

impl ProjectChat {
    /// Whether a scheduled task asked this turn, and if so whether its run was late (S114).
    pub fn scheduled(&self, turn: u32) -> Option<bool> {
        self.scheduled.get(&turn).copied()
    }

    /// The run a turn's answer is saved under.
    pub fn run_of(&self, turn: u32) -> Option<&str> {
        self.runs.get(&turn).map(String::as_str)
    }

    /// The turn whose answer is saved under `run`, the newest if several are.
    pub fn turn_of_run(&self, run: &str) -> Option<u32> {
        self.runs
            .iter()
            .filter(|(_, r)| r.as_str() == run)
            .map(|(turn, _)| *turn)
            .max()
    }

    /// The newest turn of the chat, on whichever line it is.
    pub fn latest(&self) -> Option<u32> {
        self.chat.turns.iter().map(|t| t.id).max()
    }

    /// The turns that share `turn`'s parent, itself among them, in the order they were made: the
    /// branches a person can move between at that point.
    pub fn siblings(&self, turn: u32) -> Vec<u32> {
        let Some(parent) = self.chat.turn(turn).map(|t| t.parent) else {
            return Vec::new();
        };
        let mut ids: Vec<u32> = self
            .chat
            .turns
            .iter()
            .filter(|t| t.parent == parent)
            .map(|t| t.id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// The tip of the line through `turn`: from it, the newest child each time.
    pub fn newest_from(&self, turn: u32) -> u32 {
        let mut at = turn;
        while let Some(next) = self
            .chat
            .turns
            .iter()
            .filter(|t| t.parent == Some(at))
            .map(|t| t.id)
            .max()
        {
            at = next;
        }
        at
    }

    /// The line ending at `tip`, from the chat's first turn.
    pub fn line(&self, tip: u32) -> Vec<&ChatTurn> {
        self.chat.line(tip)
    }
}

/// The project's chat, from its file.
pub(crate) fn load(store: &ProjectStore) -> Result<ProjectChat> {
    store.migrate(crate::MIGRATIONS)?;
    let rows = store
        .db()
        .rows("SELECT id, run, turn FROM chat_turn ORDER BY id", &[])?;
    let mut out = ProjectChat::default();
    for r in &rows {
        let turn: ChatTurn = serde_json::from_str(r.text(2)?).map_err(|e| {
            AppError::Work(cc_catalogue::Entry::new(
                "app/chat-unreadable",
                format!("A turn of this project's chat could not be read ({e})."),
                "Ask again; the turn is kept as it was.",
            ))
        })?;
        out.runs.insert(
            u32::try_from(r.int(0)?).unwrap_or(0),
            r.text(1)?.to_string(),
        );
        out.chat.turns.push(turn);
    }
    for r in store
        .db()
        .rows("SELECT turn, late FROM scheduled_turn", &[])?
    {
        out.scheduled
            .insert(u32::try_from(r.int(0)?).unwrap_or(0), r.int(1)? == 1);
    }
    Ok(out)
}

/// Marks `turn` as asked by scheduled task `task`, late or not (S114).
pub(crate) fn mark_scheduled(store: &ProjectStore, turn: u32, task: i64, late: bool) -> Result<()> {
    store.db().exec(
        "INSERT OR REPLACE INTO scheduled_turn (turn, task, late) VALUES (?1, ?2, ?3)",
        &[Val::Int(i64::from(turn)), Val::Int(task), late.into()],
    )?;
    Ok(())
}

const KEEP: &str = "INSERT INTO chat_turn (id, parent, run, turn) VALUES (?1, ?2, ?3, ?4)";

/// A turn's row in the chat's table, with the run its answer is saved under.
fn row(turn: &ChatTurn, run: &str) -> [Val; 4] {
    let json = serde_json::to_string(turn).unwrap_or_default();
    [
        Val::Int(i64::from(turn.id)),
        turn.parent.map(i64::from).into(),
        run.into(),
        json.into(),
    ]
}

/// Keeps a turn just recorded, with the run its answer is saved under.
pub(crate) fn keep(store: &ProjectStore, turn: &ChatTurn, run: &str) -> Result<()> {
    store.db().exec(KEEP, &row(turn, run))?;
    Ok(())
}

/// Keeps a turn kept already as it now is (S318), in one step: its row taken out and put back, so the
/// chat's search index, kept up to date as a turn is kept or removed, follows it.
pub(crate) fn keep_again(store: &ProjectStore, turn: &ChatTurn, run: &str) -> Result<()> {
    store.db().tx(|tx| -> Result<()> {
        tx.exec(
            "DELETE FROM chat_turn WHERE id = ?1",
            &[Val::Int(i64::from(turn.id))],
        )?;
        tx.exec(KEEP, &row(turn, run))?;
        Ok(())
    })
}

impl App {
    /// The project's chat: every turn on every line, and the run each answer is saved under.
    pub fn chat(&self, project: &ProjectEntry) -> Result<ProjectChat> {
        load(&self.open_project(&project.id)?)
    }

    /// A file dropped into the composer, made one of the project's documents (S028): copied into its
    /// Working Folder under a name not taken (the original left as it is; one there already with the same
    /// bytes is used as it is), then read and embedded, so the next question can cite it. Says what
    /// became of it.
    pub fn add_document(&self, project: &ProjectEntry, from: &Path) -> Result<String> {
        if from.is_dir() {
            return Err(AppError::Work(Entry::new(
                "app/dropped-a-folder",
                format!(
                    "{} is a folder; a folder becomes part of the project in Sources.",
                    name_of(from)
                ),
                "Drop a file here, or add the folder in the project's settings, under Sources.",
            )));
        }
        let bytes = std::fs::read(from).map_err(|_| AppError::DocumentGone(from.to_path_buf()))?;
        let store = self.open_project(&project.id)?;
        let Some(folder) = crate::folders::working_folder(&store)? else {
            return Err(AppError::NoFolder(project.name.clone()));
        };
        drop(store);
        let target = free_place(&folder, &name_of(from), &bytes);
        if !target.exists() {
            std::fs::write(&target, &bytes).map_err(|e| {
                AppError::Work(Entry::new(
                    "app/could-not-copy",
                    format!(
                        "{} could not be copied into the Working Folder ({e}).",
                        name_of(from)
                    ),
                    "Check the Working Folder can be written to, then drop the file again.",
                ))
            })?;
        }
        let name = name_of(&target);
        let mapped = self.map_until(project, |_| {}, &|| false)?;
        if let Some(n) = mapped
            .report
            .unreadable
            .iter()
            .chain(&mapped.report.read_in_part)
            .find(|n| n.path.ends_with(&name))
        {
            return Ok(format!(
                "{name} is in {}'s Working Folder, but {}",
                project.name,
                n.why.trim_end_matches('.').to_lowercase() + "."
            ));
        }
        let _ = self.embed_project(project, |_, _| {}, &|| false);
        Ok(format!(
            "{name} is now one of {}'s documents: ask about it, and the answer can cite it.",
            project.name
        ))
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Where `name` goes in `folder`: its own name, unless a different file has it, then `name (2).ext`, and
/// so on; a file already there with the same bytes is that file.
fn free_place(folder: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    (1..)
        .map(|n| {
            if n == 1 {
                folder.join(name)
            } else {
                folder.join(format!("{stem} ({n}){ext}"))
            }
        })
        .find(|p| !p.exists() || std::fs::read(p).is_ok_and(|b| b == bytes))
        .unwrap_or_else(|| folder.join(name))
}
