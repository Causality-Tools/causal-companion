//! The launcher (S063): every child process the app starts runs under its [`Policy`], with a time limit
//! and an output cap. On macOS the policy's Seatbelt profile is applied through libSystem's `sandbox_init`,
//! never the deprecated `sandbox-exec` command: the launcher starts a trampoline (the app's own program in
//! sandboxed mode), which confines itself and then becomes the child with `exec`, so the child is confined
//! before its first instruction and everything it starts inherits the sandbox. The one `unsafe` call stays
//! the model worker's (confine.rs). What the child was refused is told to a sink the caller logs: its
//! limits and the system's ending a parser that reached for the network (S042) as the launcher saw them,
//! anything else as the child's own error output reports it.
//!
//! What a child starts is ended with its run twice over. The run is a process group of its own, ended at
//! the end; no child may leave it by `setsid` or `setpgid` (the profile refuses both). One started into a
//! group of its own by `posix_spawn`'s own flags (Node's `detached`, Rust's `process_group`) is not in the
//! group, so before the child runs the trampoline starts a sweeper inside the sandbox, which waits on the
//! trampoline's standard input. The launcher holds that input for the run; at its end it writes there the
//! person's processes started during the run, and the sweeper ends each of them that it may: a sandboxed
//! process may signal only its own sandbox's, so only the run's are ended, whoever else is listed. A child
//! that ends the sweeper first can still leave a process running after its run, inside its sandbox (the
//! spike's open gap).
//!
//! Where the sandbox fails its self-check, commands and add-ons stay off, with why; the app's own workers
//! then run as plain children with no network permission asked, and say so (the spike's fallback).

use crate::Launch;
use crate::policy::{Policy, STARTS_OTHERS, profile, resolved, unsafe_grant};
use cc_catalogue::{Catalogued, Entry};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The program's first argument that starts it as the trampoline: `<program> sandboxed <profile>
/// <child> <child's arguments>`.
pub const MODE: &str = "sandboxed";

/// What the trampoline writes as the first line of its error output, before why, when the system refused
/// its sandbox. Trusted only with [`UNCONFINED_CODE`]: a child's own output can say anything.
const UNCONFINED: &str = "cc-sandbox: not confined: ";

/// The trampoline's exit code when the system refused its sandbox, so the child never ran.
const UNCONFINED_CODE: u8 = 125;

/// The signal the system ends a child with, which no process can catch or hold off.
const SIGKILL: i32 = 9;

/// How long the launcher waits, once it lets the trampoline's input go, for the sweeper to end what is left.
const SWEPT_WITHIN: Duration = Duration::from_secs(2);

/// The trampoline's exit code when the child could not be started inside the sandbox.
const NOT_EXECUTED_CODE: u8 = 127;

/// What the self-check's child is given to read inside its folder and outside it.
const INSIDE: &str = "inside its folder";
const OUTSIDE: &str = "outside its folder";

/// The folders a child's tools are looked for in, in this order, as its `PATH`: the system's own, then
/// `/usr/local/bin`, where an official package (Node.js) puts the tools the person installed. The
/// system's come first, so nothing there stands in for one of them. Every profile already reads `/usr`.
pub const TOOL_FOLDERS: &[&str] = &["/usr/bin", "/bin", "/usr/sbin", "/sbin", "/usr/local/bin"];

/// How long a child is given, and how much it may write to its output and error output together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub time: Duration,
    pub output: usize,
}

/// What a child was refused, each in the words a step shows. Its limits are the launcher's own, and so is
/// the system's ending a parser that reached for the network, which the launcher sees in how the child
/// ended; every other refusal is read from the child's error output, in its own words, so a child can hide
/// one it was refused or claim one it was not: those are told as its own report.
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
    /// Whoever ran it stopped it before it ended ([`Sandbox::run_until`]), as a run that is stopped
    /// stops its command.
    Stopped,
    /// The system ended it with its own signal, as the sandbox ends a child whose policy
    /// [ends it on the network](Policy::ends_on_network) the moment it reaches for one (S042). No limit of
    /// the launcher's stopped it; the launcher cannot tell the sandbox's signal from the same signal sent by
    /// someone else, so it is said as the system's ending it.
    Ended,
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
            Self::Stopped => "stopped when the app stopped waiting for it".into(),
            Self::Ended => {
                "was ended by the system, as the sandbox ends it when it reaches for the network"
                    .into()
            }
        }
    }

    /// Whether the refusal is the child's own report, read from its error output, rather than what the
    /// launcher saw itself: one of its limits, its being stopped, or the system's ending the child.
    pub fn reported_by_child(&self) -> bool {
        !matches!(
            self,
            Self::Time(_) | Self::Output(_) | Self::Stopped | Self::Ended
        )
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
    /// The refusal in a sentence: "The add-on /usr/bin/nc tried to open a socket of its own (...), by its
    /// own report." A limit is said as a fact.
    pub fn words(&self) -> String {
        let reported = if self.refusal.reported_by_child() {
            ", by its own report"
        } else {
            ""
        };
        format!(
            "The {} {} {}{reported}.",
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

/// What a supervised child left: its exit code, or the signal that ended it; its output and error output
/// up to the cap; and the limit it was stopped at.
struct Supervised {
    code: Option<i32>,
    signal: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stopped: Option<Refusal>,
}

/// How a child is held: inside the sandbox or, a worker where the sandbox is off, as a plain child; and
/// the switch that stops it once set.
struct Held<'a> {
    confine: bool,
    stop: &'a AtomicBool,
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

    /// Runs `program` with `args` under `policy`, with the scratch folder `scratch` (made when missing),
    /// within `limits`. A command starts in its project folder, anything else with a scratch folder in it.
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
        self.run_until(
            policy,
            program,
            args,
            scratch,
            limits,
            &AtomicBool::new(false),
        )
    }

    /// [`Sandbox::run`], stopped as at a limit once `stop` is set: the child and everything it started
    /// are ended, and what it wrote until then comes back with [`Refusal::Stopped`]. For a child run on
    /// a thread of its own for someone who may stop waiting for it (S071's commands).
    pub fn run_until(
        &self,
        policy: &Policy,
        program: &Path,
        args: &[OsString],
        scratch: &Path,
        limits: Limits,
        stop: &AtomicBool,
    ) -> Result<Ran, LaunchError> {
        let unconfined = match self.self_check() {
            Ok(()) => None,
            Err(why) if policy.needs_sandbox() => return Err(LaunchError::Off(why)),
            Err(why) => Some(why),
        };
        let how = Held {
            confine: unconfined.is_none(),
            stop,
        };
        let mut ran = self.launch(policy, program, args, scratch, limits, how)?;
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
        Held { confine, stop }: Held<'_>,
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
            .env("PATH", TOOL_FOLDERS.join(":"))
            .env("LANG", "en_US.UTF-8");
        if policy.has_scratch() {
            c.env("HOME", &scratch).env("TMPDIR", &scratch);
        } else {
            c.env("HOME", "/var/empty");
        }
        // A command starts in its project folder, the working tree; the rest in their scratch folder
        // or, with none, in `/`.
        c.current_dir(policy.starts_in(&scratch));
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
            signal,
            stdout,
            stderr,
            stopped,
        } = supervise(c, limits, confine, stop)
            .map_err(|e| LaunchError::NotStarted(format!("{}: {e}", started.display())))?;
        let said = String::from_utf8_lossy(&stderr);
        // Only the trampoline's own line, first and with its own code: a child that ran wrote after it.
        if confine
            && code == Some(i32::from(UNCONFINED_CODE))
            && let Some(why) = said.lines().next().and_then(|l| l.strip_prefix(UNCONFINED))
        {
            return Err(LaunchError::Unconfined(why.trim().to_string()));
        }
        // The child's error output only, where tools report what the system refused them: what it writes
        // to its output (a file it read, say) is never taken for a refusal.
        let mut refusals = refusals_in(&said, &policy, &scratch);
        // A confined child whose policy ends it on the network, ended by that signal and by no limit of the
        // launcher's: the system's doing, whatever the child wrote before or says of itself.
        if confine && policy.ends_on_network() && stopped.is_none() && signal == Some(SIGKILL) {
            refusals.push(Refusal::Ended);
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
            Held {
                confine: true,
                stop: &AtomicBool::new(false),
            },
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

/// Runs `c` with its output piped, stopping it (and everything it started) at its time limit, once its
/// output passes the cap, or once `stop` is set. A `confined` child is the trampoline, whose input is held
/// for the run: at its end the trampoline's sweeper is told there what to end.
fn supervise(
    mut c: Command,
    limits: Limits,
    confined: bool,
    stop: &AtomicBool,
) -> std::io::Result<Supervised> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A group of its own, so what it starts is stopped with it.
        c.process_group(0);
    }
    c.stdin(if confined {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = c.spawn()?;
    // Written once, at the end, for the sweeper; the child's own input is empty (the trampoline's doing).
    let mut held = child.stdin.take();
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
        } else if stop.load(Ordering::SeqCst) {
            stopped = Some(Refusal::Stopped);
        }
        if stopped.is_some() {
            // The sweeper ends everything in its sandbox, the child too; then its group is ended, while the
            // child is not yet reaped, so the group's id is still its own.
            sweep(&mut held, &done, started.elapsed());
            end_group(&mut child);
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    // Nothing it started outlives it: the sweeper ends what is left in its sandbox, which the sweeper's own
    // hold on the output tells, and then its group is ended. A group's id is not handed out again while
    // any process in it lives, so only what it started is reached.
    if stopped.is_none() {
        sweep(&mut held, &done, started.elapsed());
        kill_group(child.id());
    }
    drained(&done, SWEPT_WITHIN);
    // One that wrote past its cap and ended before it could be stopped was still cut at the cap.
    if stopped.is_none() && over.load(Ordering::SeqCst) {
        stopped = Some(Refusal::Output(limits.output));
    }
    let take =
        |b: &Arc<Mutex<Vec<u8>>>| std::mem::take(&mut *b.lock().unwrap_or_else(|p| p.into_inner()));
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal = None;
    Ok(Supervised {
        code: status.code(),
        signal,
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

/// Tells the trampoline's sweeper the person's processes started during the run, which has lasted `ran`,
/// and lets its input go: the sweeper ends each of them in the run's sandbox. Then waits until the output
/// is let go too, which the sweeper holds until it has swept. Nothing to sweep when the child was not the
/// trampoline.
fn sweep(held: &mut Option<std::process::ChildStdin>, done: &AtomicUsize, ran: Duration) {
    let Some(mut input) = held.take() else {
        return;
    };
    // Where the child has ended the sweeper, nothing reads this, and what it left runs on (the open gap).
    let _ = writeln!(input, "{}", started_within(ran).join(" "));
    drop(input);
    drained(done, SWEPT_WITHIN);
}

/// The person's own processes started within `ran` (with a margin for `ps`'s whole seconds), by id, the
/// launcher left out. The sweeper may end only those of its own sandbox among them.
fn started_within(ran: Duration) -> Vec<String> {
    let Ok(listed) = Command::new("/bin/ps")
        .args(["-x", "-o", "pid=,etime="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    let launcher = std::process::id().to_string();
    let within = ran.as_secs() + 2;
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (pid, elapsed) = (fields.next()?, fields.next()?);
            (pid != launcher && seconds(elapsed)? <= within).then(|| pid.to_string())
        })
        .collect()
}

/// `ps`'s elapsed time, `[[dd-]hh:]mm:ss`, in seconds.
fn seconds(elapsed: &str) -> Option<u64> {
    let (days, rest) = match elapsed.split_once('-') {
        Some((d, rest)) => (d.parse::<u64>().ok()?, rest),
        None => (0, elapsed),
    };
    let mut secs = 0;
    for part in rest.split(':') {
        secs = secs * 60 + part.parse::<u64>().ok()?;
    }
    Some(days * 86_400 + secs)
}

/// Waits, up to `within`, until both of the child's outputs are read to their end.
fn drained(done: &AtomicUsize, within: Duration) {
    let waited = Instant::now();
    while done.load(Ordering::SeqCst) < 2 && waited.elapsed() < within {
        std::thread::sleep(Duration::from_millis(5));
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

/// The refusals a child's error output reports: the system's "Operation not permitted" (EPERM, which the
/// sandbox answers with, where a plain permission is "Permission denied"), in C tools', Python's and Node's
/// words. A socket's, a path's (a write when the path is one it may read), or another's in its own words.
/// The child writes that output, so each is its own report: never proof of what the system refused.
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
/// process, which then becomes the child; a child the system will not confine is never run. Where the
/// profile lets the child start others, the sweeper is started first, inside the sandbox, on this process's
/// input: its launcher holds that for the run and lists there, at its end, what to end. An input that ends
/// with nothing listed ends nothing.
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
    if profile.contains(STARTS_OTHERS)
        && let Err(why) = start_sweeper()
    {
        eprintln!("{UNCONFINED}its sweeper could not be started ({why})");
        return UNCONFINED_CODE;
    }
    become_child(Path::new(program), &rest[2..])
}

/// Starts the sweeper in this process's sandbox, apart from the child (no child of its, so a child that
/// waits for every child of its own is not kept waiting): a shell that reads the processes its launcher
/// lists on this process's input and ends each but itself, which a sandboxed process may only do to its
/// own sandbox's. Should it find it may signal the launcher, the sandbox does not keep signals in, and it
/// ends nothing.
#[cfg(unix)]
fn start_sweeper() -> Result<(), String> {
    let launcher = std::os::unix::process::parent_id();
    let sweeper = format!(
        "read listed <&3; kill -0 {launcher} 2>/dev/null && exit 0; \
         for p in $listed; do [ \"$p\" = \"$$\" ] || kill -KILL \"$p\" 2>/dev/null; done"
    );
    // The input is kept on a descriptor of its own, since a shell gives what it starts in the background
    // an empty input; the sweeper is a shell of its own, so `$$` is its own id.
    let start = "exec 3<&0 0</dev/null; /bin/sh -c \"$1\" sweeper &";
    match Command::new("/bin/sh")
        .args(["-c", start, "sh", &sweeper])
        .status()
    {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("its shell ended with {s}")),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(not(unix))]
fn start_sweeper() -> Result<(), String> {
    Err("the sandbox on this system comes with Linux and Windows (E18)".into())
}

#[cfg(unix)]
fn become_child(program: &Path, args: &[OsString]) -> u8 {
    use std::os::unix::process::CommandExt;
    // Its input is empty: the trampoline's is the sweeper's to wait on.
    let e = Command::new(program).args(args).stdin(Stdio::null()).exec();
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
