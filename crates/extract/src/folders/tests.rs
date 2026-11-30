//! Folder summaries with a scripted model: written bottom up, each sentence carrying the passages of
//! the summary sentences it names; unchanged input asks nothing again.

use super::*;
use crate::{Summarised, summarise_document};
use cc_ingest::map_folder;
use cc_store::testing::{TempDir, temp_project};
use std::cell::RefCell;

#[tokio::test(flavor = "current_thread")]
async fn folders_are_summarised_bottom_up_on_their_documents_passages() {
    let folder = TempDir::new("folders").unwrap();
    std::fs::create_dir_all(folder.path().join("plans")).unwrap();
    std::fs::write(
        folder.path().join("plans/strategy.md"),
        "We grow existing accounts first.",
    )
    .unwrap();
    std::fs::write(
        folder.path().join("overview.md"),
        "This wiki holds the sales material.",
    )
    .unwrap();
    let (_d, store) = temp_project("folders").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    for doc in cc_ingest::documents(&store).unwrap() {
        let quote = if doc.path.ends_with("strategy.md") {
            "grow existing accounts first"
        } else {
            "holds the sales material"
        };
        let answer =
            format!(r#"{{"sentences":[{{"text":"It says what it says.","quote":"{quote}"}}]}}"#);
        let call = async |_s: &str, _u: &str, _x: &Value| Ok::<_, Entry>(answer.clone());
        assert!(matches!(
            summarise_document(&store, &doc.id, &call).await.unwrap(),
            Summarised::Written(_)
        ));
    }
    let asked = RefCell::new(Vec::new());
    let call = async |_s: &str, user: &str, _x: &Value| {
        asked.borrow_mut().push(user.to_string());
        Ok::<_, Entry>(r#"{"sentences":[{"text":"Accounts come first.","rests_on":["S1"]},{"text":"Made up.","rests_on":["S9"]}]}"#.to_string())
    };
    let r = summarise_folders(&store, &call).await.unwrap();
    assert_eq!((r.written, r.unchanged, r.failed.len()), (2, 0, 0));
    let asked = asked.into_inner();
    assert!(
        asked[0].starts_with("What the folder plans holds"),
        "deepest first: {}",
        asked[0]
    );
    assert!(asked[1].starts_with("What the whole project holds"));
    assert!(
        asked[1].contains("(folder plans): Accounts come first."),
        "the root reads its subfolder's summary"
    );
    let all = folder_summaries(&store).unwrap();
    let root = all.iter().find(|f| f.folder.is_empty()).unwrap();
    assert_eq!(
        root.dropped, 1,
        "a sentence naming nothing it was shown is left out"
    );
    assert_eq!(root.sentences[0].spans.len(), 1);

    let again =
        async |_s: &str, _u: &str, _x: &Value| -> Result<String, Entry> { panic!("asked again") };
    let r = summarise_folders(&store, &again).await.unwrap();
    assert_eq!((r.written, r.unchanged), (0, 2));
}

/// Maps `folder`, summarises each document on a sentence quoting its own text, then summarises the
/// folders on a model that rests one sentence on the first two sentences it is shown, returning what
/// it was asked.
async fn map_and_summarise(folder: &TempDir, store: &ProjectStore) -> Vec<String> {
    map_folder(folder.path(), store, |_| {}).unwrap();
    summarise_documents(folder, store, |_| true).await;
    summarise_folders_on_the_first_two(store).await
}

/// Summarises each document whose path `only` takes on a sentence quoting the whole of its text.
async fn summarise_documents(folder: &TempDir, store: &ProjectStore, only: impl Fn(&str) -> bool) {
    for doc in cc_ingest::documents(store).unwrap() {
        // A document whose file is gone keeps the summary it had.
        let Ok(quote) = std::fs::read_to_string(folder.path().join(&doc.path)) else {
            continue;
        };
        if !only(&doc.path) {
            continue;
        }
        let answer = format!(r#"{{"sentences":[{{"text":"{quote}","quote":"{quote}"}}]}}"#);
        let call = async |_s: &str, _u: &str, _x: &Value| Ok::<_, Entry>(answer.clone());
        summarise_document(store, &doc.id, &call).await.unwrap();
    }
}

/// Summarises the folders on a model that rests one sentence on the first two sentences it is shown,
/// returning what it was asked.
async fn summarise_folders_on_the_first_two(store: &ProjectStore) -> Vec<String> {
    let asked = RefCell::new(Vec::new());
    let call = async |_s: &str, user: &str, _x: &Value| {
        asked.borrow_mut().push(user.to_string());
        // Its sentence says how much it was shown, as a model's would change with what it reads.
        let shown = user.lines().filter(|l| l.starts_with('S')).count();
        Ok::<_, Entry>(format!(
            r#"{{"sentences":[{{"text":"{shown} shown.","rests_on":["S1","S2"]}}]}}"#
        ))
    };
    summarise_folders(store, &call).await.unwrap();
    asked.into_inner()
}

/// The ids of the documents the kept summary of `folder` rests on.
fn resting_on(store: &ProjectStore, folder: &str) -> Option<Vec<String>> {
    folder_summaries(store)
        .unwrap()
        .into_iter()
        .find(|f| f.folder == folder)
        .map(|f| {
            let mut ids: Vec<String> = f
                .sentences
                .iter()
                .flat_map(|x| x.spans.iter().map(|(d, _, _)| d.clone()))
                .collect();
            ids.sort();
            ids.dedup();
            ids
        })
}

fn three_documents() -> TempDir {
    let folder = TempDir::new("folders").unwrap();
    std::fs::create_dir_all(folder.path().join("plans")).unwrap();
    std::fs::create_dir_all(folder.path().join("old")).unwrap();
    std::fs::write(folder.path().join("plans/a.md"), "Accounts come first.").unwrap();
    std::fs::write(folder.path().join("plans/b.md"), "Prices rise in May.").unwrap();
    std::fs::write(folder.path().join("old/c.md"), "The old plan.").unwrap();
    folder
}

fn id_of(store: &ProjectStore, path: &str) -> String {
    cc_ingest::documents(store)
        .unwrap()
        .into_iter()
        .find(|d| d.path == path)
        .unwrap()
        .id
}

/// S316: a folder is summarised from every document in it while each is there.
#[tokio::test(flavor = "current_thread")]
async fn a_folder_is_summarised_from_each_document_in_it() {
    let folder = three_documents();
    let (_d, store) = temp_project("folders").unwrap();
    let asked = map_and_summarise(&folder, &store).await;
    let plans = asked
        .iter()
        .find(|u| u.contains("the folder plans"))
        .unwrap();
    assert!(plans.contains("Accounts come first.") && plans.contains("Prices rise in May."));
    let (a, b) = (id_of(&store, "plans/a.md"), id_of(&store, "plans/b.md"));
    let mut both = vec![a, b];
    both.sort();
    assert_eq!(resting_on(&store, "plans"), Some(both));
    assert!(resting_on(&store, "old").is_some());
}

/// S316: once a document's file is gone, its folder is summarised again from what remains, and a
/// folder left with nothing that answers keeps no summary (ADR 0073).
#[tokio::test(flavor = "current_thread")]
async fn a_folder_is_summarised_again_without_a_document_whose_file_is_gone() {
    let folder = three_documents();
    let (_d, store) = temp_project("folders").unwrap();
    map_and_summarise(&folder, &store).await;
    let (a, b) = (id_of(&store, "plans/a.md"), id_of(&store, "plans/b.md"));
    std::fs::remove_file(folder.path().join("plans/b.md")).unwrap();
    std::fs::remove_file(folder.path().join("old/c.md")).unwrap();
    let asked = map_and_summarise(&folder, &store).await;
    let plans = asked
        .iter()
        .find(|u| u.contains("the folder plans"))
        .expect("the folder plans is summarised again");
    assert!(!plans.contains("Prices rise in May."), "{plans}");
    assert_eq!(resting_on(&store, "plans"), Some(vec![a]));
    assert!(!resting_on(&store, "").unwrap().contains(&b));
    assert_eq!(resting_on(&store, "old"), None, "nothing in it answers");
}

/// S316: a folder whose subfolder's summary keeps the same words but rests on other documents is
/// summarised again, so no folder's summary rests on a document whose file is gone, whether or not
/// another took its place.
#[tokio::test(flavor = "current_thread")]
async fn a_folder_is_summarised_again_when_what_it_rests_on_changes_though_its_words_do_not() {
    for replaced in [false, true] {
        let folder = TempDir::new("folders").unwrap();
        std::fs::create_dir_all(folder.path().join("top/sub")).unwrap();
        std::fs::write(folder.path().join("top/sub/b.md"), "Bees come first.").unwrap();
        std::fs::write(folder.path().join("top/sub/c.md"), "Cats rise in May.").unwrap();
        let (_d, store) = temp_project("folders").unwrap();
        map_and_summarise(&folder, &store).await;
        let b = id_of(&store, "top/sub/b.md");
        assert!(resting_on(&store, "").unwrap().contains(&b));
        std::fs::remove_file(folder.path().join("top/sub/b.md")).unwrap();
        if replaced {
            std::fs::write(folder.path().join("top/sub/d.md"), "Dogs sleep late.").unwrap();
        }
        map_and_summarise(&folder, &store).await;
        for f in ["top/sub", "top", ""] {
            let on = resting_on(&store, f).unwrap();
            assert!(!on.contains(&b), "{f:?} replaced={replaced}: {on:?}");
        }
    }
}

/// S316: a document left out of the evidence feeds no folder's summary, though its summary is kept.
#[tokio::test(flavor = "current_thread")]
async fn a_document_left_out_feeds_no_folder_summary() {
    let folder = three_documents();
    let (_d, store) = temp_project("folders").unwrap();
    map_and_summarise(&folder, &store).await;
    let b = id_of(&store, "plans/b.md");
    cc_ingest::leave_out(&store, "plans/b.md").unwrap();
    let asked = map_and_summarise(&folder, &store).await;
    assert!(
        asked.iter().all(|u| !u.contains("Prices rise in May.")),
        "{asked:?}"
    );
    for f in folder_summaries(&store).unwrap() {
        assert!(
            f.sentences
                .iter()
                .all(|x| x.spans.iter().all(|(d, _, _)| *d != b)),
            "{f:?}"
        );
    }
}

/// Summarises the documents at `paths` again on a model that does not answer, after a change of prompt,
/// so one whose text is as it was is asked again as well.
async fn fail_to_summarise(store: &ProjectStore, paths: &[&str]) {
    let failing = async |_s: &str, _u: &str, _x: &Value| {
        Err::<String, _>(Entry::new("models/x", "No answer.", "Try again."))
    };
    for path in paths {
        let id = id_of(store, path);
        store
            .db()
            .exec(
                "UPDATE doc_summary SET version = 'an older prompt' WHERE doc_id = ?",
                &[Val::from(&id)],
            )
            .unwrap();
        let r = summarise_document(store, &id, &failing).await.unwrap();
        assert!(matches!(r, Summarised::Failed(_)), "{path}");
    }
}

/// S316: a folder keeps its summary when summarising its documents again fails this pass on the text
/// its summary was written from, though it is not written again from them, and the folders above it
/// keep theirs as well; once one of those documents' text has changed, none of them is kept, since its
/// passages count characters in text the document no longer has.
#[tokio::test(flavor = "current_thread")]
async fn a_folder_keeps_its_summary_when_its_documents_summaries_fail_this_pass() {
    for changed in [false, true] {
        let folder = TempDir::new("folders").unwrap();
        std::fs::create_dir_all(folder.path().join("top/plans")).unwrap();
        std::fs::write(folder.path().join("top/plans/a.md"), "Accounts come first.").unwrap();
        std::fs::write(folder.path().join("top/plans/b.md"), "Prices rise in May.").unwrap();
        let (_d, store) = temp_project("folders").unwrap();
        map_and_summarise(&folder, &store).await;
        let kept = resting_on(&store, "top/plans").expect("summarised");
        if changed {
            std::fs::write(folder.path().join("top/plans/a.md"), "Accounts come last.").unwrap();
            map_folder(folder.path(), &store, |_| {}).unwrap();
        }
        fail_to_summarise(&store, &["top/plans/a.md", "top/plans/b.md"]).await;
        let asked = async |_s: &str, _u: &str, _x: &Value| -> Result<String, Entry> {
            panic!("no folder has a summarised document to be written again from")
        };
        summarise_folders(&store, &asked).await.unwrap();
        for f in ["top/plans", "top", ""] {
            assert_eq!(
                resting_on(&store, f).is_some(),
                !changed,
                "{f:?} changed={changed}"
            );
        }
        if !changed {
            assert_eq!(resting_on(&store, "top/plans"), Some(kept));
        }
    }
}

/// S316: however a folder's documents fare this pass (summarising them again fails on the text they
/// had, or on text that changed, or a file is gone, or a sibling folder is written again beside it),
/// every passage a kept folder summary cites is cut from the text its summary was written from, and a
/// folder written again beside a kept subfolder is written from it as well.
#[tokio::test(flavor = "current_thread")]
async fn every_passage_a_kept_folder_summary_cites_is_cut_from_the_text_it_was_written_from() {
    for case in [
        "failed",
        "changed then failed",
        "gone",
        "sibling written again",
    ] {
        let folder = TempDir::new("folders").unwrap();
        for (path, text) in [
            ("top/plans/a.md", "Accounts come first."),
            ("top/plans/b.md", "Prices rise in May."),
            ("top/other/o.md", "Offices open at nine."),
        ] {
            let at = folder.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        let (_d, store) = temp_project("folders").unwrap();
        map_and_summarise(&folder, &store).await;
        let a = folder.path().join("top/plans/a.md");
        match case {
            "changed then failed" => std::fs::write(&a, "Accounts come last of all.").unwrap(),
            "gone" => std::fs::remove_file(&a).unwrap(),
            "sibling written again" => std::fs::write(
                folder.path().join("top/other/o.md"),
                "Offices open at ten on weekdays.",
            )
            .unwrap(),
            _ => {}
        }
        map_folder(folder.path(), &store, |_| {}).unwrap();
        let plans: Vec<&str> = ["top/plans/a.md", "top/plans/b.md"]
            .into_iter()
            .filter(|p| folder.path().join(p).exists())
            .collect();
        fail_to_summarise(&store, &plans).await;
        summarise_documents(&folder, &store, |p| p == "top/other/o.md").await;
        summarise_folders_on_the_first_two(&store).await;

        // Each document's summary here quotes the whole of its text, so a passage cut from the text
        // its summary was written from is the whole of the document's text as it is now.
        let answering = cc_ingest::answering(&store).unwrap();
        for f in folder_summaries(&store).unwrap() {
            for (d, start, end) in f.sentences.iter().flat_map(|x| &x.spans) {
                let path = cc_ingest::documents(&store)
                    .unwrap()
                    .into_iter()
                    .find(|x| x.id == *d)
                    .unwrap()
                    .path;
                assert!(answering.contains(d), "{case}: {:?} cites {path}", f.folder);
                let text = cc_ingest::parsed(&store, d).unwrap().unwrap().text;
                let cut: String = text.chars().skip(*start).take(end - start).collect();
                let now = std::fs::read_to_string(folder.path().join(&path)).unwrap();
                assert_eq!(cut, now, "{case}: {:?} cites {path}", f.folder);
            }
        }
        let kept = resting_on(&store, "top/plans");
        assert_eq!(
            kept.is_some(),
            matches!(case, "failed" | "sibling written again"),
            "{case}: {kept:?}"
        );
        if let Some(plans) = kept {
            let top = resting_on(&store, "top").unwrap_or_default();
            assert!(
                plans.iter().all(|d| top.contains(d)),
                "{case}: top is written beside the kept top/plans, so from it: {top:?}"
            );
        }
    }
}

/// Every stored folder summary without a problem whose sentences rest on a document that may not
/// answer, by folder.
fn resting_on_one_that_may_not_answer(store: &ProjectStore) -> Vec<String> {
    let answering = cc_ingest::answering(store).unwrap();
    folder_summaries(store)
        .unwrap()
        .into_iter()
        .filter(|f| f.problem.is_none())
        .filter(|f| {
            f.sentences
                .iter()
                .any(|x| x.spans.iter().any(|(d, _, _)| !answering.contains(d)))
        })
        .map(|f| f.folder)
        .collect()
}

/// S316: whatever summarising the folders does with each folder (keeps it, writes it again, fails on
/// it, finds nothing left in it, or is stopped part way), no folder summary kept without a problem
/// rests on a document that may not answer, and a folder with nothing left that answers keeps none.
#[tokio::test(flavor = "current_thread")]
async fn no_folder_summary_kept_rests_on_a_document_that_may_not_answer() {
    for stopped in [false, true] {
        let folder = TempDir::new("folders").unwrap();
        for (path, text) in [
            ("e.md", "Everyone meets on Monday."),
            ("keep/k.md", "Keys stay at the desk."),
            ("plans/a.md", "Accounts come first."),
            ("plans/p.md", "Prices rise in May."),
            ("top/sub/b.md", "Bees come first."),
            ("top/sub/c.md", "Cats rise in May."),
            ("old/o.md", "The old plan."),
        ] {
            let at = folder.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        let (_d, store) = temp_project("folders").unwrap();
        map_and_summarise(&folder, &store).await;
        assert!(resting_on_one_that_may_not_answer(&store).is_empty());
        for gone in ["plans/p.md", "top/sub/b.md", "old/o.md"] {
            std::fs::remove_file(folder.path().join(gone)).unwrap();
        }
        map_folder(folder.path(), &store, |_| {}).unwrap();
        let script = async |_s: &str, user: &str, _x: &Value| {
            if stopped {
                std::future::pending::<()>().await;
            }
            match user.contains("the folder top/sub") {
                true => Err(Entry::new("models/x", "No answer.", "Try again.")),
                false => Ok(r#"{"sentences":[{"text":"A point.","rests_on":["S1","S2"]}]}"#.into()),
            }
        };
        match stopped {
            // Stopped at the first folder it asks about, as a cancelled extraction drops it.
            true => {
                let mut pass = std::pin::pin!(summarise_folders(&store, &script));
                let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
                assert!(pass.as_mut().poll(&mut cx).is_pending());
            }
            false => {
                let r = summarise_folders(&store, &script).await.unwrap();
                assert_eq!(r.unchanged, 1, "keep is kept: {r:?}");
                assert_eq!(r.failed.len(), 1, "top/sub fails: {r:?}");
                assert_eq!(resting_on(&store, "top"), None, "top is left with nothing");
                assert_eq!(
                    resting_on(&store, "plans"),
                    Some(vec![id_of(&store, "plans/a.md")]),
                    "plans is written again"
                );
            }
        }
        assert_eq!(
            resting_on_one_that_may_not_answer(&store),
            Vec::<String>::new(),
            "stopped={stopped}"
        );
        assert_eq!(resting_on(&store, "old"), None, "nothing in it answers");
    }
}

/// S128: a folder that could not be summarised is named on the map with why, and tried again next time.
#[test]
fn a_folder_not_summarised_is_named_with_why() {
    let r = crate::FolderReport {
        written: 3,
        unchanged: 1,
        failed: vec![
            (
                "board".into(),
                "the model's answer did not fit its form.".into(),
            ),
            (String::new(), "the host stopped answering".into()),
        ],
    };
    assert_eq!(
        r.words(),
        "Folder summaries: 3 written, 1 unchanged, 2 not summarised. Not summarised, and tried again next time: \
         board (the model's answer did not fit its form); the whole project (the host stopped answering)."
    );
}

/// S331: the folders of one depth are asked for together, and the folder above them afterwards, from
/// their summaries.
#[tokio::test(flavor = "current_thread")]
async fn the_folders_of_one_depth_are_asked_for_together_and_the_folder_above_them_after() {
    use std::cell::Cell;
    let folder = TempDir::new("folders-at-once").unwrap();
    for (dir, text) in [
        ("plans", "We grow existing accounts first."),
        ("minutes", "The board met in March."),
        ("letters", "The harbour master wrote back."),
    ] {
        std::fs::create_dir_all(folder.path().join(dir)).unwrap();
        std::fs::write(folder.path().join(dir).join("note.md"), text).unwrap();
    }
    let (_d, store) = temp_project("folders-at-once").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    for doc in cc_ingest::documents(&store).unwrap() {
        let quote = cc_ingest::parsed(&store, &doc.id).unwrap().unwrap().text;
        let quote = quote.trim().trim_end_matches('.');
        let answer =
            format!(r#"{{"sentences":[{{"text":"It says what it says.","quote":"{quote}"}}]}}"#);
        let call = async |_s: &str, _u: &str, _x: &Value| Ok::<_, Entry>(answer.clone());
        assert!(matches!(
            summarise_document(&store, &doc.id, &call).await.unwrap(),
            Summarised::Written(_)
        ));
    }
    let asked = RefCell::new(Vec::new());
    let (in_flight, most) = (Cell::new(0), Cell::new(0));
    let call = async |_s: &str, user: &str, _x: &Value| {
        asked.borrow_mut().push((
            user.lines().next().unwrap_or_default().to_string(),
            in_flight.get(),
        ));
        in_flight.set(in_flight.get() + 1);
        most.set(most.get().max(in_flight.get()));
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        in_flight.set(in_flight.get() - 1);
        Ok::<_, Entry>(
            r#"{"sentences":[{"text":"It holds one note.","rests_on":["S1"]}]}"#.to_string(),
        )
    };
    let r = summarise_folders(&store, &call).await.unwrap();
    assert_eq!((r.written, r.unchanged, r.failed.len()), (4, 0, 0));
    assert_eq!(most.get(), 3, "the three folders of one depth at once");
    let asked = asked.into_inner();
    assert_eq!(asked.len(), 4);
    assert!(
        asked[..3]
            .iter()
            .all(|(what, _)| what.starts_with("What the folder "))
    );
    // The whole project is asked for once its three folders are kept, with no call beside it.
    assert_eq!(
        asked[3],
        (
            "What the whole project holds, as numbered summary sentences:".to_string(),
            0
        )
    );
}
