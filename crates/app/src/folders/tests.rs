//! A project's folders (S160): several, one the Working Folder; mapped together; a project made before
//! keeps its folder and its documents; another project's folder offered as drawing on it; and the
//! failures, each in the core's words.

use super::*;
use crate::{App, IfMissing, MIGRATIONS};
use cc_catalogue::Catalogued;
use cc_keychain::MockKeychain;
use cc_store::testing::TempDir;

const HOLDER: &str = "the test";

fn app(t: &TempDir) -> App {
    App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
}

/// A folder of small text files, made absolute.
fn folder(t: &TempDir, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = t.path().join(name);
    for (file, text) in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }
    std::fs::create_dir_all(&dir).expect("dir");
    dir.canonicalize().expect("absolute")
}

fn paths(app: &App, id: &str) -> Vec<(String, String)> {
    let store = app.open_project(id).expect("store");
    cc_ingest::documents(&store)
        .expect("documents")
        .into_iter()
        .map(|d| (d.path, format!("{:?}", d.state)))
        .collect()
}

#[test]
fn a_project_reads_several_folders_and_one_is_the_working_folder() {
    let t = TempDir::new("folders-several").expect("temp");
    let app = app(&t);
    let reply = folder(
        &t,
        "Harbour reply",
        &[("questions.md", "Question one asks about lanterns.")],
    );
    let company = folder(
        &t,
        "Company",
        &[(
            "policies/leave.md",
            "Staff take leave in winter, by the estuary.",
        )],
    );
    let p = app.new_project("Reply", &reply).expect("made");
    let first = app.folders(&p.id).expect("folders");
    assert_eq!(first.len(), 1);
    assert!(
        first[0].working,
        "the first folder added is the Working Folder"
    );
    assert_eq!(first[0].words(), "Working Folder");

    let added = app.add_folder(&p.id, &company).expect("added");
    assert!(!added.working);
    assert_eq!(added.prefix, "Company › ");
    let all = app.folders(&p.id).expect("folders");
    assert_eq!(all.iter().filter(|f| f.working).count(), 1, "exactly one");

    app.set_working_folder(&p.id, &company).expect("working");
    let all = app.folders(&p.id).expect("folders");
    assert_eq!(
        all.iter()
            .filter(|f| f.working)
            .map(|f| f.path.clone())
            .collect::<Vec<_>>(),
        vec![company.clone()]
    );
    let store = app.open_project(&p.id).expect("store");
    assert_eq!(
        crate::folder(&store).expect("folder"),
        Some(company.clone())
    );
    drop(store);

    // Mapping maps every folder; search reaches both; each document's file is found again.
    let entry = app.projects().expect("list").remove(0);
    let m = app.map(&entry, |_| {}).expect("mapped");
    assert_eq!(m.folders, vec![reply.clone(), company.clone()]);
    assert_eq!(m.report.files_seen, 2);
    assert_eq!(
        paths(&app, &p.id),
        vec![
            (
                "Company › policies/leave.md".to_string(),
                "Parsed".to_string()
            ),
            ("questions.md".to_string(), "Parsed".to_string()),
        ]
    );
    let store = app.open_project(&p.id).expect("store");
    let hits = cc_ingest::search(&store, "estuary", 5).expect("search");
    assert_eq!(hits.len(), 1, "a question searches every folder");
    assert_eq!(
        file_for(&store, "Company › policies/leave.md").expect("file"),
        Some(company.join("policies/leave.md"))
    );
    assert_eq!(
        file_for(&store, "questions.md").expect("file"),
        Some(reply.join("questions.md"))
    );

    // A citation names its folder once the project has more than one.
    let mut book = cc_core::HandleBook::new();
    let leave = cc_ingest::doc_id("Company › policies/leave.md");
    let asked = cc_ingest::doc_id("questions.md");
    let a = book.mint(cc_core::HandleKind::Evidence, &format!("span:{leave}:0:10"));
    let b = book.mint(cc_core::HandleKind::Evidence, &format!("span:{asked}:0:10"));
    let delivery = cc_core::Delivery::Answer {
        claims: vec![cc_core::Claim {
            text: "Both say so.".into(),
            cites: vec![a, b],
        }],
        caveats: vec![],
    };
    let cited = crate::work::resolve(&store, &[], &book, &delivery).expect("resolved");
    let named: Vec<&str> = cited[0]
        .citations
        .iter()
        .map(|c| c.document.as_str())
        .collect();
    assert_eq!(
        named,
        vec![
            "Company › policies/leave.md",
            "Harbour reply › questions.md"
        ]
    );
    drop(store);

    // A folder removed: its documents are marked gone at the next map, their text kept.
    app.remove_folder(&p.id, &reply).expect("removed");
    let m = app.map(&entry, |_| {}).expect("mapped");
    assert_eq!(m.report.missing, vec!["questions.md".to_string()]);
}

#[test]
fn a_project_made_before_keeps_its_folder_as_its_working_folder_and_maps_nothing_again() {
    let t = TempDir::new("folders-migrate").expect("temp");
    let app = app(&t);
    let dir = folder(&t, "Old", &[("a.md", "Alpha."), ("b.md", "Beta.")]);
    // The project as the app made it before S160: one folder, in the old table, mapped.
    let entry = app.person().create_project_as("Old", false).expect("made");
    let store = app.open_project(&entry.id).expect("store");
    store
        .migrate(("app", &MIGRATIONS.1[..3]))
        .expect("old steps");
    store
        .db()
        .exec(
            "INSERT INTO source_folder (id, path) VALUES (1, ?1)",
            &[cc_store::Val::from(dir.to_string_lossy().into_owned())],
        )
        .expect("old folder");
    cc_ingest::map_folder(&dir, &store, |_| {}).expect("mapped before");
    drop(store);

    let all = app.folders(&entry.id).expect("folders");
    assert_eq!(all.len(), 1);
    assert!(all[0].working, "its folder is its Working Folder");
    assert_eq!(all[0].path, dir);
    assert_eq!(all[0].prefix, "", "its documents keep their paths");
    let m = app.map(&entry, |_| {}).expect("mapped");
    assert_eq!(
        (m.report.parsed, m.report.unchanged),
        (0, 2),
        "nothing mapped again"
    );
    assert!(m.report.missing.is_empty());
}

#[test]
fn another_projects_folder_is_refused_and_offered_as_that_project() {
    let t = TempDir::new("folders-other").expect("temp");
    let app = app(&t);
    let company = folder(&t, "Company", &[("about.md", "About us.")]);
    let reply = folder(&t, "Reply", &[("q.md", "Q.")]);
    app.new_project("Company project", &company).expect("made");
    let p = app.new_project("Reply", &reply).expect("made");

    let err = app.add_folder(&p.id, &company).expect_err("refused");
    let words = err.entry();
    assert_eq!(words.problem, "app/folder-is-project");
    assert!(
        words
            .message
            .ends_with("is already the project Company project's folder."),
        "{}",
        words.message
    );
    assert!(
        words
            .next_step
            .starts_with("Draw on Company project instead")
    );

    // A folder inside it is refused the same way, and a new project over it makes nothing.
    let inner = folder(&t, "Company/sub", &[("x.md", "X.")]);
    let err = app.add_folder(&p.id, &inner).expect_err("refused");
    assert_eq!(err.entry().problem, "app/folder-is-project");
    let before = app.projects().expect("list").len();
    let err = app.new_project("Twice", &company).expect_err("refused");
    assert_eq!(err.entry().problem, "app/folder-is-project");
    assert_eq!(app.projects().expect("list").len(), before, "nothing made");
}

#[test]
fn folder_failures_are_said_and_a_folder_gone_is_passed_over() {
    let t = TempDir::new("folders-fail").expect("temp");
    let app = app(&t);
    let reply = folder(&t, "Reply", &[("q.md", "Q."), ("drafts/d.md", "D.")]);
    let company = folder(&t, "Company", &[("about.md", "About us.")]);
    let p = app.new_project("Reply", &reply).expect("made");

    let err = app.remove_folder(&p.id, &reply).expect_err("refused");
    assert_eq!(err.entry().problem, "app/removing-working-folder");
    assert!(
        err.entry()
            .next_step
            .starts_with("Make another folder the Working Folder first")
    );

    let err = app.add_folder(&p.id, &reply).expect_err("twice");
    assert_eq!(err.entry().problem, "app/folder-twice");
    let err = app
        .add_folder(&p.id, &reply.join("drafts"))
        .expect_err("inside");
    assert_eq!(err.entry().problem, "app/folder-overlaps");
    assert!(err.entry().message.contains("is inside"));
    let err = app.add_folder(&p.id, t.path()).expect_err("holds");
    assert!(err.entry().message.contains("holds"));
    let err = app
        .add_folder(&p.id, &reply.join("q.md"))
        .expect_err("a file");
    assert_eq!(err.entry().problem, "app/not-a-folder");

    // A folder gone: said in Sources, passed over when mapping, its documents kept; the project opens.
    app.add_folder(&p.id, &company).expect("added");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    std::fs::rename(&company, t.path().join("Company moved")).expect("moved");
    let all = app.folders(&p.id).expect("the project opens");
    let gone = all.iter().find(|f| f.path == company).expect("listed");
    assert!(
        gone.words().starts_with("can't be read: The folder"),
        "{}",
        gone.words()
    );
    let m = app.map(&entry, |_| {}).expect("mapped");
    assert_eq!(m.report.folders_unread.len(), 1);
    assert_eq!(m.report.folders_unread[0].folder, company);
    assert!(m.report.missing.is_empty(), "its documents are kept");
    assert_eq!(paths(&app, &p.id).len(), 3);
}

#[test]
fn a_rename_to_a_taken_name_is_refused_and_moving_the_working_folder_from_the_document_asks_first()
{
    let t = TempDir::new("folders-s167").expect("temp");
    let app = app(&t);
    let reply = folder(&t, "Reply", &[("q.md", "Q.")]);
    let company = folder(&t, "Company", &[("about.md", "About us.")]);
    let other = folder(&t, "Other", &[("o.md", "O.")]);
    let p = app.new_project("Reply", &reply).expect("made");
    let o = app.new_project("Other", &other).expect("made");
    app.draw_on(&p.id, &o.id).expect("drawn");
    let err = app.rename_project(&p.id, " other ").expect_err("taken");
    assert_eq!(err.entry().problem, "app/project-exists");
    app.rename_project(&o.id, "Company knowledge")
        .expect("renamed");
    assert_eq!(
        app.sources(&p.id).expect("sources")[0].name,
        "Company knowledge"
    );

    app.create_working_document(&p.id, "Response", None)
        .expect("made");
    app.add_folder(&p.id, &company).expect("added");
    let err = app.set_working_folder(&p.id, &company).expect_err("asks");
    assert_eq!(err.entry().problem, "app/working-document-left");
    assert!(
        err.entry()
            .message
            .contains("would stay where it is and stop being the Working Document")
    );
    assert!(
        app.working_document(&p.id).expect("doc").is_some(),
        "nothing changed"
    );
    app.set_working_folder_confirmed(&p.id, &company)
        .expect("yes");
    assert_eq!(app.working_document(&p.id).expect("doc"), None);
    assert!(
        reply.join("Response.docx").exists(),
        "the document stays where it is"
    );
}
