//! Story S127 (the gate acts): once the person's labels draw its line, extraction reads only the chunks
//! that pass, grouped into parts at chunk boundaries; a chunk set aside stays searchable by words and by
//! meaning and is counted; until the line is drawn, and with no gate, every chunk is read.

use cc_catalogue::Entry;
use cc_core::Label;
use cc_extract::{
    GateReport, Owed, Passes, estimate, extract_document, gate_chunks, gate_not_run, label_passage,
    parts_owed, passage_item, set_aside, set_passes,
};
use cc_graph::{Graph, NodeId, Ontology};
use cc_ingest::Embed;
use cc_store::ProjectStore;
use cc_store::testing::{TempDir, temp_project};
use serde_json::Value;
use std::cell::RefCell;

const DECISION: &str = "Ada Byron decided to delay the launch.";
const LISTING: &str = "Contents. See also. Back to top.";
const CAUSE: &str = "The parts arrived late, which caused the delay.";
/// Words only the listing holds.
const LISTED: &str = "Back to top";
const MODEL: &str = "m";

/// One paragraph of about 950 characters, which the chunker keeps as one chunk: `lead`, then `filler`
/// over and over.
fn paragraph(lead: &str, filler: &str) -> String {
    let mut p = lead.to_string();
    while p.chars().count() < 900 {
        p.push(' ');
        p.push_str(filler);
    }
    p
}

fn listing() -> String {
    paragraph(LISTING, "Page one. Page two. Page three.")
}

/// Three passages: a decision, a listing with nothing worth the graph, and a cause.
fn minutes() -> String {
    [
        paragraph(DECISION, "The room was booked for the morning."),
        listing(),
        paragraph(CAUSE, "The crates were counted twice."),
    ]
    .join("\n\n")
}

/// A folder of 45 one-passage notes and `files`, mapped.
fn mapped(files: &[(&str, String)]) -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new("gate-reads-folder").expect("folder");
    for i in 0..45 {
        std::fs::write(
            folder.path().join(format!("note-{i:02}.md")),
            format!("Note {i} of the invented minutes."),
        )
        .expect("write");
    }
    for (name, text) in files {
        std::fs::write(folder.path().join(name), text).expect("write");
    }
    let (t, store) = temp_project("gate-reads").expect("project");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("map");
    (folder, t, store)
}

/// The gate's answer: a listing holds nothing, anything else does.
fn yes(text: &str) -> f64 {
    if text.contains(LISTED) { 0.02 } else { 0.9 }
}

async fn gate(store: &ProjectStore) -> GateReport {
    let judge = async |text: &str| Ok::<_, Entry>(yes(text));
    gate_chunks(store, MODEL, &judge, &|| false)
        .await
        .expect("gate")
}

/// The gate runs, the person keeps every note, and the gate runs again: its line is 0.850.
async fn calibrated(store: &ProjectStore) -> GateReport {
    let shadow = gate(store).await;
    for p in &shadow.state.passages {
        if p.text.starts_with("Note ") {
            assert!(label_passage(store, &p.item, Label::Kept).expect("label"));
        }
    }
    let acting = gate(store).await;
    assert_eq!(
        acting.state.calibration.line.expect("calibrated").line(),
        850
    );
    acting
}

/// A model call that keeps each passage it was shown and answers with what it can quote from it.
fn reader(
    seen: &RefCell<Vec<String>>,
) -> impl AsyncFn(&str, &str, &Value) -> Result<String, Entry> + '_ {
    async move |_system: &str, user: &str, _schema: &Value| {
        seen.borrow_mut().push(user.to_string());
        Ok(r#"{"entities": [
            {"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"},
            {"type": "EVENT", "name": "late parts", "quote": "The parts arrived late"},
            {"type": "EVENT", "name": "the listing", "quote": "Back to top"}],
          "relations": []}"#
            .to_string())
    }
}

fn doc_id(store: &ProjectStore, path: &str) -> String {
    cc_ingest::document_by_path(store, path)
        .expect("ok")
        .expect("doc")
        .id
}

/// Each known word lights one dimension. Unit length.
struct Fake;

fn vector(text: &str) -> Vec<f32> {
    let mut v = [0f32; 3];
    for w in text.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        match w {
            "contents" | "page" => v[0] += 1.0,
            "delay" | "late" => v[1] += 1.0,
            "note" => v[2] += 1.0,
            _ => {}
        }
    }
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    v.iter().map(|x| x / n).collect()
}

impl Embed for Fake {
    fn model(&self) -> &str {
        "fake-3"
    }
    fn documents(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>, Entry> {
        Ok(texts.iter().map(|t| vector(t)).collect())
    }
}

/// Criteria 1 and 4: with a line drawn from labels, the listing is never shown to the model, the two
/// passages around it are read as two parts, the listing is counted, and it is still found by its
/// words and by its meaning.
#[tokio::test]
async fn extraction_reads_only_the_chunks_that_pass_and_a_chunk_set_aside_stays_searchable() {
    let (_f, _t, store) = mapped(&[("minutes.md", minutes())]);
    cc_ingest::embed_chunks(&store, &mut Fake, |_, _| {}, &|| false).expect("embed");
    let o = Ontology::base();
    let id = doc_id(&store, "minutes.md");
    assert_eq!(cc_ingest::chunks(&store, &id).expect("chunks").len(), 3);
    // Learning: every chunk would be read, the three as one part.
    gate(&store).await;
    let e = estimate(&store, &o).expect("estimate");
    assert_eq!((e.documents, e.calls, e.chunks), (46, 46, 48));

    calibrated(&store).await;
    let aside = set_aside(&store, Some(&id)).expect("set aside");
    assert_eq!(
        aside.len(),
        1,
        "the listing, and it is not the 1 in 20 sample"
    );
    assert_eq!(
        (aside[0].item.as_str(), aside[0].yes, aside[0].line),
        (passage_item(&listing()).as_str(), 20, 850)
    );
    // The estimate counts what will be read: two parts of one chunk each.
    let e = estimate(&store, &o).expect("estimate");
    assert_eq!((e.documents, e.calls, e.chunks), (46, 47, 47));

    let seen = RefCell::new(Vec::new());
    let r = extract_document(&store, &id, &o, reader(&seen), |_| {})
        .await
        .expect("extract");
    {
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2, "two parts, split where the listing was");
        assert!(seen.iter().all(|p| !p.contains(LISTED)), "{seen:?}");
        assert!(seen[0].contains(DECISION) && !seen[0].contains(CAUSE));
        assert!(seen[1].contains(CAUSE) && !seen[1].contains(DECISION));
    }
    assert_eq!((r.parts_done, r.passages, r.set_aside), (2, 3, 1));
    assert_eq!(r.nodes_added, 2, "nothing from the listing");
    let g = Graph::new(&store).expect("graph");
    assert!(
        g.node(&NodeId::of("PERSON", "Ada Byron"))
            .expect("node")
            .is_some()
    );
    assert!(
        g.node(&NodeId::of("EVENT", "the listing"))
            .expect("node")
            .is_none()
    );
    assert_eq!(
        parts_owed(&store, &id, &o, Passes::One).expect("owed"),
        Owed::Nothing
    );

    // Still found by its words, and by its meaning.
    let by_words = cc_ingest::search(&store, LISTED, 5).expect("search");
    assert!(
        by_words
            .iter()
            .any(|h| h.chunk.doc_id == id && h.chunk.text.starts_with(LISTING)),
        "{by_words:?}"
    );
    let by_meaning =
        cc_ingest::search_by_meaning(&store, "fake-3", &vector("contents page"), 1).expect("near");
    assert!(
        by_meaning[0].0.text.starts_with(LISTING) && by_meaning[0].1 > 0.9,
        "{by_meaning:?}"
    );

    // Again: nothing is asked, and the listing is still counted as left out.
    let again = extract_document(&store, &id, &o, reader(&seen), |_| {})
        .await
        .expect("again");
    assert_eq!(
        (again.parts_done, again.parts_skipped, again.set_aside),
        (0, 2, 1)
    );
    assert!(!again.reading_changed);
    assert_eq!(seen.borrow().len(), 2);
}

/// Criterion 3's shadow, and the failures: until labels draw the line every chunk is read; an answer
/// that fails counts as yes, so its chunk is read; and with no gate at all a chunk set aside before is
/// read again.
#[tokio::test]
async fn every_chunk_is_read_while_the_gate_learns_when_its_answer_fails_and_when_it_does_not_run()
{
    let (_f, _t, store) = mapped(&[("minutes.md", minutes()), ("agenda.md", minutes())]);
    let o = Ontology::base();
    let id = doc_id(&store, "minutes.md");
    let shadow = gate(&store).await;
    assert!(shadow.state.calibration.line.is_err());
    assert!(set_aside(&store, None).expect("none").is_empty());
    let seen = RefCell::new(Vec::new());
    let r = extract_document(&store, &id, &o, reader(&seen), |_| {})
        .await
        .expect("extract");
    assert_eq!((r.parts_done, r.passages, r.set_aside), (1, 3, 0));
    assert!(seen.borrow()[0].contains(LISTED), "the listing was read");

    // A second project, where the gate's answer on each listing fails: counted as yes, so read.
    let (_f2, _t2, failing) = mapped(&[("minutes.md", minutes())]);
    let judge = async |text: &str| {
        if text.contains(LISTED) {
            Err(Entry::new("models/x", "No answer.", "Try again."))
        } else {
            Ok(0.9)
        }
    };
    let first = gate_chunks(&failing, MODEL, &judge, &|| false)
        .await
        .expect("gate");
    assert_eq!(first.failed, 1);
    for p in &first.state.passages {
        if p.text.starts_with("Note ") {
            label_passage(&failing, &p.item, Label::Kept).expect("label");
        }
    }
    let acting = gate_chunks(&failing, MODEL, &judge, &|| false)
        .await
        .expect("gate");
    assert!(acting.state.calibration.line.is_ok() && acting.failed == 1);
    let id2 = doc_id(&failing, "minutes.md");
    let seen2 = RefCell::new(Vec::new());
    let r = extract_document(&failing, &id2, &o, reader(&seen2), |_| {})
        .await
        .expect("extract");
    assert_eq!((r.parts_done, r.set_aside), (1, 0));
    assert!(seen2.borrow()[0].contains(LISTED));

    // In the first project the line is drawn, and the agenda, not yet read, is read without its
    // listing. Then System One is gone: the gate does not run, and the listing is read after all.
    calibrated(&store).await;
    let agenda = doc_id(&store, "agenda.md");
    let seen3 = RefCell::new(Vec::new());
    let gated = extract_document(&store, &agenda, &o, reader(&seen3), |_| {})
        .await
        .expect("gated");
    assert_eq!((gated.parts_done, gated.set_aside), (2, 1));
    assert!(seen3.borrow().iter().all(|p| !p.contains(LISTED)));
    gate_not_run(&store).expect("not run");
    assert_eq!(
        parts_owed(&store, &agenda, &o, Passes::One).expect("owed"),
        Owed::Untried
    );
    let whole = extract_document(&store, &agenda, &o, reader(&seen3), |_| {})
        .await
        .expect("whole");
    assert_eq!((whole.parts_done, whole.set_aside), (1, 0));
    assert!(whole.reading_changed, "the reading without it is forgotten");
    assert!(seen3.borrow()[2].contains(LISTED));
    assert!(
        Graph::new(&store)
            .expect("graph")
            .node(&NodeId::of("EVENT", "the listing"))
            .expect("node")
            .is_some()
    );

    // System One is back, and the gate sets the listing aside again: the agenda, read in full since,
    // stays as read, so the gate saves nothing on it until it has to be read again.
    gate(&store).await;
    assert_eq!(set_aside(&store, Some(&agenda)).expect("aside").len(), 1);
    assert_eq!(
        parts_owed(&store, &agenda, &o, Passes::One).expect("owed"),
        Owed::Nothing
    );
    let kept = extract_document(&store, &agenda, &o, reader(&seen3), |_| {})
        .await
        .expect("kept");
    assert_eq!((kept.parts_done, kept.set_aside), (0, 0));
}

/// A document read whole before the line was drawn stays as read only while every part of that
/// reading is recorded done as the project is read now. Read in the other number of passes it has to
/// be read again, so it is read without the chunk set aside, and stays so when switched back.
#[tokio::test]
async fn a_document_read_whole_before_is_read_without_what_is_set_aside_once_it_is_read_again() {
    let (_f, _t, store) = mapped(&[("minutes.md", minutes())]);
    let o = Ontology::base();
    let id = doc_id(&store, "minutes.md");
    gate(&store).await;
    let seen = RefCell::new(Vec::new());
    extract_document(&store, &id, &o, reader(&seen), |_| {})
        .await
        .expect("whole");
    assert!(seen.borrow()[0].contains(LISTED));
    calibrated(&store).await;
    assert_eq!(
        parts_owed(&store, &id, &o, Passes::One).expect("owed"),
        Owed::Nothing
    );

    set_passes(&store, Passes::Two).expect("passes");
    assert_eq!(
        parts_owed(&store, &id, &o, Passes::Two).expect("owed"),
        Owed::Untried
    );
    let before = seen.borrow().len();
    let two = extract_document(&store, &id, &o, reader(&seen), |_| {})
        .await
        .expect("two passes");
    assert_eq!((two.passages, two.set_aside), (3, 1));
    assert!(two.reading_changed, "the whole reading is forgotten");
    assert!(seen.borrow().len() > before);
    assert!(seen.borrow()[before..].iter().all(|p| !p.contains(LISTED)));

    set_passes(&store, Passes::One).expect("passes");
    let before = seen.borrow().len();
    let back = extract_document(&store, &id, &o, reader(&seen), |_| {})
        .await
        .expect("one pass");
    assert_eq!((back.parts_done, back.passages, back.set_aside), (2, 3, 1));
    assert!(seen.borrow()[before..].iter().all(|p| !p.contains(LISTED)));
}

/// A document read whole before the line was drawn stays as it was read: nothing is asked again to
/// read less. Once its text changes it is read as the gate now has it, and what the listing gave the
/// graph is taken back.
#[tokio::test]
async fn a_document_read_whole_before_stays_as_read_until_its_text_changes() {
    let (folder, _t, store) = mapped(&[("minutes.md", minutes())]);
    let o = Ontology::base();
    let id = doc_id(&store, "minutes.md");
    gate(&store).await;
    let seen = RefCell::new(Vec::new());
    extract_document(&store, &id, &o, reader(&seen), |_| {})
        .await
        .expect("whole");
    let listed = NodeId::of("EVENT", "the listing");
    let has_listing = || {
        Graph::new(&store)
            .expect("graph")
            .node(&listed)
            .expect("node")
            .is_some()
    };
    assert!(has_listing());

    calibrated(&store).await;
    assert_eq!(set_aside(&store, Some(&id)).expect("aside").len(), 1);
    assert_eq!(
        parts_owed(&store, &id, &o, Passes::One).expect("owed"),
        Owed::Nothing
    );
    let again = extract_document(&store, &id, &o, reader(&seen), |_| {})
        .await
        .expect("again");
    assert_eq!(
        (again.parts_done, again.parts_skipped, again.set_aside),
        (0, 1, 0),
        "read before, so nothing of it is left out"
    );
    assert_eq!(seen.borrow().len(), 1);
    assert!(has_listing());

    // A fourth passage is added: the document is read as the gate has it now.
    std::fs::write(
        folder.path().join("minutes.md"),
        format!(
            "{}\n\n{}",
            minutes(),
            paragraph(
                "The opening moved to 9 June.",
                "The notice went out that week."
            )
        ),
    )
    .expect("write");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("map");
    gate(&store).await;
    let changed = extract_document(&store, &id, &o, reader(&seen), |_| {})
        .await
        .expect("changed");
    assert_eq!(
        (changed.parts_done, changed.passages, changed.set_aside),
        (2, 4, 1)
    );
    assert!(seen.borrow()[1..].iter().all(|p| !p.contains(LISTED)));
    assert!(!has_listing(), "what only the listing said is taken back");
}

/// The 1 in 20 of the passages below the line that still go the slow way are read.
#[tokio::test]
async fn a_passage_below_the_line_that_is_the_sample_is_still_read() {
    // A listing whose text is one of the sample.
    let sample = (0..2_000)
        .map(|i| paragraph(&format!("{LISTING} Sheet {i}."), "Page one. Page two."))
        .find(|p| cc_core::sampled(&format!("chunk gate {}", passage_item(p))))
        .expect("one in twenty is");
    let text = [
        paragraph(DECISION, "The room was booked for the morning."),
        sample.clone(),
        paragraph(CAUSE, "The crates were counted twice."),
    ]
    .join("\n\n");
    let (_f, _t, store) = mapped(&[("minutes.md", text)]);
    let o = Ontology::base();
    let id = doc_id(&store, "minutes.md");
    let acting = calibrated(&store).await;
    assert_eq!(acting.state.sampled(), 1);
    assert!(set_aside(&store, None).expect("aside").is_empty());
    let seen = RefCell::new(Vec::new());
    let r = extract_document(&store, &id, &o, reader(&seen), |_| {})
        .await
        .expect("extract");
    assert_eq!((r.parts_done, r.passages, r.set_aside), (1, 3, 0));
    assert!(seen.borrow()[0].contains(&sample));
}

/// Criterion 1's grouping: the passing chunks on each side of one set aside are grouped as a whole
/// document's are, a part of at most 12,000 characters starting and ending where a chunk does, and no
/// part bridges the chunk set aside; read in two passes it is the same.
#[tokio::test]
async fn parts_are_runs_of_passing_chunks_that_never_bridge_a_chunk_set_aside() {
    let filler = "The room was booked for the morning.";
    let long = |listing_at: usize| {
        (0..30)
            .map(|i| {
                if i == listing_at {
                    listing()
                } else {
                    paragraph(&format!("Item {i} was agreed by Ada Byron."), filler)
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    for passes in [Passes::One, Passes::Two] {
        let (_f, _t, store) = mapped(&[("long.md", long(25))]);
        set_passes(&store, passes).expect("passes");
        let o = Ontology::base();
        let id = doc_id(&store, "long.md");
        let chunks = cc_ingest::chunks(&store, &id).expect("chunks");
        assert_eq!(chunks.len(), 30);
        calibrated(&store).await;
        let aside = set_aside(&store, Some(&id)).expect("aside");
        assert_eq!(aside.len(), 1);
        let skipped = chunks
            .iter()
            .find(|c| c.id == aside[0].chunk)
            .expect("the chunk");
        let seen = RefCell::new(Vec::new());
        let r = extract_document(&store, &id, &o, reader(&seen), |_| {})
            .await
            .expect("extract");
        assert_eq!((r.passages, r.set_aside), (30, 1), "{passes:?}");
        assert!(r.failures.is_empty());
        assert!(seen.borrow().iter().all(|p| !p.contains(LISTED)));
        let parts: Vec<(usize, usize)> = store
            .db()
            .rows(
                "SELECT start_char, end_char FROM extract_part WHERE doc_id = ? ORDER BY start_char",
                &[id.as_str().into()],
            )
            .expect("parts")
            .iter()
            .map(|row| {
                (
                    usize::try_from(row.int(0).expect("start")).expect("start"),
                    usize::try_from(row.int(1).expect("end")).expect("end"),
                )
            })
            .collect();
        assert_eq!(
            parts.len(),
            3,
            "{passes:?}: two before it, one after: {parts:?}"
        );
        for (start, end) in &parts {
            assert!(end - start <= cc_extract::PART_CHARS);
            assert!(
                *end <= skipped.start || *start >= skipped.end,
                "{passes:?}: the part {start}..{end} bridges the chunk set aside"
            );
            assert!(
                chunks.iter().any(|c| c.end == *end),
                "{passes:?}: the part ends where a chunk does"
            );
            if passes == Passes::One {
                assert!(chunks.iter().any(|c| c.start == *start));
            }
        }
        // Every passing chunk is in a part.
        for c in chunks.iter().filter(|c| c.id != skipped.id) {
            assert!(
                parts.iter().any(|(s, e)| *s <= c.start && c.end <= *e)
                    || passes == Passes::Two
                        && parts.iter().any(|(s, e)| *s < c.end && c.start < *e),
                "{passes:?}: chunk {}..{} is read",
                c.start,
                c.end
            );
        }
        // The parts on each side start and end at the run's own ends.
        assert!(parts.iter().any(|(_, e)| *e == chunks[24].end));
        assert!(parts.iter().any(|(s, _)| *s == chunks[26].start));
    }
}
