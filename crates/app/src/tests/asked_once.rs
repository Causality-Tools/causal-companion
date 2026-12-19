//! Story S440 through the app: a question's words are embedded once and each project searched once
//! for them, and the run's own search of the same words is handed what was found. The meaning
//! model's worker is a stand-in that speaks its protocol and keeps every request, so what it was
//! asked is counted there; the chat model and the decision model are stubs.

use super::*;
use cc_core::Outcome;
use cc_host::Performer;
use cc_local_models::worker::{Answer, Request};
use serde_json::json;
use std::sync::Mutex;

const S1: &str = "pplx-decider-flash:4b";

/// A stand-in model worker: it appends each request to `log`, says it runs in its sandbox, loads,
/// and answers every embedding with one vector, as a question's is asked for.
fn worker(log: &Path) -> cc_sandbox::Launch {
    let line = |a: &Answer| serde_json::to_string(a).expect("an answer");
    let status = line(&Answer::Status {
        confined: true,
        why: None,
    });
    let loaded = line(&Answer::Loaded);
    let vectors = line(&Answer::Vectors(vec![vec![1.0, 0.0]]));
    let script = format!(
        "while IFS= read -r line; do printf '%s\\n' \"$line\" >> '{}'; case \"$line\" in \
         *'\"op\":\"status\"'*) echo '{status}';; *'\"op\":\"load\"'*) echo '{loaded}';; \
         *) echo '{vectors}';; esac; done",
        log.display()
    );
    cc_sandbox::Launch {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
    }
}

/// The texts the worker was asked to embed, in order.
fn embedded(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(
            |l| match serde_json::from_str::<Request>(l).expect("a request") {
                Request::Embed { texts, kind, .. } => {
                    assert_eq!(kind, cc_local_models::Kind::Query);
                    Some(texts)
                }
                _ => None,
            },
        )
        .flatten()
        .collect()
}

/// Gives every passage a vector under the app's meaning model without asking the worker, which is
/// then asked for questions alone.
pub(super) struct Seeded;

impl cc_ingest::Embed for Seeded {
    fn model(&self) -> &str {
        crate::embedding::embedding_model().0
    }
    fn documents(
        &mut self,
        texts: &[String],
    ) -> std::result::Result<Vec<Vec<f32>>, cc_catalogue::Entry> {
        Ok(texts
            .iter()
            .enumerate()
            .map(|(i, _)| match i % 2 {
                0 => vec![0.8, 0.6],
                _ => vec![0.6, 0.8],
            })
            .collect())
    }
}

fn open(t: &TempDir, log: &Path) -> App {
    App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
    .with_model_worker(worker(log))
}

/// The passages embedded and the meaning model's files here, at their sizes, holding nothing.
fn meaning_ready(app: &App, entry: &ProjectEntry) {
    let store = app.open_project(&entry.id).expect("open");
    cc_ingest::embed_chunks(&store, &mut Seeded, |_, _| {}, &|| false).expect("embedded");
    crate::stand_in_embedding_model(&app.data_dir().models()).expect("stand-in files");
}

const WRITTEN: &str =
    r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#;

/// A question whose run searches for its own words: the meaning model is asked for the question's
/// vector once, System One reorders its passages once, and the run's search is the one already
/// made.
#[tokio::test(flavor = "current_thread")]
async fn a_question_is_embedded_once_and_its_search_is_handed_to_the_run() {
    let t = TempDir::new("app-s440-ask").expect("temp");
    let log = t.path().join("worker.log");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open(&t, &log);
    app.set_levers(crate::Levers {
        route: cc_core::RouteMode::Off,
        triage: cc_core::TriageMode::Off,
        read_whole: false,
        pre_check: false,
        ..crate::Levers::default()
    });
    app.add_host(&stub.url(), true, |_| {}).await.expect("host");
    // Sure to look things up, and a yes to each passage it is asked to reorder.
    let s1 = system_one_host(
        S1,
        json!({
            "q": {"type": "choice", "choice": "look_up",
                "probabilities": {"look_up": 1.0}, "confidence": 0.8},
            "answers": {"type": "noul", "noul": 0.7},
        }),
    )
    .await;
    app.add_host(&s1.url(), true, |_| {})
        .await
        .expect("System One host");
    let folder = demo_in(&t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    let entry = app.projects().expect("list").remove(0);
    meaning_ready(&app, &entry);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    stub.script_chat(ChatScript::answer(WRITTEN));
    let question = "What does the folder say about the delay?";
    let from = app.cache().trace().len();
    let asked = app
        .ask(&entry, question, &routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked");
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    // The run searched for the question's own words.
    let searched = s1.requests().iter().any(|q| {
        q.path == "/v1/systemone"
            && q.json()["state"]
                .as_str()
                .is_some_and(|s| s.contains(&format!("a1 search the documents for: {question}")))
    });
    assert!(searched, "the run's search is for the question's words");
    assert_eq!(
        embedded(&log),
        [question],
        "embedded once, for all the question's searches"
    );
    // Reordered once: each of its first passages was put to System One a single time.
    let trace = app.cache().trace().split_off(from);
    let store = app.open_project(&entry.id).expect("open");
    let first = app
        .fused_passages(
            &app.levers(),
            &store,
            &[],
            question,
            crate::work::RERANK_DEPTH,
        )
        .expect("its passages")
        .len();
    assert!(first > 1, "{first}");
    assert_eq!(
        cc_models::paths::asked_for(&trace, "rerank").0,
        first,
        "{trace:?}"
    );
}

/// The run's own searches, at its tool: the same words embed, search and reorder nothing again,
/// other words are another search, and a passage that changed since sends the search out again.
#[tokio::test(flavor = "current_thread")]
async fn a_runs_search_of_the_same_words_embeds_searches_and_reorders_nothing_again() {
    let t = TempDir::new("app-s440-tool").expect("temp");
    let log = t.path().join("worker.log");
    let app = open(&t, &log);
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    for (name, text) in [
        ("note.md", "# Note\n\nThe opening moved to May."),
        (
            "cases.md",
            "# Cases\n\nThe cases for the opening came late.",
        ),
        ("cafe.md", "# Café\n\nThe café serves lunch from noon."),
    ] {
        std::fs::write(folder.join(name), text).expect("write");
    }
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    meaning_ready(&app, &entry);
    let s1 = system_one_host(S1, json!({"answers": {"type": "noul", "noul": 0.7}})).await;
    let reordered = || {
        s1.requests()
            .iter()
            .filter(|r| r.path == "/v1/systemone")
            .count()
    };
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
    let levers = crate::Levers::default();
    let performer = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        store: Mutex::new(app.open_project(&entry.id).expect("open")),
        drawn: Mutex::new(Vec::new()),
        routes: crate::Routes::default(),
        project: entry.id.clone(),
        run: "ask-1".into(),
        system_one: Some(cc_models::OllamaSystemOne::new(client, S1)),
        routed: Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: Default::default(),
        embedding: app.embedding(),
        levers,
        readers: Default::default(),
        lost: Default::default(),
        work: Default::default(),
        dialog: Default::default(),
    };
    let book = cc_core::HandleBook::default();
    let search = async |query: &str| {
        let call = cc_tools::ToolCall {
            id: cc_core::EffectId(1),
            name: "search_project".into(),
            args: json!({"query": query}),
        };
        performer
            .tool(call, &book, None)
            .await
            .expect("searched")
            .text
    };
    let question = "When is the opening?";

    // Before the run, the question's first passages, as an ask finds them.
    let first = {
        let store = performer.store.lock().expect("lock");
        app.fused_passages_once(
            &performer.asked_once,
            &levers,
            &store,
            &[],
            question,
            crate::work::RERANK_DEPTH,
        )
        .expect("its passages")
    };
    assert_eq!(first.len(), 3, "by words two, by meaning the third");
    assert_eq!(embedded(&log), [question]);
    assert_eq!(performer.asked_once.searches(), 1);

    // The run's search of the same words: nothing embedded, nothing searched; reordered once.
    let shown = search(question).await;
    assert!(shown.contains("The opening moved to May."), "{shown}");
    assert_eq!(embedded(&log), [question], "not embedded again");
    assert_eq!(performer.asked_once.searches(), 1, "not searched again");
    assert_eq!(reordered(), 3, "each passage put to System One once");
    // And again: nor reordered.
    assert_eq!(search(question).await, shown);
    assert_eq!(embedded(&log), [question]);
    assert_eq!(performer.asked_once.searches(), 1);
    assert_eq!(reordered(), 3, "System One's order is kept");

    // The same words set out another way, as a question typed over two lines is, are the same
    // search: the run's own search rebuilds them a space apart.
    let passages = |out: &str| out.split_once('\n').map(|(_, rest)| rest.to_string());
    assert_eq!(
        passages(&search("When is  the\nopening?").await),
        passages(&shown)
    );
    assert_eq!(embedded(&log), [question]);
    assert_eq!(performer.asked_once.searches(), 1);
    assert_eq!(reordered(), 3);

    // Other words are another search: embedded once and searched once, however often they are asked.
    let other = "When does the café serve lunch?";
    let lunch = search(other).await;
    assert!(
        lunch.contains("} cafe.md") && lunch.starts_with("3 passages match"),
        "{lunch}"
    );
    assert_eq!(search(other).await, lunch);
    assert_eq!(embedded(&log), [question, other]);
    assert_eq!(performer.asked_once.searches(), 2);
    assert_eq!(reordered(), 6);

    // A passage changes: what was found for the question no longer stands, so it is searched and
    // reordered again, and the passage is shown as it now reads. Its vector is the one it had.
    std::fs::write(
        folder.join("note.md"),
        "# Note\n\nThe opening moved to June.",
    )
    .expect("write");
    {
        let store = performer.store.lock().expect("lock");
        cc_ingest::map_folder(&folder, &store, |_| {}).expect("mapped again");
    }
    let again = search(question).await;
    assert!(again.contains("The opening moved to June."), "{again}");
    assert!(!again.contains("moved to May"), "{again}");
    assert_eq!(
        embedded(&log),
        [question, other],
        "the same words: no new vector"
    );
    assert_eq!(performer.asked_once.searches(), 3, "searched again");
    assert!(reordered() > 6, "and reordered again");
}
