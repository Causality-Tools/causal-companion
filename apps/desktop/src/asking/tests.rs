//! Asking, end to end on a stub Ollama with scripted answers, over a temp data folder and
//! `MockKeychain`. Each asserts what the window is handed.

use super::*;
use crate::commands::new_project;
use crate::testing::{core, demo_folder, mapped_with_a_model};
use cc_egress::testing::{ChatScript, StubServer};
use cc_store::testing::TempDir;

const PLAN: &str = r#"{"approach":"Find who decided the opening date.","look_for":["the decision"],"tools":["resolve","neighbourhood"]}"#;
const ROUND_1: &str = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find her"}]}"#;
const ROUND_2: &str = r#"{"step":"call_tools","calls":[{"name":"neighbourhood","args":{"node":"N1"},"why":"what she decided"}]}"#;
const ANSWER: &str = r#"{"step":"final_answer","claims":[
  {"text":"Helen Okafor decided the opening date.","cites":["E1","E1"]},
  {"text":"The opening date was hers to set.","cites":["E1"]},
  {"text":"The lens was damaged.","cites":["ev_9"]}],"caveats":[]}"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_streams_its_steps_and_comes_back_with_numbered_sources_and_a_caveat() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-answer").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;
    for reply in [PLAN, ROUND_1, ROUND_2, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }

    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    let asked = ask(
        &core,
        project.clone(),
        "What led to the delay, and who decided it?".into(),
        Cancel::new(),
        move |f| sink.lock().expect("frames").push(f),
    )
    .await
    .expect("asked");
    let frames = frames.lock().expect("frames").clone();

    assert!(frames.iter().any(|f| matches!(f,
        TurnFrame::StepStarted { role: Some(r), model: Some(m), host: Some(_), .. }
            if r == "planner and answerer" && m == "qwen3.8:27b")));
    assert!(
        frames
            .iter()
            .any(|f| matches!(f, TurnFrame::ToolCall { name, .. } if name == "resolve"))
    );
    assert!(matches!(
        frames.last(),
        Some(TurnFrame::Outcome {
            ending: Ending::Delivered,
            ..
        })
    ));

    assert_eq!(asked.ending, Ending::Delivered);
    assert_eq!(
        asked.words,
        "Done. One claim was left out because nothing read backs it; it is listed as a caveat."
    );
    let answer = asked.answer.expect("an answer");
    assert_eq!(answer.claims.len(), 2);
    assert_eq!(
        answer.claims[0].text,
        "Helen Okafor decided the opening date."
    );
    let c = &answer.claims[0].citations[0];
    assert_eq!(c.title.as_deref(), Some("01-exhibition-plan.md"));
    assert_eq!(c.number, Some(1));
    assert_eq!(
        c.snippet,
        "holds delegated authority to set and change the opening date"
    );
    assert_eq!(
        answer.claims[1].citations[0].number,
        Some(1),
        "one span, one number"
    );
    assert_eq!(
        answer.caveats,
        vec!["Left out because nothing read backs it (it cited a source the run was never shown): The lens was damaged.".to_string()]
    );
    assert!(answer.verification.verified);
    let made = answer.made.expect("how it was made");
    assert_eq!(made.checks[0].name, "Sources");
    assert!(made.checks[0].passed);
    assert!(
        made.checks[0]
            .words
            .starts_with("Verified: each of the 2 claims cites a source the run was shown.")
    );
    assert_eq!(made.answered_by[0].role, "planner and answerer");
    assert_eq!(made.answered_by[0].model, "qwen3.8:27b");
    assert_eq!(made.harness, HARNESS_NOT_RECORDED);
    assert!(!made.reading.words.is_empty());

    // The document opens at the cited span, by the citation's `doc`.
    let text = crate::commands::document_text(&core, project.clone(), c.doc.clone())
        .await
        .expect("text");
    let span: String = text
        .text
        .chars()
        .skip(c.start as usize)
        .take((c.end - c.start) as usize)
        .collect();
    assert_eq!(span, c.snippet);

    // And it reopens as the last answer.
    let last = last_answer(&core, project)
        .await
        .expect("read")
        .expect("kept");
    assert_eq!(last.claims, answer.claims);
    assert_eq!(last.caveats, answer.caveats);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_ask_stops_and_says_so() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-stop").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;

    let asks = Asks::default();
    let cancel = asks.start(&project);
    assert!(asks.cancel(&project));
    let asked = ask(
        &core,
        project.clone(),
        "Who decided?".into(),
        cancel,
        |_| {},
    )
    .await
    .expect("asked");
    assert_eq!(asked.ending, Ending::Stopped);
    assert_eq!(asked.words, "Stopped, with what was done so far kept.");
    assert_eq!(asked.answer, None);
    asks.end(&project);
    assert!(!asks.cancel(&project), "an ended ask is forgotten");
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_chat_model_an_ask_says_what_is_missing() {
    let t = TempDir::new("ask-none").expect("temp");
    let core = core(&t);
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let e = ask(
        &core,
        p.id.clone(),
        "Who decided?".into(),
        Cancel::new(),
        |_| {},
    )
    .await
    .unwrap_err();
    assert!(!e.message.is_empty() && !e.next_step.is_empty(), "{e:?}");
    assert_eq!(last_answer(&core, p.id).await.expect("read"), None);
}
