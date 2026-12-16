//! What a question starts from (S431, ADR 0141): what fits it, within one reading, however many
//! documents the folder holds. The folder is made up, the models are stubs, and nothing here leaves
//! this computer.

use super::*;
use cc_core::{HandleKind, Material, Outcome};
use cc_models::paths;

/// How many documents the made-up folder holds beside the two about the lantern parade.
const OTHERS: usize = 60;

/// What the two documents about the parade say, and the question they answer.
const PARADE: &str = "The lantern parade needs three hundred paper lanterns.";
const ASKED: &str = "How many paper lanterns does the lantern parade need?";

/// A folder whose documents' summaries alone are far more than one reading, two of its documents
/// about the parade, in a folder of their own.
fn many_documents(t: &TempDir) -> std::path::PathBuf {
    let folder = t.path().join("many");
    std::fs::create_dir_all(folder.join("parade")).expect("folder");
    for (name, rest) in [
        ("plan", "Ann Lee orders them."),
        ("budget", "They cost little."),
    ] {
        std::fs::write(
            folder.join(format!("parade/{name}.txt")),
            format!("{PARADE} {rest}"),
        )
        .expect("written");
    }
    for i in 0..OTHERS {
        let line = format!("The shed number {i} was painted green and its roof was mended. ");
        std::fs::write(folder.join(format!("shed-{i:02}.txt")), line.repeat(12)).expect("written");
    }
    folder
}

/// Every document of the project summarised, then its folders, each summary quoting the document's
/// first words.
async fn summarised(store: &cc_store::ProjectStore) {
    let one = async |_s: &str, user: &str, _x: &serde_json::Value| {
        let sentences = match user.contains("lantern") {
            true => serde_json::json!([
                {"text": "It is about the parade.", "quote": "lantern parade"},
                {"text": "It needs lanterns.", "quote": "three hundred paper lanterns"},
            ]),
            false => serde_json::json!([
                {"text": "It is about a shed.", "quote": "painted green"},
            ]),
        };
        Ok::<_, cc_catalogue::Entry>(serde_json::json!({ "sentences": sentences }).to_string())
    };
    for d in cc_ingest::documents(store).expect("documents") {
        cc_extract::summarise_document(store, &d.id, &one)
            .await
            .expect("summarised");
    }
    let folders = async |_s: &str, _u: &str, _x: &serde_json::Value| {
        Ok::<_, cc_catalogue::Entry>(
            r#"{"sentences":[{"text":"The sheds and the parade.","rests_on":["S1"]}]}"#.to_string(),
        )
    };
    cc_extract::summarise_folders(store, &folders)
        .await
        .expect("folders");
}

async fn project_of_many(t: &TempDir) -> (App, ProjectEntry, StubServer, StubServer) {
    let (app, _, stub, s1) = super::pick::project(t, "write").await;
    let made = app
        .new_project("Many", &many_documents(t))
        .expect("a second project");
    let entry = app
        .projects()
        .expect("list")
        .into_iter()
        .find(|p| p.id == made.id)
        .expect("listed");
    app.map(&entry, |_| {}).expect("mapped");
    summarised(&app.open_project(&entry.id).expect("store")).await;
    (app, entry, stub, s1)
}

fn chars(material: &[Material]) -> usize {
    material.iter().map(cc_core::material_chars).sum()
}

/// S431: only the summaries of the documents search finds for the question are given, with the whole
/// project's and their folder's, each sentence under its passage's key; and all of it fits the room,
/// however little that is.
#[tokio::test(flavor = "current_thread")]
async fn a_question_starts_from_what_fits_it_within_one_reading() {
    let t = TempDir::new("app-s431-fits").expect("temp");
    let (app, entry, _stub, _s1) = project_of_many(&t).await;
    let store = app.open_project(&entry.id).expect("store");
    let levers = crate::Levers::default();
    let passages = app
        .fused_passages(&levers, &store, &[], ASKED, 2)
        .expect("search");
    let start = |room: usize| {
        crate::starting::material(&levers, &store, &[], ASKED, &passages, room).expect("material")
    };
    let (material, started) = start(40_000);
    assert!(chars(&material) <= 40_000);
    assert!(
        material
            .iter()
            .all(|m| m.kind == HandleKind::Evidence && m.key.starts_with("span:")),
        "each is kept under a passage of a document: {material:?}"
    );
    assert!(
        material
            .iter()
            .any(|m| m.text.contains("(summary of the whole project)"))
    );
    assert!(
        material
            .iter()
            .any(|m| m.text.contains("(summary of the folder parade)")),
        "the folder the fitting documents are in: {material:?}"
    );
    assert!(
        !material.iter().any(|m| m.text.contains("about a shed")),
        "no document that does not fit: {material:?}"
    );
    assert_eq!((started.summaries, started.summarised), (2, OTHERS + 2));
    let words = started.words().expect("said");
    assert!(
        words.contains(&format!("2 of the {} documents summarised", OTHERS + 2)),
        "{words}"
    );
    // Little room: less is given, the project's first, and never more than the room.
    for room in [0, 200, 700, 1_500] {
        let (less, _) = start(room);
        assert!(chars(&less) <= room, "{room}: {}", chars(&less));
        assert!(less.len() <= material.len());
    }
    // With the summaries switched off there is none, and the passages start the question.
    let off = crate::Levers {
        summaries: false,
        ..levers
    };
    let (material, started) =
        crate::starting::material(&off, &store, &[], ASKED, &passages, 40_000).expect("material");
    assert!(material.iter().all(|m| !m.text.contains("(summary of ")));
    assert_eq!((started.project, started.summaries), (false, 0));
    assert!(started.passages > 0);
}

/// S431 through the app's own ask: over a folder whose summaries are many readings, System One is not
/// asked about each document and nothing is read in parts. The same question with the old start
/// switched back on does both.
#[tokio::test(flavor = "current_thread")]
async fn a_question_on_a_large_folder_is_read_in_no_parts_and_asks_of_no_document_by_itself() {
    let t = TempDir::new("app-s431-path").expect("temp");
    let (app, entry, stub, _s1) = project_of_many(&t).await;
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let ask = async |written: &str| {
        stub.script_chat(ChatScript::answer(written));
        let from = app.cache().trace().len();
        let asked = app
            .ask(&entry, ASKED, &routes, |_| {}, &cc_host::Cancel::new())
            .await
            .expect("asked");
        assert!(
            matches!(asked.outcome, Outcome::Delivered { .. }),
            "{:?}",
            asked.outcome
        );
        app.cache().trace().split_off(from)
    };
    let trace =
        ask(r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#).await;
    assert_eq!(paths::asked_for(&trace, "read-whole").0, 0, "{trace:?}");
    assert_eq!(paths::asked_for(&trace, "read-part").0, 0, "{trace:?}");
    assert_eq!(paths::asked_for(&trace, "plan").0, 0, "{trace:?}");
    assert_eq!(paths::asked_for(&trace, "write").0, 1, "{trace:?}");
}
