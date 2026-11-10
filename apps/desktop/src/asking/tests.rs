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
  {"text":"The lens was damaged.","cites":["ev_999"]}],"caveats":[]}"#;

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
        None,
        Cancel::new(),
        move |f| sink.lock().expect("frames").push(f),
    )
    .await
    .expect("asked");
    let frames = frames.lock().expect("frames").clone();

    assert!(
        frames.iter().any(|f| matches!(f,
        TurnFrame::StepStarted { role: Some(r), model: Some(m), host: Some(h), .. }
            if r == "planner and answerer" && m == "qwen3.8:27b" && h.starts_with("127.0.0.1:"))),
        "a step names its host by the address the person typed, not its id"
    );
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
    // The harness tree it ran on, by its hash's first characters: the pinned core alone here (S030).
    assert_eq!(made.harness, cc_core::PINNED_HASH[..HARNESS_SHOWN]);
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
        None,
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
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .unwrap_err();
    assert!(!e.message.is_empty() && !e.next_step.is_empty(), "{e:?}");
    assert_eq!(last_answer(&core, p.id).await.expect("read"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_document_opens_while_a_slow_ask_is_running_and_the_ask_still_stops() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-slow").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;
    // The planner's call falls silent: the ask waits on it until it is stopped.
    stub.script_chat(ChatScript::answer(PLAN).hanging_after(0));

    let cancel = Cancel::new();
    let asking = {
        let (core, project, cancel) = (core.clone(), project.clone(), cancel.clone());
        tokio::spawn(async move {
            ask(&core, project, "Who decided?".into(), None, cancel, |_| {}).await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(
        !asking.is_finished(),
        "the ask is still waiting on its model"
    );

    let id = project.clone();
    let doc = core
        .read(move |r| {
            let store = r.open_project(&id).map_err(crate::commands::fail)?;
            let docs = cc_ingest::documents(&store).map_err(crate::commands::fail)?;
            Ok(docs
                .into_iter()
                .find(|d| d.kind == "md")
                .expect("a document")
                .id)
        })
        .await
        .expect("listed beside the ask");
    let text = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        crate::commands::document_text(&core, project.clone(), doc),
    )
    .await
    .expect("answered at once, not after the ask")
    .expect("the text");
    assert!(!text.text.is_empty());
    let listed = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        crate::commands::list_projects(&core),
    )
    .await
    .expect("answered at once")
    .expect("listed");
    assert_eq!(
        listed[0].unavailable, None,
        "this app's own job does not lock its views out"
    );

    let stopped_at = std::time::Instant::now();
    cancel.cancel();
    let asked = asking.await.expect("joined").expect("asked");
    assert!(
        stopped_at.elapsed() < std::time::Duration::from_secs(1),
        "stopped within a second"
    );
    assert_eq!(asked.ending, Ending::Stopped);
}

#[tokio::test(flavor = "multi_thread")]
async fn system_one_s_shadow_route_shows_in_how_the_answer_was_made() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-route").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;
    let tev1 = StubServer::ollama("pplx-decider-flash:4b")
        .await
        .expect("System One stub");
    tev1.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    tev1.respond_json(
        "/v1/systemone",
        200,
        &serde_json::json!({"answers": {"q": {"type": "choice", "choice": "answer",
            "probabilities": {"answer": 0.95, "research": 0.03, "draft": 0.01, "general": 0.01},
            "confidence": 0.93}}}),
    );
    crate::commands::add_host(&core, tev1.url(), false, None)
        .await
        .expect("System One host");
    for reply in [PLAN, ROUND_1, ROUND_2, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = ask(
        &core,
        project,
        "Who decided?".into(),
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .expect("asked");
    let made = asked.answer.expect("an answer").made.expect("made");
    let routing = made
        .checks
        .iter()
        .find(|c| c.name == "Task type (System One)")
        .expect("the task type check");
    assert!(routing.passed, "learning never fails an answer");
    assert_eq!(
        routing.words,
        "System One read this as a question to answer (0.93); it is learning from your decisions, not yet choosing."
    );
    // The task's kind is asked as question `q`, beside the other uses of the same model.
    let sent = tev1
        .requests()
        .into_iter()
        .filter(|q| q.path == "/v1/systemone")
        .map(|q| q.json())
        .find(|j| j["questions"].get("q").is_some())
        .expect("System One was asked the task's kind");
    assert_eq!(sent["model"], "pplx-decider-flash:4b");
    assert_eq!(sent["questions"]["q"]["type"], "choice");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_untrusted_host_is_refused_for_a_private_project_in_words_that_say_what_to_do() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-trust").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;
    // A Private project: only hosts trusted with Private may read it (a Shared one may use this host).
    crate::commands::set_sharing(&core, project.clone(), true)
        .await
        .expect("made Private");
    let host = crate::commands::list_hosts(&core)
        .await
        .expect("hosts")
        .remove(0);
    assert!(
        host.trusted_for_private,
        "a host on this computer is trusted when added"
    );

    let hosts = crate::commands::set_host_trust(&core, host.id.clone(), false, false)
        .await
        .expect("untrusted");
    assert!(
        !hosts[0].trusted_for_private,
        "the stored choice is what the window shows"
    );
    let e = ask(
        &core,
        project.clone(),
        "Who decided?".into(),
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(e.problem, "models/no-trusted-host");
    assert_eq!(e.message, "No model host is trusted with Private projects.");
    assert!(e.next_step.contains("Model hosts"), "{}", e.next_step);

    crate::commands::set_host_trust(&core, host.id, true, false)
        .await
        .expect("trusted again");
    for reply in [PLAN, ROUND_1, ROUND_2, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = ask(
        &core,
        project,
        "Who decided?".into(),
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .expect("asked");
    assert_eq!(asked.ending, Ending::Delivered);
}

fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .count()
}

/// S099: an answer's run is reviewed after the answer is handed over, in the background. Lesson writing
/// is off in the app until it is measured to help, and off the review asks no model. On, the review
/// runs on the asker's thread after the question's own work, and a new question stops it at once: the
/// new question is answered without waiting for the review's model.
#[tokio::test(flavor = "multi_thread")]
async fn a_review_follows_the_answer_asks_nothing_while_off_and_a_new_question_stops_it() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-review").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;
    for reply in [PLAN, ROUND_1, ROUND_2, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = ask(
        &core,
        project.clone(),
        "What led to the delay, and who decided it?".into(),
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .expect("asked");
    let run = asked.answer.expect("an answer").run;

    // Off, as the app ships: nothing is asked, whatever a model would say.
    let reviews = Reviews::default();
    let before = chats(&stub);
    let reviewed = review(&core, project.clone(), run.clone(), reviews.switch())
        .await
        .expect("reviewed");
    assert_eq!(reviewed, cc_app::Reviewed::Off);
    assert_eq!(chats(&stub), before, "no model was asked");

    // On, on the asker's own app, where the person's questions run: a review whose model has fallen
    // silent, and a new question. The review is stopped, and the question answered at once.
    core.ask_call(|app, _| {
        app.set_lessons(true);
        Ok(())
    })
    .await
    .expect("switched on");
    stub.script_chat(ChatScript::answer(r#"{"entry":"none"}"#).hanging_after(0));
    let reviewing = {
        let (core, project, cancel) = (core.clone(), project.clone(), reviews.switch());
        tokio::spawn(async move { review(&core, project, run, cancel).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(
        !reviewing.is_finished(),
        "the review is waiting on its model"
    );
    assert_eq!(chats(&stub), before + 1, "the review asked its model");
    for reply in [PLAN, ROUND_1, ROUND_2, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    reviews.stop();
    let again = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        ask(
            &core,
            project.clone(),
            "And who set the opening date?".into(),
            None,
            Cancel::new(),
            |_| {},
        ),
    )
    .await
    .expect("answered, not held behind the review")
    .expect("asked");
    assert_eq!(again.ending, Ending::Delivered);
    assert_eq!(
        reviewing.await.expect("joined").expect("reviewed"),
        cc_app::Reviewed::Stopped
    );

    // The new answer's own review runs under a new switch, to its end: one call, and none kept.
    let before = chats(&stub);
    stub.script_chat(ChatScript::answer(r#"{"entry":"none"}"#));
    let reviewed = review(
        &core,
        project.clone(),
        again.answer.expect("an answer").run,
        reviews.switch(),
    )
    .await
    .expect("reviewed");
    assert_eq!(reviewed, cc_app::Reviewed::None);
    assert_eq!(chats(&stub), before + 1, "one call");
    assert!(!reviews.switch().is_cancelled());
    // A run with no kept answer has nothing to review.
    assert_eq!(
        review(&core, project, "ask-0".into(), reviews.switch())
            .await
            .expect("reviewed"),
        cc_app::Reviewed::None
    );
}
