//! The shared wiring: the data folder and its keys, the outbound log, hosts and projects. Every test
//! opens its data with keys of its own (`Keys::generate`) and uses a stub Ollama; the words a person
//! sees are asserted.

use super::*;
use cc_egress::testing::{ChatScript, StubServer};
use cc_graph::{Graph, NewEvidence, NewNode};
use cc_store::Val;
use cc_store::testing::TempDir;

const HOLDER: &str = "the test";

/// The repository's demo folder, never worked in: a project keeps its Wiki as a folder in its Working
/// Folder (ADR 0121), so a test works in a copy ([`demo_folder`]).
fn demo_source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/demo-folder")
}

/// A copy of the demo folder that is this test's own: the same folder each time the test asks, and
/// gone when the test ends.
fn demo_folder() -> PathBuf {
    thread_local! {
        static COPY: (TempDir, PathBuf) = {
            let t = TempDir::new("demo").expect("temp");
            let to = t.path().join("samples").join("demo-folder");
            std::fs::create_dir_all(&to).expect("dir");
            for e in std::fs::read_dir(demo_source()).expect("demo") {
                let e = e.expect("entry");
                // A Wiki a person's own window kept in the samples is no part of them (git ignores it).
                if e.path().is_dir() {
                    continue;
                }
                std::fs::copy(e.path(), to.join(e.file_name())).expect("copy");
            }
            let to = to.canonicalize().expect("canonical");
            (t, to)
        };
    }
    COPY.with(|c| c.1.clone())
}

/// A copy of the demo folder in `t`, for a second project: a folder is read by one project (S160).
fn demo_in(t: &TempDir, name: &str) -> PathBuf {
    let to = t.path().join(name);
    std::fs::create_dir_all(&to).expect("dir");
    for e in std::fs::read_dir(demo_source()).expect("demo") {
        let e = e.expect("entry");
        // A Wiki a person's own window kept in the samples is no part of them (git ignores it).
        if e.path().is_dir() {
            continue;
        }
        std::fs::copy(e.path(), to.join(e.file_name())).expect("copy");
    }
    to
}

/// The demo folder's documents, every one read (its two PDFs since S143), each one part to extract.
const DEMO_DOCS: usize = 13;

fn script_probe(stub: &StubServer) {
    stub.script_chat(ChatScript::answer("ready"));
    stub.script_chat(ChatScript::answer("Light scatters.").with_thinking("Rayleigh."));
    stub.script_chat(ChatScript::answer(
        r#"{"surname": "Lovelace", "year": 1815}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"colours": ["red", "white", "green"]}"#,
    ));
    stub.script_chat(ChatScript::raw(&[
        r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"get_weather","arguments":{"city":"Paris"}}}]},"done":true}"#,
    ]));
}

/// The probe of a second host serving a model already measured (ADR 0131): its structured-output
/// checks are answered from the cache, so only the timed calls and the tool call reach it.
fn script_probe_of_a_model_measured_before(stub: &StubServer) {
    stub.script_chat(ChatScript::answer("ready"));
    stub.script_chat(ChatScript::answer("Light scatters.").with_thinking("Rayleigh."));
    stub.script_chat(ChatScript::raw(&[
        r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"get_weather","arguments":{"city":"Paris"}}}]},"done":true}"#,
    ]));
}

#[test]
fn a_first_run_makes_the_data_and_its_log_and_a_later_run_reopens_it() {
    let t = TempDir::new("app-open").expect("temp");
    let root = t.path().join("data");
    let keys = Keys::generate();

    // A root asks this before it unlocks, so the keychain is never asked for a folder with no data.
    assert_eq!(
        data_folder(&root, IfMissing::Create).expect("a first run"),
        DataFolder::Empty
    );
    assert!(matches!(
        data_folder(&root, IfMissing::Refuse),
        Err(AppError::NoData(_))
    ));
    let e = App::open(&root, &keys, IfMissing::Refuse, HOLDER)
        .err()
        .expect("no data yet");
    assert_eq!(
        e.entry().message,
        format!(
            "There is no Causal Companion data in {} yet.",
            root.display()
        )
    );

    let app = App::open(&root, &keys, IfMissing::Create, HOLDER).expect("first run");
    assert!(has_data(&root));
    assert!(root.join(OUTBOUND_LOG).exists());
    assert_eq!(
        data_folder(&root, IfMissing::Refuse).expect("there now"),
        DataFolder::HasData,
        "so the root reads the keys and never makes new ones"
    );
    drop(app);

    App::open(&root, &keys, IfMissing::Refuse, HOLDER).expect("reopened with the same keys");
    // Keys in memory are all the app has: other keys never open the files, and nothing here can ask
    // a keychain for the right ones.
    let e = App::open(&root, &Keys::generate(), IfMissing::Create, HOLDER)
        .err()
        .expect("the data is there, under another key");
    assert!(matches!(e, AppError::Store(_)), "{e:?}");
}

/// S107: before a composition root keeps keys read back with a recovery code, it asks whether they open
/// the person's file, so a code for other data changes nothing.
#[test]
fn keys_are_checked_against_the_person_s_file_before_they_are_kept() {
    let t = TempDir::new("app-opens-with").expect("temp");
    let root = t.path().join("data");
    let keys = Keys::generate();
    assert!(
        matches!(opens_with(&root, &keys), Err(AppError::NoData(_))),
        "no data yet, and none is made"
    );
    assert!(!has_data(&root));
    drop(App::open(&root, &keys, IfMissing::Create, HOLDER).expect("first run"));
    opens_with(&root, &keys).expect("its own keys open it");
    assert!(matches!(
        opens_with(&root, &Keys::generate()),
        Err(AppError::Store(cc_store::StoreError::WrongKey))
    ));
}

#[test]
fn the_log_key_is_derived_from_the_data_key_and_differs_from_it() {
    let a = log_key(&[1; 32]);
    assert_eq!(a, log_key(&[1; 32]), "the same on every run");
    assert_ne!(a, [1; 32]);
    assert_ne!(a, log_key(&[2; 32]));
}

#[test]
fn a_log_that_cannot_be_opened_stops_the_app_with_its_words() {
    let t = TempDir::new("app-log").expect("temp");
    let root = t.path().join("data");
    std::fs::create_dir_all(root.join(OUTBOUND_LOG)).expect("a folder where the log goes");
    let e = App::open(&root, &Keys::generate(), IfMissing::Create, HOLDER)
        .err()
        .expect("refused");
    let entry = e.entry();
    assert_eq!(entry.problem, "app/outbound-log");
    assert!(
        entry.message.starts_with(&format!(
            "The record of what leaves this computer, {}, could not be opened (",
            root.join(OUTBOUND_LOG).display()
        )),
        "{}",
        entry.message
    );
    assert!(entry.message.ends_with("), so nothing may leave it."));
}

#[test]
fn a_project_keeps_its_folder_and_maps_it() {
    let t = TempDir::new("app-project").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let p = app.new_project("  Demo ", &demo_folder()).expect("made");
    assert_eq!(p.name, "Demo");
    assert_eq!(p.folder, demo_folder().canonicalize().expect("path"));

    let entry = app.projects().expect("list").remove(0);
    let mut seen = Vec::new();
    let m = app
        .map(&entry, |pr| seen.push((pr.done, pr.total)))
        .expect("mapped");
    assert_eq!(m.folders, vec![p.folder.clone()]);
    assert_eq!(m.report.files_seen, 13);
    assert_eq!(seen.last(), Some(&(13, 13)));
    assert_eq!(m.report.parsed, DEMO_DOCS);
    assert!(
        m.report.unreadable.is_empty(),
        "every file is read, PDFs too"
    );

    let again = app.map(&entry, |_| {}).expect("mapped again");
    assert_eq!(
        again.report.unchanged, DEMO_DOCS,
        "unchanged files are skipped"
    );
}

/// A parser that reads in process and counts the files it was handed, saying it reads outside the sandbox.
struct Counting(std::sync::atomic::AtomicUsize);

impl cc_ingest::Parser for Counting {
    fn parse(
        &self,
        kind: &str,
        path: &Path,
        bytes: Vec<u8>,
        caps: &Caps,
    ) -> std::result::Result<cc_ingest::ParseOut, cc_ingest::FileProblem> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        cc_ingest::InProcess.parse(kind, path, bytes, caps)
    }

    fn unconfined(&self) -> Option<String> {
        Some("Files were read by a test's parser.".into())
    }
}

#[test]
fn a_map_reads_each_file_through_the_apps_parser_and_its_twins_share_it() {
    let t = TempDir::new("app-parser").expect("temp");
    let counting = std::sync::Arc::new(Counting(Default::default()));
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
    .with_parser(counting.clone());
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let m = app
        .twin()
        .expect("twin")
        .map(&entry, |_| {})
        .expect("mapped");
    assert_eq!(m.report.parsed, DEMO_DOCS);
    assert_eq!(
        counting.0.load(std::sync::atomic::Ordering::SeqCst),
        DEMO_DOCS,
        "every file read by the app's parser, through its twin"
    );
    assert_eq!(
        m.report.unconfined.as_deref(),
        Some("Files were read by a test's parser.")
    );
    // Unchanged files are not handed to it again, and nothing is said of a map that read none.
    let again = app.map(&entry, |_| {}).expect("again");
    assert_eq!(
        counting.0.load(std::sync::atomic::Ordering::SeqCst),
        DEMO_DOCS
    );
    assert_eq!(again.report.unconfined, None);
}

/// S044, S015: a twin with connections of its own, as the window's asker and a model's pull take, still
/// shares what a twin shares: the approvals, the in-app models, the sandbox, and the gateway's settings.
#[test]
fn a_twin_with_its_own_connections_shares_the_approvals_the_models_and_the_settings() {
    let t = TempDir::new("app-twin-own").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let twin = app.twin_with_own_connections().expect("twin");
    assert!(std::sync::Arc::ptr_eq(&app.approvals(), &twin.approvals()));
    assert!(std::sync::Arc::ptr_eq(
        &app.in_app_models(),
        &twin.in_app_models()
    ));
    assert!(std::sync::Arc::ptr_eq(&app.sandbox(), &twin.sandbox()));
    // One set of settings: a host allowed, or the mode set, on either is so on both.
    let host = cc_egress::HostPort::new("127.0.0.1", 9);
    twin.gateway().allow_model_host(host.clone());
    app.gateway().set_mode(cc_egress::Mode::Offline);
    assert_eq!(app.gateway().config().model_hosts, [host]);
    assert_eq!(twin.gateway().config(), app.gateway().config());
}

#[test]
fn a_new_project_refuses_a_bad_name_or_folder_in_plain_words() {
    let t = TempDir::new("app-bad").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let words = |e: AppError| {
        let e = e.entry();
        format!("{}|{}", e.message, e.next_step)
    };
    assert_eq!(
        words(app.new_project(" ", &demo_folder()).unwrap_err()),
        "A project needs a name.|Give it a name, then try again."
    );
    let gone = t.path().join("gone");
    assert_eq!(
        words(app.new_project("X", &gone).unwrap_err()),
        format!(
            "The folder {} could not be found.|Check the path, then try again.",
            gone.display()
        )
    );
    let file = demo_folder().join("10-project-log.md");
    assert_eq!(
        words(app.new_project("X", &file).unwrap_err()),
        format!(
            "{} is a file, not a folder.|Choose the folder that holds it instead.",
            file.display()
        )
    );
    app.new_project("Demo", &demo_folder()).expect("made");
    assert_eq!(
        words(app.new_project("demo", &demo_folder()).unwrap_err()),
        "There is already a project called demo.|Choose another name, or open that project."
    );
    assert!(
        app.projects().expect("list").len() == 1,
        "nothing half-made"
    );
}

#[test]
fn a_project_with_no_folder_says_so_when_mapped() {
    let t = TempDir::new("app-nofolder").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let entry = app.person().create_project("Bare").expect("made");
    let e = app.map(&entry, |_| {}).unwrap_err().entry();
    assert_eq!(e.problem, "app/no-folder");
    assert_eq!(e.message, "The project Bare has no folder to map.");
}

#[tokio::test(flavor = "current_thread")]
async fn adding_a_host_measures_its_chat_models_and_names_the_rest() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-host").expect("temp");
    let keys = Keys::generate();
    let app = App::open(t.path().join("data"), &keys, IfMissing::Create, HOLDER).expect("open");

    let mut steps = Vec::new();
    let r = app
        .add_host(&stub.url(), false, |s| steps.push(format!("{s:?}")))
        .await
        .expect("added");
    assert_eq!(r.transport, Transport::ThisMachine);
    assert_eq!(r.version.as_deref(), Some("0.40.13"));
    assert_eq!(
        steps,
        [
            "Found { version: \"0.40.13\", models: 1 }",
            "Measuring { model: \"qwen3.8:27b\" }",
            "Part { model: \"qwen3.8:27b\", what: Speed }",
            "Part { model: \"qwen3.8:27b\", what: Forms }",
            "Part { model: \"qwen3.8:27b\", what: AtOnce }",
            "Part { model: \"qwen3.8:27b\", what: Writing }"
        ]
    );
    let m = &r.models[0];
    assert_eq!(m.kind, ModelKind::Chat);
    let a = m.abilities.as_ref().expect("measured");
    assert!(a.think && a.format_schemas && a.tool_calls);
    // Every role but the drafter: the stub's probe could not measure its writing (S189).
    assert_eq!(
        m.fits,
        Role::ALL
            .into_iter()
            .filter(|r| *r != Role::Drafter)
            .collect::<Vec<_>>()
    );
    assert!(a.writing.as_ref().is_some_and(|w| !w.passed));
    assert!(r.has_chat_model());

    let listed = app.list_hosts().await.expect("listed");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].models[0].abilities, m.abilities);

    let log = JsonlFileSink::read_all(app.data_dir().root().join(OUTBOUND_LOG)).expect("log");
    assert!(!log.is_empty(), "every call is in the outbound log");
    cc_egress::verify_chain_keyed(&log, &log_key(keys.data_key.as_bytes()))
        .expect("an unbroken chain, each link under the log's key");
    assert!(
        r.trusted_for_private,
        "a host on this computer is trusted when added"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_host_whose_listing_failed_is_listed_again_once_it_answers_and_at_most_once_a_minute() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-relist").expect("temp");
    let keys = Keys::generate();
    let app = App::open(t.path().join("data"), &keys, IfMissing::Create, HOLDER).expect("open");
    let id = app
        .add_host(&stub.url(), false, |_| {})
        .await
        .expect("added")
        .id;
    assert!(app.list_hosts().await.expect("listed")[0].problem.is_none());
    assert!(
        !app.relist_due(&id, true),
        "a host listed whole is not listed again"
    );

    stub.stop().await;
    let listed = app.list_hosts().await.expect("listed");
    let why = listed[0]
        .problem
        .as_deref()
        .expect("why it is not answering");
    assert!(why.contains("is not answering"), "{why}");
    assert!(
        !app.relist_due(&id, false),
        "not while it still does not answer"
    );
    assert!(
        app.relist_due(&id, true),
        "at once, on the first poll that finds it answering"
    );
    assert!(!app.relist_due(&id, true), "not again within the minute");
    assert!(
        !app.twin().expect("twin").relist_due(&id, true),
        "a twin keeps the same record"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_host_that_hangs_is_said_not_answering_within_the_limit_then_held_unasked() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-held").expect("temp");
    let keys = Keys::generate();
    let app = App::open(t.path().join("data"), &keys, IfMissing::Create, HOLDER).expect("open");
    let id = app
        .add_host(&stub.url(), false, |_| {})
        .await
        .expect("added")
        .id;
    // Its address now takes the connection and never answers, as a hung server does.
    let _silent = stub.go_silent().await.expect("silent");

    let asked = std::time::Instant::now();
    let states = app.host_states().await.expect("states");
    let took = asked.elapsed();
    assert!(
        took < STATE_LIMIT + std::time::Duration::from_secs(2),
        "{took:?}"
    );
    let (_, _, state) = states.iter().find(|(h, _, _)| *h == id).expect("the host");
    assert!(!state.answering);
    assert_eq!(state.words(), "not answering (no answer within 3 seconds)");

    let again = std::time::Instant::now();
    let states = app.host_states().await.expect("states");
    assert!(
        again.elapsed() < std::time::Duration::from_millis(500),
        "held, not asked again"
    );
    assert_eq!(states[0].2, *state);
}

#[tokio::test(flavor = "current_thread")]
async fn a_change_to_one_host_answers_from_the_last_read_without_asking_the_hosts() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-known").expect("temp");
    let keys = Keys::generate();
    let app = App::open(t.path().join("data"), &keys, IfMissing::Create, HOLDER).expect("open");
    let id = app
        .add_host(&stub.url(), false, |_| {})
        .await
        .expect("added")
        .id;
    // Before any listing: the saved host at once, being read.
    let saved = app.saved_hosts().await.expect("saved");
    assert!(saved[0].reading && saved[0].version.is_none() && saved[0].models.is_empty());

    let listed = app.list_hosts().await.expect("listed");
    assert!(!listed[0].reading);
    let asked = stub.requests().len();
    app.set_host_trust(&id, false, false)
        .await
        .expect("untrusted");
    let known = app.hosts_as_known().await.expect("known");
    assert_eq!(stub.requests().len(), asked, "no host asked");
    assert!(!known[0].trusted_for_private, "the change is in");
    assert_eq!(known[0].version, listed[0].version, "the rest as last read");
    assert_eq!(known[0].models.len(), listed[0].models.len());
    let saved = app.saved_hosts().await.expect("saved");
    assert!(!saved[0].reading, "read once, it is shown as last read");
    assert_eq!(stub.requests().len(), asked);
}

#[test]
fn a_failed_listing_is_read_again_at_once_then_once_a_minute() {
    let now = std::time::Instant::now();
    assert!(relist_now(true, None, now));
    assert!(!relist_now(false, None, now));
    assert!(!relist_now(
        true,
        Some(now),
        now + RELIST_EVERY - std::time::Duration::from_secs(1)
    ));
    assert!(relist_now(true, Some(now), now + RELIST_EVERY));
    assert!(!relist_now(false, Some(now), now + RELIST_EVERY));
}

#[tokio::test(flavor = "current_thread")]
async fn a_host_of_system_one_models_is_added_and_says_what_they_are() {
    let stub = StubServer::ollama("d1:2b").await.expect("stub");
    stub.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision", "vision"]}),
    );
    let t = TempDir::new("app-s1").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let r = app
        .add_host(&stub.url(), false, |_| {})
        .await
        .expect("added");
    assert_eq!(r.models[0].kind, ModelKind::SystemOne);
    assert!(r.models[0].abilities.is_none(), "not measured");
    assert!(!r.has_chat_model() && r.has_system_one());
    assert!(
        !stub.requests().iter().any(|q| q.path == "/api/chat"),
        "a decision model is never sent a chat"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn plain_http_outside_a_private_network_is_refused_without_a_call() {
    let t = TempDir::new("app-plain").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let e = app
        .add_host("http://93.184.216.34:11434", false, |_| {})
        .await
        .unwrap_err()
        .entry();
    assert_eq!(e.problem, "models/plain-http-risk");
    assert!(
        app.hosts()
            .expect("hosts")
            .configs()
            .expect("list")
            .is_empty()
    );
}

#[test]
fn the_kind_of_model_follows_what_its_host_declares() {
    let caps = |c: &[&str]| c.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        ModelKind::from_capabilities(&caps(&["completion", "tools"])),
        ModelKind::Chat
    );
    assert_eq!(
        ModelKind::from_capabilities(&caps(&["decision"])),
        ModelKind::SystemOne
    );
    assert_eq!(
        ModelKind::from_capabilities(&caps(&["embedding"])),
        ModelKind::Embedding
    );
    assert_eq!(
        ModelKind::from_capabilities(&caps(&["vision"])),
        ModelKind::Other(caps(&["vision"]))
    );
}

#[test]
fn a_span_a_tool_showed_resolves_to_its_document_text_with_one_number() {
    let t = TempDir::new("app-span").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    let doc = cc_ingest::doc_id("01-exhibition-plan.md");
    let mut book = cc_core::HandleBook::new();
    let span = book.mint(cc_core::HandleKind::Evidence, &format!("span:{doc}:2:39"));
    let gone = book.mint(
        cc_core::HandleKind::Evidence,
        &format!("span:{doc}:2:999999"),
    );
    let claim = |text: &str, cites: Vec<cc_core::Handle>| cc_core::Claim {
        text: text.into(),
        cites,
    };
    let delivery = cc_core::Delivery::Answer {
        claims: vec![
            claim(
                "The plan names the exhibition.",
                vec![span.clone(), span.clone()],
            ),
            claim("So does its title.", vec![span.clone(), gone]),
        ],
        caveats: vec![],
    };
    let cited = work::resolve(&store, &[], &book, &delivery).expect("resolved");
    let c = &cited[0].citations;
    assert_eq!(c.len(), 1, "one span, listed once under its claim");
    assert_eq!(c[0].number, 1);
    assert_eq!(c[0].document, "01-exhibition-plan.md");
    assert_eq!((c[0].start, c[0].end), (2, 39));
    assert_eq!(c[0].snippet, "Lanterns of the Estuary: exhibition p");
    assert_eq!(
        cited[1].citations.len(),
        1,
        "a span past the text's end is left out"
    );
    assert_eq!(
        cited[1].citations[0].number, 1,
        "the same span keeps its number"
    );

    let report = AnswerReport {
        coverage: Vec::new(),
        settings: None,
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        harness: None,
        run: "ask-1".into(),
        question: "What is planned?".into(),
        claims: cited,
        caveats: vec!["Nothing read says when.".into()],
        verified: true,
        supported: 2,
        unsupported: 0,
        verdict: String::new(),
        warnings: vec![],
        reading: String::new(),
        routing: None,
        support: None,
    };
    let (draft, unanchored) = answer_draft(&report, "harness 0.1.0");
    assert_eq!(unanchored, 0);
    assert_eq!(
        draft.harness.as_deref(),
        Some("harness 0.1.0"),
        "kept before S030"
    );
    // The citation map records the hash of the harness the answer's run ran on (S030).
    let hashed = AnswerReport {
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        harness: Some(cc_core::PINNED_HASH.into()),
        ..report.clone()
    };
    assert_eq!(
        answer_draft(&hashed, "harness 0.1.0").0.harness.as_deref(),
        Some(cc_core::PINNED_HASH)
    );
    let bytes = cc_office::write_docx(&draft, None).expect("written");
    let anchors = cc_office::read_anchors(&bytes).expect("read back");
    assert_eq!(anchors.len(), 2);
    assert!(
        anchors
            .iter()
            .all(|a| matches!(a, cc_office::AnchorState::Standing { .. }))
    );
}

// ---- Stopping a long job between steps ----

#[test]
fn a_mapping_stopped_after_one_file_stops_before_the_second_and_the_next_picks_up() {
    let t = TempDir::new("app-stop-map").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let done = std::cell::Cell::new(0);
    let m = app
        .map_until(&entry, |p| done.set(p.done), &|| done.get() >= 1)
        .expect("stopped, not failed");
    assert!(m.report.stopped);
    assert_eq!((done.get(), m.report.parsed), (1, 1));

    let again = app.map(&entry, |_| {}).expect("mapped");
    assert!(!again.report.stopped);
    assert_eq!(
        (again.report.unchanged, again.report.parsed),
        (1, DEMO_DOCS - 1),
        "it picks up"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn an_extraction_stopped_after_one_document_makes_no_more_model_calls() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-stop-extract").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    let chats = || {
        stub.requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .count()
    };
    let before = chats();
    let parts = std::cell::Cell::new(0);
    let calls = std::cell::RefCell::new(Vec::new());
    let x = app
        .extract_until(
            &entry,
            &routes,
            |s| match s {
                ExtractStep::Part { .. } => parts.set(parts.get() + 1),
                ExtractStep::Call { host, cached, .. } => {
                    calls.borrow_mut().push((host.to_string(), cached));
                }
                _ => {}
            },
            &|| parts.get() >= 1,
        )
        .await
        .expect("stopped, not failed");
    // S326: the one model call the map made is told, with the host it went to.
    let planner = routes.get(Role::Extractor).expect("extractor");
    assert_eq!(*calls.borrow(), [(planner.address.clone(), false)]);
    let Extraction::Ran(ran) = x else {
        panic!("a chat model routes to the extractor");
    };
    assert!(ran.stopped);
    assert_eq!(ran.report.parts_done, 1);
    assert!(ran.report.failures.is_empty(), "a stop is not a failure");
    assert_eq!(chats() - before, 1, "no model call after the stop");

    let again = app.extract(&entry, &routes, |_| {}).await.expect("again");
    let Extraction::Ran(ran) = again else {
        panic!("ran");
    };
    assert!(!ran.stopped);
    assert_eq!(
        (ran.report.parts_skipped, ran.report.parts_done),
        (1, DEMO_DOCS - 1),
        "it picks up"
    );
}

/// S046: a project is read in one combined pass until it is switched to two; then its host is asked
/// twice a part, each call held to its pass's schema, and the estimate counts both. Switched back, it
/// is read in one pass again.
#[tokio::test(flavor = "current_thread")]
async fn a_project_switched_to_two_passes_asks_its_host_twice_a_part_each_held_to_a_schema() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-two-passes").expect("temp");
    let folder = t.path().join("memo");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("memo.md"),
        "# Memo\n\nAda Byron decided to delay the launch.\n\nThe parts arrived late, which caused the delay.",
    )
    .expect("memo");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Memo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert_eq!(app.passes(&entry).expect("passes"), Passes::One);

    // What the stub is asked to extract, by the lists each call's schema holds. The call for the
    // chapter's digest (S052), which holds neither list, is not one.
    let asked = |from: usize| -> Vec<(bool, bool)> {
        stub.requests()[from..]
            .iter()
            .filter(|q| q.path == "/api/chat")
            .map(|q| q.json())
            .filter(|q| !q.to_string().contains("You summarise"))
            .map(|q| {
                let lists = &q["format"]["properties"];
                (
                    lists["entities"].is_object(),
                    lists["relations"].is_object(),
                )
            })
            .filter(|(things, links)| *things || *links)
            .collect()
    };
    let calls_estimated = std::cell::Cell::new(0);
    let extract = async || {
        let x = app
            .extract(&entry, &routes, |s| {
                if let ExtractStep::Estimated { estimate, .. } = s {
                    calls_estimated.set(estimate.calls);
                }
            })
            .await
            .expect("extracted");
        let Extraction::Ran(ran) = x else {
            panic!("a chat model routes to the extractor");
        };
        *ran
    };
    let things = r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"},{"type":"EVENT","name":"the delay","quote":"decided to delay the launch"}]}"#;
    let links = r#"{"relations":[{"from":"Ada Byron","type":"DECIDED","to":"the delay","reason":"she made the call","quote":"Ada Byron decided to delay"}]}"#;
    let both = format!("{},{}", &things[..things.len() - 1], &links[1..]);

    // By default: one call, held to the combined schema.
    let before = stub.requests().len();
    stub.script_chat(ChatScript::answer(&both));
    let one = extract().await;
    assert_eq!(calls_estimated.get(), 1);
    assert_eq!(asked(before), [(true, true)]);
    assert_eq!((one.report.parts_done, one.report.edges_added), (1, 1));

    // Switched to two: the things, then the links, each held to its own schema.
    app.set_passes(&entry, Passes::Two).expect("switched");
    assert_eq!(app.passes(&entry).expect("passes"), Passes::Two);
    let before = stub.requests().len();
    stub.script_chat(ChatScript::answer(things));
    stub.script_chat(ChatScript::answer(links));
    let two = extract().await;
    assert_eq!(calls_estimated.get(), 2, "the estimate counts both passes");
    assert_eq!(asked(before), [(true, false), (false, true)]);
    assert_eq!(
        (two.report.parts_done, two.report.parts_skipped),
        (1, 0),
        "read again"
    );
    assert!(two.report.failures.is_empty());
    let store = app.open_project(&entry.id).expect("store");
    let decided = Graph::new(&store)
        .expect("graph")
        .edge(
            &cc_graph::NodeId::of("PERSON", "Ada Byron"),
            "DECIDED",
            &cc_graph::NodeId::of("EVENT", "the delay"),
        )
        .expect("edge");
    assert!(decided.is_some(), "the second pass's link is in the graph");

    // Switched back: read again in one pass, its call answered from the saved replies.
    app.set_passes(&entry, Passes::One).expect("back");
    let before = stub.requests().len();
    let back = extract().await;
    assert_eq!(calls_estimated.get(), 1);
    assert_eq!((back.report.parts_done, back.report.parts_skipped), (1, 0));
    assert_eq!(asked(before), [], "the same call is never made twice");

    // Read in two passes this once, as an eval's arm reads it: the setting stays one pass, the
    // document counts as read otherwise, and reading it as set again leaves none that is.
    assert_eq!(app.unread_as(&entry, Passes::One).expect("unread").calls, 0);
    assert_eq!(app.unread_as(&entry, Passes::Two).expect("unread").calls, 2);
    let once = app
        .extract_as(&entry, &routes, Passes::Two, |s| {
            if let ExtractStep::Estimated { estimate, .. } = s {
                calls_estimated.set(estimate.calls);
            }
        })
        .await
        .expect("read in two");
    let Extraction::Ran(once) = once else {
        panic!("a chat model routes to the extractor");
    };
    assert_eq!((calls_estimated.get(), once.report.parts_done), (2, 1));
    assert_eq!(app.passes(&entry).expect("passes"), Passes::One);
    assert_eq!(app.read_otherwise(&entry).expect("count"), 1);
    assert_eq!(app.unread_as(&entry, Passes::One).expect("unread").calls, 1);
    extract().await;
    assert_eq!(app.read_otherwise(&entry).expect("count"), 0);
    assert_eq!(asked(before), [], "each call was made before");
}

/// Extracts the demo with the extractor's host measured for `slots` calls at once, each answer
/// taking 60 ms: the most calls the host saw at once, and what the extraction reported.
async fn extract_with_slots(slots: u32) -> (usize, ExtractionRan) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-slots").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.person()
        .db()
        .exec(
            "UPDATE model_measure SET abilities = json_set(abilities, '$.parallel_slots', ?1)",
            &[Val::Int(i64::from(slots))],
        )
        .expect("slots");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#).delayed(60));
    }
    let x = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("extracted");
    let Extraction::Ran(ran) = x else {
        panic!("a chat model routes to the extractor");
    };
    (stub.max_in_flight(), *ran)
}

#[tokio::test(flavor = "current_thread")]
async fn documents_are_extracted_side_by_side_up_to_the_hosts_slots() {
    let (one_at_a_time, single) = extract_with_slots(1).await;
    assert_eq!(
        one_at_a_time, 1,
        "a host not measured for more takes one call at a time"
    );
    let (at_once, parallel) = extract_with_slots(4).await;
    assert_eq!(at_once, 4, "four calls at once on a host measured for four");
    assert_eq!(parallel.report.parts_done, DEMO_DOCS);
    assert_eq!(parallel.report.parts_done, single.report.parts_done);
    assert!(parallel.report.failures.is_empty());
    assert!(!parallel.stopped);
}

/// S330: a map's call is given up only when it is still going at its limit, and then it is said as a
/// call still writing, never as a host that sent nothing; Stop still ends it at once.
#[tokio::test]
async fn a_maps_call_still_going_at_its_limit_is_given_up_as_still_writing_and_stop_ends_one_at_once()
 {
    use crate::work::{MAP_CALL_LIMIT, Watched, watched};
    use std::time::Duration;
    let slow = async {
        tokio::time::sleep(Duration::from_secs(5)).await;
        7
    };
    let began = std::time::Instant::now();
    assert_eq!(
        watched(slow, || false, Duration::from_millis(300)).await,
        Watched::StillWriting
    );
    assert!(began.elapsed() < Duration::from_secs(2));
    let quick = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        7
    };
    assert_eq!(
        watched(quick, || false, Duration::from_secs(5)).await,
        Watched::Done(7),
        "a call that ends inside its limit is kept, however long it wrote"
    );
    let stopped = async {
        tokio::time::sleep(Duration::from_secs(5)).await;
        7
    };
    let began = std::time::Instant::now();
    assert_eq!(
        watched(stopped, || true, Duration::from_secs(60)).await,
        Watched::Stopped
    );
    assert!(began.elapsed() < Duration::from_secs(1));
    // A reply at its cap of 8,192 tokens finishes inside the limit on a host writing five a second.
    assert!(MAP_CALL_LIMIT.as_secs() as f64 >= 8_192.0 / 5.0);
    let said = cc_models::ModelsError::StillWriting {
        host: "studio.local".into(),
        mins: MAP_CALL_LIMIT.as_secs() / 60,
    }
    .entry();
    assert_eq!(said.problem, "models/still-writing");
    assert!(
        said.message
            .contains("still writing its answer after 30 minutes")
    );
    assert!(!said.message.contains("sent nothing"));
}

/// S329: one long document's parts are read side by side, and the host's slots count the calls, not
/// the documents: a host measured for two never has three of the document's parts at once.
#[tokio::test(flavor = "current_thread")]
async fn one_long_documents_parts_are_read_side_by_side_within_the_hosts_slots() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-part-slots").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.person()
        .db()
        .exec(
            "UPDATE model_measure SET abilities = json_set(abilities, '$.parallel_slots', 2)",
            &[],
        )
        .expect("slots");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    let text: String = (1..=500)
        .map(|week| {
            format!("In week {week} Ada Byron decided to delay the launch as the parts came late. ")
        })
        .collect();
    std::fs::write(folder.join("long.md"), text).expect("file");
    app.new_project("Long", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    for _ in 0..8 {
        stub.script_chat(
            ChatScript::answer(
                r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"}],"relations":[]}"#,
            )
            .delayed(60),
        );
    }
    let before = chats(&stub);
    let x = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("extracted");
    let Extraction::Ran(ran) = x else {
        panic!("a chat model routes to the extractor");
    };
    assert!(ran.report.failures.is_empty(), "{:?}", ran.report.failures);
    assert!(ran.report.parts_done >= 3, "{:?}", ran.report);
    assert!(chats(&stub) - before >= ran.report.parts_done);
    assert_eq!(
        stub.max_in_flight(),
        2,
        "two of the one document's parts at once, never three"
    );
}

/// S329: Stop reaches a call that is waiting for a slot. With one slot and a long document's parts all
/// asked at once, a map stopped after the first part's reply sends no other part: the host would go on
/// writing replies nobody is left to read.
#[tokio::test(flavor = "current_thread")]
async fn a_map_stopped_while_parts_wait_for_a_slot_sends_none_of_them() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-part-stop").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    let text: String = (1..=500)
        .map(|week| {
            format!("In week {week} Ada Byron decided to delay the launch as the parts came late. ")
        })
        .collect();
    std::fs::write(folder.join("long.md"), text).expect("file");
    app.new_project("Long", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    for _ in 0..8 {
        stub.script_chat(
            ChatScript::answer(
                r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"}],"relations":[]}"#,
            )
            .delayed(60),
        );
    }
    // The readings of the document's parts the host was sent.
    let readings = || {
        stub.requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .map(|q| String::from_utf8_lossy(&q.body).into_owned())
            .filter(|b| b.contains("In week") && !b.contains("You summarise one document"))
            .count()
    };
    let parts = std::cell::Cell::new(0);
    let x = app
        .extract_until(
            &entry,
            &routes,
            |s| {
                if let ExtractStep::Part { .. } = s {
                    parts.set(parts.get() + 1);
                }
            },
            &|| parts.get() >= 1,
        )
        .await
        .expect("stopped, not failed");
    let Extraction::Ran(ran) = x else {
        panic!("a chat model routes to the extractor");
    };
    assert!(ran.stopped);
    assert_eq!(ran.report.parts_done, 1);
    assert_eq!(
        readings(),
        1,
        "the parts that waited for the one slot were never sent"
    );
}

/// S013: ten part reads on a pool of two hosts, each measured for two calls at once, run on both, and never
/// more than two at once on either.
#[tokio::test(flavor = "current_thread")]
async fn part_reads_spread_across_two_hosts_within_each_hosts_slots() {
    use cc_host::Performer;
    let t = TempDir::new("app-readers").expect("temp");
    let (a, b, app, entry, _) = two_hosts(&t).await;
    app.person()
        .db()
        .exec(
            "UPDATE model_measure SET abilities = json_set(abilities, '$.parallel_slots', 2)",
            &[],
        )
        .expect("slots");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert_eq!(routes.spread(Role::PartReader).len(), 2);
    let before = (chats(&a), chats(&b));
    for stub in [&a, &b] {
        for _ in 0..10 {
            stub.script_chat(ChatScript::answer(r#"{"notes": []}"#).delayed(40));
        }
    }
    let performer = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        drawn: std::sync::Mutex::new(Vec::new()),
        store: std::sync::Mutex::new(app.open_project(&entry.id).expect("open")),
        routes: routes.clone(),
        project: entry.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: std::sync::Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: Default::default(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: crate::work::HostSlots::of(&routes, Role::PartReader),
        lost: Default::default(),
        work: Default::default(),
        dialog: Default::default(),
    };
    assert_eq!(performer.readers.total(), 4);
    let p = &performer;
    let reads = (0..10u32).map(|i| async move {
        let mut sink = |_: cc_host::Streamed<'_>| {};
        p.model(
            cc_host::ModelCall {
                purpose: cc_core::ModelPurpose::Write,
                id: cc_core::EffectId(i),
                role: cc_core::Role::PartReader,
                system: "Read the part.".into(),
                prompt: format!("Part {} of 10", i + 1),
                schema: None,
            },
            &mut sink,
        )
        .await
    });
    let replies = futures_util::future::join_all(reads).await;
    assert!(replies.iter().all(|r| r.is_ok()), "{replies:?}");
    let (on_a, on_b) = (chats(&a) - before.0, chats(&b) - before.1);
    assert_eq!(on_a + on_b, 10);
    assert!(on_a > 0 && on_b > 0, "both hosts read: {on_a} and {on_b}");
    assert!(a.max_in_flight() <= 2 && b.max_in_flight() <= 2);
    assert_eq!(
        (a.max_in_flight(), b.max_in_flight()),
        (2, 2),
        "each host's two slots used"
    );
}

/// S013: a chat's later turns go to the host its last question was asked on, while that host answers, even
/// when the pool would now pick the other.
#[tokio::test(flavor = "current_thread")]
async fn a_chats_later_turns_stay_on_its_host_while_it_answers() {
    let t = TempDir::new("app-chat-host").expect("temp");
    let (a, b, app, entry, routes) = two_hosts(&t).await;
    let id = |s: &StubServer| cc_models::host_id_for(&s.url()).expect("id");
    let planner = |r: &Routes| r.get(Role::Planner).expect("planner").host.clone();
    let first = planner(&routes);
    let other = if first == id(&a) { id(&b) } else { id(&a) };
    assert_eq!(
        planner(&app.chat_routes(&entry).await.expect("routes")),
        first
    );
    // Asked on the other host: the ask records it, whatever its run makes of the stub's silence.
    let on_other = app
        .routes_keeping(app.ask_level(&entry), Some(&other))
        .await
        .expect("routes");
    assert_eq!(planner(&on_other), other);
    let _ = app
        .ask(
            &entry,
            "Who decided?",
            &on_other,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await;
    assert_eq!(
        planner(&app.chat_routes(&entry).await.expect("routes")),
        other,
        "the next turn goes where the last was asked"
    );
    assert_eq!(
        planner(&app.routes(app.ask_level(&entry)).await.expect("routes")),
        first
    );
    // That host stops answering: the next turn goes where the pool picks.
    if other == id(&a) {
        drop(a);
    } else {
        drop(b);
    }
    assert_eq!(
        planner(&app.chat_routes(&entry).await.expect("routes")),
        first
    );
}

/// S014: a host that stops answering mid-task hands its role to another fitting host, and the step says so;
/// later calls go straight there; with none left, the step fails naming the host.
#[tokio::test(flavor = "current_thread")]
async fn a_role_moves_to_another_host_when_its_host_stops_answering() {
    a_role_moves_when_its_host(Stops::Gone).await;
}

/// The same when its host takes each chat and closes it before replying, as a proxy whose model
/// server is down does.
#[tokio::test(flavor = "current_thread")]
async fn a_role_moves_to_another_host_when_its_host_hangs_up_on_every_chat() {
    a_role_moves_when_its_host(Stops::HangsUp).await;
}

/// How a host in a test stops answering.
enum Stops {
    /// Nothing listens at its address any more.
    Gone,
    /// It takes each chat and closes the connection unanswered.
    HangsUp,
}

async fn a_role_moves_when_its_host(stops: Stops) {
    use cc_host::Performer;
    let t = TempDir::new("app-moves").expect("temp");
    let (a, b, app, entry, routes) = two_hosts(&t).await;
    let planner = routes.get(Role::Planner).expect("planner").clone();
    let next = routes.spread(Role::Planner)[1].clone();
    let (lost, kept) = if planner.host == cc_models::host_id_for(&a.url()).expect("id") {
        (a, b)
    } else {
        (b, a)
    };
    let performer = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        drawn: std::sync::Mutex::new(Vec::new()),
        store: std::sync::Mutex::new(app.open_project(&entry.id).expect("open")),
        routes: routes.clone(),
        project: entry.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: std::sync::Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: Default::default(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: crate::work::HostSlots::of(&routes, Role::PartReader),
        lost: Default::default(),
        work: Default::default(),
        dialog: Default::default(),
    };
    kept.script_chat(ChatScript::answer("first"));
    kept.script_chat(ChatScript::answer("second"));
    let _hanging = match stops {
        Stops::Gone => {
            lost.stop().await;
            None
        }
        Stops::HangsUp => {
            lost.hang_up("/api/chat");
            Some(lost)
        }
    };
    let call = |i: u32, prompt: &str| cc_host::ModelCall {
        purpose: cc_core::ModelPurpose::Write,
        id: cc_core::EffectId(i),
        role: cc_core::Role::Planner,
        system: "Plan the turn.".into(),
        prompt: prompt.into(),
        schema: None,
    };
    let mut sink = |_: cc_host::Streamed<'_>| {};
    let moved = performer
        .model(call(1, "one"), &mut sink)
        .await
        .expect("moved");
    assert_eq!(moved.text, "first");
    let words = format!(
        "The model host {} is not answering, so this step ran on {} at {}.",
        planner.address, next.model, next.address
    );
    assert_eq!(moved.moved.as_deref(), Some(words.as_str()));
    let again = performer
        .model(call(2, "two"), &mut sink)
        .await
        .expect("straight there");
    assert_eq!(
        (again.text.as_str(), again.moved.as_deref()),
        ("second", Some(words.as_str()))
    );
    kept.stop().await;
    let none = performer
        .model(call(3, "three"), &mut sink)
        .await
        .unwrap_err();
    assert_eq!(none.problem, "models/host-unreachable");
    assert!(none.message.contains(&next.address), "{}", none.message);
}

/// S131: a saved host whose name no lookup finds any more, as a tailnet name is while Tailscale is not
/// running on this computer. Its address is given a name under `.invalid`, which never resolves; its id
/// and measurements stay. Returns the name.
fn lose_the_name_of(app: &App, stub: &StubServer) -> String {
    let id = cc_models::host_id_for(&stub.url()).expect("id");
    let port = cc_egress::HostPort::from_url(&stub.url())
        .expect("port")
        .port;
    let name = format!("gone-{port}.invalid");
    app.person()
        .db()
        .exec(
            "UPDATE model_host SET base_url = ?1 WHERE id = ?2",
            &[Val::from(format!("http://{name}:{port}")), Val::from(&id)],
        )
        .expect("renamed");
    name
}

/// S131: a host whose name is no longer found hands its role on as one not answering does, and the step
/// says the name was not found, not that the host is not answering.
#[tokio::test(flavor = "current_thread")]
async fn a_role_moves_on_when_its_hosts_name_is_not_found_and_the_step_says_so() {
    use cc_host::Performer;
    let t = TempDir::new("app-moves-name").expect("temp");
    let (a, b, app, entry, routes) = two_hosts(&t).await;
    let planner = routes.get(Role::Planner).expect("planner").host.clone();
    let (gone, kept) = if planner == cc_models::host_id_for(&a.url()).expect("id") {
        (&a, &b)
    } else {
        (&b, &a)
    };
    let name = lose_the_name_of(&app, gone);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert_eq!(
        routes.get(Role::Planner).expect("planner").host,
        planner,
        "the role is still routed to the host by its id"
    );
    let next = routes.spread(Role::Planner)[1].clone();
    let performer = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        drawn: std::sync::Mutex::new(Vec::new()),
        store: std::sync::Mutex::new(app.open_project(&entry.id).expect("open")),
        routes: routes.clone(),
        project: entry.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: std::sync::Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: Default::default(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: crate::work::HostSlots::of(&routes, Role::PartReader),
        lost: Default::default(),
        work: Default::default(),
        dialog: Default::default(),
    };
    kept.script_chat(ChatScript::answer("first"));
    kept.script_chat(ChatScript::answer("second"));
    let call = |i: u32, prompt: &str| cc_host::ModelCall {
        purpose: cc_core::ModelPurpose::Write,
        id: cc_core::EffectId(i),
        role: cc_core::Role::Planner,
        system: "Plan the turn.".into(),
        prompt: prompt.into(),
        schema: None,
    };
    let mut sink = |_: cc_host::Streamed<'_>| {};
    let moved = performer
        .model(call(1, "one"), &mut sink)
        .await
        .expect("moved");
    assert_eq!(moved.text, "first");
    let words = format!(
        "No computer called {name} was found, so this step ran on {} at {}.",
        next.model, next.address
    );
    assert_eq!(moved.moved.as_deref(), Some(words.as_str()));
    let again = performer
        .model(call(2, "two"), &mut sink)
        .await
        .expect("straight there");
    assert_eq!(
        (again.text.as_str(), again.moved.as_deref()),
        ("second", Some(words.as_str()))
    );
}

/// S028: a project's chat keeps each turn with its parent; a later turn's run starts from its line's
/// history; asking after an earlier turn makes a branch, and both lines stay.
#[tokio::test(flavor = "current_thread")]
async fn a_chat_keeps_its_turns_with_their_parents_and_a_branch_keeps_both_lines() {
    let t = TempDir::new("app-chat").expect("temp");
    let (a, b, app, entry, routes) = two_hosts(&t).await;
    let cancel = cc_host::Cancel::new();
    let ask = async |q: &str, after: Option<u32>| {
        app.ask_in_chat(&entry, q, &routes, after, |_| {}, &cancel)
            .await
            .expect("asked")
            .1
    };
    let first = ask("Who decided the opening date?", None).await;
    let bodies = |stub: &StubServer| -> Vec<String> {
        stub.requests()
            .into_iter()
            .filter(|r| r.path == "/api/chat")
            .map(|r| String::from_utf8_lossy(&r.body).into_owned())
            .collect()
    };
    let (on_a, on_b) = (bodies(&a).len(), bodies(&b).len());
    let second = ask("And why was it moved?", Some(first)).await;
    let since: Vec<String> = bodies(&a)[on_a..]
        .iter()
        .chain(&bodies(&b)[on_b..])
        .cloned()
        .collect();
    assert!(
        since
            .iter()
            .any(|body| body.contains("Who decided the opening date?")),
        "the second turn's run is shown the first: {since:?}"
    );
    let fresh = ask("What does the café serve?", None).await;
    let branch = ask("And who signed it off?", Some(first)).await;
    let chat = app.chat(&entry).expect("chat");
    let parents: Vec<(u32, Option<u32>)> =
        chat.chat.turns.iter().map(|t| (t.id, t.parent)).collect();
    assert_eq!(
        parents,
        [
            (first, None),
            (second, Some(first)),
            (fresh, None),
            (branch, Some(first))
        ]
    );
    assert_eq!(chat.siblings(branch), [second, branch], "both lines stay");
    assert_eq!(chat.newest_from(first), branch);
    assert_eq!(
        chat.line(branch).iter().map(|t| t.id).collect::<Vec<_>>(),
        [first, branch]
    );
    assert_eq!(chat.latest(), Some(branch));
    assert!(chat.run_of(second).is_some_and(|r| r.starts_with("ask-")));
    let e = app
        .ask_in_chat(&entry, "x", &routes, Some(99), |_| {}, &cancel)
        .await
        .unwrap_err();
    assert_eq!(e.entry().problem, "app/no-such-turn");
}

/// S028: a chat is summarised once its earlier turns pass 60 % of the answering model's context, at three
/// characters a token.
#[test]
fn a_chat_is_summarised_past_sixty_percent_of_the_models_context() {
    assert_eq!(crate::work::history_chars_for(10_000), 18_000);
    assert_eq!(crate::work::history_chars_for(32_768), 58_982);
}

/// S028: a file dropped into the composer is copied into the Working Folder, read, and can be cited; a
/// different file of the same name is kept beside it; a folder is refused saying where it goes.
#[test]
fn a_file_dropped_into_the_composer_becomes_a_project_document() {
    let t = TempDir::new("app-drop").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("plan.md"), "The plan.").expect("plan");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let elsewhere = t.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("elsewhere");
    let dropped = elsewhere.join("notes.md");
    std::fs::write(&dropped, "The courier lost the display cases on 3 March.").expect("notes");
    assert_eq!(
        app.add_document(&entry, &dropped).expect("added"),
        "notes.md is now one of Demo's documents: ask about it, and the answer can cite it."
    );
    assert!(dropped.exists(), "the original is left as it is");
    let store = app.open_project(&entry.id).expect("store");
    let doc = cc_ingest::document_by_path(&store, "notes.md")
        .expect("ok")
        .expect("a document");
    assert!(cc_ingest::parsed(&store, &doc.id).expect("ok").is_some());
    let (hits, _) =
        cc_ingest::search_across(&store, &[], "courier display cases", 5, None).expect("search");
    assert!(
        hits.iter().any(|h| h.chunk.doc_id == doc.id),
        "it can be found and cited"
    );
    drop(store);
    // Dropped again, the same file is not copied twice; a different one of that name goes beside it.
    app.add_document(&entry, &dropped).expect("again");
    std::fs::write(&dropped, "Another note.").expect("changed");
    assert_eq!(
        app.add_document(&entry, &dropped).expect("beside"),
        "notes (2).md is now one of Demo's documents: ask about it, and the answer can cite it."
    );
    let names: Vec<String> = std::fs::read_dir(&folder)
        .expect("read")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("notes"))
        .collect();
    assert_eq!(names.len(), 2);
    let e = app.add_document(&entry, &elsewhere).unwrap_err();
    assert_eq!(e.entry().problem, "app/dropped-a-folder");
}

/// S122: a prompt longer than its model reads well, with room for the reply, is never sent to it: one token
/// over goes to a model that reads more, the step saying so; past every model, the step fails with the
/// sizes and nothing is sent.
#[tokio::test(flavor = "current_thread")]
async fn a_prompt_past_its_models_context_is_never_sent_to_it() {
    use cc_host::Performer;
    let t = TempDir::new("app-fits").expect("temp");
    let (a, b, app, entry, routes) = two_hosts(&t).await;
    let small = routes.get(Role::Planner).expect("planner").host.clone();
    let set = |host: &str, context: i64| {
        app.person()
            .db()
            .exec(
                "UPDATE model_measure SET abilities = json_set(abilities, '$.context_length', ?1) WHERE host_id = ?2",
                &[Val::Int(context), host.into()],
            )
            .expect("context");
    };
    let large = if small == cc_models::host_id_for(&a.url()).expect("id") {
        cc_models::host_id_for(&b.url()).expect("id")
    } else {
        cc_models::host_id_for(&a.url()).expect("id")
    };
    set(&small, 8_192);
    set(&large, 32_768);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let (planner, other) = (
        routes.get(Role::Planner).expect("planner").clone(),
        routes.spread(Role::Planner)[1].clone(),
    );
    assert_eq!(
        (planner.host.as_str(), other.host.as_str()),
        (small.as_str(), large.as_str())
    );
    let (on_small, on_large) = if small == cc_models::host_id_for(&a.url()).expect("id") {
        (&a, &b)
    } else {
        (&b, &a)
    };
    on_large.script_chat(ChatScript::answer("read whole"));
    let performer = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        drawn: std::sync::Mutex::new(Vec::new()),
        store: std::sync::Mutex::new(app.open_project(&entry.id).expect("open")),
        routes: routes.clone(),
        project: entry.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: std::sync::Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: Default::default(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: crate::work::HostSlots::of(&routes, Role::PartReader),
        lost: Default::default(),
        work: Default::default(),
        dialog: Default::default(),
    };
    let chats = |s: &StubServer| {
        s.requests()
            .iter()
            .filter(|r| r.path == "/api/chat")
            .count()
    };
    let (small_before, large_before) = (chats(on_small), chats(on_large));
    let room = cc_core::Limits::prompt_chars_for(8_192) as usize;
    let call = |prompt: String| cc_host::ModelCall {
        purpose: cc_core::ModelPurpose::Write,
        id: cc_core::EffectId(1),
        role: cc_core::Role::Planner,
        system: String::new(),
        prompt,
        schema: None,
    };
    let mut sink = |_: cc_host::Streamed<'_>| {};
    let over = performer
        .model(call("x".repeat(room + 3)), &mut sink)
        .await
        .expect("read by the larger model");
    assert_eq!(over.text, "read whole");
    assert_eq!(
        over.moved.as_deref(),
        Some(
            format!(
                "This step's prompt is longer than {} at {} reads well, so it ran on {} at {}.",
                planner.model, planner.address, other.model, other.address
            )
            .as_str()
        )
    );
    assert_eq!(
        chats(on_small),
        small_before,
        "never sent to the model it outgrew"
    );
    assert_eq!(chats(on_large), large_before + 1);
    let past = cc_core::Limits::prompt_chars_for(32_768) as usize + 3;
    let e = performer
        .model(call("x".repeat(past)), &mut sink)
        .await
        .unwrap_err();
    assert_eq!(e.problem, "app/prompt-too-long");
    assert!(
        e.message.starts_with(&format!(
            "This step's prompt is about {} tokens, longer than any model in your hosts reads well: the most, {} at {}, reads ",
            past.div_ceil(3),
            other.model,
            other.address
        )),
        "{}",
        e.message
    );
    assert_eq!(
        (chats(on_small), chats(on_large)),
        (small_before, large_before + 1),
        "nothing sent"
    );
    // S325: a host that serves its model at one fixed size has that room for a call, so the prompt no
    // model read fits it; what the model is asked to read in one part is as it was.
    let mut served = other.clone();
    served.abilities.as_mut().expect("measured").served_context = Some(65_536);
    assert!(!crate::work::fits(past, &other));
    assert!(crate::work::fits(past, &served));
    assert_eq!((served.num_ctx(), served.room()), (32_768, 65_536));
}

/// Two hosts on this computer, each measured with a chat model, and the demo project mapped.
async fn two_hosts(t: &TempDir) -> (StubServer, StubServer, App, ProjectEntry, Routes) {
    let a = StubServer::ollama("qwen3.8:27b").await.expect("stub a");
    let b = StubServer::ollama("qwen3.8:27b").await.expect("stub b");
    script_probe(&a);
    script_probe_of_a_model_measured_before(&b);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&a.url(), false, |_| {}).await.expect("host a");
    app.add_host(&b.url(), false, |_| {}).await.expect("host b");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    (a, b, app, entry, routes)
}

/// Extraction calls the stub took: chats that are not a summary's.
fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .filter(|q| !String::from_utf8_lossy(&q.body).contains("You summarise one document"))
        .count()
}

#[tokio::test(flavor = "current_thread")]
async fn extraction_spreads_across_every_trusted_host_that_fits() {
    let t = TempDir::new("app-spread").expect("temp");
    let (a, b, app, entry, routes) = two_hosts(&t).await;
    assert_eq!(routes.extractors().len(), 2);
    let (before_a, before_b) = (chats(&a), chats(&b));
    for stub in [&a, &b] {
        for _ in 0..DEMO_DOCS {
            stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#).delayed(40));
        }
    }
    let mut estimate = String::new();
    let x = app
        .extract(&entry, &routes, |s| {
            if let ExtractStep::Estimated { host, .. } = s {
                estimate = host.to_string();
            }
        })
        .await
        .expect("extracted");
    let Extraction::Ran(ran) = x else {
        panic!("a chat model routes to the extractor");
    };
    assert_eq!(ran.report.parts_done, DEMO_DOCS);
    assert!(ran.report.failures.is_empty());
    assert!(!ran.stopped);
    let (on_a, on_b) = (chats(&a) - before_a, chats(&b) - before_b);
    assert_eq!(on_a + on_b, DEMO_DOCS, "each part asked once, on one host");
    assert!(
        on_a > 0 && on_b > 0,
        "both hosts took a share: {on_a} and {on_b}"
    );
    assert!(
        estimate.contains(" and "),
        "the estimate names both hosts: {estimate}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_host_lost_mid_extraction_stops_only_its_share() {
    let t = TempDir::new("app-spread-lost").expect("temp");
    let (a, b, app, entry, routes) = two_hosts(&t).await;
    for _ in 0..DEMO_DOCS {
        a.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#).delayed(20));
    }
    b.stop().await;
    let x = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("extracted");
    let Extraction::Ran(ran) = x else {
        panic!("ran");
    };
    assert!(!ran.stopped, "the other host finished the share");
    assert_eq!(ran.report.parts_done, DEMO_DOCS - 1);
    assert_eq!(
        ran.report.failures.len(),
        1,
        "the one part the lost host was on"
    );
    assert!(
        ran.report.failures[0].why.contains(" is not answering at "),
        "{}",
        ran.report.failures[0].why
    );
    assert_eq!(ran.lost.map(|e| e.problem), Some("models/host-unreachable"));
    assert_eq!(
        ran.joining.words(),
        "Same events not joined: no System One model."
    );
}

/// A host that takes each chat and closes it before replying, as a proxy whose model server is down
/// does, is lost as a host not answering is, at the first chat and with no second send: its share
/// stops at the one part it was on.
#[tokio::test(flavor = "current_thread")]
async fn a_host_that_hangs_up_on_every_chat_stops_only_its_share() {
    let t = TempDir::new("app-spread-hang-up").expect("temp");
    let (a, b, app, entry, routes) = two_hosts(&t).await;
    for _ in 0..DEMO_DOCS {
        a.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#).delayed(20));
    }
    b.hang_up("/api/chat");
    let before = chats(&b);
    let x = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("extracted");
    let Extraction::Ran(ran) = x else {
        panic!("ran");
    };
    assert!(!ran.stopped, "the other host finished the share");
    assert_eq!(ran.report.parts_done, DEMO_DOCS - 1);
    assert_eq!(
        ran.report.failures.len(),
        1,
        "the one part the host was on: {:?}",
        ran.report
            .failures
            .iter()
            .map(|f| &f.why)
            .collect::<Vec<_>>()
    );
    assert!(
        ran.report.failures[0].why.contains(" is not answering at "),
        "{}",
        ran.report.failures[0].why
    );
    assert_eq!(ran.lost.map(|e| e.problem), Some("models/host-unreachable"));
    assert_eq!(chats(&b) - before, 1, "sent once, then lost");
}

#[tokio::test(flavor = "current_thread")]
async fn a_host_that_stops_answering_stops_the_extraction_with_its_words_once() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-lost-host").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    stub.stop().await;

    let x = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("stopped, not failed");
    let Extraction::Ran(ran) = x else {
        panic!("a chat model routes to the extractor");
    };
    assert!(ran.stopped);
    assert_eq!(ran.report.parts_done, 0);
    let lost = ran.lost.expect("the host was lost");
    assert_eq!(lost.problem, "models/host-unreachable");
    assert_eq!(
        ran.report.failures.len(),
        1,
        "only the part that found the host gone is a failure; the rest wait for next time"
    );
    assert_eq!(
        ran.joining.words(),
        "Same events not joined: the model host stopped answering first."
    );
}

/// S131: a host whose name is no longer found while mapping is lost as one not answering is: its share
/// stops at the one part it was on, and the other host reads the rest.
#[tokio::test(flavor = "current_thread")]
async fn a_host_whose_name_is_not_found_mid_extraction_stops_only_its_share() {
    let t = TempDir::new("app-spread-name").expect("temp");
    let (a, b, app, entry, _) = two_hosts(&t).await;
    let name = lose_the_name_of(&app, &b);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert_eq!(routes.extractors().len(), 2, "both hosts are still routed");
    for _ in 0..DEMO_DOCS {
        a.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#).delayed(20));
    }
    let x = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("extracted");
    let Extraction::Ran(ran) = x else {
        panic!("ran");
    };
    assert!(!ran.stopped, "the other host finished the share");
    assert_eq!(ran.report.parts_done, DEMO_DOCS - 1);
    assert_eq!(
        ran.report.failures.len(),
        1,
        "the one part the lost host was on; none sent to it after"
    );
    assert!(
        ran.report.failures[0]
            .why
            .contains(&format!("No computer called {name} was found.")),
        "{}",
        ran.report.failures[0].why
    );
    assert_eq!(ran.lost.map(|e| e.problem), Some("models/host-not-found"));
    drop(b);
}

/// S131: with the only host's name not found, mapping stops, its parts kept for next time, and says the
/// host could not be found rather than that it stopped answering.
#[tokio::test(flavor = "current_thread")]
async fn a_lone_host_whose_name_is_not_found_stops_the_extraction_saying_so() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-lost-name").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    lose_the_name_of(&app, &stub);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let x = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("stopped, not failed");
    let Extraction::Ran(ran) = x else {
        panic!("a chat model routes to the extractor");
    };
    assert!(ran.stopped);
    assert_eq!(ran.report.parts_done, 0);
    assert_eq!(
        ran.lost.expect("the host was lost").problem,
        "models/host-not-found"
    );
    assert_eq!(
        ran.report.failures.len(),
        1,
        "only the part that found the name gone is a failure; the rest wait for next time"
    );
    assert_eq!(
        ran.joining.words(),
        "Same events not joined: the model host could not be found first."
    );
}

// ---- System One: the model it may use, and joining the same events ----

/// A host holding one System One decision model, answering `/v1/systemone` with `answers`.
pub(crate) async fn system_one_host(model: &str, answers: serde_json::Value) -> StubServer {
    let stub = StubServer::ollama(model).await.expect("stub");
    stub.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    // As a decision model does, it answers the questions a request asks and no others (S359), the
    // test of it when its host is measured among them (S360).
    stub.answers_the_decision_test();
    // The map's finding step finds nothing unless a test says otherwise (S406): what the skim found
    // likely is left over for the chat model, which reads it as before.
    stub.finds_no_things();
    stub.answer_questions("/v1/systemone", &answers);
    stub
}

/// S360: adding a host tests its decision model on made-up text, and the host list says what the
/// model is to the app, its revision, and what the test found: decisions answered, no Locate here.
#[tokio::test(flavor = "current_thread")]
async fn a_hosts_decision_model_is_tested_when_added_and_the_list_says_what_it_serves() {
    let t = TempDir::new("app-s360-list").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let h = system_one_host("pplx-decider-flash:4b", serde_json::json!({})).await;
    let added = app.add_host(&h.url(), false, |_| {}).await.expect("added");
    let said = &added.models[0].decision;
    assert_eq!(
        said[0],
        "the fallback, asked where the decision model does not answer"
    );
    assert!(said.iter().any(|l| l.starts_with("revision ")), "{said:?}");
    assert!(said.contains(&"answers decisions".to_string()), "{said:?}");
    assert!(
        said.contains(&"Locate: not served by this host".to_string()),
        "{said:?}"
    );
    assert!(
        said.iter().any(|l| l.starts_with("tested on ollama ")),
        "{said:?}"
    );
    // The list read later says the same, from the record kept: nothing is tested again.
    let listed = app.list_hosts().await.expect("listed");
    assert_eq!(&listed[0].models[0].decision, said);
    // A model off the app's list is said not to be used, and is not tested.
    assert_eq!(
        crate::decision_lines("d1:2b", None),
        [cc_models::listed_words("d1:2b")]
    );
}

#[tokio::test(flavor = "current_thread")]
async fn system_one_is_pplx_decider_flash_by_name_and_never_another() {
    let t = TempDir::new("app-s1-route").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    // A decision model whose licence the app has not chosen is never used (ADR 0069).
    for other in ["d1:2b", "tev1:4b"] {
        let h = system_one_host(other, serde_json::json!({})).await;
        app.add_host(&h.url(), false, |_| {})
            .await
            .expect("other host");
        assert!(
            app.routes(cc_models::Sensitivity::Private)
                .await
                .expect("routes")
                .system_one()
                .is_none(),
            "{other} is not used"
        );
    }
    let pplx = system_one_host("pplx-decider-flash:4b", serde_json::json!({})).await;
    let pplx_host = app
        .add_host(&pplx.url(), false, |_| {})
        .await
        .expect("pplx host");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert_eq!(
        routes.system_one().map(|r| r.model.as_str()),
        Some("pplx-decider-flash:4b"),
        "any tag of a listed decision model"
    );
    assert!(
        routes.decided_by_fallback(),
        "the fallback answers, and a step can say so"
    );
    assert!(routes.locate().is_none(), "Locate is never assumed");
    // A model off the app's list is not used for decisions, whatever it is (S359).
    for other in ["d1:2b", "tev1:4b"] {
        assert!(
            crate::decision_words(other).starts_with("not used for decisions"),
            "{other}"
        );
    }
    assert!(crate::decision_words("pplx-decider-flash:4b").contains("Apache-2.0"));
    // S389: once the person no longer trusts its host with Private material, a Private step says
    // the decision model is not trusted with it, never that none is present; a Public one uses it.
    app.set_host_trust(&pplx_host.id, false, false)
        .await
        .expect("untrusted");
    let private = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert!(private.system_one().is_none());
    assert_eq!(
        private.decision_untrusted(),
        Some(cc_models::Sensitivity::Private)
    );
    assert_eq!(
        private.no_decision(),
        cc_core::Decision::Untrusted {
            level: "Private".into()
        }
    );
    assert_eq!(
        private.no_decision_model(),
        "no decision model is on a host trusted with Private material"
    );
    let public = app
        .routes(cc_models::Sensitivity::Public)
        .await
        .expect("routes");
    assert!(public.system_one().is_some());
    assert_eq!(public.decision_untrusted(), None);
}

// ---- S126 a question reads whole the documents System One chooses ----

#[test]
fn the_documents_read_whole_are_the_best_three_over_the_line_that_fit() {
    use crate::work::{WHOLE_LINE, WHOLE_MAX, choose_whole};
    assert_eq!(WHOLE_MAX, 3);
    let d = |id: &str, score: f64| (id.to_string(), format!("{id}.md"), score);
    let lens: std::collections::BTreeMap<String, usize> =
        [("a", 100), ("b", 900), ("c", 50), ("e", 10), ("f", 5)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
    let chosen = |scored, budget| {
        let w = choose_whole(scored, &lens, budget);
        (
            w.docs.iter().map(|x| x.0.clone()).collect::<Vec<_>>(),
            w.note,
        )
    };
    // Best first, at most three, never under the line.
    assert_eq!(
        chosen(
            vec![
                d("c", 0.25),
                d("a", 0.48),
                d("e", 0.21),
                d("f", 0.20),
                d("x", 0.1)
            ],
            10_000
        ),
        (
            vec!["a".to_string(), "c".to_string(), "e".to_string()],
            None
        )
    );
    assert_eq!(
        chosen(vec![d("x", WHOLE_LINE - 0.01)], 10_000),
        (Vec::new(), None)
    );
    // One that does not fit with those before it is left out, and said.
    assert_eq!(
        chosen(vec![d("a", 0.5), d("b", 0.4)], 500),
        (
            vec!["a".to_string()],
            Some("Not read whole, too big with the rest: b.md.".to_string())
        )
    );
}

/// Two tellings of one postponement, in two documents.
fn two_tellings(app: &App, project: &str) {
    let store = app.open_project(project).expect("open");
    let g = Graph::new(&store).expect("graph");
    for (doc, name) in [
        ("d0", "postponement of the opening of the exhibition"),
        ("d1", "postponement of the exhibition"),
    ] {
        g.add_node(NewNode::new("EVENT", name).with_evidence(NewEvidence {
            doc_id: doc.into(),
            start: 0,
            end: name.chars().count(),
            snippet: name.into(),
        }))
        .expect("event");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_same_events_are_joined_by_system_one_first_and_said_in_words() {
    let t = TempDir::new("app-join").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        serde_json::json!({"same": {"type": "noul", "noul": 0.97}}),
    )
    .await;
    app.add_host(&s1.url(), false, |_| {})
        .await
        .expect("System One host");
    let p = app.person().create_project("Demo").expect("made");
    two_tellings(&app, &p.id);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let store = app.open_project(&p.id).expect("open");
    let joined = app
        .join_events(&store, &p.id, &routes, &|_, _| Ok(()), &|| false)
        .await
        .expect("joined");
    let Joining::Ran(j) = &joined else {
        panic!("a System One model is there: {joined:?}");
    };
    assert_eq!((j.linked, j.by_system_one, j.by_chat), (1, 1, 0));
    assert!(
        joined.words().starts_with(
            "Same events joined: 1 linked and 0 left for you to decide, of 1 pairs judged; 1 decided by System One (pplx-decider-flash:4b at 127.0.0.1:"
        ),
        "{}",
        joined.words()
    );
    let sent = s1
        .requests()
        .into_iter()
        .find(|q| q.path == "/v1/systemone")
        .expect("System One was asked")
        .json();
    assert_eq!(sent["model"], "pplx-decider-flash:4b");
    assert_eq!(sent["questions"]["same_000"]["type"], "noul");
}

/// S372, criterion 4: Stop reaches the joining. A pair not yet asked is not sent, it is no failure,
/// and it waits for the next map, which judges and joins it.
#[tokio::test(flavor = "current_thread")]
async fn a_stop_reaches_the_joining_and_its_pairs_wait_for_the_next_map() {
    let t = TempDir::new("app-join-stop").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        serde_json::json!({"same": {"type": "noul", "noul": 0.97}}),
    )
    .await;
    app.add_host(&s1.url(), false, |_| {})
        .await
        .expect("System One host");
    let p = app.person().create_project("Demo").expect("made");
    two_tellings(&app, &p.id);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let store = app.open_project(&p.id).expect("open");
    let asked = |s1: &StubServer| {
        s1.requests()
            .iter()
            .filter(|q| q.path == "/v1/systemone" && q.json()["questions"]["same_000"].is_object())
            .count()
    };
    let joined = app
        .join_events(&store, &p.id, &routes, &|_, _| Ok(()), &|| true)
        .await
        .expect("ran");
    let Joining::Ran(j) = &joined else {
        panic!("a System One model is there: {joined:?}");
    };
    assert_eq!((j.judged, j.linked), (0, 0));
    assert!(
        j.failures.is_empty(),
        "a stop is no failure: {:?}",
        j.failures
    );
    assert!(j.more_wait, "its pairs wait");
    assert_eq!(asked(&s1), 0, "never sent");
    let joined = app
        .join_events(&store, &p.id, &routes, &|_, _| Ok(()), &|| false)
        .await
        .expect("ran");
    let Joining::Ran(j) = &joined else {
        panic!("a System One model is there: {joined:?}");
    };
    assert_eq!((j.judged, j.linked), (1, 1));
    assert_eq!(asked(&s1), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn with_no_system_one_model_joining_is_skipped_and_says_so() {
    let t = TempDir::new("app-join-none").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let p = app.person().create_project("Demo").expect("made");
    two_tellings(&app, &p.id);
    let store = app.open_project(&p.id).expect("open");
    let joined = app
        .join_events(&store, &p.id, &Routes::default(), &|_, _| Ok(()), &|| false)
        .await
        .expect("skipped, not failed");
    assert_eq!(
        joined.words(),
        "Same events not joined: no System One model."
    );
}

// ---- S142 a join is judged again when the joining rule changes ----

/// S396: a map whose kept judgements were read again at a new line says what that undid and made,
/// though no pair was judged again.
#[test]
fn judgements_read_again_at_a_new_line_are_said() {
    let words = |judged_again: usize, undone: usize, made: usize| {
        Joining::Ran(crate::work::JoinedEvents {
            model: "decider".into(),
            host: "spark:8889".into(),
            judged: judged_again,
            linked: made,
            unsure: 0,
            by_system_one: judged_again,
            by_chat: 0,
            failures: Vec::new(),
            judged_again,
            undone,
            made,
            more_wait: false,
        })
        .words()
    };
    assert!(
        words(0, 2, 1).ends_with(
            " Judgements kept read again at the line, asking nothing: 2 joins undone and 1 made."
        ),
        "{}",
        words(0, 2, 1)
    );
    assert!(words(0, 0, 0).ends_with(" 0 by the chat model."));
    assert!(
        words(1, 1, 0).ends_with(
            " 1 pair judged again under the new joining rule: 1 join undone and 0 made."
        )
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_join_an_older_rule_made_is_judged_again_and_the_map_says_what_changed() {
    use crate::work::CHAT_JUDGE;
    use cc_graph::{DEFAULT_LINE, DEFAULT_PAIR_CAP, Judgement, joining_rule};
    let t = TempDir::new("app-join-again").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    // System One now finds the two tellings different.
    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        serde_json::json!({"same": {"type": "noul", "noul": 0.03}}),
    )
    .await;
    app.add_host(&s1.url(), false, |_| {})
        .await
        .expect("System One host");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let asked = || {
        s1.requests()
            .into_iter()
            .filter(|q| q.path == "/v1/systemone")
            .count()
    };
    let yes = async |_: &str, _: &str, _: &str| -> std::result::Result<Judgement, Entry> {
        Ok(Judgement {
            same: true,
            confidence: 0.95,
        })
    };

    // An earlier map joined them, under a rule whose System One was another model.
    let p = app.person().create_project("Demo").expect("made");
    two_tellings(&app, &p.id);
    let store = app.open_project(&p.id).expect("open");
    let joined_before = Graph::new(&store)
        .expect("graph")
        .under_rule(joining_rule("an-older-decider:1b", CHAT_JUDGE))
        .join_events(&yes, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("joined");
    assert_eq!(joined_before.linked.len(), 1);
    let first = joined_before.linked[0].from.clone();
    let both = |store: &cc_store::ProjectStore| {
        Graph::new(store)
            .expect("graph")
            .identity(&first)
            .expect("identity")
            .len()
    };
    assert_eq!(both(&store), 2);
    let joined = app
        .join_events(&store, &p.id, &routes, &|_, _| Ok(()), &|| false)
        .await
        .expect("joined");
    let Joining::Ran(j) = &joined else {
        panic!("a System One model is there: {joined:?}");
    };
    assert_eq!((j.judged, j.judged_again, j.undone, j.made), (1, 1, 1, 0));
    assert_eq!(
        both(&store),
        1,
        "the join the rule no longer makes is undone"
    );
    assert!(
        joined.words().ends_with(
            " 0 by the chat model. 1 pair judged again under the new joining rule: 1 join undone and 0 made."
        ),
        "{}",
        joined.words()
    );
    // The same rule again asks nothing, and says nothing of judging again.
    let before = asked();
    let again = app
        .join_events(&store, &p.id, &routes, &|_, _| Ok(()), &|| false)
        .await
        .expect("again");
    assert_eq!(asked(), before);
    assert!(
        again.words().ends_with(" 0 by the chat model."),
        "{}",
        again.words()
    );

    // A map joined under this very rule (its lines, this System One model, and the chat judge
    // parked, S392) is left as it is: nothing is asked.
    let q = app.person().create_project("Other").expect("made");
    two_tellings(&app, &q.id);
    let store = app.open_project(&q.id).expect("open");
    Graph::new(&store)
        .expect("graph")
        .under_rule(joining_rule(
            "pplx-decider-flash:4b",
            crate::work::SYSTEM_ONE_ONLY,
        ))
        .join_events(&yes, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("joined");
    let same_rule = app
        .join_events(&store, &q.id, &routes, &|_, _| Ok(()), &|| false)
        .await
        .expect("joined");
    assert_eq!(asked(), before);
    assert!(
        matches!(&same_rule, Joining::Ran(j) if (j.judged, j.judged_again) == (0, 0)),
        "{same_rule:?}"
    );
    assert_eq!(both(&store), 2);
}

#[test]
fn the_map_says_when_pairs_still_wait_for_the_next_map() {
    let ran = |more_wait: bool| {
        Joining::Ran(JoinedEvents {
            model: "pplx-decider-flash:4b".into(),
            host: "127.0.0.1:11434".into(),
            judged: 200,
            linked: 3,
            unsure: 1,
            by_system_one: 190,
            by_chat: 10,
            failures: Vec::new(),
            judged_again: 200,
            undone: 2,
            made: 1,
            more_wait,
        })
        .words()
    };
    assert!(
        ran(true).ends_with(
            " 200 pairs judged again under the new joining rule: 2 joins undone and 1 made. One map judges 200 pairs at most: more wait for the next map."
        ),
        "{}",
        ran(true)
    );
    assert!(
        ran(false).ends_with(" 2 joins undone and 1 made."),
        "{}",
        ran(false)
    );
}

// ---- Approvals: an asking tool runs only with the person's signed yes, once ----

#[tokio::test(flavor = "current_thread")]
async fn an_asking_tool_needs_a_valid_approval_and_runs_once_on_it() {
    use cc_host::Performer;
    let t = TempDir::new("app-approvals").expect("temp");
    let keys = Keys::generate();
    let app = App::open(t.path().join("data"), &keys, IfMissing::Create, HOLDER).expect("open");
    let p = app.person().create_project("Demo").expect("made");
    // `resolve` is a read tool; here it stands in for a tool whose class asks.
    let performer = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        drawn: std::sync::Mutex::new(Vec::new()),
        store: std::sync::Mutex::new(app.open_project(&p.id).expect("open")),
        routes: Routes::default(),
        project: p.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: std::sync::Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: ["resolve".to_string()].into_iter().collect(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: Default::default(),
        lost: Default::default(),
        work: Default::default(),
        dialog: Default::default(),
    };
    let call = cc_tools::ToolCall {
        id: cc_core::EffectId(1),
        name: "resolve".into(),
        args: serde_json::json!({"name": "Helen Okafor"}),
    };
    let book = cc_core::HandleBook::default();

    let none = performer.tool(call.clone(), &book, None).await.unwrap_err();
    assert_eq!(none.problem, "approvals/check-failed");
    assert_eq!(
        none.message,
        "The step did not run: its approval could not be checked."
    );

    let other_run = app.approve("ask-2", &call.hash());
    let wrong = performer
        .tool(call.clone(), &book, Some(&other_run))
        .await
        .unwrap_err();
    assert_eq!(wrong.problem, "approvals/wrong-run");

    let yes = app.approve("ask-1", &call.hash());
    performer
        .tool(call.clone(), &book, Some(&yes))
        .await
        .expect("runs on a valid approval");
    let again = performer
        .tool(call.clone(), &book, Some(&yes))
        .await
        .unwrap_err();
    assert_eq!(again.problem, "approvals/already-used");

    // A tool that never asks runs with no approval at all.
    let open = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        asking: Default::default(),
        ..performer
    };
    open.tool(call, &book, None)
        .await
        .expect("no approval needed");

    // An approval signed before a restart never checks after it: the key is made at each launch.
    let earlier = app.approve("ask-1", &cc_approvals::CallHash::from_digest([1; 32]));
    drop(open);
    drop(app);
    let relaunched =
        App::open(t.path().join("data"), &keys, IfMissing::Refuse, HOLDER).expect("relaunched");
    let e = relaunched
        .approvals()
        .lock()
        .expect("lock")
        .check(
            &earlier,
            "ask-1",
            &cc_approvals::CallHash::from_digest([1; 32]),
            crate::now_millis(),
        )
        .unwrap_err();
    assert_eq!(e, cc_approvals::ApprovalError::BadSignature);
}

// ---- Every model call answered once, shared across projects (S153) ----

#[tokio::test(flavor = "current_thread")]
async fn a_folder_mapped_for_a_second_shared_project_makes_no_model_call() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-shared-cache").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let first = app.new_project("First", &demo_folder()).expect("made");
    let second = app
        .new_project("Second", &demo_in(&t, "second"))
        .expect("made");
    let entries = app.projects().expect("list");
    let entry = |id: &str| entries.iter().find(|p| p.id == id).expect("listed").clone();
    let (first, second) = (entry(&first.id), entry(&second.id));
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"It is part of the demo.","quote":"the"}]}"#,
        ));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    let chats = |stub: &StubServer| {
        stub.requests()
            .iter()
            .filter(|r| r.path == "/api/chat")
            .count()
    };
    app.map(&first, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&first)).await.expect("routes");
    let Extraction::Ran(ran) = app.extract(&first, &routes, |_| {}).await.expect("ran") else {
        panic!("ran");
    };
    assert_eq!(ran.report.parts_done, DEMO_DOCS);
    let made = chats(&stub);
    let asked = app.cache().counts().asked;

    // The same folder, as a second Shared project: every call is answered from the shared cache.
    app.map(&second, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&second)).await.expect("routes");
    let Extraction::Ran(again) = app.extract(&second, &routes, |_| {}).await.expect("ran") else {
        panic!("ran");
    };
    assert_eq!(again.report.parts_done, DEMO_DOCS);
    assert_eq!(chats(&stub), made, "no model call for the second project");
    assert_eq!(app.cache().counts().asked, asked);
    assert_eq!(again.summaries.written, ran.summaries.written);

    // Deleting the first leaves the second's replies, which it used too.
    let before = app.cache().size().expect("size").replies;
    app.delete_project(&first.id).expect("deleted");
    assert_eq!(app.cache().size().expect("size").replies, before);
    assert!(app.cache().project_size(&second.id).expect("size").replies > 0);
}

// ---- A project draws on other projects (S157) ----

#[test]
fn a_project_draws_on_others_without_mapping_them_again() {
    let t = TempDir::new("app-sources").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let reply = app.new_project("Reply", &demo_folder()).expect("made");
    let company = app
        .new_project_as("Company", &demo_in(&t, "company"), crate::Sharing::Private)
        .expect("made");
    let other = app
        .new_project("Other", &demo_in(&t, "other"))
        .expect("made");
    let entries = app.projects().expect("list");
    let company_entry = entries
        .iter()
        .find(|p| p.id == company.id)
        .expect("listed")
        .clone();
    app.map(&company_entry, |_| {}).expect("mapped");

    // A Private project added to a Shared one: what changes is said first.
    assert_eq!(
        app.draw_on_warning(&reply.id, &company.id)
            .expect("warning")
            .as_deref(),
        Some(
            "Company is Private. Answers in Reply that use it become Private too: only this computer and hosts you trust with Private will read them."
        )
    );
    assert_eq!(
        app.draw_on_warning(&reply.id, &other.id).expect("none"),
        None
    );
    let before =
        cc_ingest::documents(&app.open_project(&company.id).expect("store")).expect("docs");
    app.draw_on(&reply.id, &company.id).expect("added");
    app.draw_on(&reply.id, &other.id).expect("added");
    let after = cc_ingest::documents(&app.open_project(&company.id).expect("store")).expect("docs");
    assert_eq!(before, after, "nothing in it mapped again");
    let sources = app.sources(&reply.id).expect("sources");
    assert_eq!(
        sources.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        vec!["Company", "Other"]
    );
    assert_eq!(
        (sources[0].private, sources[0].documents),
        (true, DEMO_DOCS)
    );
    assert!(
        sources[0]
            .words()
            .starts_with("Private · 13 documents · mapped "),
        "{}",
        sources[0].words()
    );
    assert_eq!(
        sources[1].words(),
        "Shared · not mapped yet: map it in its own project"
    );
    assert_eq!(
        app.draw_on(&reply.id, &reply.id)
            .expect_err("itself")
            .entry()
            .message,
        "Reply cannot draw on itself: its own folder is already its source."
    );
    // One level only: what Company draws on is never Reply's.
    app.draw_on(&company.id, &other.id).expect("added");
    assert_eq!(app.sources(&reply.id).expect("sources").len(), 2);

    assert_eq!(
        app.drawn_on_by(&company.id)
            .expect("by")
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Reply"]
    );
    app.delete_project(&company.id).expect("deleted");
    let sources = app.sources(&reply.id).expect("sources");
    assert!(sources[0].gone);
    assert_eq!(
        sources[0].words(),
        "deleted: its documents can no longer be read"
    );
    assert!(
        app.stop_drawing_on(&reply.id, &company.id)
            .expect("removed")
    );
    assert_eq!(app.sources(&reply.id).expect("sources").len(), 1);
}

// ---- A question reads the projects drawn on, live (S158) ----

#[test]
fn a_question_reads_a_project_drawn_on_and_names_it_in_its_citations_and_level() {
    let t = TempDir::new("app-drawn").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let reply = app
        .new_project("Harbour reply", &demo_folder())
        .expect("made");
    let company = app
        .new_project_as(
            "Company project",
            &demo_in(&t, "company"),
            crate::Sharing::Private,
        )
        .expect("made");
    let entries = app.projects().expect("list");
    let entry = |id: &str| entries.iter().find(|p| p.id == id).expect("listed").clone();
    let (reply, company) = (entry(&reply.id), entry(&company.id));
    app.map(&company, |_| {}).expect("mapped");
    app.map(&reply, |_| {}).expect("mapped");

    // A Shared project drawing on a Private one is asked at Private.
    assert_eq!(app.ask_level(&reply), cc_models::Sensitivity::Confidential);
    app.draw_on(&reply.id, &company.id).expect("added");
    assert_eq!(app.ask_level(&reply), cc_models::Sensitivity::Private);

    // Search reaches it, named, and a span from it resolves in its own file, under its name.
    let (files, passed_over) = app.drawn_files(&reply.id).expect("opened");
    assert!(passed_over.is_empty());
    let drawn = crate::work::drawn_of(&files);
    let store = app.open_project(&reply.id).expect("store");
    let hits = app
        .fused_passages(
            &crate::Levers::default(),
            &store,
            &drawn,
            "Who decided to postpone the opening?",
            10,
        )
        .expect("search");
    let prefix = format!("{}/", company.id);
    assert!(
        hits.iter().any(|h| h.chunk.doc_id.starts_with(&prefix)),
        "the drawn project searched"
    );
    assert!(
        hits.iter().any(|h| !h.chunk.doc_id.contains('/')),
        "and its own"
    );
    let doc = cc_ingest::qualify(&company.id, &cc_ingest::doc_id("01-exhibition-plan.md"));
    let mut book = cc_core::HandleBook::new();
    let span = book.mint(cc_core::HandleKind::Evidence, &format!("span:{doc}:2:39"));
    let delivery = cc_core::Delivery::Answer {
        claims: vec![cc_core::Claim {
            text: "The plan names the exhibition.".into(),
            cites: vec![span],
        }],
        caveats: vec![],
    };
    let cited = work::resolve(&store, &drawn, &book, &delivery).expect("resolved");
    let c = &cited[0].citations[0];
    assert_eq!(c.document, "Company project › 01-exhibition-plan.md");
    assert_eq!(c.doc_id, doc);
    assert!(!c.snippet.is_empty());
    // Nothing is written into it: its file is opened query-only.
    assert!(
        files[0]
            .store
            .db()
            .exec("CREATE TABLE written (x INTEGER)", &[])
            .is_err()
    );
    drop((files, store));

    // A project drawn on that is deleted is passed over, and the answer says so.
    app.delete_project(&company.id).expect("deleted");
    let (files, passed_over) = app.drawn_files(&reply.id).expect("opened");
    assert!(files.is_empty());
    assert_eq!(
        passed_over,
        vec![
            "Company project, which this project drew on, was deleted, so it was not read."
                .to_string()
        ]
    );
}

// ---- Each project Shared or Private (S156) ----

#[tokio::test(flavor = "current_thread")]
async fn a_shared_project_is_read_as_confidential_and_a_private_one_only_by_trusted_hosts() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-sharing").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let host = app
        .add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let shared = app.new_project("Shared", &demo_folder()).expect("made");
    assert_eq!(shared.sharing, crate::Sharing::Shared, "Shared by default");
    let private = app
        .new_project_as("Kept apart", &demo_in(&t, "apart"), crate::Sharing::Private)
        .expect("made");
    assert_eq!(private.sharing, crate::Sharing::Private);
    let entries = app.projects().expect("list");
    let entry = |id: &str| entries.iter().find(|p| p.id == id).expect("listed").clone();
    let (shared, private) = (entry(&shared.id), entry(&private.id));
    assert_eq!(app.level(&shared), cc_models::Sensitivity::Confidential);
    assert_eq!(app.level(&private), cc_models::Sensitivity::Private);

    // A host on this computer, not trusted with Private: a Shared project may use it, a Private one not.
    app.set_host_trust(&host.id, false, false)
        .await
        .expect("untrusted");
    let for_shared = app.routes(app.level(&shared)).await.expect("routes");
    assert_eq!(
        for_shared.get(Role::Planner).map(|r| r.model.as_str()),
        Some("qwen3.8:27b")
    );
    let for_private = app.routes(app.level(&private)).await.expect("routes");
    assert!(for_private.get(Role::Planner).is_none());
    assert_eq!(
        for_private.missing(Role::Planner).entry().problem,
        "models/no-trusted-host"
    );

    // Marking it Shared again says what changes first, then routes it as Confidential.
    let words = crate::Sharing::Shared.change_words("Kept apart");
    assert!(words.starts_with("Kept apart will be Shared: hosts on this computer, on your private network or behind HTTPS may read it"), "{words}");
    assert!(words.contains("saved model replies will join those your other projects share"));
    app.set_sharing(&private.id, crate::Sharing::Shared)
        .expect("shared");
    let again = app
        .projects()
        .expect("list")
        .into_iter()
        .find(|p| p.id == private.id)
        .expect("listed");
    assert_eq!(app.level(&again), cc_models::Sensitivity::Confidential);
    let words = crate::Sharing::Private.change_words("Shared");
    assert!(
        words.contains("only this computer and the hosts you trust with Private will read it"),
        "{words}"
    );
    assert!(words.contains("stay in its own file and go when it is deleted"));
    assert!(words.ends_with(
        "nothing it learns will leave it. What it gave your person-wide graph will be taken out, with every join that rests on it, those you made yourself too. Preferences in your own words that its chat taught the app about you will be removed from About you."
    ));
    // Shared says when it joins the person-wide graph, and that its joins are judged afresh.
    assert!(
        crate::Sharing::Shared.change_words("Kept apart").ends_with(
            "will join your person-wide graph: now, or at its next map if its map is from an older version of the app. What is the same as something in your other projects is judged afresh at the next map of a Shared project."
        )
    );
    assert_eq!(
        app.set_sharing("no-such-project", crate::Sharing::Private)
            .expect_err("no such project")
            .entry()
            .problem,
        "store/no-such-project"
    );
    assert_eq!(
        crate::Sharing::from_key(" Private "),
        Some(crate::Sharing::Private)
    );
    assert_eq!(crate::Sharing::from_key("sealed"), None);
}

// ---- Private projects use only hosts trusted with them ----

#[tokio::test(flavor = "current_thread")]
async fn a_private_project_is_refused_an_untrusted_host_until_the_person_trusts_it() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-trust").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let host = app
        .add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");

    app.set_host_trust(&host.id, false, false)
        .await
        .expect("untrusted");
    assert!(!app.list_hosts().await.expect("hosts")[0].trusted_for_private);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert!(routes.get(Role::Planner).is_none());
    let e = app
        .ask(
            &entry,
            "Who decided?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect_err("refused");
    assert_eq!(e.entry().problem, "models/no-trusted-host");
    assert!(
        e.entry()
            .message
            .starts_with("No model host is trusted with Private projects"),
        "{}",
        e.entry().message
    );
    let x = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect_err("extraction refused too");
    assert_eq!(x.entry().problem, "models/no-trusted-host");

    app.set_host_trust(&host.id, true, false)
        .await
        .expect("trusted");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert_eq!(
        routes.get(Role::Planner).map(|r| r.model.as_str()),
        Some("qwen3.8:27b")
    );
}

// ---- Nothing mapped: asked, and said (S185, which replaced the refusal) ----

#[tokio::test(flavor = "current_thread")]
async fn asking_a_project_with_nothing_mapped_runs_and_says_it_read_nothing_yet() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-unmapped").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), true, |_| {}).await.expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    stub.script_chat(ChatScript::answer(
        r#"{"approach":"Look.","look_for":[],"tools":[],"parts":[]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[],"caveats":[]}"#,
    ));
    let asked = app
        .ask(
            &entry,
            "Who decided?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("not refused for want of a map");
    let answer = asked.answer.expect("an answer");
    assert!(
        answer
            .caveats
            .iter()
            .any(|c| c == crate::work::NOTHING_MAPPED),
        "{:?}",
        answer.caveats
    );
}

#[test]
fn the_codex_is_given_the_time_in_iso_8601_utc() {
    assert_eq!(crate::iso_8601_utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(crate::iso_8601_utc(951_829_323), "2000-02-29T13:02:03Z");
    assert_eq!(crate::iso_8601_utc(1_793_840_523), "2026-11-05T01:02:03Z");
    assert_eq!(crate::iso_8601_utc(4_102_444_799), "2099-12-31T23:59:59Z");
    let now = crate::utc_now_iso();
    assert_eq!(now.len(), 20, "{now}");
    assert!(now.ends_with('Z') && now.as_bytes()[10] == b'T', "{now}");
}

#[test]
fn system_one_s_reading_of_the_task_type_is_in_plain_words() {
    use crate::work::{Took, routing_words};
    use cc_core::Decision;
    let read = |choice: &str, took: Option<Took>| {
        routing_words(
            &Decision::Choice {
                choice: choice.into(),
                probabilities: std::collections::BTreeMap::new(),
                confidence: 930,
                by: String::new(),
            },
            took,
        )
    };
    // In shadow it only records.
    assert_eq!(
        read("answer", None).as_deref(),
        Some(
            "System One read this as a question to answer (0.93); it is learning from your decisions, not yet choosing."
        )
    );
    // S361: acting, the words say whether the run worked as the kind it chose.
    assert_eq!(
        read("draft", Some(Took::Routed)).as_deref(),
        Some("System One read this as a document to draft (0.93), and the run worked that way.")
    );
    assert_eq!(
        read("draft", Some(Took::Short)).as_deref(),
        Some("System One read this as a document to draft (0.93), not sure enough to choose.")
    );
    // S385: a task in the 1 in 20 sample was sure enough, and is said as sampled.
    assert_eq!(
        read("draft", Some(Took::Sampled)).as_deref(),
        Some(
            "System One read this as a document to draft (0.93), sure enough to choose, but the task is in the 1 in 20 sample, so the planner chose."
        )
    );
    assert_eq!(
        read(cc_core::UNKNOWN, Some(Took::Short)).as_deref(),
        Some("System One could not tell the task type, so it did not choose.")
    );
    assert_eq!(
        routing_words(&Decision::TooLong, Some(Took::Short)).as_deref(),
        Some("System One could not read the task type: the task is longer than it can read.")
    );
    assert_eq!(
        routing_words(
            &Decision::Failed {
                words: "The host did not answer.".into()
            },
            None
        )
        .as_deref(),
        Some("System One could not read the task type: The host did not answer.")
    );
    assert_eq!(routing_words(&Decision::Absent, Some(Took::Short)), None);
    // S389: who decided is said, and a decision model only on an untrusted host is said as such.
    let by = Decision::choice("draft", [], 0.93).by("the fallback, flash on spark (ollama 0.40)");
    assert_eq!(
        routing_words(&by, Some(Took::Routed)).as_deref(),
        Some(
            "System One read this as a document to draft (0.93, by the fallback, flash on spark (ollama 0.40)), and the run worked that way."
        )
    );
    assert!(
        by.words()
            .ends_with(", by the fallback, flash on spark (ollama 0.40)")
    );
    assert_eq!(
        routing_words(
            &Decision::Untrusted {
                level: "Private".into()
            },
            Some(Took::Short)
        )
        .as_deref(),
        Some(
            "System One could not read the task type: no decision model is on a host trusted with Private material."
        )
    );
}

// ---- A failed measurement is never silent ----

#[tokio::test(flavor = "current_thread")]
async fn a_failed_measurement_is_kept_named_in_refusals_and_measured_again() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    // The host is busy: the probe's first call is refused.
    stub.script_chat(ChatScript::error(503, "server busy"));
    let t = TempDir::new("app-remeasure").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let host = app
        .add_host(&stub.url(), false, |_| {})
        .await
        .expect("added all the same");
    let why = "the host refused it with status 503";
    assert_eq!(host.models[0].abilities, None);
    assert_eq!(host.models[0].problem.as_deref(), Some(why));
    let listed = app.list_hosts().await.expect("listed");
    assert_eq!(
        listed[0].models[0].problem.as_deref(),
        Some(why),
        "the failure is kept, not only shown once"
    );
    assert!(listed[0].models[0].fits.is_empty());

    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert!(
        routes.get(Role::Planner).is_none(),
        "never routed unmeasured"
    );
    let address = format!("127.0.0.1:{}", stub.host_port().port);
    let words = format!(
        "qwen3.8:27b on {address} has not been measured ({why}). Measure it again: Measure again on the host in Settings, Models (`harness host measure {}` does the same).",
        host.id
    );
    let e = app
        .ask(
            &entry,
            "Who decided?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect_err("refused");
    assert_eq!(e.entry().problem, "models/not-measured");
    assert_eq!(e.entry().words(), words);
    let x = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect_err("extraction refused, not skipped");
    assert_eq!(x.entry().words(), words);

    script_probe(&stub);
    let mut steps = Vec::new();
    let again = app
        .remeasure_host(&host.id, |s| steps.push(format!("{s:?}")))
        .await
        .expect("measured again");
    assert_eq!(steps[1], "Measuring { model: \"qwen3.8:27b\" }");
    assert_eq!(again.models[0].problem, None);
    assert!(again.models[0].abilities.is_some());
    assert_eq!(
        app.list_hosts().await.expect("listed")[0].models[0].problem,
        None
    );
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert_eq!(
        routes.get(Role::Planner).map(|r| r.model.as_str()),
        Some("qwen3.8:27b")
    );

    let none = app
        .remeasure_host("nowhere-1", |_| {})
        .await
        .expect_err("no such host");
    assert_eq!(
        none.entry().words(),
        "There is no model host called nowhere-1. List your hosts to see their names."
    );
}

#[test]
fn an_answer_of_only_caveats_is_not_called_verified() {
    assert_eq!(
        crate::work::verdict(true, 0),
        "No claims to verify: the answer is only caveats."
    );
    assert_eq!(
        crate::work::verdict(true, 3),
        "Verified: each of the 3 claims cites a source the run was shown."
    );
}

// ---- S018 in-app models offered, and downloaded only with a yes ----

#[tokio::test(flavor = "current_thread")]
async fn an_in_app_model_is_offered_named_sized_and_licensed_and_needs_a_yes() {
    let t = TempDir::new("app-models").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let offered = app.models_offered();
    assert_eq!(offered.len(), 1);
    let m = &offered[0];
    assert_eq!(m.id, "qwen3-embedding-0.6b-qdrant");
    assert_eq!(size_words(m.size), "2.4 GB");
    assert!(m.licence.starts_with("Apache-2.0"));
    assert!(!m.here);

    let e = app
        .download_model(&m.id, false, |_, _, _| {}, &|| false)
        .await
        .expect_err("no yes");
    assert_eq!(
        e.entry().message,
        "Downloading Qwen3-Embedding-0.6B (fp32, Qdrant's export) needs your yes: it is 2.4 GB."
    );
    assert_eq!(
        e.entry().next_step,
        "Run harness model get qwen3-embedding-0.6b-qdrant --yes to agree."
    );
    let e = app
        .download_model("nothing", true, |_, _, _| {}, &|| false)
        .await
        .expect_err("unknown");
    assert_eq!(e.entry().problem, "app/no-such-model");
}

#[test]
fn sizes_read_in_the_persons_words() {
    assert_eq!(size_words(1_211_934_523), "1.2 GB");
    assert_eq!(size_words(11_423_705), "11 MB");
    assert_eq!(size_words(583_522), "584 KB");
    assert_eq!(size_words(12), "1 KB");
}

// ---- S044 measured: search by words, then words and meaning, on a judged set ----

/// With `CC_LIVE_JUDGED` naming a judged set (a `root` folder and `queries`, each with the `file`
/// and `quote` that answer it), `CC_LIVE_EMBED_MODELS` a `models/` folder holding the embedding
/// model and `CC_LIVE_MODEL_WORKER` a built `harness`, which embeds as the model worker (S017): each
/// query's first answering passage's rank, by words alone and fused with meaning.
/// Prints scores only, never the set's content.
#[test]
fn live_meaning_search_on_a_judged_set() {
    let (Ok(judged), Ok(models), Ok(worker)) = (
        std::env::var("CC_LIVE_JUDGED"),
        std::env::var("CC_LIVE_EMBED_MODELS"),
        std::env::var("CC_LIVE_MODEL_WORKER"),
    ) else {
        eprintln!("skipped: set CC_LIVE_JUDGED, CC_LIVE_EMBED_MODELS and CC_LIVE_MODEL_WORKER");
        return;
    };
    let set: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&judged).expect("judged set")).expect("json");
    let t = TempDir::new("app-judged").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let mut args = vec![std::ffi::OsString::from(cc_local_models::worker::MODE)];
    args.extend(
        cc_local_models::worker::WorkerArgs {
            models: app.data_dir().models(),
            data: Some(app.data_dir().root().to_path_buf()),
            threads: 4,
        }
        .to_args(),
    );
    let app = app.with_model_worker(cc_sandbox::Launch {
        program: worker.into(),
        args,
    });
    std::os::unix::fs::symlink(&models, app.data_dir().models()).expect("models linked");
    app.new_project("Judged", Path::new(set["root"].as_str().expect("root")))
        .expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let started = std::time::Instant::now();
    let r = app
        .embed_project(&entry, |_, _| {}, &|| false)
        .expect("embedded")
        .expect("the model is here");
    let embed_secs = started.elapsed().as_secs_f32();
    let store = app.open_project(&entry.id).expect("store");
    let docs = cc_ingest::documents(&store).expect("documents");
    let (embedding, models_dir) = app.embedding();

    // Where an answer sits: its document and the character its quote starts at.
    let place = |file: &str, quote: &str| -> Option<(String, usize)> {
        let doc = docs.iter().find(|d| d.path == file)?;
        let text = cc_ingest::parsed(&store, &doc.id).ok()??.text;
        let byte = text
            .find(quote)
            .or_else(|| text.to_lowercase().find(&quote.to_lowercase()))?;
        Some((doc.id.clone(), text[..byte].chars().count()))
    };
    let first_hit = |hits: &[cc_ingest::ChunkHit], places: &[(String, usize)]| {
        hits.iter().position(|h| {
            places
                .iter()
                .any(|(d, at)| &h.chunk.doc_id == d && h.chunk.start <= *at && *at < h.chunk.end)
        })
    };
    let (mut words, mut fused, mut meaning) = (Vec::new(), Vec::new(), Vec::new());
    let mut placed = 0;
    for q in set["queries"].as_array().expect("queries") {
        let query = q["q"].as_str().expect("q");
        let places: Vec<(String, usize)> = q["answers"]
            .as_array()
            .expect("answers")
            .iter()
            .filter_map(|a| place(a["file"].as_str()?, a["quote"].as_str()?))
            .collect();
        if places.is_empty() {
            continue;
        }
        placed += 1;
        let by_words = cc_ingest::search_hybrid(&store, query, 10, None).expect("words");
        let v = crate::embedding::query_vector(&embedding, &models_dir, query).expect("vector");
        let by_both =
            cc_ingest::search_hybrid(&store, query, 10, Some((v.0.as_str(), &v.1))).expect("fused");
        let by_meaning: Vec<cc_ingest::ChunkHit> =
            cc_ingest::search_by_meaning(&store, &v.0, &v.1, 10)
                .expect("meaning")
                .into_iter()
                .map(|(chunk, _)| cc_ingest::ChunkHit {
                    chunk,
                    snippet: String::new(),
                    rank: 0.0,
                })
                .collect();
        words.push(first_hit(&by_words, &places));
        fused.push(first_hit(&by_both, &places));
        meaning.push(first_hit(&by_meaning, &places));
    }
    let score = |ranks: &[Option<usize>]| {
        let n = ranks.len().max(1) as f32;
        let at = |k: usize| ranks.iter().filter(|r| r.is_some_and(|r| r < k)).count() as f32 / n;
        let mrr = ranks
            .iter()
            .map(|r| r.map_or(0.0, |r| 1.0 / (r as f32 + 1.0)))
            .sum::<f32>()
            / n;
        format!(
            "hit@1 {:.2}, hit@5 {:.2}, hit@10 {:.2}, MRR@10 {:.3}",
            at(1),
            at(5),
            at(10),
            mrr
        )
    };
    eprintln!(
        "judged: {placed} queries placed; {} passages embedded in {embed_secs:.0} s\n  words alone:  {}\n  meaning alone: {}\n  words+meaning: {}",
        r.embedded,
        score(&words),
        score(&meaning),
        score(&fused)
    );
    assert!(placed > 0);
}

// ---- S125 a summary of each document, written as it is mapped ----

#[tokio::test(flavor = "current_thread")]
async fn each_document_is_summarised_after_extraction_and_not_again_while_unchanged() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-summaries").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"It is part of the demo.","quote":"the"},{"text":"It names no one.","quote":"words not in any file"}]}"#,
        ));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    let Extraction::Ran(ran) = app.extract(&entry, &routes, |_| {}).await.expect("ran") else {
        panic!("ran");
    };
    assert_eq!(ran.report.parts_done, DEMO_DOCS);
    assert_eq!(
        (
            ran.summaries.written,
            ran.summaries.unchanged,
            ran.summaries.dropped
        ),
        (DEMO_DOCS, 0, DEMO_DOCS)
    );
    assert_eq!(
        ran.summaries.words(),
        "Summaries: 13 written, 0 unchanged, 13 sentences left out for a passage not in the text."
    );
    let store = app.open_project(&entry.id).expect("store");
    let doc = cc_ingest::documents(&store).expect("docs").remove(0);
    let page = cc_codex::Codex::new(&store)
        .expect("codex")
        .page(&format!("documents/{}/source.md", doc.id))
        .expect("page")
        .expect("written");
    assert!(
        page.body_md
            .contains("## Summary\n\n- It is part of the demo. (characters "),
        "{}",
        page.body_md
    );
    assert!(
        page.body_md
            .contains("1 sentence left out: the passage it rested on is not in the text.")
    );

    let chats = || {
        stub.requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .count()
    };
    let before = chats();
    let Extraction::Ran(again) = app.extract(&entry, &routes, |_| {}).await.expect("again") else {
        panic!("ran");
    };
    assert_eq!(
        (again.summaries.written, again.summaries.unchanged),
        (0, DEMO_DOCS)
    );
    assert_eq!(
        chats(),
        before,
        "an unchanged folder makes no extraction or summary call"
    );
}

/// S124: documents' summaries are written side by side, up to the host's measured slots.
#[tokio::test(flavor = "current_thread")]
async fn summaries_are_written_side_by_side_up_to_the_hosts_slots() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-summary-slots").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let summary = r#"{"sentences":[{"text":"It is part of the demo.","quote":"the"}]}"#;
    let folder = r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(summary));
    }
    stub.script_chat(ChatScript::answer(folder));
    app.extract(&entry, &routes, |_| {}).await.expect("first");
    // Only the summaries are left to write, on a host measured for three calls at once.
    app.open_project(&entry.id)
        .expect("store")
        .db()
        .exec("DELETE FROM doc_summary", &[])
        .expect("cleared");
    app.cache().clear(None).expect("no reply kept");
    app.cache()
        .clear(Some(&entry.id))
        .expect("none kept for it");
    app.person()
        .db()
        .exec(
            "UPDATE model_measure SET abilities = json_set(abilities, '$.parallel_slots', 3)",
            &[],
        )
        .expect("slots");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    for _ in 0..DEMO_DOCS {
        // Long enough for three to be under way together on a busy machine.
        stub.script_chat(ChatScript::answer(summary).delayed(300));
    }
    stub.script_chat(ChatScript::answer(folder));
    stub.reset_max_in_flight();
    let Extraction::Ran(ran) = app.extract(&entry, &routes, |_| {}).await.expect("again") else {
        panic!("ran");
    };
    assert_eq!(ran.report.parts_done, 0, "nothing new to extract");
    assert_eq!(ran.summaries.written, DEMO_DOCS);
    assert_eq!(stub.max_in_flight(), 3, "three summaries at once");
}

// ---- S126 a question starts from every summary and what search finds ----

// ---- S411 a quoted answer quotes each passage in its document's own words ----

#[tokio::test(flavor = "current_thread")]
async fn each_passage_of_the_material_has_its_documents_own_words() {
    let t = TempDir::new("app-own-words").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    let q = "Who decided to postpone the opening?";
    let levers = crate::Levers::default();
    let passages = app
        .fused_passages(&levers, &store, &[], q, 5)
        .expect("search");
    let (material, _) = app
        .ask_material(
            &levers,
            &store,
            &[],
            q,
            &crate::work::ReadWhole::default(),
            &passages,
        )
        .expect("material");
    let words = crate::work::material_words(&store, &[], &material);
    let spans: Vec<&cc_core::Material> = material
        .iter()
        .filter(|m| m.kind == cc_core::HandleKind::Evidence && m.key.starts_with("span:"))
        .collect();
    assert!(!spans.is_empty(), "search found passages");
    for m in spans {
        let own = words
            .get(&m.key)
            .unwrap_or_else(|| panic!("{} has its words", m.key));
        assert!(!own.is_empty(), "{} is not empty", m.key);
        let doc = m.key["span:".len()..].rsplitn(3, ':').nth(2).expect("doc");
        let text = cc_ingest::parsed_across(&store, &[], doc)
            .expect("parsed")
            .expect("read")
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            text.contains(own.as_str()),
            "{} is the document's own words",
            m.key
        );
    }
    // Each passage search found has its chunk's own words, over that very span (the fourth review of
    // arc I3): a span shifted by a character would not match.
    let mut pinned = 0;
    for h in &passages {
        let key = format!("span:{}:{}:{}", h.chunk.doc_id, h.chunk.start, h.chunk.end);
        if let Some(own) = words.get(&key) {
            let chunk = h
                .chunk
                .text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            assert_eq!(own, &chunk, "{key}");
            pinned += 1;
        }
    }
    assert!(pinned > 0, "a passage of the material is one search found");
    // A key that names no span of a document has no words, and is not quoted.
    let mut made_up = material[0].clone();
    made_up.key = "span:no-such-document:0:5".to_string();
    assert!(crate::work::material_words(&store, &[], &[made_up]).is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn a_question_starts_from_every_summary_and_the_passages_search_finds() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-material").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");

    // Before any summary: the passages search finds, alone.
    let (material, started) = app
        .ask_material(
            &crate::Levers::default(),
            &store,
            &[],
            "Who decided to postpone the opening?",
            &crate::work::ReadWhole::default(),
            &app.fused_passages(
                &crate::Levers::default(),
                &store,
                &[],
                "Who decided to postpone the opening?",
                5,
            )
            .expect("search"),
        )
        .expect("material");
    assert_eq!((started.summaries, started.passages), (0, 5));
    assert!(material.iter().all(|m| m.key.starts_with("span:")));
    assert_eq!(
        started.words().as_deref(),
        Some("Started from 5 passages search found for the question.")
    );
    assert_eq!(
        crate::work::not_yet_mapped(&store, &crate::modules::Modules::carried())
            .expect("caveat")
            .as_deref(),
        Some(
            "The map is not finished: of the 13 documents, 13 are not yet extracted into the graph and 13 have no summary yet, so this answer reads those only where search found them."
        )
    );

    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"It is part of the demo.","quote":"the"}]}"#,
        ));
    }
    app.extract(&entry, &routes, |_| {})
        .await
        .expect("extracted");
    let (material, started) = app
        .ask_material(
            &crate::Levers::default(),
            &store,
            &[],
            "Who decided to postpone the opening?",
            &crate::work::ReadWhole::default(),
            &app.fused_passages(
                &crate::Levers::default(),
                &store,
                &[],
                "Who decided to postpone the opening?",
                5,
            )
            .expect("search"),
        )
        .expect("material");
    assert_eq!(
        (started.summaries, started.sentences),
        (DEMO_DOCS, DEMO_DOCS)
    );
    assert!(started.passages <= 5);
    let first = &material[0];
    assert!(
        first
            .text
            .starts_with("It is part of the demo. (summary of "),
        "{}",
        first.text
    );
    assert!(
        first.key.starts_with("span:"),
        "a summary sentence is shown as its passage"
    );
    // ...with the passage's own words, and the document's own date on its first sentence (S125).
    assert!(
        material
            .iter()
            .filter(|m| m.text.contains("(summary of "))
            .all(|m| m.text.contains(") Its passage: \"")),
        "{}",
        first.text
    );
    assert!(
        material
            .iter()
            .any(|m| m.text.contains("(summary of ") && m.text.contains(", dated 2026-")),
        "a dated document says its date"
    );
    assert!(
        started
            .words()
            .unwrap()
            .starts_with("Started from the summaries of 13 documents (13 sentences) and ")
    );
    assert_eq!(
        crate::work::not_yet_mapped(&store, &crate::modules::Modules::carried()).expect("caveat"),
        None,
        "a finished map adds no caveat"
    );

    // S126: with no host serving the model measured for choosing, nothing is read whole, and it says so.
    let q = "Who decided to postpone the opening?";
    let none = app
        .read_whole(
            &crate::Levers::default(),
            &store,
            &entry.id,
            q,
            &routes,
            1_000_000,
        )
        .await
        .expect("whole");
    assert!(none.docs.is_empty());
    assert_eq!(
        none.note,
        Some(format!(
            "No document was read whole: {}.",
            crate::NO_DECISION_MODEL
        ))
    );
    // With it there, the documents it scores over the line are read whole, passage by passage.
    let d1 = system_one_host(
        "pplx-decider-flash:4b",
        serde_json::json!({"read": {"type": "noul", "noul": 0.6}}),
    )
    .await;
    app.add_host(&d1.url(), false, |_| {})
        .await
        .expect("d1 host");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let whole = app
        .read_whole(
            &crate::Levers::default(),
            &store,
            &entry.id,
            q,
            &routes,
            1_000_000,
        )
        .await
        .expect("whole");
    assert_eq!(whole.docs.len(), crate::work::WHOLE_MAX);
    let passages = app
        .fused_passages(&crate::Levers::default(), &store, &[], q, 5)
        .expect("search");
    let (material, started) = app
        .ask_material(
            &crate::Levers::default(),
            &store,
            &[],
            "",
            &whole,
            &passages,
        )
        .expect("material");
    assert_eq!(started.whole.len(), crate::work::WHOLE_MAX);
    let first = &started.whole[0];
    let doc = &whole.docs[0].0;
    let chunks = cc_ingest::chunks(&store, doc).expect("chunks");
    let read: Vec<&cc_core::Material> = material
        .iter()
        .filter(|m| m.text.ends_with(&format!("({first}, read whole)")))
        .collect();
    assert_eq!(read.len(), chunks.len(), "every passage of the document");
    assert!(
        started.words().unwrap().contains(&format!(
            "Read whole, as System One chose for the question: {first}, "
        )),
        "{:?}",
        started.words()
    );
    let sent = d1
        .requests()
        .into_iter()
        .find(|r| r.path == "/v1/systemone")
        .expect("System One was asked")
        .json();
    assert_eq!(sent["model"], "pplx-decider-flash:4b");
    assert_eq!(
        sent["questions"]["read"]["instructions"],
        "Does this document hold what the question asks for?"
    );
    assert!(
        sent["state"]
            .as_str()
            .unwrap()
            .starts_with(&format!("Question: {q}\n\nDocument: ")),
        "{}",
        sent["state"]
    );

    // S097: with System One's choice of documents to read whole off, none is and System One is not asked;
    // with the summaries off, the question starts with no summary (here, the graph naming nothing of the
    // question, from search's passages alone); and "How this answer was made" names what was switched off
    // once, at its end.
    let levers = crate::Levers {
        summaries: false,
        read_whole: false,
        ..crate::Levers::default()
    };
    let asked = |s: &StubServer| {
        s.requests()
            .iter()
            .filter(|r| r.path == "/v1/systemone")
            .count()
    };
    let before = asked(&d1);
    let off = app
        .read_whole(&levers, &store, &entry.id, q, &routes, 1_000_000)
        .await
        .expect("whole");
    assert!(off.docs.is_empty());
    assert_eq!(off.note, None, "the switched-off line says it");
    assert_eq!(asked(&d1), before, "System One was not asked");
    let (material, mut started) = app
        .ask_material(&levers, &store, &[], q, &off, &passages)
        .expect("material");
    assert!(
        material.iter().all(|m| !m.text.contains("(summary of ")),
        "no summary is given"
    );
    assert_eq!(
        (started.folders, started.summaries, started.sentences),
        (0, 0, 0)
    );
    assert_eq!(material.len(), passages.len());
    started.switched_off = levers.off_words();
    assert_eq!(
        started.words().expect("said"),
        format!(
            "Started from {} passages search found for the question. Switched off for this run: the summaries and System One's choice of documents to read whole.",
            passages.len()
        )
    );
}

/// S313: a document whose file is gone answers nothing (ADR 0073): once the folder is mapped again,
/// neither its summary nor a folder's sentence resting on it starts a question, and System One is not
/// asked whether to read it whole. Its text is kept, so a passage of it already cited still opens.
#[tokio::test(flavor = "current_thread")]
async fn a_document_whose_file_is_gone_starts_no_question_by_its_summary_or_whole() {
    const FOLDER_SENTENCES: usize = 8;
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-material-gone").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let folder = demo_in(&t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"It is part of the demo.","quote":"the"}]}"#,
        ));
    }
    // The whole project's summary: one sentence on each of the first eight documents' summary
    // sentences, by path, the most its schema allows; the fourth is the one whose file goes.
    let sentences: Vec<serde_json::Value> = (1..=FOLDER_SENTENCES)
        .map(|i| serde_json::json!({"text": format!("Point {i}."), "rests_on": [format!("S{i}")]}))
        .collect();
    stub.script_chat(ChatScript::answer(
        &serde_json::json!({ "sentences": sentences }).to_string(),
    ));
    app.extract(&entry, &routes, |_| {})
        .await
        .expect("extracted");
    let d1 = system_one_host(
        "pplx-decider-flash:4b",
        serde_json::json!({"read": {"type": "noul", "noul": 0.6}}),
    )
    .await;
    app.add_host(&d1.url(), false, |_| {})
        .await
        .expect("d1 host");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let gone_path = "04-harbour-cafe-notice.txt";
    let gone = cc_ingest::documents(&store)
        .expect("documents")
        .into_iter()
        .find(|d| d.path == gone_path)
        .expect("listed")
        .id;
    let q = "Who decided to postpone the opening?";
    let of_gone = format!("span:{gone}:");
    let states = |s: &StubServer| -> Vec<String> {
        s.requests()
            .into_iter()
            .filter(|r| r.path == "/v1/systemone")
            .map(|r| r.json()["state"].as_str().unwrap_or_default().to_string())
            .collect()
    };
    let start = |whole: &crate::work::ReadWhole| {
        app.ask_material(&crate::Levers::default(), &store, &[], q, whole, &[])
            .expect("material")
    };

    // While its file is there, its summary and the project's sentence on it start a question, and
    // System One is asked whether to read it whole.
    let whole = app
        .read_whole(
            &crate::Levers::default(),
            &store,
            &entry.id,
            q,
            &routes,
            1_000_000,
        )
        .await
        .expect("whole");
    let (material, started) = start(&whole);
    assert!(started.project, "the project's summary is kept");
    let from_gone: Vec<&str> = material
        .iter()
        .filter(|m| m.key.starts_with(&of_gone))
        .map(|m| m.text.as_str())
        .collect();
    assert!(
        from_gone
            .iter()
            .any(|t| t.starts_with("It is part of the demo. (summary of "))
            && from_gone
                .iter()
                .any(|t| t.contains("(summary of the whole project)")),
        "{from_gone:?}"
    );
    let named = format!("Document: {gone_path}\n");
    assert!(states(&d1).iter().any(|s| s.contains(&named)));

    // Its file gone and the folder mapped again: nothing of it starts a question, and System One is
    // not asked about it; the other documents still start one.
    std::fs::remove_file(folder.join(gone_path)).expect("removed");
    app.map(&entry, |_| {}).expect("mapped again");
    // No reply kept from the first asking, so each document System One scores is asked about again.
    app.cache().clear(None).expect("no reply kept");
    app.cache()
        .clear(Some(&entry.id))
        .expect("none kept for it");
    let asked = states(&d1).len();
    let whole = app
        .read_whole(
            &crate::Levers::default(),
            &store,
            &entry.id,
            q,
            &routes,
            1_000_000,
        )
        .await
        .expect("whole");
    let after = states(&d1);
    assert_eq!(
        after.len() - asked,
        DEMO_DOCS - 1,
        "each document there is asked about"
    );
    assert!(
        after[asked..].iter().all(|s| !s.contains(&named)),
        "System One is not asked about a document whose file is gone"
    );
    assert!(whole.docs.iter().all(|(d, _, _)| *d != gone));
    let (material, started) = start(&whole);
    let from_gone: Vec<&str> = material
        .iter()
        .filter(|m| m.key.starts_with(&of_gone))
        .map(|m| m.text.as_str())
        .collect();
    assert!(from_gone.is_empty(), "{from_gone:?}");
    assert_eq!(
        (started.summaries, started.sentences),
        (DEMO_DOCS - 1, DEMO_DOCS - 1)
    );
    assert_eq!(
        material
            .iter()
            .filter(|m| m.text.contains("(summary of the whole project)"))
            .count(),
        FOLDER_SENTENCES - 1,
        "the project's other sentences still start it"
    );
    // Its text is kept, so a passage of it a turn already cites still opens.
    assert!(!cc_ingest::chunks(&store, &gone).expect("chunks").is_empty());
    assert!(cc_ingest::parsed(&store, &gone).expect("parsed").is_some());
}

/// S313: a folder's summary none of whose sentences is given, each resting on a document whose file is
/// gone, is not named in what the question started from.
#[tokio::test(flavor = "current_thread")]
async fn a_folder_summary_none_of_whose_sentences_is_given_is_not_named_as_started_from() {
    let t = TempDir::new("app-folder-not-given").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = demo_in(&t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    let gone_path = "04-harbour-cafe-notice.txt";
    let summary = async |_s: &str, _u: &str, _x: &serde_json::Value| {
        Ok::<_, cc_catalogue::Entry>(
            r#"{"sentences":[{"text":"It is part of the demo.","quote":"the"}]}"#.to_string(),
        )
    };
    for d in cc_ingest::documents(&store).expect("documents") {
        cc_extract::summarise_document(&store, &d.id, &summary)
            .await
            .expect("summarised");
    }
    // The whole project's summary rests only on the summary sentence of the document whose file goes.
    let on_gone = async |_s: &str, user: &str, _x: &serde_json::Value| {
        let n = user
            .lines()
            .find(|l| l.contains(gone_path))
            .and_then(|l| l.split_whitespace().next())
            .expect("listed");
        Ok::<_, cc_catalogue::Entry>(
            serde_json::json!({"sentences": [{"text": "The notice.", "rests_on": [n]}]})
                .to_string(),
        )
    };
    cc_extract::summarise_folders(&store, &on_gone)
        .await
        .expect("folders");
    let start = || {
        app.ask_material(
            &crate::Levers::default(),
            &store,
            &[],
            "What does the notice say?",
            &crate::work::ReadWhole::default(),
            &[],
        )
        .expect("material")
        .1
    };
    assert!(start().project, "given while its file is there");

    std::fs::remove_file(folder.join(gone_path)).expect("removed");
    app.map(&entry, |_| {}).expect("mapped again");
    let started = start();
    assert_eq!((started.project, started.folders), (false, 0));
    let words = started.words().expect("said");
    assert!(!words.contains("the whole project"), "{words}");
}

/// S313: when the whole project's summary is not given but a subfolder's is, what the question started
/// from names that folder's summary, not the whole project's.
#[tokio::test(flavor = "current_thread")]
async fn a_subfolder_summary_given_without_the_whole_projects_is_not_called_the_whole_projects() {
    let t = TempDir::new("app-subfolder-given").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = demo_in(&t, "folder");
    std::fs::create_dir_all(folder.join("sub")).expect("sub");
    std::fs::write(folder.join("sub/note.txt"), "Write the note today.").expect("note");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    let gone_path = "04-harbour-cafe-notice.txt";
    let summary = async |_s: &str, _u: &str, _x: &serde_json::Value| {
        Ok::<_, cc_catalogue::Entry>(
            r#"{"sentences":[{"text":"It is part of the demo.","quote":"the"}]}"#.to_string(),
        )
    };
    for d in cc_ingest::documents(&store).expect("documents") {
        cc_extract::summarise_document(&store, &d.id, &summary)
            .await
            .expect("summarised");
    }
    // The whole project's summary rests only on the document whose file goes; the subfolder's does not.
    let call = async |_s: &str, user: &str, _x: &serde_json::Value| {
        let n = match user.contains("the whole project") {
            true => user
                .lines()
                .find(|l| l.contains(gone_path))
                .and_then(|l| l.split_whitespace().next())
                .expect("listed")
                .to_string(),
            false => "S1".to_string(),
        };
        Ok::<_, cc_catalogue::Entry>(
            serde_json::json!({"sentences": [{"text": "A point.", "rests_on": [n]}]}).to_string(),
        )
    };
    cc_extract::summarise_folders(&store, &call)
        .await
        .expect("folders");
    let start = || {
        app.ask_material(
            &crate::Levers::default(),
            &store,
            &[],
            "What does the note say?",
            &crate::work::ReadWhole::default(),
            &[],
        )
        .expect("material")
    };
    let given = |m: &[cc_core::Material], whose: &str| {
        m.iter()
            .any(|m| m.text.contains(&format!("(summary of {whose})")))
    };
    let (material, started) = start();
    assert!(given(&material, "the whole project") && given(&material, "the folder sub"));
    let words = started.words().expect("said");
    assert!(
        words.starts_with("Started from the summaries of the whole project and 1 folder, "),
        "{words}"
    );

    std::fs::remove_file(folder.join(gone_path)).expect("removed");
    app.map(&entry, |_| {}).expect("mapped again");
    let (material, started) = start();
    assert!(!given(&material, "the whole project") && given(&material, "the folder sub"));
    let words = started.words().expect("said");
    assert!(
        words.starts_with("Started from the summary of 1 folder, "),
        "{words}"
    );
    let said = |project: bool, folders: usize| {
        crate::work::StartedFrom {
            project,
            folders,
            passages: 1,
            ..Default::default()
        }
        .words()
        .expect("said")
    };
    assert_eq!(
        said(true, 0),
        "Started from the whole project's summary, 1 passage search found for the question."
    );
    assert_eq!(
        said(true, 2),
        "Started from the summaries of the whole project and 2 folders, 1 passage search found for the question."
    );
    assert_eq!(
        said(false, 2),
        "Started from the summaries of 2 folders, 1 passage search found for the question."
    );
}

/// S306: once a document's file is gone and its folder mapped again, the graph quotes nothing from it
/// before the next extraction takes its evidence back, in the project asked or in one it draws on.
#[test]
fn a_document_whose_file_is_gone_gives_no_graph_quote_here_or_in_a_project_drawn_on() {
    let t = TempDir::new("app-graph-gone").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let (here, there) = (demo_in(&t, "reply"), demo_in(&t, "company"));
    let reply = app.new_project("Harbour reply", &here).expect("made");
    let company = app
        .new_project_as("Company project", &there, crate::Sharing::Private)
        .expect("made");
    let entries = app.projects().expect("list");
    let entry = |id: &str| entries.iter().find(|p| p.id == id).expect("listed").clone();
    let (reply, company) = (entry(&reply.id), entry(&company.id));
    app.draw_on(&reply.id, &company.id).expect("added");
    let gone_path = "04-harbour-cafe-notice.txt";
    let gone = cc_ingest::doc_id(gone_path);
    // In each, the one thing the question names rests only on the document whose file goes.
    for p in [&reply, &company] {
        app.map(p, |_| {}).expect("mapped");
        let store = app.open_project(&p.id).expect("store");
        Graph::new(&store)
            .expect("graph")
            .add_node(
                NewNode::new("PERSON", "Zephyrine Quillfeather").with_evidence(NewEvidence {
                    doc_id: gone.clone(),
                    start: 0,
                    end: 10,
                    snippet: "the notice".into(),
                }),
            )
            .expect("node");
    }
    let quoted = || -> Vec<String> {
        let (files, _) = app.drawn_files(&reply.id).expect("opened");
        let store = app.open_project(&reply.id).expect("store");
        let (material, _) = app
            .ask_material(
                &crate::Levers::default(),
                &store,
                &crate::work::drawn_of(&files),
                "What did Zephyrine Quillfeather decide?",
                &crate::work::ReadWhole::default(),
                &[],
            )
            .expect("material");
        material
            .into_iter()
            .filter(|m| m.text.contains("\"the notice\""))
            .map(|m| m.key)
            .collect()
    };
    let drawn_key = cc_ingest::qualify(&company.id, &gone);
    let both = quoted();
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(both.iter().any(|k| k.contains(&drawn_key)), "{both:?}");

    for (p, folder) in [(&reply, &here), (&company, &there)] {
        std::fs::remove_file(folder.join(gone_path)).expect("removed");
        app.map(p, |_| {}).expect("mapped again");
    }
    let after = quoted();
    assert!(after.is_empty(), "{after:?}");
}

// ---- S136 System One reorders search ----

fn hit(id: &str) -> cc_ingest::ChunkHit {
    cc_ingest::ChunkHit {
        chunk: cc_ingest::Chunk {
            id: id.into(),
            doc_id: "d".into(),
            start: 0,
            end: 1,
            text: format!("passage {id}"),
            heading: None,
        },
        snippet: String::new(),
        rank: 0.0,
    }
}

#[test]
fn search_is_reordered_by_system_one_s_scores_and_the_rest_keep_their_order() {
    let ids = |h: Vec<cc_ingest::ChunkHit>| h.into_iter().map(|h| h.chunk.id).collect::<Vec<_>>();
    let hits = vec![hit("a"), hit("b"), hit("c"), hit("d")];
    assert_eq!(
        ids(crate::work::by_scores(hits.clone(), &[0.1, 0.9, 0.5])),
        ["b", "c", "a", "d"]
    );
    assert_eq!(
        ids(crate::work::by_scores(hits.clone(), &[0.5, 0.5])),
        ["a", "b", "c", "d"],
        "equal scores keep search's order"
    );
    assert_eq!(
        ids(cc_tools::ordered(hits, &["c".into(), "a".into()])),
        ["c", "a", "b", "d"]
    );
    let mut started = crate::work::StartedFrom {
        passages: 5,
        reranked: true,
        ..Default::default()
    };
    assert_eq!(
        started.words().as_deref(),
        Some("Started from 5 passages search found for the question, reordered by System One.")
    );
    started.reranked = false;
    started.rerank_note = Some("Search's own order: why.".into());
    assert_eq!(
        started.words().as_deref(),
        Some("Started from 5 passages search found for the question. Search's own order: why.")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn without_system_one_search_keeps_its_own_order_and_says_why() {
    let hits = vec![hit("a"), hit("b")];
    let (out, note) = crate::work::rerank(None, "q", hits).await;
    assert_eq!(out.len(), 2);
    assert_eq!(
        note,
        Some(format!("Search's own order: {}.", crate::NO_DECISION_MODEL))
    );
    // A System One that answers every passage reorders them, and is asked the measured question.
    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        serde_json::json!({"answers": {"type": "noul", "noul": 0.7}}),
    )
    .await;
    let client = cc_models::OllamaClient::new(
        cc_egress::Gateway::new(
            cc_egress::EgressConfig {
                model_hosts: vec![cc_egress::HostPort::from_url(&s1.url()).unwrap()],
                ..cc_egress::EgressConfig::default()
            },
            cc_egress::OutboundLog::memory().0,
        )
        .unwrap(),
        cc_models::HostConfig {
            id: "s1".into(),
            base_url: s1.url(),
            trusted_for_private: true,
            api_key: None,
        },
    );
    let model = cc_models::OllamaSystemOne::new(client, "pplx-decider-flash:4b");
    let (out, note) = crate::work::rerank(Some(&model), "Who?", vec![hit("a"), hit("b")]).await;
    assert_eq!((out.len(), note), (2, None));
    // Each passage is asked about at once, so the requests arrive in either order: passage a's is found.
    let sent = s1
        .requests()
        .into_iter()
        .filter(|r| r.path == "/v1/systemone")
        .map(|r| r.json())
        .find(|j| j["state"] == "Question: Who?\n\nPassage:\npassage a")
        .expect("asked about passage a");
    assert_eq!(
        sent["questions"]["answers"]["instructions"],
        crate::work::RERANK_QUESTION
    );

    // S097: with System One's reordering off, search's own order stands and System One is not asked;
    // "How this answer was made" says it once, in the run's switched-off line.
    let before = s1.requests().len();
    let off = crate::Levers {
        rerank: false,
        ..crate::Levers::default()
    };
    let (out, note) =
        crate::work::rerank_as(&off, Some(&model), "Who?", vec![hit("b"), hit("a")]).await;
    let ids: Vec<String> = out.into_iter().map(|h| h.chunk.id).collect();
    assert_eq!(ids, [hit("b").chunk.id, hit("a").chunk.id]);
    assert_eq!(note, None, "the switched-off line says it");
    assert_eq!(s1.requests().len(), before, "System One was not asked");
    let started = crate::work::StartedFrom {
        passages: 2,
        reranked: false,
        rerank_note: note,
        switched_off: off.off_words(),
        ..Default::default()
    };
    assert_eq!(
        started.words().as_deref(),
        Some(
            "Started from 2 passages search found for the question. Switched off for this run: System One's reordering of search."
        )
    );
    let (_, note) = crate::work::rerank_as(
        &crate::Levers::default(),
        Some(&model),
        "Who?",
        vec![hit("a")],
    )
    .await;
    assert_eq!(note, None, "on, it reorders as before");
}

// ---- S038 a support check per fact ----

/// Two claims over "A is 15. B is 19.": the first states it, the second has the wrong figure.
fn two_claims() -> AnswerReport {
    let cite = |n: usize, start: usize, end: usize| crate::Citation {
        number: n,
        handle: String::new(),
        doc_id: "d".into(),
        document: "d.md".into(),
        start,
        end,
        snippet: String::new(),
        place: None,
    };
    AnswerReport {
        coverage: Vec::new(),
        settings: None,
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        harness: None,
        run: "ask-1".into(),
        question: "What are A and B?".into(),
        claims: vec![
            crate::CitedClaim {
                text: "A is 15.".into(),
                citations: vec![cite(1, 0, 8)],
                support: None,
                open: None,
                references: Vec::new(),
            },
            crate::CitedClaim {
                text: "B is 17.".into(),
                citations: vec![cite(2, 9, 17)],
                support: None,
                open: None,
                references: Vec::new(),
            },
        ],
        caveats: vec![],
        verified: true,
        supported: 2,
        unsupported: 0,
        verdict: String::new(),
        warnings: vec![],
        reading: String::new(),
        routing: None,
        support: None,
    }
}

async fn checker_app(t: &TempDir) -> (App, StubServer) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    (app, stub)
}

const STATED: &str = r#"{"stated":true,"why":"The passage says so."}"#;

#[tokio::test(flavor = "current_thread")]
async fn a_claim_its_sources_do_not_state_is_corrected_once_and_checked_again() {
    let t = TempDir::new("app-support").expect("temp");
    let (app, stub) = checker_app(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let text_of = |_: &str| Some("A is 15. B is 19.".chars().collect::<Vec<char>>());
    // The first fact goes to the checker; the second fails the figure check with no call.
    stub.script_chat(ChatScript::answer(STATED));
    // The correction writes its citation into its words; the claim keeps its words only.
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"text":"B is 19. [2]","withdraw":false}]}"#,
    ));
    stub.script_chat(ChatScript::answer(STATED));
    let mut report = two_claims();
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::from_routes(&routes, "p"),
        &text_of,
        &|_| Vec::new(),
    )
    .await
    .expect("checked");
    assert_eq!(report.claims[1].text, "B is 19.");
    assert!(report.claims.iter().all(|c| c.support.is_none()));
    let s = report.support.expect("the check ran");
    assert_eq!(
        (
            s.claims,
            s.stated,
            s.repaired,
            s.marked,
            s.withdrawn,
            s.facts
        ),
        (2, 2, 1, 0, 0, 2)
    );
    assert_eq!(
        s.words(),
        "Checked fact by fact against their sources: 2 of 2 claims stated (1 after a correction)."
    );
    let repair = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| r.json())
        .find(|j| {
            j["messages"][0]["content"]
                .as_str()
                .is_some_and(|s| s.starts_with("You correct claims"))
        })
        .expect("the answering model was asked to correct it");
    let asked = repair["messages"][1]["content"].as_str().unwrap();
    // Numbered by place in the list of failing claims, as the model numbers its answer.
    assert!(asked.contains("Claim 1: B is 17."), "{asked}");
    assert!(
        asked.contains("- B is 17. (17 is not in its sources)"),
        "{asked}"
    );
    assert!(asked.contains("[2] B is 19."), "{asked}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_claim_still_not_stated_is_marked_and_a_withdrawn_one_becomes_a_caveat() {
    let t = TempDir::new("app-support-mark").expect("temp");
    let (app, stub) = checker_app(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let text_of = |_: &str| Some("A is 15. B is 19.".chars().collect::<Vec<char>>());
    stub.script_chat(ChatScript::answer(STATED));
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"text":"B is 18.","withdraw":false}]}"#,
    ));
    let mut report = two_claims();
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::from_routes(&routes, "p"),
        &text_of,
        &|_| Vec::new(),
    )
    .await
    .expect("checked");
    assert_eq!(
        report.claims[1].support.as_deref(),
        Some("Not stated by its sources: \"B is 18.\": 18 is not in its sources.")
    );
    assert_eq!(
        report.support.as_ref().map(|s| (s.stated, s.marked)),
        Some((1, 1))
    );

    stub.script_chat(ChatScript::answer(STATED));
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"text":"","withdraw":true}]}"#,
    ));
    let mut report = two_claims();
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::from_routes(&routes, "p"),
        &text_of,
        &|_| Vec::new(),
    )
    .await
    .expect("checked");
    assert_eq!(report.claims.len(), 1);
    assert_eq!(
        report.caveats,
        ["Withdrawn when checked against its sources, which did not state it: B is 17."]
    );
    let s = report.support.expect("ran");
    assert_eq!((s.claims, s.stated, s.withdrawn), (2, 1, 1));
    assert!(s.ran());

    // With no model for the checker role, nothing is checked, and it says so.
    let mut report = two_claims();
    crate::support::check_answer(&mut report, None, &text_of, &|_| Vec::new())
        .await
        .expect("checked");
    assert!(report.support.as_ref().is_some_and(|s| !s.ran()));
    assert_eq!(
        report.support.map(|s| s.words()).as_deref(),
        Some("Not checked fact by fact: there is no model for the checker role.")
    );
}

/// S318: a chat turn is kept as the window shows it once its claims are checked: a claim withdrawn by the
/// check is a caveat in the kept turn and in the history the next turn is given, a claim marked keeps its
/// mark there, and the chat's search finds the turn by its words as they now are.
#[tokio::test(flavor = "current_thread")]
async fn a_chat_turn_is_kept_as_checked_and_the_next_turn_is_given_it_so() {
    use harness_page::{ANSWER, PLAN, demo};
    let t = TempDir::new("app-support-history").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    // Each claim is one short sentence, checked as the fact it is (S441), and gives a figure its
    // sources do not hold, so no fact goes to the checker; the correction withdraws the first and
    // leaves the second, which stays marked.
    let answer = ANSWER
        .replace(
            "decided the opening date.",
            "decided the opening date 4417 times.",
        )
        .replace("hers to set.", "hers to set 5113 times.");
    for reply in [PLAN, answer.as_str(), answer.as_str()] {
        stub.script_chat(ChatScript::answer(reply));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"text":"","withdraw":true}]}"#,
    ));
    let (asked, turn) = app
        .ask_in_chat(
            &entry,
            QUESTION_S318,
            &routes,
            None,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let shown = asked.answer.expect("a delivery");
    let withdrawn = "Withdrawn when checked against its sources, which did not state it: Helen Okafor decided the opening date 4417 times.";
    assert_eq!(
        shown
            .claims
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>(),
        ["The opening date was hers to set 5113 times."],
        "the window shows the claim left"
    );
    assert!(shown.caveats.iter().any(|c| c == withdrawn), "{shown:?}");
    let mark = shown.claims[0].support.clone().expect("marked");

    let chat = app.chat(&entry).expect("chat");
    let kept = &chat.chat.turn(turn).expect("kept").turn;
    assert_eq!(
        kept.claims
            .iter()
            .map(|c| (c.text.clone(), c.cites.len()))
            .collect::<Vec<_>>(),
        [(
            format!("The opening date was hers to set 5113 times. ({mark})"),
            1
        )],
        "the kept turn holds the claim left, marked, with its own citation"
    );
    assert!(kept.caveats.iter().any(|c| c == withdrawn), "{kept:?}");
    let history = chat.chat.history(Some(turn));
    assert_eq!(
        history.turns.last(),
        Some(kept),
        "the next turn is given it"
    );
    let found = app
        .search_chats("Withdrawn", crate::ChatScope::Project(&entry.id), None)
        .expect("searched");
    assert_eq!(
        found.hits.iter().map(|h| h.turn).collect::<Vec<_>>(),
        [Some(turn)],
        "the chat's index has the turn as it now is"
    );
}

const QUESTION_S318: &str = "Who decided the opening date?";

/// S318: a turn whose copy in the chat does not hold the claims its checked answer shows is left as it
/// was and not kept again, and the answer says its copy could not be updated with the check, as it
/// says when keeping it again fails.
#[test]
fn a_turn_whose_copy_does_not_match_its_checked_answer_says_so() {
    let claim = |text: &str| cc_core::Claim {
        text: text.into(),
        cites: Vec::new(),
    };
    let turn = cc_core::PastTurn {
        task: QUESTION_S318.into(),
        claims: vec![claim("One."), claim("Two.")],
        caveats: Vec::new(),
        bound_to: None,
    };
    let mut t = cc_core::ChatTurn {
        id: 1,
        parent: None,
        turn: turn.clone(),
        book: Vec::new(),
        shown: Vec::new(),
        summary: None,
    };
    let shown = [crate::CitedClaim {
        text: "One.".into(),
        citations: Vec::new(),
        support: Some("Not stated by its sources.".into()),
        open: None,
        references: Vec::new(),
    }];
    let said = crate::work::keep_checked(&mut t, &[], &shown, &[], |_| {
        panic!("a copy that does not match is not kept again")
    });
    let said = said.expect("it says the copy was not updated");
    assert!(
        said.starts_with("This turn's copy in the chat could not be updated with the check"),
        "{said}"
    );
    assert_eq!(t.turn, turn, "the copy is left as it was");
}

/// S314: a reference not verified (S083) is marked in the chat turn kept as it is in the window: beside
/// its claim, and as a caveat for one a caveat gives, so the next turn is not given it as verified.
#[tokio::test(flavor = "current_thread")]
async fn a_reference_not_verified_is_marked_in_the_kept_turn_and_the_next_turns_history() {
    use harness_page::{PLAN, demo};
    let t = TempDir::new("app-references-history").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    let answer = r#"{"step":"final_answer","claims":[
  {"text":"Helen Okafor decided the opening date, as Tarn et al. (2019) describe.","cites":["E1","E1"]},
  {"text":"The opening date was hers to set.","cites":["E1"]}],"caveats":["Voss et al. (2021) was not among the files."]}"#;
    for reply in [PLAN, answer, answer] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let (asked, turn) = app
        .ask_in_chat(
            &entry,
            QUESTION_S318,
            &routes,
            None,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let shown = asked.answer.expect("a delivery");
    let mark =
        "Reference not verified: \"Tarn et al. (2019)\": it gives no title or DOI to look up.";
    let in_caveat =
        "Reference not verified: \"Voss et al. (2021)\": it gives no title or DOI to look up.";
    assert_eq!(shown.claims[0].references, [mark], "{shown:#?}");
    assert!(shown.caveats.iter().any(|c| c == in_caveat), "{shown:?}");

    let chat = app.chat(&entry).expect("chat");
    let kept = &chat.chat.turn(turn).expect("kept").turn;
    assert!(
        kept.claims[0].text.contains(mark),
        "the kept turn's claim carries its reference's mark: {kept:?}"
    );
    assert!(
        !kept.claims[1].text.contains("Reference not verified"),
        "{kept:?}"
    );
    assert!(
        kept.caveats.iter().any(|c| c == in_caveat),
        "the kept turn's caveats carry the caveat's reference's mark: {kept:?}"
    );
    let history = chat.chat.history(Some(turn));
    assert_eq!(
        history.turns.last(),
        Some(kept),
        "the next turn is given it"
    );
}

/// S242: a check of one fact is held to what its answer needs; one that fails or runs past it leaves that
/// fact not checked, its claim marked so and never as stated, and the other facts are checked as ever.
#[tokio::test(flavor = "current_thread")]
async fn a_fact_whose_check_fails_is_marked_not_checked_and_the_rest_go_on() {
    let t = TempDir::new("app-support-unchecked").expect("temp");
    let (app, stub) = checker_app(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let text_of = |_: &str| Some("A is 15. B is 17.".chars().collect::<Vec<char>>());
    stub.script_chat(ChatScript::answer(STATED));
    stub.script_chat(ChatScript::error(400, "the reply ran past its limit"));
    let mut report = two_claims();
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::from_routes(&routes, "p"),
        &text_of,
        &|_| Vec::new(),
    )
    .await
    .expect("checked");
    assert!(report.claims[0].support.is_none());
    assert_eq!(
        report.claims[1].open.as_deref(),
        Some("Not checked against its sources: the check of \"B is 17.\" could not be made.")
    );
    let s = report.support.expect("ran");
    assert_eq!((s.claims, s.stated, s.unchecked, s.marked), (2, 1, 1, 0));
    assert_eq!(
        s.words(),
        "Checked fact by fact against their sources: 1 of 2 claims stated, 1 with a fact that could not be checked."
    );
    // Each fact's check asks for no more than its answer needs.
    let checks: Vec<serde_json::Value> = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| r.json())
        .filter(|j| {
            j["messages"][0]["content"]
                .as_str()
                .is_some_and(|s| s.starts_with("You check whether passages state a fact"))
        })
        .collect();
    assert_eq!(checks.len(), 2);
    for c in &checks {
        assert_eq!(
            c["options"]["num_predict"],
            crate::support::FACT_REPLY_TOKENS
        );
        assert_eq!(c["format"]["properties"]["why"]["maxLength"], 300);
    }
}

/// S243: the one correction may write only so much, fitted to the claims it is given; whether it thinks
/// is a lever, on by default; one that is stopped or fails leaves its claims marked as not stated, the
/// check says the claims were not corrected, and the answer is still delivered.
#[tokio::test(flavor = "current_thread")]
async fn the_one_correction_is_capped_and_one_that_is_stopped_leaves_its_claims_marked() {
    use crate::support::{REPAIR_MARGIN_TOKENS, REPAIR_THINKING_TOKENS, repair_reply_tokens};
    // The cap: the claims' words over again, doubled, and the margin; thinking doubles it, from a floor.
    let claim = "B is 17.";
    assert_eq!(
        repair_reply_tokens(&[claim], false),
        2 * 2 + REPAIR_MARGIN_TOKENS
    );
    assert_eq!(
        repair_reply_tokens(&[claim], true),
        2 * 2 + REPAIR_MARGIN_TOKENS + REPAIR_THINKING_TOKENS
    );
    let long = "x".repeat(3000);
    assert_eq!(
        repair_reply_tokens(&[&long, &long], false),
        4000 + REPAIR_MARGIN_TOKENS
    );
    assert_eq!(
        repair_reply_tokens(&[&long, &long], true),
        2 * (4000 + REPAIR_MARGIN_TOKENS)
    );

    let t = TempDir::new("app-support-capped").expect("temp");
    let (app, stub) = checker_app(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let text_of = |_: &str| Some("A is 15. B is 19.".chars().collect::<Vec<char>>());
    let corrections = |stub: &StubServer| -> Vec<serde_json::Value> {
        stub.requests()
            .into_iter()
            .filter(|r| r.path == "/api/chat")
            .map(|r| r.json())
            .filter(|j| {
                j["messages"][0]["content"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("You correct claims that say more"))
            })
            .collect()
    };
    // The lever on, as it is by default: the request is held to the cap its thinking gives it.
    stub.script_chat(ChatScript::answer(STATED));
    stub.script_chat(ChatScript::error(400, "the reply ran past its limit"));
    let mut report = two_claims();
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::with_levers(&routes, "p", &crate::Levers::default()),
        &text_of,
        &|_| Vec::new(),
    )
    .await
    .expect("checked, and the answer still delivered");
    // Stopped: the claim stays, marked as not stated, and the check says it was not corrected.
    assert_eq!(report.claims.len(), 2);
    assert!(report.claims[0].support.is_none());
    assert!(
        report.claims[1]
            .support
            .as_deref()
            .is_some_and(|w| w.starts_with("Not stated by its sources")),
        "{:?}",
        report.claims[1].support
    );
    let s = report.support.expect("the check ran");
    assert_eq!(s.marked, 1);
    assert!(
        s.note
            .as_deref()
            .is_some_and(|n| n.starts_with("The failing claims were not corrected (")),
        "{:?}",
        s.note
    );
    let asked = corrections(&stub);
    assert_eq!(asked.len(), 1, "one correction, never asked again");
    let thinks = asked[0]["think"].as_bool().unwrap_or(false);
    let failing = report.claims[1].text.clone();
    assert_eq!(
        asked[0]["options"]["num_predict"],
        repair_reply_tokens(&[&failing], thinks)
    );

    // The lever off: it never thinks, and may write only what the claims need.
    stub.script_chat(ChatScript::answer(STATED));
    stub.script_chat(ChatScript::error(400, "the reply ran past its limit"));
    let off = crate::Levers {
        correction_thinking: false,
        ..crate::Levers::default()
    };
    let mut report = two_claims();
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::with_levers(&routes, "p", &off),
        &text_of,
        &|_| Vec::new(),
    )
    .await
    .expect("checked");
    let asked = corrections(&stub);
    assert_eq!(asked.len(), 2);
    assert_ne!(asked[1]["think"].as_bool(), Some(true));
    assert_eq!(
        asked[1]["options"]["num_predict"],
        repair_reply_tokens(&[&failing], false)
    );
    assert!(
        off.off_words()
            .contains(&"thinking in the support check's correction")
    );
    assert!(crate::Levers::default().off_words().is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn after_a_correction_each_fact_is_checked_against_its_own_claim_s_passages() {
    let t = TempDir::new("app-support-gap").expect("temp");
    let (app, stub) = checker_app(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let text_of = |_: &str| Some("A is 15. B is 19. C is 30.".chars().collect::<Vec<char>>());
    let mut report = two_claims();
    report.claims[0].text = "A is 14.".into();
    report.claims[1].text = "B is 19.".into();
    let mut third = report.claims[1].clone();
    third.text = "C is 31.".into();
    third.citations[0].number = 3;
    (third.citations[0].start, third.citations[0].end) = (18, 26);
    report.claims.push(third);
    // The first and third fail on their figures. Each is corrected in a call of its own (S334), where
    // it is claim 1; the second check lists them as 1 and 2: the model's numbers are places in the
    // list it was given, never the claims' own.
    stub.script_chat(ChatScript::answer(STATED));
    let before = stub.requests().len();
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"text":"A is 15.","withdraw":false}]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"text":"C is 30.","withdraw":false}]}"#,
    ));
    stub.script_chat(ChatScript::answer(STATED));
    stub.script_chat(ChatScript::answer(STATED));
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::from_routes(&routes, "p"),
        &text_of,
        &|_| Vec::new(),
    )
    .await
    .expect("checked");
    let texts: Vec<&str> = report.claims.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["A is 15.", "B is 19.", "C is 30."]);
    // Two corrections were asked for, each of one claim alone.
    let corrections: Vec<String> = stub.requests()[before..]
        .iter()
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .filter(|b| b.contains("You correct claims"))
        .collect();
    assert_eq!(corrections.len(), 2);
    assert!(corrections[0].contains("Claim 1: A is 14.") && !corrections[0].contains("C is 31."));
    assert!(corrections[1].contains("Claim 1: C is 31.") && !corrections[1].contains("A is 14."));
    assert!(corrections.iter().all(|b| !b.contains("Claim 2")));
    assert!(
        report.claims.iter().all(|c| c.support.is_none()),
        "{:?}",
        report.claims.iter().map(|c| &c.support).collect::<Vec<_>>()
    );
    let s = report.support.expect("ran");
    assert_eq!((s.stated, s.repaired, s.marked), (3, 2, 0));
}

/// S334: the corrections go side by side, as many at once as the answering model's host takes.
#[tokio::test(flavor = "current_thread")]
async fn the_failing_claims_are_corrected_side_by_side() {
    let t = TempDir::new("app-support-at-once").expect("temp");
    let (app, stub) = checker_app(&t).await;
    app.person()
        .db()
        .exec(
            "UPDATE model_measure SET abilities = json_set(abilities, '$.parallel_slots', 4)",
            &[],
        )
        .expect("slots");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let text_of = |_: &str| Some("A is 15. B is 19. C is 30.".chars().collect::<Vec<char>>());
    let mut report = two_claims();
    report.claims[0].text = "A is 14.".into();
    report.claims[1].text = "B is 18.".into();
    let mut third = report.claims[1].clone();
    third.text = "C is 31.".into();
    third.citations[0].number = 3;
    (third.citations[0].start, third.citations[0].end) = (18, 26);
    report.claims.push(third);
    // Every claim fails on its figure, which asks no model; then each is withdrawn, so the only calls
    // that can be in flight together are the three corrections.
    for _ in 0..3 {
        stub.script_chat(
            ChatScript::answer(r#"{"claims":[{"n":1,"text":"","withdraw":true}]}"#).delayed(80),
        );
    }
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::from_routes(&routes, "p"),
        &text_of,
        &|_| Vec::new(),
    )
    .await
    .expect("checked");
    let s = report.support.expect("ran");
    assert_eq!((s.withdrawn, s.marked, s.note), (3, 0, None));
    assert_eq!(stub.max_in_flight(), 3, "three corrections at once");
}

/// S334: a correction that fails leaves its own claim marked, with why in the note; the other claims'
/// corrections stand.
#[tokio::test(flavor = "current_thread")]
async fn a_correction_that_fails_leaves_its_own_claim_marked_and_the_others_corrected() {
    let t = TempDir::new("app-support-one-fails").expect("temp");
    let (app, stub) = checker_app(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let text_of = |_: &str| Some("A is 15. B is 19. C is 30.".chars().collect::<Vec<char>>());
    let mut report = two_claims();
    report.claims[0].text = "A is 14.".into();
    report.claims[1].text = "B is 19.".into();
    let mut third = report.claims[1].clone();
    third.text = "C is 31.".into();
    third.citations[0].number = 3;
    (third.citations[0].start, third.citations[0].end) = (18, 26);
    report.claims.push(third);
    stub.script_chat(ChatScript::answer(STATED));
    // The first claim's correction holds no claim; the third claim's is good.
    stub.script_chat(ChatScript::answer(r#"{"claims":[]}"#));
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"text":"C is 30.","withdraw":false}]}"#,
    ));
    stub.script_chat(ChatScript::answer(STATED));
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::from_routes(&routes, "p"),
        &text_of,
        &|_| Vec::new(),
    )
    .await
    .expect("checked");
    let texts: Vec<&str> = report.claims.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["A is 14.", "B is 19.", "C is 30."]);
    assert!(
        report.claims[0]
            .support
            .as_deref()
            .is_some_and(|s| s.starts_with("Not stated by its sources")),
        "{:?}",
        report.claims[0].support
    );
    assert_eq!(report.claims[2].support, None);
    let s = report.support.expect("ran");
    assert_eq!((s.stated, s.repaired, s.marked, s.withdrawn), (2, 1, 1, 0));
    assert_eq!(
        s.note.as_deref(),
        Some("1 of the 2 failing claims was not corrected (the correction held no claim).")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_fact_stated_elsewhere_in_a_cited_document_is_cited_before_any_correction() {
    let t = TempDir::new("app-support-recite").expect("temp");
    let (app, stub) = checker_app(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let text = "A rose. A is 15.";
    let text_of = |_: &str| Some(text.chars().collect::<Vec<char>>());
    let chunk = |id: &str, start: usize, end: usize| cc_ingest::Chunk {
        id: id.into(),
        doc_id: "d".into(),
        start,
        end,
        text: text.chars().skip(start).take(end - start).collect(),
        heading: None,
    };
    let chunks_of = |_: &str| vec![chunk("c1", 0, 7), chunk("c2", 8, 16)];
    let mut report = two_claims();
    report.claims.truncate(1);
    // The claim cites "A rose.", which does not hold its 15; the document's next passage does.
    (
        report.claims[0].citations[0].start,
        report.claims[0].citations[0].end,
    ) = (0, 7);
    stub.script_chat(ChatScript::answer(STATED));
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::from_routes(&routes, "p"),
        &text_of,
        &chunks_of,
    )
    .await
    .expect("checked");
    let c = &report.claims[0];
    assert_eq!(c.text, "A is 15.", "not corrected");
    assert!(c.support.is_none());
    let found = c.citations.last().expect("a citation");
    assert_eq!(
        (found.handle.as_str(), found.number, found.start, found.end),
        (crate::support::FOUND_BY_CHECK, 2, 8, 16)
    );
    let s = report.support.expect("ran");
    assert_eq!((s.stated, s.recited, s.repaired, s.marked), (1, 1, 0, 0));
    assert_eq!(
        s.words(),
        "Checked fact by fact against their sources: 1 of 1 claims stated (1 with a passage the check found in a document it cites)."
    );
    let more = crate::support::SupportReport {
        claims: 10,
        stated: 6,
        recited: 3,
        repaired: 3,
        marked: 4,
        ..Default::default()
    };
    assert_eq!(
        more.words(),
        "Checked fact by fact against their sources: 6 of 10 claims stated (3 with a passage the check found in a document they cite, 3 after a correction), 4 marked as not stated by their sources."
    );
    // Asked to split and to check once: no correction was asked for.
    let chats = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/api/chat")
        .filter(|r| {
            r.json()["messages"][0]["content"]
                .as_str()
                .is_some_and(|s| s.starts_with("You correct claims"))
        })
        .count();
    assert_eq!(chats, 0);
}

#[test]
fn the_split_states_the_facts_under_a_claim_s_advice_never_the_advice() {
    let s = crate::support::SPLIT_SYSTEM;
    assert!(
        s.contains("state the facts its advice rests on, never the advice"),
        "{s}"
    );
    assert!(s.contains("No fact says should, must or needs to"), "{s}");
}

// ---- S139 modules: an organisation's own knowledge ----

#[test]
fn a_module_the_app_carries_brings_its_kinds_ends_and_guidance_to_a_project() {
    let mods = crate::modules::Modules::carried()
        .available()
        .expect("modules");
    let own = mods
        .iter()
        .find(|m| m.kinds.iter().any(|k| k.ends_with(".OFFER")))
        .expect("the own-knowledge module");
    let o = crate::modules::Modules::carried()
        .ontology_with(std::slice::from_ref(&own.name))
        .expect("ontology");
    let offer = format!("{}.OFFER", own.name);
    let sells = format!("{}.SELLS", own.name);
    assert_eq!(o.apex(&offer), Some("OBJECT"));
    assert!(o.allows_edge(&sells));
    assert!(o.allows_ends(&sells, "ORGANISATION", &offer));
    assert!(!o.allows_ends(&sells, "ORGANISATION", "PERSON"));
    assert!(o.guidance().iter().any(|g| g.contains(&sells)));
    assert!(
        !cc_graph::Ontology::base().allows_edge(&sells),
        "only where switched on"
    );

    // A project switches it on and off; an unknown name is refused in words naming the modules.
    let (_t, store) = cc_store::testing::temp_project("modules").expect("project");
    assert!(
        crate::modules::Modules::carried()
            .ontology_of(&store)
            .expect("base")
            .guidance()
            .is_empty()
    );
    crate::modules::Modules::carried()
        .set(&store, &own.name, true)
        .expect("on");
    assert_eq!(
        crate::modules::active(&store).expect("active"),
        std::slice::from_ref(&own.name)
    );
    assert!(
        crate::modules::Modules::carried()
            .ontology_of(&store)
            .expect("with")
            .allows_node(&offer)
    );
    // Its guidance joins extraction's instructions, and so changes extraction's version.
    let with = crate::modules::Modules::carried()
        .ontology_of(&store)
        .expect("with");
    assert!(cc_extract::prompts::system(&with).contains(&sells));
    assert_ne!(
        cc_extract::prompt_version(&with),
        cc_extract::prompt_version(&cc_graph::Ontology::base())
    );
    crate::modules::Modules::carried()
        .set(&store, &own.name, false)
        .expect("off");
    assert!(crate::modules::active(&store).expect("active").is_empty());
    let err = crate::modules::Modules::carried()
        .set(&store, "nothing", true)
        .unwrap_err();
    assert!(
        err.entry().next_step.contains(&own.name),
        "{}",
        err.entry().next_step
    );
}

/// S310: a kind of link that names the base link it refines keeps that relation in the project's
/// ontology, so it joins only what its base link joins, as a kind of thing files under its base's apex.
#[test]
fn a_link_overlay_refining_a_base_link_joins_only_what_its_base_joins() {
    let json = r#"{"id":"ledger","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Ledger","about":"An invented module.","overlays":[{"name":"ledger.PAID","refines":"INVOLVES_AMOUNT","link":{}}]}"#;
    let l = crate::modules::load("ledger", json, &[]).expect("loads");
    let o = crate::modules::ontology_from(&[l], &["ledger".to_string()]).expect("ontology");
    assert!(o.allows_edge("ledger.PAID"));
    assert!(o.allows_ends("ledger.PAID", "PERSON", "AMOUNT"));
    assert!(
        !o.allows_ends("INVOLVES_AMOUNT", "PERSON", "PERSON"),
        "the base link refuses an end that is not an amount"
    );
    assert!(
        !o.allows_ends("ledger.PAID", "PERSON", "PERSON"),
        "a link refining INVOLVES_AMOUNT is held to its base's ends"
    );
}

/// S310: a kind of link whose own ends at one side cannot meet the ends of the base link it refines
/// could join nothing there, so the validator refuses it, naming the link, the side and the base. Ends
/// that meet by kind, by apex or through a kind of the module's own load.
#[test]
fn a_link_overlay_whose_ends_cannot_meet_its_bases_is_refused_naming_both() {
    let module = |overlays: &str| {
        format!(
            r#"{{"id":"ledger","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Ledger","about":"An invented module.","overlays":[{overlays}]}}"#
        )
    };
    for (overlays, side, base) in [
        (
            r#"{"name":"ledger.PAID","refines":"INVOLVES_AMOUNT","link":{"to":["PERSON"]}}"#,
            "to",
            "INVOLVES_AMOUNT",
        ),
        (
            r#"{"name":"ledger.PAID","refines":"DECIDED","link":{"from":["AMOUNT","DATE"]}}"#,
            "from",
            "DECIDED",
        ),
        (
            r#"{"name":"ledger.WHO","refines":"PERSON"},{"name":"ledger.PAID","refines":"INVOLVES_AMOUNT","link":{"to":["ledger.WHO"]}}"#,
            "to",
            "INVOLVES_AMOUNT",
        ),
    ] {
        let words = crate::modules::load("ledger", &module(overlays), &[])
            .err()
            .unwrap_or_else(|| panic!("loaded: {overlays}"))
            .entry()
            .message;
        assert!(
            words.contains(&format!(".link.{side}: ledger.PAID "))
                && words.contains(&format!("its {side} end"))
                && words.contains(base),
            "{words}"
        );
    }
    for overlays in [
        r#"{"name":"ledger.PAID","refines":"INVOLVES_AMOUNT","link":{"to":["AMOUNT"]}}"#,
        r#"{"name":"ledger.PAID","refines":"INVOLVES_AMOUNT","link":{"to":["VALUE"]}}"#,
        r#"{"name":"ledger.SUM","refines":"AMOUNT"},{"name":"ledger.PAID","refines":"INVOLVES_AMOUNT","link":{"to":["ledger.SUM"]}}"#,
        r#"{"name":"ledger.PAID","refines":"DECIDED","link":{"from":["PERSON"],"to":["EVENT"]}}"#,
    ] {
        assert!(
            crate::modules::load("ledger", &module(overlays), &[]).is_ok(),
            "{overlays}"
        );
    }
}

/// S030: a module's harness base, H0, renders from its manifest's `harness` key, each path's text from a
/// file in its folder; none when no module declares one. A missing file, two modules giving one path,
/// and a base the harness's validator refuses are each refused in words.
#[test]
fn a_modules_harness_base_renders_from_its_manifest() {
    use crate::modules::{base_of, harness_from, load};
    let skill =
        "---\nname: research\ndescription: Gather sources, then report.\n---\nRead whole.\n";
    let one = load(
        "one",
        r#"{"id":"one","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"One","about":"An invented module.","harness":{"approach.md":"approach.md","skills/research/SKILL.md":"research-skill.md"}}"#,
        &[
            ("approach.md", "Plan the parts, then read each."),
            ("research-skill.md", skill),
        ],
    )
    .expect("loads");
    assert_eq!(
        one.harness.get("approach.md"),
        Some("Plan the parts, then read each.")
    );
    let modules = vec![one];
    let on = ["one".to_string()];
    let a = harness_from(&modules, &on).expect("assembled");
    assert_eq!(a.tree.get("skills/research/SKILL.md"), Some(skill));
    assert_eq!(a.tree.pinned_hash(), cc_core::PINNED_HASH);
    assert_ne!(a.hash, cc_core::PINNED_HASH);
    // Switched off, or declaring no harness, a module adds nothing: the pinned core alone.
    assert_eq!(
        harness_from(&modules, &[]).expect("assembled"),
        cc_core::Assembled::default()
    );
    let (_t, store) = cc_store::testing::temp_project("harness").expect("project");
    for m in crate::modules::Modules::carried()
        .available()
        .expect("modules")
    {
        crate::modules::Modules::carried()
            .set(&store, &m.name, true)
            .expect("on");
    }
    assert_eq!(
        crate::modules::Modules::carried()
            .base_harness_of(&store)
            .expect("assembled"),
        cc_core::Assembled::default(),
        "no module the app carries declares a harness yet"
    );

    // A harness file the folder lacks.
    let missing = load(
        "two",
        r#"{"id":"two","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Two","about":"x","harness":{"tools.md":"tools.md"}}"#,
        &[],
    )
    .err()
    .expect("refused");
    assert!(
        missing.entry().message.contains(
            "harness[\"tools.md\"]: names tools.md, which the module's folder does not hold"
        ),
        "{}",
        missing.entry().message
    );
    // Two modules giving the same path.
    let other = load(
        "three",
        r#"{"id":"three","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Three","about":"x","harness":{"approach.md":"a.md"}}"#,
        &[("a.md", "Another approach.")],
    )
    .expect("loads");
    let both = vec![modules.into_iter().next().expect("one"), other];
    let clash = base_of(&both, &["one".to_string(), "three".to_string()]).expect_err("refused");
    assert_eq!(clash.entry().problem, "app/module-harness-clash");
    // A base off the surface, or under the pinned core.
    for (path, problem) in [
        ("notes.md", "not on the harness's surface"),
        ("core/answer.md", "pinned core"),
    ] {
        let json = format!(
            r#"{{"id":"four","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Four","about":"x","harness":{{"{path}":"f.md"}}}}"#
        );
        let four = load("four", &json, &[("f.md", "Some text.")]).expect("loads");
        let e = harness_from(&[four], &["four".to_string()]).expect_err("refused");
        assert_eq!(e.entry().problem, "app/module-harness-refused");
        assert!(e.entry().message.contains(problem), "{}", e.entry().message);
    }
}

/// S116: every module the app carries passes the validator, and the own-knowledge module, moved to the
/// manifest's new shape, gives extraction the very ontology it gave before, so its version is unchanged.
#[test]
fn the_carried_modules_pass_the_validator_and_extraction_keeps_its_version() {
    let listed = crate::modules::Modules::carried().listing();
    assert!(!listed.is_empty());
    for m in &listed {
        assert!(m.refused.is_empty(), "{} refused: {:?}", m.name, m.refused);
    }
    // The ontology as the manifest's old shape built it: its kinds, their ends and its guidance. The
    // module is found by its kinds, never named here: only the composition roots name a module (S117).
    let id = listed
        .iter()
        .find(|m| m.kinds.iter().any(|k| k.ends_with(".OFFER")))
        .expect("the own-knowledge module")
        .name
        .clone();
    let k = |t: &str| format!("{id}.{t}");
    let guidance = include_str!("../../../modules/own-knowledge/guidance.md");
    let mut before = cc_graph::Ontology::base()
        .with_node_overlay(&k("OFFER"), "TASK")
        .and_then(|o| o.with_node_overlay(&k("SECTOR"), "ORGANISATION"))
        .expect("kinds of thing");
    let (offer, sector) = (k("OFFER"), k("SECTOR"));
    for (link, from, to) in [
        ("SELLS", vec!["IDENTITY"], vec![offer.as_str()]),
        ("CUSTOMER_OF", vec!["IDENTITY"], vec!["IDENTITY"]),
        ("PARTNER_OF", vec!["IDENTITY"], vec!["IDENTITY"]),
        ("COMPETES_WITH", vec!["IDENTITY"], vec!["IDENTITY"]),
        (
            "TARGETS",
            vec!["IDENTITY", offer.as_str()],
            vec![sector.as_str()],
        ),
        ("PROVEN_BY", vec![offer.as_str()], vec![]),
        ("REACHES_BUYERS_THROUGH", vec!["IDENTITY"], vec![]),
    ] {
        let link = k(link);
        before = before
            .with_edge_overlay(&link, None)
            .expect("kind of link")
            .with_ends(&link, &from, &to);
    }
    let before = before.with_guidance(guidance);
    let now = crate::modules::Modules::carried()
        .ontology_with(std::slice::from_ref(&id))
        .expect("ontology");
    assert_eq!(now, before);
    assert_eq!(
        cc_extract::prompt_version(&now),
        cc_extract::prompt_version(&before)
    );
}

/// S116: a module the validator refuses never loads, and is listed with every problem, each naming its
/// field; so is a second module giving an id another has taken.
#[test]
fn a_refused_module_never_loads_and_says_why() {
    use crate::modules::{Found, Registry, available_in, sort};
    let good = r#"{"id":"notes","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Notes","about":"An invented module.","overlays":[{"name":"notes.ITEM","refines":"TASK"}],"extraction":{"guidance":"guidance.md"}}"#;
    let wrong = r#"{"id":"wrong","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Wrong","about":"An invented module.","overlays":[{"name":"PERSON","refines":"PERSON"},{"name":"wrong.ITEM","refines":"TASK","apex":"IDENTITY"}],"extraction":{"guidance":"gone.md"}}"#;
    let shapeless = r#"{"name":"old","title":"Old"}"#;
    let files: &[(&str, &str)] = &[("guidance.md", "Record each item.")];
    let sizes: &[(&str, u64)] = &[("module.json", 1), ("guidance.md", 17)];
    let carried = [
        ("notes", good, files, sizes),
        ("wrong", wrong, files, sizes),
        ("old", shapeless, &[][..], &[][..]),
        ("again", good, files, sizes),
    ];
    let found: Vec<Found> = carried.iter().map(Found::carried).collect();
    let (loaded, listed) = sort(&found, &Registry::new());
    let offered: Vec<String> = available_in(&loaded).into_iter().map(|m| m.name).collect();
    assert_eq!(
        offered,
        ["notes"],
        "only the module the validator accepts loads"
    );
    assert_eq!(listed.len(), 4, "every carried module is listed");
    assert!(listed[0].refused.is_empty());
    assert_eq!(listed[0].kinds, ["notes.ITEM"]);
    let why = &listed[1].refused;
    assert_eq!(listed[1].name, "wrong");
    assert!(
        why.iter()
            .any(|w| w.starts_with("overlays[0].name: PERSON redeclares a base type")),
        "{why:?}"
    );
    assert!(
        why.iter().any(|w| w.starts_with("overlays[1].apex:")),
        "{why:?}"
    );
    assert!(
        why.iter()
            .any(|w| w.starts_with("extraction.guidance: names gone.md")),
        "{why:?}"
    );
    assert_eq!(
        listed[2].name, "old",
        "named by its folder when it gives no id"
    );
    assert!(
        listed[2].refused.iter().any(|w| w == "id: is missing"),
        "{:?}",
        listed[2].refused
    );
    assert!(
        listed[2]
            .refused
            .iter()
            .any(|w| w.starts_with("name: is not a manifest field"))
    );
    assert!(
        listed[3].refused[0].contains("already notes"),
        "{:?}",
        listed[3].refused
    );
}

/// S144, S151: each citation of a finished answer names its place: a workbook's cell, a transcript's moment;
/// none in a document of one page.
#[test]
fn each_citation_names_its_cell_or_page() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let f = TempDir::new("cite-places").expect("temp");
    std::fs::copy(samples.join("xlsx/costs.xlsx"), f.path().join("costs.xlsx")).expect("copy");
    std::fs::copy(
        samples.join("vtt/meeting.vtt"),
        f.path().join("meeting.vtt"),
    )
    .expect("copy");
    std::fs::write(f.path().join("plan.md"), "The total cost is agreed.").expect("write");
    let (_t, store) = cc_store::testing::temp_project("cite-places").expect("project");
    cc_ingest::map_folder(f.path(), &store, |_| {}).expect("map");
    let docs = cc_ingest::documents(&store).expect("docs");
    let cite = |path: &str, quote: &str| {
        let doc = docs.iter().find(|d| d.path == path).expect(path);
        let text = cc_ingest::parsed(&store, &doc.id)
            .expect("parsed")
            .expect("text")
            .text;
        let start = text[..text.find(quote).expect(quote)].chars().count();
        crate::Citation {
            number: 1,
            handle: "E1".into(),
            doc_id: doc.id.clone(),
            document: path.into(),
            start,
            end: start + quote.chars().count(),
            snippet: quote.into(),
            place: None,
        }
    };
    let mut claims = vec![crate::CitedClaim {
        text: "The total is 1525.5.".into(),
        citations: vec![
            cite("costs.xlsx", "1525.5"),
            cite("plan.md", "total cost"),
            cite("meeting.vtt", "the first of May"),
        ],
        support: None,
        open: None,
        references: Vec::new(),
    }];
    crate::work::place_citations(&store, &[], &mut claims);
    let places: Vec<Option<&str>> = claims[0]
        .citations
        .iter()
        .map(|c| c.place.as_deref())
        .collect();
    assert_eq!(
        places,
        [Some("'Cost model'!C5"), None, Some("00:14:36, Sam Okafor")]
    );
}

// ---- S178 another party's tracked changes reviewed in the editor ----

/// A Word file whose body is `body`, as the editor saves one.
fn word_file(body: &str) -> Vec<u8> {
    use std::io::Write;
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let parts = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_string(),
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_string(),
        ),
        (
            "word/document.xml",
            format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#),
        ),
    ];
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in parts {
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .expect("starts");
        out.write_all(text.as_bytes()).expect("writes");
    }
    out.finish().expect("finishes").into_inner()
}

/// A tracked change as the file holds it: `ins` or `del`, by `author`, holding `inner`.
fn tracked(kind: &str, author: &str, inner: &str) -> String {
    format!(
        r#"<w:{kind} w:id="1" w:author="{author}" w:date="2026-10-01T09:00:00Z">{inner}</w:{kind}>"#
    )
}

/// A run of text; deleted text when `deleted`.
fn run(text: &str, deleted: bool) -> String {
    let t = if deleted { "delText" } else { "t" };
    format!(r#"<w:r><w:{t} xml:space="preserve">{text}</w:{t}></w:r>"#)
}

/// The returned document: `first` is its paragraph with their replacement of "thirty", `second` the one
/// with their insertion.
fn returned(first: &str, second: &str) -> Vec<u8> {
    word_file(&format!(
        "<w:p>{}{first}{}</w:p><w:p>{}{second}{}</w:p>",
        run("The work is done within ", false),
        run(" days.", false),
        run("The reply is due ", false),
        run("on request.", false),
    ))
}

#[test]
fn a_save_after_their_changes_were_decided_or_edited_beside_is_kept_and_one_that_wrote_into_them_is_refused()
 {
    use crate::working::{OWN_AUTHOR, their_changes_edited};
    const THEM: &str = "Other Side (invented)";
    let theirs = |kind: &str, text: &str| tracked(kind, THEM, &run(text, kind == "del"));
    let mine = |kind: &str, text: &str| tracked(kind, OWN_AUTHOR, &run(text, kind == "del"));
    let replaced = format!(
        "{}{}",
        theirs("del", "thirty"),
        theirs("ins", "sixty working")
    );
    let inserted = theirs("ins", "only after acceptance and ");
    let sent = returned(&replaced, &inserted);
    assert_eq!(their_changes_edited(&sent, &sent), None, "as it was sent");

    // Decided in the editor: their replacement accepted, their insertion rejected; then the other way round.
    let decided = returned(&run("sixty working", false), "");
    assert_eq!(their_changes_edited(&sent, &decided), None);
    let other_way = returned(
        &run("thirty", false),
        &run("only after acceptance and ", false),
    );
    assert_eq!(their_changes_edited(&sent, &other_way), None);

    // Edited in suggesting mode, as the editor saves it: the person's insertion between two pieces of their
    // change, and the person's deletion of a word of theirs inside their change.
    let beside = returned(
        &replaced,
        &format!(
            "{}{}{}",
            theirs("ins", "only aft"),
            mine("ins", "first "),
            tracked(
                "ins",
                THEM,
                &format!(
                    "{}{}{}",
                    run("er ", false),
                    mine("del", "acceptance"),
                    run(" and ", false)
                )
            ),
        ),
    );
    assert_eq!(their_changes_edited(&sent, &beside), None);
    // The person changes their own tracked change afterwards, and decides it: theirs to do.
    let mine_changed = returned(
        &replaced,
        &format!(
            "{}{}{}",
            theirs("ins", "only aft"),
            mine("ins", "first of all "),
            theirs("ins", "er acceptance and "),
        ),
    );
    assert_eq!(their_changes_edited(&beside, &mine_changed), None);
    assert_eq!(their_changes_edited(&mine_changed, &sent), None);

    // Written into their change, under their name, as the editor does in editing mode: refused, by author.
    let into = returned(
        &replaced,
        &theirs("ins", "only after final acceptance and "),
    );
    assert_eq!(their_changes_edited(&sent, &into).as_deref(), Some(THEM));
    // Letters taken out of the middle of their change, and a new change under their name.
    let out_of = returned(&replaced, &theirs("ins", "only acceptance and "));
    assert_eq!(their_changes_edited(&sent, &out_of).as_deref(), Some(THEM));
    let new_of_theirs = returned(
        &format!("{replaced}{}", theirs("ins", " calendar")),
        &inserted,
    );
    assert_eq!(
        their_changes_edited(&sent, &new_of_theirs).as_deref(),
        Some(THEM)
    );
    // An insertion of theirs turned into a deletion is not theirs as sent.
    let turned = returned(&replaced, &theirs("del", "only after acceptance and "));
    assert_eq!(their_changes_edited(&sent, &turned).as_deref(), Some(THEM));
}

// ---- S166 an answer put into the Working Document at the cursor ----

/// The editor's bytes after the person put `text` in under the hidden bookmark `name`.
fn put_in_by_the_editor(docx: &[u8], name: &str, text: &str) -> Vec<u8> {
    use std::io::{Read, Write};
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(docx)).expect("a zip");
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("an entry");
        let entry = f.name().expect("a name").into_owned();
        let mut body = Vec::new();
        f.read_to_end(&mut body).expect("reads");
        if entry == "word/document.xml" {
            let x = String::from_utf8(body).expect("text");
            let at = x.find("<w:body>").expect("a body") + "<w:body>".len();
            body = format!(
                r#"{}<w:p><w:bookmarkStart w:id="91" w:name="{name}"/><w:r><w:t>{text}</w:t></w:r><w:bookmarkEnd w:id="91"/></w:p>{}"#,
                &x[..at],
                &x[at..]
            )
            .into_bytes();
        }
        out.start_file(entry.as_str(), zip::write::SimpleFileOptions::default())
            .expect("starts");
        out.write_all(&body).expect("writes");
    }
    out.finish().expect("finishes").into_inner()
}

#[test]
fn an_answer_put_in_at_the_cursor_has_its_anchors_mapped_on_every_save_until_the_file_is_opened_again()
 {
    use crate::working::{create_in, forget_pending_in, open_in, plan_insert_in, save_in};
    let t = TempDir::new("app-insert").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.new_project("Reply", &demo_in(&t, "reply"))
        .expect("made");
    let entry = app.projects().expect("list").remove(0);
    let store = app.open_project(&entry.id).expect("store");
    store.migrate(crate::MIGRATIONS).expect("migrated");
    create_in(&store, "Response", None).expect("a Working Document");
    let mut first = two_claims();
    first.claims[1].support = Some("its figure is 19".into());
    crate::work::save_last_answer(&store, &first).expect("saved");
    let mut second = two_claims();
    second.run = "ask-2".into();
    crate::work::save_last_answer(&store, &second).expect("saved");

    // The earlier answer in the thread is planned by its run: the claim its sources do not state is left out.
    let planned = plan_insert_in(&store, "ask-1", &["_cc_3".to_string()]).expect("planned");
    assert_eq!(planned.text, "A is 15.");
    assert_eq!(
        planned.anchors,
        [("_cc_4".to_string(), "A is 15.".to_string())]
    );
    assert_eq!(
        planned.left_out,
        ["not stated by its sources (its figure is 19): B is 17."]
    );
    assert_eq!(planned.body_style.as_deref(), Some("Normal"));
    // Planned again, numbered past the anchors already planned.
    let next = plan_insert_in(&store, "ask-2", &[]).expect("planned");
    assert_eq!(
        next.anchors
            .iter()
            .map(|(b, _)| b.as_str())
            .collect::<Vec<_>>(),
        ["_cc_5", "_cc_6"]
    );
    assert_eq!(next.text, "A is 15. B is 17.");

    // The editor saves with the first anchor in the document: it is mapped, standing on its evidence.
    let opened = open_in(&store).expect("opens");
    let editors = put_in_by_the_editor(&opened.bytes, "_cc_4", "A is 15.");
    let saved = save_in(&store, &editors, &opened.stamp, None).expect("saves");
    assert_eq!(
        cc_office::read_anchors(&saved.written).expect("a map"),
        [cc_office::AnchorState::Standing {
            id: "ask-1/_cc_4".into()
        }]
    );
    // Saved again from the editor's copy, whose map does not hold it: mapped again.
    let again = save_in(&store, &editors, &saved.stamp, None).expect("saves");
    assert_eq!(
        cc_office::read_anchors(&again.written)
            .expect("a map")
            .len(),
        1
    );
    assert_eq!(
        std::fs::read(open_in(&store).expect("opens").document.path).expect("read"),
        again.written
    );

    // Opened again, the file's map holds it; what was planned before is forgotten.
    forget_pending_in(&store).expect("forgot");
    let fresh = plan_insert_in(&store, "ask-2", &[]).expect("planned");
    assert_eq!(fresh.anchors[0].0, "_cc_1");

    let gone = plan_insert_in(&store, "ask-9", &[]).expect_err("not kept");
    assert_eq!(gone.entry().problem, "app/answer-gone");
}

// ---- S171 each project drawn on puts what it knows in front of the run ----

#[test]
fn a_question_starts_from_what_each_project_drawn_on_knows_by_its_graph_and_codex_named_with_it() {
    let t = TempDir::new("app-drawn-knows").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let reply = app
        .new_project("Harbour reply", &demo_folder())
        .expect("made");
    let company = app
        .new_project_as(
            "Company project",
            &demo_in(&t, "company"),
            crate::Sharing::Shared,
        )
        .expect("made");
    let entries = app.projects().expect("list");
    let entry = |id: &str| entries.iter().find(|p| p.id == id).expect("listed").clone();
    let (reply, company) = (entry(&reply.id), entry(&company.id));
    app.map(&company, |_| {}).expect("mapped");
    app.map(&reply, |_| {}).expect("mapped");
    app.draw_on(&reply.id, &company.id).expect("added");

    // What the company's own map holds: a thing the question names, a link quoted, and a Wiki page.
    let theirs = app.open_project(&company.id).expect("theirs");
    let g = cc_graph::Graph::new(&theirs).expect("graph");
    let helen = g
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .expect("helen");
    let later = g
        .add_node(cc_graph::NewNode::new("EVENT", "The postponement"))
        .expect("postponement");
    let doc = cc_ingest::doc_id("01-exhibition-plan.md");
    g.add_edge(cc_graph::NewEdge {
        from: helen,
        kind: "DECIDED".into(),
        to: later,
        reason: cc_graph::Reason::new("she wrote to say so").expect("reason"),
        deterministic: false,
        evidence: vec![cc_graph::NewEvidence {
            doc_id: doc.clone(),
            start: 2,
            end: 30,
            snippet: "the decision to postpone was mine".into(),
        }],
    })
    .expect("decided");
    cc_codex::Codex::new(&theirs)
        .expect("codex")
        .at("2026-11-09T10:00:00Z")
        .write(
            cc_codex::Writer::Wiki,
            &cc_codex::Page {
                path: "entities/helen-okafor.md".into(),
                title: "Helen Okafor".into(),
                description: "The director.".into(),
                body_md: "Helen Okafor decided to postpone the opening.".into(),
                written_by_run: "run_1".into(),
                as_of: "fp".into(),
                ..cc_codex::Page::default()
            },
        )
        .expect("page");
    let docs_before = cc_ingest::documents(&theirs).expect("docs").len();
    let graph_before = g.stats().expect("stats");

    let (files, _) = app.drawn_files(&reply.id).expect("opened");
    let drawn = crate::work::drawn_of(&files);
    let store = app.open_project(&reply.id).expect("store");
    let question = "Why did Helen Okafor postpone the opening?";
    let (material, started) = app
        .ask_material(
            &crate::Levers::default(),
            &store,
            &drawn,
            question,
            &crate::work::ReadWhole::default(),
            &[],
        )
        .expect("material");
    let quote = material
        .iter()
        .find(|m| m.key.starts_with(&format!("span:{}/", company.id)))
        .expect("a quote from the company's graph");
    assert!(
        quote.text.starts_with("Helen Okafor --DECIDED--> The postponement: \"the decision to postpone was mine\" (Company project › "),
        "{}",
        quote.text
    );
    let page = material
        .iter()
        .find(|m| {
            m.kind == cc_core::HandleKind::Page
                && m.key == cc_ingest::qualify(&company.id, "entities/helen-okafor.md")
        })
        .expect("its Wiki page");
    assert!(
        page.text
            .starts_with("Helen Okafor (a Wiki page of Company project):"),
        "{}",
        page.text
    );
    let words = started.words().expect("said");
    assert!(
        words.contains("From Company project: 1 thing, 1 quote and 1 Wiki page."),
        "{words}"
    );

    // Nothing in the project drawn on was mapped, extracted or summarised for it.
    assert_eq!(
        cc_ingest::documents(&theirs).expect("docs").len(),
        docs_before
    );
    assert_eq!(g.stats().expect("stats"), graph_before);

    // A Codex that cannot be read is passed over, and said; the graph still gives what it can.
    theirs
        .db()
        .exec("DROP TABLE codex_fts", &[])
        .expect("dropped");
    let (material, started) = app
        .ask_material(
            &crate::Levers::default(),
            &store,
            &drawn,
            question,
            &crate::work::ReadWhole::default(),
            &[],
        )
        .expect("material");
    assert!(
        material
            .iter()
            .any(|m| m.key.starts_with(&format!("span:{}/", company.id)))
    );
    let words = started.words().expect("said");
    assert!(
        words.contains("From Company project, its Wiki could not be read and was passed over."),
        "{words}"
    );
}

/// S068: a question reads at its project's level, Private when it draws on a Private project, and the
/// egress chokepoint reads the same level.
#[test]
fn the_egress_chokepoint_reads_the_level_a_question_is_asked_at() {
    use cc_models::Sensitivity;
    use cc_tools::TurnLevel;
    assert_eq!(
        crate::work::turn_level(Sensitivity::Public),
        TurnLevel::Public
    );
    assert_eq!(
        crate::work::turn_level(Sensitivity::Confidential),
        TurnLevel::Confidential
    );
    assert_eq!(
        crate::work::turn_level(Sensitivity::Private),
        TurnLevel::Private
    );
    let t = TempDir::new("app-levels").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let shared = app.person().create_project("Shared one").expect("made");
    assert_eq!(
        crate::work::turn_level(app.ask_level(&shared)),
        TurnLevel::Confidential
    );
    app.set_sharing(&shared.id, crate::Sharing::Private)
        .expect("private");
    let private = app.projects().expect("list").remove(0);
    assert_eq!(
        crate::work::turn_level(app.ask_level(&private)),
        TurnLevel::Private
    );
}

/// S046: the estimate's expected time, from the hosts' measured speed, first answer and slots; none when
/// no host's speed is measured.
#[test]
fn an_extractions_expected_time_comes_from_the_hosts_measured_speed() {
    let estimate = cc_extract::Estimate {
        documents: 10,
        chunks: 40,
        calls: 60,
        characters: 480_000,
        input_tokens: 120_000,
    };
    let host = |tps: f32, slots: u32| cc_models::Abilities {
        think: false,
        format_schemas: true,
        tool_calls: false,
        context_length: 32_768,
        first_token_ms: Some(1_000),
        tokens_per_second: Some(tps),
        parallel_slots: slots,
        efforts: None,
        writing: None,
        tokens_per_second_at_once: None,
        served_context: None,
    };
    // The replies run to twice the passages: 480,000 characters are 120,000 tokens read, 240,000
    // written. Before it writes, a call waits 1 s and reads its 2,000 tokens at 5 x 20 a second (20 s).
    // One slot at 20 a second: 12,000 s of writing and 60 x 21 s before it, 221 minutes.
    let one = host(20.0, 1);
    assert_eq!(crate::work::expected_minutes(&estimate, &[&one]), Some(221));
    // A host measured before its speed with every call at once was kept: its speed times its slots.
    let four = host(20.0, 4);
    assert_eq!(crate::work::expected_minutes(&estimate, &[&four]), Some(56));
    assert_eq!(
        crate::work::expected_minutes(&estimate, &[&one, &four]),
        Some(45)
    );
    // Sixteen calls at once write 190 a second together, not sixteen times 40 (S332): 1,264 s of
    // writing and 60 x 11 s before it across sixteen slots, 22 minutes where 640 a second gave 7.
    let sixteen = cc_models::Abilities {
        tokens_per_second_at_once: Some(190.0),
        ..host(40.0, 16)
    };
    assert_eq!(
        crate::work::expected_minutes(&estimate, &[&sixteen]),
        Some(22)
    );
    assert_eq!(
        crate::work::expected_minutes(&estimate, &[&host(40.0, 16)]),
        Some(7)
    );
    // Short passages: a reply is never taken as under 200 tokens.
    let short = cc_extract::Estimate {
        characters: 2_400,
        input_tokens: 60_000,
        ..estimate.clone()
    };
    assert_eq!(crate::work::expected_minutes(&short, &[&one]), Some(21));
    let unmeasured = cc_models::Abilities {
        tokens_per_second: None,
        ..host(20.0, 1)
    };
    assert_eq!(
        crate::work::expected_minutes(&estimate, &[&unmeasured]),
        None
    );
}

/// S038: System One scores every cited fact first; one it scores under its line is not stated, and the
/// checker role is never asked to judge it.
#[tokio::test(flavor = "current_thread")]
async fn a_fact_system_one_doubts_is_marked_without_the_checkers_judgement() {
    let t = TempDir::new("app-support-s1").expect("temp");
    let (app, stub) = checker_app(&t).await;
    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        serde_json::json!({"states": {"type": "noul", "noul": 0.05}}),
    )
    .await;
    app.add_host(&s1.url(), true, |_| {})
        .await
        .expect("System One host");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert!(routes.system_one().is_some());
    let text_of = |_: &str| Some("A is 15. B is 17.".chars().collect::<Vec<char>>());
    let mut report = two_claims();
    report.claims.truncate(1);
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"text":"A is 15.","withdraw":false}]}"#,
    ));
    crate::support::check_answer(
        &mut report,
        crate::support::Checkers::from_routes(&routes, "p"),
        &text_of,
        &|_| Vec::new(),
    )
    .await
    .expect("checked");
    assert!(
        s1.requests().iter().any(|r| r.path == "/v1/systemone"),
        "System One scored it"
    );
    let judged = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/api/chat")
        .filter(|r| {
            r.json()["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(std::iter::once(&r.json()["system"]))
                .any(|m| {
                    m.to_string()
                        .contains("You check whether passages state a fact")
                })
        })
        .count();
    assert_eq!(judged, 0, "the checker never judged it");
    let s = report.support.expect("ran");
    assert_eq!((s.stated, s.marked), (0, 1));
}

/// S361: a fact that is not stated is also screened for contradiction, in a request of its own so the
/// support question is asked exactly as it was measured. Sure that the sources say otherwise, the
/// mark says so; short of its line, or with no answer, the mark is as before. Either way it is marked.
#[tokio::test(flavor = "current_thread")]
async fn a_fact_its_sources_contradict_is_marked_as_said_otherwise() {
    // S385: asked and unanswered, the mark says System One could not say, never that they do not.
    for (contradicts, said) in [
        (Some(0.9), "its sources say otherwise"),
        (Some(0.4), "its sources do not state it"),
        (
            None,
            "its sources do not state it; System One could not say whether they say otherwise",
        ),
    ] {
        let t = TempDir::new("app-support-contradicted").expect("temp");
        let (app, stub) = checker_app(&t).await;
        let mut answers = serde_json::json!({"states": {"type": "noul", "noul": 0.05}});
        if let Some(c) = contradicts {
            answers["contradicts"] = serde_json::json!({"type": "noul", "noul": c});
        }
        let s1 = system_one_host("pplx-decider-flash:4b", answers).await;
        app.add_host(&s1.url(), true, |_| {})
            .await
            .expect("System One host");
        let routes = app
            .routes(cc_models::Sensitivity::Private)
            .await
            .expect("routes");
        let text_of = |_: &str| Some("A is 15. B is 17.".chars().collect::<Vec<char>>());
        let mut report = two_claims();
        report.claims.truncate(1);
        stub.script_chat(ChatScript::answer(
            r#"{"claims":[{"n":1,"text":"A is 15.","withdraw":false}]}"#,
        ));
        crate::support::check_answer(
            &mut report,
            crate::support::Checkers::from_routes(&routes, "p"),
            &text_of,
            &|_| Vec::new(),
        )
        .await
        .expect("checked");
        let asked: Vec<Vec<String>> = s1
            .requests()
            .iter()
            .filter(|r| r.path == "/v1/systemone")
            .map(|r| {
                r.json()["questions"]
                    .as_object()
                    .map(|q| q.keys().cloned().collect())
                    .unwrap_or_default()
            })
            .collect();
        assert!(
            asked.iter().all(|q| q.len() == 1),
            "each question in a request of its own: {asked:?}"
        );
        assert!(
            asked.contains(&vec!["contradicts".to_string()]),
            "{asked:?}"
        );
        let s = report.support.clone().expect("ran");
        assert_eq!((s.stated, s.marked), (0, 1));
        let why = report.claims[0].support.clone().unwrap_or_default();
        assert!(why.trim_end_matches('.').ends_with(said), "{why}");
    }
}

/// S385: on the checker's path, a fact the checker finds not stated is screened for contradiction too:
/// sure, the mark adds that its sources say otherwise; asked and unanswered, that System One could not
/// say, never nothing.
#[tokio::test(flavor = "current_thread")]
async fn on_the_checkers_path_a_contradiction_or_its_failure_is_said() {
    const NOT_STATED: &str = r#"{"stated":false,"why":"The passage gives another figure."}"#;
    for (contradicts, said) in [
        (
            Some(0.9),
            "The passage gives another figure; its sources say otherwise",
        ),
        (
            None,
            "The passage gives another figure; System One could not say whether they say otherwise",
        ),
    ] {
        let t = TempDir::new("app-support-checker-contradicted").expect("temp");
        let (app, stub) = checker_app(&t).await;
        let mut answers = serde_json::json!({"states": {"type": "noul", "noul": 0.9}});
        if let Some(c) = contradicts {
            answers["contradicts"] = serde_json::json!({"type": "noul", "noul": c});
        }
        let s1 = system_one_host("pplx-decider-flash:4b", answers).await;
        app.add_host(&s1.url(), true, |_| {})
            .await
            .expect("System One host");
        let routes = app
            .routes(cc_models::Sensitivity::Private)
            .await
            .expect("routes");
        let text_of = |_: &str| Some("A is 15. B is 17.".chars().collect::<Vec<char>>());
        let mut report = two_claims();
        report.claims.truncate(1);
        for reply in [
            NOT_STATED,
            r#"{"claims":[{"n":1,"text":"A is 15.","withdraw":false}]}"#,
            NOT_STATED,
        ] {
            stub.script_chat(ChatScript::answer(reply));
        }
        crate::support::check_answer(
            &mut report,
            crate::support::Checkers::from_routes(&routes, "p"),
            &text_of,
            &|_| Vec::new(),
        )
        .await
        .expect("checked");
        let s = report.support.clone().expect("ran");
        assert_eq!((s.stated, s.marked), (0, 1));
        let why = report.claims[0].support.clone().unwrap_or_default();
        assert!(why.trim_end_matches('.').ends_with(said), "{why}");
    }
}

/// S097: with System One's pre-check off, the checker judges a fact System One would have doubted, and
/// System One is asked nothing.
#[tokio::test(flavor = "current_thread")]
async fn with_the_pre_check_off_the_checker_judges_every_fact() {
    let t = TempDir::new("app-support-pre-check").expect("temp");
    let (app, stub) = checker_app(&t).await;
    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        serde_json::json!({"states": {"type": "noul", "noul": 0.05}}),
    )
    .await;
    app.add_host(&s1.url(), true, |_| {})
        .await
        .expect("System One host");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let on = crate::Levers::default();
    let off = crate::Levers {
        pre_check: false,
        ..on
    };
    let with = |levers: &crate::Levers| {
        crate::support::Checkers::with_levers(&routes, "p", levers).expect("a checker")
    };
    assert!(with(&on).system_one.is_some());
    assert!(with(&off).system_one.is_none());
    let text_of = |_: &str| Some("A is 15. B is 17.".chars().collect::<Vec<char>>());
    let mut report = two_claims();
    report.claims.truncate(1);
    stub.script_chat(ChatScript::answer(STATED));
    crate::support::check_answer(&mut report, Some(with(&off)), &text_of, &|_| Vec::new())
        .await
        .expect("checked");
    assert!(
        !s1.requests().iter().any(|r| r.path == "/v1/systemone"),
        "System One was not asked"
    );
    let s = report.support.expect("ran");
    assert_eq!((s.stated, s.marked), (1, 0), "the checker judged it stated");
}

/// S035: questions follow up what was found missing unless an eval turns it off; a twin takes the setting.
#[test]
fn the_follow_up_is_on_unless_an_eval_turns_it_off() {
    let t = TempDir::new("app-follow-up").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    assert!(app.follows_up());
    app.set_follow_up(false);
    assert!(!app.follows_up());
    assert!(!app.twin().expect("twin").follows_up());
    // S097: every lever is on, and routing shadowed, until an eval sets them; a twin takes them too.
    app.set_follow_up(true);
    assert_eq!(app.levers(), crate::Levers::default());
    assert!(crate::Levers::default().off_words().is_empty());
    let off = crate::Levers {
        summaries: false,
        route: cc_core::RouteMode::Off,
        ..crate::Levers::default()
    };
    app.set_levers(off);
    assert_eq!(app.twin().expect("twin").levers(), off);
    assert_eq!(off.off_words(), ["the summaries", "System One's routing"]);
}

/// S097: each lever switches what the app builds for a question's run: the orientation given or not (the
/// person's draft going either way), the follow-up's rounds, the investigation after parts and routing.
#[test]
fn each_lever_switches_the_run_input_the_app_builds() {
    use crate::Levers;
    let built = |levers: Levers, draft: Option<&str>| {
        let mut input = cc_core::RunInput::new(cc_core::TaskKind::Answer, "Who decided?");
        crate::work::apply_levers(
            &mut input,
            &levers,
            "# Case index".into(),
            vec!["the Wiki's index".into()],
            draft.map(str::to_string),
        );
        input
    };
    let on = built(Levers::default(), None);
    assert_eq!(on.orientation.as_deref(), Some("# Case index"));
    // S054: the run records what its orientation is made of, and with none, why.
    assert_eq!(
        on.oriented(),
        cc_core::Oriented::Given {
            from: vec!["the Wiki's index".into()],
            chars: 12,
            shown: 12,
            cut: false,
        }
    );
    // S361, S367, S373: as the person's questions run, System One acts at provisional lines fixed in
    // code: the writer is shown everything while it fits, as an evidence packet, the further look is
    // System One's choice, and so is what to look up, from the actions code offers.
    assert_eq!(
        on.limits,
        cc_core::Limits {
            material: cc_core::WriterMaterial::Packet,
            further: cc_core::FurtherMode::Provisional {
                line: cc_core::FURTHER_LINE
            },
            pick: cc_core::PickMode::Provisional {
                line: cc_core::PICK_LINE
            },
            // S415: the gate judges what was found before any writing.
            gate: cc_core::GateMode::Provisional {
                line: cc_core::GATE_LINE
            },
            // S432: what the Wiki and the map hold is judged before anything is looked up.
            start: cc_core::GateMode::Provisional {
                line: cc_core::START_LINE
            },
            // S457: this crate's tests start from code writing a plain fact; the lever sets it.
            links_to_writer: false,
            ..cc_core::Limits::default()
        }
    );
    assert!(crate::LINKS_TO_WRITER && cc_core::Limits::default().links_to_writer);
    let written = built(
        Levers {
            links_to_writer: true,
            ..Levers::default()
        },
        None,
    );
    assert!(written.limits.links_to_writer);
    // S458: and whether the start judgement closes the further look.
    let closed = built(
        Levers {
            start_closes_look: true,
            ..Levers::default()
        },
        None,
    );
    assert!(closed.limits.start_closes_look && !written.limits.start_closes_look);
    // S459: and whether the gate's "enough" has the answer written with no thinking.
    let judged = built(
        Levers {
            write_think: crate::WriteThink::Judged,
            ..Levers::default()
        },
        None,
    );
    assert!(judged.limits.gate_writes_short && !written.limits.gate_writes_short);
    assert_eq!(crate::WRITE_THINK, crate::WriteThink::Judged);
    // S460: and whether what the packet repeats is left out of the material.
    let once = built(
        Levers {
            material_once: true,
            ..Levers::default()
        },
        None,
    );
    assert!(once.limits.material_once && !written.limits.material_once);
    const { assert!(crate::MATERIAL_ONCE, "the default") };
    // S461: and a folder past one reading written from the documents System One chooses.
    const { assert!(crate::CHOSEN_WHOLE, "the default") };
    assert!(
        !Levers::default().chosen_whole,
        "this crate's tests search as before"
    );
    // S462: and a list and the state of each written item by item.
    const { assert!(crate::LIST_BY_ITEM, "the default") };
    let by_item = built(
        Levers {
            list_by_item: true,
            ..Levers::default()
        },
        None,
    );
    assert!(by_item.limits.list_by_item && !written.limits.list_by_item);
    assert!(on.limits.investigate_rounds > 0 && on.limits.investigate_parts);
    assert_eq!(
        on.route,
        cc_core::RouteMode::Provisional {
            line: cc_core::ROUTE_LINE
        }
    );
    // S081, S361: triage marks at its provisional line, and is off when its lever is.
    assert_eq!(
        on.triage,
        cc_core::TriageMode::Provisional {
            line: cc_core::TRIAGE_LINE
        }
    );
    let further_off = built(
        Levers {
            further: cc_core::FurtherMode::Off,
            ..Levers::default()
        },
        None,
    );
    assert_eq!(further_off.limits.further, cc_core::FurtherMode::Off);
    let triage_off = built(
        Levers {
            triage: cc_core::TriageMode::Off,
            ..Levers::default()
        },
        None,
    );
    assert_eq!(triage_off.triage, cc_core::TriageMode::Off);
    assert_eq!(
        built(Levers::default(), Some("The draft"))
            .orientation
            .as_deref(),
        Some("# Case index\n\nThe draft")
    );

    let orientation_off = Levers {
        orientation: false,
        ..Levers::default()
    };
    assert_eq!(built(orientation_off, None).orientation, None);
    assert_eq!(
        built(orientation_off, None).oriented(),
        cc_core::Oriented::Without {
            why: crate::work::ORIENTATION_OFF.into()
        }
    );
    assert_eq!(
        built(orientation_off, Some("The draft"))
            .orientation
            .as_deref(),
        Some("The draft"),
        "the person's draft is no orientation"
    );
    assert_eq!(
        built(orientation_off, Some("The draft")).orientation_from,
        [crate::work::DRAFT_ORIENTS],
        "only the draft orients it"
    );
    assert_eq!(
        built(Levers::default(), Some("The draft")).orientation_from,
        ["the Wiki's index", crate::work::DRAFT_ORIENTS]
    );
    // An empty index is none, and says so.
    let mut empty = cc_core::RunInput::new(cc_core::TaskKind::Answer, "Who decided?");
    crate::work::apply_levers(
        &mut empty,
        &Levers::default(),
        " \n".into(),
        vec!["the Wiki's index".into()],
        None,
    );
    assert_eq!(
        empty.oriented(),
        cc_core::Oriented::Without {
            why: crate::work::NO_CASE_INDEX.into()
        }
    );
    let follow_up_off = built(
        Levers {
            follow_up: false,
            ..Levers::default()
        },
        None,
    );
    assert_eq!(follow_up_off.limits.investigate_rounds, 0);
    assert!(follow_up_off.limits.investigate_parts);
    let parts_off = built(
        Levers {
            after_parts: false,
            ..Levers::default()
        },
        None,
    );
    assert!(!parts_off.limits.investigate_parts);
    assert_eq!(
        parts_off.limits.investigate_rounds,
        cc_core::Limits::default().investigate_rounds
    );
    let route_off = built(
        Levers {
            route: cc_core::RouteMode::Off,
            ..Levers::default()
        },
        None,
    );
    assert_eq!(route_off.route, cc_core::RouteMode::Off);
}

/// S126: a question starts from the graph around the things it names in its own project too, each link
/// quoted from its evidence, and "How this answer was made" says so.
#[test]
fn a_question_starts_from_the_graph_around_the_things_it_names() {
    let t = TempDir::new("app-own-graph").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let made = app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app
        .projects()
        .expect("list")
        .into_iter()
        .find(|p| p.id == made.id)
        .expect("listed");
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    let g = cc_graph::Graph::new(&store).expect("graph");
    let helen = g
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .expect("helen");
    let later = g
        .add_node(cc_graph::NewNode::new("EVENT", "The postponement"))
        .expect("postponement");
    g.add_edge(cc_graph::NewEdge {
        from: helen,
        kind: "DECIDED".into(),
        to: later,
        reason: cc_graph::Reason::new("she wrote to say so").expect("reason"),
        deterministic: false,
        evidence: vec![cc_graph::NewEvidence {
            doc_id: cc_ingest::doc_id("01-exhibition-plan.md"),
            start: 2,
            end: 30,
            snippet: "the decision to postpone was mine".into(),
        }],
    })
    .expect("decided");
    let (material, started) = app
        .ask_material(
            &crate::Levers::default(),
            &store,
            &[],
            "Why did Helen Okafor postpone the opening?",
            &crate::work::ReadWhole::default(),
            &[],
        )
        .expect("material");
    assert!(
        material.iter().any(|m| m.text
            == "Helen Okafor --DECIDED--> The postponement: \"the decision to postpone was mine\" (01-exhibition-plan.md)"),
        "{:?}",
        material.iter().map(|m| &m.text).collect::<Vec<_>>()
    );
    let words = started.words().expect("said");
    assert!(
        words.contains("From the graph: 1 thing the question names, with 1 quote."),
        "{words}"
    );
}

/// S086: an answer written as Word into the Working Folder's outputs folder, each claim anchored, a second
/// under a name not taken, and its Wiki page listing each claim and its sources.
#[test]
fn an_answer_is_written_as_word_into_the_outputs_folder_with_its_casebook_page() {
    let t = TempDir::new("app-outputs").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let store = app.open_project(&entry.id).expect("store");
    crate::work::save_last_answer(&store, &two_claims()).expect("saved");
    drop(store);
    let made = app
        .create_document(&entry, "ask-1", None, "harness 0.1.0", None)
        .expect("written");
    let real = folder.canonicalize().expect("real");
    assert_eq!(
        made.path,
        real.join("outputs").join("What are A and B.docx")
    );
    let bytes = std::fs::read(&made.path).expect("the file");
    assert_eq!(cc_office::read_anchors(&bytes).expect("anchors").len(), 2);
    assert_eq!(made.drafted.claims, 2);
    let again = app
        .create_document(&entry, "ask-1", None, "harness 0.1.0", None)
        .expect("again");
    assert_eq!(
        again.path,
        real.join("outputs").join("What are A and B (2).docx")
    );
    let store = app.open_project(&entry.id).expect("store");
    let page = cc_codex::Codex::new(&store)
        .expect("codex")
        .page("outputs/ask-1.md")
        .expect("read")
        .expect("its Wiki page");
    assert!(
        page.body_md.contains("- A is 15. (d.md, characters 0–8)"),
        "{}",
        page.body_md
    );
}

/// S087: a paragraph replaced as the agent's tracked change, with a comment saying why, written beside the
/// original as `<name> (agent).docx`, the other side's changes and comments kept; into the original only when
/// the person said yes.
#[test]
fn an_update_is_a_new_version_beside_the_original_unless_the_person_says_otherwise() {
    let t = TempDir::new("app-update").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let original = t.path().join("contract.docx");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/docx/editor-spike/structured-marked.docx"),
        &original,
    )
    .expect("copy");
    let before = std::fs::read(&original).expect("bytes");
    let theirs = cc_office::read_markup(&before).expect("markup").items;
    let target = cc_office::ParagraphTarget::Index(1);
    let because = cc_office::Explanation {
        why: "The plan moved the date.".into(),
        sources: vec![cc_office::EvidenceRef {
            doc: "plan.md".into(),
            start: 40,
            end: 90,
            snippet_hash: "0".repeat(64),
        }],
    };
    let to = app
        .update_document(
            &original,
            &target,
            crate::DocumentChange::Text("The supplier delivers in May."),
            &because,
            crate::UpdateInto::NewVersion,
            None,
        )
        .expect("updated")
        .path;
    assert_eq!(to, t.path().join("contract (agent).docx"));
    assert_eq!(
        std::fs::read(&original).expect("bytes"),
        before,
        "the original is untouched"
    );
    let items = cc_office::read_markup(&std::fs::read(&to).expect("bytes"))
        .expect("markup")
        .items;
    for i in &theirs {
        assert!(
            items
                .iter()
                .any(|x| x.kind == i.kind && x.author == i.author && x.text == i.text),
            "kept: {i:?}"
        );
    }
    let ours: Vec<&cc_office::MarkupItem> = items
        .iter()
        .filter(|i| i.author.as_deref() == Some("Causal Companion"))
        .collect();
    assert!(
        ours.iter()
            .any(|i| i.kind == cc_office::MarkupKind::Insertion
                && i.text.contains("The supplier delivers in May."))
    );
    assert!(
        ours.iter().any(|i| i.kind == cc_office::MarkupKind::Comment
            && i.text.contains("The plan moved the date.")
            && i.text.contains("Sources: plan.md, characters 40 to 90")),
        "the comment gives why and its sources: {ours:?}"
    );
    let again = app
        .update_document(
            &original,
            &target,
            crate::DocumentChange::Text("Again."),
            &"".into(),
            crate::UpdateInto::NewVersion,
            None,
        )
        .expect("again")
        .path;
    assert_eq!(again, t.path().join("contract (agent 2).docx"));
    let into = app
        .update_document(
            &original,
            &target,
            crate::DocumentChange::Text("Into it."),
            &"".into(),
            crate::UpdateInto::Original,
            None,
        )
        .expect("into")
        .path;
    assert_eq!(into, original);
    assert_ne!(std::fs::read(&original).expect("bytes"), before);
}

/// S087: a paragraph's formatting changed as the agent's tracked formatting change, with a comment saying
/// why, written beside the original; a style the document does not have is refused and nothing is written;
/// into the original only when the person said so.
#[test]
fn a_formatting_change_is_tracked_under_the_agents_name_in_a_new_version() {
    let t = TempDir::new("app-format").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let original = t.path().join("contract.docx");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/docx/editor-spike/structured-marked.docx"),
        &original,
    )
    .expect("copy");
    let before = std::fs::read(&original).expect("bytes");
    let theirs = cc_office::read_markup(&before).expect("markup").items;
    let target = cc_office::ParagraphTarget::Index(2);
    let unknown = cc_office::Formatting {
        style: Some("No Such Style".into()),
        ..cc_office::Formatting::default()
    };
    let refused = app
        .update_document(
            &original,
            &target,
            crate::DocumentChange::Format(&unknown),
            &"".into(),
            crate::UpdateInto::NewVersion,
            None,
        )
        .expect_err("an unknown style");
    assert_eq!(refused.entry().problem, "office/style-not-found");
    assert!(
        !t.path().join("contract (agent).docx").exists(),
        "nothing is written for a change refused"
    );
    let asked = cc_office::Formatting {
        bold: Some(true),
        style: Some("Heading 3".into()),
        ..cc_office::Formatting::default()
    };
    let updated = app
        .update_document(
            &original,
            &target,
            crate::DocumentChange::Format(&asked),
            &cc_office::Explanation {
                why: "The brief sets this line as a heading.".into(),
                sources: vec![cc_office::EvidenceRef {
                    doc: "brief.md".into(),
                    start: 12,
                    end: 48,
                    snippet_hash: "0".repeat(64),
                }],
            },
            crate::UpdateInto::NewVersion,
            None,
        )
        .expect("updated");
    assert_eq!(updated.path, t.path().join("contract (agent).docx"));
    assert!(updated.held_by.is_empty());
    assert_eq!(
        std::fs::read(&original).expect("bytes"),
        before,
        "the original is untouched"
    );
    let markup =
        cc_office::read_markup(&std::fs::read(&updated.path).expect("bytes")).expect("markup");
    // Theirs say what they said, under their name and date; the new heading's marks only move them.
    for i in &theirs {
        assert!(
            markup.items.iter().any(|x| x.kind == i.kind
                && x.author == i.author
                && x.date == i.date
                && x.text == i.text),
            "kept as it was: {i:?}"
        );
    }
    let ours: Vec<&cc_office::MarkupItem> = markup
        .items
        .iter()
        .filter(|i| i.author.as_deref() == Some("Causal Companion"))
        .collect();
    assert_eq!(ours.len() + theirs.len(), markup.items.len());
    let formatting: Vec<_> = ours
        .iter()
        .filter(|i| i.kind == cc_office::MarkupKind::Formatting)
        .collect();
    assert_eq!(
        formatting.len(),
        2,
        "the paragraph's style and its run: {ours:?}"
    );
    assert!(
        formatting
            .iter()
            .all(|i| i.text.contains("Answer every requirement in order.")
                && i.date.as_deref().is_some_and(|d| d.len() >= 20))
    );
    assert!(
        ours.iter().any(|i| i.kind == cc_office::MarkupKind::Comment
            && i.text.contains("The brief sets this line as a heading.")
            && i.text.contains("Sources: brief.md, characters 12 to 48")),
        "the comment gives why and its sources: {ours:?}"
    );
    let into = app
        .update_document(
            &original,
            &target,
            crate::DocumentChange::Format(&asked),
            &"".into(),
            crate::UpdateInto::Original,
            None,
        )
        .expect("into");
    assert_eq!(into.path, original);
    assert_ne!(std::fs::read(&original).expect("bytes"), before);
}

/// S015: a model is pulled onto an Ollama host on the person's yes, its progress told, and the host's models
/// measured again after.
#[tokio::test(flavor = "current_thread")]
async fn a_model_is_pulled_onto_an_ollama_host_and_measured_after() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let t = TempDir::new("app-pull").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let id = cc_models::host_id_for(&stub.url()).expect("id");
    stub.respond(
        "/api/pull",
        200,
        "application/x-ndjson",
        "{\"status\":\"pulling aa\",\"digest\":\"sha256:aa\",\"total\":10,\"completed\":5}\n\
         {\"status\":\"pulling aa\",\"digest\":\"sha256:aa\",\"total\":10,\"completed\":10}\n{\"status\":\"success\"}\n",
    );
    script_probe(&stub);
    let mut seen = Vec::new();
    let report = app
        .pull_model(&id, "qwen3.8:27b", true, |d, a| seen.push((d, a)), &|| {
            false
        })
        .await
        .expect("pulled");
    assert_eq!(seen, [(5, 10), (10, 10)]);
    assert!(
        stub.requests()
            .iter()
            .any(|r| r.path == "/api/pull" && r.json()["model"] == "qwen3.8:27b")
    );
    assert!(!report.models.is_empty(), "measured again");
}

// ---- The work graph (S029) ----

thread_local! {
    /// Set while an inversion path test runs (S463): an app opened then takes the shipping levers,
    /// with the direct path off where the test is of the loop System One owns.
    pub(crate) static SHIPS: std::cell::Cell<Option<Shipped>> = const { std::cell::Cell::new(None) };
    /// Set while a path test of the readers' work at map time runs on the shipping levers with the
    /// deep map, parked since ADR 0153 ([`Ships::deep`]).
    pub(crate) static SHIPS_DEEP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How a path test runs the product as it ships (S463).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shipped {
    /// Every lever as shipped.
    Whole,
    /// Every lever as shipped but the direct path: the test is of the loop System One owns, which on
    /// the shipping defaults runs where a question is not written from the folder at once (a folder
    /// past one reading whose chosen documents do not fit, another kind, a project drawn on). The
    /// demo folder fits one reading.
    TheLoop,
}

/// While held, every app this test opens runs on the levers as the product ships them, not this
/// crate's pinned ones (S463): the inversion's tests F01 to F20 prove the shipped path.
pub(crate) struct Ships;

impl Ships {
    /// The shipping levers with the deep map (ADR 0153): for a path test of what the readers do
    /// when a map reads every document, which the fast map as shipped leaves to question time.
    pub(crate) fn deep(self) -> Ships {
        SHIPS_DEEP.with(|d| d.set(true));
        self
    }
}

impl Drop for Ships {
    fn drop(&mut self) {
        SHIPS.with(|s| s.set(None));
        SHIPS_DEEP.with(|d| d.set(false));
    }
}

/// Starts a test on the shipping levers (S463).
pub(crate) fn ships() -> Ships {
    SHIPS.with(|s| s.set(Some(Shipped::Whole)));
    Ships
}

/// Starts a test of System One's loop on the shipping levers, the direct path off (S463).
pub(crate) fn ships_the_loop() -> Ships {
    SHIPS.with(|s| s.set(Some(Shipped::TheLoop)));
    Ships
}

mod addons;
mod adopt;
mod allowlist;
mod angles;
mod asked_once;
mod away;
mod boundaries;
mod budget;
mod categories;
mod chapters;
mod chat_search;
mod check;
mod check_stopped;
mod cited_right;
mod codex_folder;
mod commands;
mod curation;
mod decision_service;
mod dialog;
mod direct;
mod doc_types;
mod effective;
mod export;
mod fast_paths;
mod fast_prep;
mod files;
mod focus;
mod found_elsewhere;
mod harness_page;
mod identity;
mod improve;
mod kept_marked;
mod kinds;
mod know_how;
mod lessons;
mod map_again;
mod map_mode;
mod named;
mod organisation;
mod paths;
mod person_wide;
mod pick;
mod profile;
mod project_modules;
mod quarantine;
mod quick;
mod quick_check;
mod read_page;
mod reader;
mod reading;
mod ready;
mod references;
mod research;
mod settings;
mod spans;
mod starting;
mod system_one_first;
mod tailnet;
mod tasks;
mod telling;
mod tiers;
mod triage;
mod typed_facts;
mod web_search;
mod wiki;
mod wiki_folder;
mod wiki_pages;
mod wiki_told;
mod work_graph;

/// An invented module declaring every part Reference renders: codes, checks, kinds of thing and link,
/// a document type and its fields, a search source, a glossary, a method and a harness base.
const FULL_MODULE: &str = r#"{"id":"papers","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Papers","about":"An invented module for reading papers.","optional":["web"],
 "overlays":[{"name":"papers.PAPER","refines":"DOCUMENT","about":"a paper"},{"name":"papers.OLD","refines":"TASK"},{"name":"papers.CITES","link":{"from":["papers.PAPER"],"to":["papers.PAPER"]}}],
 "reference":{"glossary":"glossary.md","method":"method.md","codes":[{"code":"PAPER-NO-DOI","means":"A paper gives no DOI."},{"code":"PAPER-THEME","means":"Facts about a paper's subject."}]},
 "documentTypes":[{"name":"Journal paper","recognise":"A paper in a journal, with an abstract.","fields":[{"name":"doi","kind":"text","required":true},{"name":"year","kind":"number"}]}],
 "harness":{"approach.md":"approach.md"},
 "sources":[{"id":"index","host":"papers.example.org"}],
 "checks":[{"code":"PAPER-NO-DOI","template":"missing-attribute","documentType":"Journal paper","field":"doi"}]}"#;

const FULL_FILES: &[(&str, &str)] = &[
    (
        "glossary.md",
        "# Glossary\n\n- DOI: a paper's lasting address.\n",
    ),
    ("method.md", "# Method\n\nRead the abstract first.\n"),
    ("approach.md", "Plan the parts, then read each."),
];

/// S055: conformance. Every code a module can raise, and every check, kind of thing, kind of link,
/// document type, field and search source it declares, has a Reference page, as do its glossary, method
/// and harness base; so does every module the app carries.
#[test]
fn every_part_a_module_declares_has_a_reference_page() {
    use crate::module_reference::{codes_of, pages_of};
    let l = crate::modules::load("papers", FULL_MODULE, FULL_FILES).expect("loads");
    let pages = pages_of(&l);
    let paths: std::collections::BTreeSet<&str> = pages.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(paths.len(), pages.len(), "no two pages share a path");
    for want in [
        "reference/papers/index.md",
        "reference/papers/codes/PAPER-NO-DOI.md",
        "reference/papers/codes/PAPER-THEME.md",
        "reference/papers/checks/PAPER-NO-DOI.md",
        "reference/papers/kinds/papers.PAPER.md",
        "reference/papers/kinds/papers.OLD.md",
        "reference/papers/links/papers.CITES.md",
        "reference/papers/documents/Journal-paper.md",
        "reference/papers/fields/Journal-paper/doi.md",
        "reference/papers/fields/Journal-paper/year.md",
        "reference/papers/sources/index.md",
        "reference/papers/glossary.md",
        "reference/papers/method.md",
        "reference/papers/harness.md",
    ] {
        assert!(paths.contains(want), "no page {want} in {paths:?}");
    }
    let body = |path: &str| {
        pages
            .iter()
            .find(|p| p.path == path)
            .map(|p| p.body_md.clone())
            .expect("page")
    };
    let code = body("reference/papers/codes/PAPER-NO-DOI.md");
    assert!(code.contains("A paper gives no DOI."), "{code}");
    assert!(
        code.contains("`reference/papers/checks/PAPER-NO-DOI.md`"),
        "{code}"
    );
    assert!(
        body("reference/papers/codes/PAPER-THEME.md").contains("No check of this module raises it")
    );
    let check = body("reference/papers/checks/PAPER-NO-DOI.md");
    assert!(
        check.contains("a document of the type Journal paper whose field doi was not found"),
        "{check}"
    );
    let kind = body("reference/papers/kinds/papers.PAPER.md");
    assert!(
        kind.contains("Refines: DOCUMENT.") && kind.contains("Filed under: ASSET."),
        "{kind}"
    );
    let link = body("reference/papers/links/papers.CITES.md");
    assert!(
        link.contains("From: papers.PAPER.") && link.contains("To: papers.PAPER."),
        "{link}"
    );
    let field = body("reference/papers/fields/Journal-paper/doi.md");
    assert!(
        field.contains("Required") && field.contains("Raises PAPER-NO-DOI"),
        "{field}"
    );
    assert!(body("reference/papers/sources/index.md").contains("papers.example.org"));
    assert_eq!(body("reference/papers/glossary.md"), FULL_FILES[0].1);
    assert_eq!(body("reference/papers/method.md"), FULL_FILES[1].1);
    assert!(body("reference/papers/harness.md").contains("Plan the parts, then read each."));
    let index = body("reference/papers/index.md");
    for p in paths.iter().filter(|p| **p != "reference/papers/index.md") {
        assert!(
            index.contains(&format!("`{p}`")),
            "the front page lists {p}: {index}"
        );
    }

    // Every module the app carries: each code it can raise and each kind it declares has a page.
    for l in crate::modules::loaded().expect("modules") {
        let m = l.manifest();
        let pages = pages_of(&l);
        let has = |p: String| pages.iter().any(|x| x.path == p);
        assert!(has(format!("reference/{}/index.md", m.id)));
        for c in codes_of(m) {
            assert!(has(format!("reference/{}/codes/{c}.md", m.id)), "{c}");
        }
        for o in &m.overlays {
            let folder = if o.link.is_some() { "links" } else { "kinds" };
            assert!(
                has(format!("reference/{}/{folder}/{}.md", m.id, o.name)),
                "{}",
                o.name
            );
        }
    }
}

/// S055: Reference is rendered into the person's file when the app opens; rendering again from the same
/// module writes nothing, an upgraded module replaces its Reference whole (a kind it dropped leaves no
/// page), and a module the app no longer carries takes its Reference with it.
#[test]
fn a_modules_reference_is_rendered_on_open_and_replaced_whole_on_upgrade() {
    use crate::module_reference::render_all;
    let t = TempDir::new("reference-open").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let person = app.person();
    let reference = cc_codex::Reference::new(person).expect("reference");
    for l in crate::modules::loaded().expect("modules") {
        let id = &l.manifest().id;
        assert_eq!(
            reference.hash_of(id).expect("hash"),
            Some(crate::module_reference::rendered_from(
                crate::module_reference::RENDERER,
                &l
            )),
            "{id} rendered on open"
        );
        assert!(
            reference
                .page(&format!("reference/{id}/index.md"))
                .expect("page")
                .is_some()
        );
    }

    let v1 = crate::modules::load("papers", FULL_MODULE, FULL_FILES).expect("v1");
    let n = render_all(person, &[v1], "2026-11-11T00:00:00Z").expect("v1 rendered");
    assert!(n > 10, "{n}");
    assert_eq!(
        reference.modules().expect("modules"),
        ["papers"],
        "a module no longer carried takes its Reference with it"
    );
    let again = crate::modules::load("papers", FULL_MODULE, FULL_FILES).expect("again");
    assert_eq!(
        render_all(person, &[again], "2026-11-12T00:00:00Z").expect("same"),
        0,
        "the same module writes nothing"
    );
    let upgraded = FULL_MODULE
        .replace("\"version\":\"1.0.0\"", "\"version\":\"1.1.0\"")
        .replace(r#"{"name":"papers.OLD","refines":"TASK"},"#, "");
    let v2 = crate::modules::load("papers", &upgraded, FULL_FILES).expect("v2");
    let hash = crate::module_reference::rendered_from(crate::module_reference::RENDERER, &v2);
    render_all(person, &[v2], "2026-11-13T00:00:00Z").expect("v2 rendered");
    assert_eq!(reference.hash_of("papers").expect("hash"), Some(hash));
    assert_eq!(
        reference
            .page("reference/papers/kinds/papers.OLD.md")
            .expect("page"),
        None,
        "the kind it dropped leaves no page"
    );
    let index = reference
        .page("reference/papers/index.md")
        .expect("page")
        .expect("there");
    assert!(index.body_md.contains("version 1.1.0"), "{}", index.body_md);
    assert_eq!(index.written_by_run, "the module papers 1.1.0");
    assert_eq!(index.written_at, "2026-11-13T00:00:00Z");
    assert!(
        reference
            .list()
            .expect("list")
            .iter()
            .all(|p| p.written_at == "2026-11-13T00:00:00Z"),
        "every page is of the upgrade"
    );
}

/// S341: a list of the hosts says a model writes the drafts too when the planner and answerer is pinned
/// to it, it passed the writing measure, and the drafter has no pin of its own.
#[test]
fn a_model_pinned_to_plan_and_answer_is_said_to_write_the_drafts_too() {
    let pin = |role| (role, "chosen".to_string(), "strong".to_string());
    let fits = [Role::Planner, Role::Drafter];
    assert!(crate::drafts_with_planner(
        &[pin(Role::Planner)],
        &[Role::Planner],
        &fits
    ));
    // Not a model the planner is not pinned to, nor one that did not pass the writing measure.
    assert!(!crate::drafts_with_planner(
        &[pin(Role::Planner)],
        &[],
        &fits
    ));
    assert!(!crate::drafts_with_planner(
        &[pin(Role::Planner)],
        &[Role::Planner],
        &[Role::Planner]
    ));
    // The drafter's own pin, wherever it is, is where a draft goes.
    let both = [
        pin(Role::Planner),
        (Role::Drafter, "mac".to_string(), "quick".to_string()),
    ];
    assert!(!crate::drafts_with_planner(&both, &[Role::Planner], &fits));
}

/// S459 (ADR 0151): the writer's thinking calls go at low effort unless the host's own is asked
/// for; its calls with no thinking, and every other role's, carry none; and the effective settings
/// say how the writer thinks.
#[test]
fn the_writer_thinks_at_low_effort_unless_the_hosts_own_is_asked_for() {
    use crate::WriteThink::{Host, Judged, Low};
    use crate::work::writer_effort;
    use cc_core::ModelPurpose as P;
    let low = Some(cc_models::Effort::Low);
    for purpose in [P::Write, P::Investigate, P::Repair] {
        assert_eq!(writer_effort(true, purpose, Judged), low);
        assert_eq!(writer_effort(true, purpose, Low), low);
        assert_eq!(writer_effort(true, purpose, Host), None);
        assert_eq!(writer_effort(false, purpose, Judged), None);
    }
    for purpose in [P::Plan, P::ReadPart, P::Brief, P::WriteShort] {
        assert_eq!(writer_effort(true, purpose, Judged), None, "{purpose:?}");
    }
    for (think, key) in [(Judged, "judged"), (Low, "low"), (Host, "host")] {
        assert_eq!(crate::WriteThink::from_key(key), Some(think));
        assert_eq!(think.key(), key);
    }
}

/// Arc F2's review: two asks begun in the same second (`harness fill` asks two at once) each have
/// a run of their own, and an id keeps its second first.
#[test]
fn two_asks_begun_at_once_have_runs_of_their_own() {
    let ids: Vec<String> = (0..3).map(|_| crate::work::new_run_id()).collect();
    for id in &ids {
        assert!(id.starts_with("ask-"), "{id}");
    }
    let mut unique = ids.clone();
    unique.dedup();
    assert_eq!(unique, ids, "{ids:?}");
}
