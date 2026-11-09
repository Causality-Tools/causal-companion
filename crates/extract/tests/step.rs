//! Story S046 (the step): estimate, then extract a document through a scripted model call; idempotent,
//! failures counted in plain words, drops counted by reason.

use cc_catalogue::Entry;
use cc_extract::{estimate, extract_all, extract_document};
use cc_graph::{Graph, NodeId, Ontology};
use cc_store::testing::{TempDir, temp_project};
use serde_json::Value;
use std::cell::Cell;

const MEMO: &str = "# Memo\n\nAda Byron decided to delay the launch.\n\nThe parts arrived late, which caused the delay.";

const ANSWER: &str = r#"{"entities": [
    {"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"},
    {"type": "EVENT", "name": "the delay", "quote": "decided to delay the launch"},
    {"type": "EVENT", "name": "late parts", "quote": "The parts arrived late"},
    {"type": "EVENT", "name": "an invented event", "quote": "the board resigned"}],
  "relations": [
    {"from": "Ada Byron", "type": "DECIDED", "to": "the delay", "reason": "she made the call", "quote": "Ada Byron decided to delay"},
    {"from": "late parts", "type": "CAUSED", "to": "the delay", "reason": "the memo says so", "quote": "which caused the delay"}]}"#;

fn mapped(files: &[(&str, &str)]) -> (TempDir, TempDir, cc_store::ProjectStore) {
    let folder = TempDir::new("step-folder").expect("folder");
    for (name, text) in files {
        std::fs::write(folder.path().join(name), text).expect("write");
    }
    let (t, store) = temp_project("step").expect("project");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("map");
    (folder, t, store)
}

#[tokio::test]
async fn a_document_is_estimated_extracted_once_and_its_drops_counted() {
    let (_f, _t, store) = mapped(&[("memo.md", MEMO)]);
    let o = Ontology::base();
    let e = estimate(&store, &o).expect("estimate");
    assert_eq!((e.documents, e.chunks, e.calls), (1, 1, 1));
    assert!(e.input_tokens > e.characters / 4);

    let calls = Cell::new(0);
    let call = async |system: &str, user: &str, schema: &Value| -> Result<String, Entry> {
        calls.set(calls.get() + 1);
        assert!(system.contains("quote"));
        assert!(user.contains("Ada Byron decided to delay the launch."));
        assert!(schema["properties"]["entities"].is_object());
        Ok(ANSWER.to_string())
    };
    let doc = cc_ingest::document_by_path(&store, "memo.md")
        .expect("ok")
        .expect("doc");
    let mut seen = Vec::new();
    let r = extract_document(&store, &doc.id, &o, &call, |p| seen.push((p.done, p.total)))
        .await
        .expect("extract");
    assert_eq!((r.parts_done, r.parts_skipped), (1, 0));
    assert_eq!((r.nodes_added, r.edges_added, r.merged), (3, 2, 0));
    assert_eq!(r.drops.get("quote-not-found"), Some(&1));
    assert!(r.failures.is_empty());
    assert_eq!(seen, [(1, 1)]);
    let g = Graph::new(&store).expect("graph");
    let decided = g
        .edge(
            &NodeId::of("PERSON", "Ada Byron"),
            "DECIDED",
            &NodeId::of("EVENT", "the delay"),
        )
        .expect("edge")
        .expect("the decision is an evidenced edge");
    assert_eq!(decided.evidence_ids.len(), 1);

    // Again: the part is skipped and the model is not called.
    let again = extract_all(&store, &o, &call, |_| {}).await.expect("again");
    assert_eq!(
        (again.parts_done, again.parts_skipped, calls.get()),
        (0, 1, 1)
    );
    assert_eq!(estimate(&store, &o).expect("estimate").calls, 0);
}

#[tokio::test]
async fn a_part_the_model_fails_on_is_counted_in_plain_words_and_tried_again() {
    let (_f, _t, store) = mapped(&[("memo.md", MEMO)]);
    let o = Ontology::base();
    let failing = async |_: &str, _: &str, _: &Value| -> Result<String, Entry> {
        Err(Entry::new(
            "models/malformed-answer",
            "The model's answer did not fit the shape asked for, twice.",
            "Try again, or choose another model.",
        ))
    };
    let r = extract_all(&store, &o, &failing, |_| {})
        .await
        .expect("extract");
    assert_eq!(r.parts_done, 0);
    assert_eq!(r.failures.len(), 1);
    assert_eq!(
        r.failures[0].why,
        "The model's answer did not fit the shape asked for, twice."
    );
    assert_eq!(
        estimate(&store, &o).expect("estimate").calls,
        1,
        "a failed part is still to do"
    );

    let answering =
        async |_: &str, _: &str, _: &Value| -> Result<String, Entry> { Ok(ANSWER.to_string()) };
    let r = extract_all(&store, &o, &answering, |_| {})
        .await
        .expect("retry");
    assert_eq!((r.parts_done, r.edges_added), (1, 2));
}

#[test]
fn a_missing_document_says_so() {
    let (_f, _t, store) = mapped(&[("memo.md", MEMO)]);
    let call = async |_: &str, _: &str, _: &Value| -> Result<String, Entry> { Ok(String::new()) };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime");
    let e = rt
        .block_on(extract_document(
            &store,
            "doc_nothing",
            &Ontology::base(),
            &call,
            |_| {},
        ))
        .expect_err("missing");
    use cc_catalogue::Catalogued;
    assert_eq!(
        e.entry().words(),
        "The document doc_nothing is not in this project, so it could not be mapped. Map the folder again, then try once more."
    );
}

#[tokio::test]
async fn an_undated_event_takes_its_documents_date_marked_as_inferred() {
    let dated = format!("Date: 1 March 2026\n\n{MEMO}");
    let (_f, _t, store) = mapped(&[("memo.md", dated.as_str())]);
    let call =
        async |_: &str, _: &str, _: &Value| -> Result<String, Entry> { Ok(ANSWER.to_string()) };
    let r = extract_all(&store, &Ontology::base(), &call, |_| {})
        .await
        .expect("extract");
    assert_eq!(r.parts_done, 1);
    let g = Graph::new(&store).expect("graph");
    let t = g.timeline(&Default::default(), 10).expect("timeline");
    assert!(!t.items.is_empty());
    assert!(
        t.items
            .iter()
            .all(|n| n.occurred_at.as_deref() == Some("2026-03-01") && n.date_inferred)
    );
}

// ---- S174 a document left out of the evidence leaves the graph too ----

#[tokio::test]
async fn a_document_left_out_leaves_the_graph_and_brought_back_is_extracted_again_like_a_new_file()
{
    let (folder, _t, store) = mapped(&[("memo.md", MEMO)]);
    let o = Ontology::base();
    let call =
        async |_: &str, _: &str, _: &Value| -> Result<String, Entry> { Ok(ANSWER.to_string()) };
    let doc = cc_ingest::document_by_path(&store, "memo.md")
        .expect("ok")
        .expect("doc");
    extract_document(&store, &doc.id, &o, &call, |_| {})
        .await
        .expect("extracted");
    let graph = Graph::new(&store).expect("graph");
    let before = graph.stats().expect("stats");
    assert!(before.nodes >= 3 && before.edges == 2, "{before:?}");

    // It becomes the Working Document: left out, and at the next mapping out of the graph too.
    cc_ingest::leave_out(&store, "memo.md").expect("left out");
    let left = cc_extract::retract_left_out(&store).expect("retracted");
    assert_eq!(left.documents, ["memo.md"]);
    assert_eq!(left.retracted.edges, 2);
    assert_eq!(
        left.retracted.nodes as i64, before.nodes,
        "nothing else held its things up"
    );
    assert!(left.failed.is_empty());
    assert_eq!(
        left.words().as_deref(),
        Some(format!("Left out of the evidence, memo.md: {} things and 2 links went from the graph with it.", before.nodes).as_str())
    );
    let after = graph.stats().expect("stats");
    assert_eq!((after.nodes, after.edges, after.evidence), (0, 0, 0));
    // Asked again, nothing is left to take out, and nothing is said.
    let again = cc_extract::retract_left_out(&store).expect("again");
    assert!(again.documents.is_empty() && again.words().is_none());

    // Brought back (the Working Document cleared), it is read and extracted again like a new file.
    cc_ingest::bring_back(&store, "memo.md").expect("back");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("mapped again");
    assert_eq!(
        estimate(&store, &o).expect("estimate").documents,
        1,
        "its parts are to be read again"
    );
    extract_document(&store, &doc.id, &o, &call, |_| {})
        .await
        .expect("extracted again");
    assert_eq!(graph.stats().expect("stats").edges, 2);
}

#[tokio::test]
async fn a_graph_that_cannot_be_changed_leaves_the_document_left_out_and_says_its_evidence_is_still_held()
 {
    let (_f, _t, store) = mapped(&[("memo.md", MEMO)]);
    let o = Ontology::base();
    let call =
        async |_: &str, _: &str, _: &Value| -> Result<String, Entry> { Ok(ANSWER.to_string()) };
    let doc = cc_ingest::document_by_path(&store, "memo.md")
        .expect("ok")
        .expect("doc");
    extract_document(&store, &doc.id, &o, &call, |_| {})
        .await
        .expect("extracted");
    cc_ingest::leave_out(&store, "memo.md").expect("left out");
    // The graph's links can no longer be written.
    store
        .db()
        .exec("CREATE TRIGGER no_change BEFORE DELETE ON graph_edge BEGIN SELECT RAISE(ABORT, 'read only'); END", &[])
        .expect("trigger");
    let left = cc_extract::retract_left_out(&store).expect("runs");
    assert!(left.documents.is_empty());
    assert_eq!(left.failed.len(), 1);
    assert!(
        left.failed[0].starts_with(
            "memo.md is left out of the evidence, but the graph still holds what it said"
        ),
        "{}",
        left.failed[0]
    );
    assert!(left.failed[0].ends_with("Map again to take it out."));
    assert!(
        cc_ingest::left_out(&store).expect("ids").contains(&doc.id),
        "still left out of the index"
    );
    assert_eq!(
        Graph::new(&store)
            .expect("graph")
            .stats()
            .expect("stats")
            .edges,
        2,
        "nothing half taken out"
    );
}

// ---- S149 a newer reader's reading keeps the extraction of every part whose text is unchanged ----

#[tokio::test]
async fn a_file_read_again_by_a_newer_reader_keeps_the_extraction_of_its_unchanged_parts() {
    let folder = TempDir::new("reread-extract").expect("folder");
    std::fs::write(
        folder.path().join("response.docx"),
        include_bytes!("../../../samples/docx/editor-spike/structured.docx"),
    )
    .expect("write");
    let (_t, store) = temp_project("reread-extract").expect("project");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("map");
    let o = Ontology::base();
    let calls = Cell::new(0);
    let call = async |_: &str, _: &str, _: &Value| -> Result<String, Entry> {
        calls.set(calls.get() + 1);
        Ok(r#"{"entities": [], "relations": []}"#.to_string())
    };
    let doc = cc_ingest::document_by_path(&store, "response.docx")
        .expect("ok")
        .expect("doc");
    extract_document(&store, &doc.id, &o, &call, |_| {})
        .await
        .expect("extracted");
    assert!(calls.get() > 0);
    store
        .db()
        .exec("UPDATE document SET reader = NULL", &[])
        .expect("older");
    let again = cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("again");
    assert_eq!(again.read_again.len(), 1, "read again by the newer reader");
    assert_eq!(
        estimate(&store, &o).expect("estimate").documents,
        0,
        "its unchanged parts keep their extraction"
    );
}
