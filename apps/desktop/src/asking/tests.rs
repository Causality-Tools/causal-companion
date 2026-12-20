//! Asking, end to end on a stub Ollama with scripted answers, over a temp data folder opened with
//! keys of the test's own. Each asserts what the window is handed.

use super::*;
use crate::commands::new_project;
use crate::testing::{core, demo_folder, mapped_with_a_model};
use cc_egress::testing::{ChatScript, StubServer};
use cc_store::testing::TempDir;

/// The plan names its two lookups, run at once (S238): the map by name, so no handle is needed first.
const PLAN: &str = r#"{"approach":"Find who decided the opening date.","look_for":["the decision"],"lookups":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find her"},{"name":"neighbourhood","args":{"node":"Helen Okafor"},"why":"what she decided"}]}"#;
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
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }

    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    let asked = ask(
        &core,
        project.clone(),
        "What led to the delay, and who decided it?".into(),
        None,
        None,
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
    // The settings it ran with, the lines `harness` prints (S401), each at its default here.
    assert_eq!(
        made.ran_with.first().map(String::as_str),
        Some("System One first: on (default)")
    );
    assert!(
        made.ran_with
            .iter()
            .any(|l| l.starts_with("planner: qwen3.8:27b on ")),
        "{:?}",
        made.ran_with
    );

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
        None,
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
        None,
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
            ask(
                &core,
                project,
                "Who decided?".into(),
                None,
                None,
                None,
                cancel,
                |_| {},
            )
            .await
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
async fn system_one_s_route_shows_in_how_the_answer_was_made() {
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
    // As a decision model does, it answers the questions a request asks and no others (S359), the
    // test of it when its host is added among them (S360).
    tev1.answers_the_decision_test();
    tev1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({"q": {"type": "choice", "choice": "answer",
            "probabilities": {"answer": 0.95, "research": 0.03, "draft": 0.02},
            "confidence": 0.93}}),
    );
    crate::commands::add_host(&core, tev1.url(), false, None)
        .await
        .expect("System One host");
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = ask(
        &core,
        project,
        "Who decided?".into(),
        None,
        None,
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
    assert!(
        routing.passed,
        "a reading of the task never fails an answer"
    );
    // S361: typed with no kind chosen, the task's kind is System One's choice when it is sure;
    // S389: said with the model and host that chose it.
    assert!(
        routing
            .words
            .starts_with("System One read this as a question to answer (0.93, by the fallback, ")
            && routing.words.ends_with("), and the run worked that way."),
        "{}",
        routing.words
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
        None,
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(e.problem, "models/no-trusted-host");
    assert!(
        e.message
            .starts_with("No model host is trusted with Private projects. ")
            && e.message.ends_with(" was not asked."),
        "{}",
        e.message
    );
    assert!(e.next_step.contains("Settings, Models"), "{}", e.next_step);

    crate::commands::set_host_trust(&core, host.id, true, false)
        .await
        .expect("trusted again");
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = ask(
        &core,
        project,
        "Who decided?".into(),
        None,
        None,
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
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = ask(
        &core,
        project.clone(),
        "What led to the delay, and who decided it?".into(),
        None,
        None,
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
    for _ in 0..200 {
        if chats(&stub) > before {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(
        !reviewing.is_finished(),
        "the review is waiting on its model"
    );
    assert_eq!(chats(&stub), before + 1, "the review asked its model");
    for reply in [PLAN, ANSWER, ANSWER] {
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
            None,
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

/// S101: the improve box. The tip, read before the question is asked, goes by the last answer's meter
/// and says so; the pass is a job of its own, streaming its stages, each with its estimate from the
/// meter of the answer it started from, and what it came to is handed to the window with that estimate
/// beside what it spent and the chosen output, which the project's chat then shows beside the first
/// answer, never in its place.
#[tokio::test(flavor = "multi_thread")]
async fn an_improve_pass_streams_its_stages_and_hands_back_the_chosen_output_beside_the_first() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-improve").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;

    // Before any answer the tip says where the pass stops, and promises no figure.
    let tip = improve_estimate(&core, project.clone())
        .await
        .expect("estimate");
    assert!(!tip.over);
    assert!(
        tip.words
            .contains("gives its own estimate, from this answer's meter, as it starts")
            && tip.words.contains("stops at 160 model calls"),
        "{}",
        tip.words
    );

    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = ask(
        &core,
        project.clone(),
        "What led to the delay, and who decided it?".into(),
        None,
        None,
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .expect("asked");
    let first = asked.answer.expect("an answer");
    let tip = improve_estimate(&core, project.clone())
        .await
        .expect("estimate");
    assert!(
        tip.words.starts_with("About 6 model calls, ")
            && tip
                .words
                .contains("if this answer costs what the last one did (3 model calls, "),
        "{}",
        tip.words
    );

    // The procedure editor proposes a change and the practice editor none; the candidate's run is the
    // first's over again, its edit reaching no prompt yet, so only the check after it asks the host; and
    // the selector chooses the candidate's label.
    stub.script_chat(ChatScript::answer(
        r#"{"edits":[{"path":"approach.md","text":"Look a person up in the map before reading."}],"because":[{"path":"approach.md","step":"S1","note":"the plan chose where to start"}]}"#,
    ));
    stub.script_chat(ChatScript::answer(r#"{"edits":[],"because":[]}"#));
    // The check splits each of the answer's two claims in a call of its own (S435).
    for _ in 0..2 {
        stub.script_chat(ChatScript::error(500, "no check"));
    }
    let candidate = cc_app::PoolEntrant::Candidate(cc_app::Editor::Procedure);
    let label = cc_app::pool_order(vec![cc_app::PoolEntrant::Base, candidate], &first.run)
        .iter()
        .position(|w| *w == candidate)
        .map(|i| ["A", "B"][i])
        .expect("in the pool");
    stub.script_chat(ChatScript::answer(&format!(
        r#"{{"choice":"{label}","reasons":[{{"text":"Its lookup found the link.","steps":["{label}:1"]}}]}}"#
    )));
    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    let passes = Passes::default();
    let (id, cancel) = passes.start(&project);
    let pass = improve(
        &core,
        project.clone(),
        first.run.clone(),
        cancel,
        move |f| sink.lock().expect("frames").push((f.words, f.estimate)),
    )
    .await
    .expect("a pass");
    passes.end(&project, id);
    assert!(!passes.cancel(&project), "an ended pass is forgotten");

    // Every stage comes with the pass's estimate, from the first answer's own meter: the window shows
    // it from the pass's start, and the pass keeps it beside what it spent.
    let frames = frames.lock().expect("frames").clone();
    assert!(
        pass.estimate
            .starts_with("This pass is estimated at 6 model calls, ")
            && pass
                .estimate
                .ends_with("It has its own budget and stops at 160 model calls, 1,600,000 tokens or about 120 minutes."),
        "{}",
        pass.estimate
    );
    assert!(
        frames
            .iter()
            .all(|(_, estimate)| estimate.as_deref() == Some(pass.estimate.as_str())),
        "{frames:?}"
    );
    let frames: Vec<String> = frames.into_iter().map(|(words, _)| words).collect();
    for words in [
        "Asking the procedure editor what it would change",
        "Asking the practice editor what it would change",
        "Running the task on the procedure editor's candidate",
        "Choosing blind among 2 answers",
    ] {
        assert!(
            frames.iter().any(|w| w == words),
            "{words:?} not in {frames:?}"
        );
    }
    assert_eq!(pass.run, first.run);
    assert_eq!(pass.ending, "chosen");
    // With what the pass came to, what came of adopting the chosen candidate (S102).
    assert_eq!(
        pass.words,
        "The answer made on the procedure editor's candidate was chosen, blind, with the first answer in the pool. It is shown beside the first, which stands as it was given. It was adopted for this project as version 1 of its harness, which its next question runs on. Go back, in Memory, restores the harness this project inherits."
    );
    assert_eq!(
        pass.lanes
            .iter()
            .map(|l| (l.editor.as_str(), l.words.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                "The procedure editor",
                "Its run answered: Verified: each of the 2 claims cites a source the run was shown."
            ),
            ("The practice editor", "It proposed no change."),
        ]
    );
    assert_eq!(
        pass.out,
        [
            "The practice editor's candidate: its editor proposed no change, so there was nothing to run."
        ]
    );
    assert_eq!(
        pass.reasons,
        [format!("Its lookup found the link. ({label}:1)")]
    );
    assert!(pass.spent.contains("model calls"), "{}", pass.spent);
    let chosen = pass.chosen.clone().expect("the chosen output");
    assert_eq!(chosen.run, format!("{}-improve-procedure", first.run));
    assert_ne!(chosen.run, first.run);

    // The chat shows the turn's answer as it was given, with the pass and its chosen output beside it.
    let line = chat(&core, project.clone(), None).await.expect("chat");
    assert_eq!(line.len(), 1, "the candidate's run is no turn of the chat");
    let shown = line[0].answer.clone().expect("the first answer");
    assert_eq!(shown.run, first.run);
    assert_eq!(shown.claims, first.claims);
    assert_eq!(line[0].improved, Some(pass));
    let last = last_answer(&core, project.clone())
        .await
        .expect("last")
        .expect("an answer");
    assert_eq!(
        last.run, first.run,
        "the first answer is still the last answer"
    );
}

/// S101: the pass has its own Stop, which is not the question's: stopping the pass leaves a question
/// running, and stopping the question leaves the pass. A new question stops every pass still running.
#[test]
fn a_pass_has_its_own_stop_and_a_new_question_stops_it() {
    let (asks, passes) = (Asks::default(), Passes::default());
    let asking = asks.start("p1");
    let (_, improving) = passes.start("p1");
    assert!(passes.cancel("p1"));
    assert!(improving.is_cancelled());
    assert!(!asking.is_cancelled(), "the question runs on");

    let (id, improving) = passes.start("p1");
    assert!(asks.cancel("p1"));
    assert!(asking.is_cancelled());
    assert!(!improving.is_cancelled(), "the pass runs on");
    assert!(!passes.cancel("p2"), "no pass runs there");

    // A new question stops every pass, whichever project it is on, and the reviews with them.
    let (_, other) = passes.start("p2");
    let after_answer = AfterAnswer {
        reviews: Reviews::default(),
        passes,
    };
    let reviewing = after_answer.reviews.switch();
    after_answer.stop();
    assert!(improving.is_cancelled() && other.is_cancelled());
    assert!(reviewing.is_cancelled());
    let passes = after_answer.passes;

    // A second pass on a project stops the first, and the first's ending does not forget the second.
    let (second, later) = passes.start("p1");
    passes.end("p1", id);
    assert!(
        passes.cancel("p1"),
        "the later pass is still the one running"
    );
    assert!(later.is_cancelled());
    passes.end("p1", second);
    assert!(!passes.cancel("p1"));
}

/// S101: a pass the person stops ends saying so, and the first result stands: nothing is chosen, and
/// the chat shows the answer as it was given with the stopped pass beside it. Read while it runs, the
/// chat hands the pass back as running, with the stage it is at.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_pass_ends_saying_so_and_the_first_result_stands() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-improve-stop").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = ask(
        &core,
        project.clone(),
        "What led to the delay, and who decided it?".into(),
        None,
        None,
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .expect("asked");
    let first = asked.answer.expect("an answer");

    // The first editor's model has fallen silent; the pass's own Stop ends it within the second.
    stub.script_chat(ChatScript::answer(r#"{"edits":[],"because":[]}"#).hanging_after(0));
    let before = chats(&stub);
    let passes = Arc::new(Passes::default());
    let (_, cancel) = passes.start(&project);
    let improving = {
        let (core, project, run) = (core.clone(), project.clone(), first.run.clone());
        tokio::spawn(async move { improve(&core, project, run, cancel, |_| {}).await })
    };
    for _ in 0..200 {
        if chats(&stub) > before {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(!improving.is_finished(), "the pass is waiting on its model");
    // Read while it runs, as a chat reopened part way: the pass is there as running, at the stage it
    // has reached, with its estimate and each editor's lane in words.
    let line = chat(&core, project.clone(), None).await.expect("chat");
    let running = line[0].improved.clone().expect("the running pass");
    assert_eq!(running.ending, "running");
    assert_eq!(
        running.words,
        "Asking the procedure editor what it would change."
    );
    assert!(
        running.estimate.starts_with("This pass is estimated at "),
        "{}",
        running.estimate
    );
    assert_eq!(
        running
            .lanes
            .iter()
            .map(|l| l.words.as_str())
            .collect::<Vec<_>>(),
        ["Its editor has not answered yet."; 2]
    );
    assert_eq!(running.chosen, None);
    assert!(passes.cancel(&project));
    let pass = tokio::time::timeout(std::time::Duration::from_secs(10), improving)
        .await
        .expect("stopped, not held")
        .expect("joined")
        .expect("a pass");
    assert_eq!(pass.ending, "stopped");
    assert_eq!(pass.words, "The pass was stopped. The first result stands.");
    assert_eq!(pass.chosen, None);
    let line = chat(&core, project.clone(), None).await.expect("chat");
    assert_eq!(
        line[0].answer.as_ref().map(|a| a.run.as_str()),
        Some(first.run.as_str())
    );
    assert_eq!(line[0].improved, Some(pass));
}

/// S083: a reference that was not verified reaches the window beside its claim, in the words the app
/// gave; a claim with none carries nothing.
#[test]
fn an_unverified_reference_is_handed_to_the_window_beside_its_claim() {
    let mark =
        "Reference not verified: \"Tarn et al. (2019)\": it gives no title or DOI to look up.";
    let report: AnswerReport = serde_json::from_value(serde_json::json!({
        "run": "ask-1",
        "question": "What moves the night tide?",
        "claims": [
            {"text": "The tide turns later at night, as Tarn et al. (2019) measured.", "citations": [],
             "references": [mark]},
            {"text": "The harbour is small.", "citations": []}
        ],
        "caveats": [],
        "verified": true,
        "supported": 2,
        "unsupported": 0,
        "verdict": "Verified.",
        "reading": "Read in full."
    }))
    .expect("an answer");
    let view = answer_view(report, words_only("Read in full."), Vec::new());
    assert_eq!(
        view.claims[0].unverified_references,
        Some(vec![mark.to_string()])
    );
    assert_eq!(view.claims[1].unverified_references, None);
    let sent = serde_json::to_value(&view.claims).expect("json");
    assert_eq!(sent[0]["unverifiedReferences"][0], mark);
    assert!(sent[1].get("unverifiedReferences").is_none(), "{sent}");
}

/// S070: a file a tool changed reaches the window on its call, with the number Undo takes, its hashes
/// and its diff; a side with no file has no hash.
#[test]
fn a_changed_file_reaches_the_step_list_with_its_number_and_its_diff() {
    let frame = Frame::Changed {
        effect: cc_core::EffectId(6),
        change: cc_core::FileChange {
            id: 3,
            path: "notes/plan.md".into(),
            before: None,
            after: Some("ab".repeat(32)),
            diff: "--- /dev/null\n+++ b/notes/plan.md\n@@ -0,0 +1,1 @@\n+plan\n".into(),
        },
    };
    let sent = turn_frame(frame, &Routes::default(), &Mutex::new(Vec::new()));
    assert_eq!(
        sent,
        TurnFrame::Changed {
            effect: 6,
            change: cc_ipc::FileChangeView {
                id: 3,
                path: "notes/plan.md".into(),
                before: None,
                after: Some("ab".repeat(32)),
                diff: "--- /dev/null\n+++ b/notes/plan.md\n@@ -0,0 +1,1 @@\n+plan\n".into(),
            },
        }
    );
    let json = serde_json::to_value(&sent).expect("json");
    assert_eq!(json["kind"], "changed");
    assert_eq!(json["change"]["id"], 3);
    assert!(json["change"].get("before").is_none(), "{json}");
}

/// S104: what a turn's question taught the person's profile reaches the window with the turn, to
/// show as "Remembered: …" with Undo, and again when the chat is reopened; undone, the reopened chat
/// no longer shows it and About you no longer holds it. About you gives each typed field with what it
/// may hold, the person's own choice and the Keep learning switch, every word the core's.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_turn_taught_the_profile_reaches_the_thread_with_its_undo() {
    use crate::commands::{
        add_host, forget_preference, keep_learning, profile, set_preference, undo_remembered,
    };
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-profile").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;
    let choice = |key: &str| match key {
        "none" => serde_json::json!({"type": "choice", "probabilities": {"none": 1.0}}),
        _ => serde_json::json!({"type": "choice", "probabilities": {key: 0.95, "none": 0.05}}),
    };
    let s1 = StubServer::ollama("pplx-decider-flash:4b")
        .await
        .expect("stub");
    s1.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    s1.answers_the_decision_test();
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({
            "said_1": choice("length_short"), "said_2": choice("other"), "said_3": choice("none")}),
    );
    add_host(&core, s1.url(), false, None)
        .await
        .expect("System One's host");

    let before = profile(&core).await.expect("profile");
    assert!(before.learning);
    assert_eq!(
        before
            .fields
            .iter()
            .map(|f| (
                f.key.as_str(),
                f.label.as_str(),
                f.value.as_deref(),
                f.options.len()
            ))
            .collect::<Vec<_>>(),
        [
            ("length", "Length", None, 2),
            ("tone", "Tone", None, 2),
            ("lead", "What comes first", None, 2),
            ("dates", "Dates", None, 3),
        ]
    );
    assert_eq!(before.room, "0 of 20 preferences kept in your own words.");
    assert!(
        before
            .note
            .starts_with("How you like work done, remembered from what you say in a chat")
    );

    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = ask(
        &core,
        project.clone(),
        "Keep answers short. Always name the page. Who decided the opening date?".into(),
        None,
        None,
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .expect("asked");
    assert_eq!(asked.not_remembered, None);
    assert_eq!(
        asked
            .remembered
            .iter()
            .map(|r| r.words.as_str())
            .collect::<Vec<_>>(),
        ["you like short answers", "\"Always name the page.\""]
    );
    // Reopened, the chat hands the same back with its turn.
    let line = chat(&core, project.clone(), None).await.expect("chat");
    assert_eq!(line[0].remembered, asked.remembered);
    let held = profile(&core).await.expect("profile");
    assert_eq!(held.fields[0].value.as_deref(), Some("length_short"));
    assert_eq!(held.notes.len(), 1);
    assert_eq!(held.room, "1 of 20 preferences kept in your own words.");

    // Undo, from the thread: that one change alone.
    let undone = undo_remembered(&core, asked.remembered[0].id)
        .await
        .expect("undone");
    assert_eq!(undone.fields[0].value, None);
    assert_eq!(undone.notes.len(), 1);
    let line = chat(&core, project.clone(), None).await.expect("chat");
    assert_eq!(line[0].remembered, asked.remembered[1..]);
    let none = undo_remembered(&core, 9_999).await.expect_err("no such");
    assert_eq!(none.problem, "learning/no-such-profile-change");

    // The person's own choices under About you, and the switch.
    let set = set_preference(&core, "dates".into(), Some("dates_year_first".into()))
        .await
        .expect("set");
    assert_eq!(set.fields[3].value.as_deref(), Some("dates_year_first"));
    let refused = set_preference(&core, "dates".into(), Some("tone_formal".into()))
        .await
        .expect_err("no value of it");
    assert_eq!(refused.problem, "app/no-such-preference");
    let cleared = set_preference(&core, "dates".into(), None)
        .await
        .expect("cleared");
    assert_eq!(cleared.fields[3].value, None);
    let removed = forget_preference(&core, held.notes[0].id)
        .await
        .expect("removed");
    assert!(removed.notes.is_empty());
    // Removed by the person, it is no longer shown in the thread with an undo.
    let line = chat(&core, project.clone(), None).await.expect("chat");
    assert!(line[0].remembered.is_empty());
    let paused = keep_learning(&core, false).await.expect("paused");
    assert!(!paused.learning);
    assert!(paused.note.starts_with("Paused: nothing new is remembered"));
    assert!(keep_learning(&core, true).await.expect("resumed").learning);

    // A profile that cannot be read, holding a value the app does not know: About you says so, and
    // the chat still opens, its turns without their "Remembered" lines.
    core.call(|app, _| {
        let db = app.person().db();
        db.exec(
            "INSERT INTO profile_field (field, value) VALUES ('length', 'length_sung')",
            &[],
        )
        .map_err(fail)?;
        db.exec(
            "UPDATE profile_change SET after = 'length_sung', undone = 0 WHERE field = 'length'",
            &[],
        )
        .map_err(fail)?;
        Ok(())
    })
    .await
    .expect("written");
    assert!(profile(&core).await.is_err());
    let line = chat(&core, project.clone(), None).await.expect("chat");
    assert_eq!(line.len(), 1);
    assert!(line[0].remembered.is_empty());
}

/// S115: a question asked is found by a search of the open project's chat, and its hit opens the chat at
/// its turn; a Private project's hit reaches the window with its title and name only.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_across_chats_finds_a_turn_and_opens_the_chat_at_it() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-search").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = ask(
        &core,
        project.clone(),
        "What led to the delay, and who decided it?".into(),
        None,
        None,
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .expect("asked");

    let found = search_chats(&core, "okafor".into(), false, Some(project.clone()))
        .await
        .expect("searched");
    assert!(found.unsearched.is_empty(), "{:?}", found.unsearched);
    let hit = found.hits.first().expect("a hit");
    assert_eq!(hit.project, project);
    assert_eq!(hit.turn, Some(asked.turn));
    assert_eq!(hit.title, "What led to the delay, and who decided it?");
    assert!(!hit.title_only);
    assert!(
        hit.snippet
            .iter()
            .any(|p| p.hit && p.text.eq_ignore_ascii_case("okafor")),
        "{:?}",
        hit.snippet
    );
    let line = chat(&core, project.clone(), hit.turn).await.expect("chat");
    assert!(line.iter().any(|t| Some(t.id) == hit.turn));

    // A Private project's hit, as the window is handed it.
    let view = chat_search_view(cc_app::ChatSearch {
        hits: vec![cc_app::ChatHit {
            project: "p".into(),
            name: "Quay".into(),
            private: true,
            title: "Who decided?".into(),
            turn: None,
            question: None,
            snippet: Vec::new(),
        }],
        unsearched: Vec::new(),
    });
    let json = serde_json::to_value(&view.hits[0]).expect("json");
    assert_eq!(
        json,
        serde_json::json!({"project": "p", "name": "Quay", "private": true, "title": "Who decided?", "titleOnly": true})
    );
}

/// S194: the open file as a run is shown it: the whole text when short, else the section at the cursor;
/// the selection, or that nothing is selected.
#[test]
fn the_open_file_is_shown_whole_when_short_and_by_its_section_when_long() {
    let short = cc_ipc::OpenFileView {
        file: "Opening delay report.docx".into(),
        outline: vec!["Summary".into(), "Causes".into()],
        selection: "The storm soaked the circuit.".into(),
        section: Some("Causes".into()),
        text: "Summary\nIt was late.\nCauses\nThe storm soaked the circuit.".into(),
        section_text: "Causes\nThe storm soaked the circuit.".into(),
    };
    let words = super::open_words(&short);
    assert_eq!(
        words,
        "File: Opening delay report.docx\nOutline: Summary; Causes\nThe cursor is in the section: Causes\nSelected, what \"this\" means: The storm soaked the circuit.\nAn edit of \"this\" gives the new words for the selection alone: the rest of the file is context, never to be written again.\nIts whole text:\nSummary\nIt was late.\nCauses\nThe storm soaked the circuit.\n"
    );
    let long = cc_ipc::OpenFileView {
        selection: String::new(),
        text: "x".repeat(super::OPEN_WHOLE_CHARS + 1),
        ..short
    };
    let words = super::open_words(&long);
    assert!(words.contains("Nothing is selected.\n"));
    assert!(words.ends_with(
        "It is too long to show whole; the section the cursor is in:\nCauses\nThe storm soaked the circuit.\n"
    ));
    assert!(!words.contains("xxxx"));
}

/// S250: an unchecked result lists no check of its sources, so none shows as failed; it drew on
/// "nothing in the project", said once after its label; and what it read is the sentence alone where
/// the documents' names could not be read, never a key.
#[test]
fn an_unchecked_results_details_show_no_failed_check_and_no_key() {
    let report: AnswerReport = serde_json::from_value(serde_json::json!({
        "run": "ask-1",
        "question": "Rewrite this more plainly",
        "claims": [],
        "caveats": [],
        "verified": false,
        "supported": 0,
        "unsupported": 0,
        "verdict": "Not source-checked.",
        "reading": "Written from the open file alone: nothing in the project was read.",
        "kind": "edit",
        "written": {"title": "", "sections": [{"heading": "", "paragraphs": ["The opening moved to May."]}]}
    }))
    .expect("a result");
    let view = answer_view(
        report,
        words_only("Written from the open file alone."),
        Vec::new(),
    );
    let made = view.made.expect("how it was made");
    assert!(made.checks.is_empty(), "{:?}", made.checks);
    assert_eq!(
        view.drew_on.map(|d| d.words),
        Some("nothing in the project.".to_string())
    );

    // A delivered run whose documents' names cannot be read shows its sentence, and no key.
    let outcome = Outcome::Delivered {
        delivery: cc_core::Delivery::Result {
            done: "Done.".into(),
            files: Vec::new(),
            caveats: Vec::new(),
        },
        verification: cc_core::Verification::unchecked(),
        dropped: Vec::new(),
        cut_short: None,
        reading: cc_core::Reading {
            in_full: vec!["span:doc_edcbd781b88b:195:297".into()],
            ..cc_core::Reading::default()
        },
    };
    let unnamed = reading_of(&outcome, "kept", |_| None);
    assert_eq!(
        unnamed.words,
        "Read in full: everything given with the question."
    );
    assert!(unnamed.in_full.is_empty());
    let named = reading_of(&outcome, "kept", |_| {
        Some(cc_app::ReadNamed {
            in_full: vec!["01-exhibition-plan.md".into()],
            ..cc_app::ReadNamed::default()
        })
    });
    assert_eq!(named.in_full, ["01-exhibition-plan.md"]);
}

/// S249: the line under an answer counts its claims as the support check left them. A tick stands only
/// when every claim is stated by its sources; a claim marked takes it away; where the check did not
/// run, the claims are cited and not checked fact by fact, with no mark.
#[test]
fn the_answers_headline_agrees_with_the_support_check() {
    use cc_ipc::HeadlineMark;
    let report = |marked: usize, support: serde_json::Value| -> AnswerReport {
        let claims: Vec<serde_json::Value> = (0..19)
            .map(|i| {
                if i < marked {
                    serde_json::json!({"text": format!("Claim {i}."), "citations": [],
                        "support": "Not stated by its sources: the date."})
                } else {
                    serde_json::json!({"text": format!("Claim {i}."), "citations": []})
                }
            })
            .collect();
        serde_json::from_value(serde_json::json!({
            "run": "ask-1", "question": "What led to the delay?", "claims": claims, "caveats": [],
            "verified": true, "supported": 19, "unsupported": 0, "verdict": "Verified.",
            "reading": "Read in full.", "kind": "answer", "support": support
        }))
        .expect("an answer")
    };
    let ran = |stated: usize, marked: usize| {
        serde_json::json!({"claims": 19, "stated": stated, "repaired": 11, "withdrawn": 0,
            "marked": marked, "facts": 60, "note": null})
    };
    // Five marked: no tick, and the count is the support check's, never "19 of 19 backed".
    let five = headline_view(&report(5, ran(14, 5))).expect("a headline");
    assert_eq!(five.mark, HeadlineMark::Cross);
    assert_eq!(
        five.words,
        "Sources checked: 14 of 19 claims stated by their sources, 5 marked"
    );
    // Every claim stated: the tick.
    let all = headline_view(&report(0, ran(19, 0))).expect("a headline");
    assert_eq!(all.mark, HeadlineMark::Tick);
    assert_eq!(
        all.words,
        "Sources checked: 19 of 19 claims stated by their sources"
    );
    // Two claims left open, their check not finished (S456): counted apart, neither a tick nor a
    // cross, and not "marked".
    let mut open = report(0, ran(17, 0));
    for c in open.claims.iter_mut().take(2) {
        c.open = Some("Not checked against its sources: the check was stopped.".into());
    }
    let h = headline_view(&open).expect("a headline");
    assert_eq!(h.mark, HeadlineMark::None);
    assert_eq!(
        h.words,
        "Sources checked: 17 of 19 claims stated by their sources, 2 not confirmed"
    );
    assert_eq!(
        answer_view(open.clone(), words_only("Read in full."), Vec::new()).claims[0].open,
        open.claims[0].open
    );
    // Marked and open together: the cross is the marked claims', and each is counted once.
    open.claims[5].support = Some("Not stated by its sources: the date.".into());
    let h = headline_view(&open).expect("a headline");
    assert_eq!(h.mark, HeadlineMark::Cross);
    assert_eq!(
        h.words,
        "Sources checked: 16 of 19 claims stated by their sources, 1 marked, 2 not confirmed"
    );
    // The support check did not run: cited, not checked fact by fact, and no mark.
    let not_run = headline_view(&report(0, serde_json::Value::Null)).expect("a headline");
    assert_eq!(not_run.mark, HeadlineMark::None);
    assert_eq!(
        not_run.words,
        "Sources cited: 19 claims cite a passage the run was shown; not checked fact by fact"
    );
    // One claim cites, in the singular (S356).
    let mut one = report(0, serde_json::Value::Null);
    one.claims.truncate(1);
    assert_eq!(
        headline_view(&one).expect("a headline").words,
        "Sources cited: 1 claim cites a passage the run was shown; not checked fact by fact"
    );
    let no_checker = serde_json::json!({"claims": 19, "stated": 0, "repaired": 0, "withdrawn": 0,
        "marked": 0, "facts": 0, "note": "No model is routed to check the facts."});
    assert_eq!(
        headline_view(&report(0, no_checker)).map(|h| h.mark),
        Some(HeadlineMark::None)
    );
    // A claim the verifier left out takes the tick away too.
    let mut dropped = report(0, ran(19, 0));
    dropped.unsupported = 1;
    let h = headline_view(&dropped).expect("a headline");
    assert_eq!(h.mark, HeadlineMark::Cross);
    assert!(
        h.words
            .ends_with("; 1 more cited nothing the run was shown and was left out as a caveat"),
        "{}",
        h.words
    );
    // The view carries it; an unchecked kind's result has none.
    let view = answer_view(
        report(5, ran(14, 5)),
        words_only("Read in full."),
        Vec::new(),
    );
    assert_eq!(view.headline, Some(five));
    let mut written = report(0, serde_json::Value::Null);
    written.claims.clear();
    written.written = Some(cc_app::Written::default());
    assert_eq!(headline_view(&written), None);
}

/// S253: a skill's name is shown in words, and a started skill says what to give it, by its kind.
#[test]
fn a_skill_is_named_in_words_and_says_what_to_give_it() {
    assert_eq!(skill_words("review-a-document"), "Review a document");
    assert_eq!(skill_words("chronology"), "Chronology");
    assert_eq!(skill_asks("draft"), "What should it write?");
    assert_eq!(
        skill_asks("edit"),
        "What should it change? Leave this empty to review the whole document."
    );
    assert_eq!(
        skill_asks("fill"),
        "Which questions should it answer? Leave this empty for all of them."
    );
    assert_eq!(skill_asks("answer"), "What should it do?");
}

/// F20 (S418): with a decision model set up, an ordinary question asked in the window takes System
/// One's path as the command does: the task's kind read and what to look up picked by System One,
/// each traced under its step, then one writing call; no plan is asked of the chat model.
#[tokio::test(flavor = "multi_thread")]
async fn in_the_window_an_ordinary_question_is_picked_by_system_one_and_written_once() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-f20").expect("temp");
    let core = core(&t);
    let (project, _) = mapped_with_a_model(&core, &stub).await;
    let s1 = StubServer::ollama("pplx-decider-flash:4b")
        .await
        .expect("System One stub");
    s1.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    s1.answers_the_decision_test();
    let sure = |of: &str| serde_json::json!({"type": "choice", "choice": of, "probabilities": {of: 1.0}, "confidence": 0.9});
    s1.answer_offering("research", &sure("answer"));
    s1.answer_offering("look_up", &sure("look_up"));
    s1.answer_offering("take", &sure("take"));
    crate::commands::add_host(&core, s1.url(), false, None)
        .await
        .expect("System One host");
    stub.drop_chat_scripts();
    // The path of a folder past one reading, which the demo's is not (S455).
    core.ask_call(|app, _| {
        app.set_direct(cc_core::DirectMode::Off);
        Ok(())
    })
    .await
    .expect("the usual path");
    // An answer whose every claim cites what the look-ups found, so no repair round follows.
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[{"text":"Helen Okafor decided the opening date.","cites":["E1"]}],"caveats":[]}"#,
    ));
    let chats_before = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .count();
    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    let asked = ask(
        &core,
        project,
        "Who decided the opening date?".into(),
        None,
        None,
        None,
        Cancel::new(),
        move |f| sink.lock().expect("frames").push(f),
    )
    .await
    .expect("asked");
    assert!(
        asked.answer.is_some(),
        "an answer: {:?}",
        frames.lock().expect("frames")
    );
    let steps: Vec<String> = frames
        .lock()
        .expect("frames")
        .iter()
        .filter_map(|f| match f {
            cc_ipc::TurnFrame::StepStarted { words, .. } => Some(words.clone()),
            _ => None,
        })
        .collect();
    let at = |w: &str| steps.iter().position(|s| s == w);
    let (pick, write) = (at("Choosing what to look up"), at("Writing the answer"));
    assert!(
        pick.is_some() && pick < write,
        "System One picks before the writer: {steps:?}"
    );
    let sent: Vec<String> = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .skip(chats_before)
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .collect();
    assert!(
        !sent.iter().any(|b| b.contains("look_for")),
        "no plan asked of the chat model"
    );
    assert_eq!(
        sent.iter().filter(|b| b.contains("final_answer")).count(),
        1,
        "written once"
    );
    // Each decision is kept under its step, as the command's trace shows it.
    let picked = s1
        .requests()
        .into_iter()
        .filter(|q| q.path == "/v1/systemone")
        .map(|q| q.json())
        .filter(|j| j["questions"]["q"]["criteria"].get("look_up").is_some())
        .count();
    assert_eq!(picked, 1, "one pick");
}

/// A copy of the repository's demo folder for the command's project, apart from the window's
/// ([`crate::testing::demo_folder`]): no two data folders share a Working Folder.
fn second_demo_folder(t: &TempDir) -> String {
    let to = t.path().join("command").join("demo-folder");
    std::fs::create_dir_all(&to).expect("dir");
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/demo-folder");
    for e in std::fs::read_dir(from).expect("demo") {
        let e = e.expect("entry");
        if e.path().is_dir() {
            continue;
        }
        std::fs::copy(e.path(), to.join(e.file_name())).expect("copy");
    }
    to.canonicalize().expect("canonical").display().to_string()
}

/// What one `harness` line printed: its exit code, and each JSON line of its output.
fn harness_json(
    args: &[&str],
    kc: &cc_keychain::MockKeychain,
    data: &std::path::Path,
) -> Vec<serde_json::Value> {
    let read = || Ok(String::new());
    let env = cc_cli::Env {
        keychain: kc,
        hardware: None,
        default_data_dir: Some(data.to_path_buf()),
        read_secret: &read,
        parse_in_worker: false,
        tailnet: None,
        deep_map: true,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let argv = ["harness", "--json"]
        .into_iter()
        .chain(args.iter().copied());
    let code = cc_cli::run(argv, &env, &mut out, &mut err);
    let (out, err) = (
        String::from_utf8(out).expect("utf-8"),
        String::from_utf8(err).expect("utf-8"),
    );
    assert_eq!(code, 0, "harness {args:?}\n{out}\n{err}");
    out.lines()
        .map(|l| serde_json::from_str(l).expect("each line is one JSON object"))
        .collect()
}

/// F15 (S446): the same question asked from the `harness` command and from the window, each
/// through its own entry on a data folder of its own, runs the same core: the same harness, the
/// same effective settings, the same calls in the same order, the same claim with the same source,
/// and the same statement of how far the folder is read. The folder is mapped before any model is
/// set up, so every passage is indexed and none read closely: the window's answer says so in the
/// lines `harness project reading` gives.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_and_the_window_ask_alike_and_report_the_same_coverage_and_sources() {
    const ASKED: &str = "What does the folder say about the delay?";
    const WRITTEN: &str = r#"{"step":"final_answer","claims":[{"text":"The opening was postponed because the safety inspection failed.","cites":["ev_1"]}],"caveats":[]}"#;
    let chat = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let s1 = StubServer::ollama("pplx-decider-flash:4b")
        .await
        .expect("System One stub");
    s1.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    s1.answers_the_decision_test();
    // A decision model that answers every point of an ask: a question to answer, not answered by
    // what the run starts from, so look-ups are taken, found enough, and the claim is stated.
    let sure = |of: &str| serde_json::json!({"type": "choice", "choice": of, "probabilities": {of: 1.0}, "confidence": 0.9});
    let noul = |yes: f64| serde_json::json!({"type": "noul", "noul": yes});
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({"q": sure("look_up"), "states": noul(0.97), "answers": noul(0.7), "read": noul(0.1)}),
    );
    for of in ["take", "answer", "does_not", "enough"] {
        s1.answer_offering(of, &sure(of));
    }
    s1.answer_instructed("Do these lines from the project's Wiki", &sure("short"));
    let t = TempDir::new("ask-f15").expect("temp");
    let (chat_url, s1_url) = (chat.url(), s1.url());

    // The command: its own data folder and its own copy of the folder, mapped with no model set up.
    let kc = Arc::new(cc_keychain::MockKeychain::new());
    let data = t.path().join("command-data");
    let folder = second_demo_folder(&t);
    let said = {
        let (kc, data) = (kc.clone(), data.clone());
        tokio::task::spawn_blocking(move || {
            harness_json(&["project", "new", "Demo", "--folder", &folder], &kc, &data);
            harness_json(&["map", "Demo"], &kc, &data);
            harness_json(&["project", "reading", "Demo"], &kc, &data)
        })
        .await
        .expect("the command")
    };
    let statement: Vec<String> =
        serde_json::from_value(said[0]["lines"].clone()).expect("the statement's lines");
    assert_eq!(
        statement,
        [
            "16 passages in 13 documents are indexed by their words.",
            "0 of 16 passages are embedded: the meaning model is not downloaded, so search is by words alone.",
            "No passage is skimmed.",
            "0 of 16 passages are read closely, for the things and links each holds.",
            "Nothing is put off for a later map.",
            "16 passages wait to be read closely.",
            "No host this project may use holds a System One decision model: every passage is read with the chat model.",
        ]
    );

    // The window: the same folder's files, mapped the same way.
    let core = core(&t);
    let project = crate::commands::new_project(&core, "Demo".into(), crate::testing::demo_folder())
        .await
        .expect("made")
        .id;
    crate::commands::map_project(
        &core,
        7,
        project.clone(),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
        |_| true,
    )
    .await
    .expect("mapped");

    // Both then get the same two hosts and are asked the same question.
    // The measuring of a host takes what replies wait and more, so the one answer the chat model
    // is asked to write is queued once the hosts are added.
    crate::testing::script_probe(&chat);
    {
        let (kc, data) = (kc.clone(), data.clone());
        let (chat_url, s1_url) = (chat_url.clone(), s1_url.clone());
        tokio::task::spawn_blocking(move || {
            harness_json(&["host", "add", &chat_url], &kc, &data);
            harness_json(&["host", "add", &s1_url], &kc, &data);
        })
        .await
        .expect("the command");
    }
    chat.drop_chat_scripts();
    chat.script_chat(ChatScript::answer(WRITTEN));
    let said = {
        let (kc, data) = (kc.clone(), data.clone());
        tokio::task::spawn_blocking(move || {
            let asked = harness_json(&["--trace", "ask", "Demo", ASKED], &kc, &data);
            let reading = harness_json(&["project", "reading", "Demo"], &kc, &data);
            (asked, reading)
        })
        .await
        .expect("the command")
    };
    let (asked, reading) = said;
    let by_command: cc_app::AnswerReport = serde_json::from_value(
        asked
            .iter()
            .find(|l| l["kind"] == "answer")
            .unwrap_or_else(|| panic!("an answer: {asked:?}"))["answer"]
            .clone(),
    )
    .expect("the command's answer");
    let commands_calls: Vec<(String, String)> = asked
        .iter()
        .filter(|l| l["kind"] == "traced")
        .map(|l| {
            (
                l["call"]["purpose"]
                    .as_str()
                    .expect("a purpose")
                    .to_string(),
                l["call"]["role"].as_str().expect("a role").to_string(),
            )
        })
        .collect();

    crate::testing::script_probe(&chat);
    crate::commands::add_host(&core, chat_url, false, None)
        .await
        .expect("host");
    crate::commands::add_host(&core, s1_url, false, None)
        .await
        .expect("System One host");
    chat.drop_chat_scripts();
    chat.script_chat(ChatScript::answer(WRITTEN));
    let before = core
        .ask_call(|app, _| Ok(app.cache().trace().len()))
        .await
        .expect("trace");
    let in_window = ask(
        &core,
        project,
        ASKED.into(),
        None,
        None,
        None,
        Cancel::new(),
        |_| {},
    )
    .await
    .expect("asked")
    .answer
    .expect("the window's answer");
    let windows_calls: Vec<(String, String)> = core
        .ask_call(|app, _| Ok(app.cache().trace()))
        .await
        .expect("trace")
        .into_iter()
        .skip(before)
        .map(|c| (c.purpose, c.role))
        .collect();
    let made = in_window.made.as_ref().expect("how it was made");

    // The same core: the same harness, and the same calls in the same order, the decision model
    // asked first and the chat model only to write.
    let harness = by_command.harness.as_deref().expect("the harness");
    assert!(
        !made.harness.is_empty() && harness.starts_with(&made.harness),
        "{harness} / {}",
        made.harness
    );
    // The window's chat then hears the question for the person's profile: a step of the chat once
    // the turn is kept and no part of the run, so the one call the command, which asks in no chat,
    // does not make.
    let heard = ("profile".to_string(), "system-one".to_string());
    // The pick asks which look-ups to take and whether to write in one go, side by side, so the
    // trace holds those in the order their answers came: within such a run of calls made at once
    // there is no order to compare, and each is put in one.
    let at_once = |calls: &[(String, String)]| -> Vec<(String, String)> {
        let together = |c: &(String, String)| c.0 == "pick" || c.0 == "take";
        let mut out = calls.to_vec();
        let mut from = 0;
        while from < out.len() {
            let to = from
                + out[from..]
                    .iter()
                    .take_while(|c| together(c) == together(&out[from]))
                    .count();
            if together(&out[from]) {
                out[from..to].sort();
            }
            from = to;
        }
        out
    };
    assert_eq!(
        at_once(&windows_calls),
        at_once(&[commands_calls.clone(), vec![heard]].concat()),
        "the run's calls are the same, in the same order"
    );
    // The folder fits one reading, so it is written at once (S455): the kind is settled, nothing is
    // picked, and the chat model is asked once.
    let purposes: Vec<&str> = commands_calls.iter().map(|(p, _)| p.as_str()).collect();
    assert!(
        purposes.contains(&"route")
            && !purposes.contains(&"pick")
            && purposes.iter().filter(|p| **p == "write").count() == 1,
        "{purposes:?}"
    );
    assert!(!purposes.contains(&"plan"), "{purposes:?}");
    // The same effective settings, as each says them.
    let settings = by_command.settings.as_ref().expect("settings").lines();
    assert!(!settings.is_empty());
    assert_eq!(settings, made.ran_with);
    // The same claim with the same source: the document and the span it is cited to.
    let commands_sources: Vec<(String, String, usize, usize)> = by_command
        .claims
        .iter()
        .flat_map(|c| {
            c.citations
                .iter()
                .map(|s| (c.text.clone(), s.document.clone(), s.start, s.end))
        })
        .collect();
    let windows_sources: Vec<(String, String, usize, usize)> = in_window
        .claims
        .iter()
        .flat_map(|c| {
            c.citations.iter().map(|s| {
                (
                    c.text.clone(),
                    s.title.clone().expect("the document"),
                    s.start as usize,
                    s.end as usize,
                )
            })
        })
        .collect();
    assert_eq!(commands_sources.len(), 1, "{by_command:?}");
    assert_eq!(commands_sources, windows_sources);
    assert_eq!(
        (by_command.verified, by_command.caveats.clone()),
        (in_window.verification.verified, in_window.caveats.clone())
    );
    // The same coverage, pending said: every passage indexed, none read closely, all waiting. It
    // is the statement `harness project reading` gives, less its line on the decision model.
    assert_eq!(by_command.coverage, made.coverage);
    let reading: Vec<String> =
        serde_json::from_value(reading[0]["lines"].clone()).expect("the statement's lines");
    assert_eq!(by_command.coverage[..], reading[..reading.len() - 1]);
    assert_eq!(
        by_command.coverage,
        [
            "16 passages in 13 documents are indexed by their words.",
            "0 of 16 passages are embedded: the meaning model is not downloaded, so search is by words alone.",
            "0 of 16 passages are skimmed.",
            "0 of 16 passages are read closely, for the things and links each holds.",
            "Nothing is put off for a later map.",
            "16 passages wait to be read closely.",
        ]
    );
}
