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
