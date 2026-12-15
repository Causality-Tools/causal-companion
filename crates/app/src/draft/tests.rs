//! The new-project sheet's draft (S165): each step complete only when it passes, saying what is missing;
//! another project's folder offered as that project; made in one go, or not at all.

use super::*;
use crate::Keys;
use crate::{IfMissing, Sharing};
use cc_store::testing::TempDir;

fn app(t: &TempDir) -> App {
    App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        "the test",
    )
    .expect("open")
}

fn folder(t: &TempDir, name: &str) -> PathBuf {
    let dir = t.path().join(name);
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("notes.md"), "Notes.").expect("write");
    dir.canonicalize().expect("absolute")
}

fn word(path: &Path) {
    let bytes = cc_office::write_docx(
        &cc_office::DocumentDraft {
            title: "Form".into(),
            sections: Vec::new(),
            run: None,
            harness: None,
        },
        None,
    )
    .expect("docx");
    std::fs::write(path, bytes).expect("write");
}

fn draft(name: &str, folders: &[&Path]) -> Draft {
    Draft {
        name: name.into(),
        folders: folders
            .iter()
            .map(|p| DraftFolder {
                path: p.to_path_buf(),
                keep: false,
            })
            .collect(),
        working: 0,
        draw_on: Vec::new(),
        document: DraftDocument::Undecided,
        private: false,
    }
}

#[test]
fn each_step_is_complete_only_when_it_passes_and_says_what_is_missing() {
    let t = TempDir::new("draft-steps").expect("temp");
    let app = app(&t);
    let reply = folder(&t, "Harbour reply");
    let mut d = draft("", &[]);
    let c = app.check_draft(&d).expect("check");
    assert_eq!(
        c.steps[0].missing.as_deref(),
        Some("Add a folder: the first is the Working Folder."),
        "the folder first: it names the project (S425)"
    );
    d.folders.push(DraftFolder {
        path: reply.clone(),
        keep: false,
    });
    let c = app.check_draft(&d).expect("check");
    assert_eq!(
        c.steps[0].missing.as_deref(),
        Some("Give the project a name.")
    );
    d.name = "Reply".into();
    let c = app.check_draft(&d).expect("check");
    assert!(c.steps[0].complete);
    assert_eq!(
        c.steps[1].missing.as_deref(),
        Some("Choose a Word file, create a new one, or skip.")
    );
    d.document = DraftDocument::Skip;
    let c = app.check_draft(&d).expect("check");
    assert!(c.steps.iter().all(|s| s.complete));
    assert!(c.sharing_words.starts_with("Reply will be Shared:"));
    d.private = true;
    assert!(
        app.check_draft(&d)
            .expect("check")
            .sharing_words
            .starts_with("Reply will be Private:")
    );

    // A folder gone, and a document outside the Working Folder, are said in their steps.
    d.folders.push(DraftFolder {
        path: t.path().join("gone"),
        keep: false,
    });
    let c = app.check_draft(&d).expect("check");
    assert!(
        c.steps[0]
            .missing
            .as_deref()
            .unwrap_or("")
            .ends_with("could not be found.")
    );
    d.folders.pop();
    let outside = t.path().join("Form.docx");
    word(&outside);
    d.document = DraftDocument::Choose {
        path: outside,
        backup: Backup::Have,
    };
    let c = app.check_draft(&d).expect("check");
    assert!(
        c.steps[1]
            .missing
            .as_deref()
            .unwrap_or("")
            .contains("is outside the Working Folder")
    );
}

#[test]
fn another_projects_folder_is_offered_as_that_project_or_kept() {
    let t = TempDir::new("draft-offer").expect("temp");
    let app = app(&t);
    let company = folder(&t, "Company");
    let made = app.new_project("Company project", &company).expect("made");
    let reply = folder(&t, "Reply");
    let mut d = draft("Reply", &[&reply, &company]);
    d.document = DraftDocument::Skip;
    let c = app.check_draft(&d).expect("check");
    assert_eq!(
        c.folders[1].project,
        Some((made.id.clone(), "Company project".to_string()))
    );
    assert!(!c.steps[0].complete);
    // Use the project: the folder goes, the project is drawn on.
    let mut used = d.clone();
    used.folders.pop();
    used.draw_on.push(made.id.clone());
    assert!(app.check_draft(&used).expect("check").steps[0].complete);
    // Keep the folder: it is read by both.
    d.folders[1].keep = true;
    assert!(app.check_draft(&d).expect("check").steps[0].complete);
    let m = app.make_draft(&d).expect("make").expect("made");
    assert_eq!(app.folders(&m.id).expect("folders").len(), 2);
}

#[test]
fn make_builds_the_whole_project_in_one_go_with_its_document() {
    let t = TempDir::new("draft-make").expect("temp");
    let app = app(&t);
    let company = folder(&t, "Company");
    let other = app
        .new_project_as("Company project", &company, Sharing::Private)
        .expect("made");
    let reply = folder(&t, "Harbour reply");
    let extra = folder(&t, "Brief");
    word(&extra.join("Response form.docx"));
    let mut d = draft("Reply", &[&reply, &extra]);
    d.working = 1;
    d.draw_on.push(other.id.clone());
    d.document = DraftDocument::Create {
        name: "Harbour response".into(),
        from: Some(extra.join("Response form.docx")),
    };
    let c = app.check_draft(&d).expect("check");
    assert_eq!(
        c.private_warnings.len(),
        1,
        "drawing on a Private project says so first"
    );
    let m = app.make_draft(&d).expect("make").expect("made");
    let folders = app.folders(&m.id).expect("folders");
    assert_eq!(
        folders.iter().find(|f| f.working).map(|f| f.path.clone()),
        Some(extra.clone())
    );
    assert_eq!(app.sources(&m.id).expect("sources").len(), 1);
    assert_eq!(
        app.working_document(&m.id).expect("doc").map(|d| d.path),
        Some(extra.join("Harbour response.docx"))
    );
}

#[test]
fn a_part_that_fails_undoes_the_whole_and_says_its_step() {
    let t = TempDir::new("draft-undo").expect("temp");
    let app = app(&t);
    let reply = folder(&t, "Harbour reply");
    let file = reply.join("Response.docx");
    word(&file);
    let mut d = draft("Reply", &[&reply]);
    // A Backups in the way: the backup can't be written when the project is made.
    std::fs::write(reply.join("Backups"), "in the way").expect("write");
    d.document = DraftDocument::Choose {
        path: file,
        backup: Backup::Make,
    };
    assert!(
        app.check_draft(&d)
            .expect("check")
            .steps
            .iter()
            .all(|s| s.complete)
    );
    let (step, e) = app.make_draft(&d).expect("make").expect_err("undone");
    assert_eq!(step, 1);
    assert_eq!(e.entry().problem, "app/backup-not-written");
    assert!(app.projects().expect("list").is_empty(), "nothing made");

    // An incomplete draft makes nothing, and says the step.
    let (step, _) = app
        .make_draft(&draft("", &[&reply]))
        .expect("make")
        .expect_err("incomplete");
    assert_eq!(step, 0);
    assert!(app.projects().expect("list").is_empty());
}
