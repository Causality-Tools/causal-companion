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
    for doc in cc_ingest::documents(store).unwrap() {
        // A document whose file is gone keeps the summary it had.
        let Ok(quote) = std::fs::read_to_string(folder.path().join(&doc.path)) else {
            continue;
        };
        let answer = format!(r#"{{"sentences":[{{"text":"{quote}","quote":"{quote}"}}]}}"#);
        let call = async |_s: &str, _u: &str, _x: &Value| Ok::<_, Entry>(answer.clone());
        summarise_document(store, &doc.id, &call).await.unwrap();
    }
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
