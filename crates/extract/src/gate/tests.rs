//! The gate with a scripted judge: answers kept and never asked again, learning until the person's
//! labels draw its line, what it sets aside and samples, kept for extraction only under that line, an
//! answer standing only for its text, a failed answer counted as yes, and a stop.

use super::*;
use cc_core::{Label, Uncalibrated, Way};
use cc_ingest::map_folder;
use cc_store::testing::{TempDir, temp_project};
use std::cell::Cell;

fn project() -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new("gate-folder").unwrap();
    for (name, text) in [
        (
            "decision.md",
            "Helen Okafor decided on 24 February to postpone the opening.",
        ),
        ("contents.md", "Contents. See also. Back to top."),
        ("cases.md", "The display cases arrive on 27 March."),
    ] {
        std::fs::write(folder.path().join(name), text).unwrap();
    }
    let (data, store) = temp_project("gate").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    (folder, data, store)
}

#[tokio::test(flavor = "current_thread")]
async fn each_chunk_is_asked_once_and_the_share_it_would_skip_is_said() {
    let (_f, _d, store) = project();
    let asked = Cell::new(0);
    let judge = async |text: &str| {
        asked.set(asked.get() + 1);
        Ok::<_, Entry>(if text.starts_with("Contents") {
            0.1
        } else {
            0.9
        })
    };
    let r = gate_chunks(&store, "tev1:4b", &judge, &|| false)
        .await
        .unwrap();
    assert_eq!((r.asked, r.already, r.failed, r.total), (3, 0, 0, 3));
    // With no labels it is learning, and sets nothing aside.
    assert_eq!(
        r.words(),
        "The System One gate read 3 passages and set none aside, as it is learning from your decisions: of the passages you labelled, you kept 0 and set aside 0; it sets nothing aside until you have kept 40."
    );
    assert!(r.state.passages.iter().all(|p| p.way == Way::Shadow));
    assert_eq!(r.state.passages[0].yes, 100, "lowest first");
    let again = gate_chunks(&store, "tev1:4b", &judge, &|| false)
        .await
        .unwrap();
    assert_eq!((again.asked, again.already), (0, 3));
    assert_eq!(asked.get(), 3, "never asked again");
}

/// S080: a page read from the web is cited, never extracted, so the gate asks none of its passages
/// and offers none for a label, even where an answer was kept under a passage's number before.
#[tokio::test(flavor = "current_thread")]
async fn a_page_read_from_the_web_is_not_asked_or_offered_for_a_label() {
    let (_f, _d, store) = project();
    let scratch = TempDir::new("gate-scratch").unwrap();
    let (page, _) = cc_ingest::keep_fetched(
        &store,
        &cc_ingest::InProcess,
        scratch.path(),
        &cc_ingest::FetchedPage {
            asked: "https://ports.example.org/lights",
            address: "https://ports.example.org/lights",
            host: "ports.example.org",
            kind: "html",
            query: None,
            at: 1_794_319_320,
        },
        b"<p>Ada Byron decided to delay the launch of the harbour lights.</p>".to_vec(),
        &cc_ingest::Caps::default(),
    )
    .unwrap();
    let seen = std::cell::RefCell::new(Vec::new());
    let judge = async |text: &str| {
        seen.borrow_mut().push(text.to_string());
        Ok::<_, Entry>(0.9)
    };
    let r = gate_chunks(&store, "tev1:4b", &judge, &|| false)
        .await
        .unwrap();
    assert_eq!(
        (r.asked, r.failed, r.total),
        (3, 0, 3),
        "the folder's three"
    );
    assert!(
        seen.borrow().iter().all(|t| !t.contains("Ada Byron")),
        "the page's passage was not asked: {:?}",
        seen.borrow()
    );
    assert!(r.state.passages.iter().all(|p| p.path != page.path));

    // An answer kept under the page's passage's number (as one left by a passage since replaced
    // would be) is not the page's: it is not listed, counted or offered for a label.
    store
        .db()
        .exec(
            "INSERT INTO chunk_gate (chunk_n, model, yes)
             SELECT c.n, 'tev1:4b', 0.05 FROM chunk c WHERE c.doc_id = ?1",
            &[Val::from(page.id.as_str())],
        )
        .unwrap();
    let state = gate_state(&store, "tev1:4b").unwrap();
    assert_eq!(state.passages.len(), 3);
    assert!(state.passages.iter().all(|p| p.path != page.path));
    assert!(state.to_review(10).iter().all(|p| p.path != page.path));
    let again = gate_chunks(&store, "tev1:4b", &judge, &|| false)
        .await
        .unwrap();
    assert_eq!((again.asked, again.already, again.total), (0, 3, 3));
}

/// Sixty one-passage notes, the gate's yes for note `i` being `i` hundredths.
fn notes() -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new("gate-notes").unwrap();
    for i in 0..60 {
        std::fs::write(
            folder.path().join(format!("note-{i:02}.md")),
            format!("Note {i} of the invented minutes."),
        )
        .unwrap();
    }
    let (data, store) = temp_project("gate-notes").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    (folder, data, store)
}

fn note_yes(text: &str) -> f64 {
    let n: f64 = text
        .split_whitespace()
        .nth(1)
        .and_then(|w| w.parse().ok())
        .unwrap_or(0.0);
    n / 100.0
}

#[tokio::test(flavor = "current_thread")]
async fn labels_draw_the_line_and_no_passage_kept_is_set_aside() {
    let (_f, _d, store) = notes();
    let judge = async |text: &str| Ok::<_, Entry>(note_yes(text));
    let r = gate_chunks(&store, "pplx-decider-flash:4b", &judge, &|| false)
        .await
        .unwrap();
    assert_eq!(r.total, 60);
    // The person keeps notes 20 to 59 and sets aside notes 0 to 9.
    for p in &r.state.passages {
        let i = (note_yes(&p.text) * 100.0).round() as u16;
        let label = match i {
            20.. => Some(Label::Kept),
            0..10 => Some(Label::SetAside),
            _ => None,
        };
        if let Some(l) = label {
            assert!(label_passage(&store, &p.item, l).unwrap());
        }
    }
    assert!(!label_passage(&store, "0000000000000000", Label::Kept).unwrap());
    let s = gate_state(&store, "pplx-decider-flash:4b").unwrap();
    let line = s.calibration.line.expect("calibrated");
    assert_eq!(line.line(), 150, "0.050 below the lowest kept, 0.200");
    assert_eq!(s.calibration.separation, Some(1000));
    assert_eq!(s.calibration.set_aside_below, 10);
    let saving = s.saving.expect("a saving");
    assert_eq!((saving.below, saving.of, saving.percent()), (15, 60, 25));
    // Nothing kept is set aside or sampled; below the line each passage is set aside or the sample.
    for p in &s.passages {
        if p.label == Some(Label::Kept) {
            assert_eq!(p.way, Way::Slow, "{}", p.text);
        }
        if p.yes < 150 {
            assert!(matches!(p.way, Way::SetAside | Way::Sampled), "{}", p.text);
            assert_eq!(
                p.way == Way::Sampled,
                cc_core::sampled(&format!("chunk gate {}", p.item))
            );
        } else {
            assert_eq!(p.way, Way::Slow);
        }
    }
    assert_eq!(s.set_aside().count() + s.sampled(), 15);
    // What it would set aside comes first for review, then the lowest unlabelled.
    let review = s.to_review(50);
    assert_eq!(review.len(), 10, "notes 10 to 19 are unlabelled");
    assert!(review.iter().all(|p| p.label.is_none()));
    let first_kept = review
        .iter()
        .position(|p| p.way != Way::SetAside)
        .unwrap_or(10);
    assert!(review[..first_kept].iter().all(|p| p.way == Way::SetAside));
    let words = gate_chunks(&store, "pplx-decider-flash:4b", &judge, &|| false)
        .await
        .unwrap()
        .words();
    assert!(
        words.starts_with(&format!(
            "The System One gate read 60 passages; it is calibrated on your decisions: its line is 0.150, 0.050 below the lowest of the 40 passages you kept; it scores a kept one above a set-aside one 100% of the time; 10 of the 10 you set aside are below it. Below its line are 15 passages (25%): it sets aside {}, listed for your review, and sends {} the slow way as the 1 in 20 sample. Extraction reads only the passages that pass; a document already read in full stays as read until it has to be read again.",
            s.set_aside().count(),
            s.sampled()
        )),
        "{words}"
    );
    // Another model's answers draw their own line from the same labels.
    let other = gate_state(&store, "tev1:4b").unwrap();
    assert!(other.passages.is_empty() && other.calibration.line.is_err());
    assert_eq!(
        gate_models(&store).unwrap(),
        vec![("pplx-decider-flash:4b".to_string(), 60)]
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_label_on_a_passage_kept_lowest_holds_the_line_below_it() {
    let (_f, _d, store) = notes();
    let judge = async |text: &str| Ok::<_, Entry>(note_yes(text));
    let r = gate_chunks(&store, "m", &judge, &|| false).await.unwrap();
    for p in &r.state.passages {
        label_passage(&store, &p.item, Label::Kept).unwrap();
    }
    // Every note kept, the lowest given 0.000: no line keeps it, so the gate goes on learning.
    let s = gate_state(&store, "m").unwrap();
    assert!(s.calibration.line.is_err());
    assert!(s.passages.iter().all(|p| p.way == Way::Shadow));
    assert!(s.words().contains("learning from your decisions"));
}

#[tokio::test(flavor = "current_thread")]
async fn a_text_repeated_in_many_chunks_is_one_decision_at_its_lowest_score_kept() {
    // Forty notes, and one footer repeated in five documents, answered 0.10 to 0.50 as asked.
    let folder = TempDir::new("gate-repeats").unwrap();
    for i in 20..60 {
        std::fs::write(
            folder.path().join(format!("note-{i:02}.md")),
            format!("Note {i} of the invented minutes."),
        )
        .unwrap();
    }
    for k in 0..5 {
        std::fs::write(
            folder.path().join(format!("footer-{k}.md")),
            "Footer printed on every invented page.",
        )
        .unwrap();
    }
    let (_d, store) = temp_project("gate-repeats").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    let footers = Cell::new(0);
    let judge = async |text: &str| {
        Ok::<_, Entry>(if text.starts_with("Footer") {
            footers.set(footers.get() + 1);
            f64::from(footers.get()) / 10.0
        } else {
            note_yes(text)
        })
    };
    let r = gate_chunks(&store, "m", &judge, &|| false).await.unwrap();
    assert_eq!(r.total, 45);
    // The footer is listed for review once.
    assert_eq!(r.state.to_review(100).len(), 41);
    let footer = r
        .state
        .passages
        .iter()
        .find(|p| p.text.starts_with("Footer"))
        .map(|p| p.item.clone())
        .unwrap();
    // Thirty-five notes kept, and the footer once: thirty-six decisions, not forty, so it is learning.
    assert!(label_passage(&store, &footer, Label::Kept).unwrap());
    for p in &r.state.passages {
        if p.text.starts_with("Note") && p.yes < 550 {
            assert!(label_passage(&store, &p.item, Label::Kept).unwrap());
        }
    }
    let s = gate_state(&store, "m").unwrap();
    assert_eq!(s.calibration.kept, 36);
    assert_eq!(s.calibration.line, Err(Uncalibrated::FewKept { kept: 36 }));
    assert_eq!(
        s.passages
            .iter()
            .filter(|p| p.label == Some(Label::Kept))
            .count(),
        40,
        "the footer's label holds on all five"
    );
    // With every note kept the line is drawn below the footer's lowest score, so no copy is set aside.
    for p in &r.state.passages {
        if p.text.starts_with("Note") {
            label_passage(&store, &p.item, Label::Kept).unwrap();
        }
    }
    let s = gate_state(&store, "m").unwrap();
    let line = s.calibration.line.expect("calibrated");
    assert_eq!(
        (line.kept(), line.lowest_kept(), line.line()),
        (41, 100, 50)
    );
    assert!(
        s.passages
            .iter()
            .filter(|p| p.text.starts_with("Footer"))
            .all(|p| p.way == Way::Slow)
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_answer_counts_as_yes_and_is_asked_again() {
    let (_f, _d, store) = project();
    let fail = async |_t: &str| Err::<f64, _>(Entry::new("models/x", "No answer.", "Try again."));
    let r = gate_chunks(&store, "tev1:4b", &fail, &|| false)
        .await
        .unwrap();
    assert_eq!((r.asked, r.failed, r.total), (0, 3, 3));
    assert!(r.words().ends_with(" 3 answers failed and counted as yes."));
    let ok = async |_t: &str| Ok::<_, Entry>(0.9);
    assert_eq!(
        gate_chunks(&store, "tev1:4b", &ok, &|| false)
            .await
            .unwrap()
            .asked,
        3
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_stop_asks_nothing_more() {
    let (_f, _d, store) = project();
    let judge = async |_t: &str| Ok::<_, Entry>(0.9);
    let r = gate_chunks(&store, "tev1:4b", &judge, &|| true)
        .await
        .unwrap();
    assert_eq!(r.asked, 0);
}

/// Labels notes 20 to 59 kept and 0 to 9 fine to set aside, as the person might.
fn label_notes(store: &ProjectStore, state: &GateState) {
    for p in &state.passages {
        let i = (note_yes(&p.text) * 100.0).round() as u16;
        let label = match i {
            20.. => Some(Label::Kept),
            0..10 => Some(Label::SetAside),
            _ => None,
        };
        if let Some(l) = label {
            assert!(label_passage(store, &p.item, l).unwrap());
        }
    }
}

/// S127: what extraction leaves unread is kept only under a line the person's labels drew, and is
/// exactly what the line sets aside: nothing kept, nothing at or above it, and not the 1 in 20 sample.
/// With no line, or no gate, nothing is.
#[tokio::test(flavor = "current_thread")]
async fn what_is_set_aside_for_extraction_is_kept_only_under_a_calibrated_line() {
    let (_f, _d, store) = notes();
    let judge = async |text: &str| Ok::<_, Entry>(note_yes(text));
    let shadow = gate_chunks(&store, "m", &judge, &|| false).await.unwrap();
    assert!(shadow.state.calibration.line.is_err());
    assert!(
        set_aside(&store, None).unwrap().is_empty(),
        "learning: nothing is set aside"
    );

    // Labels alone set nothing aside: the gate does, when it next runs.
    label_notes(&store, &shadow.state);
    assert!(set_aside(&store, None).unwrap().is_empty());
    // Between maps the gate says what the next map sets aside, never that it is set aside already.
    let ahead = gate_state(&store, "m").unwrap();
    let said = ahead.words_before_a_map();
    assert!(
        said.contains(&format!(
            "Below its line are 15 passages (25%): the next map sets aside {}, listed for your review",
            ahead.set_aside().count()
        )) && !said.contains("it sets aside"),
        "{said}"
    );
    let acting = gate_chunks(&store, "m", &judge, &|| false).await.unwrap();
    assert_eq!(acting.asked, 0, "no passage is asked again");
    let kept = set_aside(&store, None).unwrap();
    let mut listed: Vec<&str> = kept.iter().map(|s| s.chunk.as_str()).collect();
    let mut expected: Vec<&str> = acting.state.set_aside().map(|p| p.chunk.as_str()).collect();
    listed.sort();
    expected.sort();
    assert_eq!(listed, expected);
    assert_eq!(kept.len() + acting.state.sampled(), 15, "below 0.150");
    assert!(
        acting.state.sampled() >= 1,
        "one of the fifteen is the sample"
    );
    for s in &kept {
        assert_eq!((s.model.as_str(), s.line), ("m", 150));
        assert!(s.yes < 150);
        let p = acting
            .state
            .passages
            .iter()
            .find(|p| p.chunk == s.chunk)
            .unwrap();
        assert_ne!(p.label, Some(Label::Kept));
        assert_eq!(s.item, p.item);
    }
    // One document's alone.
    let doc = cc_ingest::document_by_path(&store, "note-03.md")
        .unwrap()
        .unwrap();
    let its = set_aside(&store, Some(&doc.id)).unwrap();
    assert!(its.len() <= 1 && its.iter().all(|s| s.doc_id == doc.id));

    // The person keeps a note the gate gave 0.000: no line keeps it, so the gate goes back to
    // learning and sets nothing aside when it next runs.
    let lowest = &acting.state.passages[0];
    assert_eq!(lowest.yes, 0);
    assert!(label_passage(&store, &lowest.item, Label::Kept).unwrap());
    // Until that map, what the last one set aside is still left unread, and the gate says only what
    // the next map does.
    assert!(!set_aside(&store, None).unwrap().is_empty());
    let said = gate_state(&store, "m").unwrap().words_before_a_map();
    assert!(
        said.starts_with("; the next map sets none aside, as it is learning from your decisions"),
        "{said}"
    );
    let learning = gate_chunks(&store, "m", &judge, &|| false).await.unwrap();
    assert!(learning.state.calibration.line.is_err());
    assert!(set_aside(&store, None).unwrap().is_empty());

    // With the line back, and then no gate at all (no System One model), nothing is set aside.
    assert!(label_passage(&store, &lowest.item, Label::SetAside).unwrap());
    gate_chunks(&store, "m", &judge, &|| false).await.unwrap();
    assert!(!set_aside(&store, None).unwrap().is_empty());
    gate_not_run(&store).unwrap();
    assert!(set_aside(&store, None).unwrap().is_empty());
}

/// S127: an answer stands only for the text it was given on. A document read again keeps its
/// passages' numbers; its new text is asked, never set aside or scored on the old text's answer.
#[tokio::test(flavor = "current_thread")]
async fn an_answer_stands_only_for_the_text_it_was_given_on() {
    let (folder, _d, store) = project();
    let low = async |_t: &str| Ok::<_, Entry>(0.1);
    let r = gate_chunks(&store, "m", &low, &|| false).await.unwrap();
    assert_eq!((r.asked, r.total), (3, 3));
    // The document read last holds the highest number, which its new passage takes again.
    let last = store
        .db()
        .rows(
            "SELECT d.path FROM chunk c JOIN document d ON d.id = c.doc_id ORDER BY c.n DESC LIMIT 1",
            &[],
        )
        .unwrap()[0]
        .text(0)
        .unwrap()
        .to_string();
    std::fs::write(
        folder.path().join(&last),
        "Omar Reyes agreed the budget on 3 June.",
    )
    .unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    let under_old_answers = store
        .db()
        .rows(
            "SELECT 1 FROM chunk_gate g JOIN chunk c ON c.n = g.chunk_n",
            &[],
        )
        .unwrap()
        .len();
    assert!(
        under_old_answers >= 1,
        "a passage read again has a number an old answer is kept under"
    );
    let before = gate_state(&store, "m").unwrap();
    assert!(
        before.passages.len() == 2 && before.passages.iter().all(|p| p.path != last),
        "the new passage carries no old answer: {:?}",
        before.passages
    );
    let asked = std::cell::RefCell::new(Vec::new());
    let high = async |t: &str| {
        asked.borrow_mut().push(t.to_string());
        Ok::<_, Entry>(0.9)
    };
    let again = gate_chunks(&store, "m", &high, &|| false).await.unwrap();
    assert_eq!((again.asked, again.already, again.total), (1, 2, 3));
    assert_eq!(*asked.borrow(), ["Omar Reyes agreed the budget on 3 June."]);
    for p in &again.state.passages {
        assert_eq!(p.yes, if p.path == last { 900 } else { 100 });
    }

    // An answer kept before answers named their text is asked again, once.
    store
        .db()
        .exec("UPDATE chunk_gate SET item = NULL", &[])
        .unwrap();
    assert!(gate_state(&store, "m").unwrap().passages.is_empty());
    let once = gate_chunks(&store, "m", &high, &|| false).await.unwrap();
    assert_eq!((once.asked, once.already), (3, 0));
    let never = gate_chunks(&store, "m", &high, &|| false).await.unwrap();
    assert_eq!((never.asked, never.already), (0, 3));
}
