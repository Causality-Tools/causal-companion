//! Story S446 through the app: the one statement of how far a folder is read. Each count has its
//! unit, a passage not read is never counted as read, and what a missing model leaves undone is
//! said: no meaning model, nothing embedded and search by words alone; no System One, nothing
//! skimmed. Every file is made up.

use super::adopt::open_app;
use super::*;
use crate::{DecisionState, Embedded, ReadingState};

/// A folder of two short documents and one file that is not text.
fn folder(t: &TempDir) -> std::path::PathBuf {
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("opening.md"),
        "Helen Okafor decided the gallery opens on 4 May.",
    )
    .expect("write");
    std::fs::write(
        folder.join("budget.md"),
        "The board approved a budget of 40,000 for the opening.",
    )
    .expect("write");
    std::fs::write(folder.join("bad.txt"), [0xff, 0xfe, 0x00, 0xc3, 0x28]).expect("write");
    folder
}

/// With no model at all, a mapped folder is indexed and nothing more: the statement says so count
/// by count, and names the file that could not be read as a document, not as passages.
#[tokio::test(flavor = "current_thread")]
async fn with_no_model_the_statement_says_what_is_indexed_and_that_nothing_else_is_done() {
    let t = TempDir::new("app-s446-none").expect("temp");
    let app = open_app(&t);
    app.new_project("Gallery", &folder(&t)).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    // Before a first map there is nothing to count.
    assert_eq!(
        app.reading_state(&entry, &routes)
            .expect("state")
            .coverage(),
        ["No document is mapped yet: map the project's folder first."]
    );
    app.map(&entry, |_| {}).expect("mapped");
    let state = app.reading_state(&entry, &routes).expect("state");
    assert_eq!(
        (state.documents, state.unreadable, state.in_part),
        (2, 1, 0)
    );
    assert_eq!(state.embedded, Embedded::NoModel);
    assert_eq!(
        (
            state.passages,
            state.skimmed,
            state.read,
            state.failed,
            state.waiting
        ),
        (2, 0, 0, 0, 2)
    );
    assert_eq!(state.not_read(), state.passages);
    assert_eq!(
        state.lines(),
        [
            "2 passages in 2 documents are indexed by their words.",
            "1 document could not be read: none of its words is indexed.",
            "0 of 2 passages are embedded: the meaning model is not downloaded, so search is by words alone.",
            "No passage is skimmed.",
            "0 of 2 passages are read closely, for the things and links each holds.",
            "Nothing is put off for a later map.",
            "2 passages wait to be read closely.",
            "No host this project may use holds a System One decision model: every passage is read with the chat model.",
        ]
    );
    // The statement an answer carries is the same lines, without the decision model's.
    assert_eq!(state.coverage()[..], state.lines()[..7]);
}

/// With the meaning model's files here, the passages it embedded are counted; without them no
/// vector counts, whatever an earlier model left in the project.
#[tokio::test(flavor = "current_thread")]
async fn the_passages_the_meaning_model_embedded_are_counted_only_while_it_is_here() {
    let t = TempDir::new("app-s446-meaning").expect("temp");
    let app = open_app(&t);
    app.new_project("Gallery", &folder(&t)).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("open");
    cc_ingest::embed_chunks(&store, &mut super::asked_once::Seeded, |_, _| {}, &|| false)
        .expect("embedded");
    let state = app.reading_state(&entry, &routes).expect("state");
    assert_eq!(state.embedded, Embedded::NoModel);
    assert_eq!(state.embedded.count(), 0);
    crate::stand_in_embedding_model(&app.data_dir().models()).expect("stand-in files");
    let state = app.reading_state(&entry, &routes).expect("state");
    assert_eq!(state.embedded, Embedded::Passages(2));
    assert_eq!(
        state.coverage()[2],
        "2 of 2 passages are embedded for search by meaning."
    );
}

/// Every count is said with its unit, one passage or many, and each thing that holds a passage
/// back has its own sentence.
#[test]
fn every_count_is_said_with_its_unit() {
    let state = ReadingState {
        documents: 3,
        passages: 10,
        in_part: 1,
        unreadable: 2,
        embedded: Embedded::Passages(4),
        skimmed: 9,
        read: 5,
        put_off: vec![("low".into(), 2), ("time".into(), 1)],
        failed: 1,
        waiting: 1,
        links_written: 0,
        links_held: 0,
        decision: DecisionState::Serving {
            model: "decider".into(),
            at: "a host".into(),
        },
        fast: None,
    };
    assert_eq!(state.not_read() + state.read, state.passages);
    assert_eq!(
        state.coverage(),
        [
            "10 passages in 3 documents are indexed by their words.",
            "2 documents could not be read: none of their words is indexed.",
            "1 document was read only in part.",
            "4 of 10 passages are embedded for search by meaning; the rest are found by words alone.",
            "9 of 10 passages are skimmed.",
            "5 of 10 passages are read closely, for the things and links each holds.",
            "Put off for a later map: 2 passages scored low by the skim; 1 passage left when a reading's time ran out.",
            "1 passage is not read: its request failed at every try.",
            "1 passage waits to be read closely.",
        ]
    );
    let one = ReadingState {
        documents: 1,
        passages: 1,
        in_part: 0,
        unreadable: 0,
        embedded: Embedded::Passages(1),
        skimmed: 1,
        read: 1,
        put_off: Vec::new(),
        failed: 0,
        waiting: 0,
        ..state
    };
    assert_eq!(
        one.coverage(),
        [
            "1 passage in 1 document is indexed by its words.",
            "1 of 1 passage is embedded for search by meaning.",
            "1 of 1 passage is skimmed.",
            "1 of 1 passage is read closely, for the things and links it holds.",
            "Nothing is put off for a later map.",
            "No passage waits to be read closely.",
        ]
    );
}

/// S484: on the fast map the reading is said in documents, carded and read in depth, the rest read
/// when a question chooses them; no passage is said to wait for a map.
#[test]
fn the_fast_map_says_how_many_documents_are_carded_and_read_in_depth() {
    let state = ReadingState {
        documents: 13,
        passages: 16,
        in_part: 0,
        unreadable: 0,
        embedded: Embedded::Passages(16),
        skimmed: 3,
        read: 3,
        put_off: Vec::new(),
        failed: 0,
        waiting: 13,
        links_written: 0,
        links_held: 0,
        decision: DecisionState::Serving {
            model: "decider".into(),
            at: "a host".into(),
        },
        fast: Some(crate::FastRead {
            carded: 13,
            deep: 2,
        }),
    };
    assert_eq!(
        state.coverage(),
        [
            "16 passages in 13 documents are indexed by their words.",
            "16 of 16 passages are embedded for search by meaning.",
            "13 of 13 documents have a card: a question's documents are chosen by their cards.",
            "2 of 13 documents are read in depth; the rest are read in depth when a question chooses them.",
        ]
    );
    let all = ReadingState {
        documents: 1,
        passages: 1,
        embedded: Embedded::Passages(1),
        fast: Some(crate::FastRead { carded: 1, deep: 1 }),
        ..state
    };
    assert_eq!(
        all.coverage()[2..],
        [
            "1 of 1 document has a card: a question's documents are chosen by their cards.",
            "1 of 1 document is read in depth, for the things and links it holds.",
        ]
    );
    // With no decision model the fast map reads nothing with the chat model: its cards are code's.
    let none = ReadingState {
        decision: DecisionState::None,
        ..all
    };
    assert_eq!(
        none.lines().last().map(String::as_str),
        Some(
            "No host this project may use holds a System One decision model: the documents are carded by code alone, and none is labelled or read in depth."
        )
    );
}
