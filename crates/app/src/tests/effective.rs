//! Story S401 (Open stories, E28), the settings a map and a run used, shown. A map's report and an
//! answer's say System One first, the reader's mode, each System One use's mode and each role's model,
//! read from the run itself: the defaults as defaults, a setting the person changed as theirs, an
//! eval arm's as its, and one that could not be read as unknown. The chat model and System One are
//! stubs on this machine, and every file is made up.

use super::adopt::open_app;
use super::focus::{S1, TEXT, answer, ran, reply};
use super::kinds::unmapped;
use super::*;
use crate::effective::{
    By, Effective, FURTHER, PICK, READER, ROUTING, SYSTEM_ONE_FIRST, TRIAGE, effective,
};

const PLAN: &str = r#"{"approach":"Look.","look_for":[],"tools":[],"parts":[]}"#;
const NONE_CLAIMED: &str = r#"{"step":"final_answer","claims":[],"caveats":[]}"#;

fn said(e: &Effective, setting: &str) -> (String, By) {
    let u = e
        .get(setting)
        .unwrap_or_else(|| panic!("{setting} is said"));
    (u.value.clone(), u.by)
}

async fn ask(stub: &StubServer, app: &App, entry: &ProjectEntry, routes: &Routes) -> AnswerReport {
    stub.script_chat(ChatScript::answer(PLAN));
    stub.script_chat(ChatScript::answer(NONE_CLAIMED));
    app.ask(
        entry,
        "Who decided?",
        routes,
        |_| {},
        &cc_host::Cancel::new(),
    )
    .await
    .expect("asked")
    .answer
    .expect("an answer")
}

/// A map's report names every setting at its default and each role's model: the chat roles on the
/// chat host with no fallback, System One and Locate on theirs.
#[tokio::test(flavor = "current_thread")]
async fn a_maps_report_says_each_setting_at_its_default_and_each_roles_model() {
    let t = TempDir::new("app-s401-map").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("sponsors.md"), TEXT).expect("write");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    answer(&s1, "stated");
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(&reply()));
    }
    let mapped = ran(&app, &entry, &routes).await.settings;

    assert_eq!(said(&mapped, SYSTEM_ONE_FIRST), ("on".into(), By::Default));
    assert_eq!(
        said(&mapped, READER),
        (
            "order: every passage is read, in the skim's order".into(),
            By::Default
        ),
        "the reader's default is not changed here"
    );
    assert_eq!(
        said(&mapped, PICK),
        ("picks at a provisional line".into(), By::Default)
    );
    assert_eq!(
        said(&mapped, FURTHER),
        ("stops at a provisional line".into(), By::Default)
    );
    assert_eq!(
        said(&mapped, ROUTING),
        ("acts at a provisional line".into(), By::Default)
    );
    assert_eq!(
        said(&mapped, TRIAGE),
        ("marks at a provisional line".into(), By::Default)
    );
    let s1_line = format!("System One: {S1} on ");
    for (start, end) in [
        ("planner: qwen3.8:27b on ", ", no fallback"),
        ("extractor: qwen3.8:27b on ", ", no fallback"),
        (s1_line.as_str(), ""),
        ("Locate: ", ""),
    ] {
        assert!(
            mapped
                .models
                .iter()
                .any(|m| m.starts_with(start) && m.ends_with(end)),
            "{start}…{end} in {:?}",
            mapped.models
        );
    }
    // The command and the window say these lines, and nothing of a default is unknown.
    let lines = mapped.lines();
    assert!(lines.contains(&"System One first: on (default)".to_string()));
    assert!(!lines.iter().any(|l| l.contains("unknown")), "{lines:?}");
}

/// An answer carries the same record as the app gives for its project and routes, so the window
/// and `harness` read it from one place; a setting the person changed is said as theirs, an eval
/// arm's as its, and System One's uses as not asked where no decision model answers.
#[tokio::test(flavor = "current_thread")]
async fn an_answer_says_the_settings_it_ran_with_and_marks_the_persons_own() {
    let t = TempDir::new("app-s401-ask").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    let store = app.open_project(&entry.id).expect("open");

    let first = ask(&stub, &app, &entry, &routes).await;
    let ran_with = first.settings.clone().expect("recorded");
    assert_eq!(ran_with, app.effective(&store, &routes), "one place");
    assert!(
        ran_with.settings.iter().all(|u| u.by == By::Default),
        "{ran_with:?}"
    );
    assert_eq!(
        said(&ran_with, PICK).0,
        "picks at a provisional line, not asked: no System One model"
    );
    assert!(
        ran_with
            .models
            .iter()
            .any(|m| m.starts_with("System One: none: ")),
        "{:?}",
        ran_with.models
    );
    assert!(ran_with.models.contains(&"Locate: not served".to_string()));

    // Routing held to recording by the person: theirs.
    app.set_harness_setting("routing", "shadow").expect("set");
    let second = ask(&stub, &app, &entry, &routes).await;
    let ran_with = second.settings.expect("recorded");
    assert_eq!(
        said(&ran_with, ROUTING),
        (
            "records only, not asked: no System One model".into(),
            By::You
        )
    );
    assert_eq!(said(&ran_with, TRIAGE).1, By::Default);

    // System One first switched off by the person: theirs, with the routes that follow from it.
    app.set_harness_setting("system_one_first", "off")
        .expect("set");
    let off = app.routes(app.level(&entry)).await.expect("routes");
    let third = ask(&stub, &app, &entry, &off).await;
    let ran_with = third.settings.expect("recorded");
    assert_eq!(said(&ran_with, SYSTEM_ONE_FIRST), ("off".into(), By::You));
    assert_eq!(
        said(&ran_with, FURTHER).0,
        format!(
            "stops at a provisional line, not asked: {}",
            crate::SYSTEM_ONE_OFF
        )
    );

    // An eval's arm that switched a use off: the arm's, never the person's.
    app.set_levers(crate::Levers {
        pick: cc_core::PickMode::Off,
        ..crate::Levers::default()
    });
    let armed = app.effective(&store, &off);
    assert_eq!(
        said(&armed, PICK),
        (
            format!(
                "off: the chat model plans, not asked: {}",
                crate::SYSTEM_ONE_OFF
            ),
            By::Eval
        )
    );
}

/// A project that kept a value of its own from an earlier version (parked since S287) reports the
/// same defaults as a new project, and a setting that cannot be read is said as unknown, never as a
/// default.
#[tokio::test(flavor = "current_thread")]
async fn an_older_project_reports_as_a_new_one_and_an_unread_setting_is_unknown() {
    let t = TempDir::new("app-s401-older").expect("temp");
    let (_stub, app, entry, routes) = unmapped(&t).await;
    let store = app.open_project(&entry.id).expect("open");
    let new = app.effective(&store, &routes);
    app.tighten_harness(&entry, "routing", Some("shadow"))
        .expect("kept as its own");
    let older = app.effective(&store, &routes);
    if !cfg!(feature = "project-harness") {
        assert_eq!(older, new, "a project's own values stay parked");
        assert_eq!(said(&older, ROUTING).1, By::Default);
    }

    let unread = effective(
        &app.levers(),
        Err("the person's file could not be opened"),
        false,
        &routes,
    );
    for setting in [ROUTING, TRIAGE] {
        assert_eq!(
            said(&unread, setting),
            (
                "could not be read: the person's file could not be opened".into(),
                By::Unknown
            )
        );
    }
    assert!(unread.lines().contains(
        &"Routing: could not be read: the person's file could not be opened (unknown)".to_string()
    ));
}
