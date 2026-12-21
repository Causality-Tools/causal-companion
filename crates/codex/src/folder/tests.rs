//! Story S335 (the Backlog's E09): the Wiki is a folder of Markdown files and the project's file indexes it.
//! A page's file is written before its row; a file changed, added or removed outside the app is
//! indexed again; the app never writes over nor removes a file that is the person's; and the index is
//! rebuilt from the folder alone.

use super::*;
use crate::{Page, Writer};
use cc_store::testing::temp_project;

const WHEN: &str = "2026-11-30T01:02:03Z";

fn page(path: &str, title: &str, body: &str) -> Page {
    Page {
        path: path.into(),
        title: title.into(),
        description: format!("About \"{title}\"."),
        body_md: body.into(),
        written_by_run: "run_1".into(),
        as_of: "run_1".into(),
        ..Page::default()
    }
}

/// A project whose Wiki is kept in a folder of its own, not yet made.
fn in_a_folder(name: &str) -> (cc_store::testing::TempDir, ProjectStore, PathBuf) {
    let (t, store) = temp_project(name).expect("project");
    let folder = t.path().join("work").join("wiki");
    std::fs::create_dir_all(t.path().join("work")).expect("working folder");
    assert!(keep_wiki_in(&store, Some(&folder)).expect("kept"));
    (t, store, folder)
}

/// Every file under `dir`, by its path inside it, with its bytes.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).expect("read dir") {
            let p = e.expect("entry").path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.push((
                    p.strip_prefix(dir).expect("under").display().to_string(),
                    std::fs::read(&p).expect("bytes"),
                ));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_page_is_a_file_written_before_its_row_with_who_wrote_it_and_what_from() {
    let (_t, store, folder) = in_a_folder("folder-write");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    assert_eq!(codex.folder(), Some(folder.as_path()));
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada signed the memo.\n"),
        )
        .expect("write");
    let text = std::fs::read_to_string(folder.join("entities/ada.md")).expect("the file");
    assert!(
        text.starts_with(
            "---\n# Written by Causal Companion. Change it and your words are read as you wrote \
             them; when a map writes this page again, yours are kept as a copy under Backups/wiki.\n\
             title: \"Ada\"\ndescription: \"About \\\"Ada\\\".\"\nwritten_by: \"run_1\"\n\
             as_of: \"run_1\"\nwritten_from: \"none\"\nwritten_at: \"2026-11-30T01:02:03Z\"\n\
             seal: \""
        ),
        "{text}"
    );
    assert!(
        text.ends_with("\"\n---\n\nAda signed the memo.\n"),
        "{text}"
    );
    // The row is the file's index: the same page, found by search.
    let kept = codex.page("entities/ada.md").expect("read").expect("page");
    assert_eq!(
        (kept.title.as_str(), kept.body_md.as_str()),
        ("Ada", "Ada signed the memo.\n")
    );
    assert_eq!(codex.search("memo", 5).expect("search").len(), 1);
    // Written again by a run, the app's own file is written over; a reading finds nothing to do.
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada signed two memos.\n"),
        )
        .expect("again");
    assert!(
        std::fs::read_to_string(folder.join("entities/ada.md"))
            .expect("the file")
            .ends_with("Ada signed two memos.\n")
    );
    assert_eq!(
        codex.read_folder().expect("read"),
        FolderRead {
            unchanged: 1,
            ..FolderRead::default()
        }
    );
    assert!(codex.folder_notes().expect("notes").is_empty());
}

/// A page written again with the words it holds is left as it was, its file and its time with it;
/// one whose words change, or whose file is gone or is the person's now, is written.
#[test]
fn a_page_written_again_with_the_same_words_is_left_as_it_was() {
    let (_t, store, folder) = in_a_folder("folder-unchanged");
    let ada = page("entities/ada.md", "Ada", "Ada signed the memo.\n");
    let first = Codex::new(&store).expect("codex").at(WHEN);
    assert!(first.write_changed(Writer::Wiki, &ada).expect("first"));
    let file = folder.join("entities/ada.md");
    let before = std::fs::read(&file).expect("the file");
    let later = Codex::new(&store)
        .expect("codex")
        .at("2026-12-01T00:00:00Z");
    assert!(!later.write_changed(Writer::Wiki, &ada).expect("again"));
    assert_eq!(std::fs::read(&file).expect("the file"), before);
    let kept = later.page("entities/ada.md").expect("read").expect("page");
    assert_eq!(kept.written_at, WHEN, "its time is when its words were");
    // Changed words are written.
    let two = page("entities/ada.md", "Ada", "Ada signed two memos.\n");
    assert!(later.write_changed(Writer::Wiki, &two).expect("changed"));
    // A file gone from the folder is written again, its words the same.
    std::fs::remove_file(&file).expect("removed");
    assert!(later.write_changed(Writer::Wiki, &two).expect("gone"));
    assert!(file.exists());
    // So is one the person has changed: theirs is kept as a copy, as at any write.
    std::fs::write(&file, "My own notes on Ada.\n").expect("theirs");
    assert!(later.write_changed(Writer::Wiki, &two).expect("theirs"));
    let text = std::fs::read_to_string(&file).expect("the file");
    assert!(text.ends_with("Ada signed two memos.\n"), "{text}");
}

#[test]
fn a_project_with_no_folder_keeps_its_pages_in_rows_alone() {
    let (_t, store) = temp_project("folder-none").expect("project");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    assert_eq!(codex.folder(), None);
    codex
        .write(Writer::Wiki, &page("entities/ada.md", "Ada", "Ada.\n"))
        .expect("write");
    assert_eq!(codex.read_folder().expect("read"), FolderRead::default());
    assert!(codex.page("entities/ada.md").expect("read").is_some());
    assert!(codex.rebuild_from_folder().is_err());
}

#[test]
fn a_file_changed_outside_the_app_is_read_as_changed_and_a_run_writes_over_it_keeping_a_copy() {
    let (_t, store, folder) = in_a_folder("folder-edit");
    let working = folder.parent().expect("working folder").to_path_buf();
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada signed the memo.\n"),
        )
        .expect("write");
    // The person changes the page in their own editor, front matter left as it was.
    let file = folder.join("entities/ada.md");
    let edited = std::fs::read_to_string(&file)
        .expect("file")
        .replace("Ada signed the memo.", "Ada signed it on a Tuesday.");
    std::fs::write(&file, &edited).expect("edit");
    let read = codex.read_folder().expect("read");
    assert_eq!((read.indexed, read.removed, read.written_out), (1, 0, 0));
    let theirs = codex.page("entities/ada.md").expect("read").expect("page");
    assert_eq!(theirs.body_md, "Ada signed it on a Tuesday.\n");
    assert_eq!(theirs.title, "Ada");
    assert_eq!(
        (theirs.written_by_run.as_str(), theirs.as_of.as_str()),
        (PERSON, BY_HAND)
    );
    assert!(codex.is_the_persons("entities/ada.md").expect("whose"));
    assert_eq!(codex.search("Tuesday", 5).expect("search").len(), 1);
    // A map writes the page again: its page takes the place of theirs, theirs is kept as a copy byte
    // for byte, and a note says where.
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada signed three memos.\n"),
        )
        .expect("written over");
    assert!(
        std::fs::read_to_string(&file)
            .expect("file")
            .ends_with("Ada signed three memos.\n")
    );
    assert_eq!(
        std::fs::read_to_string(working.join("Backups/wiki/entities/ada.md")).expect("the copy"),
        edited
    );
    assert!(!codex.is_the_persons("entities/ada.md").expect("whose"));
    let notes = codex.folder_notes().expect("notes");
    assert_eq!(notes.len(), 1);
    assert_eq!(
        (notes[0].path.as_str(), notes[0].kind),
        ("entities/ada.md", NoteKind::Held)
    );
    assert_eq!(
        notes[0].why,
        "entities/ada.md was yours: a run wrote its own page in its place, and yours is kept as Backups/wiki/entities/ada.md."
    );
    // Changed and written over a second time, the second copy takes a name of its own.
    let again = edited.replace("a Tuesday", "a Wednesday");
    std::fs::write(&file, &again).expect("edit");
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada signed four memos.\n"),
        )
        .expect("written over");
    assert_eq!(
        std::fs::read_to_string(working.join("Backups/wiki/entities/ada.1.md")).expect("the copy"),
        again
    );
    assert_eq!(
        std::fs::read_to_string(working.join("Backups/wiki/entities/ada.md")).expect("the first"),
        edited
    );
    // The page gone from the map takes its file, which is the app's own again.
    assert_eq!(codex.clear(Writer::Wiki, &[]).expect("clear"), 1);
    assert!(!file.exists());
}

#[test]
fn a_page_of_the_persons_whose_copy_cannot_be_kept_is_held_back_and_stays_theirs() {
    let (_t, store, folder) = in_a_folder("folder-held");
    let working = folder.parent().expect("working folder").to_path_buf();
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("overview.md"), "My own overview.\n").expect("theirs");
    // Something that is no folder sits where the copies go.
    std::fs::write(working.join("Backups"), "not a folder").expect("in the way");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(
            Writer::Wiki,
            &page(
                "overview.md",
                "What this project knows",
                "The map's overview.\n",
            ),
        )
        .expect("held");
    assert_eq!(
        std::fs::read_to_string(folder.join("overview.md")).expect("file"),
        "My own overview.\n"
    );
    assert!(codex.is_the_persons("overview.md").expect("whose"));
    let notes = codex.folder_notes().expect("notes");
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0]
            .why
            .starts_with("overview.md is yours, and a copy of it could not be kept ("),
        "{}",
        notes[0].why
    );
    // A page gone from the map leaves a file that is the person's where it is.
    assert_eq!(codex.clear(Writer::Wiki, &[]).expect("clear"), 0);
    assert!(folder.join("overview.md").exists());
}

#[test]
fn a_page_the_person_wrote_is_indexed_from_its_own_words_and_only_a_path_a_run_writes_is_taken() {
    let (_t, store, folder) = in_a_folder("folder-own");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(Writer::Wiki, &page("entities/ada.md", "Ada", "Ada.\n"))
        .expect("write");
    // Three pages of the person's own: plain, with their own front matter, and at a path a run owns.
    std::fs::create_dir_all(folder.join("how-we-work")).expect("dir");
    std::fs::write(
        folder.join("how-we-work/House-Style.md"),
        "# Our house style\n\nWrite in British English, in short sentences.\n\n## Numbers\n",
    )
    .expect("plain");
    std::fs::write(
        folder.join("how-we-work/loans.md"),
        "---\nstatus: BINDING\ndescription: How a loan is agreed, step by step.\nread_when: 'Before agreeing a loan'\n---\n\nStart from the lender's list.\n",
    )
    .expect("front matter");
    std::fs::write(folder.join("overview.md"), "My own overview.\n").expect("their overview");
    // Things that are no page: a picture, a hidden folder, and version control's own files.
    std::fs::write(folder.join("diagram.svg"), "<svg/>").expect("svg");
    std::fs::create_dir_all(folder.join(".git")).expect("git");
    std::fs::write(folder.join(".git/notes.md"), "not a page").expect("git file");

    let read = codex.read_folder().expect("read");
    assert_eq!((read.indexed, read.unchanged), (3, 1));
    let style = codex
        .page("how-we-work/House-Style.md")
        .expect("read")
        .expect("page");
    assert_eq!(
        (style.title.as_str(), style.description.as_str()),
        (
            "Our house style",
            "Write in British English, in short sentences."
        )
    );
    assert_eq!(style.written_by_run, PERSON);
    assert_eq!(style.stale, None);
    let loans = codex
        .page("how-we-work/loans.md")
        .expect("read")
        .expect("page");
    assert_eq!(
        (
            loans.title.as_str(),
            loans.description.as_str(),
            loans.body_md.as_str()
        ),
        (
            "loans",
            "How a loan is agreed, step by step.",
            "Start from the lender's list.\n"
        )
    );
    assert!(codex.page(".git/notes.md").expect("read").is_none());
    assert_eq!(codex.list().expect("list").len(), 4);

    // The wiki run writes its overview, at a path that is theirs: its page takes that place, theirs kept
    // as a copy. It then clears what it no longer gives: its own pages go, and every other file of the
    // person's is as it was, byte for byte.
    let before = files(&folder);
    codex
        .write(
            Writer::Wiki,
            &page(
                "overview.md",
                "What this project knows",
                "The map's overview.\n",
            ),
        )
        .expect("written over");
    let working = folder.parent().expect("working folder");
    assert_eq!(
        std::fs::read_to_string(working.join("Backups/wiki/overview.md")).expect("the copy"),
        "My own overview.\n"
    );
    assert_eq!(
        codex
            .page("overview.md")
            .expect("read")
            .expect("page")
            .body_md,
        "The map's overview.\n"
    );
    assert_eq!(codex.clear(Writer::Wiki, &[]).expect("clear"), 2);
    assert_eq!(
        files(&folder),
        before
            .into_iter()
            .filter(|(p, _)| p != "entities/ada.md" && p != "overview.md")
            .collect::<Vec<_>>()
    );
    for theirs in ["how-we-work/House-Style.md", "how-we-work/loans.md"] {
        assert!(codex.is_the_persons(theirs).expect("whose"), "{theirs}");
    }
}

#[test]
fn a_project_from_before_the_folder_has_its_pages_written_out_once_and_its_rows_kept() {
    let (t, store) = temp_project("folder-before").expect("project");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    for (path, body) in [
        ("entities/ada.md", "Ada.\n"),
        ("overview.md", "All of it.\n"),
    ] {
        codex
            .write(Writer::Wiki, &page(path, "A page", body))
            .expect("write");
    }
    // The folder is kept for the project afterwards, in a Working Folder that is there.
    let folder = t.path().join("work").join("wiki");
    std::fs::create_dir_all(t.path().join("work")).expect("working folder");
    assert!(keep_wiki_in(&store, Some(&folder)).expect("kept"));
    assert!(!keep_wiki_in(&store, Some(&folder)).expect("again"));
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let read = codex.read_folder().expect("read");
    assert_eq!((read.written_out, read.removed, read.indexed), (2, 0, 0));
    assert_eq!(files(&folder).len(), 2);
    assert_eq!(codex.list().expect("list").len(), 2);
    assert_eq!(
        codex.read_folder().expect("again"),
        FolderRead {
            unchanged: 2,
            ..FolderRead::default()
        }
    );
}

#[test]
fn the_index_is_rebuilt_from_the_folder_alone_and_the_apps_pages_are_still_its_own() {
    let (_t, store, folder) = in_a_folder("folder-rebuild");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let nasty = Page {
        description: "Says \"so\": a\\b, then\ttabbed, and a line\nbroken.".into(),
        basis: Basis::Document("doc_1".into()),
        as_of: "kept-as-given".into(),
        ..page("documents/doc_1/source.md", "A: \"source\"", "")
    };
    // A page with a basis takes its mark from the rows; write it through the row to keep this test
    // on the folder alone.
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada.\n\nMore.\n"),
        )
        .expect("write");
    codex
        .write(
            Writer::Answers,
            &page("answers/one.md", "One", "No newline at its end"),
        )
        .expect("write");
    let row = Page {
        written_at: WHEN.into(),
        ..nasty.clone()
    };
    assert!(matches!(codex.file(&row).expect("filed"), Filed::Go));
    codex.put_row(&row).expect("row");
    std::fs::write(folder.join("mine.md"), "# Mine\n\nMy words.\n").expect("mine");
    codex.read_folder().expect("read");
    let before: Vec<Page> = [
        "answers/one.md",
        "documents/doc_1/source.md",
        "entities/ada.md",
        "mine.md",
    ]
    .iter()
    .map(|p| codex.row(p).expect("read").expect("page"))
    .collect();

    let rebuilt = codex.rebuild_from_folder().expect("rebuilt");
    assert_eq!(
        (rebuilt.indexed, rebuilt.removed, rebuilt.written_out),
        (4, 0, 0)
    );
    let after: Vec<Page> = before
        .iter()
        .map(|p| codex.row(&p.path).expect("read").expect("page"))
        .collect();
    assert_eq!(after, before);
    assert_eq!(codex.search("Ada", 5).expect("search").len(), 1);
    // A page of the app's is still the app's after the rebuild: a run writes it again.
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada, again.\n"),
        )
        .expect("write");
    assert!(
        std::fs::read_to_string(folder.join("entities/ada.md"))
            .expect("file")
            .ends_with("Ada, again.\n")
    );
    assert!(!codex.is_the_persons("entities/ada.md").expect("whose"));
    assert!(codex.is_the_persons("mine.md").expect("whose"));
}

#[test]
fn a_folder_that_is_gone_keeps_its_pages_and_a_file_that_is_no_page_is_named() {
    let (_t, store, folder) = in_a_folder("folder-gone");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(Writer::Wiki, &page("entities/ada.md", "Ada", "Ada.\n"))
        .expect("write");
    std::fs::write(folder.join("binary.md"), [0xff, 0xfe, 0x00, 0x41]).expect("not text");
    assert_eq!(codex.read_folder().expect("read").indexed, 0);
    let notes = codex.folder_notes().expect("notes");
    assert_eq!(notes.len(), 1);
    assert_eq!(
        (notes[0].kind, notes[0].why.as_str()),
        (
            NoteKind::Unread,
            "binary.md is not read as a page: it is not text."
        )
    );
    // The whole folder gone, as on a disk not plugged in: no page leaves the index, and it is said.
    std::fs::remove_dir_all(&folder).expect("gone");
    assert_eq!(codex.read_folder().expect("read"), FolderRead::default());
    assert!(codex.page("entities/ada.md").expect("read").is_some());
    let notes = codex.folder_notes().expect("notes");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].kind, NoteKind::Folder);
    assert!(notes[0].why.contains("is not there"), "{}", notes[0].why);
    // A write meanwhile keeps its row and says its file was not written... once the folder's place
    // can be written again, the page is there.
    codex
        .write(Writer::Answers, &page("answers/one.md", "One", "One.\n"))
        .expect("write");
    assert!(folder.join("answers/one.md").exists());
}

#[cfg(unix)]
#[test]
fn a_page_whose_file_cannot_be_written_is_kept_in_the_index_and_written_out_later() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, store, folder) = in_a_folder("folder-locked");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).expect("locked");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(Writer::Answers, &page("one.md", "One", "One.\n"))
        .expect_err("the answer writer does not own one.md");
    codex
        .write(Writer::Brief, &page("brief.md", "Brief", "The brief.\n"))
        .expect("the row is written");
    assert!(codex.page("brief.md").expect("read").is_some());
    let notes = codex.folder_notes().expect("notes");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].kind, NoteKind::Unwritten);
    assert!(notes[0].why.contains("could not be written"));
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("unlocked");
    assert_eq!(codex.read_folder().expect("read").written_out, 1);
    assert!(folder.join("brief.md").exists());
    assert!(codex.folder_notes().expect("notes").is_empty());
}

#[test]
fn a_moved_folder_has_every_page_written_into_the_new_one_and_the_old_left_as_it_is() {
    let (t, store, folder) = in_a_folder("folder-moved");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(Writer::Wiki, &page("entities/ada.md", "Ada", "Ada.\n"))
        .expect("write");
    let old = files(&folder);
    let new = t.path().join("elsewhere").join("wiki");
    std::fs::create_dir_all(t.path().join("elsewhere")).expect("new working folder");
    assert!(keep_wiki_in(&store, Some(&new)).expect("moved"));
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    assert_eq!(codex.read_folder().expect("read").written_out, 1);
    assert_eq!(files(&new), old);
    assert_eq!(files(&folder), old);
}

#[test]
fn front_matter_is_read_as_written_and_a_date_is_said_in_utc() {
    for value in [
        "plain",
        "with \"quotes\"",
        "a\\b",
        "line\nbreak\ttab",
        "é and — and ’",
    ] {
        assert_eq!(unyaml(&yaml(value)), value);
    }
    assert_eq!(unyaml("'it''s'"), "it's");
    assert_eq!(unyaml("  bare words "), "bare words");
    assert_eq!(iso_of(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso_of(1_795_914_123), "2026-11-29T01:02:03Z");
    assert_eq!(iso_of(951_782_400), "2000-02-29T00:00:00Z");
    // Front matter never closed is the page's own text.
    let (keys, body) = front_matter("---\ntitle: x\nno end");
    assert!(keys.is_empty());
    assert_eq!(body, "---\ntitle: x\nno end");
    assert_eq!(
        title_of("how-we-work/House_Style-guide.md"),
        "House Style guide"
    );
}

#[test]
fn only_pages_reach_the_folder_never_a_chapters_text_and_typed_notes_stay_rows() {
    use cc_graph::{Graph, NewEdge, NewEvidence, NewNode, Reason};
    let (_t, store, folder) = in_a_folder("folder-chapters");
    {
        let g = Graph::new(&store).expect("graph");
        let ada = g
            .add_node(NewNode::new("PERSON", "Ada Byron"))
            .expect("ada");
        let delay = g
            .add_node(
                NewNode::new("EVENT", "The delay")
                    .occurred_at("2026-03-01")
                    .with_evidence(NewEvidence {
                        doc_id: "d1".into(),
                        start: 0,
                        end: 9,
                        snippet: "The delay".into(),
                    }),
            )
            .expect("delay");
        g.add_edge(NewEdge {
            from: ada,
            kind: "DECIDED".into(),
            to: delay,
            reason: Reason::new("she signed the memo").expect("reason"),
            deterministic: false,
            evidence: vec![NewEvidence {
                doc_id: "d1".into(),
                start: 0,
                end: 26,
                snippet: "the parts came a week late".into(),
            }],
        })
        .expect("edge");
        g.sync_chapters().expect("sync");
    }
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let due = codex.digests_due().expect("due");
    codex
        .write_digest("map-1", &due[0], "Ada Byron decided the delay.", "a-model")
        .expect("digest");
    codex
        .write_index(&crate::gather_case_facts(&store).expect("facts"), "map-1")
        .expect("index");
    codex
        .annotate(
            crate::INDEX_PATH,
            None,
            crate::Act::Note,
            "the person",
            "Check the dates with Ada.",
        )
        .expect("a typed note");

    let text = Graph::new(&store)
        .expect("graph")
        .chapter_texts(&[])
        .expect("texts")
        .remove(0);
    assert!(text.body.contains("the parts came a week late"));
    let out = files(&folder);
    // The files are exactly the pages, and none holds a line of the chapter's text, its passage, or
    // the note typed beside a page.
    assert_eq!(
        out.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
        codex
            .list()
            .expect("list")
            .iter()
            .map(|p| p.path.as_str())
            .collect::<Vec<_>>()
    );
    for (path, bytes) in &out {
        let body = String::from_utf8_lossy(bytes);
        assert!(!body.contains("the parts came a week late"), "{path}");
        assert!(!body.contains("Check the dates with Ada."), "{path}");
        for line in text.body.lines().filter(|l| l.trim().len() > 3) {
            assert!(!body.contains(line), "{path} holds {line}");
        }
    }
}

#[cfg(unix)]
#[test]
fn nothing_is_written_or_removed_through_a_link_inside_the_folder() {
    let (t, store, folder) = in_a_folder("folder-link");
    std::fs::create_dir_all(&folder).expect("folder");
    let elsewhere = t.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("elsewhere");
    std::fs::write(elsewhere.join("kept.md"), "Someone else's page.\n").expect("kept");
    std::os::unix::fs::symlink(&elsewhere, folder.join("entities")).expect("link");
    let before = files(&elsewhere);
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(Writer::Wiki, &page("entities/ada.md", "Ada", "Ada.\n"))
        .expect("the row is written");
    // The page is in the index, its file is not behind the link, and the note says why.
    assert!(codex.page("entities/ada.md").expect("read").is_some());
    assert_eq!(files(&elsewhere), before);
    let notes = codex.folder_notes().expect("notes");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].kind, NoteKind::Unwritten);
    assert!(
        notes[0].why.contains("lies behind a link"),
        "{}",
        notes[0].why
    );
    // A reading passes the link over, writes nothing through it, and the page goes with its row alone.
    assert_eq!(codex.read_folder().expect("read").written_out, 0);
    assert!(codex.page("entities/kept.md").expect("read").is_none());
    assert_eq!(codex.clear(Writer::Wiki, &[]).expect("clear"), 1);
    assert_eq!(files(&elsewhere), before);
}

#[test]
fn a_copy_of_the_apps_page_under_another_name_is_the_persons_and_outlives_the_page() {
    let (_t, store, folder) = in_a_folder("folder-copy");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada signed the memo.\n"),
        )
        .expect("write");
    // The person copies the app's page, seal and all, to keep their own notes from it.
    std::fs::copy(
        folder.join("entities/ada.md"),
        folder.join("entities/ada-notes.md"),
    )
    .expect("copied");
    assert_eq!(codex.read_folder().expect("read").indexed, 1);
    assert!(
        codex
            .is_the_persons("entities/ada-notes.md")
            .expect("whose")
    );
    assert!(!codex.is_the_persons("entities/ada.md").expect("whose"));
    // The map no longer gives either page: the app's own goes, the copy stays, byte for byte.
    let copy = std::fs::read(folder.join("entities/ada-notes.md")).expect("copy");
    assert_eq!(codex.clear(Writer::Wiki, &[]).expect("clear"), 1);
    assert!(!folder.join("entities/ada.md").exists());
    assert_eq!(
        std::fs::read(folder.join("entities/ada-notes.md")).expect("copy"),
        copy
    );
    assert!(codex.page("entities/ada-notes.md").expect("read").is_some());
}

/// S352: the copy kept of a page before the Companion first changed it, in `Backups` beside the page,
/// is no page: it is not indexed, not the person's own, and never listed, at any depth.
#[test]
fn a_backup_kept_beside_a_page_is_no_page_of_the_wiki() {
    let (_t, store, folder) = in_a_folder("folder-backups");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    std::fs::create_dir_all(folder.join("Backups")).expect("dir");
    std::fs::create_dir_all(folder.join("how-we-work/Backups")).expect("dir");
    std::fs::write(folder.join("log.md"), "# Log\n\nOne row.\n").expect("page");
    std::fs::write(
        folder.join("Backups/log (backup 2026-01-02 03.04.05).md"),
        "# Log\n\nAs it was.\n",
    )
    .expect("backup");
    std::fs::write(
        folder.join("how-we-work/Backups/style (backup 2026-01-02 03.04.05).md"),
        "# Style\n\nAs it was.\n",
    )
    .expect("backup below");
    let read = codex.read_folder().expect("read");
    assert_eq!(read.indexed, 1, "only the page itself");
    assert_eq!(
        codex.the_persons_own().expect("own"),
        vec!["log.md".to_string()]
    );
    assert!(
        codex
            .page("Backups/log (backup 2026-01-02 03.04.05).md")
            .expect("read")
            .is_none()
    );
}
