//! Story S219 (the Backlog's E09): the person's own Wiki pages that bear on a task are given to the run with
//! the Wiki's index, inside a budget, said to be a manual and never a source; what was given and what
//! was left out is recorded. The chat model is a stub on this machine, and there is no System One, so
//! the pages are chosen by search alone, which is said.

use super::kinds::unmapped;
use super::*;
use crate::know_how::{self, Page};
use cc_core::TaskKind;

fn page(title: &str, chars: usize) -> Page {
    Page {
        path: format!("{title}.md"),
        title: title.to_string(),
        description: "A page.".to_string(),
        body: "~".repeat(chars),
    }
}

#[test]
fn pages_are_laid_out_inside_the_budget_and_what_did_not_fit_is_named() {
    // Nothing found, nothing said.
    let none = know_how::laid_out(&[]);
    assert_eq!((none.text.as_str(), none.said()), ("", None));

    let given = know_how::laid_out(&[page("House style", 300), page("Terms", 200)]);
    assert!(given.text.starts_with("### House style (House style.md)"));
    assert_eq!(given.given, ["House style", "Terms"]);
    assert_eq!(
        given.said().as_deref(),
        Some("your own Wiki pages: House style, Terms")
    );

    // A long page is cut where the room ends, and says so; the next has no fair room and is named.
    let tight = know_how::laid_out(&[
        page("Method", know_how::CHARS - 100),
        page("Long", 5_000),
        page("Short", 50),
    ]);
    assert_eq!(tight.given, ["Method", "Short"]);
    assert_eq!(tight.left_out, ["Long"]);
    assert_eq!(
        tight.said().as_deref(),
        Some("your own Wiki pages: Method, Short (left out to fit: Long)")
    );
    let cut = know_how::laid_out(&[page("Handbook", know_how::CHARS + 4_000)]);
    assert_eq!(cut.given, ["Handbook"]);
    assert!(
        cut.text
            .contains("(Cut here to fit: the rest is in the page.)")
    );
    assert!(cut.text.chars().filter(|c| *c == '~').count() <= know_how::CHARS);
}

#[tokio::test(flavor = "current_thread")]
async fn with_no_system_one_the_first_pages_search_finds_are_given_and_that_is_said() {
    let pages = vec![page("A", 10), page("B", 10), page("C", 10)];
    let (kept, why) = know_how::chosen(None, "Write a letter.", pages).await;
    assert_eq!(
        kept.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(),
        ["A", "B"]
    );
    assert!(why.is_some_and(|w| w.contains("chosen by search alone")));
    let (kept, why) = know_how::chosen(None, "Write a letter.", Vec::new()).await;
    assert!(kept.is_empty() && why.is_none());
}

const PLAN: &str = r#"{"approach":"Talk it through.","look_for":[],"tools":[],"parts":[]}"#;
const REPLY: &str =
    r#"{"step":"final_result","done":"Write the date as 14 March 2026.","files":[],"caveats":[]}"#;

#[tokio::test(flavor = "current_thread")]
async fn a_run_is_given_the_persons_page_that_bears_on_its_task_and_never_the_apps_own() {
    let t = TempDir::new("app-know-how").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    {
        let store = app.open_project(&entry.id).expect("store");
        crate::wiki_pages::write_new(
            &store,
            "House style",
            "Write dates as 14 March 2026. Never write going forward.",
        )
        .expect("the person's page");
        // Only the person's pages are candidates, found by the task's words.
        let codex = cc_codex::Codex::new(&store).expect("codex");
        let found = know_how::candidates(&codex, "How should dates be written in a letter?");
        assert_eq!(
            found.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(),
            ["House style"]
        );
        assert!(know_how::candidates(&codex, "zebra crossing").is_empty());
    }
    stub.script_chat(ChatScript::answer(PLAN));
    stub.script_chat(ChatScript::answer(REPLY));
    let before = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .count();
    let cancel = cc_host::Cancel::new();
    let (asked, _) = app
        .ask_in_chat_as(
            &entry,
            "How should dates be written in a letter?",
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
    assert!(asked.answer.is_some());
    let prompts: Vec<String> = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .skip(before)
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    // Every step's prompt holds the page, the one that writes among them, under words that say what
    // it is: the index is shown only until there is a plan, and the page does not ride in it.
    assert!(prompts.len() >= 2);
    for prompt in &prompts {
        assert!(prompt.contains("How the work is done here ("), "{prompt}");
        assert!(prompt.contains("cite a passage of one only by a handle you were shown for it"));
        assert!(prompt.contains("### House style (House-style.md)"));
        assert!(prompt.contains("Write dates as 14 March 2026. Never write going forward."));
    }
}
