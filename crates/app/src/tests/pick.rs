//! Story S373 through the app's own ask: what to look up is System One's pick from the actions code
//! offers, with no plan asked of the chat model; a decision model that is set up and not answering
//! is said in the step list when the chat model plans in its place. The folder is the demo's, the
//! chat model and the decision model stubs, and nothing here leaves this computer.

use super::*;
use cc_core::{Frame, Outcome};
use cc_graph::{WorkGraph, WorkKind};
use serde_json::{Value, json};

const S1: &str = "pplx-decider-flash:4b";

/// A mapped demo project with a chat model and a decision model that gives `way` to every question
/// it is asked. System One's other uses are switched off, so only the pick asks it anything.
pub(super) async fn project(t: &TempDir, way: &str) -> (App, ProjectEntry, StubServer, StubServer) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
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
    app.add_host(&stub.url(), true, |_| {}).await.expect("host");
    let s1 = system_one_host(
        S1,
        json!({"q": {"type": "choice", "choice": way,
            "probabilities": {way: 1.0}, "confidence": 0.8}}),
    )
    .await;
    app.add_host(&s1.url(), true, |_| {})
        .await
        .expect("System One host");
    let folder = demo_in(t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    let entry = app.projects().expect("list").remove(0);
    (app, entry, stub, s1)
}

pub(super) fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .count()
}

const WRITTEN: &str =
    r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#;

/// System One sure to look things up: the look-ups code bound from the question's own words run at
/// once, the chat model is asked once, to write, and the step keeps who picked and what was taken.
#[tokio::test(flavor = "current_thread")]
async fn what_to_look_up_is_system_ones_pick_and_the_chat_model_only_writes() {
    let t = TempDir::new("app-s373-pick").expect("temp");
    let (app, entry, stub, s1) = project(&t, "look_up").await;
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    assert!(routes.system_one().is_some());
    let before = chats(&stub);
    stub.script_chat(ChatScript::answer(WRITTEN));
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &entry,
            "What does the folder say about the delay?",
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    assert_eq!(chats(&stub) - before, 1, "no plan: the writing alone");
    assert!(frames.iter().any(
        |f| matches!(f, Frame::StepStarted { words, role: None, .. } if words == "Choosing what to look up")
    ));
    // System One was shown the look-ups by id, and asked of each whether to take it.
    let states: Vec<String> = s1
        .requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .map(|q| q.json()["state"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        states.iter().any(|s| s.contains(
            "The look-ups code offers:\na1 search the documents for: What does the folder say about the delay?"
        )),
        "{states:?}"
    );
    assert!(
        states
            .iter()
            .any(|s| s.contains("A look-up code offers: search the documents for:")),
        "{states:?}"
    );
    // The step is kept with its pick: the tier, and what was taken.
    let store = app.open_project(&entry.id).expect("open");
    let (all, _) = WorkGraph::new(&store)
        .and_then(|w| w.snapshot(&[]))
        .expect("the work graph");
    let picks: Vec<&Value> = all
        .iter()
        .filter(|n| n.kind == WorkKind::Step && !n.props["pick"].is_null())
        .map(|n| &n.props["pick"])
        .collect();
    assert_eq!(picks.len(), 1, "{picks:?}");
    assert_eq!(picks[0]["tier"], "system_one");
    let took = picks[0]["took"].as_array().expect("what was taken");
    assert!(
        took.iter().any(|a| a
            .as_str()
            .is_some_and(|a| a.starts_with("a1 search the documents for:"))),
        "{took:?}"
    );
    assert!(
        all.iter()
            .any(|n| n.kind == WorkKind::Decision && n.props["use"] == "pick"),
        "its decision is kept as a pick, not as a reading of the task's kind"
    );
    // S415: the gate's judgement of what was found is kept as the gate's, and the harness page
    // counts no reading of the task's kind for a run with routing off.
    assert!(
        all.iter()
            .any(|n| n.kind == WorkKind::Decision && n.props["use"] == "gate"),
        "the gate's decision is kept as the gate's"
    );
    let rows = crate::work_graph::harness_rows(&store).expect("rows");
    assert!(rows.routed.is_empty(), "{:?}", rows.routed);
}

/// Set up and not answering as the question is asked: the chat model plans, and the step list says a
/// plan was written in the decision model's place. With none set up, nothing is asked and nothing
/// is said: the chat model plans as it always did.
#[tokio::test(flavor = "current_thread")]
async fn a_decision_model_that_is_away_hands_the_plan_up_and_the_run_says_so() {
    let t = TempDir::new("app-s373-away").expect("temp");
    let (app, entry, stub, s1) = project(&t, "look_up").await;
    for path in ["/api/tags", "/api/version", "/api/ps"] {
        s1.respond_json(path, 503, &json!({"error": "starting"}));
    }
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    assert!(routes.system_one().is_none() && routes.decision_away().is_some());
    let before = chats(&stub);
    for reply in [
        r#"{"approach":"Answer from the summaries.","look_for":["the delay"],"lookups":[]}"#,
        WRITTEN,
    ] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &entry,
            "What does the folder say about the delay?",
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    assert_eq!(chats(&stub) - before, 2, "the plan, then the writing");
    let said: Vec<&String> = frames
        .iter()
        .filter_map(|f| match f {
            Frame::Noted { words } if words.starts_with("The decision model did not answer") => {
                Some(words)
            }
            _ => None,
        })
        .collect();
    assert_eq!(said.len(), 1, "{frames:?}");
    assert!(
        said[0].ends_with("is not answering), so the chat model plans this run."),
        "{}",
        said[0]
    );
}

/// What code binds the look-ups' arguments from: the things of the map a question's words hold, and
/// the mapped documents it names by their file names. A name the project does not hold gives none.
#[test]
fn the_things_and_mapped_documents_a_question_names_are_resolved_in_the_project() {
    let t = TempDir::new("app-s373-candidates").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = demo_in(&t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    let store = app.open_project(&made.id).expect("open");
    let doc = cc_ingest::documents(&store).expect("documents").remove(0);
    cc_graph::Graph::new(&store)
        .expect("graph")
        .add_node(
            cc_graph::NewNode::new("EVENT", "failure of the furnace").with_evidence(
                cc_graph::NewEvidence {
                    doc_id: doc.id.clone(),
                    start: 0,
                    end: 4,
                    snippet: "fail".into(),
                },
            ),
        )
        .expect("event");
    let found = crate::work::task_candidates(
        &store,
        "Did the failure of the furnace delay what 10-project-log.md records, or the Lamp Room?",
    )
    .expect("candidates");
    assert_eq!(
        found,
        [
            cc_core::Candidate::Thing {
                name: "failure of the furnace".into(),
                links: Vec::new(),
            },
            cc_core::Candidate::Document {
                path: "10-project-log.md".into()
            },
        ]
    );
    assert!(
        crate::work::task_candidates(&store, "What is the weather like?")
            .expect("candidates")
            .is_empty()
    );
}

/// With routing on beside the pick, each decision is kept as what it is: the answer still reports
/// System One's reading of the task's kind. An answer to the pick that names something code did
/// not offer (here the kind's own word) never reaches the run: the decision client refuses it as
/// no answer, and the chat model plans in its place.
#[tokio::test(flavor = "current_thread")]
async fn the_picks_decision_is_never_read_as_the_reading_of_the_tasks_kind() {
    let t = TempDir::new("app-s373-route").expect("temp");
    let (app, entry, stub, _s1) = project(&t, "answer").await;
    app.set_levers(crate::Levers {
        triage: cc_core::TriageMode::Off,
        rerank: false,
        read_whole: false,
        pre_check: false,
        ..crate::Levers::default()
    });
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    for reply in [
        r#"{"approach":"Answer from the summaries.","look_for":["the delay"],"lookups":[]}"#,
        WRITTEN,
    ] {
        stub.script_chat(ChatScript::answer(reply));
    }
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
    let routing = asked
        .answer
        .expect("an answer")
        .routing
        .expect("the reading of the kind");
    assert!(routing.starts_with("System One read this as "), "{routing}");
    // S389: the step says which model on which host decided it.
    assert!(
        routing.contains(&format!(", by the fallback, {S1} on ")),
        "{routing}"
    );
    let store = app.open_project(&entry.id).expect("open");
    let (all, _) = WorkGraph::new(&store)
        .and_then(|w| w.snapshot(&[]))
        .expect("the work graph");
    let pick = all
        .iter()
        .find(|n| n.kind == WorkKind::Step && n.props["pick"]["tier"] == "system_one")
        .expect("the pick's step");
    let why = pick.props["pick"]["handed_up"].as_str().expect("handed up");
    assert!(
        why.contains("`answer` was not offered") && why.ends_with("so the chat model plans"),
        "{why}"
    );
    assert!(pick.props["pick"]["took"].is_null(), "nothing was taken");
    let decisions: Vec<&Value> = all
        .iter()
        .filter(|n| n.kind == WorkKind::Decision)
        .map(|n| &n.props)
        .collect();
    assert_eq!(
        decisions.iter().filter(|p| p["use"] == "pick").count(),
        1,
        "{decisions:?}"
    );
    assert_eq!(
        decisions.iter().filter(|p| p["use"].is_null()).count(),
        1,
        "the reading of the kind, kept apart: {decisions:?}"
    );
}

/// S414 (deviation 7): a question that names no thing the map resolves is offered the things the map
/// holds in the passages search found for it, at most three, in the order they come, and the names
/// of the rest come back to be said; a question that names its thing is offered it alone, whatever
/// the passages hold (S383).
#[test]
fn a_question_naming_no_thing_is_offered_those_in_the_passages_search_found() {
    let t = TempDir::new("app-s414-candidates").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = demo_in(&t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    let store = app.open_project(&made.id).expect("open");
    let doc = cc_ingest::documents(&store).expect("documents").remove(0);
    let chunk = cc_ingest::chunks(&store, &doc.id)
        .expect("passages")
        .remove(0);
    let g = cc_graph::Graph::new(&store).expect("graph");
    let names = [
        "the kiln",
        "the furnace",
        "the boiler",
        "the chimney",
        "the vent",
    ];
    for (k, name) in names.iter().enumerate() {
        g.add_node(
            cc_graph::NewNode::new("EVENT", *name).with_evidence(cc_graph::NewEvidence {
                doc_id: doc.id.clone(),
                start: chunk.start + k,
                end: chunk.start + k + 1,
                snippet: "x".into(),
            }),
        )
        .expect("thing");
    }
    let (found, left) = crate::work::task_candidates_with(
        &store,
        "What went wrong with the heating?",
        std::slice::from_ref(&chunk),
    )
    .expect("candidates");
    let thing = |name: &str| cc_core::Candidate::Thing {
        name: name.into(),
        links: Vec::new(),
    };
    assert_eq!(
        found,
        [thing("the kiln"), thing("the furnace"), thing("the boiler")]
    );
    assert_eq!(left, ["the chimney", "the vent"]);
    let (found, left) = crate::work::task_candidates_with(
        &store,
        "What went wrong with the furnace?",
        std::slice::from_ref(&chunk),
    )
    .expect("candidates");
    assert_eq!(found, [thing("the furnace")]);
    assert!(left.is_empty());
}
