//! Story S367 through the app's own ask: a plain fact the map holds is answered from the map's
//! links and the quotes behind them, in a fixed form, with no plan and no writing asked of the chat
//! model; the answer is then checked fact by fact like any other. The folder is the demo's, the
//! chat model and the decision model stubs, and nothing here leaves this computer.

use super::pick::{chats, project};
use super::*;
use cc_core::Outcome;
use serde_json::json;

pub(super) fn sure(of: &str) -> serde_json::Value {
    json!({"type": "choice", "choice": of, "probabilities": {of: 1.0}, "confidence": 0.9})
}

/// A decision quoted in the map: who decided, the event, and the link between them with its quote.
pub(super) fn a_decision_in_the_map(app: &App, entry: &ProjectEntry) {
    let store = app.open_project(&entry.id).expect("open");
    let doc = cc_ingest::documents(&store).expect("documents").remove(0);
    let g = cc_graph::Graph::new(&store).expect("graph");
    let helen = g
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .expect("helen");
    let later = g
        .add_node(cc_graph::NewNode::new("EVENT", "the postponement"))
        .expect("postponement");
    g.add_edge(cc_graph::NewEdge {
        from: helen,
        kind: "DECIDED".into(),
        to: later,
        reason: cc_graph::Reason::new("she wrote to say so").expect("reason"),
        deterministic: false,
        evidence: vec![cc_graph::NewEvidence {
            doc_id: doc.id,
            start: 2,
            end: 30,
            snippet: "the decision to postpone was mine".into(),
        }],
    })
    .expect("decided");
}

/// System One sure the question is a plain fact and sure the link bears on it: code walks the map,
/// fetches the link's quotes, and writes the answer down. The chat model is asked nothing until
/// the answer is checked against its sources, and the answer says what it is.
#[tokio::test(flavor = "current_thread")]
async fn a_plain_fact_is_answered_from_the_map_and_no_model_writes_it() {
    let t = TempDir::new("app-s367-fact").expect("temp");
    let (app, entry, stub, s1) = project(&t, "fact").await;
    s1.answer_offering("take", &sure("leave"));
    s1.answer_offering("bears", &sure("bears"));
    a_decision_in_the_map(&app, &entry);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let before = chats(&stub);
    // The check of the answer's one claim: its facts, then whether its quote states each.
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"facts":["Helen Okafor decided the postponement."]}]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"stated":true,"why":"The passage says so."}"#,
    ));
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &entry,
            "Who decided the postponement?",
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
    assert_eq!(chats(&stub) - before, 2, "only the check of the claim");
    assert!(frames.iter().any(
        |f| matches!(f, cc_core::Frame::StepStarted { words, role: None, .. } if words == "Answering from the map")
    ));
    let answer = asked.answer.expect("an answer");
    assert_eq!(answer.claims.len(), 1, "{:?}", answer.claims);
    assert_eq!(
        answer.claims[0].text,
        "In the map, Helen Okafor is linked to the postponement as \"decided\": she wrote to say so."
    );
    assert!(answer.verified, "{}", answer.verdict);
    assert!(
        answer.caveats.iter().any(|c| c == cc_core::FROM_THE_MAP),
        "{:?}",
        answer.caveats
    );
    let support = answer.support.expect("the claim was checked");
    assert_eq!((support.claims, support.stated), (1, 1), "{support:?}");
}

/// A claim the check corrects is a model's words: the answer no longer says no model wrote it.
#[test]
fn an_answer_from_the_map_that_the_check_corrected_says_so() {
    assert_eq!(
        crate::work::corrected_from_the_map(1),
        "Taken from the map's links as they stand, each with the quotes kept for it; the check against those quotes then corrected one claim's words."
    );
}
