//! The worker served over in-memory pipes: answers in order, a file that does not match its hash never
//! loaded, and an idle worker returning.

use super::*;
use crate::{EmbedSpec, ModelFile, Pooling};
use std::io::{BufReader, Cursor};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc-worker-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp folder");
    dir
}

fn config(models: PathBuf, manifests: &'static [&'static ModelManifest]) -> WorkerConfig {
    WorkerConfig {
        models,
        idle: Duration::from_secs(30),
        threads: 1,
        unconfined: None,
        manifests,
    }
}

/// Serves `lines` to their end and reads back one answer a line.
fn served(lines: &[&str], config: &WorkerConfig) -> (Ended, Vec<Answer>) {
    let input = Cursor::new(lines.iter().map(|l| format!("{l}\n")).collect::<String>());
    let mut out = Vec::new();
    let ended = serve(input, &mut out, config).expect("served");
    let answers = String::from_utf8(out)
        .expect("utf-8")
        .lines()
        .map(|l| serde_json::from_str(l).expect("an answer a line"))
        .collect();
    (ended, answers)
}

fn problem(a: &Answer) -> &str {
    match a {
        Answer::Failed(f) => &f.problem,
        other => panic!("not a failure: {other:?}"),
    }
}

#[test]
fn every_request_is_answered_in_order_one_line_each() {
    let models = temp("order");
    let embed = serde_json::to_string(&Request::Embed {
        model: "no-such-model".into(),
        kind: Kind::Query,
        texts: vec!["a question".into()],
    })
    .expect("json");
    assert!(
        embed.contains(r#""op":"embed""#) && embed.contains(r#""kind":"query""#),
        "{embed}"
    );
    let load = format!(r#"{{"op":"load","model":"{}"}}"#, MODELS[0].id);
    let (ended, answers) = served(
        &[
            r#"{"op":"status"}"#,
            &embed,
            &load,
            "not json",
            r#"{"op":"status"}"#,
        ],
        &config(models.clone(), MODELS),
    );
    assert_eq!(ended, Ended::Closed);
    assert_eq!(answers.len(), 5, "{answers:?}");
    assert_eq!(
        answers[0],
        Answer::Status {
            confined: true,
            why: None
        }
    );
    assert_eq!(problem(&answers[1]), "local-models/unknown-model");
    // Not downloaded: the catalogue's own entry, read back as it is.
    assert_eq!(problem(&answers[2]), "local-models/missing");
    let Answer::Failed(f) = &answers[2] else {
        unreachable!()
    };
    assert_eq!(f.entry().problem, "local-models/missing");
    assert!(
        f.entry().message.contains("is not on this computer"),
        "{f:?}"
    );
    assert_eq!(problem(&answers[3]), "local-models/bad-request");
    assert!(matches!(answers[4], Answer::Status { .. }));
    let _ = std::fs::remove_dir_all(models);
}

/// A model of one small file, whose fingerprint is that of `hello`.
static TINY: ModelManifest = ModelManifest {
    id: "tiny",
    name: "Tiny",
    purpose: "A test model.",
    licence: "Apache-2.0",
    licence_limits: None,
    source: "https://models.example/tiny",
    files: &[ModelFile {
        path: "tokenizer.json",
        size: 5,
        sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
    }],
    embed: Some(EmbedSpec {
        graph: "tokenizer.json",
        tokenizer: "tokenizer.json",
        output: "last_hidden_state",
        pooling: Pooling::Last,
        dimensions: 4,
        max_tokens: 8,
        query_prompt: "",
    }),
};
static ONLY_TINY: [&ModelManifest; 1] = [&TINY];

#[test]
fn a_file_that_does_not_match_its_hash_is_never_loaded() {
    let models = temp("hash");
    // The right size, the wrong bytes.
    std::fs::write(models.join(TINY.files[0].sha256), b"jello").expect("written");
    let embed = r#"{"op":"embed","model":"tiny","kind":"document","texts":["a passage"]}"#;
    let (_, answers) = served(
        &[r#"{"op":"load","model":"tiny"}"#, embed, embed],
        &config(models.clone(), &ONLY_TINY),
    );
    // Refused before anything loads, and checked again each time, since nothing was kept.
    assert_eq!(
        answers.iter().map(problem).collect::<Vec<_>>(),
        ["local-models/hash-mismatch"; 3]
    );
    let Answer::Failed(f) = &answers[0] else {
        unreachable!()
    };
    assert!(f.message.contains("will never be loaded"), "{f:?}");
    let _ = std::fs::remove_dir_all(models);
}

#[test]
fn with_nothing_asked_it_returns_after_its_idle_time() {
    let models = temp("idle");
    let (reader, mut writer) = std::io::pipe().expect("pipe");
    let mut config = config(models.clone(), MODELS);
    config.idle = Duration::from_millis(100);
    config.unconfined = Some("no sandbox on this system".into());
    writer.write_all(b"{\"op\":\"status\"}\n").expect("asked");
    let started = std::time::Instant::now();
    let mut out = Vec::new();
    // The input stays open: only the wait ends it.
    let ended = serve(BufReader::new(reader), &mut out, &config).expect("served");
    assert_eq!(ended, Ended::Idle);
    assert!(started.elapsed() >= Duration::from_millis(100));
    let answer: Answer = serde_json::from_slice(out.trim_ascii_end()).expect("answer");
    assert_eq!(
        answer,
        Answer::Status {
            confined: false,
            why: Some("no sandbox on this system".into())
        }
    );
    drop(writer);
    let _ = std::fs::remove_dir_all(models);
}

#[test]
fn the_workers_arguments_read_back_as_given() {
    let args = WorkerArgs {
        models: PathBuf::from("/data/models"),
        data: Some(PathBuf::from("/data")),
        threads: 4,
    };
    assert_eq!(WorkerArgs::parse(&args.to_args()), Ok(args));
    assert!(WorkerArgs::parse(&[]).is_err());
    assert!(WorkerArgs::parse(&["--models".into()]).is_err());
    assert!(WorkerArgs::parse(&["--threads".into(), "four".into()]).is_err());
}
