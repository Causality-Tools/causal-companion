//! `harness model-worker` (S017): the command started as the model worker, through the sandbox's own
//! launcher, answering in order with no model downloaded.

use cc_sandbox::{Launch, ModelWorker};
use serde_json::Value;

#[test]
fn the_harness_in_model_mode_answers_that_the_model_is_not_downloaded() {
    let root = std::env::temp_dir().join(format!("cc-cli-model-worker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let models = root.join("data/models");
    std::fs::create_dir_all(&models).expect("models");
    let worker = ModelWorker::new(Launch {
        program: env!("CARGO_BIN_EXE_harness").into(),
        args: vec![
            "model-worker".into(),
            "--models".into(),
            models.clone().into_os_string(),
            "--data".into(),
            root.join("data").into_os_string(),
        ],
    });
    let ask = |line: &str| -> Value {
        serde_json::from_str(&worker.request(line).expect("answered")).expect("an answer a line")
    };
    let status = ask(r#"{"op":"status"}"#);
    // On macOS it puts itself in its sandbox; elsewhere it says why it runs without one.
    if cfg!(target_os = "macos") {
        assert_eq!(status["status"]["confined"], true, "{status}");
    } else {
        assert!(status["status"]["why"].is_string(), "{status}");
    }
    let load = ask(r#"{"op":"load","model":"qwen3-embedding-0.6b-qdrant"}"#);
    assert_eq!(load["failed"]["problem"], "local-models/missing", "{load}");
    assert!(
        load["failed"]["message"]
            .as_str()
            .is_some_and(|m| m.ends_with("is not on this computer.")),
        "{load}"
    );
    let embed = ask(
        r#"{"op":"embed","model":"qwen3-embedding-0.6b-qdrant","kind":"query","texts":["a question"]}"#,
    );
    assert_eq!(
        embed["failed"]["problem"], "local-models/missing",
        "{embed}"
    );
    assert_eq!(worker.starts(), 1);
    drop(worker);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_harness_in_model_mode_refuses_arguments_it_does_not_know() {
    let worker = ModelWorker::new(Launch {
        program: env!("CARGO_BIN_EXE_harness").into(),
        args: vec!["model-worker".into(), "--no-such-flag".into()],
    });
    // It exits at once with a fault, which the client counts as a crash.
    assert!(matches!(
        worker.request(r#"{"op":"status"}"#),
        Err(cc_sandbox::WorkerError::Crashed(_))
    ));
}
