//! The Working Document (S162): chosen after the backup warning's answer, copied in from outside the
//! Working Folder, created blank or as a copy, cleared; its backups never mapped; and each failure.

use super::*;
use crate::{App, IfMissing};
use cc_catalogue::Catalogued;
use cc_keychain::MockKeychain;
use cc_store::testing::TempDir;

fn app(t: &TempDir) -> App {
    App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        "the test",
    )
    .expect("open")
}

/// A small Word document, as the writer makes one.
fn word(text: &str) -> Vec<u8> {
    cc_office::write_docx(
        &cc_office::DocumentDraft {
            title: text.into(),
            sections: Vec::new(),
            run: None,
            harness: None,
        },
        None,
    )
    .expect("docx")
}

/// A project over a Working Folder holding `Response.docx` and `notes.md`; and the folder.
fn project(t: &TempDir) -> (App, String, PathBuf) {
    let app = app(t);
    let dir = t.path().join("Harbour reply");
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("Response.docx"), word("Response")).expect("write");
    std::fs::write(dir.join("notes.md"), "Notes.").expect("write");
    let p = app.new_project("Reply", &dir).expect("made");
    (app, p.id, dir.canonicalize().expect("absolute"))
}

#[test]
fn an_existing_file_is_chosen_after_a_backup_is_made_and_checked() {
    let t = TempDir::new("working-choose").expect("temp");
    let (app, id, dir) = project(&t);
    assert_eq!(app.working_document(&id).expect("none"), None);

    let chosen = app
        .choose_working_document(&id, &dir.join("Response.docx"), Backup::Make)
        .expect("chosen");
    assert_eq!(chosen.document.path, dir.join("Response.docx"));
    assert_eq!(chosen.document.name(), "Response.docx");
    let backup = chosen.backup.expect("a backup");
    assert_eq!(backup.parent(), Some(dir.join("Backups").as_path()));
    let name = backup
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(
        name.starts_with("Response (backup 20") && name.ends_with(").docx"),
        "{name}"
    );
    assert_eq!(
        std::fs::read(&backup).expect("backup"),
        std::fs::read(dir.join("Response.docx")).expect("original")
    );
    assert_eq!(
        app.working_document(&id).expect("one"),
        Some(WorkingDocument {
            path: dir.join("Response.docx"),
            problem: None
        })
    );

    // "I have a backup" writes none; at most one Working Document, the last chosen.
    std::fs::write(dir.join("Cover letter.docx"), word("Cover")).expect("write");
    let chosen = app
        .choose_working_document(&id, &dir.join("Cover letter.docx"), Backup::Have)
        .expect("chosen");
    assert_eq!(chosen.backup, None);
    assert_eq!(
        app.working_document(&id).expect("one").map(|d| d.name()),
        Some("Cover letter.docx".to_string())
    );
    assert_eq!(
        std::fs::read_dir(dir.join("Backups"))
            .expect("backups")
            .count(),
        1
    );

    // The backups are never mapped.
    let entry = app.projects().expect("list").remove(0);
    let m = app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&id).expect("store");
    let paths: Vec<String> = cc_ingest::documents(&store)
        .expect("documents")
        .into_iter()
        .map(|d| d.path)
        .collect();
    assert_eq!(
        paths,
        vec!["Cover letter.docx", "Response.docx", "notes.md"],
        "{:?}",
        m.report
    );

    app.clear_working_document(&id).expect("cleared");
    assert_eq!(app.working_document(&id).expect("none"), None);
    assert!(dir.join("Cover letter.docx").exists(), "the file stays");
}

#[test]
fn a_file_outside_the_working_folder_is_offered_as_a_copy_and_the_original_only_read() {
    let t = TempDir::new("working-outside").expect("temp");
    let (app, id, dir) = project(&t);
    let elsewhere = t.path().join("Downloads");
    std::fs::create_dir_all(&elsewhere).expect("dir");
    let form = elsewhere.join("Response form.docx");
    std::fs::write(&form, word("Form")).expect("write");
    let before = std::fs::metadata(&form)
        .expect("meta")
        .modified()
        .expect("time");

    let err = app
        .choose_working_document(&id, &form, Backup::Make)
        .expect_err("refused");
    assert_eq!(err.entry().problem, "app/outside-working-folder");
    assert!(
        err.entry()
            .next_step
            .starts_with("Copy it into the Working Folder")
    );
    assert!(
        !elsewhere.join("Backups").exists(),
        "no backup of a file not chosen"
    );

    let copied = app.copy_in_working_document(&id, &form).expect("copied");
    assert_eq!(copied.document.path, dir.join("Response form.docx"));
    assert_eq!(
        std::fs::read(&copied.document.path).expect("copy"),
        std::fs::read(&form).expect("original")
    );
    assert_eq!(
        std::fs::metadata(&form)
            .expect("meta")
            .modified()
            .expect("time"),
        before,
        "the original is never written"
    );
}

#[test]
fn a_new_working_document_is_made_blank_or_as_a_copy_under_the_name_given() {
    let t = TempDir::new("working-new").expect("temp");
    let (app, id, dir) = project(&t);
    let blank = app
        .create_working_document(&id, "Harbour response", None)
        .expect("made");
    assert_eq!(blank.document.path, dir.join("Harbour response.docx"));
    let bytes = std::fs::read(&blank.document.path).expect("read");
    assert!(cc_office::docx_text(&bytes).is_ok(), "a Word document");

    let copy = app
        .create_working_document(&id, "From the form.docx", Some(&dir.join("Response.docx")))
        .expect("made");
    assert_eq!(
        std::fs::read(&copy.document.path).expect("copy"),
        std::fs::read(dir.join("Response.docx")).expect("original")
    );
    assert_eq!(
        app.working_document(&id).expect("one").map(|d| d.name()),
        Some("From the form.docx".to_string())
    );

    let err = app
        .create_working_document(&id, "Harbour response", None)
        .expect_err("taken");
    assert_eq!(err.entry().problem, "app/name-taken");
    let err = app
        .create_working_document(&id, "a/b", None)
        .expect_err("bad");
    assert_eq!(err.entry().problem, "app/bad-document-name");
}

#[test]
fn a_file_gone_open_in_word_or_not_word_is_refused_and_a_backup_not_written_leaves_it_as_it_was() {
    let t = TempDir::new("working-fail").expect("temp");
    let (app, id, dir) = project(&t);
    let said = |path: &Path| {
        app.choose_working_document(&id, path, Backup::Make)
            .expect_err("refused")
            .entry()
    };
    assert_eq!(said(&dir.join("Gone.docx")).problem, "app/document-gone");
    assert_eq!(
        said(&dir.join("notes.md")).problem,
        "app/not-a-word-document"
    );
    std::fs::write(dir.join("Fake.docx"), "not a zip").expect("write");
    assert_eq!(
        said(&dir.join("Fake.docx")).problem,
        "app/not-a-word-document"
    );
    std::fs::write(dir.join("~$sponse.docx"), "owner").expect("lock");
    let open = said(&dir.join("Response.docx"));
    assert_eq!(open.problem, "app/open-in-word");
    assert_eq!(open.next_step, "Close it in Word, then choose it again.");
    std::fs::remove_file(dir.join("~$sponse.docx")).expect("unlock");

    // A Backups that is a file, not a folder, can't take the backup: the file is not chosen.
    std::fs::write(dir.join("Backups"), "in the way").expect("write");
    let err = said(&dir.join("Response.docx"));
    assert_eq!(err.problem, "app/backup-not-written");
    assert!(
        err.message
            .ends_with("so the file was not made the Working Document.")
    );
    assert_eq!(app.working_document(&id).expect("none"), None);
}

fn spike(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/docx/editor-spike")
            .join(name),
    )
    .expect("fixture")
}

/// A project whose Working Document is the spike's marked file, chosen; its path and stamp.
fn chosen(t: &TempDir) -> (App, String, PathBuf, String) {
    let (app, id, dir) = project(t);
    let path = dir.join("Marked.docx");
    std::fs::write(&path, spike("structured-marked.docx")).expect("write");
    app.choose_working_document(&id, &path, Backup::Have)
        .expect("chosen");
    let store = app.open_project(&id).expect("store");
    let opened = open_in(&store).expect("opened");
    assert_eq!(opened.bytes, spike("structured-marked.docx"));
    (app, id, path, opened.stamp)
}

#[test]
fn save_writes_into_the_working_document_itself_and_a_failed_write_leaves_it_byte_for_byte() {
    let t = TempDir::new("working-save").expect("temp");
    let (app, id, path, loaded) = chosen(&t);
    let store = app.open_project(&id).expect("store");
    let edited = spike("structured-marked.unedited.docx");
    let saved = save_in(&store, &edited, &loaded, None).expect("saved");
    assert_eq!(
        std::fs::read(&path).expect("read"),
        edited,
        "saved into itself"
    );
    assert_eq!(saved.stamp, stamp_of(&edited));
    assert_eq!(saved.kept, None);
    let names: Vec<String> = std::fs::read_dir(path.parent().expect("dir"))
        .expect("dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        !names
            .iter()
            .any(|n| n.contains("edited") || n.ends_with(".saving")),
        "no new version and no temporary file: {names:?}"
    );

    // A folder that can't be written: refused with why, the file as it was.
    use std::os::unix::fs::PermissionsExt;
    let dir = path.parent().expect("dir").to_path_buf();
    let before = std::fs::read(&path).expect("read");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("lock");
    let err =
        save_in(&store, &spike("structured-marked.docx"), &saved.stamp, None).expect_err("refused");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("unlock");
    assert_eq!(err.entry().problem, "app/not-saved");
    assert!(
        err.entry()
            .message
            .ends_with("your edits are still in the editor.")
    );
    assert_eq!(std::fs::read(&path).expect("read"), before, "byte for byte");
}

#[test]
fn a_change_made_outside_is_noticed_and_the_person_keeps_theirs_or_the_files_the_other_as_a_copy() {
    let t = TempDir::new("working-outside-change").expect("temp");
    let (app, id, path, loaded) = chosen(&t);
    let store = app.open_project(&id).expect("store");
    // Word saves the file meanwhile.
    let in_word = spike("structured-marked.unedited.docx");
    std::fs::write(&path, &in_word).expect("word");
    assert_eq!(stamp_in(&store).expect("stamp"), stamp_of(&in_word));
    let mine = spike("structured-marked.docx");
    let err = save_in(&store, &mine, &loaded, None).expect_err("refused");
    assert_eq!(err.entry().problem, "app/changed-outside");
    assert_eq!(
        std::fs::read(&path).expect("read"),
        in_word,
        "not saved over"
    );

    let theirs = save_in(&store, &mine, &loaded, Some(Keep::Theirs)).expect("kept");
    assert_eq!(
        std::fs::read(&path).expect("read"),
        in_word,
        "the file stays"
    );
    let copy = theirs.kept.expect("a copy");
    assert!(
        copy.to_string_lossy().contains("Marked (your edits 20"),
        "{}",
        copy.display()
    );
    assert_eq!(
        std::fs::read(&copy).expect("copy"),
        mine,
        "mine kept beside it"
    );

    let kept = save_in(&store, &mine, &loaded, Some(Keep::Mine)).expect("saved");
    assert_eq!(std::fs::read(&path).expect("read"), mine);
    let copy = kept.kept.expect("a copy");
    assert!(
        copy.to_string_lossy()
            .contains("Marked (changed outside 20")
    );
    assert_eq!(
        std::fs::read(&copy).expect("copy"),
        in_word,
        "theirs kept beside it"
    );
}

#[test]
fn a_save_editing_another_partys_change_or_a_file_locked_or_gone_is_refused() {
    let t = TempDir::new("working-save-fail").expect("temp");
    let (app, id, path, loaded) = chosen(&t);
    let store = app.open_project(&id).expect("store");
    let err = save_in(
        &store,
        &spike("structured-marked.edited.docx"),
        &loaded,
        None,
    )
    .expect_err("refused");
    assert_eq!(err.entry().problem, "app/edit-in-their-change");
    assert!(err.entry().message.contains("Other Side (invented)"));
    assert!(err.entry().next_step.contains("Open in Word"));

    let owner = path.with_file_name("~$rked.docx");
    std::fs::write(&owner, "owner").expect("lock");
    let err = save_in(
        &store,
        &spike("structured-marked.unedited.docx"),
        &loaded,
        None,
    )
    .expect_err("locked");
    assert_eq!(err.entry().problem, "app/open-in-word");
    std::fs::remove_file(&owner).expect("unlock");

    let err = save_in(&store, b"not word", &loaded, None).expect_err("not word");
    assert_eq!(err.entry().problem, "app/editor-save-not-word");

    std::fs::remove_file(&path).expect("gone");
    let err = save_in(
        &store,
        &spike("structured-marked.unedited.docx"),
        &loaded,
        None,
    )
    .expect_err("gone");
    assert_eq!(err.entry().problem, "app/document-gone");
}
