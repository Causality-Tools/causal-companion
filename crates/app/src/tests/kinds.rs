//! S181, S182, S183: a task from the window carries a kind. An unchecked kind runs with nothing
//! mapped, delivers with no support check, holds no claims and says "Not source-checked"; a checked
//! kind chosen with nothing mapped is still refused; an open kind is the planner's to choose.

use super::*;
use cc_core::TaskKind;

/// An app with one stub host, and a project over a folder with one file that is not mapped.
async fn unmapped(t: &TempDir) -> (StubServer, App, ProjectEntry, Routes) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("dir");
    std::fs::write(folder.join("plan.md"), "# Plan\n\nThe opening is in May.\n").expect("file");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    (stub, app, entry, routes)
}

const PLAN: &str = r#"{"approach":"Talk it through.","look_for":[],"tools":[],"parts":[]}"#;
const REPLY: &str = r#"{"step":"final_result","done":"A risk register lists each risk with its owner, likelihood, impact and response.","files":[],"caveats":[]}"#;

fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .count()
}

#[tokio::test(flavor = "current_thread")]
async fn a_chat_in_a_project_with_nothing_mapped_replies_and_is_not_source_checked() {
    let t = TempDir::new("app-kind-chat").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    stub.script_chat(ChatScript::answer(PLAN));
    stub.script_chat(ChatScript::answer(REPLY));
    let before = chats(&stub);
    let cancel = cc_host::Cancel::new();
    let (asked, turn) = app
        .ask_in_chat_as(
            &entry,
            "How would I lay out a risk register?",
            &routes,
            None,
            crate::Asking {
                kind: Some(TaskKind::Chat),
                open: None,
            },
            |_| {},
            &cancel,
        )
        .await
        .expect("asked");
    let answer = asked.answer.expect("a result");
    assert_eq!(answer.kind.as_deref(), Some("chat"));
    assert!(!answer.checked());
    assert_eq!(
        answer.written.as_ref().map(|w| w.done.as_str()),
        Some("A risk register lists each risk with its owner, likelihood, impact and response.")
    );
    assert!(answer.claims.is_empty());
    assert_eq!(answer.verdict, "Not source-checked.");
    assert!(answer.support.is_none(), "no support check ran");
    assert_eq!(turn, 1, "kept as the chat's first turn");
    // The plan and the reply, and no checker's call: nothing was verified or checked fact by fact.
    let asked_models: Vec<String> = stub.requests()[..]
        .iter()
        .filter(|r| r.path == "/api/chat")
        .skip(before)
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert!(
        asked_models.len() >= 2 && asked_models[1].contains("final_result"),
        "{} calls",
        asked_models.len()
    );
    assert!(
        asked_models
            .iter()
            .all(|b| !b.contains("You check whether")),
        "no support check"
    );
    // The file it was not asked to change is as it was.
    assert_eq!(
        std::fs::read_to_string(t.path().join("folder/plan.md")).expect("read"),
        "# Plan\n\nThe opening is in May.\n"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn an_answer_chosen_with_nothing_mapped_is_still_refused() {
    let t = TempDir::new("app-kind-refused").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    let before = chats(&stub);
    let cancel = cc_host::Cancel::new();
    let refused = app
        .ask_in_chat_as(
            &entry,
            "What does the plan say?",
            &routes,
            None,
            crate::Asking {
                kind: Some(TaskKind::Answer),
                open: None,
            },
            |_| {},
            &cancel,
        )
        .await;
    assert!(
        matches!(refused, Err(AppError::NotMapped(_))),
        "{refused:?}"
    );
    assert_eq!(chats(&stub), before, "no model was asked");
}

#[tokio::test(flavor = "current_thread")]
async fn an_open_kind_is_the_planners_to_choose() {
    let t = TempDir::new("app-kind-open").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    stub.script_chat(ChatScript::answer(
        r#"{"approach":"Talk it through.","look_for":[],"tools":[],"parts":[],"kind":"chat"}"#,
    ));
    stub.script_chat(ChatScript::answer(REPLY));
    let cancel = cc_host::Cancel::new();
    let (asked, _) = app
        .ask_in_chat_as(
            &entry,
            "How would I lay out a risk register?",
            &routes,
            None,
            crate::Asking::default(),
            |_| {},
            &cancel,
        )
        .await
        .expect("asked");
    let answer = asked.answer.expect("a result");
    assert_eq!(answer.kind.as_deref(), Some("chat"));
    assert!(!answer.checked());
}
