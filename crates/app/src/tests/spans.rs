//! Story S449 (the Backlog's E28): each step of an ask says where its time went, in counts alone.

use super::pick::project;
use super::*;
use crate::{Fallback, StepSpan};
use serde_json::json;

const PLAN: &str = r#"{"approach":"Answer from the folder.","look_for":["the delay"],"tools":[]}"#;
const WRITTEN: &str =
    r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#;
const QUESTION: &str = "What does the folder say about the delay?";

async fn spans_of(app: &App, entry: &ProjectEntry) -> Vec<StepSpan> {
    let routes = app.routes(app.ask_level(entry)).await.expect("routes");
    app.ask(entry, QUESTION, &routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked")
        .spans
}

/// The reading before the run, each step in order, and the checks after it each have a span. A
/// call's time is counted on the step that made it: the decision model's on the steps that asked
/// it, the chat model's on the step that wrote.
#[tokio::test(flavor = "current_thread")]
async fn each_step_of_an_ask_says_where_its_time_went() {
    let t = TempDir::new("app-s449-spans").expect("temp");
    let (app, entry, stub, s1) = project(&t, "look_up").await;
    // Every decision takes its host 30 ms, and the chat model's one call 60 ms.
    s1.hold("/v1/systemone", 30);
    stub.hold("/api/chat", 60);
    stub.script_chat(ChatScript::answer(WRITTEN));
    let spans = spans_of(&app, &entry).await;

    assert_eq!((spans[0].what.as_str(), spans[0].step), ("reading", None));
    let last = spans.last().expect("a last span");
    assert_eq!((last.what.as_str(), last.step), ("checking", None));
    let steps: Vec<u32> = spans.iter().filter_map(|s| s.step).collect();
    assert_eq!(
        steps.len(),
        spans.len() - 2,
        "only the first and last are no step"
    );
    assert!(steps.len() >= 3, "{spans:?}");
    assert!(
        steps.windows(2).all(|w| w[0] < w[1]),
        "one each, in order: {steps:?}"
    );

    // The chat model wrote once, at the delivery: its 60 ms is on that step, and none of it on the
    // step after.
    let wrote: Vec<usize> = (0..spans.len())
        .filter(|&i| spans[i].what == "deliver")
        .collect();
    assert_eq!(wrote.len(), 1, "{spans:?}");
    let (deliver, after) = (&spans[wrote[0]], &spans[wrote[0] + 1]);
    assert!(deliver.model_ms >= 60 && deliver.wall_ms >= 60, "{spans:?}");
    assert!(after.model_ms < 60, "{spans:?}");
    // The decision model was asked on steps before it, each for 30 ms or more of its host's time;
    // a step that asked it three things at once counts all three, more than the step took.
    let decided: Vec<&StepSpan> = spans[..wrote[0]]
        .iter()
        .filter(|s| s.step.is_some() && s.model_ms >= 30)
        .collect();
    assert!(!decided.is_empty(), "{spans:?}");
    assert!(decided.iter().any(|s| s.model_ms > s.wall_ms), "{spans:?}");
    // This project's decisions are answered by the fallback decision model, and a step it answered
    // says so; a step whose question got no answer says that instead. A step that asked the
    // decision model nothing names no fallback.
    assert!(
        spans
            .iter()
            .any(|s| s.fallback == Some(Fallback::FallbackModel)),
        "{spans:?}"
    );
    for span in &spans {
        match span.what.as_str() {
            "plan" => assert_ne!(span.fallback, Some(Fallback::HandedUp), "{spans:?}"),
            _ => assert_eq!(span.fallback, None, "{spans:?}"),
        }
    }
}

/// A step whose choice was handed up to the chat model says so, in words fixed in code: the pick
/// that handed it up and the plan the chat model then wrote.
#[tokio::test(flavor = "current_thread")]
async fn a_step_handed_up_names_its_fallback_in_fixed_words() {
    let t = TempDir::new("app-s449-handed-up").expect("temp");
    let (app, entry, stub, _s1) = project(&t, "hand_up").await;
    stub.script_chat(ChatScript::answer(PLAN));
    stub.script_chat(ChatScript::answer(WRITTEN));
    let spans = spans_of(&app, &entry).await;
    let handed: Vec<&StepSpan> = spans
        .iter()
        .filter(|s| s.fallback == Some(Fallback::HandedUp))
        .collect();
    assert!(!handed.is_empty(), "{spans:?}");
    for span in &handed {
        assert_eq!(span.what, "plan", "{spans:?}");
        assert!(
            span.words()
                .ends_with("; the choice was handed up to the chat model"),
            "{}",
            span.words()
        );
    }
    // The steps after the plan took no fallback.
    let after = handed.last().and_then(|s| s.step).expect("a step");
    assert!(
        spans
            .iter()
            .filter(|s| s.step > Some(after) || s.what == "checking")
            .all(|s| s.fallback.is_none()),
        "{spans:?}"
    );
}

/// A span holds counts and a reason from a fixed list: no word of a source, of the question or of
/// a reply, no address and no key, whatever the run read.
#[tokio::test(flavor = "current_thread")]
async fn a_span_holds_no_text_of_a_source_and_no_key() {
    let t = TempDir::new("app-s449-nothing-private").expect("temp");
    let (app, entry, stub, s1) = project(&t, "look_up").await;
    stub.script_chat(ChatScript::answer(WRITTEN));
    let spans = spans_of(&app, &entry).await;
    let kept = serde_json::to_value(&spans).expect("json");
    for span in kept.as_array().expect("a list") {
        let fields: Vec<&str> = span
            .as_object()
            .expect("a span")
            .keys()
            .map(String::as_str)
            .collect();
        for field in &fields {
            assert!(
                [
                    "step",
                    "what",
                    "wall_ms",
                    "queue_ms",
                    "model_ms",
                    "retrieval_ms",
                    "database_ms",
                    "fallback"
                ]
                .contains(field),
                "{field}"
            );
        }
        // What the step did is one of the run's own operations, never free text.
        let what = span["what"].as_str().expect("what");
        assert!(
            what.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "{what}"
        );
    }
    let said: String = spans.iter().map(StepSpan::words).collect();
    let text = format!("{kept}{said}");
    for private in [
        "delay",
        "folder say",
        "Saltmere",
        "looked at",
        &stub.url(),
        &s1.url(),
        "127.0.0.1",
        "Bearer",
    ] {
        assert!(!text.contains(private), "{private} is in a span: {text}");
    }
    assert_eq!(kept[0]["what"], json!("reading"));
}
