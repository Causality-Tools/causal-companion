//! `harness map` as a person's run of it reads its files (S042). This program stands in for `harness`: its
//! `main` serves the sandbox's trampoline and the parser worker first, as `harness`'s does, and then runs
//! the command the way `harness`'s `main` runs it (`cc_cli::run_for_person`), over a temporary data folder
//! and a mock keychain. Its worker names one file rather than reading it, which tells a file read in a
//! worker from one read in this process: no harness of the test library's, so that this program started
//! again is the worker and nothing else. On macOS the folder holds a scan too, which the map reads through
//! the OCR worker (S043), this program started once more under the OCR worker's policy. What `cargo test` asks of a test program (a name to run, `--exact`,
//! `--skip`, `--list`) it answers itself, so a run of other tests by name does not run this one.

use cc_ingest::{Caps, FileProblem, InProcess, ParseOut, Parser};
use std::ffi::OsString;
use std::path::Path;

/// What this program's worker says of the file it names, where `harness`'s would read it.
const NAMED_BY_THE_WORKER: &str = "this test's worker was handed it";

/// The worker's parser: a file that starts "Name me" is named, any other read as the app reads it.
fn naming(kind: &str, bytes: &[u8], caps: &Caps) -> Result<ParseOut, FileProblem> {
    if bytes.starts_with(b"Name me") {
        return Err(FileProblem::CouldNotOpen(NAMED_BY_THE_WORKER.into()));
    }
    InProcess.parse(kind, Path::new(""), bytes.to_vec(), caps)
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    if let Some(code) = cc_app::serve_sandboxed_if_asked(&args) {
        std::process::exit(i32::from(code));
    }
    if args.get(1).is_some_and(|a| a == cc_ingest::PARSE_MODE) {
        let code = cc_ingest::serve_parse(&args[2..], &naming, &mut std::io::stdout().lock());
        std::process::exit(i32::from(code));
    }
    match asked(TEST, &args) {
        Asked::Listed => println!("{TEST}: test\n\n1 test, 0 benchmarks"),
        Asked::PassedOver => println!("\nrunning 0 tests\n\n{TEST}: passed over, not asked for"),
        Asked::Run => {
            a_persons_run_of_map_reads_each_file_in_a_worker_in_the_sandbox();
            println!("\nrunning 1 test\ntest {TEST} ... ok");
        }
    }
}

/// This program's one test, as `cargo test` names it.
const TEST: &str = "a_persons_run_of_map_reads_each_file_in_a_worker_in_the_sandbox";

/// What `cargo test` asked of this program.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    Run,
    Listed,
    PassedOver,
}

/// Reads the program's arguments as the test library's harness reads them: `--list` lists, a name runs
/// the tests that hold it (`--exact`: that are it), `--skip` leaves those out, `--ignored` runs only
/// ignored ones, and an option's value is not a name.
fn asked(test: &str, args: &[OsString]) -> Asked {
    let args: Vec<String> = args
        .iter()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let (mut names, mut skipped) = (Vec::new(), Vec::new());
    let (mut exact, mut list, mut ignored_only, mut all_names) = (false, false, false, false);
    let mut at = args.iter();
    while let Some(a) = at.next() {
        match a.as_str() {
            name if all_names || !name.starts_with('-') => names.push(name),
            "--" => all_names = true,
            "--list" => list = true,
            "--exact" => exact = true,
            "--ignored" => ignored_only = true,
            "--skip" => skipped.extend(at.next().map(String::as_str)),
            "--test-threads" | "--logfile" | "--format" | "--color" | "--shuffle-seed" | "-Z" => {
                at.next();
            }
            option => skipped.extend(option.strip_prefix("--skip=")),
        }
    }
    let named = |name: &&str| {
        if exact {
            test == *name
        } else {
            test.contains(*name)
        }
    };
    if ignored_only || skipped.iter().any(named) || !(names.is_empty() || names.iter().any(named)) {
        Asked::PassedOver
    } else if list {
        Asked::Listed
    } else {
        Asked::Run
    }
}

fn a_persons_run_of_map_reads_each_file_in_a_worker_in_the_sandbox() {
    let root = std::env::temp_dir().join(format!("cc-cli-map-in-worker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["data", "folder"] {
        std::fs::create_dir_all(root.join(dir)).expect("folders");
    }
    std::fs::write(
        root.join("folder/memo.md"),
        "# Memo\n\nThe parts arrived late.",
    )
    .expect("memo");
    std::fs::write(root.join("folder/named.txt"), "Name me, whoever reads me.").expect("named");
    // A scan, where this build reads scans (S043; only with cc-ingest's `ocr` feature, off by default,
    // ADR 0098): each page a picture of words and no text layer, which only the OCR worker, a second
    // worker in a sandbox of its own, reads.
    let scans = usize::from(cc_ingest::reads_scans());
    if scans == 1 {
        let scan = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pdf/scanned.pdf");
        std::fs::copy(scan, root.join("folder/scanned.pdf")).expect("scan");
    }
    let keychain = cc_keychain::MockKeychain::new();
    let data = root.join("data").display().to_string();
    let harness = |args: &[&str]| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let argv = ["harness", "--data-dir", &data]
            .into_iter()
            .chain(args.iter().copied());
        let code = cc_cli::run_for_person(argv, &keychain, None, &mut out, &mut err);
        (
            code,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    };
    let folder = root.join("folder").display().to_string();
    let (code, _, err) = harness(&["project", "new", "Demo", "--folder", &folder]);
    assert_eq!(code, cc_cli::EXIT_OK, "{err}");
    let (code, out, err) = harness(&["map", "Demo"]);
    assert_eq!(code, cc_cli::EXIT_OK, "{err}");
    // The file only this program's worker names is named, so the map handed its files to a worker.
    assert!(
        out.contains(&format!(
            "  named.txt: Couldn't open this file ({NAMED_BY_THE_WORKER})."
        )),
        "{out}"
    );
    // And the worker read the other one, and the OCR worker the scan's pages: it is parsed, not named.
    assert!(
        out.contains(&format!(
            "Mapped {} files: {} parsed, 0 unchanged, ",
            2 + scans,
            1 + scans
        )) && out.contains(", 1 not read"),
        "{out}"
    );
    assert!(!out.contains("  scanned.pdf: "), "{out}");
    if cfg!(target_os = "macos") {
        // In the sandbox: nothing is said of files read outside it.
        assert!(!out.contains("outside the sandbox"), "{out}");
    } else {
        assert!(
            out.contains("Files were read by the parser worker outside the sandbox: "),
            "{out}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
