//! The parser worker (S042, the wiki's Product/Knowledge/Ingest.md): the app's own program started again as
//! `<program> parse-worker <kind> <max pages> <max characters> <file>`, only by the sandbox's launcher and
//! under the parser's policy, which lets it read the one file it is given, write nothing and reach no
//! network. The launcher holds its time cap and ends it there. It reads the file, parses it under the caps
//! and writes one line of JSON to its output: `{"read": ParseOut}` or `{"problem": FileProblem}`, with the
//! SHA-256 of the bytes it read.
//!
//! Each file is read by a worker of its own, so one that crashes or is stopped at its time or output cap
//! names its file "couldn't open", with why, and the next file is read. The sandbox refuses a parser
//! turned by its file whatever it reaches for; that refusal is what stops it. What the launcher sees for
//! itself decides whether a reading is used: a parser that reaches for the network is ended by the system
//! there, and whatever it had answered is dropped, as is a reading from a worker stopped at a cap or one
//! whose own error output reports a refusal. A file read or a write the sandbox refused, which the worker
//! does not report, is refused and not noticed: its reading is used. A reading of other bytes than the map
//! hashed (the file changed between the map's read and the worker's) is not used either: the map names the
//! file as one it could not read, which removes any earlier reading of it too, and the next map reads it
//! again.
//!
//! The first file a session reads is preceded by the worker's check, a file of its own read through it.
//! Where the worker does not answer that, files are read in the app as they were before the worker, and
//! every map says so; where the sandbox failed its own check, the worker runs as a plain child and every map
//! says that. A page read from the web is not read either way (`outside_sandbox`): it is read only by a
//! worker inside the sandbox, and whoever fetches pages asks before fetching one.
//!
//! The OCR worker (S043) is the same program started with one more argument, the seconds OCR may take,
//! under the OCR worker's policy: the parser's, and what the system's text recogniser needs. A file whose
//! first reading names pages with no text layer is read again by it, and that reading used; where it gives
//! none, the first reading stands and its pages say why OCR was not run. The engine is checked once a
//! session, in the app, on a picture of the app's own (ocr.rs). The OCR worker exists only with the crate's
//! `ocr` feature, which is off (ADR 0098): without it none is started, and a page with no text layer says
//! the app does not read scans yet.

use crate::ocr::{self, Unread};
use crate::parse::{self, ParseOut};
use crate::{Caps, FileProblem, Parser};
use cc_catalogue::Catalogued;
use cc_sandbox::{Launch, LaunchError, Limits, Policy, Ran, Refusal, Sandbox};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// The program's first argument that starts it as the parser worker.
pub const PARSE_MODE: &str = "parse-worker";

/// What the worker's check reads, and must read back.
const CHECK_TEXT: &str = "The parser worker's own check.";

/// The worker's reading of its file, or why it has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Read(ParseOut),
    Problem(FileProblem),
}

/// What the worker writes: one line of JSON, its answer and the SHA-256 (in hex) of the bytes it read,
/// empty when it could read none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Told {
    sha256: String,
    #[serde(flatten)]
    answer: Answer,
}

/// The SHA-256 of `bytes`, in hex, as the map keeps a document's.
fn sha256_of(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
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

/// The worker: `args` are the file's kind, the page and character caps, and the file; then, for the OCR
/// worker alone, the seconds OCR may take. Reads it with `parse` and writes the answer to `out` as one
/// line. A parser that panics is answered as the in-process reader answers it; one that crashes the
/// process answers nothing, which its client names. Exits 0 once it has answered, 2 when its arguments are
/// wrong.
pub fn serve_parse(args: &[OsString], parse: &ParseFn<'_>, out: &mut dyn Write) -> u8 {
    let number = |a: Option<&OsString>| a.and_then(|a| a.to_str()?.parse::<usize>().ok());
    let ocr_seconds = match args.get(4) {
        None => Some(None),
        Some(a) => a.to_str().and_then(|a| a.parse::<u64>().ok()).map(Some),
    };
    let (Some(kind), Some(max_pages), Some(max_chars), Some(file), Some(ocr_seconds), None) = (
        args.first().and_then(|a| a.to_str()),
        number(args.get(1)),
        number(args.get(2)),
        args.get(3),
        ocr_seconds,
        args.get(5),
    ) else {
        eprintln!(
            "{PARSE_MODE}: expected <kind> <max pages> <max characters> <file> [<seconds for OCR>]"
        );
        return 2;
    };
    // No OCR unless the client asks: the parser's sandbox gives the engine nothing.
    let caps = Caps {
        max_pages,
        max_chars,
        ocr_seconds,
        ..Caps::default()
    };
    let told = match std::fs::read(file) {
        Err(e) => Told {
            sha256: String::new(),
            answer: Answer::Problem(FileProblem::CouldNotOpen(e.to_string())),
        },
        Ok(bytes) => Told {
            sha256: sha256_of(&bytes),
            answer: match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                parse(kind, &bytes, &caps)
            })) {
                Ok(Ok(read)) => Answer::Read(read),
                Ok(Err(problem)) => Answer::Problem(problem),
                Err(_) => Answer::Problem(parse::stopped_on(kind)),
            },
        },
    };
    let line = serde_json::to_string(&told).unwrap_or_else(|e| {
        let problem = Told {
            sha256: told.sha256.clone(),
            answer: Answer::Problem(FileProblem::CouldNotOpen(format!(
                "its reading could not be written ({e})"
            ))),
        };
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
    /// The OCR engine's check, once made: one that passed is kept for the session, one that failed until
    /// the next map or "Try again" ([`Parser::check_again`]).
    ocr_checked: Mutex<Option<Result<(), String>>>,
}

impl ParserWorker {
    /// The client for the worker `worker` starts, in `sandbox`; nothing starts until the first file.
    pub fn new(sandbox: Arc<Sandbox>, worker: Launch) -> Self {
        Self {
            sandbox,
            worker,
            checked: OnceLock::new(),
            ocr_checked: Mutex::new(None),
        }
    }

    /// Whether this system's OCR engine reads, checked in the app, on a picture of the app's own: the
    /// engine compiles its models the first time an app reads with it, which the OCR worker's sandbox
    /// does not let it do. Why not, in words, when it does not; pages with no text layer then say so. A
    /// check that passed is not made again; one that failed is made again after the next map begins or
    /// the person asks for a file to be read again.
    pub fn ocr_check(&self) -> Result<(), String> {
        self.ocr_check_by(ocr::check)
    }

    /// [`Self::ocr_check`], the engine checked by `check` when no check is kept.
    fn ocr_check_by(&self, check: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        // Held while the engine is checked, so two files met together check it once.
        let mut kept = self
            .ocr_checked
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        kept.get_or_insert_with(check).clone()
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
            Ok(()) => self.in_worker(
                "txt",
                &file,
                &sha256_of(CHECK_TEXT.as_bytes()),
                &Caps::default(),
            ),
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

    /// Reads `path` in a worker of its own, under the parser's policy and the caps. `sha256` is of the
    /// bytes the map read there: a reading of any others is not used.
    fn in_worker(
        &self,
        kind: &str,
        path: &Path,
        sha256: &str,
        caps: &Caps,
    ) -> Result<ParseOut, FileProblem> {
        // The file as the system resolves it, which is the one path the policy lets the worker read.
        let file = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let args = self.worker_args(kind, &file, caps, None);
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
            Ok(ran) => answered(&ran, sha256, caps),
            Err(e) => Err(FileProblem::CouldNotOpen(not_run(&e))),
        }
    }

    /// The worker's arguments for one file; `ocr_seconds` makes it the OCR worker.
    fn worker_args(
        &self,
        kind: &str,
        file: &Path,
        caps: &Caps,
        ocr_seconds: Option<u64>,
    ) -> Vec<OsString> {
        let mut args = self.worker.args.clone();
        args.extend([
            OsString::from(PARSE_MODE),
            kind.into(),
            caps.max_pages.to_string().into(),
            caps.max_chars.to_string().into(),
            file.as_os_str().to_os_string(),
        ]);
        args.extend(ocr_seconds.map(|s| OsString::from(s.to_string())));
        args
    }

    /// Reads `path` again in the OCR worker, a process of its own under the OCR worker's policy, which
    /// reads its `pages` pages with no text layer by this system's engine: within three seconds a page
    /// and the parse's own time, a page not reached by then named. Its scratch folder, where a page's
    /// picture is written for the engine, is made for this run and removed after it.
    #[cfg(feature = "ocr")]
    fn in_ocr_worker(
        &self,
        kind: &str,
        path: &Path,
        sha256: &str,
        caps: &Caps,
        pages: usize,
    ) -> Result<ParseOut, FileProblem> {
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        let file = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let budget = crate::ocr_seconds(caps, pages);
        let args = self.worker_args(kind, &file, caps, Some(budget));
        // The engine's time, then the parse's own again to read the file and answer.
        let seconds = budget.saturating_add(caps.parse_seconds);
        let limits = Limits {
            time: Duration::from_secs(seconds),
            output: answer_cap(caps),
        };
        let scratch = std::env::temp_dir().join(format!(
            "cc-ocr-worker-{}-{}",
            std::process::id(),
            RUNS.fetch_add(1, Ordering::Relaxed)
        ));
        // Where the system keeps each app's compiled models: read by the engine, never written here.
        let caches = std::env::home_dir()
            .unwrap_or_else(|| PathBuf::from("/var/empty"))
            .join("Library/Caches");
        let ran = self.sandbox.run(
            &Policy::Ocr { file, caches },
            &self.worker.program,
            &args,
            &scratch,
            limits,
        );
        let _ = std::fs::remove_dir_all(&scratch);
        let timed = Caps {
            parse_seconds: seconds,
            ..caps.clone()
        };
        match ran {
            Ok(ran) => answered(&ran, sha256, &timed),
            Err(e) => Err(FileProblem::CouldNotOpen(not_run(&e))),
        }
    }

    /// A first reading that names pages with no text layer, read again by OCR: the OCR worker's reading
    /// when it gives one, else the first with why OCR was not run.
    fn with_ocr(
        &self,
        kind: &str,
        path: &Path,
        sha256: &str,
        caps: &Caps,
        first: Result<ParseOut, FileProblem>,
    ) -> Result<ParseOut, FileProblem> {
        let Some(pages) = pages_without_ocr(&first) else {
            return first;
        };
        if caps.ocr_seconds.is_none() {
            return first;
        }
        if !ocr::has_engine() {
            return because(first, Unread::NoEngine);
        }
        if let Err(why) = self.ocr_check() {
            return because(first, Unread::NotRun(why));
        }
        self.by_ocr_worker(kind, path, sha256, caps, pages, first)
    }

    /// The OCR worker's reading of `pages` pages, else the `first` reading with why it gave none.
    #[cfg(feature = "ocr")]
    fn by_ocr_worker(
        &self,
        kind: &str,
        path: &Path,
        sha256: &str,
        caps: &Caps,
        pages: usize,
        first: Result<ParseOut, FileProblem>,
    ) -> Result<ParseOut, FileProblem> {
        match self.in_ocr_worker(kind, path, sha256, caps, pages) {
            Ok(read) => Ok(read),
            Err(problem) => without_ocr(first, problem),
        }
    }

    /// Without the `ocr` feature no OCR worker is started (ADR 0098): the `first` reading stands, its
    /// pages saying the app does not read scans yet. [`ocr::has_engine`] is false then, so this is not
    /// reached; it is here so nothing could start one.
    #[cfg(not(feature = "ocr"))]
    fn by_ocr_worker(
        &self,
        _kind: &str,
        _path: &Path,
        _sha256: &str,
        _caps: &Caps,
        _pages: usize,
        first: Result<ParseOut, FileProblem>,
    ) -> Result<ParseOut, FileProblem> {
        because(first, Unread::NoEngine)
    }
}

/// What a file comes to when the OCR worker answered `problem` and no reading: its own word that no page
/// has words, or the `first` reading, which stands and says why its pages were not read. A worker ended
/// at its time had its turn (the pages say there was no time), so the map does not give it that time
/// again at every map; one that could not be run is tried again at the next.
#[cfg(feature = "ocr")]
fn without_ocr(
    first: Result<ParseOut, FileProblem>,
    problem: FileProblem,
) -> Result<ParseOut, FileProblem> {
    match problem {
        unread @ FileProblem::NeedsOcr { .. } => Err(unread),
        FileProblem::TooSlow { .. } => because(first, Unread::NoTime),
        FileProblem::CouldNotOpen(why) => because(first, Unread::NotRun(why)),
        other => because(
            first,
            Unread::NotRun(other.entry().message.trim_end_matches('.').to_string()),
        ),
    }
}

/// How many pages a reading names as having no text layer and no OCR run on them; none when it names none.
fn pages_without_ocr(reading: &Result<ParseOut, FileProblem>) -> Option<usize> {
    match reading {
        Err(FileProblem::NeedsOcr {
            pages,
            why: Unread::NotRun(_),
        }) => Some(*pages),
        Ok(ParseOut {
            in_part:
                Some(FileProblem::PagesNeedOcr {
                    pages,
                    why: Unread::NotRun(_),
                    ..
                }),
            ..
        }) => Some(pages.len()),
        _ => None,
    }
}

/// A reading whose pages with no text layer say `why` OCR read none of them.
fn because(reading: Result<ParseOut, FileProblem>, why: Unread) -> Result<ParseOut, FileProblem> {
    match reading {
        Err(FileProblem::NeedsOcr { pages, .. }) => Err(FileProblem::NeedsOcr { pages, why }),
        Ok(mut out) => {
            // Any other problem it names is left as it is, a cap that cut it short among them.
            if let Some(FileProblem::PagesNeedOcr { why: said, .. }) = &mut out.in_part {
                *said = why;
            }
            Ok(out)
        }
        other => other,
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
            Ok(()) => {
                let sha256 = sha256_of(&bytes);
                let first = self.in_worker(kind, path, &sha256, caps);
                self.with_ocr(kind, path, &sha256, caps, first)
            }
            // No worker reads: the file is read here, in the app, and every map says so (`unconfined`).
            Err(_) => parse::parse_with_limit(kind, bytes, caps),
        }
    }

    fn check_again(&self) {
        let mut kept = self
            .ocr_checked
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if matches!(*kept, Some(Err(_))) {
            *kept = None;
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

    fn outside_sandbox(&self) -> Option<String> {
        match self.check() {
            Err(why) => Some(format!(
                "the parser worker {why}, so the app itself would have to read it"
            )),
            Ok(()) => self.sandbox.self_check().err().map(|why| {
                format!(
                    "the sandbox does not hold ({why}), so the parser worker would read it outside"
                )
            }),
        }
    }
}

/// A megabyte as the app's words count one.
const MEGABYTE: usize = 1024 * 1024;

/// The most a worker may write: every character of its text escaped (at most six bytes of JSON each), and
/// room for its pages, which are far smaller than its text; a whole number of megabytes, so the words that
/// name it say it exactly.
fn answer_cap(caps: &Caps) -> usize {
    caps.max_chars
        .saturating_mul(8)
        .saturating_add(8 * MEGABYTE)
        .div_ceil(MEGABYTE)
        .saturating_mul(MEGABYTE)
}

/// What a worker's run comes to: its reading, or why it has none. A reading is used only from a worker
/// the system did not end, that the launcher stopped at no cap, whose error output reports no refusal,
/// that read the bytes the map hashed (`sha256`), and whose pages lie inside its text. The sandbox's
/// refusal of anything else it reached for is not seen here.
fn answered(ran: &Ran, sha256: &str, caps: &Caps) -> Result<ParseOut, FileProblem> {
    // The launcher saw this for itself, in how the worker ended: whatever it wrote before is dropped.
    if ran.refusals.contains(&Refusal::Ended) {
        return Err(FileProblem::CouldNotOpen(
            "its reader was ended by the system, as the sandbox ends one that reaches for the network"
                .into(),
        ));
    }
    // The worker's own report, on its error output: a reader turned by its file would not make it.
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
                // The cap is a whole number of megabytes ([`answer_cap`]), so this names it exactly.
                return Err(FileProblem::CouldNotOpen(format!(
                    "its reader wrote more than the {} MB it may",
                    cap / MEGABYTE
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
    let Ok(told) = serde_json::from_str::<Told>(line) else {
        return Err(FileProblem::CouldNotOpen(
            "its reader's answer could not be read".into(),
        ));
    };
    match told.answer {
        Answer::Problem(problem) => Err(problem),
        // Other bytes than the map hashed: stored, its text would not be the text of its hash.
        Answer::Read(_) if told.sha256 != sha256 => Err(FileProblem::CouldNotOpen(
            "it changed while it was being read".into(),
        )),
        Answer::Read(out) if holds(&out, caps) => Ok(out),
        Answer::Read(_) => Err(FileProblem::CouldNotOpen(
            "its reader's answer did not fit its text".into(),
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
