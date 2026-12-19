//! Story S450 through the app's own ask (ADR 0145): a question about a folder whose every passage fits
//! one reading is written from all of it at once. The folder is the demo's, the chat model and the
//! decision model stubs, and nothing here leaves this computer.

use super::pick::{chats, project};
use super::*;
use cc_core::{DirectMode, Frame, Outcome};

const WRITTEN: &str = r#"{"step":"final_answer","claims":[],"caveats":["The folder was read."]}"#;

fn decisions(s1: &StubServer) -> usize {
    s1.requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .count()
}

/// The one chat call of the ask, as it was sent: its instructions and its prompt.
fn sent(stub: &StubServer) -> (String, String) {
    let j = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| r.json())
        .next_back()
        .expect("a chat call");
    let text = |n: usize| {
        j["messages"][n]["content"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    (text(0), text(1))
}

/// The whole demo folder fits one reading: the chat model is asked once, to write, System One is
/// asked nothing, and the prompt opens with every passage in its documents' order. The answer says
/// what it started from and that nothing was searched.
#[tokio::test(flavor = "current_thread")]
async fn a_folder_that_fits_is_written_from_at_once_by_one_call() {
    let t = TempDir::new("app-s450-direct").expect("temp");
    let (app, entry, stub, s1) = project(&t, "look_up").await;
    app.set_direct(DirectMode::Thinking);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let (chats_before, decisions_before) = (chats(&stub), decisions(&s1));
    stub.script_chat(ChatScript::answer(WRITTEN));
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &entry,
            "What does the folder say about the delay?",
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    assert_eq!(chats(&stub) - chats_before, 1, "the writing alone");
    assert_eq!(
        decisions(&s1) - decisions_before,
        0,
        "System One is asked nothing"
    );
    assert!(
        !frames.iter().any(
            |f| matches!(f, Frame::StepStarted { words, .. } if words == "Choosing what to look up")
        ),
        "nothing is picked"
    );
    let (_, prompt) = sent(&stub);
    assert!(
        prompt.starts_with("The folder's passages, each with its handle in square brackets:\n["),
        "{}",
        prompt.chars().take(300).collect::<String>()
    );
    let task = prompt
        .find("Task: What does the folder say about the delay?")
        .expect("the task");
    // Every document of the folder is in front of the task, in the order of the paths.
    let store = app.open_project(&entry.id).expect("open");
    let mut paths: Vec<String> = cc_ingest::documents(&store)
        .expect("documents")
        .into_iter()
        .map(|d| d.path)
        .collect();
    paths.sort();
    let mut last = 0;
    for path in &paths {
        let at = prompt[last..]
            .find(&format!("({path}"))
            .unwrap_or_else(|| panic!("{path} is not in the prompt after the one before it"))
            + last;
        assert!(at < task, "{path} comes after the task");
        last = at;
    }
    let answer = asked.answer.expect("an answer");
    assert!(
        answer.reading.contains("Started from the whole folder:")
            && answer
                .reading
                .contains("Nothing was searched for the question."),
        "{}",
        answer.reading
    );
    let used = answer.settings.expect("what it ran with");
    assert!(
        used.settings
            .iter()
            .any(|u| u.setting == crate::effective::DIRECT
                && u.value == "written from all of it at once, thinking first"),
        "{:?}",
        used.settings
    );
}

/// Off, the same question is searched and picked as before; and a folder past the room is not given
/// whole, so its question goes as before too.
#[tokio::test(flavor = "current_thread")]
async fn off_or_past_one_reading_the_question_goes_as_before() {
    let t = TempDir::new("app-s450-off").expect("temp");
    let (app, entry, stub, s1) = project(&t, "look_up").await;
    app.set_direct(DirectMode::Off);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let before = decisions(&s1);
    stub.script_chat(ChatScript::answer(WRITTEN));
    let mut frames = Vec::new();
    app.ask(
        &entry,
        "What does the folder say about the delay?",
        &routes,
        |f| frames.push(f),
        &cc_host::Cancel::new(),
    )
    .await
    .expect("asked");
    assert!(decisions(&s1) > before, "System One picks, as before");
    let store = app.open_project(&entry.id).expect("open");
    assert!(
        crate::direct::whole_folder(&store, usize::MAX)
            .expect("read")
            .is_some()
    );
    assert!(
        crate::direct::whole_folder(&store, 200)
            .expect("read")
            .is_none(),
        "past the room, the folder is not given whole"
    );
}
