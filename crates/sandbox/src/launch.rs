//! The launcher (S063): every child process the app starts runs under its [`Policy`], with a time limit
//! and an output cap. On macOS the policy's Seatbelt profile is applied through libSystem's `sandbox_init`,
//! never the deprecated `sandbox-exec` command: the launcher starts a trampoline (the app's own program in
//! sandboxed mode), which confines itself and then becomes the child with `exec`, so the child is confined
//! before its first instruction and everything it starts inherits the sandbox. The one `unsafe` call stays
//! the model worker's (confine.rs). What the child was refused is told to a sink the caller logs.
//!
//! Where the sandbox fails its self-check, commands and add-ons stay off, with why; the app's own workers
//! then run as plain children with no network permission asked, and say so (the spike's fallback).

use crate::Launch;
use crate::policy::{Policy, profile, resolved, unsafe_grant};
use cc_catalogue::{Catalogued, Entry};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The program's first argument that starts it as the trampoline: `<program> sandboxed <profile>
/// <child> <child's arguments>`.
pub const MODE: &str = "sandboxed";

/// What the trampoline writes on its error output, before why, when the system refused its sandbox.
const UNCONFINED: &str = "cc-sandbox: not confined: ";

/// The trampoline's exit code when the system refused its sandbox, so the child never ran.
const UNCONFINED_CODE: u8 = 125;

/// The trampoline's exit code when the child could not be started inside the sandbox.
const NOT_EXECUTED_CODE: u8 = 127;

/// What the self-check's child is given to read inside its folder and outside it.
const INSIDE: &str = "inside its folder";
const OUTSIDE: &str = "outside its folder";

/// How long a child is given, and how much it may write to its output and error output together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub time: Duration,
    pub output: usize,
}

/// What a child was refused, each in the words a step shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// It tried to read or write a path outside every folder its policy gives.
    Outside { path: String },
    /// It tried to write a path it may only read.
    Write { path: String },
    /// It tried to open a network connection of its own.
    Socket { said: String },
    /// The system refused it something else; its own words.
    Other { said: String },
    /// It ran past its time limit and was stopped.
    Time(Duration),
    /// It wrote more than its output cap and was stopped.
    Output(usize),
}

impl Refusal {
    /// What was refused, in words, after the child's name.
    pub fn words(&self) -> String {
        match self {
            Self::Outside { path } => format!("tried to read or write {path}, outside its folders"),
            Self::Write { path } => format!("tried to write {path}, outside its scratch folder"),
            Self::Socket { said } => format!("tried to open a socket of its own ({said})"),
            Self::Other { said } => format!("was refused by the system ({said})"),
            Self::Time(limit) => match limit.as_secs_f64() {
                1.0 => "stopped at its limit of 1 second".into(),
                secs => format!("stopped at its limit of {secs} seconds"),
            },
            Self::Output(cap) => format!("stopped at its limit of {cap} bytes of output"),
        }
    }
}

/// One refusal, with the child it was refused: what the sink is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub policy: &'static str,
    pub program: String,
    pub refusal: Refusal,
}

impl Refused {
    /// The refusal in a sentence: "The add-on /usr/bin/nc tried to open a socket of its own (...)".
    pub fn words(&self) -> String {
        format!(
            "The {} {} {}.",
            self.policy,
            self.program,
            self.refusal.words()
        )
    }
}

/// What a child did: its exit code (none when it was stopped by a signal, as at a limit), what it wrote
/// up to the cap, and what it was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub refusals: Vec<Refusal>,
    /// Why a worker ran as a plain child, outside the sandbox; none when it ran inside.
    pub unconfined: Option<String>,
}

/// Why a child was not run. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    /// The child could not be started.
    NotStarted(String),
    /// The system refused the sandbox for this run, so the child never ran.
    Unconfined(String),
    /// The sandbox failed its self-check: commands and add-ons are off.
    Off(String),
    /// The policy names a folder no child may read, or one that holds it.
    Refused(String),
}

impl Catalogued for LaunchError {
    fn entry(&self) -> Entry {
        match self {
            Self::NotStarted(why) => Entry::new(
                "sandbox/child-not-started",
                format!("The program could not be started ({why})."),
                "Check that it is installed; if it keeps happening, report it.",
            ),
            Self::Unconfined(why) => Entry::new(
                "sandbox/child-unconfined",
                format!("The system refused the sandbox ({why}), so the program was not run."),
                "Restart the app; if it keeps happening, report it.",
            ),
            Self::Off(why) => Entry::new(
                "sandbox/off",
                format!("Add-ons and project commands are installed but off: {why}."),
                "They stay off until the sandbox passes its check; restart the app after a system update.",
            ),
            Self::Refused(why) => Entry::new(
                "sandbox/grant-refused",
                format!("The program was not run: {why}."),
                "Choose a folder inside the project rather than one around it.",
            ),
        }
    }
}

/// Who is told each refusal: the caller, which logs it.
pub type Sink = Box<dyn Fn(&Refused) + Send + Sync>;

/// What a supervised child left: its exit code, its output and error output up to the cap, and the
/// limit it was stopped at.
struct Supervised {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stopped: Option<Refusal>,
}

/// Where the trampoline is, the folders no child may read, and who is told each refusal.
pub struct Sandbox {
    trampoline: Launch,
    never_read: Vec<PathBuf>,
    sink: Option<Sink>,
    held: OnceLock<Result<(), String>>,
}

impl Sandbox {
    /// The sandbox for the app with its data folder `data`, its trampoline `trampoline` (the app's own
    /// program, started as `program sandboxed ...`): the home folder and the data folder are never read.
    pub fn for_app(trampoline: Launch, data: &Path) -> Self {
        let mut never: Vec<PathBuf> = std::env::home_dir().into_iter().collect();
        never.push(data.to_path_buf());
        Self::new(trampoline, never)
    }

    /// The sandbox whose trampoline `trampoline` starts (its arguments come before [`MODE`]), never
    /// reading `never_read`.
    pub fn new(trampoline: Launch, never_read: Vec<PathBuf>) -> Self {
        Self {
            trampoline,
            never_read: never_read.iter().map(|p| resolved(p)).collect(),
            sink: None,
            held: OnceLock::new(),
        }
    }

    /// Each refusal of a run told to `sink`, which logs it.
    pub fn with_sink(mut self, sink: impl Fn(&Refused) + Send + Sync + 'static) -> Self {
        self.sink = Some(Box::new(sink));
        self
    }

    /// Whether the sandbox holds, checked once: a child in a read-only command's sandbox reads a file in
    /// its folder and is refused one beside it. Why not, in words, when it does not; commands and add-ons
    /// then stay off.
    pub fn self_check(&self) -> Result<(), String> {
        self.held.get_or_init(|| self.check()).clone()
    }

    /// What the person is told when the sandbox fails its self-check: add-ons and project commands are
    /// installed but off, with why. None while it holds.
    pub fn off(&self) -> Option<String> {
        self.self_check()
            .err()
            .map(|why| LaunchError::Off(why).entry().message)
    }

    /// Runs `program` with `args` under `policy`, in `scratch` (made when missing), within `limits`.
    /// Commands and add-ons run only inside the sandbox; the workers run as plain children when it fails
    /// its self-check, and say so in [`Ran::unconfined`]. Every refusal is told to the sink.
    pub fn run(
        &self,
        policy: &Policy,
        program: &Path,
        args: &[OsString],
        scratch: &Path,
        limits: Limits,
    ) -> Result<Ran, LaunchError> {
        let unconfined = match self.self_check() {
            Ok(()) => None,
            Err(why) if policy.needs_sandbox() => return Err(LaunchError::Off(why)),
            Err(why) => Some(why),
        };
        let mut ran = self.launch(policy, program, args, scratch, limits, unconfined.is_none())?;
        ran.unconfined = unconfined;
        if let Some(sink) = &self.sink {
            let program = program.display().to_string();
            for refusal in &ran.refusals {
                sink(&Refused {
                    policy: policy.name(),
                    program: program.clone(),
                    refusal: refusal.clone(),
                });
            }
        }
        Ok(ran)
    }

    fn launch(
        &self,
        policy: &Policy,
        program: &Path,
        args: &[OsString],
        scratch: &Path,
        limits: Limits,
        confine: bool,
    ) -> Result<Ran, LaunchError> {
        if policy.has_scratch() {
            std::fs::create_dir_all(scratch).map_err(|e| {
                LaunchError::NotStarted(format!("its scratch folder {}: {e}", scratch.display()))
            })?;
        }
        let policy = policy.resolved();
        let program = resolved(program);
        let scratch = resolved(scratch);
        if let Some(why) = unsafe_grant(&policy, &scratch, &self.never_read) {
            return Err(LaunchError::Refused(why));
        }
        let mut c = if confine {
            let mut c = Command::new(&self.trampoline.program);
            c.args(&self.trampoline.args)
                .arg(MODE)
                .arg(profile(&policy, &program, &scratch, &self.never_read))
                .arg(&program);
            c
        } else {
            Command::new(&program)
        };
        c.args(args);
        // Nothing of the app's own environment reaches the child: only a plain path, and its scratch
        // folder as its home and temporary folder.
        c.env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("LANG", "en_US.UTF-8");
        if policy.has_scratch() {
            c.env("HOME", &scratch)
                .env("TMPDIR", &scratch)
                .current_dir(&scratch);
        } else {
            c.env("HOME", "/var/empty").current_dir("/");
        }
        if let Some(port) = policy.proxy() {
            let proxy = format!("http://127.0.0.1:{port}");
            for name in [
                "HTTP_PROXY",
                "HTTPS_PROXY",
                "ALL_PROXY",
                "http_proxy",
                "https_proxy",
            ] {
                c.env(name, &proxy);
            }
        }
        let started = if confine {
            self.trampoline.program.clone()
        } else {
            program.clone()
        };
        let Supervised {
            code,
            stdout,
            stderr,
            stopped,
        } = supervise(c, limits)
            .map_err(|e| LaunchError::NotStarted(format!("{}: {e}", started.display())))?;
        let said = String::from_utf8_lossy(&stderr);
        if confine && let Some(why) = said.lines().find_map(|l| l.strip_prefix(UNCONFINED)) {
            return Err(LaunchError::Unconfined(why.trim().to_string()));
        }
        let mut refusals = refusals_in(&said, &policy, &scratch);
        for r in refusals_in(&String::from_utf8_lossy(&stdout), &policy, &scratch) {
            if !refusals.contains(&r) {
                refusals.push(r);
            }
        }
        refusals.extend(stopped);
        Ok(Ran {
            code,
            stdout,
            stderr,
            refusals,
            unconfined: None,
        })
    }

    fn check(&self) -> Result<(), String> {
        if !cfg!(target_os = "macos") {
            return Err("the sandbox on this system comes with Linux and Windows (E18)".into());
        }
        static CHECKS: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "cc-sandbox-check-{}-{}",
            std::process::id(),
            CHECKS.fetch_add(1, Ordering::Relaxed)
        ));
        let made = std::fs::create_dir_all(root.join("project"))
            .and_then(|()| std::fs::write(root.join("project/inside"), INSIDE))
            .and_then(|()| std::fs::write(root.join("outside"), OUTSIDE));
        if let Err(e) = made {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!("its check could not make its folder ({e})"));
        }
        let root = resolved(&root);
        let ran = self.launch(
            &Policy::ReadOnlyCommand {
                project: root.join("project"),
            },
            Path::new("/bin/cat"),
            &[
                root.join("project/inside").into(),
                root.join("outside").into(),
            ],
            &root.join("scratch"),
            Limits {
                time: Duration::from_secs(10),
                output: 64 * 1024,
            },
            true,
        );
        let _ = std::fs::remove_dir_all(&root);
        let ran = match ran {
            Ok(ran) => ran,
            Err(LaunchError::Unconfined(why)) => {
                return Err(format!("the system refused the sandbox ({why})"));
            }
            Err(e) => return Err(e.entry().message.trim_end_matches('.').to_string()),
        };
        let out = String::from_utf8_lossy(&ran.stdout);
        if out.contains(OUTSIDE) {
            Err("the sandbox let a child read a file outside its folder".into())
        } else if !out.contains(INSIDE) {
            Err("a child in the sandbox could not read its own folder".into())
        } else if ran.refusals.is_empty() {
            Err("the sandbox's refusal was not reported".into())
        } else {
            Ok(())
        }
    }
}

/// Runs `c` with its output piped, stopping it (and everything it started) at its time limit or once its
/// output passes the cap.
fn supervise(mut c: Command, limits: Limits) -> std::io::Result<Supervised> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A group of its own, so what it starts is stopped with it.
        c.process_group(0);
    }
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn()?;
    let written = Arc::new(AtomicUsize::new(0));
    let over = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicUsize::new(0));
    let stdout = Arc::new(Mutex::new(Vec::new()));
    let stderr = Arc::new(Mutex::new(Vec::new()));
    let readers = [
        child
            .stdout
            .take()
            .map(|r| Box::new(r) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|r| Box::new(r) as Box<dyn Read + Send>),
    ];
    for (from, into) in readers.into_iter().zip([stdout.clone(), stderr.clone()]) {
        let (written, over, done) = (written.clone(), over.clone(), done.clone());
        let cap = limits.output;
        std::thread::spawn(move || {
            if let Some(from) = from {
                read_capped(from, &into, &written, cap, &over);
            }
            done.fetch_add(1, Ordering::SeqCst);
        });
    }
    let started = Instant::now();
    let mut stopped = None;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if over.load(Ordering::SeqCst) {
            stopped = Some(Refusal::Output(limits.output));
        } else if started.elapsed() >= limits.time {
            stopped = Some(Refusal::Time(limits.time));
        }
        if stopped.is_some() {
            // Its group is ended while the child is not yet reaped, so the group's id is still its own.
            end_group(&mut child);
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    // Nothing it started outlives it: its group is ended once it has. A group's id is not handed out again
    // while any process in it lives, so only what it started is reached.
    if stopped.is_none() {
        kill_group(child.id());
    }
    let waited = Instant::now();
    while done.load(Ordering::SeqCst) < 2 && waited.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    // One that wrote past its cap and ended before it could be stopped was still cut at the cap.
    if stopped.is_none() && over.load(Ordering::SeqCst) {
        stopped = Some(Refusal::Output(limits.output));
    }
    let take =
        |b: &Arc<Mutex<Vec<u8>>>| std::mem::take(&mut *b.lock().unwrap_or_else(|p| p.into_inner()));
    Ok(Supervised {
        code: status.code(),
        stdout: take(&stdout),
        stderr: take(&stderr),
        stopped,
    })
}

/// Reads `from` to its end, keeping what fits under `cap` across both outputs and marking `over` once
/// more was written.
fn read_capped(
    mut from: impl Read,
    into: &Mutex<Vec<u8>>,
    written: &AtomicUsize,
    cap: usize,
    over: &AtomicBool,
) {
    let mut buf = [0u8; 8192];
    loop {
        match from.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                let before = written.fetch_add(n, Ordering::SeqCst);
                let room = cap.saturating_sub(before).min(n);
                into.lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .extend_from_slice(&buf[..room]);
                if before + n > cap {
                    over.store(true, Ordering::SeqCst);
                }
            }
        }
    }
}

/// Ends the child and every process in its group.
fn end_group(child: &mut Child) {
    kill_group(child.id());
    let _ = child.kill();
}

/// Ends every process in the group `group` (the child's own id, its group's leader).
fn kill_group(group: u32) {
    if cfg!(unix) {
        let _ = Command::new("/usr/bin/pkill")
            .args(["-KILL", "-g", &group.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// The refusals a child's output reports: the system's "Operation not permitted" (EPERM, which the sandbox
/// answers with, where a plain permission is "Permission denied"), in C tools', Python's and Node's words.
/// A socket's, a path's (a write when the path is one it may read), or another's in its own words.
fn refusals_in(said: &str, policy: &Policy, scratch: &Path) -> Vec<Refusal> {
    let reads = policy.reads(scratch);
    let writes = policy.writes(scratch);
    let mut found = Vec::new();
    for line in said.lines() {
        let Some(at) = line
            .find("Operation not permitted")
            .or_else(|| line.find("operation not permitted"))
        else {
            continue;
        };
        let lower = line.to_lowercase();
        let refusal = if [
            "connect", "socket", "network", " port ", "(tcp)", "(udp)", "bind",
        ]
        .iter()
        .any(|w| lower.contains(w))
        {
            Refusal::Socket {
                said: line.trim().to_string(),
            }
        } else if let Some(path) =
            path_in(&line[..at], &line[at + "operation not permitted".len()..])
        {
            let p = Path::new(&path);
            let readable = reads.iter().any(|r| p.starts_with(r));
            let writable = writes.iter().any(|w| p.starts_with(w));
            if readable && !writable {
                Refusal::Write { path }
            } else {
                Refusal::Outside { path }
            }
        } else {
            Refusal::Other {
                said: line.trim().to_string(),
            }
        };
        if !found.contains(&refusal) {
            found.push(refusal);
        }
    }
    found
}

/// The path a refusal's line names: before the words in C tools' `tool: /a path: Operation not
/// permitted`, or quoted after them in Python's `...: '/a path'` and Node's `..., open '/a path'`.
fn path_in(before: &str, after: &str) -> Option<String> {
    let before = before.trim_end().trim_end_matches(':');
    if let Some(p) = before.rsplit(": ").find(|s| s.starts_with('/')) {
        return Some(p.trim_end_matches(['\'', '"']).to_string());
    }
    for quote in ['\'', '"'] {
        let mut parts = after.split(quote);
        parts.next();
        if let Some(p) = parts.next().filter(|p| p.starts_with('/')) {
            return Some(p.to_string());
        }
    }
    None
}

/// When `args` (the program's own, the program first) start it as the trampoline, confines it and
/// becomes the child, never returning; on a failure, the code to exit with. None otherwise, and the
/// program goes on as itself. Called before anything else starts.
pub fn serve_sandboxed_if_asked(args: &[OsString]) -> Option<u8> {
    if args.get(1).and_then(|a| a.to_str()) != Some(MODE) {
        return None;
    }
    Some(sandboxed(&args[2..]))
}

/// The trampoline: `rest` is the profile, the child and its arguments. The profile is applied to this
/// process, which then becomes the child; a child the system will not confine is never run.
pub fn sandboxed(rest: &[OsString]) -> u8 {
    let (Some(profile), Some(program)) = (rest.first().and_then(|p| p.to_str()), rest.get(1))
    else {
        eprintln!("{UNCONFINED}the trampoline was not given a profile and a program");
        return UNCONFINED_CODE;
    };
    if let Err(why) = crate::confine::apply(profile) {
        eprintln!("{UNCONFINED}{why}");
        return UNCONFINED_CODE;
    }
    become_child(Path::new(program), &rest[2..])
}

#[cfg(unix)]
fn become_child(program: &Path, args: &[OsString]) -> u8 {
    use std::os::unix::process::CommandExt;
    let e = Command::new(program).args(args).exec();
    eprintln!(
        "cc-sandbox: {} could not be started: {e}",
        program.display()
    );
    NOT_EXECUTED_CODE
}

#[cfg(not(unix))]
fn become_child(_program: &Path, _args: &[OsString]) -> u8 {
    eprintln!("{UNCONFINED}the sandbox on this system comes with Linux and Windows (E18)");
    UNCONFINED_CODE
}

#[cfg(test)]
mod tests;
