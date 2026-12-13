//! Story S360 through the app's own ask: a decision service of its own (one model, asked at
//! `/v1/decisions`, no model named in a request) holds the decision model, the test made when its
//! host is added keeps how it is asked, and a run's decisions then go to it that way. The folder is
//! the demo's, both hosts are stubs, and nothing here leaves this computer.

use super::*;
use cc_core::Outcome;
use serde_json::json;

const MODEL: &str = "perplexity-ai/pplx-decider-v1.3";

/// A stub of a decision service: what it says of itself, the test's three decisions answered, and
/// every other question answered `way`.
async fn decision_service(way: &str) -> StubServer {
    let stub = StubServer::start().await.expect("stub");
    stub.respond_json(
        "/v1/models",
        200,
        &json!({"object": "list", "data": [{"id": MODEL, "object": "model",
            "capabilities": ["choice", "noul", "score", "locate"]}]}),
    );
    stub.respond_json(
        "/health",
        200,
        &json!({"status": "ready", "model": MODEL, "revision": "0123456789abcdef0123",
            "dtype": "bfloat16", "torch": "2.14.0", "locate": true, "max_length": 32768}),
    );
    stub.answer_questions(
        "/v1/decisions",
        &json!({
            "late": {"type": "noul", "noul": 0.99},
            "topic": {"type": "choice", "choice": "delivery",
                      "probabilities": {"delivery": 0.98, "weather": 0.01, "unknown": 0.01}},
            "clear": {"type": "score", "score": 1.9,
                      "probabilities": {"0": 0.02, "1": 0.06, "2": 0.92}},
            "q": {"type": "choice", "choice": way, "probabilities": {way: 1.0}, "confidence": 0.8}
        }),
    );
    stub
}

#[tokio::test(flavor = "current_thread")]
async fn a_decision_service_of_its_own_takes_a_runs_decisions_as_its_record_says() {
    let t = TempDir::new("app-s360-service").expect("temp");
    let chat = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&chat);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.set_levers(crate::Levers {
        route: cc_core::RouteMode::Off,
        triage: cc_core::TriageMode::Off,
        rerank: false,
        read_whole: false,
        pre_check: false,
        ..crate::Levers::default()
    });
    app.add_host(&chat.url(), true, |_| {}).await.expect("host");
    let service = decision_service("look_up").await;
    let added = app
        .add_host(&service.url(), true, |_| {})
        .await
        .expect("the decision service");
    // The host's test found what it serves and how it is asked.
    let said = added.models[0].decision.join(" ");
    assert!(said.contains("answers decisions"), "{said}");
    assert!(said.contains("revision 0123456789ab"), "{said}");
    assert!(
        said.ends_with("tested on a decision service on torch 2.14.0, bfloat16"),
        "{said}"
    );

    let folder = demo_in(&t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    let entry = app.projects().expect("list").remove(0);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    assert_eq!(
        routes.system_one().map(|r| r.model.as_str()),
        Some(MODEL),
        "the decision role goes to the service"
    );
    let health_before = service
        .requests()
        .iter()
        .filter(|r| r.path == "/health" || r.path == "/v1/models")
        .count();
    chat.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#,
    ));
    let asked = app
        .ask(
            &entry,
            "What does the folder say about the delay?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    let requests = service.requests();
    let decisions: Vec<_> = requests
        .iter()
        .filter(|r| r.path == "/v1/decisions")
        .collect();
    assert!(
        decisions.iter().any(|r| r.json()["state"]
            .as_str()
            .is_some_and(|s| s.contains("The look-ups code offers:"))),
        "the run's pick went to the service"
    );
    assert!(decisions.iter().all(|r| r.json().get("model").is_none()));
    assert!(requests.iter().all(|r| r.path != "/v1/systemone"));
    // Asked as its record says: the run did not ask the service what it is again.
    let health_after = requests
        .iter()
        .filter(|r| r.path == "/health" || r.path == "/v1/models")
        .count();
    assert_eq!(
        health_after, health_before,
        "no question of the host a decision"
    );
}
