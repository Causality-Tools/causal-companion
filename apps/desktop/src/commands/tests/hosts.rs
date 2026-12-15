//! Stories S422 to S424: the window adds a host in one step, its key from a file, and removes it; it says
//! what is ready without asking a host, and checks the models when told to.

use super::*;
use crate::pickers::{KeyFiles, testing::FakePickers};
use crate::testing::script_probe;
use cc_ipc::{HostStepView, NewHostView};

const KEY: &str = "sk-made-up-0123456789";

fn at(url: String) -> NewHostView {
    NewHostView {
        url,
        accept_plain_http: false,
        api_key: None,
        key_file: None,
        trust: false,
    }
}

/// A key's file is chosen in the system's dialog and read by the core: the window gets its name and a
/// number, never the key. The key is held through an add that is refused and forgotten once it is saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_comes_from_its_file_and_never_to_the_window() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let (t, core) = core("cmd-s423-key");
    let path = t.path().join("gpu-box-key");
    std::fs::write(&path, format!("{KEY}\n")).expect("written");
    let keys = KeyFiles::default();
    let pick = |path: Option<PathBuf>| {
        Arc::new(FakePickers {
            key_file: path,
            ..FakePickers::default()
        })
    };
    assert_eq!(pick_key_file(pick(None), &keys).await.expect("asked"), None);
    let file = pick_key_file(pick(Some(path)), &keys)
        .await
        .expect("read")
        .expect("chosen");
    assert_eq!(file.name, "gpu-box-key");
    assert!(!serde_json::to_string(&file).expect("json").contains(KEY));

    let refused = NewHostView {
        key_file: Some(file.id),
        ..at("http://93.184.216.34:11434".into())
    };
    let e = add_model_host(&core, refused, &keys, |_| {})
        .await
        .unwrap_err();
    assert_eq!(e.problem, "models/plain-http-risk");
    let told: Arc<Mutex<Vec<HostStepView>>> = Default::default();
    let sink = told.clone();
    let new = NewHostView {
        key_file: Some(file.id),
        trust: true,
        ..at(stub.url())
    };
    let added = add_model_host(&core, new, &keys, move |s| {
        sink.lock().expect("told").push(s);
    })
    .await
    .expect("added");
    assert!(added.host.has_api_key && added.host.trusted_for_private);
    assert_eq!(added.host.name, "this computer");
    assert_eq!(added.trust_asks, None);
    assert!(
        stub.requests()
            .iter()
            .any(|q| format!("{q:?}").contains(KEY)),
        "the key went to its host"
    );
    let told = told.lock().expect("told").clone();
    assert_eq!(told[0].words, "It answered, with 1 model.");
    assert_eq!(
        told.last(),
        Some(&HostStepView {
            words: "Measuring qwen3.8:27b: how it writes at length".into(),
            done: 3,
            total: 4
        })
    );
    assert_eq!(
        keys.get(file.id).unwrap_err(),
        crate::pickers::KeyFileError::Gone,
        "forgotten once saved"
    );
}

/// A file that is not one key on its own is refused by name, with nothing of what it holds.
#[test]
fn a_file_that_is_not_a_key_is_refused_without_its_text() {
    let t = TempDir::new("cmd-s423-not-a-key").expect("temp");
    let keys = KeyFiles::default();
    for (name, text) in [
        ("notes.txt", "two words on\nseveral lines"),
        ("empty", "  \n"),
        ("long", &"k".repeat(9000)),
    ] {
        let path = t.path().join(name);
        std::fs::write(&path, text).expect("written");
        let e = cc_catalogue::Catalogued::entry(&keys.read(&path).unwrap_err());
        assert_eq!(e.problem, "window/key-file-not-one-key");
        assert_eq!(
            e.message,
            format!("{name} does not hold one key on its own.")
        );
    }
    let gone = cc_catalogue::Catalogued::entry(&keys.read(&t.path().join("none")).unwrap_err());
    assert_eq!(gone.problem, "window/key-file-not-read");
}

/// The window says what is missing with no host, turns ready as hosts are added, checks each when told
/// to, and removes one.
#[tokio::test(flavor = "multi_thread")]
async fn the_window_says_what_is_ready_checks_it_and_removes_a_host() {
    let (_t, core) = core("cmd-s422");
    let r = readiness(&core).await.expect("read");
    assert!(!r.ready && r.lines.iter().all(|l| !l.ready));
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let h = add_host(&core, stub.url(), false, None)
        .await
        .expect("added");
    let r = readiness(&core).await.expect("read");
    assert_eq!(
        r.lines.iter().map(|l| l.ready).collect::<Vec<_>>(),
        [false, true, false]
    );
    stub.script_chat(ChatScript::answer("ready"));
    let c = check_models(&core).await.expect("checked");
    let line = |name: &str| c.lines.iter().find(|l| l.name == name).expect("a line");
    assert!(!line("Decisions").passed);
    assert_eq!(
        line("Reading and writing").words,
        "qwen3.8:27b on this computer answered."
    );
    assert!(!c.private.passed, "nor is a Private project ready");
    assert_eq!(remove_host(&core, h.id).await.expect("removed"), vec![]);
    assert!(!readiness(&core).await.expect("read").lines[1].ready);
}
