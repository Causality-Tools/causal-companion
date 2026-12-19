//! Story S115: search across chats, full-text over each project's chat by its own index, in one project
//! or all of them; a Private project not open shows its title only (the Backlog's E19).

use super::*;
use cc_core::{ChatTurn, Claim, PastTurn};
use std::collections::BTreeSet;

fn turn(id: u32, parent: Option<u32>, question: &str, claim: &str, caveat: &str) -> ChatTurn {
    ChatTurn {
        id,
        parent,
        turn: PastTurn {
            task: question.into(),
            claims: vec![Claim {
                text: claim.into(),
                cites: Vec::new(),
            }],
            caveats: if caveat.is_empty() {
                Vec::new()
            } else {
                vec![caveat.into()]
            },
            bound_to: None,
        },
        book: Vec::new(),
        shown: Vec::new(),
        summary: None,
    }
}

/// Keeps `turns` in the project's chat, as an answered question does.
fn keep_turns(app: &App, project: &str, turns: &[ChatTurn]) {
    let store = app.open_project(project).expect("open");
    store.migrate(crate::MIGRATIONS).expect("migrate");
    for t in turns {
        crate::chat::keep(&store, t, &format!("ask-{}", t.id)).expect("kept");
    }
}

/// Leaves the project's file as an app before S115 did: no chat index, and its step not run.
fn unindex(app: &App, project: &str) {
    // The file is put back to the step before the index, so every step after it is undone too, and the
    // next open runs them all again.
    let steps = crate::MIGRATIONS.1;
    let at = steps
        .iter()
        .position(|s| *s == crate::chat_search::FTS_STEP)
        .expect("the index is a step");
    assert_eq!(
        &steps[at + 1..],
        &[
            crate::angles::STEP,
            crate::doc_types::STEP,
            crate::changes::BACKUP_STEP,
            crate::checklist::STEP,
            crate::modules::PIN_STEP,
            // Clears a column the list below drops, so it has nothing of its own to undo.
            crate::modules::PIN_FILES_STEP
        ],
        "a step added after the chat's index must be undone here too"
    );
    let store = app.open_project(project).expect("open");
    let back = format!("UPDATE store_migration SET step = {at} WHERE owner = 'app'");
    for sql in [
        "ALTER TABLE project_module DROP COLUMN hash",
        "ALTER TABLE project_module DROP COLUMN version",
        "DROP TABLE checklist_item",
        "DROP TABLE file_backup",
        "DROP TABLE document_type_of",
        "DROP TABLE project_document_type",
        "DROP TABLE project_angle",
        "DROP TABLE project_angle_filled",
        "ALTER TABLE run_framing DROP COLUMN angles",
        "DROP TRIGGER chat_fts_kept",
        "DROP TRIGGER chat_fts_gone",
        "DROP TABLE chat_fts",
        back.as_str(),
    ] {
        store.db().exec(sql, &[]).expect("steps back");
    }
    assert!(
        store
            .db()
            .rows(
                "SELECT name FROM sqlite_master WHERE name = 'chat_fts'",
                &[]
            )
            .expect("schema")
            .is_empty()
    );
}

/// A project over an empty folder of its own, Shared or Private.
fn project(app: &App, t: &TempDir, name: &str, sharing: Sharing) -> ProjectEntry {
    let folder = t.path().join(name);
    std::fs::create_dir_all(&folder).expect("folder");
    let made = app.new_project_as(name, &folder, sharing).expect("made");
    app.projects()
        .expect("list")
        .into_iter()
        .find(|p| p.id == made.id)
        .expect("listed")
}

fn opened(t: &TempDir) -> App {
    App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
}

/// The quay project's chat: a first line, a branch from its first turn, and a second line.
fn quay_chat() -> Vec<ChatTurn> {
    vec![
        turn(
            1,
            None,
            "Who decided the opening date?",
            "The board decided the opening date in March.",
            "",
        ),
        turn(
            2,
            Some(1),
            "And why was it moved?",
            "It moved because of the harbour works.",
            "",
        ),
        turn(
            3,
            None,
            "What does the café serve?",
            "It serves fish landed at the quay.",
            "The menu changes with the harbour's catch.",
        ),
        turn(
            4,
            Some(1),
            "And who signed it off?",
            "The harbour master signed it off.",
            "",
        ),
    ]
}

fn turns_of(found: &ChatSearch) -> Vec<(String, Option<u32>)> {
    found
        .hits
        .iter()
        .map(|h| (h.name.clone(), h.turn))
        .collect()
}

/// S115: every turn on every line is found, by its question, its claims or its caveats; each hit names
/// its line's title, its turn and question, and the words around what matched.
#[test]
fn a_search_finds_turns_on_every_line_with_their_chats_title() {
    let t = TempDir::new("app-chat-search").expect("temp");
    let app = opened(&t);
    let quay = project(&app, &t, "Quay", Sharing::Shared);
    keep_turns(&app, &quay.id, &quay_chat());

    let found = app
        .search_chats("harbour", ChatScope::Project(&quay.id), Some(&quay.id))
        .expect("searched");
    let mut turns: Vec<u32> = found.hits.iter().filter_map(|h| h.turn).collect();
    turns.sort_unstable();
    assert_eq!(turns, [2, 3, 4], "on both branches and the second line");
    let by_turn = |n: u32| found.hits.iter().find(|h| h.turn == Some(n)).expect("hit");
    assert_eq!(by_turn(2).title, "Who decided the opening date?");
    assert_eq!(by_turn(4).title, "Who decided the opening date?");
    assert_eq!(by_turn(3).title, "What does the café serve?");
    assert_eq!(
        by_turn(4).question.as_deref(),
        Some("And who signed it off?")
    );
    let marked: Vec<&str> = by_turn(4)
        .snippet
        .iter()
        .filter(|p| p.hit)
        .map(|p| p.text.as_str())
        .collect();
    assert_eq!(marked, ["harbour"]);
    let words: String = by_turn(4).snippet.iter().map(|p| p.text.as_str()).collect();
    assert!(
        words.contains("The harbour master signed it off"),
        "{words}"
    );
    assert!(found.unsearched.is_empty());

    // A title is searched as the first turn's question; a word matches as the start of one, every word
    // must match, accents aside, and nothing typed is read as the index's own syntax.
    let opening = app
        .search_chats("OPENING dat", ChatScope::All, None)
        .expect("searched");
    assert_eq!(turns_of(&opening), [("Quay".to_string(), Some(1))]);
    let cafe = app
        .search_chats("cafe", ChatScope::All, None)
        .expect("searched");
    assert_eq!(turns_of(&cafe), [("Quay".to_string(), Some(3))]);
    assert!(
        app.search_chats("harbour board", ChatScope::All, None)
            .expect("searched")
            .hits
            .is_empty()
    );
    assert!(
        app.search_chats("\"harbour\" OR NEAR(", ChatScope::All, None)
            .expect("no syntax error")
            .hits
            .is_empty()
    );
    assert_eq!(
        app.search_chats("  ", ChatScope::All, None)
            .expect("nothing to search"),
        ChatSearch::default()
    );

    // A turn kept after the index was made is in it.
    keep_turns(
        &app,
        &quay.id,
        &[turn(
            5,
            Some(3),
            "Is it open on Sundays?",
            "The harbour café opens on Sundays.",
            "",
        )],
    );
    let sundays = app
        .search_chats("sundays", ChatScope::All, None)
        .expect("searched");
    assert_eq!(turns_of(&sundays), [("Quay".to_string(), Some(5))]);
    assert_eq!(sundays.hits[0].title, "What does the café serve?");
}

/// S115: a chat kept before its index existed is indexed from its turns when it is first searched.
#[test]
fn a_chat_kept_before_the_index_is_indexed_when_searched() {
    let t = TempDir::new("app-chat-search-old").expect("temp");
    let app = opened(&t);
    let quay = project(&app, &t, "Quay", Sharing::Shared);
    keep_turns(&app, &quay.id, &quay_chat());
    // The file as an app before S115 left it: no index, its step not run.
    unindex(&app, &quay.id);

    let found = app
        .search_chats("quay", ChatScope::All, None)
        .expect("searched");
    assert_eq!(turns_of(&found), [("Quay".to_string(), Some(3))]);
    let found = app
        .search_chats("menu", ChatScope::All, None)
        .expect("searched");
    assert_eq!(
        turns_of(&found),
        [("Quay".to_string(), Some(3))],
        "its caveats too"
    );
}

/// S115: "This project" searches the one project; all searches every project, the open one's hits first.
#[test]
fn a_search_is_of_the_current_project_or_all_of_them() {
    let t = TempDir::new("app-chat-search-scope").expect("temp");
    let app = opened(&t);
    let alpha = project(&app, &t, "Alpha", Sharing::Shared);
    let quay = project(&app, &t, "Quay", Sharing::Shared);
    keep_turns(&app, &quay.id, &quay_chat());
    keep_turns(
        &app,
        &alpha.id,
        &[turn(
            1,
            None,
            "Where is the harbour office?",
            "It is by the lighthouse.",
            "",
        )],
    );

    let this = app
        .search_chats("harbour", ChatScope::Project(&alpha.id), Some(&alpha.id))
        .expect("searched");
    assert_eq!(turns_of(&this), [("Alpha".to_string(), Some(1))]);

    let all = app
        .search_chats("harbour", ChatScope::All, Some(&quay.id))
        .expect("searched");
    let names: Vec<&str> = all.hits.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(
        names,
        ["Quay", "Quay", "Quay", "Alpha"],
        "the open project's first"
    );

    let e = app
        .search_chats("harbour", ChatScope::Project("no-such"), None)
        .unwrap_err();
    assert_eq!(e.entry().problem, "store/no-such-project");
}

/// S115: a Private project's hits show its chat's title and its name only until it is the open project:
/// no turn to open, no question, no words of its answers.
#[test]
fn a_private_projects_hits_show_its_title_only_until_it_is_opened() {
    let t = TempDir::new("app-chat-search-private").expect("temp");
    let app = opened(&t);
    let shared = project(&app, &t, "Alpha", Sharing::Shared);
    let private = project(&app, &t, "Quay", Sharing::Private);
    keep_turns(&app, &private.id, &quay_chat());
    keep_turns(
        &app,
        &shared.id,
        &[turn(
            1,
            None,
            "Where is the harbour office?",
            "By the lighthouse.",
            "",
        )],
    );

    for opened in [None, Some(shared.id.as_str())] {
        let found = app
            .search_chats("harbour", ChatScope::All, opened)
            .expect("searched");
        let quay: Vec<&ChatHit> = found.hits.iter().filter(|h| h.name == "Quay").collect();
        let mut titles: Vec<&str> = quay.iter().map(|h| h.title.as_str()).collect();
        titles.sort_unstable();
        assert_eq!(
            titles,
            ["What does the café serve?", "Who decided the opening date?"],
            "one hit for each chat's title"
        );
        for h in &quay {
            assert!(h.private && h.title_only());
            assert_eq!((h.turn, &h.question, h.snippet.len()), (None, &None, 0));
            let shown = format!("{h:?}");
            for word in ["signed", "master", "moved", "menu", "landed"] {
                assert!(!shown.contains(word), "{word} in {shown}");
            }
        }
        assert!(
            found
                .hits
                .iter()
                .any(|h| h.name == "Alpha" && h.turn == Some(1)),
            "a Shared project's hits are whole"
        );
    }

    // Opened, its hits are whole: each turn, its question and the words around what matched.
    let found = app
        .search_chats("harbour", ChatScope::All, Some(&private.id))
        .expect("searched");
    let mut turns: Vec<u32> = found
        .hits
        .iter()
        .filter(|h| h.name == "Quay")
        .filter_map(|h| h.turn)
        .collect();
    turns.sort_unstable();
    assert_eq!(turns, [2, 3, 4]);
    assert!(found.hits.iter().all(|h| !h.snippet.is_empty()));
}

/// S115: a project whose file cannot be read is named with why, and the others are searched; one open in
/// another app is read without its lock.
#[test]
fn a_project_that_cannot_be_read_is_named_and_the_search_goes_on() {
    let t = TempDir::new("app-chat-search-unread").expect("temp");
    let app = opened(&t);
    let quay = project(&app, &t, "Quay", Sharing::Shared);
    let broken = project(&app, &t, "Broken", Sharing::Shared);
    let held = project(&app, &t, "Held", Sharing::Shared);
    let fresh = project(&app, &t, "Fresh", Sharing::Shared);
    keep_turns(&app, &quay.id, &quay_chat());
    keep_turns(
        &app,
        &held.id,
        &[turn(1, None, "Is the harbour open?", "Yes.", "")],
    );
    std::fs::write(
        app.data_dir().project_db(&broken.id),
        b"not a database at all",
    )
    .expect("broken");
    unindex(&app, &fresh.id);
    // Another app holds Held, whose chat is indexed, and Fresh, whose file has never had the index.
    let _held = app
        .person()
        .open_project(&held.id, "another app")
        .expect("held");
    let _fresh = app
        .person()
        .open_project(&fresh.id, "another app")
        .expect("held");

    let found = app
        .search_chats("harbour", ChatScope::All, None)
        .expect("searched");
    let names: BTreeSet<&str> = found.hits.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, BTreeSet::from(["Held", "Quay"]));
    let unsearched: Vec<(&str, &str)> = found
        .unsearched
        .iter()
        .map(|u| (u.name.as_str(), u.why.as_str()))
        .collect();
    assert_eq!(unsearched.len(), 2, "{unsearched:?}");
    assert!(
        unsearched
            .iter()
            .any(|(n, why)| *n == "Broken" && !why.is_empty())
    );
    assert!(unsearched.iter().any(|(n, why)| *n == "Fresh"
        && *why
            == "It is open in another app, and its chats can be searched once it has been opened here."));
}
