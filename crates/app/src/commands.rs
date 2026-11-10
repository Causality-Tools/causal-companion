//! The agent's commands (S071): one `run_command` call run in the project's Working Folder, inside the
//! sandbox, through the launcher (cc-sandbox, the only crate that starts a process). A command known
//! only to read runs under the read-only policy, which lets it write nothing; any other under the
//! project command policy, which lets it write its scratch folder, and the project's folder only when
//! the call its approval was signed for says so. Neither is given the network: the gateway has no proxy
//! for sandboxed code yet, so the policy's proxy is always none. Where the sandbox fails its own check
//! no command runs, and the call answers with why.
//!
//! A command runs on a thread of its own, so the run it belongs to goes on with its other calls and
//! can be stopped: a call nobody waits for any more, as a stopped run's, stops its command and
//! everything the command started. A command known only to read runs unasked, so it is given a
//! shorter time than one the person allowed.

use cc_core::{EffectId, Failure};
use cc_sandbox::{LaunchError, Limits, Policy, Ran, Refusal, Sandbox};
use cc_tools::{CommandRan, PlannedCommand, ToolResult};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::time::Duration;

/// What a run's commands run with: the app's sandbox, the project's scratch folder for them, and their
/// limits.
pub(crate) struct Commands {
    sandbox: Arc<Sandbox>,
    /// The scratch folder every command of the project is given, as its home and temporary folder.
    scratch: PathBuf,
    /// How long a command is given and how much it may write; a command known only to read is given
    /// no longer than [`cc_tools::READ_ONLY_SECONDS`].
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

/// What a command's thread leaves for the call that waits on it: how the command ran, once, and who
/// to wake when it has.
#[derive(Default)]
struct Left(Mutex<LeftState>);

#[derive(Default)]
struct LeftState {
    ran: Option<Result<Ran, LaunchError>>,
    waiting: Option<Waker>,
}

impl Left {
    /// Leaves `ran` unless something was left before, and wakes the call that waits.
    fn leave(&self, ran: Result<Ran, LaunchError>) {
        let waiting = {
            let mut left = self.0.lock().unwrap_or_else(|p| p.into_inner());
            left.ran.get_or_insert(ran);
            left.waiting.take()
        };
        if let Some(waiting) = waiting {
            waiting.wake();
        }
    }

    /// What was left, taken; until then the call's waker is kept.
    fn take(&self, waker: &Waker) -> Poll<Result<Ran, LaunchError>> {
        let mut left = self.0.lock().unwrap_or_else(|p| p.into_inner());
        match left.ran.take() {
            Some(ran) => Poll::Ready(ran),
            None => {
                left.waiting = Some(waker.clone());
                Poll::Pending
            }
        }
    }
}

/// A command's thread's hold on what it leaves: a thread that ends without leaving anything leaves
/// that it did, so the call that waits never waits for ever.
struct Leaves(Arc<Left>);

impl Drop for Leaves {
    fn drop(&mut self) {
        self.0.leave(Err(LaunchError::NotStarted(
            "the thread that ran it ended early".into(),
        )));
    }
}

/// Stops a command when the call that waits on it is dropped, as a stopped run drops its calls: set
/// when the call ends too, when the command already has.
struct StopsWhenDropped(Arc<AtomicBool>);

impl Drop for StopsWhenDropped {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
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

    /// How long `planned` is given and how much it may write: a command known only to read, which
    /// runs unasked, no longer than [`cc_tools::READ_ONLY_SECONDS`].
    pub(crate) fn limits_of(&self, planned: &PlannedCommand) -> Limits {
        let unasked = Duration::from_secs(cc_tools::READ_ONLY_SECONDS);
        Limits {
            time: match planned.read_only {
                true => self.limits.time.min(unasked),
                false => self.limits.time,
            },
            output: self.limits.output,
        }
    }

    /// Runs `planned` for the call `call` in `project`, under its policy and within its limits, and
    /// lays out what it left for the model. The command runs on a thread of its own while this call
    /// waits; dropped before the command ends, the call stops it. A command that did not end well,
    /// or that the sandbox refused something, leaves a note for its step. One that could not be run
    /// at all (the sandbox is off, the system refused it, the program did not start) answers with
    /// why, in the catalogue's words.
    pub(crate) async fn run(
        &self,
        call: EffectId,
        planned: &PlannedCommand,
        project: &Path,
    ) -> Result<ToolResult, Failure> {
        let not_run = |e: LaunchError| Failure::from(cc_catalogue::Catalogued::entry(&e));
        let stop = Arc::new(AtomicBool::new(false));
        let _stops = StopsWhenDropped(stop.clone());
        let left = Arc::new(Left::default());
        let thread = {
            let sandbox = self.sandbox.clone();
            let policy = policy(planned, project);
            let program = planned.program.clone();
            let args: Vec<OsString> = planned.args.iter().map(OsString::from).collect();
            let scratch = self.scratch.clone();
            let limits = self.limits_of(planned);
            let leaves = Leaves(left.clone());
            move || {
                let ran = sandbox.run_until(&policy, &program, &args, &scratch, limits, &stop);
                leaves.0.leave(ran);
            }
        };
        std::thread::Builder::new()
            .name("command".into())
            .spawn(thread)
            .map_err(|e| not_run(LaunchError::NotStarted(format!("its thread: {e}"))))?;
        let ran = std::future::poll_fn(|cx| left.take(cx.waker()))
            .await
            .map_err(not_run)?;
        let (stopped, refused): (Vec<&Refusal>, Vec<&Refusal>) = ran
            .refusals
            .iter()
            .partition(|r| matches!(r, Refusal::Time(_) | Refusal::Output(_) | Refusal::Stopped));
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
