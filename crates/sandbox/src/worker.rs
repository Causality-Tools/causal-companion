//! The model worker's launcher and client (S017, ADR 0055): the app's own binary started in model mode with
//! its input and output piped, one request a line and one answer a line, in order. A worker that exits of its
//! own accord when idle is started again and asked again; one that crashes fails the request and is started
//! again for the next; a second crash within a minute turns it off for the session. What the lines say is the
//! caller's: this client only carries them.

use cc_catalogue::{Catalogued, Entry};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Two crashes closer together than this turn the worker off for the session.
pub const CRASHES_WITHIN: Duration = Duration::from_secs(60);

/// How long a worker that has stopped answering is given to exit before it is ended.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// The program the worker runs as and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

/// Why a request was not answered. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerError {
    /// The worker could not be started.
    NotStarted(String),
    /// The worker stopped while it was asked; it is started again for the next request.
    Crashed(String),
    /// It stopped twice within a minute: in-app models are off for the session.
    Off,
}

impl Catalogued for WorkerError {
    fn entry(&self) -> Entry {
        match self {
            Self::NotStarted(why) => Entry::new(
                "sandbox/model-worker-not-started",
                format!("The in-app model worker could not be started ({why})."),
                "Restart the app; if it keeps happening, report it.",
            ),
            Self::Crashed(why) => Entry::new(
                "sandbox/model-worker-crashed",
                format!(
                    "The in-app model worker stopped while it was working ({why}), so this was not done. \
                     It starts again for the next request."
                ),
                "Try again. If it stops again within a minute, in-app models are turned off until the app restarts.",
            ),
            Self::Off => Entry::new(
                "sandbox/models-off",
                "In-app models are off for this session: their worker stopped twice within a minute.",
                "Restart the app to turn them on again; if it keeps happening, report it.",
            ),
        }
    }
}

/// A worker started and answering.
struct Running {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

#[derive(Default)]
struct State {
    running: Option<Running>,
    last_crash: Option<Instant>,
    off: bool,
    starts: usize,
}

/// The client: started on the first request, held behind a lock so each answer is read for its own request.
pub struct ModelWorker {
    launch: Launch,
    within: Duration,
    state: Mutex<State>,
}

impl ModelWorker {
    /// A client for the worker `launch` starts; nothing starts until the first request.
    pub fn new(launch: Launch) -> Self {
        Self {
            launch,
            within: CRASHES_WITHIN,
            state: Mutex::new(State::default()),
        }
    }

    /// Two crashes closer together than `within` turn the worker off: for tests, which cannot wait a minute.
    pub fn crashes_within(mut self, within: Duration) -> Self {
        self.within = within;
        self
    }

    /// Sends `line` (one line of JSON, without its line end) and returns the worker's answer line.
    pub fn request(&self, line: &str) -> Result<String, WorkerError> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.off {
            return Err(WorkerError::Off);
        }
        // A worker found gone without a fault (it left when idle) is started again and asked again, once.
        for asked_again in [false, true] {
            if state.running.is_none() {
                state.running = Some(self.start()?);
                state.starts += 1;
            }
            let Some(running) = state.running.as_mut() else {
                break;
            };
            match exchange(running, line) {
                Ok(answer) => return Ok(answer),
                Err(e) => {
                    let gone = state.running.take().map(end);
                    match gone {
                        Some(Some(status)) if status.success() && !asked_again => continue,
                        Some(status) => {
                            let why = status.map_or_else(|| e.to_string(), |s| words(&s));
                            return Err(self.crashed(&mut state, why));
                        }
                        None => break,
                    }
                }
            }
        }
        Err(self.crashed(&mut state, "it ended without answering".into()))
    }

    /// Whether the worker is off for the session.
    pub fn is_off(&self) -> bool {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).off
    }

    /// How many times a worker has been started this session.
    pub fn starts(&self) -> usize {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).starts
    }

    fn start(&self) -> Result<Running, WorkerError> {
        let mut child = Command::new(&self.launch.program)
            .args(&self.launch.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| {
                WorkerError::NotStarted(format!("{}: {e}", self.launch.program.display()))
            })?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(WorkerError::NotStarted("its pipes were not opened".into()));
        };
        Ok(Running {
            child,
            input: Some(input),
            output: BufReader::new(output),
        })
    }

    /// A crash counted: the first within the window fails the request; the second turns the worker off.
    fn crashed(&self, state: &mut State, why: String) -> WorkerError {
        let now = Instant::now();
        if state
            .last_crash
            .is_some_and(|t| now.duration_since(t) < self.within)
        {
            state.off = true;
            return WorkerError::Off;
        }
        state.last_crash = Some(now);
        WorkerError::Crashed(why)
    }
}

impl Drop for ModelWorker {
    /// The worker is let go with the app: its input closes, so it returns, and it is ended if it does not.
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(|p| p.into_inner());
        if let Some(running) = state.running.take() {
            end(running);
        }
    }
}

/// One request written and its answer read.
fn exchange(running: &mut Running, line: &str) -> std::io::Result<String> {
    let input = running
        .input
        .as_mut()
        .ok_or_else(|| std::io::Error::other("its input is closed"))?;
    input.write_all(line.trim_end().as_bytes())?;
    input.write_all(b"\n")?;
    input.flush()?;
    let mut answer = String::new();
    if running.output.read_line(&mut answer)? == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "it ended without answering",
        ));
    }
    Ok(answer.trim_end().to_string())
}

/// Lets a worker go: its input closes, it is given a moment to exit, and is ended if it has not. How it
/// ended, when that could be read.
fn end(mut running: Running) -> Option<ExitStatus> {
    drop(running.input.take());
    let started = Instant::now();
    loop {
        match running.child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if started.elapsed() < EXIT_GRACE => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = running.child.kill();
                return running.child.wait().ok();
            }
            Err(_) => return None,
        }
    }
}

/// How a worker ended, in words.
fn words(status: &ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return format!("it was stopped by signal {signal}");
        }
    }
    match status.code() {
        Some(code) => format!("it ended with code {code}"),
        None => "it ended".into(),
    }
}

#[cfg(test)]
mod tests;
