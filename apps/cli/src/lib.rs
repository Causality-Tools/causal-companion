//! `harness`: the headless command, built on the same crates as the app (ADR 0050). The second composition
//! root: it wires the keychain and the store together and holds no logic the app lacks.
//!
//! Output is plain text for people and, with `--json`, JSON lines for scripts: one object per line, each with
//! a `kind`. Every failure prints its catalogue entry. The keychain is passed in, so tests never touch the
//! real one; only `main` asks for the system keychain.

use cc_catalogue::{Catalogued, Entry};
use cc_keychain::{DataDirState, Keychain, KeychainError};
use cc_store::{DataDir, Key, PersonStore, ProjectEntry, StoreError};
use clap::{CommandFactory, Parser, Subcommand};
use serde::Serialize;
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;

/// The name this command writes into a project's lock, so whoever is refused can be told who holds it.
pub const HOLDER: &str = "the harness command";

/// The app's identifier (`apps/desktop/tauri.conf.json`), which names its data folder.
const APP_ID: &str = "tools.causality.companion";

/// Done.
pub const EXIT_OK: u8 = 0;
/// Failed; the reason and what to do were printed.
pub const EXIT_FAILED: u8 = 1;
/// The command was not understood.
pub const EXIT_USAGE: u8 = 2;

const EXIT_HELP: &str = "Exit codes: 0 done; 1 failed, with the reason and what to do; 2 the command was not understood.";

#[derive(Debug, Parser)]
#[command(
    name = "harness",
    about = "The app's engine with no window: inspect projects, and later run, map, replay and evaluate.",
    disable_version_flag = true,
    after_help = EXIT_HELP
)]
struct Args {
    /// Print the version and stop.
    #[arg(short = 'V', long)]
    version: bool,
    /// Print JSON lines, one object per line, for scripts.
    #[arg(long, global = true)]
    json: bool,
    /// The data folder to read (default: the app's own).
    #[arg(long, global = true, value_name = "FOLDER")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// List the projects in the data folder.
    Projects,
    /// Show what the store holds for a project: its name, id, file, migrations and graph.
    Inspect {
        /// The project's name or id.
        project: String,
    },
}

/// What a run takes from outside: the keychain, and where the data lives when no folder is named.
pub struct Env<'a> {
    pub keychain: &'a dyn Keychain,
    pub default_data_dir: Option<PathBuf>,
}

/// The app's own data folder, as the app finds it.
pub fn default_data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(APP_ID))
}

/// Why a command could not do what was asked. Each has its catalogue entry.
#[derive(Debug, thiserror::Error)]
pub enum HarnessError {
    #[error("this computer has no folder for the app's data")]
    NoDataFolder,
    #[error("there is no data in {0}")]
    NoData(PathBuf),
    #[error("no project is called {0}")]
    NoSuchProject(String),
    #[error("more than one project is called {name}")]
    AmbiguousProject { name: String, ids: Vec<String> },
    #[error(transparent)]
    Keychain(#[from] KeychainError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl Catalogued for HarnessError {
    fn entry(&self) -> Entry {
        match self {
            HarnessError::NoDataFolder => Entry::new(
                "harness/no-data-folder",
                "This computer has no folder for the app's data.",
                "Name one with --data-dir.",
            ),
            HarnessError::NoData(path) => Entry::new(
                "harness/no-data",
                format!(
                    "There is no Causal Companion data in {} yet.",
                    path.display()
                ),
                "Open the app once to set it up, or name another folder with --data-dir.",
            ),
            HarnessError::NoSuchProject(name) => Entry::new(
                "harness/no-such-project",
                format!("There is no project called {name}."),
                "See the projects with `harness projects`.",
            ),
            HarnessError::AmbiguousProject { name, ids } => Entry::new(
                "harness/ambiguous-project",
                format!("More than one project is called {name}."),
                format!("Name it by its id instead: {}.", ids.join(", ")),
            ),
            HarnessError::Keychain(e) => e.entry(),
            HarnessError::Store(e) => store_entry(e),
        }
    }
}

/// The store's failures in the person's words. Moves into `cc-store` as its `Catalogued` with S006.
fn store_entry(e: &StoreError) -> Entry {
    match e {
        StoreError::WrongKey => Entry::new(
            "store/wrong-key",
            "This computer's key does not open this file; the file may be damaged.",
            "Restore the project from an export, or use your recovery code if the data came from another computer.",
        ),
        StoreError::NewerThanApp { .. } => Entry::new(
            "store/newer-than-app",
            "This file was written by a newer version of the app.",
            "Update the app to open this project.",
        ),
        StoreError::NoSuchProject(id) => Entry::new(
            "store/no-such-project",
            format!("There is no project with the id {id}."),
            "See the projects with `harness projects`.",
        ),
        StoreError::ProjectInUse { holder } => Entry::new(
            "store/project-in-use",
            format!("This project is open in {holder}."),
            "Close it there first.",
        ),
        StoreError::EdgeRefused(why) => Entry::new(
            "store/edge-refused",
            format!(
                "A link in the graph was refused because it had no reason or no evidence ({why})."
            ),
            "Nothing was saved; report this with what you were doing.",
        ),
        StoreError::Io(io) => Entry::new(
            "store/io",
            format!("The app could not read or write its files ({io})."),
            "Check the disk has space and the data folder can be written to, then try again.",
        ),
        StoreError::Database(why) => Entry::new(
            "store/database",
            format!("The project's file refused the change ({why})."),
            "Try again; if it keeps happening, restore the project from an export.",
        ),
    }
}

/// One line of output. Plain text for people, or one JSON object with its `kind` for scripts.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Line {
    Version {
        name: &'static str,
        version: &'static str,
    },
    Project {
        id: String,
        name: String,
    },
    NoProjects,
    Inspect {
        name: String,
        id: String,
        file: String,
        migrations: i64,
        edges: i64,
    },
    Error {
        problem: &'static str,
        message: String,
        next_step: String,
    },
}

impl Line {
    fn plain(&self) -> String {
        match self {
            Line::Version { name, version } => format!("{name} {version}"),
            Line::Project { id, name } => format!("{name}  ({id})"),
            Line::NoProjects => "No projects yet.".into(),
            Line::Inspect {
                name,
                id,
                file,
                migrations,
                edges,
            } => format!(
                "Project     {name}\nId          {id}\nFile        {file}\nMigrations  {migrations} run\nGraph       {edges} {}",
                if *edges == 1 { "edge" } else { "edges" }
            ),
            Line::Error {
                message, next_step, ..
            } => format!("{message}\n{next_step}"),
        }
    }
}

/// Runs the command with `args` (the first is the program's name) and returns its exit code.
pub fn run<I, T>(args: I, env: &Env<'_>, out: &mut dyn Write, err: &mut dyn Write) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let args = match Args::try_parse_from(args) {
        Ok(a) => a,
        Err(e) => {
            // Help goes to the output and is no failure; a command not understood goes to errors.
            let text = e.render().to_string();
            if e.use_stderr() {
                let _ = write!(err, "{text}");
                return EXIT_USAGE;
            }
            let _ = write!(out, "{text}");
            return EXIT_OK;
        }
    };
    let json = args.json;
    let lines = if args.version {
        Ok(vec![Line::Version {
            name: "harness",
            version: env!("CARGO_PKG_VERSION"),
        }])
    } else {
        match &args.action {
            None => {
                let _ = write!(err, "{}", Args::command().render_help());
                return EXIT_USAGE;
            }
            Some(action) => perform(action, &args, env),
        }
    };
    match lines {
        Ok(lines) => {
            for l in &lines {
                emit(out, l, json);
            }
            EXIT_OK
        }
        Err(e) => {
            let entry = e.entry();
            let line = Line::Error {
                problem: entry.problem,
                message: entry.message,
                next_step: entry.next_step,
            };
            if json {
                emit(out, &line, json);
            } else {
                emit(err, &line, json);
            }
            EXIT_FAILED
        }
    }
}

fn emit(to: &mut dyn Write, line: &Line, json: bool) {
    let text = if json {
        // A `Line` holds only strings and numbers, which always serialise.
        serde_json::to_string(line).unwrap_or_else(|e| unreachable!("a line serialises: {e}"))
    } else {
        line.plain()
    };
    let _ = writeln!(to, "{text}");
}

fn perform(action: &Action, args: &Args, env: &Env<'_>) -> Result<Vec<Line>, HarnessError> {
    let dir = DataDir::new(
        args.data_dir
            .clone()
            .or_else(|| env.default_data_dir.clone())
            .ok_or(HarnessError::NoDataFolder)?,
    );
    let person = open_person(&dir, env.keychain)?;
    match action {
        Action::Projects => {
            let all = person.projects()?;
            if all.is_empty() {
                return Ok(vec![Line::NoProjects]);
            }
            Ok(all
                .into_iter()
                .map(|p| Line::Project {
                    id: p.id,
                    name: p.name,
                })
                .collect())
        }
        Action::Inspect { project } => {
            let p = find(&person, project)?;
            let store = person.open_project(&p.id, HOLDER)?;
            Ok(vec![Line::Inspect {
                file: dir.project_db(&p.id).display().to_string(),
                migrations: store.version()?,
                edges: store.edge_count()?,
                name: p.name,
                id: p.id,
            }])
        }
    }
}

/// Opens the person's file. The keychain is asked only once the data is known to be there, and a missing
/// key is refused rather than made, since a new key could never open the existing files.
fn open_person(dir: &DataDir, keychain: &dyn Keychain) -> Result<PersonStore, HarnessError> {
    if !dir.person_db().exists() {
        return Err(HarnessError::NoData(dir.root().to_path_buf()));
    }
    let keys = cc_keychain::unlock(keychain, DataDirState::HasData)?;
    let data_key = Key::from_bytes(*keys.data_key.as_bytes());
    Ok(PersonStore::open(
        dir,
        &data_key,
        keys.person_salt.as_bytes(),
    )?)
}

/// A project by its id, or else by its name, ignoring case.
fn find(person: &PersonStore, wanted: &str) -> Result<ProjectEntry, HarnessError> {
    let all = person.projects()?;
    if let Some(p) = all.iter().find(|p| p.id == wanted) {
        return Ok(p.clone());
    }
    let lower = wanted.to_lowercase();
    let mut named: Vec<ProjectEntry> = all
        .into_iter()
        .filter(|p| p.name.to_lowercase() == lower)
        .collect();
    match named.len() {
        0 => Err(HarnessError::NoSuchProject(wanted.to_string())),
        1 => Ok(named.remove(0)),
        _ => Err(HarnessError::AmbiguousProject {
            name: wanted.to_string(),
            ids: named.into_iter().map(|p| p.id).collect(),
        }),
    }
}

#[cfg(test)]
mod tests;
