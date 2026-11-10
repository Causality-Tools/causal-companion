//! `causal-companion parse-worker` (S042): the app's own program started as the parser worker, through the
//! sandbox with the program as its trampoline too, under the parser's policy, which has the system end a
//! parser that reaches for the network. The program loads the system's window and web frameworks before
//! its `main` runs: nothing they do as it starts ends it, standing alone or inside an app bundle. The
//! bundle here is a stand-in made around the debug program; the bundled, signed app's own check is with
//! the assessments for the end. A page read from the web (S080) is read by the same worker under the
//! same policy, its bytes put by under the data folder as the app puts them.

use cc_ingest::{Caps, FileProblem, Parser, ParserWorker};
use cc_sandbox::{Launch, Sandbox};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Reads a file inside the stand-in home folder, and names a damaged one, with `program` as the worker.
fn reads_as_the_worker(program: PathBuf, root: &Path) {
    let memo = root.join("home/project/memo.md");
    let broken = root.join("home/project/broken.pdf");
    let app = Launch {
        program,
        args: Vec::new(),
    };
    let sandbox = Arc::new(Sandbox::new(
        app.clone(),
        vec![root.join("home"), root.join("data")],
    ));
    let worker = ParserWorker::new(sandbox.clone(), app);
    assert_eq!(worker.check(), Ok(()), "the worker answers its check");
    let caps = Caps::default();
    let read = worker
        .parse("md", &memo, std::fs::read(&memo).expect("bytes"), &caps)
        .expect("read in the worker");
    assert_eq!(read.text, "# Memo\n\nThe parts arrived late.");
    assert!(
        matches!(
            worker.parse("pdf", &broken, std::fs::read(&broken).expect("bytes"), &caps),
            Err(FileProblem::Damaged { kind, .. }) if kind == "pdf"
        ),
        "a damaged file is named in its reader's words"
    );
    if cfg!(target_os = "macos") {
        assert_eq!(sandbox.self_check(), Ok(()));
        assert_eq!(worker.unconfined(), None, "read inside the sandbox");
    } else {
        assert!(worker.unconfined().is_some(), "said when it is not");
    }
    keeps_a_page_read_from_the_web(&worker, root);
}

/// A page read from the web is kept through the same worker: its bytes are put by under the data
/// folder, which no child may read, and are the one file the worker is given. Where the worker reads
/// inside the sandbox the page is read; where it would read outside, the page is given to no reader.
fn keeps_a_page_read_from_the_web(worker: &ParserWorker, root: &Path) {
    let (_data, store) = cc_store::testing::temp_project("desktop-worker-page").expect("project");
    let scratch = root.join("data/scratch/demo/pages");
    let (page, how) = cc_ingest::keep_fetched(
        &store,
        worker,
        &scratch,
        &cc_ingest::FetchedPage {
            asked: "https://ports.example.org/lights",
            address: "https://ports.example.org/lights",
            host: "ports.example.org",
            kind: "html",
            query: None,
            at: 1_794_319_320,
        },
        b"<html><body><p>Leading lights mark the channel.</p></body></html>".to_vec(),
        &Caps::default(),
    )
    .expect("kept");
    assert_eq!(how, cc_ingest::Kept::New);
    match worker.outside_sandbox() {
        None => {
            assert_eq!(
                page.state,
                cc_ingest::DocState::Parsed,
                "{:?}",
                page.problem
            );
            assert_eq!(
                cc_ingest::parsed(&store, &page.id)
                    .expect("read")
                    .expect("parsed")
                    .text,
                "Leading lights mark the channel."
            );
            assert!(
                std::fs::read_dir(&scratch).is_ok_and(|mut d| d.next().is_none()),
                "the bytes put by are removed"
            );
        }
        Some(why) => {
            assert_eq!(page.state, cc_ingest::DocState::Unreadable);
            assert!(
                page.problem.as_deref().is_some_and(|p| p.contains(&why)),
                "{:?}",
                page.problem
            );
        }
    }
}

#[test]
fn the_apps_program_is_the_parser_worker_alone_and_inside_an_app_bundle() {
    let root =
        std::env::temp_dir().join(format!("cc-desktop-parser-worker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bundle = root.join("home/Applications/Stand In.app/Contents");
    for dir in [
        root.join("home/project"),
        root.join("data"),
        bundle.join("MacOS"),
    ] {
        std::fs::create_dir_all(dir).expect("folders");
    }
    std::fs::write(
        root.join("home/project/memo.md"),
        "# Memo\n\nThe parts arrived late.",
    )
    .expect("memo");
    std::fs::write(
        root.join("home/project/broken.pdf"),
        "%PDF-1.7 not really a PDF",
    )
    .expect("broken");
    let program = PathBuf::from(env!("CARGO_BIN_EXE_causal-companion"));
    reads_as_the_worker(program.clone(), &root);

    // The same program inside an app bundle in the home folder, as an app kept there is: the system's
    // frameworks look into a bundle as its program starts.
    let bundled = bundle.join("MacOS/causal-companion");
    std::fs::copy(&program, &bundled).expect("copied");
    std::fs::write(
        bundle.join("Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>causal-companion</string>
<key>CFBundleIdentifier</key><string>example.invented.stand-in</string>
<key>CFBundleName</key><string>Stand In</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
</dict></plist>
"#,
    )
    .expect("plist");
    reads_as_the_worker(bundled, &root);
    let _ = std::fs::remove_dir_all(&root);
}
