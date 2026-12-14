//! The passage labels over System One's worth answers: the line the person's labels draw, what is
//! listed for review, an answer standing only for its text, a page read from the web never offered,
//! and an older project's set-aside passages cleared (S381).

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

/// Keeps `model`'s answer on every passage of the folders' documents, as the skim does, and says
/// what the labels make of it.
fn answer(store: &ProjectStore, model: &str, yes: impl Fn(&str) -> f64) -> GateState {
    store.migrate(MIGRATIONS).unwrap();
    let rows = store
        .db()
        .rows(
            "SELECT c.id, c.text FROM chunk c JOIN document d ON d.id = c.doc_id
             WHERE d.origin <> ?1 ORDER BY c.n",
            &[Val::from(cc_ingest::FETCHED)],
        )
        .unwrap();
    for r in &rows {
        let text = r.text(1).unwrap();
        keep_worth(
            store,
            r.text(0).unwrap(),
            model,
            yes(text),
            &passage_item(text),
        )
        .unwrap();
    }
    gate_state(store, model).unwrap()
}

#[test]
fn with_no_labels_it_is_learning_and_lists_the_lowest_first() {
    let (_f, _d, store) = project();
    let s = answer(&store, "tev1:4b", |t| {
        if t.starts_with("Contents") { 0.1 } else { 0.9 }
    });
    assert_eq!(s.passages.len(), 3);
    assert!(s.passages.iter().all(|p| p.way == Way::Shadow));
    assert_eq!(s.passages[0].yes, 100, "lowest first");
    assert_eq!(
        s.words(),
        "; it is learning from your decisions: of the passages you labelled, you kept 0 and set aside 0; it draws no line until you have kept 40. A map sets none aside: the reader skims every passage."
    );
}

/// S080: a page read from the web is cited, never extracted, so none of its passages is offered for
/// a label, even where an answer was kept under a passage's number.
#[test]
fn a_page_read_from_the_web_is_not_offered_for_a_label() {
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
    answer(&store, "tev1:4b", |_| 0.9);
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
}

/// Sixty one-passage notes, the answer for note `i` being `i` hundredths.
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

#[test]
fn labels_draw_the_line_and_no_passage_kept_is_below_it() {
    let (_f, _d, store) = notes();
    let r = answer(&store, "pplx-decider-flash:4b", note_yes);
    assert_eq!(r.passages.len(), 60);
    // The person keeps notes 20 to 59 and sets aside notes 0 to 9.
    for p in &r.passages {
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
    // Nothing kept is below the line; below it each passage is listed or the sample.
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
    // What is below the line comes first for review, then the lowest unlabelled.
    let review = s.to_review(50);
    assert_eq!(review.len(), 10, "notes 10 to 19 are unlabelled");
    assert!(review.iter().all(|p| p.label.is_none()));
    let first_kept = review
        .iter()
        .position(|p| p.way != Way::SetAside)
        .unwrap_or(10);
    assert!(review[..first_kept].iter().all(|p| p.way == Way::SetAside));
    // Its words never say a map sets anything aside (S381).
    assert_eq!(
        s.words(),
        format!(
            "; it is calibrated on your decisions: its line is 0.150, 0.050 below the lowest of the 40 passages you kept; it scores a kept one above a set-aside one 100% of the time; 10 of the 10 you set aside are below it. Below its line are 15 passages (25%), {} of them listed first for your review. A map sets none aside: the reader skims every passage.",
            s.set_aside().count()
        )
    );
    // Another model's answers draw their own line from the same labels.
    let other = gate_state(&store, "tev1:4b").unwrap();
    assert!(other.passages.is_empty() && other.calibration.line.is_err());
    assert_eq!(
        gate_models(&store).unwrap(),
        vec![("pplx-decider-flash:4b".to_string(), 60)]
    );
}

#[test]
fn a_label_on_a_passage_kept_lowest_holds_the_line_below_it() {
    let (_f, _d, store) = notes();
    let r = answer(&store, "m", note_yes);
    for p in &r.passages {
        label_passage(&store, &p.item, Label::Kept).unwrap();
    }
    // Every note kept, the lowest given 0.000: no line keeps it, so it goes on learning.
    let s = gate_state(&store, "m").unwrap();
    assert!(s.calibration.line.is_err());
    assert!(s.passages.iter().all(|p| p.way == Way::Shadow));
    assert!(s.words().contains("learning from your decisions"));
}

#[test]
fn a_text_repeated_in_many_chunks_is_one_decision_at_its_lowest_score_kept() {
    // Forty notes, and one footer repeated in five documents, answered 0.10 to 0.50 in turn.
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
    let r = answer(&store, "m", |text| {
        if text.starts_with("Footer") {
            footers.set(footers.get() + 1);
            f64::from(footers.get()) / 10.0
        } else {
            note_yes(text)
        }
    });
    assert_eq!(r.passages.len(), 45);
    // The footer is listed for review once.
    assert_eq!(r.to_review(100).len(), 41);
    let footer = r
        .passages
        .iter()
        .find(|p| p.text.starts_with("Footer"))
        .map(|p| p.item.clone())
        .unwrap();
    // Thirty-five notes kept, and the footer once: thirty-six decisions, not forty, so it is learning.
    assert!(label_passage(&store, &footer, Label::Kept).unwrap());
    for p in &r.passages {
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
    // With every note kept the line is drawn below the footer's lowest score, so no copy is below it.
    for p in &r.passages {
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

/// S127: an answer stands only for the text it was given on. A document read again keeps its
/// passages' numbers; its new text carries no old answer until it is answered itself.
#[test]
fn an_answer_stands_only_for_the_text_it_was_given_on() {
    let (folder, _d, store) = project();
    let r = answer(&store, "m", |_| 0.1);
    assert_eq!(r.passages.len(), 3);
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
    let again = answer(
        &store,
        "m",
        |t| if t.starts_with("Omar") { 0.9 } else { 0.1 },
    );
    for p in &again.passages {
        assert_eq!(p.yes, if p.path == last { 900 } else { 100 });
    }
    // An answer kept before answers named their text stands for none.
    store
        .db()
        .exec("UPDATE chunk_gate SET item = NULL", &[])
        .unwrap();
    assert!(gate_state(&store, "m").unwrap().passages.is_empty());
}

/// S381: what the labelled gate set aside in an older project is cleared, so every passage is read.
#[test]
fn what_the_removed_gate_set_aside_is_cleared() {
    let (_f, _d, store) = project();
    store.migrate(MIGRATIONS).unwrap();
    store
        .db()
        .exec(
            "INSERT INTO gate_set_aside (chunk_id, item, model, yes, line)
             SELECT id, 'x', 'm', 10, 150 FROM chunk",
            &[],
        )
        .unwrap();
    let count = || {
        store
            .db()
            .rows("SELECT 1 FROM gate_set_aside", &[])
            .unwrap()
            .len()
    };
    assert_eq!(count(), 3);
    gate_not_run(&store).unwrap();
    assert_eq!(count(), 0);
}
