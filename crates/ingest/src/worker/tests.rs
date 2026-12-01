//! The parser worker (S042): this test binary, started again, plays both the sandbox's trampoline and the
//! worker, whose stub parser does what a parser turned by its file would: reach for the network or a file
//! it was not given, saying nothing of it, or answer first and reach after; crash, panic, run past its time
//! or write past its cap. Any other file it reads as the app does. The home and data folders are stand-ins
//! in a temporary folder; the network is a Unix socket this test listens on, since only `cc-egress` may
//! open a network socket, even in a test.

use super::*;
use crate::{Cue, PageKind, PageSpan, Root, map_roots_with};
#[cfg(all(feature = "ocr", target_os = "macos"))]
use crate::{UnreadPages, read_again, unread_pages};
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

/// A file that says what to try does it, as a parser turned by its file would: it says nothing of what
/// the system answered, and reads on as if nothing had happened. Any other file is read as the app reads
/// it.
fn stub(kind: &str, bytes: &[u8], caps: &Caps) -> Result<ParseOut, FileProblem> {
    // A PDF that ends so stops the OCR worker, and only it: the parser's own reading of it is as ever.
    if kind == "pdf" && caps.ocr_seconds.is_some() && bytes.ends_with(STOPS_OCR) {
        std::process::abort();
    }
    let said = String::from_utf8_lossy(bytes);
    let (what, rest) = said.split_once(' ').unwrap_or((&said, ""));
    match what {
        #[cfg(unix)]
        "connect" => match std::os::unix::net::UnixStream::connect(rest) {
            Ok(_) => Ok(reading("connected")),
            Err(_) => Ok(reading("read after trying the network")),
        },
        // Answers in full first, as the worker would, and only then reaches.
        #[cfg(unix)]
        "answer-then-connect" => {
            let told = Told {
                sha256: sha256_of(bytes),
                answer: Answer::Read(reading("answered before trying the network")),
            };
            println!("{}", serde_json::to_string(&told).expect("json"));
            let _ = std::io::stdout().flush();
            let _ = std::os::unix::net::UnixStream::connect(rest);
            Ok(reading("answered again after trying the network"))
        }
        "peek" => match std::fs::read_to_string(rest) {
            Ok(text) => Ok(reading(&text)),
            Err(_) => Ok(reading("read after trying another file")),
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

/// What a PDF ends with to stop the stub's OCR worker: a comment after its end, which its reader passes.
const STOPS_OCR: &[u8] = b"\n%stops-ocr\n";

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
        FileProblem::NeedsOcr {
            pages: 3,
            why: Unread::NoWords,
        },
        FileProblem::PagesNeedOcr {
            pages: vec![2, 5],
            why: Unread::NotRun("its worker was stopped".into()),
            cut: None,
        },
        FileProblem::PagesNeedOcr {
            pages: vec![7],
            why: Unread::Stored,
            cut: Some(Box::new(FileProblem::TooLong {
                chars: 2_000_000,
                cap: 1_000_000,
            })),
        },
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
    // With the hash of the bytes it read, which the client holds against the map's.
    let of_any = sha256_of(b"any");
    assert!(
        line.starts_with(&format!(r#"{{"sha256":"{of_any}","read":{{"#)),
        "{line}"
    );
    assert_eq!(
        answered(&ran(Some(0), &line, Vec::new()), &of_any, &Caps::default()),
        Ok(full.clone())
    );
    // A reading of other bytes than the map hashed is not used: the file changed between the two reads.
    assert_eq!(
        answered(
            &ran(Some(0), &line, Vec::new()),
            &sha256_of(b"any, since changed"),
            &Caps::default()
        ),
        Err(FileProblem::CouldNotOpen(
            "it changed while it was being read".into()
        ))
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
            answered(&ran(Some(0), &line, Vec::new()), &of_any, &Caps::default()),
            Err(problem)
        );
    }
    // A file the worker could not read at all is named in the system's words, with no hash.
    let mut out = Vec::new();
    let mut missing = args("txt");
    missing[3] = f.at("folder/no-such-file.txt").into_os_string();
    assert_eq!(serve_parse(&missing, &stub, &mut out), 0);
    let line = String::from_utf8(out).expect("text");
    assert!(
        line.starts_with(r#"{"sha256":"","problem":{"CouldNotOpen":""#),
        "{line}"
    );
    // A parser that panics is answered as the reader in process answers it.
    let mut out = Vec::new();
    assert_eq!(
        serve_parse(&args("pdf"), &|_, _, _| panic!("a test panic"), &mut out),
        0
    );
    assert_eq!(
        answered(
            &ran(Some(0), &String::from_utf8_lossy(&out), Vec::new()),
            &of_any,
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
fn a_worker_that_breaks_overruns_or_is_ended_names_why_and_its_reading_is_not_used() {
    let caps = Caps::default();
    let of = sha256_of(b"fine");
    let good = serde_json::to_string(&Told {
        sha256: of.clone(),
        answer: Answer::Read(reading("fine")),
    })
    .expect("json");
    let answered = |ran: &Ran| answered(ran, &of, &caps);
    let could_not = |why: &str| Err(FileProblem::CouldNotOpen(why.into()));
    // The test harness's own lines before the answer are passed over.
    assert_eq!(
        answered(&ran(
            Some(0),
            &format!("\nrunning 1 test\n{good}\n"),
            Vec::new()
        )),
        Ok(reading("fine"))
    );
    assert_eq!(
        answered(&ran(None, "", Vec::new())),
        could_not("its reader was stopped before it answered")
    );
    assert_eq!(
        answered(&ran(Some(101), "half a line", Vec::new())),
        could_not("its reader ended with code 101 before it answered")
    );
    assert_eq!(
        answered(&ran(Some(0), "{not json", Vec::new())),
        could_not("its reader's answer could not be read")
    );
    // An answer with no hash of what was read is no answer.
    let bare = serde_json::to_string(&Answer::Read(reading("fine"))).expect("json");
    assert_eq!(
        answered(&ran(Some(0), &bare, Vec::new())),
        could_not("its reader's answer could not be read")
    );
    assert_eq!(
        answered(&ran(None, "", vec![Refusal::Time(Duration::from_secs(30))])),
        Err(FileProblem::TooSlow { seconds: 30 })
    );
    // The cap on what a worker writes is a whole number of megabytes, and is said as it is.
    assert_eq!(answer_cap(&caps), 16 * 1024 * 1024);
    assert_eq!(
        answered(&ran(None, &good, vec![Refusal::Output(answer_cap(&caps))])),
        could_not("its reader wrote more than the 16 MB it may")
    );
    // A worker the system ended is never used, whatever it answered first and whatever it says.
    assert_eq!(
        answered(&ran(None, &good, vec![Refusal::Ended])),
        could_not(
            "its reader was ended by the system, as the sandbox ends one that reaches for the network"
        )
    );
    // Nor is one whose own error output reports a refusal.
    assert_eq!(
        answered(&ran(
            Some(0),
            &good,
            vec![Refusal::Socket {
                said: "connect: Operation not permitted".into(),
            }],
        )),
        could_not(
            "the sandbox refused its reader, which tried to open a socket of its own (connect: Operation not permitted)"
        )
    );
    // Pages outside its text, or more text than the cap, do not hold together.
    let mut outside = reading("fine");
    outside.pages[0].end = 99;
    let line = serde_json::to_string(&Told {
        sha256: of.clone(),
        answer: Answer::Read(outside),
    })
    .expect("json");
    assert_eq!(
        answered(&ran(Some(0), &line, Vec::new())),
        could_not("its reader's answer did not fit its text")
    );
    let small = Caps {
        max_chars: 2,
        ..Caps::default()
    };
    assert_eq!(
        super::answered(&ran(Some(0), &good, Vec::new()), &of, &small),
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
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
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
            // 1,000 characters' worth and room for its pages, rounded up to a whole megabyte.
            &FileProblem::CouldNotOpen("its reader wrote more than the 9 MB it may".into()),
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

/// The stub parser says nothing of what it tried, as a parser turned by its file would: what happens to it
/// is the system's doing and the launcher's seeing, never its own report.
#[cfg(target_os = "macos")]
#[test]
fn a_parser_in_the_worker_that_reaches_for_the_network_is_ended_and_its_reading_is_not_used() {
    use std::os::unix::net::UnixListener;
    let f = Fixture::new();
    let socket = f.at("s");
    let listener = UnixListener::bind(&socket).expect("listening");
    listener.set_nonblocking(true).expect("nonblocking");
    let worker = f.worker();
    assert_eq!(f.sandbox().self_check(), Ok(()), "the sandbox holds");
    let caps = Caps::default();
    let ended = Err(FileProblem::CouldNotOpen(
        "its reader was ended by the system, as the sandbox ends one that reaches for the network"
            .into(),
    ));
    // One that reads on after trying, and one that had already answered in full before it tried.
    for what in ["connect", "answer-then-connect"] {
        let text = format!("{what} {}", socket.display());
        let file = f.write(&format!("{what}.txt"), &text);
        assert_eq!(
            worker.parse("txt", &file, text.into_bytes(), &caps),
            ended,
            "{what}"
        );
        assert!(
            matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "{what}: nothing reached the listener"
        );
    }
    assert_eq!(worker.unconfined(), None, "read inside the sandbox");
    // The launcher saw each for itself and told the sink; nothing rests on the worker's own words.
    let seen = f.seen.lock().expect("seen");
    let told: Vec<&Refusal> = seen
        .iter()
        .filter(|r| r.policy == "parser")
        .map(|r| &r.refusal)
        .collect();
    assert_eq!(told, [&Refusal::Ended, &Refusal::Ended], "{seen:?}");
    drop(listener);
}

/// S080: a page read from the web is read in a worker too, under the parser's policy. Its bytes are put
/// by under the data folder, which no child may read, and are the one file its worker is given; one
/// whose reader reaches for the network is ended by the system, and the page is kept as one that could
/// not be read, with nothing of it read.
#[cfg(target_os = "macos")]
#[test]
fn a_page_read_from_the_web_is_read_in_the_worker_under_the_parsers_policy() {
    use crate::{DocState, FetchedPage, Kept, keep_fetched};
    use std::os::unix::net::UnixListener;
    let f = Fixture::new();
    let socket = f.at("s");
    let listener = UnixListener::bind(&socket).expect("listening");
    listener.set_nonblocking(true).expect("nonblocking");
    let worker = f.worker();
    assert_eq!(f.sandbox().self_check(), Ok(()), "the sandbox holds");
    assert_eq!(
        worker.outside_sandbox(),
        None,
        "it reads inside the sandbox"
    );
    let (_t, store) = temp_project("worker-page").expect("project");
    let scratch = f.at("data/scratch/pages");
    let page = |address: &'static str, kind: &'static str| FetchedPage {
        asked: address,
        address,
        host: "ports.example.org",
        kind,
        query: None,
        at: 1_794_319_320,
    };

    let (kept, how) = keep_fetched(
        &store,
        &worker,
        &scratch,
        &page("https://ports.example.org/lights", "html"),
        b"<html><body><p>Leading lights mark the channel.</p></body></html>".to_vec(),
        &Caps::default(),
    )
    .expect("kept");
    assert_eq!((how, kept.state), (Kept::New, DocState::Parsed));
    assert_eq!(
        crate::parsed(&store, &kept.id)
            .expect("read")
            .expect("parsed")
            .text,
        "Leading lights mark the channel."
    );

    // A page whose reader is turned by it: the worker is ended as it reaches for the network.
    let turned = format!("connect {}", socket.display());
    let (unread, _) = keep_fetched(
        &store,
        &worker,
        &scratch,
        &page("https://ports.example.org/turned.txt", "txt"),
        turned.into_bytes(),
        &Caps::default(),
    )
    .expect("kept");
    assert_eq!(unread.state, DocState::Unreadable);
    assert_eq!(
        unread.problem.as_deref(),
        Some(
            "Couldn't read this page (its reader was ended by the system, as the sandbox ends one that reaches for the network)."
        )
    );
    assert!(
        crate::parsed(&store, &unread.id).expect("read").is_none(),
        "nothing of it was read"
    );
    assert!(
        matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "nothing reached the listener"
    );
    assert_eq!(worker.unconfined(), None, "read inside the sandbox");
    assert!(
        scratch.read_dir().expect("scratch").next().is_none(),
        "the bytes put by are removed"
    );
    // Each was a worker of its own under the parser's policy: the launcher told the one it saw ended.
    let seen = f.seen.lock().expect("seen");
    let told: Vec<(&str, &Refusal)> = seen.iter().map(|r| (r.policy, &r.refusal)).collect();
    assert_eq!(told, [("parser", &Refusal::Ended)], "{seen:?}");
    drop(listener);
}

/// S080: a page read from the web is read only inside the sandbox. A worker that does not answer its
/// check, or a sandbox that fails its own, says so before anything is fetched, and a page given to
/// either is handed over to no reader: it is kept as one that could not be read, with why.
#[test]
fn a_page_read_from_the_web_is_not_read_outside_the_sandbox() {
    use crate::{DocState, FetchedPage, keep_fetched};
    let f = Fixture::new();
    let no_worker = ParserWorker::new(
        f.sandbox(),
        Launch {
            program: f.at("no-such-worker"),
            args: Vec::new(),
        },
    );
    let no_sandbox = ParserWorker::new(
        Arc::new(Sandbox::new(
            Launch {
                program: "/usr/bin/true".into(),
                args: Vec::new(),
            },
            vec![f.at("home"), f.at("data")],
        )),
        running("worker::tests::worker"),
    );
    let said = no_worker.outside_sandbox().expect("said");
    assert!(
        said.starts_with("the parser worker could not read its own check file (")
            && said.ends_with("), so the app itself would have to read it"),
        "{said}"
    );
    let said = no_sandbox.outside_sandbox().expect("said");
    assert!(
        said.starts_with("the sandbox does not hold (")
            && said.ends_with("), so the parser worker would read it outside"),
        "{said}"
    );

    let (_t, store) = temp_project("worker-page-outside").expect("project");
    let scratch = f.at("data/scratch/pages");
    for (worker, address) in [
        (&no_worker, "https://ports.example.org/lights"),
        (&no_sandbox, "https://ports.example.org/tides"),
    ] {
        let (doc, _) = keep_fetched(
            &store,
            worker,
            &scratch,
            &FetchedPage {
                asked: address,
                address,
                host: "ports.example.org",
                kind: "html",
                query: None,
                at: 1_794_319_320,
            },
            b"<p>Leading lights mark the channel.</p>".to_vec(),
            &Caps::default(),
        )
        .expect("kept");
        assert_eq!(doc.state, DocState::Unreadable, "{address}");
        let why = doc.problem.expect("why");
        assert!(
            why.starts_with(
                "Couldn't read this page (a page from the web is read only inside the sandbox, and the "
            ),
            "{why}"
        );
        assert!(
            crate::parsed(&store, &doc.id).expect("read").is_none(),
            "{address}: nothing of it was read"
        );
    }
    assert!(!scratch.exists(), "its bytes were put by for no reader");
}

/// Another file is refused the parser, in the person's folders or outside them, but the worker is not
/// ended for it and the launcher is told nothing unless the worker says so itself: its reading, which has
/// nothing of the other file in it, is used.
#[cfg(target_os = "macos")]
#[test]
fn a_parser_in_the_worker_is_refused_another_file_and_reads_nothing_of_it() {
    let f = Fixture::new();
    std::fs::write(f.at("beside.txt"), "beside the folders").expect("beside");
    let worker = f.worker();
    assert_eq!(f.sandbox().self_check(), Ok(()), "the sandbox holds");
    for other in ["home/secret.txt", "beside.txt"] {
        let text = format!("peek {}", f.at(other).display());
        let file = f.write("peek.txt", &text);
        assert_eq!(
            worker.parse("txt", &file, text.into_bytes(), &Caps::default()),
            Ok(reading("read after trying another file")),
            "{other}"
        );
    }
    assert_eq!(worker.unconfined(), None, "read inside the sandbox");
    assert!(
        f.seen.lock().expect("seen").is_empty(),
        "nothing was noticed"
    );
}

/// The worker's client hands back no reading of other bytes than the map read: a file that changed between
/// the map's read and the worker's is named instead. What a map then keeps of it is the next test's.
#[cfg(unix)]
#[test]
fn a_reading_of_other_bytes_than_the_map_read_is_named_not_handed_back() {
    let f = Fixture::new();
    let file = f.write("memo.md", "# Memo\n\nThe parts arrived late.");
    let worker = f.worker();
    let before = b"# Memo\n\nThe parts arrived on time.".to_vec();
    assert_eq!(
        worker.parse("md", &file, before, &Caps::default()),
        Err(FileProblem::CouldNotOpen(
            "it changed while it was being read".into()
        ))
    );
    let now = std::fs::read(&file).expect("bytes");
    let read = worker
        .parse("md", &file, now, &Caps::default())
        .expect("read");
    assert_eq!(read.text, "# Memo\n\nThe parts arrived late.");
}

/// The parser worker, with the file saved again, as `now`, between the map's read of it and the worker's.
struct SavedMeanwhile<'a> {
    worker: &'a ParserWorker,
    now: &'a str,
}

impl Parser for SavedMeanwhile<'_> {
    fn parse(
        &self,
        kind: &str,
        path: &Path,
        bytes: Vec<u8>,
        caps: &Caps,
    ) -> Result<ParseOut, FileProblem> {
        std::fs::write(path, self.now).expect("saved again");
        self.worker.parse(kind, path, bytes, caps)
    }
}

/// A file read on an earlier map, and saved again between a later map's read of it and the worker's: the
/// map names it and stores nothing of that reading. As with any file a map could not read, its earlier
/// reading goes too, so it is out of search until the next map, which reads it again as it was saved.
#[cfg(unix)]
#[test]
fn a_map_of_a_file_saved_again_as_it_is_read_names_it_keeps_no_reading_and_the_next_map_reads_it() {
    let f = Fixture::new();
    let file = f.write("memo.md", "# Memo\n\nThe parts arrived late.");
    let (_t, store) = temp_project("worker-saved").expect("project");
    let worker = f.worker();
    let roots = [Root {
        path: f.at("folder"),
        prefix: String::new(),
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
    }];
    let map = |parser: &dyn Parser| {
        map_roots_with(&roots, &store, &Caps::default(), parser, |_| {}, &|| false).expect("mapped")
    };
    let id = crate::doc_id("memo.md");
    let text = || {
        crate::parsed(&store, &id)
            .expect("read")
            .map(|parsed| parsed.text)
    };
    let passages = || {
        store
            .db()
            .rows(
                "SELECT COUNT(*) FROM chunk WHERE doc_id = ?",
                &[id.as_str().into()],
            )
            .expect("counted")[0]
            .int(0)
            .expect("a count")
    };
    assert_eq!(map(&worker).parsed, 1);
    assert_eq!(text().as_deref(), Some("# Memo\n\nThe parts arrived late."));
    assert!(passages() > 0, "searchable");

    // The person saves it, and saves it again as the next map reads it.
    std::fs::write(&file, "# Memo\n\nThe parts arrived on time.").expect("saved");
    let report = map(&SavedMeanwhile {
        worker: &worker,
        now: "# Memo\n\nThe parts never arrived.",
    });
    assert_eq!(report.parsed, 0, "{report:?}");
    let named: Vec<(&str, &FileProblem)> = report
        .unreadable
        .iter()
        .map(|n| (n.path.as_str(), &n.problem))
        .collect();
    assert_eq!(
        named,
        [(
            "memo.md",
            &FileProblem::CouldNotOpen("it changed while it was being read".into())
        )]
    );
    // Nothing of that reading is stored, and the earlier one went with it.
    assert_eq!(text(), None);
    assert_eq!(passages(), 0, "out of search until it is read again");

    // The next map reads it again, as it was saved.
    let report = map(&worker);
    assert_eq!(report.parsed, 1, "{report:?}");
    assert!(report.unreadable.is_empty(), "{report:?}");
    assert_eq!(
        text().as_deref(),
        Some("# Memo\n\nThe parts never arrived.")
    );
    assert!(passages() > 0, "searchable again");
}

/// Where the sandbox fails its own check, the worker still reads, as a plain child, and every map says its
/// files were read outside the sandbox, with why.
#[cfg(unix)]
#[test]
fn where_the_sandbox_fails_its_check_the_worker_reads_as_a_plain_child_and_the_map_says_so() {
    let f = Fixture::new();
    f.write("memo.md", "# Memo\n\nThe parts arrived late.");
    // A trampoline that confines nothing and runs nothing: the sandbox's check of itself fails.
    let sandbox = Arc::new(Sandbox::new(
        Launch {
            program: "/usr/bin/true".into(),
            args: Vec::new(),
        },
        vec![f.at("home"), f.at("data")],
    ));
    assert!(sandbox.self_check().is_err());
    let worker = ParserWorker::new(sandbox, running("worker::tests::worker"));
    let (_t, store) = temp_project("worker-plain").expect("project");
    let roots = [Root {
        path: f.at("folder"),
        prefix: String::new(),
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
    }];
    let report = map_roots_with(&roots, &store, &Caps::default(), &worker, |_| {}, &|| false)
        .expect("mapped");
    assert_eq!(worker.check(), Ok(()), "the worker answers its check");
    assert_eq!(report.parsed, 1, "{report:?}");
    let said = report.unconfined.expect("said");
    assert!(
        said.starts_with("Files were read by the parser worker outside the sandbox: ")
            && said.ends_with('.'),
        "{said}"
    );
    assert_eq!(worker.unconfined(), Some(said));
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
    // And a map read that way says so in its report, which the window and `harness map` show.
    let (_t, store) = temp_project("worker-none").expect("project");
    let roots = [Root {
        path: f.at("folder"),
        prefix: String::new(),
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
    }];
    let report = map_roots_with(&roots, &store, &Caps::default(), &worker, |_| {}, &|| false)
        .expect("mapped");
    assert_eq!(report.parsed, 1, "{report:?}");
    assert_eq!(report.unconfined, Some(said));
}

/// The worker is told the seconds OCR may take only as the OCR worker: started as the parser, it reads no
/// picture, and what is not a number of seconds is refused.
#[test]
fn only_the_ocr_worker_is_told_to_read_pictures() {
    let f = Fixture::new();
    let file = f.write("any.txt", "any");
    let asked = std::sync::Mutex::new(Vec::new());
    let note = |_: &str, _: &[u8], caps: &Caps| {
        asked.lock().expect("asked").push(caps.ocr_seconds);
        Ok(reading("any"))
    };
    let mut args: Vec<OsString> = vec![
        "pdf".into(),
        "200".into(),
        "1000000".into(),
        file.into_os_string(),
    ];
    let mut out = Vec::new();
    assert_eq!(serve_parse(&args, &note, &mut out), 0);
    args.push("45".into());
    assert_eq!(serve_parse(&args, &note, &mut out), 0);
    assert_eq!(*asked.lock().expect("asked"), [None, Some(45)]);
    args[4] = "soon".into();
    assert_eq!(serve_parse(&args, &note, &mut out), 2);
    args[4] = "45".into();
    args.push("more".into());
    assert_eq!(serve_parse(&args, &note, &mut out), 2);
    // Three seconds a page and the parse's own time, the pages past the cap not counted.
    let caps = Caps::default();
    assert_eq!(crate::ocr_seconds(&caps, 4), 42);
    assert_eq!(crate::ocr_seconds(&caps, 5_000), 630);
}

/// A first reading's pages say why OCR read none of them when the OCR worker gives no reading.
#[test]
fn a_first_reading_says_why_ocr_was_not_run() {
    let not_run = || Unread::NotRun(String::new());
    let whole: Result<ParseOut, FileProblem> = Err(FileProblem::NeedsOcr {
        pages: 4,
        why: not_run(),
    });
    assert_eq!(pages_without_ocr(&whole), Some(4));
    assert_eq!(
        because(whole, Unread::NoEngine),
        Err(FileProblem::NeedsOcr {
            pages: 4,
            why: Unread::NoEngine
        })
    );
    let mut part = reading("page one");
    part.in_part = Some(FileProblem::PagesNeedOcr {
        pages: vec![2, 3],
        why: not_run(),
        cut: None,
    });
    assert_eq!(pages_without_ocr(&Ok(part.clone())), Some(2));
    let said = because(Ok(part), Unread::NotRun("its reader was stopped".into())).expect("kept");
    assert_eq!(said.text, "page one");
    assert_eq!(
        said.in_part,
        Some(FileProblem::PagesNeedOcr {
            pages: vec![2, 3],
            why: Unread::NotRun("its reader was stopped".into()),
            cut: None,
        })
    );
    // A reading a cap cut short with nothing left for OCR is left as it is.
    let mut capped = reading("page one");
    capped.in_part = Some(FileProblem::TooManyPages {
        pages: 300,
        cap: 200,
    });
    assert_eq!(
        because(Ok(capped.clone()), Unread::NoEngine),
        Ok(capped.clone())
    );
    assert_eq!(pages_without_ocr(&Ok(capped)), None);
    // One a cap cut short that also names pages with no text layer keeps them named beside the cap: they
    // are read by OCR as any are, and say why when they are not.
    let cut = || {
        Some(Box::new(FileProblem::TooManyPages {
            pages: 300,
            cap: 200,
        }))
    };
    let mut both = reading("page one");
    both.in_part = Some(FileProblem::PagesNeedOcr {
        pages: vec![4, 9, 150],
        why: not_run(),
        cut: cut(),
    });
    assert_eq!(pages_without_ocr(&Ok(both.clone())), Some(3));
    assert_eq!(
        because(Ok(both), Unread::NoTime).expect("kept").in_part,
        Some(FileProblem::PagesNeedOcr {
            pages: vec![4, 9, 150],
            why: Unread::NoTime,
            cut: cut(),
        })
    );
    // A reading OCR has been run on, or one with another problem, is not read again.
    let mut read = reading("page one");
    read.in_part = Some(FileProblem::PagesNeedOcr {
        pages: vec![2],
        why: Unread::NoWords,
        cut: None,
    });
    assert_eq!(pages_without_ocr(&Ok(read)), None);
    assert_eq!(pages_without_ocr(&Ok(reading("all of it"))), None);
    assert_eq!(pages_without_ocr(&Err(FileProblem::NotText)), None);
    // What the OCR worker's own answer makes of the first reading, with the `ocr` feature: ended at its
    // time, the pages say there was no time, which the map leaves for "Try again"; not run, they say why,
    // and the next map tries again; and its word that no page has words is the file's.
    #[cfg(feature = "ocr")]
    {
        let whole = |why: Unread| Err(FileProblem::NeedsOcr { pages: 4, why });
        assert_eq!(
            without_ocr(whole(not_run()), FileProblem::TooSlow { seconds: 72 }),
            whole(Unread::NoTime)
        );
        assert_eq!(
            without_ocr(
                whole(not_run()),
                FileProblem::CouldNotOpen("its reader was stopped before it answered".into())
            ),
            whole(Unread::NotRun(
                "its reader was stopped before it answered".into()
            ))
        );
        assert_eq!(
            without_ocr(whole(not_run()), FileProblem::NotText),
            whole(Unread::NotRun(
                "Couldn't open this file: it is not plain text (UTF-8)".into()
            ))
        );
        assert_eq!(
            without_ocr(
                whole(not_run()),
                FileProblem::NeedsOcr {
                    pages: 4,
                    why: Unread::NoWords
                }
            ),
            whole(Unread::NoWords)
        );
    }
}

/// A check of the engine that failed is made again once a map begins or the person asks for a file to be
/// read again, so "Try again" can read a page in a session whose first check failed; one that passed is
/// kept for the session.
#[test]
fn a_failed_check_of_the_engine_is_made_again_when_asked_and_a_passed_one_is_kept() {
    let f = Fixture::new();
    let worker = f.worker();
    let failed = || Err("its models could not be made ready".to_string());
    assert_eq!(worker.ocr_check_by(failed), failed());
    // Kept: the files of one map are not each made to wait for a check that fails.
    assert_eq!(worker.ocr_check_by(|| Ok(())), failed());
    worker.check_again();
    assert_eq!(worker.ocr_check_by(|| Ok(())), Ok(()));
    worker.check_again();
    assert_eq!(worker.ocr_check_by(failed), Ok(()));
    // The map and "Try again" both ask.
    let (_t, store) = temp_project("check-again").expect("project");
    let roots = [Root {
        path: f.at("folder"),
        prefix: String::new(),
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
    }];
    let fresh = f.worker();
    assert_eq!(fresh.ocr_check_by(failed), failed());
    map_roots_with(&roots, &store, &Caps::default(), &fresh, |_| {}, &|| false).expect("mapped");
    assert_eq!(fresh.ocr_check_by(|| Ok(())), Ok(()));
}

/// S043: the app's map reads a scan through the OCR worker, a process of its own in the OCR worker's
/// sandbox: its pages' words are stored, chunked and found, each cited as read by OCR; a page whose picture
/// holds no words, and a scan with no picture at all, are listed as not read, with why; and where the OCR
/// worker stops, the parser's own reading stands and says OCR could not be run. Try again reads one again.
#[cfg(all(feature = "ocr", target_os = "macos"))]
#[test]
fn the_map_reads_a_scan_in_the_ocr_worker_and_lists_the_pages_it_could_not_read() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pdf");
    let f = Fixture::new();
    for name in ["scanned.pdf", "part-read.pdf", "scan.pdf", "terms.pdf"] {
        std::fs::copy(samples.join(name), f.at(&format!("folder/{name}"))).expect("copy");
    }
    let mut stopping = std::fs::read(samples.join("part-read.pdf")).expect("sample");
    stopping.extend_from_slice(STOPS_OCR);
    std::fs::write(f.at("folder/stops.pdf"), &stopping).expect("write");
    let (_t, store) = temp_project("scans").expect("project");
    let worker = f.worker();
    let roots = [Root {
        path: f.at("folder"),
        prefix: String::new(),
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
    }];
    let caps = Caps::default();
    let report = map_roots_with(&roots, &store, &caps, &worker, |_| {}, &|| false).expect("mapped");
    assert_eq!(worker.check(), Ok(()), "the worker answers its check");
    assert_eq!(
        worker.ocr_check(),
        Ok(()),
        "the engine reads its own picture"
    );
    assert_eq!(report.unconfined, None, "read in the sandbox");

    // The scan is read whole, by OCR, and its words are found on their page.
    let scanned = crate::parsed(&store, &crate::doc_id("scanned.pdf"))
        .expect("read")
        .expect("parsed");
    // The engine's words, looked for one by one: its reading may differ by a letter between systems.
    let words = scanned.text.to_lowercase();
    assert!(
        ["roof", "inspected", "slates", "gutter"]
            .iter()
            .all(|w| words.contains(w)),
        "{}",
        scanned.text
    );
    assert_eq!(
        scanned
            .pages
            .iter()
            .map(|p| p.kind.clone())
            .collect::<Vec<_>>(),
        [PageKind::Scan, PageKind::Scan]
    );
    let hit = &crate::search(&store, "gutter cleared", 5).expect("search")[0];
    assert_eq!(hit.chunk.doc_id, crate::doc_id("scanned.pdf"));
    let at = hit.chunk.start + hit.chunk.text.find("gutter").expect("in the chunk");
    assert_eq!(
        crate::place(&scanned, at, at + 6).as_deref(),
        Some("page 2, read by OCR")
    );
    let docs = crate::documents(&store).expect("documents");
    let doc = |path: &str| docs.iter().find(|d| d.path == path).expect("listed");
    assert_eq!(
        doc("scanned.pdf").note.as_deref(),
        Some("Pages 1 and 2 were read by OCR.")
    );
    assert_eq!(doc("scanned.pdf").state, crate::DocState::Parsed);

    // What OCR could not read is named, each with why, and listed by its pages.
    let named = |list: &[crate::FileNote]| -> Vec<(String, String)> {
        list.iter()
            .map(|n| (n.path.clone(), n.why.clone()))
            .collect()
    };
    let no_words = "Read in part: couldn't read page 3, which has no text the app can read, and OCR found no words on it.";
    let stopped = "Read in part: couldn't read pages 2 and 3, which have no text the app can read, and OCR could not be run on them (its reader was stopped before it answered).";
    let no_picture = "Couldn't read this file: none of its 2 pages has text the app can read, and they hold no picture OCR can read (it may be a scan).";
    assert_eq!(
        named(&report.read_in_part),
        [
            ("part-read.pdf".to_string(), no_words.to_string()),
            ("stops.pdf".to_string(), stopped.to_string())
        ]
    );
    assert_eq!(
        named(&report.unreadable),
        [("scan.pdf".to_string(), no_picture.to_string())]
    );
    assert_eq!(
        doc("part-read.pdf").note.as_deref(),
        Some("Page 2 was read by OCR.")
    );
    let unread = |path: &str, pages: &[u32], whole: bool, why: &str| UnreadPages {
        doc_id: crate::doc_id(path),
        path: path.to_string(),
        pages: pages.to_vec(),
        whole,
        why: why.to_string(),
    };
    assert_eq!(
        unread_pages(&store).expect("unread"),
        [
            unread("part-read.pdf", &[3], false, no_words),
            unread("scan.pdf", &[1, 2], true, no_picture),
            unread("stops.pdf", &[2, 3], false, stopped),
        ]
    );
    // The stopped file's own text is kept: the parser's reading stands.
    let stops = crate::parsed(&store, &crate::doc_id("stops.pdf"))
        .expect("read")
        .expect("parsed");
    assert_eq!(
        stops.text.trim(),
        "Cover note\nThe survey follows on the next page."
    );

    // Try again: the file, saved since without what stopped OCR, is read again, and its page is read.
    std::fs::copy(samples.join("scanned.pdf"), f.at("folder/stops.pdf")).expect("saved again");
    let again = read_again(&roots, &store, &caps, &worker, "stops.pdf").expect("read again");
    assert_eq!(
        (again.parsed, again.read_in_part.len()),
        (1, 0),
        "{again:?}"
    );
    assert_eq!(
        unread_pages(&store)
            .expect("unread")
            .iter()
            .map(|u| u.path.as_str())
            .collect::<Vec<_>>(),
        ["part-read.pdf", "scan.pdf"]
    );
    // One read again as it was is named again; one the project does not list is refused.
    let same = read_again(&roots, &store, &caps, &worker, "part-read.pdf").expect("read again");
    assert_eq!(
        named(&same.read_in_part),
        [("part-read.pdf".to_string(), no_words.to_string())]
    );
    assert!(matches!(
        read_again(&roots, &store, &caps, &worker, "no-such.pdf"),
        Err(crate::IngestError::NoSuchDocument(p)) if p == "no-such.pdf"
    ));

    // The sandbox refused the OCR workers nothing they reported: a worker that stops is no refusal.
    let seen = f.seen.lock().expect("seen");
    assert!(seen.is_empty(), "{seen:?}");
    // Nothing of a page's picture is left behind: each run's scratch folder is removed.
    let left: Vec<String> = std::fs::read_dir(std::env::temp_dir())
        .expect("temporary folder")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&format!("cc-ocr-worker-{}-", std::process::id())))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// ADR 0098: without the `ocr` feature, the default, the map starts no OCR worker, on macOS too. A scan of
/// pictures of words is listed as not read, and a file that stops any OCR worker it is given is read as far
/// as its text layer goes, its other pages listed: both say the app does not read scans yet.
#[cfg(not(feature = "ocr"))]
#[test]
fn without_the_ocr_feature_no_ocr_worker_is_started_and_scans_are_listed_as_not_read_yet() {
    assert!(!crate::reads_scans());
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pdf");
    let f = Fixture::new();
    std::fs::copy(samples.join("scanned.pdf"), f.at("folder/scanned.pdf")).expect("copy");
    let mut stopping = std::fs::read(samples.join("part-read.pdf")).expect("sample");
    stopping.extend_from_slice(STOPS_OCR);
    std::fs::write(f.at("folder/stops.pdf"), &stopping).expect("write");
    let (_t, store) = temp_project("no-ocr").expect("project");
    let worker = f.worker();
    let roots = [Root {
        path: f.at("folder"),
        prefix: String::new(),
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
    }];
    let report = map_roots_with(&roots, &store, &Caps::default(), &worker, |_| {}, &|| false)
        .expect("mapped");
    let named = |list: &[crate::FileNote]| -> Vec<(String, String)> {
        list.iter()
            .map(|n| (n.path.clone(), n.why.clone()))
            .collect()
    };
    let whole = "Couldn't read this file: none of its 2 pages has text the app can read, and the app does not read scans yet (it may be a scan).";
    // Had an OCR worker been given it, the stub would have stopped it, and the pages would say so.
    let part = "Read in part: couldn't read pages 2 and 3, which have no text the app can read, and the app does not read scans yet.";
    assert_eq!(
        named(&report.unreadable),
        [("scanned.pdf".to_string(), whole.to_string())]
    );
    assert_eq!(
        named(&report.read_in_part),
        [("stops.pdf".to_string(), part.to_string())]
    );
    let stops = crate::parsed(&store, &crate::doc_id("stops.pdf"))
        .expect("read")
        .expect("parsed");
    assert_eq!(
        stops.text.trim(),
        "Cover note\nThe survey follows on the next page."
    );
    let listed: Vec<(String, Vec<u32>, String)> = crate::unread_pages(&store)
        .expect("unread")
        .into_iter()
        .map(|u| (u.path, u.pages, u.why))
        .collect();
    assert_eq!(
        listed,
        [
            ("scanned.pdf".to_string(), vec![1, 2], whole.to_string()),
            ("stops.pdf".to_string(), vec![2, 3], part.to_string()),
        ]
    );
    assert!(f.seen.lock().expect("seen").is_empty());
}

/// S043: a file a cap cuts short still has its pages with no text layer read by OCR, in the app as in
/// process, and one OCR reads no words on is still listed, the cap said beside it.
#[cfg(all(feature = "ocr", target_os = "macos"))]
#[test]
fn a_file_a_cap_cuts_short_still_has_its_scanned_pages_read_by_ocr_and_listed() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pdf");
    let f = Fixture::new();
    std::fs::copy(samples.join("part-read.pdf"), f.at("folder/part-read.pdf")).expect("copy");
    let worker = f.worker();
    let roots = [Root {
        path: f.at("folder"),
        prefix: String::new(),
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
    }];
    let id = crate::doc_id("part-read.pdf");
    // The first two of its three pages: the second is a scan's, and is read by OCR.
    let (_t, store) = temp_project("capped-pages").expect("project");
    let two_pages = Caps {
        max_pages: 2,
        ..Caps::default()
    };
    let report =
        map_roots_with(&roots, &store, &two_pages, &worker, |_| {}, &|| false).expect("mapped");
    assert_eq!(worker.ocr_check(), Ok(()));
    assert_eq!(
        report
            .read_in_part
            .iter()
            .map(|n| n.problem.clone())
            .collect::<Vec<_>>(),
        [FileProblem::TooManyPages { pages: 3, cap: 2 }],
        "{report:?}"
    );
    let read = crate::parsed(&store, &id).expect("read").expect("parsed");
    assert_eq!(
        read.pages
            .iter()
            .map(|p| p.kind.clone())
            .collect::<Vec<_>>(),
        [PageKind::Page, PageKind::Scan]
    );
    assert!(
        read.text.to_lowercase().contains("north wall"),
        "{}",
        read.text
    );
    assert!(unread_pages(&store).expect("unread").is_empty());
    // All three pages, the text cut short: the third, whose picture holds no words, is still listed.
    let (_t, store) = temp_project("capped-length").expect("project");
    let length = Caps {
        max_chars: 60,
        ..Caps::default()
    };
    let report =
        map_roots_with(&roots, &store, &length, &worker, |_| {}, &|| false).expect("mapped");
    let [note] = report.read_in_part.as_slice() else {
        panic!("{report:?}");
    };
    let FileProblem::PagesNeedOcr {
        pages,
        why: Unread::NoWords,
        cut: Some(cut),
    } = &note.problem
    else {
        panic!("{note:?}");
    };
    assert_eq!(pages, &[3]);
    assert!(
        matches!(**cut, FileProblem::TooLong { cap: 60, .. }),
        "{cut:?}"
    );
    assert!(
        note.why.starts_with(
            "Read in part: couldn't read page 3, which has no text the app can read, and OCR found no words on it; and the file has "
        ) && note.why.ends_with(" characters and the first 60 were read."),
        "{}",
        note.why
    );
    let listed = unread_pages(&store).expect("unread");
    assert_eq!(
        listed
            .iter()
            .map(|u| (u.path.as_str(), u.pages.clone()))
            .collect::<Vec<_>>(),
        [("part-read.pdf", vec![3])]
    );
    // In process the same file under the same caps comes to the same.
    let bytes = std::fs::read(samples.join("part-read.pdf")).expect("sample");
    let room = |caps: &Caps| Caps {
        parse_seconds: 180,
        ocr_seconds: Some(120),
        ..caps.clone()
    };
    let in_process = |caps: &Caps| {
        crate::parse::parse_with_limit("pdf", bytes.clone(), &room(caps))
            .expect("read")
            .in_part
    };
    assert_eq!(
        in_process(&two_pages),
        Some(FileProblem::TooManyPages { pages: 3, cap: 2 })
    );
    assert_eq!(in_process(&length).as_ref(), Some(&note.problem));
}
