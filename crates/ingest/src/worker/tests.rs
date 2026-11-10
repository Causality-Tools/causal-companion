//! The parser worker (S042): this test binary, started again, plays both the sandbox's trampoline and the
//! worker, whose stub parser does what a parser turned by its file would: reach for the network or a file
//! it was not given, crash, panic, run past its time or write past its cap. Any other file it reads as the
//! app does. The home and data folders are stand-ins in a temporary folder; the network is a Unix socket
//! this test listens on, since only `cc-egress` may open a network socket, even in a test.

use super::*;
use crate::{Cue, PageKind, PageSpan, Root, map_roots_with};
use cc_sandbox::Refused;
use cc_store::testing::temp_project;
use std::sync::Mutex;

/// The trampoline: this binary, started with the trampoline's arguments after the sandbox's mode.
#[test]
fn trampoline() {
    let args: Vec<OsString> = std::env::args_os().collect();
    if let Some(at) = args.iter().position(|a| a == cc_sandbox::MODE) {
        std::process::exit(i32::from(cc_sandbox::sandboxed(&args[at + 1..])));
    }
}

/// The worker: this binary, started as the parser worker with the stub parser.
#[test]
fn worker() {
    let args: Vec<OsString> = std::env::args_os().collect();
    // In the trampoline's own run this test is named too, among its child's arguments: it does nothing there.
    if args.iter().any(|a| a == cc_sandbox::MODE) {
        return;
    }
    let Some(at) = args.iter().position(|a| a == PARSE_MODE) else {
        return;
    };
    let code = serve_parse(&args[at + 1..], &stub, &mut std::io::stdout().lock());
    std::process::exit(i32::from(code));
}

/// A reading of `text`, one page.
fn reading(text: &str) -> ParseOut {
    ParseOut {
        text: text.to_string(),
        pages: vec![PageSpan {
            number: 1,
            start: 0,
            end: text.chars().count(),
            kind: PageKind::Page,
        }],
        date: None,
        in_part: None,
        note: None,
    }
}

/// A file that says what to try does it, as a turned parser would, and says what the system answered on its
/// error output, as a tool does; any other file is read as the app reads it.
fn stub(kind: &str, bytes: &[u8], caps: &Caps) -> Result<ParseOut, FileProblem> {
    let said = String::from_utf8_lossy(bytes);
    let (what, rest) = said.split_once(' ').unwrap_or((&said, ""));
    match what {
        #[cfg(unix)]
        "connect" => match std::os::unix::net::UnixStream::connect(rest) {
            Ok(_) => Ok(reading("connected")),
            Err(e) => {
                eprintln!("stub parser: connect {rest}: {e}");
                Ok(reading("read after trying the network"))
            }
        },
        "peek" => match std::fs::read_to_string(rest) {
            Ok(text) => Ok(reading(&text)),
            Err(e) => {
                eprintln!("stub parser: {rest}: {e}");
                Ok(reading("read after trying another file"))
            }
        },
        "abort" => std::process::abort(),
        "panic" => panic!("the stub parser panics"),
        "sleep" => {
            std::thread::sleep(Duration::from_secs(30));
            Ok(reading("woke"))
        }
        "loud" => {
            let line = "x".repeat(1 << 20);
            let mut out = std::io::stdout().lock();
            for _ in 0..12 {
                let _ = writeln!(out, "{line}");
            }
            Ok(reading("loud"))
        }
        _ => parse::parse(kind, bytes, caps),
    }
}

fn this_test() -> PathBuf {
    std::env::current_exe().expect("this test")
}

/// This binary running only `test`, its own arguments after.
fn running(test: &str) -> Launch {
    Launch {
        program: this_test(),
        args: ["--exact", test, "--nocapture", "--"]
            .map(OsString::from)
            .to_vec(),
    }
}

/// Stand-ins for the home and data folders, a folder to map and a sandbox that tells its refusals.
struct Fixture {
    root: PathBuf,
    seen: Arc<Mutex<Vec<Refused>>>,
}

static FIXTURES: AtomicUsize = AtomicUsize::new(0);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "cc-ingest-worker-{}-{}",
            std::process::id(),
            FIXTURES.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["home", "data", "folder"] {
            std::fs::create_dir_all(root.join(dir)).expect("folders");
        }
        std::fs::write(root.join("home/secret.txt"), "the person's own").expect("secret");
        Self {
            root: std::fs::canonicalize(&root).expect("resolved"),
            seen: Arc::default(),
        }
    }

    fn at(&self, p: &str) -> PathBuf {
        self.root.join(p)
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.at(&format!("folder/{rel}"));
        std::fs::write(&p, text).expect("file");
        p
    }

    fn sandbox(&self) -> Arc<Sandbox> {
        let seen = self.seen.clone();
        Arc::new(
            Sandbox::new(
                running("worker::tests::trampoline"),
                vec![self.at("home"), self.at("data")],
            )
            .with_sink(move |r| seen.lock().expect("seen").push(r.clone())),
        )
    }

    fn worker(&self) -> ParserWorker {
        ParserWorker::new(self.sandbox(), running("worker::tests::worker"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// What a worker that ran and wrote `stdout` comes to.
fn ran(code: Option<i32>, stdout: &str, refusals: Vec<Refusal>) -> Ran {
    Ran {
        code,
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
        refusals,
        unconfined: None,
    }
}

#[test]
fn a_reading_and_every_problem_round_trip_as_the_workers_answer() {
    let full = ParseOut {
        text: "Page one.\n\nCosts\n\nSlide\n\n[00:00:01] Sam: hello".into(),
        pages: vec![
            PageSpan {
                number: 1,
                start: 0,
                end: 9,
                kind: PageKind::Page,
            },
            PageSpan {
                number: 2,
                start: 11,
                end: 16,
                kind: PageKind::Sheet("Cost model".into()),
            },
            PageSpan {
                number: 3,
                start: 18,
                end: 23,
                kind: PageKind::Slide,
            },
            PageSpan {
                number: 4,
                start: 25,
                end: 46,
                kind: PageKind::Transcript(vec![Cue {
                    at: 0,
                    seconds: 1,
                    speaker: Some("Sam".into()),
                }]),
            },
        ],
        date: Some("2026-05-01".into()),
        in_part: Some(FileProblem::TooManyPages {
            pages: 300,
            cap: 200,
        }),
        note: Some("1 table nested more than two deep is read flattened into its cell".into()),
    };
    let problems = vec![
        FileProblem::CouldNotOpen("why".into()),
        FileProblem::TooLarge { bytes: 9, cap: 1 },
        FileProblem::TooSlow { seconds: 30 },
        FileProblem::NotReadYet { kind: "doc".into() },
        FileProblem::NotText,
        FileProblem::Damaged {
            kind: "pdf".into(),
            why: "broken".into(),
        },
        FileProblem::Locked {
            kind: "xlsx".into(),
        },
        FileProblem::NeedsOcr { pages: 3 },
        FileProblem::PagesNeedOcr { pages: vec![2, 5] },
        FileProblem::TooManyPages {
            pages: 300,
            cap: 200,
        },
        FileProblem::TooLong {
            chars: 2_000_000,
            cap: 1_000_000,
        },
        FileProblem::TooManyChunks { cap: 4_000 },
    ];
    let f = Fixture::new();
    let file = f.write("any.txt", "any");
    let args = |kind: &str| -> Vec<OsString> {
        vec![
            kind.into(),
            "200".into(),
            "1000000".into(),
            file.clone().into_os_string(),
        ]
    };
    // The worker's end writes the line; the client's end reads it back the same.
    let mut out = Vec::new();
    assert_eq!(
        serve_parse(&args("txt"), &|_, _, _| Ok(full.clone()), &mut out),
        0
    );
    let line = String::from_utf8(out).expect("text");
    assert_eq!(line.lines().count(), 1, "{line}");
    assert_eq!(
        answered(&ran(Some(0), &line, Vec::new()), &Caps::default()),
        Ok(full)
    );
    for problem in problems {
        let mut out = Vec::new();
        let p = problem.clone();
        assert_eq!(
            serve_parse(&args("txt"), &move |_, _, _| Err(p.clone()), &mut out),
            0
        );
        let line = String::from_utf8(out).expect("text");
        assert_eq!(
            answered(&ran(Some(0), &line, Vec::new()), &Caps::default()),
            Err(problem)
        );
    }
    // A parser that panics is answered as the reader in process answers it.
    let mut out = Vec::new();
    assert_eq!(
        serve_parse(&args("pdf"), &|_, _, _| panic!("a test panic"), &mut out),
        0
    );
    assert_eq!(
        answered(
            &ran(Some(0), &String::from_utf8_lossy(&out), Vec::new()),
            &Caps::default()
        ),
        Err(parse::stopped_on("pdf"))
    );
    // Arguments it does not know are refused.
    let mut out = Vec::new();
    assert_eq!(serve_parse(&args("txt")[..3], &stub, &mut out), 2);
    assert_eq!(serve_parse(&[], &stub, &mut out), 2);
    assert!(out.is_empty());
}

#[test]
fn a_worker_that_breaks_overruns_or_is_refused_names_why_and_its_reading_is_not_used() {
    let caps = Caps::default();
    let good = serde_json::to_string(&Answer::Read(reading("fine"))).expect("json");
    let could_not = |why: &str| Err(FileProblem::CouldNotOpen(why.into()));
    // The test harness's own lines before the answer are passed over.
    assert_eq!(
        answered(
            &ran(Some(0), &format!("\nrunning 1 test\n{good}\n"), Vec::new()),
            &caps
        ),
        Ok(reading("fine"))
    );
    assert_eq!(
        answered(&ran(None, "", Vec::new()), &caps),
        could_not("its reader was stopped before it answered")
    );
    assert_eq!(
        answered(&ran(Some(101), "half a line", Vec::new()), &caps),
        could_not("its reader ended with code 101 before it answered")
    );
    assert_eq!(
        answered(&ran(Some(0), "{not json", Vec::new()), &caps),
        could_not("its reader's answer could not be read")
    );
    assert_eq!(
        answered(
            &ran(None, "", vec![Refusal::Time(Duration::from_secs(30))]),
            &caps
        ),
        Err(FileProblem::TooSlow { seconds: 30 })
    );
    assert_eq!(
        answered(&ran(None, &good, vec![Refusal::Output(16 << 20)]), &caps),
        could_not("its reader wrote more than the 16 MB it may")
    );
    // A reading from a worker the sandbox refused something is never used, whatever it answered.
    let refused = answered(
        &ran(
            Some(0),
            &good,
            vec![Refusal::Socket {
                said: "connect: Operation not permitted".into(),
            }],
        ),
        &caps,
    );
    assert_eq!(
        refused,
        could_not(
            "the sandbox refused its reader, which tried to open a socket of its own (connect: Operation not permitted)"
        )
    );
    // Pages outside its text, or more text than the cap, do not hold together.
    let mut outside = reading("fine");
    outside.pages[0].end = 99;
    let line = serde_json::to_string(&Answer::Read(outside)).expect("json");
    assert_eq!(
        answered(&ran(Some(0), &line, Vec::new()), &caps),
        could_not("its reader's answer did not fit its text")
    );
    let small = Caps {
        max_chars: 2,
        ..Caps::default()
    };
    assert_eq!(
        answered(&ran(Some(0), &good, Vec::new()), &small),
        could_not("its reader's answer did not fit its text")
    );
}

#[cfg(unix)]
#[test]
fn the_map_reads_each_file_in_a_worker_and_one_that_crashes_panics_or_overruns_is_named_and_the_next_read()
 {
    let f = Fixture::new();
    for (name, text) in [
        ("a-crash.txt", "abort"),
        ("b-panic.txt", "panic"),
        ("c-slow.txt", "sleep"),
        ("d-loud.txt", "loud"),
        (
            "e-memo.md",
            "# Memo\n\nAda Byron decided to delay the launch.",
        ),
        ("f-broken.pdf", "%PDF-1.7 not really a PDF"),
    ] {
        f.write(name, text);
    }
    let (_t, store) = temp_project("worker-map").expect("project");
    let caps = Caps {
        parse_seconds: 2,
        max_chars: 1_000,
        ..Caps::default()
    };
    let worker = f.worker();
    let roots = [Root {
        path: f.at("folder"),
        prefix: String::new(),
    }];
    let report = map_roots_with(&roots, &store, &caps, &worker, |_| {}, &|| false).expect("mapped");
    assert_eq!(worker.check(), Ok(()), "the worker answers its check");
    let named: Vec<&str> = report.unreadable.iter().map(|n| n.path.as_str()).collect();
    assert_eq!(
        named,
        [
            "a-crash.txt",
            "b-panic.txt",
            "c-slow.txt",
            "d-loud.txt",
            "f-broken.pdf"
        ],
        "{report:?}"
    );
    let problems: Vec<&FileProblem> = report.unreadable.iter().map(|n| &n.problem).collect();
    assert_eq!(
        problems[..4],
        [
            &FileProblem::CouldNotOpen("its reader was stopped before it answered".into()),
            &parse::stopped_on("txt"),
            &FileProblem::TooSlow { seconds: 2 },
            &FileProblem::CouldNotOpen(format!(
                "its reader wrote more than the {} MB it may",
                answer_cap(&caps) / (1024 * 1024)
            )),
        ]
    );
    // A damaged file is named in its reader's own words, from the worker as in process.
    assert!(
        matches!(problems[4], FileProblem::Damaged { kind, .. } if kind == "pdf"),
        "{:?}",
        problems[4]
    );
    assert_eq!(report.parsed, 1, "the file after them is read");
    let memo = crate::parsed(&store, &crate::doc_id("e-memo.md"))
        .expect("read")
        .expect("parsed");
    assert_eq!(
        memo.text,
        "# Memo\n\nAda Byron decided to delay the launch."
    );
    assert_eq!(
        report.unconfined.is_some(),
        !cfg!(target_os = "macos"),
        "{:?}",
        report.unconfined
    );
    // A worker stopped at its limit is a fact of the launcher's, told to the sink.
    let seen = f.seen.lock().expect("seen");
    assert!(
        seen.iter()
            .any(|r| r.policy == "parser" && r.refusal == Refusal::Time(Duration::from_secs(2))),
        "{seen:?}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_parser_in_the_worker_that_tries_to_connect_or_read_another_file_is_refused_and_not_used() {
    use std::os::unix::net::UnixListener;
    let f = Fixture::new();
    let socket = f.at("s");
    let listener = UnixListener::bind(&socket).expect("listening");
    listener.set_nonblocking(true).expect("nonblocking");
    let net = f.write("net.txt", &format!("connect {}", socket.display()));
    let peek = f.write(
        "peek.txt",
        &format!("peek {}", f.at("home/secret.txt").display()),
    );
    let worker = f.worker();
    let sandbox = f.sandbox();
    assert_eq!(sandbox.self_check(), Ok(()), "the sandbox holds");
    let caps = Caps::default();
    let Err(FileProblem::CouldNotOpen(why)) = worker.parse("txt", &net, Vec::new(), &caps) else {
        panic!("the parser that tried the network was read");
    };
    assert!(
        why.starts_with("the sandbox refused its reader, which tried to open a socket of its own"),
        "{why}"
    );
    assert!(
        matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "nothing reached the listener"
    );
    let Err(FileProblem::CouldNotOpen(why)) = worker.parse("txt", &peek, Vec::new(), &caps) else {
        panic!("the parser that read another file was read");
    };
    assert!(
        why.contains("tried to read or write") && why.contains("home/secret.txt"),
        "{why}"
    );
    assert_eq!(worker.unconfined(), None, "read inside the sandbox");
    let seen = f.seen.lock().expect("seen");
    assert!(
        seen.iter()
            .any(|r| r.policy == "parser" && matches!(r.refusal, Refusal::Socket { .. })),
        "{seen:?}"
    );
    assert!(
        seen.iter()
            .any(|r| r.policy == "parser" && matches!(r.refusal, Refusal::Outside { .. })),
        "{seen:?}"
    );
    drop(listener);
}

#[test]
fn a_worker_that_does_not_answer_its_check_leaves_files_read_in_the_app_and_says_so() {
    let f = Fixture::new();
    let memo = f.write("memo.md", "# Memo\n\nThe parts arrived late.");
    let worker = ParserWorker::new(
        f.sandbox(),
        Launch {
            program: f.at("no-such-worker"),
            args: Vec::new(),
        },
    );
    let bytes = std::fs::read(&memo).expect("bytes");
    let read = worker
        .parse("md", &memo, bytes, &Caps::default())
        .expect("read in the app");
    assert_eq!(read.text, "# Memo\n\nThe parts arrived late.");
    let said = worker.unconfined().expect("said");
    assert!(
        said.starts_with(
            "Files were read in the app itself, outside the sandbox: its parser worker could not read its own check file ("
        ),
        "{said}"
    );
}
