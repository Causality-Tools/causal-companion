//! Story S100: quarantine beside untrusted text (the Backlog's E15). A lesson learned while a project
//! document, a web page or a tool's output was in its run's context is kept in quarantine and steers
//! no run, an unattended one included, until the person keeps it at review; one drawn only from the
//! person's own words is not quarantined.

use super::harness_page::{ANSWER, PLAN, demo};
use super::*;
use crate::Untrusted;
use cc_graph::{WorkGraph, WorkKind};
use cc_learning::{Confidence, Lesson, Lessons};
use serde_json::{Value, json};

const CUE: &str = "a question about who decided something";
/// The lesson a review writes after a run that read the project's documents.
const BESIDE: &str =
    "look the person up in the map before reading, because the link carries the decision";
/// A lesson drawn only from the person's own words.
const OWN: &str = "plan the lookups before reading, because it saves a round";
const LESSONS: &str = "Lessons from earlier questions asked of this project";

/// The chats a question asked of the demo sent, in order: the question on the stub host, a plan, three
/// lookups, an answer and its repair.
async fn chats_of(
    stub: &StubServer,
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
    question: &str,
) -> (AnswerReport, Vec<String>) {
    let before = stub.requests().len();
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let answer = app
        .ask(entry, question, routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked")
        .answer
        .expect("a delivery");
    let sent = stub.requests()[before..]
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| r.json().to_string())
        .collect();
    (answer, sent)
}

fn own_lesson() -> Lesson {
    Lesson {
        id: cc_learning::lesson_id(CUE, OWN),
        cue: CUE.into(),
        lesson: OWN.into(),
        evidence: vec!["w1".into()],
        confidence: Confidence::Medium,
        run: "ask-own".into(),
        outcome: "w9000".into(),
        beside: Vec::new(),
        quarantined: false,
        unrecorded: false,
    }
}

/// The first chat of a run, its plan's, must be the one that reads the lessons.
fn plan_of(sent: &[String]) -> &str {
    sent.first().expect("the plan's call")
}

/// S100, first criterion: a lesson learned with a project document in the run's context is
/// quarantined and steers no run. With lesson writing on, a run's plan reads the project's lessons
/// that are out of quarantine and never the quarantined one, whether somebody is present or the run
/// is unattended on an allowlist. Kept at the person's review, the next run reads it; discarded, no
/// run does.
#[tokio::test(flavor = "current_thread")]
async fn a_lesson_learned_beside_a_project_document_is_quarantined_and_steers_no_run() {
    let t = TempDir::new("app-quarantine").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);

    // A run that read the project's documents, and the lesson its review writes.
    let (answer, sent) = chats_of(
        &stub,
        &app,
        &entry,
        &routes,
        "What led to the delay, and who decided it?",
    )
    .await;
    assert!(
        sent.iter().all(|c| !c.contains(LESSONS)),
        "the project holds no lesson yet"
    );
    let trail = {
        let store = app.open_project(&entry.id).expect("store");
        // What the run began with is kept on its outcome: its material and the Wiki's index.
        let outcome = WorkGraph::new(&store)
            .expect("work graph")
            .latest(&answer.run, WorkKind::Outcome)
            .expect("outcome")
            .expect("the run's outcome");
        let began = &outcome.props["began_with"];
        assert!(began["material"].as_u64().expect("material") > 0, "{began}");
        assert_eq!(began["orientation"], true);
        assert_eq!(began["history"], false);
        crate::work_graph::review_trail(&store, &answer.run, &answer.question)
            .expect("rows")
            .expect("a delivered run's steps")
    };
    assert_eq!(trail.beside, vec![Untrusted::Document]);
    let plan_step = trail
        .steps
        .iter()
        .find(|s| s.words.starts_with("Planning"))
        .expect("the plan's step")
        .id
        .clone();
    stub.script_chat(ChatScript::answer(
        &json!({"entry": "lesson", "cue": CUE, "lesson": BESIDE, "evidence": [plan_step], "confidence": "high"})
            .to_string(),
    ));
    let reviewed = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed");
    let Reviewed::Kept(quarantined) = &reviewed else {
        panic!("{reviewed:?}");
    };
    assert!(quarantined.quarantined);
    assert_eq!(reviewed.key(), "quarantined");

    // Beside it, a lesson drawn only from the person's own words.
    let own = own_lesson();
    {
        let store = app.open_project(&entry.id).expect("store");
        Lessons::new(&store)
            .expect("lessons")
            .add(&own, false)
            .expect("kept");
        // The person's review lists the quarantined lesson first, and says where each came from.
        let listed = crate::lessons_in(&store).expect("listed");
        assert_eq!(
            listed
                .held
                .iter()
                .map(|h| (h.lesson.lesson.as_str(), h.lesson.quarantined))
                .collect::<Vec<_>>(),
            vec![(BESIDE, true), (OWN, false)]
        );
        assert_eq!(
            listed.held[0].lesson.source_words(),
            "learned with a project document in view"
        );
        assert_eq!(
            listed.held[1].lesson.source_words(),
            "drawn only from your own words"
        );
        assert_eq!(
            listed.usage,
            cc_learning::usage_words(cc_learning::used(&[quarantined.clone(), own.clone()]))
        );
    }

    // The next run's plan reads the person's-words lesson, and no call of the run holds the
    // quarantined one.
    let (_, sent) = chats_of(
        &stub,
        &app,
        &entry,
        &routes,
        "And who set the opening date?",
    )
    .await;
    assert!(
        plan_of(&sent).contains(&format!("{LESSONS} (they say how to go about a question; they state nothing about the project and are never a source to cite):\\n- When {CUE}: {OWN}\\n\\n")),
        "{}",
        plan_of(&sent)
    );
    assert!(sent.iter().all(|c| !c.contains(BESIDE)), "{sent:#?}");
    assert!(
        sent[1..].iter().all(|c| !c.contains(LESSONS)),
        "after the plan no step reads the lessons"
    );

    // An unattended run, on an allowlist with nobody present, reads the same lessons and no others.
    let unattended = app
        .twin()
        .expect("twin")
        .with_allowlist(cc_approvals::Allowlist::new());
    assert!(unattended.lessons_on());
    let (_, sent) = chats_of(
        &stub,
        &unattended,
        &entry,
        &routes,
        "Who had the authority to change the date?",
    )
    .await;
    assert!(plan_of(&sent).contains(OWN), "{}", plan_of(&sent));
    assert!(sent.iter().all(|c| !c.contains(BESIDE)), "{sent:#?}");
    drop(unattended);

    // Kept at the person's review, it leaves quarantine and the next run reads it.
    {
        let store = app.open_project(&entry.id).expect("store");
        let kept = crate::review_lesson(&store, &quarantined.id, true).expect("kept at review");
        assert!(!kept.quarantined);
        // It is no longer the review's to change.
        let AppError::Work(refused) =
            crate::review_lesson(&store, &quarantined.id, false).unwrap_err()
        else {
            panic!("refused");
        };
        assert_eq!(refused.problem, "learning/not-in-quarantine");
    }
    let (_, sent) = chats_of(
        &stub,
        &app,
        &entry,
        &routes,
        "Was the opening date ever changed?",
    )
    .await;
    assert!(
        plan_of(&sent).contains(&format!(
            "- When {CUE}: {BESIDE}\\n- When {CUE}: {OWN}\\n\\n"
        )),
        "{}",
        plan_of(&sent)
    );

    // With lesson writing off, as it is until measured to help, no run reads a lesson.
    app.set_lessons(false);
    let (_, sent) = chats_of(
        &stub,
        &app,
        &entry,
        &routes,
        "When does the exhibition open?",
    )
    .await;
    assert!(sent.iter().all(|c| !c.contains(LESSONS)), "{sent:#?}");
}

/// S100: a quarantined lesson the person discards at review is archived: on no list, read by no run,
/// and a later review that writes the same lesson is refused.
#[tokio::test(flavor = "current_thread")]
async fn a_discarded_lesson_is_read_by_no_run_and_never_written_again() {
    let t = TempDir::new("app-quarantine-discard").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);
    let (answer, _) = chats_of(
        &stub,
        &app,
        &entry,
        &routes,
        "What led to the delay, and who decided it?",
    )
    .await;
    let plan_step = |answer: &AnswerReport| {
        let store = app.open_project(&entry.id).expect("store");
        crate::work_graph::review_trail(&store, &answer.run, &answer.question)
            .expect("rows")
            .expect("a delivered run's steps")
            .steps
            .iter()
            .find(|s| s.words.starts_with("Planning"))
            .expect("the plan's step")
            .id
            .clone()
    };
    let reply = |step: &str| {
        json!({"entry": "lesson", "cue": CUE, "lesson": BESIDE, "evidence": [step], "confidence": "low"})
            .to_string()
    };
    stub.script_chat(ChatScript::answer(&reply(&plan_step(&answer))));
    let Reviewed::Kept(lesson) = app
        .review(&entry, &answer, &routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed")
    else {
        panic!("kept");
    };
    {
        let store = app.open_project(&entry.id).expect("store");
        let gone = crate::review_lesson(&store, &lesson.id, false).expect("discarded");
        assert_eq!(gone.id, lesson.id);
        assert_eq!(crate::lessons_in(&store).expect("listed").held, vec![]);
        let AppError::Work(none) = crate::review_lesson(&store, &lesson.id, true).unwrap_err()
        else {
            panic!("refused");
        };
        assert_eq!(none.problem, "learning/no-such-lesson");
    }
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![]);

    let (second, sent) = chats_of(
        &stub,
        &app,
        &entry,
        &routes,
        "And who set the opening date?",
    )
    .await;
    assert!(sent.iter().all(|c| !c.contains(BESIDE)), "{sent:#?}");
    // The same lesson from a later run's review: refused, and nothing written.
    stub.script_chat(ChatScript::answer(&reply(&plan_step(&second))));
    assert_eq!(
        app.review(&entry, &second, &routes, &cc_host::Cancel::new())
            .await
            .expect("reviewed"),
        Reviewed::Refused(
            "the project already holds that lesson, waiting or discarded at review".into()
        )
    );
    assert_eq!(app.lessons(&entry).expect("lessons"), vec![]);
}

/// S100, second criterion: a lesson drawn only from the person's own words is not quarantined. What a
/// run had in its context is read from its own rows: what it began with, kept on its outcome, and each
/// lookup it made, run or not. A project document, a web page and a tool's output each quarantine,
/// and a run whose outcome does not say what it began with is taken to have begun with the project's
/// documents, as every ask does.
#[tokio::test(flavor = "current_thread")]
async fn a_lesson_from_a_run_that_read_only_the_persons_words_is_not_quarantined() {
    let t = TempDir::new("app-quarantine-own").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    app.set_lessons(true);
    const NOTHING: &str = r#"{"material": 0, "orientation": false, "history": false}"#;
    // One delivered run: a plan, a lookup if any, and its outcome saying what it began with.
    let record = |run: &str, began: Option<&str>, lookup: Option<Value>| {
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
        if let Some(props) = lookup {
            w.add(
                run,
                WorkKind::Step,
                "Reading (step 4)",
                &why("look it up"),
                &props,
            )
            .expect("lookup");
        }
        let mut props =
            json!({"ending": "delivered", "kind": "answer", "verified": true, "supported": 1});
        if let Some(began) = began {
            props["began_with"] = serde_json::from_str(began).expect("json");
        }
        w.add(
            run,
            WorkKind::Outcome,
            "Done.",
            &why("the answer was delivered"),
            &props,
        )
        .expect("outcome");
    };
    let beside = |run: &str| {
        let store = app.open_project(&entry.id).expect("store");
        crate::work_graph::review_trail(&store, run, "How should this be gone about?")
            .expect("rows")
            .expect("a delivered run's steps")
            .beside
    };
    let lookup = |tool: &str, ran: bool| {
        Some(json!({"step": 4, "operation": "investigate", "tool": tool,
            "args": {"query": "the opening"}, "ran": ran}))
    };

    // Only the person's own words: nothing beside the question, and no lookup.
    record("ask-own", Some(NOTHING), None);
    assert_eq!(beside("ask-own"), vec![]);
    // A lookup that did not run counts as one that did: a call that failed part way may have put
    // its tool's own words before the model, and the rows do not tell it from one never made.
    record("ask-failed", Some(NOTHING), lookup("an_add_on_tool", false));
    assert_eq!(beside("ask-failed"), vec![Untrusted::Tool]);
    // A project document: in what the run began with, or shown by one of the app's read tools.
    for (run, began) in [
        (
            "ask-material",
            r#"{"material": 3, "orientation": false, "history": false}"#,
        ),
        (
            "ask-index",
            r#"{"material": 0, "orientation": true, "history": false}"#,
        ),
        (
            "ask-chat",
            r#"{"material": 0, "orientation": false, "history": true}"#,
        ),
    ] {
        record(run, Some(began), None);
        assert_eq!(beside(run), vec![Untrusted::Document], "{run}");
    }
    record("ask-read", Some(NOTHING), lookup("search_project", true));
    assert_eq!(beside("ask-read"), vec![Untrusted::Document]);
    // A web page.
    record("ask-web", Some(NOTHING), lookup(cc_tools::WEB_SEARCH, true));
    assert_eq!(beside("ask-web"), vec![Untrusted::Web]);
    // A tool that is none of the app's own, as an add-on's.
    record("ask-tool", Some(NOTHING), lookup("an_add_on_tool", true));
    assert_eq!(beside("ask-tool"), vec![Untrusted::Tool]);
    // Nothing said of what it began with: taken as the project's documents.
    record("ask-unsaid", None, None);
    assert_eq!(beside("ask-unsaid"), vec![Untrusted::Document]);

    // The review of the run that read only the person's words keeps its lesson out of quarantine,
    // and the next run reads it; the same review of a run that searched the web keeps it in.
    let answer = |run: &str| AnswerReport {
        coverage: Vec::new(),
        settings: None,
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        harness: None,
        run: run.into(),
        question: "How should this be gone about?".into(),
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
    let review = |run: &'static str, rule: &'static str| {
        let (app, entry, routes, stub) = (&app, &entry, &routes, &stub);
        async move {
            let store = app.open_project(&entry.id).expect("store");
            let step =
                crate::work_graph::review_trail(&store, run, "How should this be gone about?")
                    .expect("rows")
                    .expect("steps")
                    .steps[0]
                    .id
                    .clone();
            drop(store);
            stub.script_chat(ChatScript::answer(
                &json!({"entry": "lesson", "cue": CUE, "lesson": rule, "evidence": [step], "confidence": "medium"})
                    .to_string(),
            ));
            app.review(entry, &answer(run), routes, &cc_host::Cancel::new())
                .await
                .expect("reviewed")
        }
    };
    let reviewed = review("ask-own", OWN).await;
    let Reviewed::Kept(own) = &reviewed else {
        panic!("{reviewed:?}");
    };
    assert!(!own.quarantined);
    assert_eq!(own.beside, vec![]);
    assert_eq!(reviewed.key(), "kept");
    assert_eq!(
        reviewed.words(),
        Some(format!("The review kept a lesson: {}", own.words()))
    );
    let reviewed = review("ask-web", BESIDE).await;
    let Reviewed::Kept(web) = &reviewed else {
        panic!("{reviewed:?}");
    };
    assert!(web.quarantined);
    assert_eq!(web.beside, vec![Untrusted::Web]);
    assert_eq!(
        reviewed.words(),
        Some(format!(
            "The review kept a lesson in quarantine, learned with a web page in view; it steers no run until you review it: {}",
            web.words()
        ))
    );
    // The review's step says which.
    let store = app.open_project(&entry.id).expect("store");
    let w = WorkGraph::new(&store).expect("work graph");
    let step_of = |run: &str| {
        w.of_run(run)
            .expect("nodes")
            .into_iter()
            .rfind(|n| n.kind == WorkKind::Step && n.props["operation"] == "review")
            .expect("the review's step")
    };
    assert_eq!(
        step_of("ask-own").words,
        "Reviewed the run: one lesson kept"
    );
    assert_eq!(step_of("ask-own").props["lesson"], "kept");
    assert_eq!(step_of("ask-own").props["beside"], json!([]));
    assert_eq!(
        step_of("ask-web").words,
        "Reviewed the run: one lesson kept in quarantine, learned with a web page in view"
    );
    assert_eq!(step_of("ask-web").props["lesson"], "quarantined");
    assert_eq!(step_of("ask-web").props["beside"], json!(["web"]));
    assert_eq!(
        Lessons::new(&store)
            .expect("lessons")
            .for_run()
            .expect("for a run"),
        vec![own.clone()]
    );
    drop(store);

    let (_, sent) = chats_of(
        &stub,
        &app,
        &entry,
        &routes,
        "What led to the delay, and who decided it?",
    )
    .await;
    assert!(plan_of(&sent).contains(&format!("- When {CUE}: {OWN}\\n")));
    assert!(sent.iter().all(|c| !c.contains(BESIDE)), "{sent:#?}");
}
