//! The agent's commands (S071): one `run_command` call run in the project's Working Folder, inside the
//! sandbox, through the launcher (cc-sandbox, the only crate that starts a process). A command known
//! only to read runs under the read-only policy, which lets it write nothing; any other under the
//! project command policy, which lets it write its scratch folder, and the project's folder only when
//! the call its approval was signed for says so. Neither is given the network: the gateway has no proxy
//! for sandboxed code yet, so the policy's proxy is always none. Where the sandbox fails its own check
//! no command runs, and the call answers with why.

use cc_core::{EffectId, Failure};
use cc_sandbox::{LaunchError, Limits, Policy, Refusal, Sandbox};
use cc_tools::{CommandRan, PlannedCommand, ToolResult};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What a run's commands run with: the app's sandbox, the project's scratch folder for them, and their
/// limits.
pub(crate) struct Commands {
    sandbox: Arc<Sandbox>,
    /// The scratch folder every command of the project is given, as its home and temporary folder.
    scratch: PathBuf,
    /// How long a command is given and how much it may write.
    pub(crate) limits: Limits,
    /// What each command that did not end well left for its step to show, by its call, until the host
    /// takes it.
    notes: Mutex<BTreeMap<EffectId, String>>,
}

/// The sandbox policy a planned command runs under, in the project's folder `project`: read-only for
/// a command known only to read; else the project command policy, writing the project's folder only
/// when the call says so. No command is given the gateway's proxy, so none reaches the network.
pub(crate) fn policy(planned: &PlannedCommand, project: &Path) -> Policy {
    match planned.read_only {
        true => Policy::ReadOnlyCommand {
            project: project.to_path_buf(),
        },
        false => Policy::ProjectCommand {
            project: project.to_path_buf(),
            writes_project: planned.writes_project,
            proxy: None,
        },
    }
}

impl Commands {
    pub(crate) fn new(sandbox: Arc<Sandbox>, scratch: PathBuf) -> Self {
        Commands {
            sandbox,
            scratch,
            limits: Limits {
                time: Duration::from_secs(cc_tools::COMMAND_SECONDS),
                output: cc_tools::COMMAND_OUTPUT_BYTES,
            },
            notes: Mutex::default(),
        }
    }

    /// Runs `planned` for the call `call` in `project`, under its policy and within the limits, and
    /// lays out what it left for the model. A command that did not end well, or that the sandbox
    /// refused something, leaves a note for its step. One that could not be run at all (the sandbox is
    /// off, the system refused it, the program did not start) answers with why, in the catalogue's
    /// words.
    pub(crate) fn run(
        &self,
        call: EffectId,
        planned: &PlannedCommand,
        project: &Path,
    ) -> Result<ToolResult, Failure> {
        let args: Vec<OsString> = planned.args.iter().map(OsString::from).collect();
        let ran = self
            .sandbox
            .run(
                &policy(planned, project),
                &planned.program,
                &args,
                &self.scratch,
                self.limits,
            )
            .map_err(|e: LaunchError| Failure::from(cc_catalogue::Catalogued::entry(&e)))?;
        let (stopped, refused): (Vec<&Refusal>, Vec<&Refusal>) = ran
            .refusals
            .iter()
            .partition(|r| matches!(r, Refusal::Time(_) | Refusal::Output(_)));
        let ran = CommandRan {
            code: ran.code,
            stdout: ran.stdout,
            stderr: ran.stderr,
            stopped: stopped.first().map(|r| r.words()),
            refused: refused.iter().map(|r| r.words()).collect(),
        };
        if let Some(note) = planned.note(&ran) {
            self.notes
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(call, note);
        }
        Ok(planned.output(&ran))
    }

    /// What the command the call `call` ran left for its step to show, once.
    pub(crate) fn take_note(&self, call: EffectId) -> Option<String> {
        self.notes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&call)
    }
}

impl crate::App {
    /// What a run's commands run with, where the app was opened with the command tool
    /// ([`crate::App::with_command_tool`]): this app's sandbox, and the project's own scratch folder.
    pub(crate) fn commands_for(&self, project: &str) -> Option<Commands> {
        self.command_tool().then(|| {
            Commands::new(
                self.sandbox(),
                self.data_dir().scratch(project).join("commands"),
            )
        })
    }
}
