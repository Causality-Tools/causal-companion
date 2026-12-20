//! Story S058 (the Backlog's E09): the workspace folder. Nothing makes it without the person's yes; a probe
//! proves a chosen folder writable and a read-only one is refused; a map mirrors its pages there after
//! it ends, and a mirror that fails never fails the map, said once, naming the folder; a hand edit is
//! named and never read back. The chat model is a stub on this machine.

use super::*;
use crate::{FolderChoice, codex_folder::PROBE};

const MEMO: &str = r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"},{"type":"EVENT","name":"the delay","quote":"decided to delay the launch"}],"relations":[{"from":"Ada Byron","type":"DECIDED","to":"the delay","reason":"she made the call","quote":"Ada Byron decided to delay"}]}"#;
const SUMMARY: &str = r#"{"sentences":[{"text":"It is about the delay.","quote":"the"}]}"#;
const WHOLE: &str = r#"{"sentences":[{"text":"The folder tells of a delay.","rests_on":["S1"]}]}"#;
const DIGEST: &str = r#"{"summary":"Ada Byron decided the delay [c1.2]."}"#;
const OVERVIEW: &str = r#"{"overview":"Ada Byron decided to delay the launch [e1]."}"#;

async fn memo_project(t: &TempDir, stub: &StubServer) -> (App, ProjectEntry) {
    script_probe(stub);
    let folder = t.path().join("memo");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("memo.md"),
        "# Memo\n\nAda Byron decided to delay the launch.",
    )
    .expect("memo");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Memo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    (app, entry)
}

/// Extracts the memo once, the chat model answering each call it makes.
async fn extract_memo(app: &App, entry: &ProjectEntry, stub: &StubServer) {
    for answer in [MEMO, SUMMARY, WHOLE, DIGEST, OVERVIEW] {
        stub.script_chat(ChatScript::answer(answer));
    }
    let routes = app.routes(app.level(entry)).await.expect("routes");
    match app
        .extract(entry, &routes, |_| {})
        .await
        .expect("the map ran")
    {
        Extraction::Ran(_) => {}
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    }
}

/// The names in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .expect("dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

#[tokio::test(flavor = "current_thread")]
async fn nothing_makes_the_folder_without_a_yes_and_a_chosen_one_is_proven_and_mirrored() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-codex-folder").expect("temp");
    let (app, entry) = memo_project(&t, &stub).await;

    // Not asked yet: the first launch's question is due, and a map mirrors nowhere.
    let first = app.codex_folder().expect("folder");
    assert_eq!(first.choice, FolderChoice::NotAsked);
    assert_eq!(first.notice, None);
    extract_memo(&app, &entry, &stub).await;
    assert_eq!(names(t.path()), ["data", "memo"]);

    // "Not now" is kept, and still nothing is made.
    let declined = app.set_codex_folder(None).expect("not now");
    assert_eq!(declined.choice, FolderChoice::Declined);
    assert_eq!(
        app.codex_folder().expect("kept").choice,
        FolderChoice::Declined
    );
    let store = app.open_project(&entry.id).expect("open");
    app.mirror_after(&entry, &store);
    drop(store);
    assert_eq!(names(t.path()), ["data", "memo"]);

    // A folder chosen is made on that yes, proven by a probe taken out again, and holds the pages at
    // once, each project in a folder of its own named for it.
    let chosen = t.path().join("Codex");
    let kept = app.set_codex_folder(Some(&chosen)).expect("chosen");
    assert_eq!(kept.choice, FolderChoice::At(chosen.clone()));
    assert!(kept.words.contains(&chosen.display().to_string()));
    assert_eq!(kept.notice, None);
    assert!(!chosen.join(PROBE).exists());
    let dir = chosen.join(format!("Memo ({})", entry.id));
    assert_eq!(names(&chosen), [format!("Memo ({})", entry.id)]);
    let index = std::fs::read_to_string(dir.join("index.md")).expect("index");
    assert!(index.starts_with("---\ntitle: "), "{index}");
    assert!(dir.join("overview.md").exists());
    // A twin shares the choice and what the mirrors said.
    assert_eq!(
        app.twin().expect("twin").codex_folder().expect("twin's"),
        kept
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_folder_that_cannot_be_written_is_refused_and_the_choice_is_left_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let t = TempDir::new("app-codex-readonly").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let shut = t.path().join("shut");
    std::fs::create_dir(&shut).expect("dir");
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).expect("read-only");
    let refused = app.set_codex_folder(Some(&shut));
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).expect("writable");
    let entry = cc_catalogue::Catalogued::entry(&refused.expect_err("refused"));
    assert_eq!(entry.problem, "app/codex-folder-unwritable");
    assert!(entry.message.contains(&shut.display().to_string()));
    assert_eq!(
        app.codex_folder().expect("folder").choice,
        FolderChoice::NotAsked
    );
    assert!(names(&shut).is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn a_mirror_that_fails_never_fails_the_map_and_is_said_once_naming_the_folder() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-codex-gone").expect("temp");
    let (app, entry) = memo_project(&t, &stub).await;
    let chosen = t.path().join("Codex");
    app.set_codex_folder(Some(&chosen)).expect("chosen");
    // The mirror after work is parked (ADR 0121): switched on here by its setting.
    app.person()
        .set_setting(crate::codex_folder::MIRRORS, "on")
        .expect("on");
    std::fs::remove_dir_all(&chosen).expect("gone");

    // The map succeeds, its pages kept in the Wiki, and the folder is not made again.
    extract_memo(&app, &entry, &stub).await;
    assert!(!chosen.exists());
    let store = app.open_project(&entry.id).expect("open");
    assert!(
        cc_codex::Codex::new(&store)
            .expect("codex")
            .page("index.md")
            .expect("read")
            .is_some()
    );
    let said = app.codex_folder().expect("folder");
    let notice = said.notice.expect("said");
    assert!(notice.contains(&chosen.display().to_string()), "{notice}");

    // Dismissed, it is not said again this session, however often the mirror fails.
    assert_eq!(
        app.dismiss_codex_folder_notice().expect("dismissed").notice,
        None
    );
    app.mirror_after(&entry, &store);
    assert_eq!(app.codex_folder().expect("folder").notice, None);

    // Once the folder is back, the next mirror writes the pages.
    std::fs::create_dir(&chosen).expect("back");
    app.mirror_after(&entry, &store);
    assert!(
        chosen
            .join(format!("Memo ({})", entry.id))
            .join("index.md")
            .exists()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_hand_edit_in_the_folder_is_named_and_the_codex_keeps_its_own_page() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-codex-edit").expect("temp");
    let (app, entry) = memo_project(&t, &stub).await;
    extract_memo(&app, &entry, &stub).await;
    let chosen = t.path().join("Codex");
    app.set_codex_folder(Some(&chosen)).expect("chosen");
    // The mirror after work is parked (ADR 0121): switched on here by its setting.
    app.person()
        .set_setting(crate::codex_folder::MIRRORS, "on")
        .expect("on");
    let dir = format!("Memo ({})", entry.id);
    let file = chosen.join(&dir).join("overview.md");
    std::fs::write(&file, "Someone else decided.").expect("hand edit");

    let store = app.open_project(&entry.id).expect("open");
    app.mirror_after(&entry, &store);
    let said = app.codex_folder().expect("folder");
    assert_eq!(said.edited, [format!("{dir}/overview.md")]);
    assert_eq!(
        std::fs::read_to_string(&file).expect("left"),
        "Someone else decided."
    );
    let page = cc_codex::Codex::new(&store)
        .expect("codex")
        .page("overview.md")
        .expect("read")
        .expect("there");
    assert!(!page.body_md.contains("Someone else"));

    // Deleting the edited file has it written again, and nothing is named.
    std::fs::remove_file(&file).expect("deleted");
    app.mirror_after(&entry, &store);
    assert!(app.codex_folder().expect("folder").edited.is_empty());
    assert!(
        std::fs::read_to_string(&file)
            .expect("again")
            .contains(&page.body_md)
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_run_that_writes_pages_mirrors_them_after_it_ends() {
    use super::harness_page::{ANSWER, PLAN, demo};
    let t = TempDir::new("app-codex-run").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let chosen = t.path().join("Codex");
    app.set_codex_folder(Some(&chosen)).expect("chosen");
    // The mirror after work is parked (ADR 0121): switched on here by its setting.
    app.person()
        .set_setting(crate::codex_folder::MIRRORS, "on")
        .expect("on");
    let harness = chosen
        .join(format!("Demo ({})", entry.id))
        .join(cc_codex::HARNESS_PATH);
    assert!(!harness.exists(), "no run yet, no harness page");

    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = app
        .ask(
            &entry,
            "What led to the delay, and who decided it?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let run = asked.answer.expect("a delivery").run;
    let mirrored = std::fs::read_to_string(&harness).expect("the run's page, mirrored");
    assert!(
        mirrored.contains(&format!("written_by_run: \"{run}\"")),
        "{mirrored}"
    );
}
