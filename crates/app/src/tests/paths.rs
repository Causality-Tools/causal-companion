//! The inversion's path tests (S399 onward): each runs the product's normal defaults on stubs on this
//! machine, the chat model refusing every call where none should be needed, and asserts the path
//! from the trace of every model call, answered from the cache or not (`cc_models::paths`). Every
//! file is made up.

use super::adopt::open_app;
use super::focus::S1;
use super::*;
use cc_models::{ChatPurpose, paths};

/// A stated cause, made up.
const POSTPONED: &str = "The exhibition was postponed because the safety inspection failed.";

/// What a decision model says of the stated cause, as scripted: the two clauses are events, the
/// passage states a relationship of the pair, the inspection's failure caused the postponement, as
/// the document's own assertion.
fn scripted(s1: &StubServer) {
    let choice = |key: &str, all: &[&str]| {
        let mut p = serde_json::Map::new();
        let rest = 0.03 / (all.len() - 1) as f64;
        for o in all {
            p.insert(
                (*o).into(),
                serde_json::json!(if *o == key { 0.97 } else { rest }),
            );
        }
        serde_json::json!({"type": "choice", "choice": key, "probabilities": p})
    };
    let kinds = [
        "event",
        "person",
        "organisation",
        "place",
        "claim",
        "issue",
        "task",
        "none",
    ];
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({
            "kind_0": choice("event", &kinds),
            "kind_1": choice("event", &kinds),
            "pair_0": choice("stated", &["stated", "none", "thin", "denied"]),
            "way": choice("b_to_a", &["a_to_b", "b_to_a", "both", "unclear"]),
            "stance": choice("asserted", &["asserted", "supposed", "denied", "disputed"]),
            "speaker": choice("source", &["source", "named", "unclear"]),
        }),
    );
    s1.answer_choosing(cc_extract::focus::LINK, "caused, or brought about", 0.95);
}

/// S406, turning S399's pin around (The inversion, A; tests F02 and F16): a cold map of a stated
/// cause, on the product's normal defaults, the chat model refusing every call, finds the two events
/// by code and System One, classifies the link and writes it with the sentence as its evidence. Its
/// trace holds no `extract-part` and no `propose-categories`: the only chat calls are the map's
/// prose (summaries and the Wiki), each refused and none a reason the map fails.
#[tokio::test(flavor = "current_thread")]
async fn a_cold_map_of_a_stated_cause_makes_its_link_with_the_chat_model_refusing() {
    let t = TempDir::new("app-s406-path").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("notice.md"), POSTPONED).expect("write");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    scripted(&s1);
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    stub.refuse_chat();
    let from = app.cache().trace().len();

    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(
        routes.system_one().is_some() && !routes.system_one_off(),
        "the normal defaults: System One first, on"
    );
    let ran = match app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("the map ran")
    {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel => panic!("System One maps with no chat model"),
    };

    let trace = app.cache().trace().split_off(from);
    assert_eq!(
        paths::chat_only(
            &trace,
            &[
                ChatPurpose::SummariseDocument,
                ChatPurpose::SummariseFolders,
                ChatPurpose::WikiDigest,
                ChatPurpose::WikiOverview,
            ],
        ),
        Ok(()),
        "no chat extraction and no category proposal"
    );
    assert_eq!(paths::asked_for(&trace, "extract-part").0, 0);
    assert!(paths::asked_for(&trace, "skim").0 >= 1, "{trace:?}");
    assert_eq!(paths::before(&trace, "skim", "found"), Ok(()));
    assert_eq!(paths::before(&trace, "found", "focus"), Ok(()));
    let found = ran.found.expect("things were found");
    assert_eq!(found.written, 2, "{found:?}");
    let focus = ran.focus.expect("links were classified");
    assert_eq!((focus.written, focus.held), (1, 0), "{focus:?}");
    assert_eq!(ran.report.parts_done, 0, "no part read by the chat model");
    assert!(ran.report.parts_by_code > 0, "{:?}", ran.report);
    assert!(!ran.stopped);

    let store = app.open_project(&entry.id).expect("store");
    let evidence = cc_graph::Graph::new(&store)
        .expect("graph")
        .evidence(&cc_graph::EvidenceOf::Edge {
            from: cc_graph::NodeId::of("EVENT", "the safety inspection failed"),
            kind: "CAUSED".into(),
            to: cc_graph::NodeId::of("EVENT", "The exhibition was postponed"),
        })
        .expect("read");
    assert_eq!(
        evidence
            .iter()
            .map(|e| e.snippet.as_str())
            .collect::<Vec<_>>(),
        vec![POSTPONED],
        "the link stands on the sentence that states it"
    );

    // Mapped again, nothing changed: no decision is asked again, and the chat model reads nothing.
    let again_from = app.cache().trace().len();
    let _ = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("ran again");
    let again = app.cache().trace().split_off(again_from);
    assert_eq!(paths::asked_for(&again, "found").0, 0, "{again:?}");
    assert_eq!(paths::asked_for(&again, "extract-part").0, 0, "{again:?}");
}
