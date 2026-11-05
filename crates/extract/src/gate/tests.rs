//! The gate with a scripted judge: answers kept and never asked again, the share it would skip, a
//! failed answer counted as yes, and a stop.

use super::*;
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
    assert_eq!(
        (r.asked, r.already, r.would_skip, r.failed, r.total),
        (3, 0, 1, 0, 3)
    );
    assert_eq!(
        r.words(),
        "The System One gate, in shadow, read 3 passages: it would skip 1 (33%), but skips none until it is calibrated."
    );
    let again = gate_chunks(&store, "tev1:4b", &judge, &|| false)
        .await
        .unwrap();
    assert_eq!((again.asked, again.already, again.would_skip), (0, 3, 1));
    assert_eq!(asked.get(), 3, "never asked again");
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_answer_counts_as_yes_and_is_asked_again() {
    let (_f, _d, store) = project();
    let fail = async |_t: &str| Err::<f64, _>(Entry::new("models/x", "No answer.", "Try again."));
    let r = gate_chunks(&store, "tev1:4b", &fail, &|| false)
        .await
        .unwrap();
    assert_eq!((r.asked, r.failed, r.would_skip, r.total), (0, 3, 0, 3));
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
