//! The window's map of a folder, composed as the window runs the app (`for_the_window`), reads its files in
//! the parser worker (S042). This program stands in for the app's: its `main` serves the sandbox's
//! trampoline and the parser worker first, as the app's does, and then maps a folder with the window's own
//! command over a temporary data folder and a mock keychain. Its worker names one file rather than reading
//! it, which tells a file read in a worker from one read in this process: no harness of the test library's,
//! so that this program started again is the worker and nothing else. What `cargo test` asks of a test
//! program (a name to run, `--exact`, `--skip`, `--list`) it answers itself, so a run of other tests by
//! name does not run this one.

use causal_companion::pickers::{BackupAnswer, Pickers};
use causal_companion::{commands, core};
use cc_ingest::{Caps, FileProblem, InProcess, ParseOut, Parser};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// What this program's worker says of the file it names, where the app's would read it.
const NAMED_BY_THE_WORKER: &str = "this test's worker was handed it";

/// The worker's parser: a file that starts "Name me" is named, any other read as the app reads it.
fn naming(kind: &str, bytes: &[u8], caps: &Caps) -> Result<ParseOut, FileProblem> {
    if bytes.starts_with(b"Name me") {
        return Err(FileProblem::CouldNotOpen(NAMED_BY_THE_WORKER.into()));
    }
    InProcess.parse(kind, Path::new(""), bytes.to_vec(), caps)
}

/// The system's dialogs, every one cancelled: a map opens none.
struct NoDialogs;

impl Pickers for NoDialogs {
    fn folder(&self, _title: &str) -> Option<PathBuf> {
        None
    }
    fn word_file(&self, _title: &str, _at: &Path) -> Option<PathBuf> {
        None
    }
    fn key_file(&self, _title: &str) -> Option<PathBuf> {
        None
    }
    fn backup_warning(&self, _name: &str) -> BackupAnswer {
        BackupAnswer::Cancel
    }
    fn ask(&self, _title: &str, _words: &str, _yes: &str) -> bool {
        false
    }
    fn unsaved(&self, _name: &str) -> cc_ipc::UnsavedAnswer {
        cc_ipc::UnsavedAnswer::Cancel
    }
    fn confirm_delete(&self, _title: &str, _words: &str) -> bool {
        false
    }
    fn destructive(&self, _title: &str, _words: &str) -> bool {
        false
    }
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
            the_windows_map_reads_each_file_in_a_worker_in_the_sandbox();
            println!("\nrunning 1 test\ntest {TEST} ... ok");
        }
    }
}

/// This program's one test, as `cargo test` names it.
const TEST: &str = "the_windows_map_reads_each_file_in_a_worker_in_the_sandbox";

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

fn the_windows_map_reads_each_file_in_a_worker_in_the_sandbox() {
    let root = std::env::temp_dir().join(format!("cc-desktop-window-map-{}", std::process::id()));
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
    let data = root.join("data");
    // The app as the window opens it: the same composition, over this data folder and no real dialogs.
    // Its core is kept to the process's end, as the app keeps it, whether or not this test passes:
    // dropped, its threads would close their stores while this program, which ends at once, is already
    // exiting, and the store's own clean-up at exit frees what they are still closing.
    let core: &'static core::Core = Box::leak(Box::new(core::Core::start(move || {
        cc_app::App::open(
            data,
            &cc_app::Keys::generate(),
            cc_app::IfMissing::Create,
            core::HOLDER,
        )
        .map(|a| causal_companion::for_the_window(a, Arc::new(NoDialogs)))
        .inspect(|a| {
            // The window's runs are offered the file tools (S209, S338).
            assert!(
                a.file_tools() && !a.file_tools_for_file_kinds(),
                "the window's app offers the file tools to a run of any kind"
            );
        })
        .map_err(commands::open_failure)
    })));
    let folder = root.join("folder").display().to_string();
    let last = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(async {
            let p = commands::new_project(core, "Demo".into(), folder)
                .await
                .expect("made");
            commands::map_project(core, 1, p.id, Arc::new(AtomicBool::new(false)), |_| true)
                .await
                .expect("mapped")
        });
    let cc_ipc::JobFrame::Finished { words, notes, .. } = last else {
        panic!("expected Finished, got {last:?}");
    };
    // The file only this program's worker names is named, so the map handed its files to a worker.
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("named.txt: ") && n.contains(NAMED_BY_THE_WORKER)),
        "{notes:?}"
    );
    // And the worker read the other one.
    assert!(
        words.starts_with("Mapped Demo: 2 files seen, 1 read, 0 unchanged,"),
        "{words}"
    );
    if cfg!(target_os = "macos") {
        // In the sandbox: nothing is said of files read outside it.
        assert!(
            !notes.iter().any(|n| n.contains("outside the sandbox")),
            "{notes:?}"
        );
    } else {
        assert!(
            notes.iter().any(
                |n| n.starts_with("Files were read by the parser worker outside the sandbox: ")
            ),
            "{notes:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
