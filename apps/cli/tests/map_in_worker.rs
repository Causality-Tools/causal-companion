//! `harness map` as a person's run of it reads its files (S042). This program stands in for `harness`: its
//! `main` serves the sandbox's trampoline and the parser worker first, as `harness`'s does, and then runs
//! the command the way `harness`'s `main` runs it (`cc_cli::run_for_person`), over a temporary data folder
//! and a mock keychain. Its worker names one file rather than reading it, which tells a file read in a
//! worker from one read in this process: no harness of the test library's, so that this program started
//! again is the worker and nothing else.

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
    a_persons_run_of_map_reads_each_file_in_a_worker_in_the_sandbox();
    println!("test a_persons_run_of_map_reads_each_file_in_a_worker_in_the_sandbox ... ok");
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
    let keychain = cc_keychain::MockKeychain::new();
    let data = root.join("data").display().to_string();
    let harness = |args: &[&str]| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let argv = ["harness", "--data-dir", &data]
            .into_iter()
            .chain(args.iter().copied());
        let code = cc_cli::run_for_person(argv, &keychain, &mut out, &mut err);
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
    // And the worker read the other one.
    assert!(
        out.contains("Mapped 2 files: 1 parsed, 0 unchanged, ") && out.contains(", 1 not read"),
        "{out}"
    );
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
