//! The parser worker (S042, the wiki's Product/Knowledge/Ingest.md): the app's own program started again as
//! `<program> parse-worker <kind> <max pages> <max characters> <file>`, only by the sandbox's launcher and
//! under the parser's policy, which lets it read the one file it is given, write nothing and reach no
//! network. The launcher holds its time cap and ends it there. It reads the file, parses it under the caps
//! and writes one line of JSON to its output: `{"read": ParseOut}` or `{"problem": FileProblem}`.
//!
//! Each file is read by a worker of its own, so one that crashes, is stopped at its time or output cap, or
//! is refused something by the sandbox names its file "couldn't open", with why, and the next file is read.
//! What a worker the sandbox refused something answers is not used: a parser that reached for what it must
//! not has been turned by its file.
//!
//! The first file a session reads is preceded by the worker's check, a file of its own read through it.
//! Where the worker does not answer that, files are read in the app as they were before the worker, and
//! every map says so; where the sandbox failed its own check, the worker runs as a plain child and every map
//! says that.

use crate::parse::{self, ParseOut};
use crate::{Caps, FileProblem, Parser};
use cc_catalogue::Catalogued;
use cc_sandbox::{Launch, LaunchError, Limits, Policy, Ran, Refusal, Sandbox};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// The program's first argument that starts it as the parser worker.
pub const PARSE_MODE: &str = "parse-worker";

/// What the worker's check reads, and must read back.
const CHECK_TEXT: &str = "The parser worker's own check.";

/// What the worker writes: one line of JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Read(ParseOut),
    Problem(FileProblem),
}

/// A parse as the worker runs one: the kind, the file's bytes and the caps.
pub type ParseFn<'a> = dyn Fn(&str, &[u8], &Caps) -> Result<ParseOut, FileProblem> + 'a;

/// When `args` (the program's own, the program first) start it as the parser worker, reads the file it is
/// given, writes its answer and returns the code to exit with; none otherwise, and the program goes on as
/// itself. Called before anything else starts.
pub fn serve_parser_if_asked(args: &[OsString]) -> Option<u8> {
    if args.get(1).and_then(|a| a.to_str()) != Some(PARSE_MODE) {
        return None;
    }
    Some(serve_parse(
        &args[2..],
        &parse::parse,
        &mut std::io::stdout().lock(),
    ))
}

/// The worker: `args` are the file's kind, the page and character caps, and the file. Reads it with
/// `parse` and writes the answer to `out` as one line. A parser that panics is answered as the in-process
/// reader answers it; one that crashes the process answers nothing, which its client names. Exits 0 once
/// it has answered, 2 when its arguments are wrong.
pub fn serve_parse(args: &[OsString], parse: &ParseFn<'_>, out: &mut dyn Write) -> u8 {
    let number = |a: Option<&OsString>| a.and_then(|a| a.to_str()?.parse::<usize>().ok());
    let (Some(kind), Some(max_pages), Some(max_chars), Some(file), None) = (
        args.first().and_then(|a| a.to_str()),
        number(args.get(1)),
        number(args.get(2)),
        args.get(3),
        args.get(4),
    ) else {
        eprintln!("{PARSE_MODE}: expected <kind> <max pages> <max characters> <file>");
        return 2;
    };
    let caps = Caps {
        max_pages,
        max_chars,
        ..Caps::default()
    };
    let answer = match std::fs::read(file) {
        Err(e) => Answer::Problem(FileProblem::CouldNotOpen(e.to_string())),
        Ok(bytes) => {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                parse(kind, &bytes, &caps)
            })) {
                Ok(Ok(read)) => Answer::Read(read),
                Ok(Err(problem)) => Answer::Problem(problem),
                Err(_) => Answer::Problem(parse::stopped_on(kind)),
            }
        }
    };
    let line = serde_json::to_string(&answer).unwrap_or_else(|e| {
        let problem = Answer::Problem(FileProblem::CouldNotOpen(format!(
            "its reading could not be written ({e})"
        )));
        serde_json::to_string(&problem).unwrap_or_default()
    });
    match writeln!(out, "{line}").and_then(|()| out.flush()) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// The parser worker's client: each file is read by `worker` (the app's own program, started as
/// `program args parse-worker ...`) in `sandbox` under the parser's policy, a worker a file.
pub struct ParserWorker {
    sandbox: Arc<Sandbox>,
    worker: Launch,
    checked: OnceLock<Result<(), String>>,
}

impl ParserWorker {
    /// The client for the worker `worker` starts, in `sandbox`; nothing starts until the first file.
    pub fn new(sandbox: Arc<Sandbox>, worker: Launch) -> Self {
        Self {
            sandbox,
            worker,
            checked: OnceLock::new(),
        }
    }

    /// Whether the worker reads, checked once: it is given a file of its own and must read it back. Why not,
    /// in words, when it does not; files are then read in the app.
    pub fn check(&self) -> Result<(), String> {
        self.checked.get_or_init(|| self.check_once()).clone()
    }

    fn check_once(&self) -> Result<(), String> {
        static CHECKS: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cc-parser-check-{}-{}",
            std::process::id(),
            CHECKS.fetch_add(1, Ordering::Relaxed)
        ));
        let file = dir.join("check.txt");
        let made = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, CHECK_TEXT));
        let read = match made {
            Ok(()) => self.in_worker("txt", &file, &Caps::default()),
            Err(e) => Err(FileProblem::CouldNotOpen(format!(
                "its check file could not be made ({e})"
            ))),
        };
        let _ = std::fs::remove_dir_all(&dir);
        match read {
            Ok(out) if out.text == CHECK_TEXT => Ok(()),
            Ok(_) => Err("read its own check file wrongly".into()),
            Err(FileProblem::CouldNotOpen(why)) => {
                Err(format!("could not read its own check file ({why})"))
            }
            Err(problem) => Err(format!(
                "could not read its own check file ({})",
                problem.entry().message.trim_end_matches('.')
            )),
        }
    }

    /// Reads `path` in a worker of its own, under the parser's policy and the caps.
    fn in_worker(&self, kind: &str, path: &Path, caps: &Caps) -> Result<ParseOut, FileProblem> {
        // The file as the system resolves it, which is the one path the policy lets the worker read.
        let file = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut args = self.worker.args.clone();
        args.extend([
            OsString::from(PARSE_MODE),
            kind.into(),
            caps.max_pages.to_string().into(),
            caps.max_chars.to_string().into(),
            file.clone().into_os_string(),
        ]);
        let limits = Limits {
            time: Duration::from_secs(caps.parse_seconds),
            output: answer_cap(caps),
        };
        // The parser's policy gives no scratch folder; the launcher is given one it never makes.
        let scratch: PathBuf = std::env::temp_dir().join("cc-parser-worker");
        match self.sandbox.run(
            &Policy::Parser { file },
            &self.worker.program,
            &args,
            &scratch,
            limits,
        ) {
            Ok(ran) => answered(&ran, caps),
            Err(e) => Err(FileProblem::CouldNotOpen(not_run(&e))),
        }
    }
}

impl Parser for ParserWorker {
    fn parse(
        &self,
        kind: &str,
        path: &Path,
        bytes: Vec<u8>,
        caps: &Caps,
    ) -> Result<ParseOut, FileProblem> {
        match self.check() {
            Ok(()) => self.in_worker(kind, path, caps),
            Err(_) => parse::parse_with_limit(kind, bytes, caps),
        }
    }

    fn unconfined(&self) -> Option<String> {
        match self.check() {
            Err(why) => Some(format!(
                "Files were read in the app itself, outside the sandbox: its parser worker {why}."
            )),
            Ok(()) => self.sandbox.self_check().err().map(|why| {
                format!("Files were read by the parser worker outside the sandbox: {why}.")
            }),
        }
    }
}

/// The most a worker may write: every character of its text escaped (at most six bytes of JSON each), and
/// room for its pages, which are far smaller than its text.
fn answer_cap(caps: &Caps) -> usize {
    caps.max_chars.saturating_mul(8).saturating_add(8 << 20)
}

/// What a worker's run comes to: its reading, or why it has none. A reading is used only from a worker the
/// sandbox refused nothing, that answered within its caps, and whose pages lie inside its text.
fn answered(ran: &Ran, caps: &Caps) -> Result<ParseOut, FileProblem> {
    if let Some(refused) = ran.refusals.iter().find(|r| r.reported_by_child()) {
        return Err(FileProblem::CouldNotOpen(format!(
            "the sandbox refused its reader, which {}",
            refused.words()
        )));
    }
    for refusal in &ran.refusals {
        match refusal {
            Refusal::Time(_) => {
                return Err(FileProblem::TooSlow {
                    seconds: caps.parse_seconds,
                });
            }
            Refusal::Output(cap) => {
                return Err(FileProblem::CouldNotOpen(format!(
                    "its reader wrote more than the {} MB it may",
                    cap / (1024 * 1024)
                )));
            }
            _ => {}
        }
    }
    let said = String::from_utf8_lossy(&ran.stdout);
    let Some(line) = said.lines().rev().find(|l| l.starts_with('{')) else {
        return Err(FileProblem::CouldNotOpen(match ran.code {
            Some(code) => format!("its reader ended with code {code} before it answered"),
            None => "its reader was stopped before it answered".into(),
        }));
    };
    match serde_json::from_str::<Answer>(line) {
        Ok(Answer::Read(out)) if holds(&out, caps) => Ok(out),
        Ok(Answer::Read(_)) => Err(FileProblem::CouldNotOpen(
            "its reader's answer did not fit its text".into(),
        )),
        Ok(Answer::Problem(problem)) => Err(problem),
        Err(_) => Err(FileProblem::CouldNotOpen(
            "its reader's answer could not be read".into(),
        )),
    }
}

/// Whether a reading holds together: its text within the character cap, and each page inside it.
fn holds(out: &ParseOut, caps: &Caps) -> bool {
    let n = out.text.chars().count();
    n <= caps.max_chars && out.pages.iter().all(|p| p.start <= p.end && p.end <= n)
}

/// Why a worker was not run, in the words after "Couldn't open this file".
fn not_run(e: &LaunchError) -> String {
    match e {
        LaunchError::NotStarted(why) => format!("its reader could not be started: {why}"),
        LaunchError::Unconfined(why) => format!("the system refused its reader's sandbox: {why}"),
        LaunchError::Off(why) | LaunchError::Refused(why) => {
            format!("its reader was not run: {why}")
        }
    }
}

#[cfg(test)]
mod tests;
