//! `harness parse-worker` (S042): the command started as the parser worker, through the sandbox with the
//! command as its trampoline too, as the app's own program is, under the parser's policy, which has the
//! system end a parser that reaches for the network: nothing the command does as it starts ends it. It
//! reads the one file it is given, even inside the home folder, where a project's folder is, while the
//! rest of that folder stays refused.

use cc_ingest::{Caps, FileProblem, Parser, ParserWorker};
use cc_sandbox::{Launch, Sandbox};
use std::sync::Arc;

#[test]
fn the_harness_is_the_parser_worker_and_reads_a_file_inside_the_home_folder() {
    let root = std::env::temp_dir().join(format!("cc-cli-parser-worker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["home/project", "data"] {
        std::fs::create_dir_all(root.join(dir)).expect("folders");
    }
    let memo = root.join("home/project/memo.md");
    std::fs::write(&memo, "# Memo\n\nThe parts arrived late.").expect("memo");
    let broken = root.join("home/project/broken.pdf");
    std::fs::write(&broken, "%PDF-1.7 not really a PDF").expect("broken");
    let harness = Launch {
        program: env!("CARGO_BIN_EXE_harness").into(),
        args: Vec::new(),
    };
    let sandbox = Arc::new(Sandbox::new(
        harness.clone(),
        vec![root.join("home"), root.join("data")],
    ));
    let worker = ParserWorker::new(sandbox.clone(), harness);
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
    let _ = std::fs::remove_dir_all(&root);
}
