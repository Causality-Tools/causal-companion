//! The Working Document (S162): chosen after the backup warning's answer, copied in from outside the
//! Working Folder, created blank or as a copy, cleared; its backups never mapped; and each failure.

use super::*;
use crate::Keys;
use crate::{App, IfMissing};
use cc_catalogue::Catalogued;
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
        vec!["Response.docx", "notes.md"],
        "the backups are never mapped, and the Working Document is read as the draft (S168): {:?}",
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

#[test]
fn the_working_document_is_left_out_of_the_evidence_and_comes_back_when_cleared() {
    let t = TempDir::new("working-left-out").expect("temp");
    let (app, id, dir) = project(&t);
    std::fs::write(
        dir.join("Draft.docx"),
        cc_office::write_docx(
            &cc_office::DocumentDraft {
                title: "Lanterns along the estuary".into(),
                sections: Vec::new(),
                run: None,
                harness: None,
            },
            None,
        )
        .expect("docx"),
    )
    .expect("write");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&id).expect("store");
    assert_eq!(
        cc_ingest::search(&store, "estuary", 5)
            .expect("search")
            .len(),
        1
    );
    drop(store);

    app.choose_working_document(&id, &dir.join("Draft.docx"), Backup::Have)
        .expect("chosen");
    let store = app.open_project(&id).expect("store");
    assert!(
        cc_ingest::search(&store, "estuary", 5)
            .expect("search")
            .is_empty(),
        "never searched"
    );
    assert!(
        !cc_ingest::documents(&store)
            .expect("documents")
            .iter()
            .any(|d| d.path == "Draft.docx"),
        "never listed, so never read as a source"
    );
    drop(store);
    let m = app.map(&entry, |_| {}).expect("mapped");
    assert_eq!(
        m.report.left_out,
        vec!["Draft.docx".to_string()],
        "passed over, said"
    );

    // A span of it is no citation.
    let store = app.open_project(&id).expect("store");
    let draft = cc_ingest::doc_id("Draft.docx");
    let mut book = cc_core::HandleBook::new();
    let span = book.mint(cc_core::HandleKind::Evidence, &format!("span:{draft}:0:5"));
    let delivery = cc_core::Delivery::Answer {
        claims: vec![cc_core::Claim {
            text: "The draft says so.".into(),
            cites: vec![span],
        }],
        caveats: vec![],
    };
    let cited = crate::work::resolve(&store, &[], &book, &delivery).expect("resolved");
    assert!(cited[0].citations.is_empty(), "the draft is never a source");
    drop(store);

    app.clear_working_document(&id).expect("cleared");
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&id).expect("store");
    assert_eq!(
        cc_ingest::search(&store, "estuary", 5)
            .expect("search")
            .len(),
        1,
        "back in the evidence"
    );
}

#[test]
fn a_turn_reads_the_draft_marked_as_the_persons_whole_or_as_its_outline_when_long() {
    let t = TempDir::new("working-draft").expect("temp");
    let (app, id, _dir) = project(&t);
    let store = app.open_project(&id).expect("store");
    assert_eq!(draft_context(&store).expect("none"), None);
    drop(store);
    app.create_working_document(&id, "Short", None)
        .expect("made");
    let store = app.open_project(&id).expect("store");
    let (short, note) = draft_context(&store).expect("read").expect("a draft");
    assert!(short.starts_with("## The person's draft: Short.docx\n\nThis is the document the person is writing, their own draft."));
    assert!(
        short.contains("It is never a source: no claim may rest on it, and it cannot be cited.")
    );
    assert_eq!(note, None);
    drop(store);

    let long = cc_office::DocumentDraft {
        title: String::new(),
        sections: (1..=40)
            .map(|i| cc_office::Section {
                heading: format!("Part {i}"),
                paragraphs: vec![cc_office::Paragraph::plain(
                    "Words, words and more words. ".repeat(12),
                )],
            })
            .collect(),
        run: None,
        harness: None,
    };
    let dir = app.folders(&id).expect("folders")[0].path.clone();
    std::fs::write(
        dir.join("Long.docx"),
        cc_office::write_docx(&long, None).expect("docx"),
    )
    .expect("write");
    app.choose_working_document(&id, &dir.join("Long.docx"), Backup::Have)
        .expect("chosen");
    let store = app.open_project(&id).expect("store");
    let (outline, note) = draft_context(&store).expect("read").expect("a draft");
    assert!(
        outline.contains("its outline:\n\n- Part 1\n- Part 2\n"),
        "{outline}"
    );
    assert!(!outline.contains("Words, words"));
    assert_eq!(
        note.as_deref(),
        Some(
            "Your draft, Long.docx, was read as its outline only: it is too long to read whole. It is never cited."
        )
    );
}

/// S339: a link in the Working Folder is read by a map, and nothing is written through it. A file a
/// link leads to outside the folder is not made the Working Document, which the app saves into.
#[cfg(unix)]
#[test]
fn a_file_a_link_leads_to_outside_the_working_folder_is_not_made_the_working_document() {
    let t = TempDir::new("working-link").expect("temp");
    let (app, id, dir) = project(&t);
    let elsewhere = t.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("elsewhere");
    std::fs::write(elsewhere.join("Reference.docx"), word("Reference")).expect("write");
    std::os::unix::fs::symlink(&elsewhere, dir.join("refs")).expect("link");
    let before = std::fs::read(elsewhere.join("Reference.docx")).expect("bytes");
    for backup in [Backup::Make, Backup::Have] {
        let refused =
            app.choose_working_document(&id, &dir.join("refs").join("Reference.docx"), backup);
        assert!(
            matches!(refused, Err(AppError::OutsideWorkingFolder { .. })),
            "{refused:?}"
        );
    }
    assert_eq!(app.working_document(&id).expect("none"), None);
    assert_eq!(
        std::fs::read(elsewhere.join("Reference.docx")).expect("bytes"),
        before
    );
}
