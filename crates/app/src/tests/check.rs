//! S400, the inversion's test F01 on stubs on this machine: each role's model checked on its host,
//! never from the cache, and each failure named. The live check on the approved hosts runs once at
//! the arc's end. Every text asked is made up.

use super::adopt::open_app;
use super::*;
use crate::check::{KeyState, RoleCheck};

const DECIDER: &str = "pplx-decider-v1.3:27b";

/// The probe's spans, as a decision model counting characters answers them: the words after the
/// probe's accents, emoji and Han characters are at characters 35 to 47.
fn spans() -> serde_json::Value {
    serde_json::json!({
        "who": {"type": "locate", "spans": [
            {"start": 76, "end": 88, "text": "Maria Keller", "score": 0.97}]},
        "signer": {"type": "locate", "spans": [
            {"start": 35, "end": 47, "text": "Maria Keller", "score": 0.97}]},
    })
}

async fn hosts(t: &TempDir) -> (App, StubServer, StubServer) {
    let chat = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&chat);
    let app = open_app(t);
    app.add_host(&chat.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(DECIDER, spans()).await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    (app, chat, s1)
}

fn role<'a>(checks: &'a [RoleCheck], key: &str) -> &'a RoleCheck {
    checks
        .iter()
        .find(|c| c.role == key)
        .unwrap_or_else(|| panic!("{key} in {checks:?}"))
}

fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .count()
}

/// S400, criteria 1 to 3: the decision model shows a choice, a yes or no and a score, Locate places
/// its span over accented and non-Latin text at the right characters, and the chat model writes;
/// each with its identity and interface, a model the chat roles share asked once, and a second check
/// asks again rather than reading the cache.
#[tokio::test(flavor = "current_thread")]
async fn each_roles_model_is_checked_on_its_host_and_never_from_the_cache() {
    let t = TempDir::new("app-s400-check").expect("temp");
    let (app, chat, s1) = hosts(&t).await;
    let before = chats(&chat);
    chat.script_chat(ChatScript::answer("ready"));
    let (level, checks) = app.check_models().await.expect("checked");
    assert_eq!(level, cc_models::Sensitivity::Private);

    let decision = role(&checks, "decision");
    assert!(decision.passed(), "{}", decision.words());
    let d = decision.checked.as_ref().expect("checked");
    assert_eq!(
        (d.model.as_str(), d.protocol.as_str()),
        (DECIDER, "/v1/systemone")
    );
    assert_eq!(d.key, KeyState::NotSet);
    assert!(!d.identity.is_empty());
    assert!(role(&checks, "decision-fallback").checked.is_none());
    let locate = role(&checks, "locate");
    assert!(locate.passed(), "{}", locate.words());
    assert!(
        locate
            .words()
            .ends_with("Locate over accented and non-Latin text: passed (offsets in characters)"),
        "{}",
        locate.words()
    );
    let planner = role(&checks, "planner");
    assert!(planner.passed(), "{}", planner.words());
    let p = planner.checked.as_ref().expect("checked");
    assert_eq!(
        (p.model.as_str(), p.protocol.as_str()),
        ("qwen3.8:27b", "/api/chat")
    );
    assert!(role(&checks, "extractor").passed());
    assert_eq!(chats(&chat) - before, 1, "the roles' one model asked once");
    assert!(
        app.cache()
            .trace()
            .iter()
            .all(|c| c.answered != cc_models::Answered::Cache),
        "nothing from the cache"
    );

    let asked = s1.requests().len();
    chat.script_chat(ChatScript::answer("ready"));
    let (_, again) = app.check_models().await.expect("checked");
    assert!(role(&again, "planner").passed());
    assert_eq!(
        chats(&chat) - before,
        2,
        "asked again, not read from the cache"
    );
    assert!(
        s1.requests().len() > asked,
        "the decision model asked again"
    );
}

/// S400, criterion 4: each failure is a named line, never a silent turn to the chat model: a reply
/// that fails the decision interface's checks fails, never reads as a "no"; an empty generation fails;
/// a host not reached says so.
#[tokio::test(flavor = "current_thread")]
async fn each_failure_is_named_and_never_passed() {
    let t = TempDir::new("app-s400-fail").expect("temp");
    let (app, chat, s1) = hosts(&t).await;
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({"late": {"type": "noul", "noul": 1.7}}),
    );
    chat.script_chat(ChatScript::answer("   "));
    let (_, checks) = app.check_models().await.expect("checked");
    let decision = role(&checks, "decision");
    assert!(!decision.passed());
    assert!(
        decision
            .words()
            .contains("a choice, a yes or no and a score: FAILED ("),
        "{}",
        decision.words()
    );
    let planner = role(&checks, "planner");
    assert!(!planner.passed());
    assert!(
        planner
            .words()
            .ends_with("one short generation: FAILED (it came back empty)"),
        "{}",
        planner.words()
    );

    chat.stop().await;
    let (_, checks) = app.check_models().await.expect("checked");
    let planner = role(&checks, "planner");
    assert!(!planner.passed(), "{}", planner.words());
    assert!(
        planner.words().contains(". Not checked: The model host ")
            && planner.words().contains(" is not answering at "),
        "{}",
        planner.words()
    );
    assert_eq!(
        planner.checked.as_ref().map(|c| c.key),
        Some(KeyState::NotSet)
    );
}
