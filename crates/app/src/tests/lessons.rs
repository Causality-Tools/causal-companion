//! Story S099: at most one cited lesson a run, written by a review after the delivery, and off until
//! switched on (the Backlog's E15).

use super::harness_page::{ANSWER, PLAN, demo};
use super::*;
use cc_graph::{WorkGraph, WorkKind, WorkLink, WorkNode, WorkTarget};
use cc_learning::{Confidence, Trail};
use serde_json::json;

const QUESTION: &str = "What led to the delay, and who decided it?";
const CUE: &str = "a question about who decided something";
const RULE: &str =
    "look the person up in the map before reading, because the link carries the decision";

/// The demo asked its question on the stub host: a plan, three lookups, an answer and its repair.
async fn asked(
    stub: &StubServer,
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
) -> AnswerReport {
    asked_this(stub, app, entry, routes, QUESTION).await
}

async fn asked_this(
    stub: &StubServer,
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
    question: &str,
) -> AnswerReport {
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    app.ask(entry, question, routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked")
        .answer
        .expect("a delivery")
}

fn trail_of(app: &App, entry: &ProjectEntry, answer: &AnswerReport) -> Trail {
    let store = app.open_project(&entry.id).expect("store");
    crate::work_graph::review_trail(&store, &answer.run, &answer.question)
        .expect("rows")
        .expect("a delivered run's steps")
}

/// The id of the step whose line holds `words`.
fn step_showing(trail: &Trail, words: &str) -> String {
    trail
        .steps
        .iter()
        .find(|s| s.line().contains(words))
        .unwrap_or_else(|| panic!("no step shows {words:?} in {:#?}", trail.steps))
        .id
        .clone()
}

/// The review's steps kept for a run, in the order written.
fn review_steps(app: &App, entry: &ProjectEntry, run: &str) -> Vec<WorkNode> {
    let store = app.open_project(&entry.id).expect("store");
    WorkGraph::new(&store)
        .expect("work graph")
        .of_run(run)
        .expect("nodes")
        .into_iter()
        .filter(|n| n.kind == WorkKind::Step && n.props["operation"] == "review")
        .collect()
}

fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .count()
}

fn lesson_reply(rule: &str, evidence: &[&str]) -> String {
    json!({"entry": "lesson", "cue": CUE, "lesson": rule, "evidence": evidence, "confidence": "high"})
        .to_string()
}

/// S099: lesson writing is off until it is switched on. Off, the review after a delivery asks no model
/// and writes nothing: no lesson, and no step.
#[tokio::test(flavor = "current_thread")]
async fn lesson_writing_is_off_by_default_and_off_nothing_is_asked_or_written() {
    let t = TempDir::new("app-lessons-off").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    assert!(!app.lessons_on(), "off until switched on");
    assert!(!Levers::default().lessons);
    let answer = asked(&stub, &app, &entry, &routes).await;
    let before = chats(&stub);
    // A lesson the model would give, were it asked.
    stub.script_chat(ChatScript::answer(&lesson_reply(RULE, &["w1"])));
    let reviewed = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    assert_eq!(reviewed, Reviewed::Off);
    assert_eq!(reviewed.words(), None);
    assert_eq!(chats(&stub), before, "no model was asked");
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![]);
    assert_eq!(app.lessons_waiting(&entry).expect("waiting"), vec![]);
    assert_eq!(review_steps(&app, &entry, &answer.run), vec![]);
    // A twin, as the window's questions run on, takes the switch as it stands.
    assert!(!app.twin().expect("twin").lessons_on());
    app.set_lessons(true);
    assert!(app.twin().expect("twin").lessons_on());
}

/// S099: on, the review after a delivery is one structured call that reads the run's steps as the work
/// graph kept them, and keeps at most one lesson, in `cue · lesson · evidence · confidence` form, citing
/// steps the run took. What it came to is a step after the run's outcome, which is no run of its own on
/// the project's harness page. A second lesson for the same run is refused.
#[tokio::test(flavor = "current_thread")]
async fn on_a_review_keeps_at_most_one_cited_lesson_and_records_its_step() {
    let t = TempDir::new("app-lessons-on").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);
    let answer = asked(&stub, &app, &entry, &routes).await;
    let page_before = {
        let store = app.open_project(&entry.id).expect("store");
        cc_codex::harness_body(&crate::work_graph::harness_rows(&store).expect("rows"))
    };

    // The run as its review reads it: every step by its row's id, the lookups with what they showed.
    let trail = trail_of(&app, &entry, &answer);
    assert_eq!(
        trail.went,
        "delivered and verified, 2 claims standing; the check dropped 1 claim"
    );
    let found = step_showing(
        &trail,
        r#"Reading (step 3): resolve {"name":"Helen Okafor"} showed 1 thing, 0 of them cited by a claim that stood. Why: find her"#,
    );
    let nothing = step_showing(
        &trail,
        r#"Reading (step 3): resolve {"name":"Tomas Brandt"} ran and showed nothing. Why: find him"#,
    );
    step_showing(
        &trail,
        r#"Reading (step 3): neighbourhood {"node":"Helen Okafor"} showed 3 things, 1 of them cited by a claim that stood. Why: what she decided"#,
    );
    step_showing(&trail, "Planning (step 2). Why: ");
    assert_ne!(found, nothing);

    let before = chats(&stub);
    stub.script_chat(ChatScript::answer(&lesson_reply(RULE, &[&found, &nothing])));
    let reviewed = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    let Reviewed::Kept(lesson) = &reviewed else {
        panic!("{reviewed:?}");
    };
    assert_eq!(chats(&stub), before + 1, "one call");
    assert_eq!(lesson.cue, CUE);
    assert_eq!(lesson.lesson, RULE);
    assert_eq!(lesson.evidence, vec![found.clone(), nothing.clone()]);
    assert_eq!(lesson.confidence, Confidence::High);
    assert_eq!(lesson.run, answer.run);
    assert_eq!(
        lesson.words(),
        format!(
            "{CUE} · {RULE} · {found}, {nothing} of {} · high",
            answer.run
        )
    );
    // The run read the project's documents, so its lesson is kept in quarantine (S100).
    assert!(lesson.quarantined);
    assert_eq!(lesson.beside, vec![crate::Untrusted::Document]);
    assert_eq!(
        reviewed.words(),
        Some(format!(
            "The review kept a lesson in quarantine, learned with a project document in view; it steers no run until you review it: {}",
            lesson.words()
        ))
    );
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![lesson.clone()]);

    // What the model was asked: the reviewer's instructions, the question, the steps by id, under the
    // review's schema.
    let sent = stub.requests().last().expect("the review's call").json();
    assert_eq!(sent["messages"][0]["content"], cc_learning::REVIEW);
    let prompt = sent["messages"][1]["content"].as_str().expect("prompt");
    assert_eq!(prompt, cc_learning::prompt(&trail, &[]));
    assert!(
        prompt.starts_with(&format!(
            "The question: \"{QUESTION}\"\nHow it went: delivered"
        )),
        "{prompt}"
    );
    assert_eq!(sent["format"], cc_learning::schema());

    // Its step: after the run's outcome, saying what it came to, with the lesson's id and steps.
    let steps = review_steps(&app, &entry, &answer.run);
    assert_eq!(steps.len(), 1);
    assert_eq!(
        steps[0].words,
        "Reviewed the run: one lesson kept in quarantine, learned with a project document in view"
    );
    assert_eq!(steps[0].props["lesson"], "quarantined");
    assert_eq!(steps[0].props["beside"], json!(["document"]));
    assert_eq!(steps[0].props["id"], lesson.id.as_str());
    assert_eq!(steps[0].props["evidence"], json!([found, nothing]));
    assert_eq!(steps[0].props["meter"]["calls"], 1);
    let store = app.open_project(&entry.id).expect("store");
    let w = WorkGraph::new(&store).expect("work graph");
    let outcome = w
        .latest(&answer.run, WorkKind::Outcome)
        .expect("outcome")
        .expect("the run's outcome");
    assert!(
        w.edges_from(outcome.id)
            .expect("edges")
            .iter()
            .any(|e| e.link == WorkLink::LedTo && e.to == WorkTarget::Work(steps[0].id)),
        "the outcome led to the review"
    );
    // The review is no run: the harness page's rows are as they were, and the review reads no review.
    assert_eq!(
        cc_codex::harness_body(&crate::work_graph::harness_rows(&store).expect("rows")),
        page_before
    );
    drop(store);
    assert_eq!(trail_of(&app, &entry, &answer), trail);

    // At most one a run: another lesson from the same run's review is refused, and kept as a step.
    let another = "plan the lookups before reading, because it saves a round";
    stub.script_chat(ChatScript::answer(&lesson_reply(another, &[&found])));
    let again = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    assert_eq!(
        again,
        Reviewed::Refused("this run already has its lesson; a run writes at most one".into())
    );
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![lesson.clone()]);
    let steps = review_steps(&app, &entry, &answer.run);
    assert_eq!(steps.len(), 2);
    assert_eq!(
        steps[1].words,
        "Reviewed the run: a lesson was refused, since this run already has its lesson; a run writes at most one"
    );
    // The second review was told of the lesson already kept, and not shown it: it is in quarantine
    // (S100).
    let sent = stub.requests().last().expect("the review's call").json();
    let prompt = sent["messages"][1]["content"].as_str().expect("prompt");
    assert!(
        prompt.contains(
            "characters):\n(none yet)\n(1 more waits for the person's review and is not shown.)\n"
        ),
        "{sent}"
    );
    assert!(!prompt.contains(RULE), "{sent}");
}

/// S099: none is the default. A review that answers none writes no lesson, and its step says so.
#[tokio::test(flavor = "current_thread")]
async fn a_review_that_answers_none_writes_none() {
    let t = TempDir::new("app-lessons-none").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);
    let answer = asked(&stub, &app, &entry, &routes).await;
    stub.script_chat(ChatScript::answer(r#"{"entry":"none"}"#));
    let reviewed = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    assert_eq!(reviewed, Reviewed::None);
    assert_eq!(
        reviewed.words().as_deref(),
        Some("The review kept no lesson.")
    );
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![]);
    assert_eq!(app.lessons_waiting(&entry).expect("waiting"), vec![]);
    let steps = review_steps(&app, &entry, &answer.run);
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].words, "Reviewed the run: no lesson");
    assert_eq!(steps[0].props["lesson"], "none");
}

/// S099: a lesson that names what no step it cites shows is refused: nothing is kept but the review's
/// step, which says why. So is one citing a step the run did not take.
#[tokio::test(flavor = "current_thread")]
async fn a_refused_lesson_is_kept_as_a_step_and_nothing_else() {
    let t = TempDir::new("app-lessons-refused").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);
    let answer = asked(&stub, &app, &entry, &routes).await;
    let trail = trail_of(&app, &entry, &answer);
    let found = step_showing(&trail, r#"resolve {"name":"Helen Okafor"} showed "#);
    // The name is one another step shows, which this lesson does not cite.
    stub.script_chat(ChatScript::answer(&lesson_reply(
        "look up Tomas Brandt first, because the map may not hold him",
        &[&found],
    )));
    let reviewed = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    let why = r#"it uses "Tomas Brandt", "Tomas", "Brandt", which no cited step shows"#;
    assert_eq!(reviewed, Reviewed::Refused(why.into()));
    assert_eq!(
        reviewed.words(),
        Some(format!("The review's lesson was refused: {why}."))
    );
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![]);
    assert_eq!(app.lessons_waiting(&entry).expect("waiting"), vec![]);
    let steps = review_steps(&app, &entry, &answer.run);
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].props["lesson"], "refused");
    assert_eq!(steps[0].props["why"], why);
    assert_eq!(
        steps[0].words,
        format!("Reviewed the run: a lesson was refused, since {why}")
    );

    // A second run, its review citing a step of the first: a step this run did not take.
    // (Another question, so that no call of it is answered from the first run's saved replies.)
    let second = asked_this(
        &stub,
        &app,
        &entry,
        &routes,
        "And who set the opening date?",
    )
    .await;
    assert_ne!(
        trail_of(&app, &entry, &second)
            .steps
            .iter()
            .map(|s| s.id.clone())
            .collect::<Vec<_>>(),
        trail.steps.iter().map(|s| s.id.clone()).collect::<Vec<_>>()
    );
    stub.script_chat(ChatScript::answer(&lesson_reply(RULE, &[&found])));
    let reviewed = app
        .review(&entry, &second, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    assert_eq!(
        reviewed,
        Reviewed::Refused(format!("it cites {found}, which this run did not take"))
    );
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![]);
}

/// S099: a run's id is the second it started, so two delivered runs can share one, as when both are
/// answered from the saved replies. Each is known by the row it ended in and has a lesson of its own:
/// the second's is not refused as a second lesson for the first.
#[tokio::test(flavor = "current_thread")]
async fn two_runs_recorded_under_one_id_each_have_their_lesson() {
    let t = TempDir::new("app-lessons-same-second").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);
    let run = "ask-1700000000";
    // One delivered run under the id: a plan, a lookup and its outcome.
    let record = |find: &str| {
        let store = app.open_project(&entry.id).expect("store");
        let w = WorkGraph::new(&store).expect("work graph");
        let why = |words: &str| cc_graph::Reason::or_none(words);
        w.add(
            run,
            WorkKind::Step,
            "Planning (step 2)",
            &why("plan the lookups"),
            &json!({"step": 2, "operation": "plan"}),
        )
        .expect("plan");
        w.add(
            run,
            WorkKind::Step,
            "Reading (step 4)",
            &why(find),
            &json!({"step": 4, "operation": "investigate", "tool": "resolve",
                "args": {"name": "Helen Okafor"}, "ran": true}),
        )
        .expect("lookup");
        w.add(
            run,
            WorkKind::Outcome,
            "Done.",
            &why("the answer was delivered"),
            &json!({"ending": "delivered", "kind": "answer", "verified": true, "supported": 1}),
        )
        .expect("outcome")
        .to_string()
    };
    let answer = AnswerReport {
        coverage: Vec::new(),
        settings: None,
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        harness: None,
        run: run.into(),
        question: "Who decided the opening date?".into(),
        claims: Vec::new(),
        caveats: Vec::new(),
        verified: true,
        supported: 1,
        unsupported: 0,
        verdict: String::new(),
        warnings: Vec::new(),
        reading: String::new(),
        routing: None,
        support: None,
    };

    let first_outcome = record("find her");
    let first_trail = trail_of(&app, &entry, &answer);
    assert_eq!(first_trail.outcome, first_outcome);
    let cited = step_showing(&first_trail, "resolve");
    stub.script_chat(ChatScript::answer(&lesson_reply(RULE, &[&cited])));
    let reviewed = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    let Reviewed::Kept(first) = reviewed else {
        panic!("{reviewed:?}");
    };
    assert_eq!((first.run.as_str(), &first.outcome), (run, &first_outcome));

    // The second run under the same id: its review reads its own steps, and its lesson is kept.
    let second_outcome = record("find her again");
    assert_ne!(second_outcome, first_outcome);
    let second_trail = trail_of(&app, &entry, &answer);
    assert_eq!(second_trail.outcome, second_outcome);
    assert_eq!(
        second_trail.steps.len(),
        2,
        "the first run's review is no step of it"
    );
    assert!(
        second_trail
            .steps
            .iter()
            .all(|s| first_trail.steps.iter().all(|f| f.id != s.id)),
        "nor is any step of the first run"
    );
    let cited = step_showing(&second_trail, "find her again");
    let another = "plan the lookups before reading, because it saves a round";
    stub.script_chat(ChatScript::answer(&lesson_reply(another, &[&cited])));
    let reviewed = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    let Reviewed::Kept(second) = reviewed else {
        panic!("{reviewed:?}");
    };
    assert_eq!(
        (second.run.as_str(), &second.outcome),
        (run, &second_outcome)
    );
    assert_eq!(
        app.lessons(&entry).expect("lessons"),
        vec![first, second.clone()]
    );

    // A second lesson for the second run is still refused.
    stub.script_chat(ChatScript::answer(&lesson_reply(
        "resolve the person before planning, because the map holds the link",
        &[&cited],
    )));
    assert_eq!(
        app.review(&entry, &answer, &routes, &cc_host::Cancel::new())
            .await
            .expect("reviewed"),
        Reviewed::Refused("this run already has its lesson; a run writes at most one".into())
    );
    assert_eq!(app.lessons(&entry).expect("lessons").len(), 2);
    assert_eq!(review_steps(&app, &entry, run).len(), 3);
}

/// S099: the review stops on its switch, as when the person asks again: cancelled before it starts it
/// asks nothing, cancelled while the model answers it ends at once, and either way nothing is written.
#[tokio::test(flavor = "current_thread")]
async fn a_cancelled_review_stops_and_writes_nothing() {
    let t = TempDir::new("app-lessons-stopped").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);
    let answer = asked(&stub, &app, &entry, &routes).await;
    let before = chats(&stub);
    let cancel = cc_host::Cancel::new();
    cancel.cancel();
    let reviewed = app
        .review(&entry, &answer, &routes, &cancel)
        .await
        .expect("reviewed");
    assert_eq!(reviewed, Reviewed::Stopped);
    assert_eq!(chats(&stub), before, "nothing was asked");

    // A model that never finishes its answer, and a cancel while it is asked.
    let trail = trail_of(&app, &entry, &answer);
    let found = step_showing(&trail, r#"resolve {"name":"Helen Okafor"} showed "#);
    stub.script_chat(ChatScript::answer(&lesson_reply(RULE, &[&found])).hanging_after(0));
    let cancel = cc_host::Cancel::new();
    let started = std::time::Instant::now();
    // Cancelled once the model has the request, however loaded the machine is.
    let stopper = async {
        while chats(&stub) == before && started.elapsed() < std::time::Duration::from_secs(5) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        cancel.cancel();
    };
    let (reviewed, ()) = tokio::join!(app.review(&entry, &answer, &routes, &cancel), stopper);
    let reviewed = reviewed.expect("reviewed");
    assert_eq!(reviewed, Reviewed::Stopped);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(chats(&stub), before + 1);
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![]);
    assert_eq!(review_steps(&app, &entry, &answer.run), vec![]);
}

/// S099: a review whose call fails never fails anything else: it is said, kept as a step, and no lesson
/// is written.
#[tokio::test(flavor = "current_thread")]
async fn a_review_whose_call_fails_is_a_step_and_no_lesson() {
    let t = TempDir::new("app-lessons-failed").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);
    let answer = asked(&stub, &app, &entry, &routes).await;
    stub.script_chat(ChatScript::error(500, "the model fell over"));
    let reviewed = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("a failed call is no error");
    let Reviewed::Failed(why) = &reviewed else {
        panic!("{reviewed:?}");
    };
    assert_eq!(
        reviewed.words(),
        Some(format!("The review did not run. {why}"))
    );
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![]);
    let steps = review_steps(&app, &entry, &answer.run);
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].props["lesson"], "failed");
    assert_eq!(steps[0].words, format!("The run was not reviewed. {why}"));
}

/// S099: a lesson that would take the project's lessons past their cap is not kept by cutting another:
/// it waits, apart from the kept, and its step says so.
#[tokio::test(flavor = "current_thread")]
async fn past_the_cap_a_lesson_waits_and_the_kept_are_untouched() {
    let t = TempDir::new("app-lessons-cap").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);
    let full: Vec<Lesson> = (0..10)
        .map(|i| Lesson {
            id: format!("{i:012}"),
            cue: "a kind of question".into(),
            lesson: "y".repeat(180),
            evidence: vec!["w1".into()],
            confidence: Confidence::Low,
            run: format!("ask-old-{i}"),
            outcome: format!("w{}", 9_000 + i),
            beside: Vec::new(),
            quarantined: false,
            unrecorded: false,
        })
        .collect();
    {
        let store = app.open_project(&entry.id).expect("store");
        let lessons = cc_learning::Lessons::new(&store).expect("lessons");
        for l in &full {
            lessons.add(l, false).expect("kept");
        }
    }
    let answer = asked(&stub, &app, &entry, &routes).await;
    let trail = trail_of(&app, &entry, &answer);
    let found = step_showing(&trail, r#"resolve {"name":"Helen Okafor"} showed "#);
    stub.script_chat(ChatScript::answer(&lesson_reply(RULE, &[&found])));
    let reviewed = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    let Reviewed::Waiting(lesson) = &reviewed else {
        panic!("{reviewed:?}");
    };
    assert_eq!(lesson.lesson, RULE);
    assert_eq!(app.lessons(&entry).expect("lessons"), full);
    assert_eq!(
        app.lessons_waiting(&entry).expect("waiting"),
        vec![lesson.clone()]
    );
    assert_eq!(
        reviewed.words(),
        Some(format!(
            "A lesson waits, since the project's lessons are full; nothing was cut: {}",
            lesson.words()
        ))
    );
    let steps = review_steps(&app, &entry, &answer.run);
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].props["lesson"], "waiting");
    assert!(
        steps[0].props["wanted"].as_u64().expect("wanted") > cc_learning::LESSONS_CAP as u64,
        "{}",
        steps[0].props
    );
    // The review was shown the lessons kept and their use of the cap.
    let sent = stub.requests().last().expect("the review's call").json();
    let prompt = sent["messages"][1]["content"].as_str().expect("prompt");
    assert!(
        prompt.contains(&format!(
            "Lessons already kept for this project ({}):\n- When a kind of question: yyy",
            cc_learning::usage_words(cc_learning::used(&full))
        )),
        "{prompt}"
    );
}

/// S099: a run whose steps are longer than the reviewing model reads is not reviewed: nothing is cut to
/// make it fit, no model is asked, and the review's step says why.
#[tokio::test(flavor = "current_thread")]
async fn a_run_longer_than_the_reviewing_model_reads_is_not_reviewed() {
    let t = TempDir::new("app-lessons-long").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);
    let reviewer = routes.get(Role::Planner).expect("planner");
    let room = cc_core::Limits::prompt_chars_for(reviewer.num_ctx()) as usize;
    {
        let store = app.open_project(&entry.id).expect("store");
        let w = WorkGraph::new(&store).expect("work graph");
        let why =
            cc_graph::Reason::or_none(&"because it was the next thing to look at ".repeat(50));
        for n in 0..=(room / why.as_str().len()) {
            w.add(
                "ask-long",
                WorkKind::Step,
                &format!("Looking into it (step {n})"),
                &why,
                &json!({"step": n, "operation": "investigate"}),
            )
            .expect("step");
        }
        w.add(
            "ask-long",
            WorkKind::Outcome,
            "Done.",
            &why,
            &json!({"ending": "delivered", "kind": "answer", "verified": true, "supported": 1}),
        )
        .expect("outcome");
    }
    let answer = AnswerReport {
        coverage: Vec::new(),
        settings: None,
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        harness: None,
        run: "ask-long".into(),
        question: "What happened?".into(),
        claims: Vec::new(),
        caveats: Vec::new(),
        verified: true,
        supported: 1,
        unsupported: 0,
        verdict: String::new(),
        warnings: Vec::new(),
        reading: String::new(),
        routing: None,
        support: None,
    };
    let before = chats(&stub);
    let reviewed = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    assert_eq!(
        reviewed,
        Reviewed::Failed(
            "The run's steps are longer than qwen3.8:27b reads with room for its reply.".into()
        )
    );
    assert_eq!(chats(&stub), before, "no model was asked");
    let steps = review_steps(&app, &entry, "ask-long");
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].props["lesson"], "failed");
    assert_eq!(
        steps[0].words,
        "The run was not reviewed. The run's steps are longer than qwen3.8:27b reads with room for its reply."
    );
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![]);

    // A run that did not end in a delivery, or kept no steps, has nothing to review.
    for run in ["ask-none", "ask-stopped"] {
        if run == "ask-stopped" {
            let store = app.open_project(&entry.id).expect("store");
            let w = WorkGraph::new(&store).expect("work graph");
            let why = cc_graph::Reason::or_none("the plan");
            w.add(
                run,
                WorkKind::Step,
                "Planning (step 2)",
                &why,
                &json!({"step": 2}),
            )
            .expect("step");
            w.add(
                run,
                WorkKind::Outcome,
                "Stopped.",
                &why,
                &json!({"ending": "stopped"}),
            )
            .expect("outcome");
        }
        let mut other = answer.clone();
        other.run = run.into();
        assert_eq!(
            app.review(&entry, &other, &routes, &cc_host::Cancel::new())
                .await
                .expect("reviewed"),
            Reviewed::None,
            "{run}"
        );
        assert_eq!(review_steps(&app, &entry, run), vec![], "{run}");
    }
    assert_eq!(chats(&stub), before, "no model was asked");
}
