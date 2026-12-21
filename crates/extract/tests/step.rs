//! Story S046 (the step): estimate, then extract a document through a scripted model call; idempotent,
//! failures counted in plain words, drops counted by reason.

use cc_catalogue::Entry;
use cc_extract::{Owed, Passes, estimate, extract_all, extract_document, parts_owed};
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
    let doc = cc_ingest::document_by_path(&store, "memo.md")
        .expect("ok")
        .expect("doc");
    let owed = || parts_owed(&store, &doc.id, &o, Passes::One).expect("owed");
    assert_eq!(owed(), Owed::Untried, "no map has asked about it yet");
    let r = extract_all(&store, &o, &failing, |_| {})
        .await
        .expect("extract");
    assert_eq!(
        owed(),
        Owed::FailedBefore(vec![
            "The model's answer did not fit the shape asked for, twice.".to_string()
        ]),
        "asked and failed is not the same as never asked"
    );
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
    assert_eq!(owed(), Owed::Nothing);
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
    assert!(left.failed[0].ends_with("Update the map to take it out."));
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

// ---- S046 two schema-held passes, a switch kept with the project, off by default ----

/// The first pass's answer for [`MEMO`]: its things, one of them resting on words the memo does not hold.
const THINGS: &str = r#"{"entities": [
    {"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"},
    {"type": "EVENT", "name": "the delay", "quote": "decided to delay the launch"},
    {"type": "EVENT", "name": "late parts", "quote": "The parts arrived late"},
    {"type": "EVENT", "name": "an invented event", "quote": "the board resigned"}]}"#;

/// The second pass's answer: the links between the things kept, and one to a thing that was not.
const LINKS: &str = r#"{"relations": [
    {"from": "Ada Byron", "type": "DECIDED", "to": "the delay", "reason": "she made the call", "quote": "Ada Byron decided to delay"},
    {"from": "late parts", "type": "CAUSED", "to": "the delay", "reason": "the memo says so", "quote": "which caused the delay"},
    {"from": "an invented event", "type": "CAUSED", "to": "the delay", "reason": "made up", "quote": "caused the delay"}]}"#;

/// A model call that records what it was asked, and answers each pass by its schema.
type Asked = std::cell::RefCell<Vec<(String, String, Value)>>;

async fn answer_by_pass(
    asked: &Asked,
    system: &str,
    user: &str,
    schema: &Value,
) -> Result<String, Entry> {
    asked
        .borrow_mut()
        .push((system.to_string(), user.to_string(), schema.clone()));
    let has = |list: &str| schema["properties"][list].is_object();
    Ok(match (has("entities"), has("relations")) {
        (true, true) => ANSWER,
        (true, false) => THINGS,
        _ => LINKS,
    }
    .to_string())
}

#[tokio::test]
async fn a_project_is_read_in_one_combined_pass_unless_it_is_switched_to_two() {
    let (_f, _t, store) = mapped(&[("memo.md", MEMO)]);
    let o = Ontology::base();
    assert_eq!(cc_extract::passes(&store).expect("passes"), Passes::One);
    assert_eq!(
        cc_extract::version_of(&o, Passes::One),
        cc_extract::prompt_version(&o),
        "one pass keeps the version it had, so no mapped project is read again"
    );
    assert_ne!(
        cc_extract::version_of(&o, Passes::Two),
        cc_extract::prompt_version(&o)
    );
    // The version projects mapped before the switch was built are recorded under. A change to the one
    // pass's prompt, schema or matcher changes it, and with it every mapped project is read again at its
    // next map: change this line only when that is meant.
    assert_eq!(cc_extract::prompt_version(&o), "f898dae0c0b4");
    let asked = Asked::default();
    let call = async |s: &str, u: &str, schema: &Value| answer_by_pass(&asked, s, u, schema).await;
    let r = extract_all(&store, &o, &call, |_| {}).await.expect("one");
    assert_eq!((r.parts_done, r.nodes_added, r.edges_added), (1, 3, 2));
    {
        let asked = asked.borrow();
        assert_eq!(asked.len(), 1, "one call a part");
        let (system, user, schema) = &asked[0];
        assert_eq!(system, &cc_extract::prompts::system(&o));
        assert!(user.contains("Types of link you may record"));
        assert_eq!(schema, &cc_extract::extraction_schema_for(&o));
    }
}

#[tokio::test]
async fn switched_to_two_passes_each_part_is_asked_for_its_things_then_for_the_links_between_them()
{
    let (_f, _t, store) = mapped(&[("memo.md", MEMO)]);
    let o = Ontology::base();
    cc_extract::set_passes(&store, Passes::Two).expect("switched");
    assert_eq!(cc_extract::passes(&store).expect("passes"), Passes::Two);
    let e = estimate(&store, &o).expect("estimate");
    assert_eq!((e.documents, e.calls), (1, 2), "two calls a part");
    assert!(
        e.input_tokens > 2 * (e.characters / 4),
        "the part is read twice"
    );

    let asked = Asked::default();
    let call = async |s: &str, u: &str, schema: &Value| answer_by_pass(&asked, s, u, schema).await;
    let doc = cc_ingest::document_by_path(&store, "memo.md")
        .expect("ok")
        .expect("doc");
    let r = extract_document(&store, &doc.id, &o, &call, |_| {})
        .await
        .expect("two");
    {
        let asked = asked.borrow();
        assert_eq!(asked.len(), 2, "the part is asked twice");
        // The first pass: the things alone, held to a schema that has no links.
        let (system, user, schema) = &asked[0];
        assert_eq!(system, &cc_extract::prompts::things_system(&o));
        assert!(user.contains("Ada Byron decided to delay the launch."));
        assert!(!user.contains("Types of link"));
        assert_eq!(schema, &cc_extract::things_schema_for(&o));
        assert_eq!(schema["required"], serde_json::json!(["entities"]));
        assert!(schema["properties"]["relations"].is_null());
        assert!(
            schema["properties"]["entities"]["items"]["properties"]["type"]["enum"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|k| k == "PERSON")),
            "only the ontology's kinds of thing"
        );
        // The second: the links alone, shown the passage again and the things the first pass kept.
        let (system, user, schema) = &asked[1];
        assert_eq!(system, &cc_extract::prompts::links_system(&o));
        assert!(user.contains("Ada Byron decided to delay the launch."));
        assert!(
            user.contains("- PERSON: Ada Byron\n- EVENT: the delay\n- EVENT: late parts\n\n"),
            "{user}"
        );
        assert!(
            !user.contains("an invented event"),
            "a thing whose quote is not in the passage is no end for a link"
        );
        assert_eq!(schema, &cc_extract::links_schema_for(&o));
        assert_eq!(schema["required"], serde_json::json!(["relations"]));
        assert!(schema["properties"]["entities"].is_null());
        assert!(
            schema["properties"]["relations"]["items"]["properties"]["type"]["enum"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|k| k == "CAUSED")),
            "only the ontology's kinds of link"
        );
    }
    // What holds is written by the combined pass's rules, and each drop counted.
    assert_eq!((r.parts_done, r.nodes_added, r.edges_added), (1, 3, 2));
    assert_eq!(r.drops.get("quote-not-found"), Some(&1));
    assert_eq!(r.drops.get("dangling-end"), Some(&1));
    assert!(r.failures.is_empty());
    let g = Graph::new(&store).expect("graph");
    let caused = g
        .edge(
            &NodeId::of("EVENT", "late parts"),
            "CAUSED",
            &NodeId::of("EVENT", "the delay"),
        )
        .expect("edge")
        .expect("the cause is an evidenced edge");
    assert_eq!(caused.evidence_ids.len(), 1);

    // Again: both passes are done, and the model is not called.
    let again = extract_all(&store, &o, &call, |_| {}).await.expect("again");
    assert_eq!(
        (again.parts_done, again.parts_skipped, asked.borrow().len()),
        (0, 1, 2)
    );
    assert_eq!(estimate(&store, &o).expect("estimate").calls, 0);
}

#[tokio::test]
async fn a_project_switched_is_read_again_and_switched_back_is_read_again_too() {
    let (_f, _t, store) = mapped(&[("memo.md", MEMO)]);
    let o = Ontology::base();
    let calls = Cell::new(0);
    // One pass finds the person and the delay; two passes find the late parts and the delay.
    let call = async |_: &str, _: &str, schema: &Value| -> Result<String, Entry> {
        calls.set(calls.get() + 1);
        let has = |list: &str| schema["properties"][list].is_object();
        Ok(match (has("entities"), has("relations")) {
            (true, true) => r#"{"entities": [
                {"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"},
                {"type": "EVENT", "name": "the delay", "quote": "decided to delay the launch"}],
              "relations": [
                {"from": "Ada Byron", "type": "DECIDED", "to": "the delay", "reason": "she made the call", "quote": "Ada Byron decided to delay"}]}"#,
            (true, false) => r#"{"entities": [
                {"type": "EVENT", "name": "the delay", "quote": "decided to delay the launch"},
                {"type": "EVENT", "name": "late parts", "quote": "The parts arrived late"}]}"#,
            _ => r#"{"relations": [
                {"from": "late parts", "type": "CAUSED", "to": "the delay", "reason": "the memo says so", "quote": "which caused the delay"}]}"#,
        }
        .to_string())
    };
    let g = Graph::new(&store).expect("graph");
    let person = NodeId::of("PERSON", "Ada Byron");
    let late = NodeId::of("EVENT", "late parts");
    let holds = |id: &NodeId| g.node(id).expect("node").is_some();

    let one = extract_all(&store, &o, &call, |_| {}).await.expect("one");
    assert_eq!((one.parts_done, calls.get()), (1, 1));
    assert!(holds(&person) && !holds(&late));

    // Switched to two passes: its parts are to do again, and what only the one pass wrote is taken back.
    cc_extract::set_passes(&store, Passes::Two).expect("two");
    assert_eq!(estimate(&store, &o).expect("estimate").calls, 2);
    let two = extract_all(&store, &o, &call, |_| {}).await.expect("two");
    assert_eq!((two.parts_done, two.parts_skipped, calls.get()), (1, 0, 3));
    assert!(two.retracted.nodes >= 1, "{:?}", two.retracted);
    assert!(!holds(&person) && holds(&late));

    // Switched back: read again in one pass, never skipped as done with nothing of it left in the graph.
    cc_extract::set_passes(&store, Passes::One).expect("one");
    assert_eq!(estimate(&store, &o).expect("estimate").calls, 1);
    let back = extract_all(&store, &o, &call, |_| {}).await.expect("back");
    assert_eq!(
        (back.parts_done, back.parts_skipped, calls.get()),
        (1, 0, 4)
    );
    assert!(holds(&person) && !holds(&late));
    assert_eq!(g.stats().expect("stats").edges, 1);
}

#[tokio::test]
async fn a_text_changed_and_changed_back_is_read_again_in_one_pass_never_skipped_as_done() {
    const CHANGED: &str = "# Memo\n\nGrace Hopper approved the budget.";
    let (folder, _t, store) = mapped(&[("memo.md", MEMO)]);
    let o = Ontology::base();
    let calls = Cell::new(0);
    let call = async |_: &str, user: &str, _: &Value| -> Result<String, Entry> {
        calls.set(calls.get() + 1);
        Ok(if user.contains("Grace Hopper") {
            r#"{"entities": [{"type": "PERSON", "name": "Grace Hopper", "quote": "Grace Hopper"}], "relations": []}"#
        } else {
            r#"{"entities": [{"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"}], "relations": []}"#
        }
        .to_string())
    };
    let g = Graph::new(&store).expect("graph");
    let holds = |name: &str| g.node(&NodeId::of("PERSON", name)).expect("node").is_some();
    let write = |text: &str| {
        std::fs::write(folder.path().join("memo.md"), text).expect("write");
        cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("map");
    };

    let first = extract_all(&store, &o, &call, |_| {}).await.expect("first");
    assert_eq!((first.parts_done, calls.get()), (1, 1));
    assert!(holds("Ada Byron"));

    // Its text changes: the new text is read, and what only the old text held is taken back.
    write(CHANGED);
    let changed = extract_all(&store, &o, &call, |_| {})
        .await
        .expect("changed");
    assert_eq!((changed.parts_done, calls.get()), (1, 2));
    assert!(holds("Grace Hopper") && !holds("Ada Byron"));

    // Changed back: the part it once read is to do again, since the graph holds nothing of it now.
    write(MEMO);
    assert_eq!(estimate(&store, &o).expect("estimate").calls, 1);
    let back = extract_all(&store, &o, &call, |_| {}).await.expect("back");
    assert_eq!(
        (back.parts_done, back.parts_skipped, calls.get()),
        (1, 0, 3)
    );
    assert!(holds("Ada Byron") && !holds("Grace Hopper"));
    assert_eq!(cc_extract::read_otherwise(&store, &o).expect("count"), 0);
}

#[tokio::test]
async fn a_project_read_the_other_way_this_once_keeps_its_setting_and_counts_as_read_otherwise() {
    let (_f, _t, store) = mapped(&[("memo.md", MEMO)]);
    let o = Ontology::base();
    let asked = Asked::default();
    let call = async |s: &str, u: &str, schema: &Value| answer_by_pass(&asked, s, u, schema).await;
    let doc = cc_ingest::document_by_path(&store, "memo.md")
        .expect("ok")
        .expect("doc");
    extract_all(&store, &o, &call, |_| {}).await.expect("one");
    assert_eq!(cc_extract::read_otherwise(&store, &o).expect("count"), 0);

    // Read in two passes this once: two calls are estimated and made, and the setting stays one pass.
    assert_eq!(
        cc_extract::estimate_as(&store, &o, Passes::Two)
            .expect("estimate")
            .calls,
        2
    );
    let two = cc_extract::extract_document_as(&store, &doc.id, &o, Passes::Two, &call, |_| {})
        .await
        .expect("two");
    assert_eq!((two.parts_done, asked.borrow().len()), (1, 3));
    assert_eq!(cc_extract::passes(&store).expect("passes"), Passes::One);
    // The graph holds a reading the project is not set to, which the estimate as set shows too.
    assert_eq!(cc_extract::read_otherwise(&store, &o).expect("count"), 1);
    assert_eq!(estimate(&store, &o).expect("estimate").calls, 1);
    assert_eq!(
        cc_extract::estimate_as(&store, &o, Passes::Two)
            .expect("estimate")
            .calls,
        0
    );

    // Read as set again: nothing is read otherwise, and a project switched and not yet mapped is.
    extract_all(&store, &o, &call, |_| {}).await.expect("back");
    assert_eq!(cc_extract::read_otherwise(&store, &o).expect("count"), 0);
    cc_extract::set_passes(&store, Passes::Two).expect("switched");
    assert_eq!(cc_extract::read_otherwise(&store, &o).expect("count"), 1);
}

#[tokio::test]
async fn in_two_passes_a_long_document_is_asked_twice_a_part_of_12_000_characters_sharing_800() {
    // Each sentence its own, so where two parts meet is found one way only.
    let text: String = (1..=500)
        .map(|week| {
            format!("In week {week} Ada Byron decided to delay the launch as the parts came late. ")
        })
        .collect();
    let (_f, _t, store) = mapped(&[("long.md", text.as_str())]);
    let o = Ontology::base();
    cc_extract::set_passes(&store, Passes::Two).expect("switched");
    let asked = Asked::default();
    let call = async |s: &str, u: &str, schema: &Value| -> Result<String, Entry> {
        asked
            .borrow_mut()
            .push((s.to_string(), u.to_string(), schema.clone()));
        Ok(if schema["properties"]["entities"].is_object() {
            r#"{"entities": [
                {"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"},
                {"type": "EVENT", "name": "the delay", "quote": "decided to delay the launch"}]}"#
        } else {
            r#"{"relations": [
                {"from": "Ada Byron", "type": "DECIDED", "to": "the delay", "reason": "she made the call", "quote": "Ada Byron decided to delay"}]}"#
        }
        .to_string())
    };
    let r = extract_all(&store, &o, &call, |_| {}).await.expect("two");
    let asked = asked.borrow();
    let passage = |user: &str| {
        let from = user.find("<<<\n").expect("opens") + 4;
        let to = user.rfind("\n>>>").expect("closes");
        user[from..to].to_string()
    };
    let parts: Vec<String> = asked
        .iter()
        .filter(|(_, _, schema)| schema["properties"]["entities"].is_object())
        .map(|(_, user, _)| passage(user))
        .collect();
    assert!(parts.len() >= 3, "{} parts", parts.len());
    assert_eq!(r.parts_done, parts.len());
    assert_eq!(asked.len(), 2 * parts.len(), "each part is asked twice");
    for (i, pair) in asked.chunks(2).enumerate() {
        assert!(pair[0].2["properties"]["relations"].is_null());
        assert!(pair[1].2["properties"]["entities"].is_null());
        assert_eq!(
            passage(&pair[1].1),
            parts[i],
            "the second pass reads the same part"
        );
    }
    for p in &parts {
        assert!(
            p.chars().count() <= 12_000,
            "{} characters",
            p.chars().count()
        );
    }
    for w in parts.windows(2) {
        // What the next part opens with is where the one before ends, about 800 characters of it.
        let shared = (1..=2_000)
            .find(|n| w[0].ends_with(&w[1][..*n]))
            .expect("neighbours share their seam");
        assert!(shared.abs_diff(800) <= 40, "they share {shared} characters");
        assert!(w[1].starts_with("In week "), "at a sentence's start");
    }
}

#[tokio::test]
async fn in_two_passes_a_second_pass_that_fails_fails_the_part_and_one_out_of_shape_keeps_the_things()
 {
    let (_f, _t, store) = mapped(&[("memo.md", MEMO)]);
    let o = Ontology::base();
    cc_extract::set_passes(&store, Passes::Two).expect("switched");
    let failing = async |_: &str, _: &str, schema: &Value| -> Result<String, Entry> {
        if schema["properties"]["entities"].is_object() {
            Ok(THINGS.to_string())
        } else {
            Err(Entry::new(
                "models/malformed-answer",
                "The model's answer did not fit the shape asked for, twice.",
                "Try again, or choose another model.",
            ))
        }
    };
    let r = extract_all(&store, &o, &failing, |_| {})
        .await
        .expect("runs");
    assert_eq!((r.parts_done, r.failures.len()), (0, 1));
    assert_eq!(
        r.failures[0].why,
        "The model's answer did not fit the shape asked for, twice."
    );
    let g = Graph::new(&store).expect("graph");
    assert_eq!(
        g.stats().expect("stats").nodes,
        0,
        "nothing of a failed part is written"
    );
    assert_eq!(
        estimate(&store, &o).expect("estimate").calls,
        2,
        "both passes are still to do"
    );

    // A second answer that is no list of links: the things stand, and it is counted as one drop.
    let out_of_shape = async |_: &str, _: &str, schema: &Value| -> Result<String, Entry> {
        Ok(if schema["properties"]["entities"].is_object() {
            THINGS.to_string()
        } else {
            r#"{"links": "none"}"#.to_string()
        })
    };
    let r = extract_all(&store, &o, &out_of_shape, |_| {})
        .await
        .expect("retry");
    assert_eq!((r.parts_done, r.nodes_added, r.edges_added), (1, 3, 0));
    assert_eq!(r.drops.get("not-the-schema"), Some(&1));

    // A part that keeps fewer than two things has nothing to link, and is asked once.
    let (_f2, _t2, lone) = mapped(&[("memo.md", MEMO)]);
    cc_extract::set_passes(&lone, Passes::Two).expect("switched");
    let calls = Cell::new(0);
    let one_thing = async |_: &str, _: &str, _: &Value| -> Result<String, Entry> {
        calls.set(calls.get() + 1);
        Ok(
            r#"{"entities": [{"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"}]}"#
                .to_string(),
        )
    };
    let r = extract_all(&lone, &o, &one_thing, |_| {})
        .await
        .expect("lone");
    assert_eq!((r.parts_done, r.nodes_added, calls.get()), (1, 1, 1));
}

#[tokio::test]
async fn a_long_documents_parts_are_asked_side_by_side_and_each_is_counted_as_it_ends() {
    // S329: every part is with the model before the first answers, so a long document's later parts
    // do not wait for its first; how many go to a host at once is the caller's to hold.
    let text: String = (1..=500)
        .map(|week| {
            format!("In week {week} Ada Byron decided to delay the launch as the parts came late. ")
        })
        .collect();
    let (_f, _t, store) = mapped(&[("long.md", text.as_str())]);
    let o = Ontology::base();
    let (asked, in_flight, most) = (Cell::new(0), Cell::new(0), Cell::new(0));
    let call = async |_: &str, _: &str, _: &Value| -> Result<String, Entry> {
        asked.set(asked.get() + 1);
        in_flight.set(in_flight.get() + 1);
        most.set(most.get().max(in_flight.get()));
        // The model takes its time: every other part is asked meanwhile.
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        in_flight.set(in_flight.get() - 1);
        Ok(r#"{"entities": [
            {"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"},
            {"type": "EVENT", "name": "the delay", "quote": "decided to delay the launch"}],
          "relations": [
            {"from": "Ada Byron", "type": "DECIDED", "to": "the delay", "reason": "she made the call", "quote": "Ada Byron decided to delay"}]}"#
            .to_string())
    };
    let doc = cc_ingest::document_by_path(&store, "long.md")
        .expect("ok")
        .expect("doc");
    let mut seen = Vec::new();
    let r = extract_document(&store, &doc.id, &o, &call, |p| seen.push((p.done, p.total)))
        .await
        .expect("read");
    assert!(r.parts_done >= 3, "{} parts", r.parts_done);
    assert_eq!(asked.get(), r.parts_done);
    assert_eq!(most.get(), r.parts_done, "every part was asked at once");
    assert!(r.failures.is_empty());
    let counted: Vec<_> = (1..=r.parts_done).map(|n| (n, r.parts_done)).collect();
    assert_eq!(seen, counted);
    // The whole document's reading is one reading: the same things, each found once.
    assert_eq!((r.nodes_added, r.edges_added), (2, 1));
}

/// S426: where System One finds the causes, one in the chat model's reply is left out and counted;
/// what else it read stands.
#[tokio::test]
async fn a_cause_in_a_reading_is_left_out_where_the_decision_model_finds_them() {
    for (causes_apart, links) in [(false, 2), (true, 1)] {
        let (_f, _t, store) = mapped(&[("memo.md", MEMO)]);
        let o = Ontology::base();
        let doc = cc_ingest::document_by_path(&store, "memo.md")
            .expect("ok")
            .expect("doc");
        let plan = cc_extract::PartPlan {
            causes_apart,
            ..Default::default()
        };
        let call = async |_: &str, _: &str, _: &Value| Ok(ANSWER.to_string());
        let r = cc_extract::extract_document_planned(
            &store,
            &doc.id,
            &o,
            Passes::default(),
            &plan,
            call,
            |_| {},
        )
        .await
        .expect("read");
        assert_eq!(r.edges_added, links);
        assert_eq!(
            r.drops.get("cause-found-apart").copied(),
            causes_apart.then_some(1)
        );
        let decided = Graph::new(&store).expect("graph").edge(
            &NodeId::of("PERSON", "Ada Byron"),
            "DECIDED",
            &NodeId::of("EVENT", "the delay"),
        );
        assert!(decided.expect("read").is_some());
    }
}
