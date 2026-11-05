//! `harness`: the headless command, built on the same crates as the app (ADR 0050). The second composition
//! root: it wires the keychain and the store together and holds no logic the app lacks.
//!
//! Output is plain text for people and, with `--json`, JSON lines for scripts: one object per line, each with
//! a `kind`. Every failure prints its catalogue entry. The keychain is passed in, so tests never touch the
//! real one; only `main` asks for the system keychain.

use cc_app::{App, AppError, Extraction, HostReport, HostStep, IfMissing, ModelKind, Transport};
use cc_catalogue::{Catalogued, Entry};
use cc_ingest::{FileNote, MapReport};
use cc_keychain::{Keychain, KeychainError};
use cc_models::{Abilities, ModelsError, Role};
use cc_store::{ProjectEntry, StoreError};
use clap::{CommandFactory, Parser, Subcommand};
use serde::Serialize;
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;

#[cfg(feature = "dev-keychain")]
pub mod dev_keychain;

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
    /// Add or list model hosts.
    Host {
        #[command(subcommand)]
        action: HostAction,
    },
    /// Make a project.
    Project {
        #[command(subcommand)]
        action: ProjectAction,
    },
    /// Map a project's folder: parse, chunk and index what changed.
    Map {
        /// The project's name or id.
        project: String,
    },
}

#[derive(Debug, Subcommand)]
enum HostAction {
    /// Add an Ollama host by its address, and measure each chat model on it.
    Add {
        /// The host's address, such as http://localhost:11434.
        url: String,
        /// Add a plain-HTTP host the app cannot place on your private network.
        #[arg(long)]
        accept_plain_http: bool,
    },
    /// List the hosts, their models and what each measured.
    List,
}

#[derive(Debug, Subcommand)]
enum ProjectAction {
    /// Make a project over a folder.
    New {
        /// The project's name.
        name: String,
        /// The folder it maps.
        #[arg(long, value_name = "PATH")]
        folder: PathBuf,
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
    #[error("could not start the work: {0}")]
    Runtime(String),
    #[error(transparent)]
    Keychain(#[from] KeychainError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Graph(#[from] cc_graph::GraphError),
    #[error(transparent)]
    App(#[from] AppError),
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
            HarnessError::Runtime(why) => Entry::new(
                "harness/runtime",
                format!("The command could not start its work ({why})."),
                "Try again; if it keeps happening, restart the computer.",
            ),
            HarnessError::Keychain(e) => e.entry(),
            HarnessError::Store(e) => e.entry(),
            HarnessError::Graph(e) => e.entry(),
            // The command's own way to say yes to plain HTTP.
            HarnessError::App(AppError::Models(e @ ModelsError::PlainHttpRisk { .. })) => {
                let entry = e.entry();
                Entry::new(
                    entry.problem,
                    entry.message,
                    "Add it only if it is on a network you trust, such as Tailscale or your own LAN: run the command again with --accept-plain-http.",
                )
            }
            HarnessError::App(e) => e.entry(),
        }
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
    /// A host answered as Ollama.
    HostFound {
        address: String,
        version: String,
        models: usize,
    },
    Measuring {
        model: String,
    },
    /// A host, added or listed.
    Host {
        id: String,
        address: String,
        transport: Transport,
        version: Option<String>,
        problem: Option<String>,
    },
    Model {
        host: String,
        name: String,
        model_kind: ModelKind,
        abilities: Option<Abilities>,
        fits: Vec<Role>,
        notes: Vec<String>,
        problem: Option<String>,
    },
    /// A host with no chat model: said, not failed.
    NoChatModel {
        host: String,
        system_one: bool,
    },
    NoHosts,
    ProjectMade {
        id: String,
        name: String,
        folder: String,
    },
    Mapping {
        project: String,
        folder: String,
    },
    MapProgress {
        done: usize,
        total: usize,
        path: String,
    },
    /// A file read in part or not read, and why.
    FileNote {
        path: String,
        read: &'static str,
        problem: &'static str,
        why: String,
    },
    MissingFile {
        path: String,
    },
    Mapped {
        files_seen: usize,
        parsed: usize,
        unchanged: usize,
        chunks: usize,
        read_in_part: usize,
        unreadable: usize,
        missing: usize,
    },
    Extraction {
        state: &'static str,
        why: &'static str,
    },
    Error {
        problem: &'static str,
        message: String,
        next_step: String,
    },
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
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
            Line::HostFound {
                address,
                version,
                models,
            } => format!(
                "Ollama {version} answers at {address}, holding {}.",
                plural(*models, "model", "models")
            ),
            Line::Measuring { model } => format!("Measuring {model}: a few short calls..."),
            Line::Host {
                id,
                address,
                transport,
                version,
                problem,
            } => {
                let how = match transport {
                    Transport::Https => "HTTPS",
                    Transport::ThisMachine => "on this computer",
                    Transport::PrivateNetwork => "plain HTTP on your private network",
                    Transport::PlainHttpAccepted => "plain HTTP, accepted",
                };
                match (version, problem) {
                    (_, Some(p)) => format!("{id}  {address}  ({how})  not answering: {p}"),
                    (Some(v), None) => format!("{id}  {address}  ({how})  Ollama {v}"),
                    (None, None) => format!("{id}  {address}  ({how})"),
                }
            }
            Line::Model {
                name,
                model_kind,
                abilities,
                fits,
                problem,
                ..
            } => format!(
                "  {name}  {}",
                model_words(model_kind, abilities, fits, problem)
            ),
            Line::NoChatModel { host, system_one } => {
                if *system_one {
                    format!(
                        "{host} holds System One decision models only, so it will not plan, read or answer. Add a host with a chat model for that."
                    )
                } else {
                    format!(
                        "{host} holds no chat model, so it will not plan, read or answer. Add a host with a chat model for that."
                    )
                }
            }
            Line::NoHosts => {
                "No model hosts yet. Add one with `harness host add <address>`.".into()
            }
            Line::ProjectMade { id, name, folder } => {
                format!("Made the project {name} ({id}) over {folder}.")
            }
            Line::Mapping { project, folder } => format!("Mapping {project} from {folder}"),
            Line::MapProgress { done, total, path } => format!("  [{done}/{total}] {path}"),
            Line::FileNote { path, why, .. } => format!("  {path}: {why}"),
            Line::MissingFile { path } => {
                format!("  {path}: gone from the folder; what was read from it is kept.")
            }
            Line::Mapped {
                files_seen,
                parsed,
                unchanged,
                chunks,
                read_in_part,
                unreadable,
                missing,
            } => {
                let mut s = format!(
                    "Mapped {}: {parsed} parsed, {unchanged} unchanged, {} indexed",
                    plural(*files_seen, "file", "files"),
                    plural(*chunks, "chunk", "chunks")
                );
                if *read_in_part > 0 {
                    s.push_str(&format!(", {read_in_part} read in part"));
                }
                if *unreadable > 0 {
                    s.push_str(&format!(", {unreadable} not read"));
                }
                if *missing > 0 {
                    s.push_str(&format!(", {missing} gone"));
                }
                s.push('.');
                s
            }
            Line::Extraction { why, .. } => format!("Extraction: not yet run ({why})."),
            Line::Error {
                message, next_step, ..
            } => format!("{message}\n{next_step}"),
        }
    }
}

fn model_words(
    kind: &ModelKind,
    abilities: &Option<Abilities>,
    fits: &[Role],
    problem: &Option<String>,
) -> String {
    if let Some(p) = problem {
        return format!("could not be measured: {p}");
    }
    match kind {
        ModelKind::Chat => match abilities {
            None => "chat model, not measured yet".into(),
            Some(a) => {
                let mut s = format!(
                    "chat model: thinks {}, structured outputs {}, tool calls {}, reads {} tokens",
                    yes_no(a.think),
                    yes_no(a.format_schemas),
                    yes_no(a.tool_calls),
                    a.context_length
                );
                if let Some(ms) = a.first_token_ms {
                    s.push_str(&format!(", first output after {ms} ms"));
                }
                if let Some(t) = a.tokens_per_second {
                    s.push_str(&format!(", {t:.1} tokens a second"));
                }
                if fits.is_empty() {
                    s.push_str("; fits no role yet");
                } else {
                    let roles: Vec<&str> = fits.iter().map(|r| r.words()).collect();
                    s.push_str(&format!("; fits: {}", roles.join(", ")));
                }
                s
            }
        },
        ModelKind::SystemOne => {
            "System One decision model: answers choices, yes or no and scores, not chat; not measured"
                .into()
        }
        ModelKind::Embedding => {
            "embedding model: the app makes its own embeddings, so it is not used".into()
        }
        ModelKind::Other(caps) if caps.is_empty() => "not a chat model".into(),
        ModelKind::Other(caps) => format!("not a chat model (it offers {})", caps.join(", ")),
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
    let result = if args.version {
        emit(
            out,
            &Line::Version {
                name: "harness",
                version: env!("CARGO_PKG_VERSION"),
            },
            json,
        );
        Ok(())
    } else {
        match &args.action {
            None => {
                let _ = write!(err, "{}", Args::command().render_help());
                return EXIT_USAGE;
            }
            Some(action) => perform(action, &args, env, &mut |l: Line| emit(out, &l, json)),
        }
    };
    match result {
        Ok(()) => EXIT_OK,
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
        // A `Line` holds only strings, numbers and plain enums, which always serialise.
        serde_json::to_string(line).unwrap_or_else(|e| unreachable!("a line serialises: {e}"))
    } else {
        line.plain()
    };
    let _ = writeln!(to, "{text}");
    let _ = to.flush();
}

/// Runs async work on a runtime of this thread: the host registry's futures stay on one thread.
fn block_on<F: std::future::Future>(f: F) -> Result<F::Output, HarnessError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| HarnessError::Runtime(e.to_string()))?;
    Ok(rt.block_on(f))
}

fn perform(
    action: &Action,
    args: &Args,
    env: &Env<'_>,
    say: &mut dyn FnMut(Line),
) -> Result<(), HarnessError> {
    let root = args
        .data_dir
        .clone()
        .or_else(|| env.default_data_dir.clone())
        .ok_or(HarnessError::NoDataFolder)?;
    // Adding a host or a project may be the first thing done: it sets the data folder up. Anything
    // else needs the data to be there, and says so before the keychain is asked.
    let creates = matches!(
        action,
        Action::Host {
            action: HostAction::Add { .. }
        } | Action::Project { .. }
    );
    if !creates && !cc_app::has_data(&root) {
        return Err(HarnessError::NoData(root));
    }
    let app = App::open(&root, env.keychain, IfMissing::Create, HOLDER)?;
    match action {
        Action::Projects => {
            let all = app.projects()?;
            if all.is_empty() {
                say(Line::NoProjects);
            }
            for p in all {
                say(Line::Project {
                    id: p.id,
                    name: p.name,
                });
            }
        }
        Action::Inspect { project } => {
            let p = find(&app, project)?;
            let store = app.open_project(&p.id)?;
            say(Line::Inspect {
                file: app.data_dir().project_db(&p.id).display().to_string(),
                migrations: store.version()?,
                edges: cc_graph::Graph::new(&store)?.stats()?.edges,
                name: p.name,
                id: p.id,
            });
        }
        Action::Host {
            action:
                HostAction::Add {
                    url,
                    accept_plain_http,
                },
        } => {
            let address = url.trim().trim_end_matches('/').to_string();
            let report = block_on(app.add_host(url, *accept_plain_http, |step| match step {
                HostStep::Found { version, models } => say(Line::HostFound {
                    address: address.clone(),
                    version: version.to_string(),
                    models,
                }),
                HostStep::Measuring { model } => say(Line::Measuring {
                    model: model.to_string(),
                }),
            }))??;
            say_host(&report, say);
        }
        Action::Host {
            action: HostAction::List,
        } => {
            let hosts = block_on(app.list_hosts())??;
            if hosts.is_empty() {
                say(Line::NoHosts);
            }
            for h in &hosts {
                say_host(h, say);
            }
        }
        Action::Project {
            action: ProjectAction::New { name, folder },
        } => {
            let p = app.new_project(name, folder)?;
            say(Line::ProjectMade {
                id: p.id,
                name: p.name,
                folder: p.folder.display().to_string(),
            });
        }
        Action::Map { project } => {
            let p = find(&app, project)?;
            let store = app.open_project(&p.id)?;
            let folder =
                cc_app::folder(&store)?.ok_or_else(|| AppError::NoFolder(p.name.clone()))?;
            drop(store);
            say(Line::Mapping {
                project: p.name.clone(),
                folder: folder.display().to_string(),
            });
            let mapped = app.map(&p, |pr| {
                say(Line::MapProgress {
                    done: pr.done,
                    total: pr.total,
                    path: pr.path.to_string(),
                })
            })?;
            say_report(&mapped.report, say);
            match mapped.extraction {
                Extraction::NotYetRun => say(Line::Extraction {
                    state: "not_run",
                    why: "graph extraction joins mapping in a later step",
                }),
            }
        }
    }
    Ok(())
}

fn say_host(h: &HostReport, say: &mut dyn FnMut(Line)) {
    say(Line::Host {
        id: h.id.clone(),
        address: h.base_url.clone(),
        transport: h.transport,
        version: h.version.clone(),
        problem: h.problem.clone(),
    });
    for m in &h.models {
        say(Line::Model {
            host: h.id.clone(),
            name: m.name.clone(),
            model_kind: m.kind.clone(),
            abilities: m.abilities.clone(),
            fits: m.fits.clone(),
            notes: m.notes.clone(),
            problem: m.problem.clone(),
        });
    }
    if h.problem.is_none() && !h.has_chat_model() {
        say(Line::NoChatModel {
            host: h.id.clone(),
            system_one: h.has_system_one(),
        });
    }
}

fn say_report(r: &MapReport, say: &mut dyn FnMut(Line)) {
    let note = |n: &FileNote, read: &'static str| Line::FileNote {
        path: n.path.clone(),
        read,
        problem: n.problem.entry().problem,
        why: n.why.clone(),
    };
    for n in &r.read_in_part {
        say(note(n, "in_part"));
    }
    for n in &r.unreadable {
        say(note(n, "not_read"));
    }
    for m in &r.missing {
        say(Line::MissingFile { path: m.clone() });
    }
    say(Line::Mapped {
        files_seen: r.files_seen,
        parsed: r.parsed,
        unchanged: r.unchanged,
        chunks: r.chunks,
        read_in_part: r.read_in_part.len(),
        unreadable: r.unreadable.len(),
        missing: r.missing.len(),
    });
}

/// A project by its id, or else by its name, ignoring case.
fn find(app: &App, wanted: &str) -> Result<ProjectEntry, HarnessError> {
    let all = app.projects()?;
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
