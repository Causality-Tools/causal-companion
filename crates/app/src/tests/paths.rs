//! The inversion's path tests (S399 onward): each runs the product's normal defaults on stubs on this
//! machine, the chat model refusing every call where none should be needed, and asserts the path
//! from the trace of every model call, answered from the cache or not (`cc_models::paths`). Every
//! file is made up.

use super::adopt::open_app;
use super::focus::{S1, TEXT, answer};
use super::*;
use cc_models::{Answered, paths};

/// S399, criterion 6: today's map of a stated relationship still asks the chat model to extract,
/// the deviation arc I2 corrects (The inversion, A; test F16). With the chat model refusing, each
/// close reading is refused and traced as `extract-part`, after System One's skim. Arc I2 turns this
/// test around: the same map passes `paths::no_chat`.
#[tokio::test(flavor = "current_thread")]
async fn today_a_map_asks_the_chat_model_to_extract_which_arc_i2_turns_around() {
    let t = TempDir::new("app-s399-pin").expect("temp");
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
    stub.refuse_chat();
    let from = app.cache().trace().len();

    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(
        routes.system_one().is_some() && !routes.system_one_off(),
        "the normal defaults: System One first, on"
    );
    let _ = app.extract(&entry, &routes, |_| {}).await;

    let trace = app.cache().trace().split_off(from);
    let fault = paths::no_chat(&trace).expect_err("today's map asks the chat model");
    assert!(
        fault.calls.iter().all(|c| c.answered == Answered::Failed),
        "every chat call refused: {fault}"
    );
    assert!(
        fault.calls.iter().any(|c| c.purpose == "extract-part"),
        "{fault}"
    );
    assert!(paths::asked_for(&trace, "skim").0 >= 1, "{trace:?}");
    assert_eq!(paths::before(&trace, "skim", "extract-part"), Ok(()));
}
