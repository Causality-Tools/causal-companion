//! S422 to S424 on stubs on this machine: whether the app is ready, from what it keeps and with no host
//! asked; a host added in one step and removed; and the window's check of each job's model, for Shared
//! and Private projects. Every name is made up.

use super::adopt::open_app;
use super::*;

const DECIDER: &str = "pplx-decider-v1.3:27b";

async fn decider() -> StubServer {
    system_one_host(DECIDER, serde_json::json!({})).await
}

async fn chat() -> StubServer {
    let chat = StubServer::ollama("maker/qwen3.8:27b").await.expect("stub");
    script_probe(&chat);
    chat
}

fn new<'a>(url: &'a str, key: Option<&'a str>, trust: bool) -> NewHost<'a> {
    NewHost {
        url,
        api_key: key,
        trust,
        ..NewHost::default()
    }
}

/// S422: with no host the two things needed are named with what to do, the optional one is marked so;
/// each turns ready as its host is added, and a Private project is ready only with trusted hosts.
/// Reading it asks no host anything.
#[tokio::test(flavor = "current_thread")]
async fn readiness_names_what_is_missing_and_asks_no_host() {
    let t = TempDir::new("app-s422").expect("temp");
    let app = open_app(&t);
    let r = app.readiness().await.expect("read");
    assert!(!r.ready);
    let lines: Vec<(&str, bool, bool)> = r
        .lines
        .iter()
        .map(|l| (l.name.as_str(), l.ready, l.optional))
        .collect();
    assert_eq!(
        lines,
        [
            ("A model for decisions", false, false),
            ("A model for reading and writing", false, false),
            ("Search by meaning", false, true),
        ]
    );
    assert_eq!(
        r.lines[0].words,
        "Add the model host that serves Decider v1.3."
    );
    assert_eq!(
        r.private, None,
        "nothing is ready, so Private is not a line of its own"
    );

    let s1 = decider().await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    let r = app.readiness().await.expect("read");
    assert!(!r.ready, "no chat model yet");
    assert_eq!(
        (r.lines[0].ready, r.lines[0].words.as_str()),
        (true, "pplx-decider-v1.3:27b on this computer")
    );
    assert!(
        r.lines[1]
            .words
            .starts_with("None of your model hosts has a chat model"),
        "{}",
        r.lines[1].words
    );

    let chat = chat().await;
    let id = app
        .add_host(&chat.url(), false, |_| {})
        .await
        .expect("host")
        .id;
    let asked = (s1.requests().len(), chat.requests().len());
    let r = app.readiness().await.expect("read");
    assert!(r.ready);
    // Two hosts on one machine keep their addresses, so they can be told apart.
    assert!(
        r.lines[1].words.starts_with("qwen3.8:27b on 127.0.0.1:"),
        "{}",
        r.lines[1].words
    );
    assert_eq!(
        r.private, None,
        "hosts on this computer are trusted when added"
    );
    app.set_host_trust(&id, false, false).await.expect("set");
    let r = app.readiness().await.expect("read");
    assert!(r.ready, "a Shared project is");
    let private = r.private.expect("said");
    assert!(
        private.starts_with("Private projects need a host you trust. If you trust 127.0.0.1:")
            && !private.contains(" and "),
        "{private}"
    );
    assert_eq!(
        (s1.requests().len(), chat.requests().len()),
        asked,
        "no host was asked"
    );
}

#[test]
fn a_hosts_name_is_its_machines() {
    use crate::ready::{host_name, model_name};
    for (url, name) in [
        ("http://gpu-box.tail0000.ts.net:8888", "gpu-box"),
        ("https://models.example.org", "models"),
        ("http://localhost:11434", "this computer"),
        ("http://127.0.0.1:11434", "this computer"),
        ("http://100.64.0.1:31434", "100.64.0.1:31434"),
    ] {
        assert_eq!(host_name(url), name, "{url}");
    }
    assert_eq!(model_name("maker/Model-35B"), "Model-35B");
    assert_eq!(model_name("qwen3.8:27b"), "qwen3.8:27b");
}

/// S423: one step adds a host with its trust, saved before anything is measured, and tells each measure
/// as it starts; a saved host added again keeps its trust.
#[tokio::test(flavor = "current_thread")]
async fn a_host_is_added_with_its_trust_and_each_measure_is_told() {
    let t = TempDir::new("app-s423-add").expect("temp");
    let app = open_app(&t);
    let stub = chat().await;
    let mut told = Vec::new();
    let added = app
        .add_new_host(new(&stub.url(), None, true), |step| {
            if let HostStep::Part { what, .. } = step {
                let saved = app.hosts().expect("hosts").configs().expect("read");
                told.push((what, saved.first().is_some_and(|c| c.trusted_for_private)));
            }
        })
        .await
        .expect("added");
    assert!(added.host.trusted_for_private && added.trust_asks.is_none());
    assert_eq!(
        told,
        cc_models::Measure::ALL.map(|m| (m, true)),
        "each measure, the host saved and trusted by the first"
    );

    app.set_host_trust(&added.host.id, false, false)
        .await
        .expect("set");
    script_probe_of_a_model_measured_before(&stub);
    let again = app
        .add_new_host(new(&stub.url(), None, false), |_| {})
        .await
        .expect("added again");
    assert!(
        !again.host.trusted_for_private,
        "what is kept, not what a new host starts with"
    );
}

/// S423: a removed host takes its key, measurements, decision records and pins with it, and is no longer
/// in the pool; adding it again starts afresh.
#[tokio::test(flavor = "current_thread")]
async fn a_removed_host_leaves_nothing_behind() {
    let t = TempDir::new("app-s423-remove").expect("temp");
    let app = open_app(&t);
    let s1 = decider().await;
    let id = app
        .add_host(&s1.url(), false, |_| {})
        .await
        .expect("host")
        .id;
    app.list_hosts().await.expect("listed");
    app.hosts()
        .expect("hosts")
        .pin_decision(cc_models::DecisionRole::Decider, &id, DECIDER)
        .expect("pinned");
    app.remove_host(&id).expect("removed");
    assert!(app.list_hosts().await.expect("listed").is_empty());
    assert!(app.hosts_as_known().await.expect("known").is_empty());
    let hosts = app.hosts().expect("hosts");
    assert_eq!(hosts.decision_capability(&id, DECIDER).expect("read"), None);
    assert!(hosts.decision_pins().expect("read").is_empty());
    assert!(!app.readiness().await.expect("read").lines[0].ready);
    let gone = app.remove_host(&id).expect_err("not there").entry();
    assert_eq!(gone.problem, "models/no-such-host");
}

/// S424: the window's check asks each job's model once and says it in one line each; Private projects
/// have a line of their own, and an untrusted host fails it though the Shared check passed.
#[tokio::test(flavor = "current_thread")]
async fn the_windows_check_has_a_line_for_each_job_and_one_for_private() {
    let t = TempDir::new("app-s424").expect("temp");
    let app = open_app(&t);
    let none = app.check_models_in_words().await.expect("checked");
    assert_eq!(
        none.lines
            .iter()
            .map(|l| (l.name.as_str(), l.passed))
            .collect::<Vec<_>>(),
        [("Decisions", false), ("Reading and writing", false)]
    );

    let (s1, chat) = (decider().await, chat().await);
    for url in [s1.url(), chat.url()] {
        app.add_host(&url, false, |_| {}).await.expect("host");
    }
    let before = chat.requests().len();
    chat.script_chat(ChatScript::answer("ready"));
    let c = app.check_models_in_words().await.expect("checked");
    let decisions = &c.lines[0];
    assert!(decisions.passed, "{decisions:?}");
    assert!(
        decisions.words.starts_with("pplx-decider-v1.3:27b on ")
            && decisions.words.ends_with(" answered."),
        "{decisions:?}"
    );
    let chats = |stub: &StubServer| {
        stub.requests()
            .iter()
            .skip(before)
            .filter(|q| q.path == "/api/chat")
            .count()
    };
    assert_eq!(chats(&chat), 1, "one model, asked once for both levels");
    assert_eq!(c.private.words, "The same models, on hosts you trust.");
    assert!(c.private.passed);

    let id = cc_models::host_id_for(&chat.url()).expect("id");
    app.set_host_trust(&id, false, false).await.expect("set");
    chat.script_chat(ChatScript::answer("   "));
    let c = app.check_models_in_words().await.expect("checked");
    let writing = c
        .lines
        .iter()
        .find(|l| l.name == "Reading and writing")
        .expect("a line");
    assert!(
        !writing.passed && writing.words.contains("it came back empty"),
        "{writing:?}"
    );
    assert!(!c.private.passed);
    assert!(
        c.private
            .words
            .starts_with("Reading and writing: No host trusted with Private projects holds a model that can act as the planner and answerer. maker/qwen3.8:27b on "),
        "{:?}",
        c.private
    );
}
