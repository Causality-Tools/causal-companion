//! Story S070 (the file tools): a path stays inside the project's folder, `read_file` is class (a) and
//! pages a file's text, `write_file` is class (b) and raised to (c) for a file of the person's, and a
//! planned write carries its hashes and a unified diff before anything is written.

use super::*;
use cc_core::EffectId;
use cc_store::testing::TempDir;
use serde_json::{Value, json};

fn call(name: &str, args: Value) -> ToolCall {
    ToolCall {
        id: EffectId(1),
        name: name.into(),
        args,
    }
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().expect("parent")).expect("dirs");
    std::fs::write(p, text).expect("write");
}

fn why(e: ToolError) -> String {
    e.correction()
}

/// The classes are fixed in code: reading never asks, writing asks each call, and neither tool
/// carries anything off this computer.
#[test]
fn read_file_is_class_a_and_write_file_class_b() {
    assert_eq!(read_file_tool().class, ApprovalClass::A);
    assert_eq!(write_file_tool().class, ApprovalClass::B);
    assert_eq!(change_file_tool().class, ApprovalClass::B);
    assert!(file_tools().iter().all(|t| !t.outward));
    assert_eq!(
        file_tools()
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        vec![READ_FILE, WRITE_FILE, CHANGE_FILE, STATE_CHANGES]
    );
}

/// A path is refused when it is absolute, climbs with `..`, starts at a home folder, or is led out
/// of the folder by a link; one inside it, through a link that stays inside, is taken.
#[test]
fn a_path_never_leaves_the_projects_folder() {
    let t = TempDir::new("files-confined").expect("temp");
    let root = t.path().join("project");
    let outside = t.path().join("outside");
    write(&root, "notes/plan.md", "plan\n");
    write(&outside, "secret.txt", "secret\n");

    let inside = confined(&root, "notes/./plan.md", READ_FILE).expect("inside");
    assert_eq!(inside.shown, "notes/plan.md");
    assert!(inside.file.ends_with("project/notes/plan.md"));
    let new = confined(&root, "drafts/new/a.md", WRITE_FILE).expect("new");
    assert_eq!(new.shown, "drafts/new/a.md");
    assert!(new.file.ends_with("project/drafts/new/a.md"));

    for (path, said) in [
        ("../outside/secret.txt", "\"..\" is not allowed"),
        ("notes/../../outside/secret.txt", "\"..\" is not allowed"),
        ("/etc/hosts", "not an absolute path"),
        ("~/secret.txt", "not a home folder's"),
    ] {
        let told = why(confined(&root, path, READ_FILE).expect_err(path));
        assert!(told.contains(said), "{path}: {told}");
    }
    let absolute = outside.join("secret.txt");
    let told = why(confined(&root, &absolute.to_string_lossy(), READ_FILE).expect_err("absolute"));
    assert!(told.contains("not an absolute path"), "{told}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside, root.join("out")).expect("link to a folder outside");
        symlink(outside.join("secret.txt"), root.join("leak.txt")).expect("link to a file outside");
        symlink(root.join("notes"), root.join("also")).expect("link inside");
        symlink(root.join("nowhere"), root.join("dangling")).expect("dangling");
        for path in ["out/secret.txt", "out/new.txt", "leak.txt", "dangling"] {
            let told = why(confined(&root, path, WRITE_FILE).expect_err(path));
            assert_eq!(
                told, "write_file: path follows a link out of the project's folder.",
                "{path}"
            );
        }
        let through = confined(&root, "also/plan.md", READ_FILE).expect("a link that stays inside");
        assert!(through.file.ends_with("project/notes/plan.md"));
        // The tools refuse the same paths: nothing outside is read, and nothing is written there.
        let read = read_file(&root, &call(READ_FILE, json!({"path": "leak.txt"})));
        assert!(read.is_err(), "{read:?}");
        let planned = plan_write(
            &root,
            &call(WRITE_FILE, json!({"path": "out/new.txt", "content": "x"})),
        );
        assert!(planned.is_err(), "{planned:?}");
        assert!(!outside.join("new.txt").exists());
    }
}

/// S338: asked for whole, `read_file` gives a file's text in one reply exactly as it is, so a change
/// to it starts from all of it; a file too long for that is said so and read a page at a time.
#[test]
fn read_file_gives_a_file_whole_as_it_is_and_says_when_one_is_too_long_for_that() {
    let t = TempDir::new("files-whole").expect("temp");
    let root = t.path();
    let page: String = (1..=45)
        .map(|i| format!("| M-{i:03} | A meeting | {{braces}} kept |\n"))
        .collect();
    write(root, "wiki/Meeting-Notes.md", &page);
    let whole = read_file(
        root,
        &call(
            READ_FILE,
            json!({"path": "wiki/Meeting-Notes.md", "whole": true}),
        ),
    )
    .expect("read")
    .text;
    // As every tool's output is kept: a brace doubled, to be shown as one.
    assert_eq!(
        whole,
        format!(
            "wiki/Meeting-Notes.md, the whole file, 45 lines, between the two marks:\n<<<\n{}\n>>>",
            page.replace('{', "{{").replace('}', "}}")
        )
    );
    // Not asked for whole, it is paged as before.
    let paged = read_file(
        root,
        &call(READ_FILE, json!({"path": "wiki/Meeting-Notes.md"})),
    )
    .expect("read")
    .text;
    assert!(
        paged.starts_with("wiki/Meeting-Notes.md, lines 1–20 of 45:\n1: | M-001 |"),
        "{paged}"
    );
    // One longer than a whole reading shows is said so, with what to do.
    write(root, "long.md", &"x".repeat(WHOLE_FILE_CHARS + 1));
    let too_long = read_file(
        root,
        &call(READ_FILE, json!({"path": "long.md", "whole": true})),
    )
    .expect("read")
    .text;
    assert_eq!(
        too_long,
        "long.md is 60001 characters, more than the 60000 shown whole; read it a page at a time."
    );
    write(root, "empty.md", "");
    let empty = read_file(
        root,
        &call(READ_FILE, json!({"path": "empty.md", "whole": true})),
    )
    .expect("read")
    .text;
    assert_eq!(empty, "empty.md is empty.");
}

/// `read_file` shows a file's text 20 lines a page, each line after its number, with braces kept
/// literal; a folder's entries; and says in words when there is nothing to show.
#[test]
fn read_file_pages_a_files_text_and_lists_a_folder() {
    let t = TempDir::new("files-read").expect("temp");
    let root = t.path();
    let long: String = (1..=45).map(|i| format!("Line {i}.\n")).collect();
    write(root, "long.md", &long);
    write(root, "notes/braces.txt", "fn main() { }\n");
    std::fs::write(root.join("blob.bin"), [0xff, 0xfe, 0x00]).expect("blob");

    let read = |args: Value| read_file(root, &call(READ_FILE, args)).expect("read");
    let first = read(json!({"path": "long.md"}));
    assert!(
        first
            .text
            .starts_with("long.md, lines 1–20 of 45:\n1: Line 1.\n"),
        "{}",
        first.text
    );
    assert!(
        first
            .text
            .ends_with("Page 1 of 3; ask for page 2 for more.")
    );
    assert!(first.shown.is_empty(), "nothing it shows can be cited");
    let last = read(json!({"path": "long.md", "page": 3}));
    assert!(
        last.text
            .starts_with("long.md, lines 41–45 of 45:\n41: Line 41.")
    );
    assert!(last.text.ends_with("45: Line 45."), "{}", last.text);
    assert_eq!(
        read(json!({"path": "long.md", "page": 4})).text,
        "long.md has 3 pages here; page 4 is past its end."
    );
    assert_eq!(
        read(json!({"path": "notes/braces.txt"})).text,
        "notes/braces.txt, lines 1–1 of 1:\n1: fn main() {{ }}"
    );
    assert_eq!(
        read(json!({"path": "."})).text,
        "the project's folder (a folder), entries 1–3 of 3:\nblob.bin\nlong.md\nnotes/"
    );
    assert!(
        read(json!({"path": "missing.md"}))
            .text
            .starts_with("No file at \"missing.md\" in the project's folder")
    );
    assert!(
        read(json!({"path": "blob.bin"}))
            .text
            .starts_with("blob.bin is not text (3 bytes)")
    );
    // An argument the tool does not take is the model's to correct.
    let told = why(read_file(
        root,
        &call(READ_FILE, json!({"path": "long.md", "lines": 5})),
    )
    .expect_err("closed arguments"));
    assert_eq!(told, "read_file: lines is not an argument.");
}

/// A write is class (b) to create a file or to change one of the agent's own, and class (c) to
/// overwrite any other file that is there, the person's, and to delete any file that is there.
#[test]
fn write_file_is_raised_to_class_c_for_a_file_of_the_persons() {
    let t = TempDir::new("files-class").expect("temp");
    let root = t.path();
    write(root, "theirs.md", "The person's words.\n");
    let plan = |args: Value| plan_write(root, &call(WRITE_FILE, args)).expect("planned");

    let create = plan(json!({"path": "new.md", "content": "New.\n"}));
    assert_eq!(create.class(false), ApprovalClass::B);
    assert_eq!(create.before_hash(), None);

    let overwrite = plan(json!({"path": "theirs.md", "content": "Replaced.\n"}));
    assert_eq!(overwrite.class(false), ApprovalClass::C);
    assert_eq!(overwrite.does(), "overwrites");
    let delete = plan(json!({"path": "theirs.md", "delete": true}));
    assert_eq!(delete.class(false), ApprovalClass::C);
    assert_eq!(delete.does(), "deletes");
    assert_eq!(delete.after_hash(), None);

    // A file the caller says is the agent's own (one it created, as its writes left it) is class (b)
    // to change, with no ask needed when someone is present; deleting it is class (c) all the same (S190).
    assert_eq!(overwrite.class(true), ApprovalClass::B);
    assert!(overwrite.changes_own(true) && !overwrite.changes_own(false));
    assert_eq!(delete.class(true), ApprovalClass::C);
    assert!(delete.deletes() && !delete.changes_own(true));
    assert!(!create.deletes() && !create.changes_own(true));
    // Planning wrote nothing.
    assert_eq!(
        std::fs::read_to_string(root.join("theirs.md")).expect("theirs"),
        "The person's words.\n"
    );
    assert!(!root.join("new.md").exists());
}

/// A call the tool cannot take is the model's to correct, before anything is asked or written.
#[test]
fn a_write_the_tool_cannot_take_is_corrected() {
    let t = TempDir::new("files-bad").expect("temp");
    let root = t.path();
    write(root, "notes/plan.md", "plan\n");
    let told = |args: Value| why(plan_write(root, &call(WRITE_FILE, args)).expect_err("refused"));
    assert_eq!(
        told(json!({"path": "a.md"})),
        "write_file: give the file's whole text as content, or delete as true."
    );
    assert_eq!(
        told(json!({"path": "a.md", "content": "x", "delete": true})),
        "write_file: give content or delete, not both."
    );
    assert_eq!(
        told(json!({"path": "a.md", "delete": true})),
        "write_file: there is no file at a.md to delete."
    );
    assert_eq!(
        told(json!({"path": "notes", "content": "x"})),
        "write_file: notes is a folder, not a file."
    );
    assert_eq!(
        told(json!({"path": ".", "content": "x"})),
        "write_file: path must name a file, not the project's folder."
    );
    assert_eq!(
        told(json!({"path": "a.md", "content": "x", "mode": "append"})),
        "write_file: mode is not an argument."
    );
}

/// A planned write carries the SHA-256 of the file before and after and a unified diff; applying it
/// writes exactly that, making the folders it needs, and a delete removes the file.
#[test]
fn a_write_carries_its_hashes_and_a_diff_and_writes_exactly_that() {
    let t = TempDir::new("files-write").expect("temp");
    let root = t.path();
    write(root, "plan.md", "one\ntwo\nthree\n");
    let plan = |args: Value| plan_write(root, &call(WRITE_FILE, args)).expect("planned");

    let change = plan(json!({"path": "plan.md", "content": "one\n2\nthree\n"}));
    // SHA-256 of "one\ntwo\nthree\n" and of "one\n2\nthree\n".
    assert_eq!(
        change.before_hash().as_deref(),
        Some(content_hash(b"one\ntwo\nthree\n").as_str())
    );
    assert_eq!(
        content_hash(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        change.after_hash().as_deref(),
        Some(content_hash(b"one\n2\nthree\n").as_str())
    );
    assert_eq!(
        change.diff(),
        "--- a/plan.md\n+++ b/plan.md\n@@ -1,3 +1,3 @@\n one\n-two\n+2\n three\n"
    );
    assert!(change.changes());
    change.apply().expect("written");
    assert_eq!(
        std::fs::read_to_string(root.join("plan.md")).expect("plan"),
        "one\n2\nthree\n"
    );
    assert_eq!(
        change.output().text,
        "Changed plan.md (3 lines before, 3 lines now)."
    );
    assert!(
        !root.join("plan.md.writing").exists(),
        "nothing left beside it"
    );

    let create = plan(json!({"path": "drafts/new/a.md", "content": "alpha\nbeta"}));
    assert_eq!(
        create.diff(),
        "--- /dev/null\n+++ b/drafts/new/a.md\n@@ -0,0 +1,2 @@\n+alpha\n+beta\n\\ No newline at end of file\n"
    );
    create.apply().expect("created");
    assert_eq!(
        std::fs::read_to_string(root.join("drafts/new/a.md")).expect("a"),
        "alpha\nbeta"
    );
    assert_eq!(create.output().text, "Created drafts/new/a.md (2 lines).");

    let same = plan(json!({"path": "plan.md", "content": "one\n2\nthree\n"}));
    assert!(!same.changes());
    assert_eq!(same.diff(), "");
    assert_eq!(
        same.output().text,
        "plan.md already holds exactly that text; nothing was written."
    );

    let delete = plan(json!({"path": "plan.md", "delete": true}));
    assert_eq!(
        delete.diff(),
        "--- a/plan.md\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-one\n-2\n-three\n"
    );
    delete.apply().expect("deleted");
    assert!(!root.join("plan.md").exists());
    assert_eq!(delete.output().text, "Deleted plan.md.");
}

/// The diff is `diff -u`'s: three lines around each change, changes far apart in hunks of their own,
/// and a long one cut with what was left out counted.
#[test]
fn the_diff_is_unified_with_three_lines_around_each_change() {
    let before: String = (1..=20).map(|i| format!("line {i}\n")).collect();
    let after = before
        .replace("line 2\n", "line two\n")
        .replace("line 18\n", "");
    let diff = unified_diff(
        Some("f.txt"),
        Some("f.txt"),
        &before,
        &after,
        DIFF_LINES_MAX,
    );
    assert_eq!(
        diff,
        "--- a/f.txt\n+++ b/f.txt\n\
         @@ -1,5 +1,5 @@\n line 1\n-line 2\n+line two\n line 3\n line 4\n line 5\n\
         @@ -15,6 +15,5 @@\n line 15\n line 16\n line 17\n-line 18\n line 19\n line 20\n"
    );
    assert_eq!(unified_diff(Some("f"), Some("f"), "a\n", "a\n", 10), "");
    let cut = unified_diff(Some("f.txt"), Some("f.txt"), &before, "", 6);
    assert_eq!(cut.lines().count(), 7);
    assert!(
        cut.ends_with("line 3\n… and 17 more lines of this diff.\n"),
        "{cut}"
    );
    // A file that is not text is said to have changed, with its sizes.
    let binary = PlannedWrite {
        shown: "blob.bin".into(),
        file: PathBuf::from("blob.bin"),
        before: Some(vec![0xff, 0xfe]),
        after: Some(b"text".to_vec()),
        mode: None,
    };
    assert_eq!(
        binary.diff(),
        "blob.bin is not text: 2 bytes before, 4 after.\n"
    );
}

/// A write over a file keeps the file's permissions: a script that could be run still can be. A new
/// file gets the folder's usual ones.
#[cfg(unix)]
#[test]
fn a_write_over_a_file_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let t = TempDir::new("files-mode").expect("temp");
    let root = t.path();
    write(root, "run.sh", "#!/bin/sh\necho one\n");
    write(root, "locked.md", "read only\n");
    let mode = |rel: &str| {
        std::fs::metadata(root.join(rel))
            .expect("there")
            .permissions()
            .mode()
            & 0o7777
    };
    let set = |rel: &str, bits: u32| {
        std::fs::set_permissions(root.join(rel), std::fs::Permissions::from_mode(bits))
            .expect("set");
    };
    set("run.sh", 0o755);
    set("locked.md", 0o440);
    let plan = |args: Value| plan_write(root, &call(WRITE_FILE, args)).expect("planned");

    let change = plan(json!({"path": "run.sh", "content": "#!/bin/sh\necho two\n"}));
    assert_eq!(change.mode, Some(0o755));
    change.apply().expect("written");
    assert_eq!(
        std::fs::read_to_string(root.join("run.sh")).expect("script"),
        "#!/bin/sh\necho two\n"
    );
    assert_eq!(mode("run.sh"), 0o755, "still a script that can be run");

    let change = plan(json!({"path": "locked.md", "content": "changed\n"}));
    change.apply().expect("written");
    assert_eq!(mode("locked.md"), 0o440);

    let create = plan(json!({"path": "new.md", "content": "new\n"}));
    assert_eq!(create.mode, None, "no file is there");
    create.apply().expect("created");
    assert_eq!(mode("new.md") & 0o111, 0, "a new file is not one to run");

    // Put back with the permissions asked for, as undoing a change does.
    put_file(
        &root.join("run.sh"),
        b"#!/bin/sh\necho one\n",
        Some(0o700),
        "restoring",
    )
    .expect("put");
    assert_eq!(mode("run.sh"), 0o700);
}

/// The copy written beside a file takes a name nothing holds: a file of the person's that has the
/// name it would use is left exactly as it is, and a link there is not followed out of the folder.
#[test]
fn the_copy_written_beside_a_file_replaces_nothing_and_follows_no_link() {
    let t = TempDir::new("files-beside").expect("temp");
    let root = t.path().join("project");
    let outside = t.path().join("outside");
    write(&root, "plan.md", "one\n");
    write(&root, "plan.md.writing", "the person's own file\n");
    write(&outside, "target.txt", "outside\n");
    let plan = |args: Value| plan_write(&root, &call(WRITE_FILE, args)).expect("planned");

    plan(json!({"path": "plan.md", "content": "two\n"}))
        .apply()
        .expect("written");
    assert_eq!(
        std::fs::read_to_string(root.join("plan.md")).expect("plan"),
        "two\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("plan.md.writing")).expect("theirs"),
        "the person's own file\n",
        "the file that had the name is as it was"
    );
    assert!(
        !root.join("plan.md.1.writing").exists(),
        "nothing left over"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(outside.join("target.txt"), root.join("note.md.writing")).expect("link out");
        symlink(outside.join("made.txt"), root.join("note.md.1.writing")).expect("dangling");
        plan(json!({"path": "note.md", "content": "a note\n"}))
            .apply()
            .expect("written");
        assert_eq!(
            std::fs::read_to_string(root.join("note.md")).expect("note"),
            "a note\n"
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("target.txt")).expect("target"),
            "outside\n",
            "nothing was written through the link"
        );
        assert!(!outside.join("made.txt").exists(), "nor made through one");
        for link in ["note.md.writing", "note.md.1.writing"] {
            assert!(
                std::fs::symlink_metadata(root.join(link))
                    .expect("the link")
                    .file_type()
                    .is_symlink(),
                "{link} is still the link it was"
            );
        }
    }

    // The same holds for a file put back: its own name beside the file, never one that is taken.
    write(&root, "plan.md.restoring", "also the person's\n");
    put_file(&root.join("plan.md"), b"one\n", None, "restoring").expect("put back");
    assert_eq!(
        std::fs::read_to_string(root.join("plan.md")).expect("plan"),
        "one\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("plan.md.restoring")).expect("theirs"),
        "also the person's\n"
    );
}

/// S190: a task states the files it will create or change, each inside the project's folder and named
/// once; a deletion cannot be stated. A planned write reads as the change a list would state for it.
#[test]
fn a_list_of_changes_names_each_file_once_inside_the_folder() {
    let t = TempDir::new("files-stated").expect("temp");
    let root = t.path();
    write(root, "theirs.md", "The person's words.\n");
    let state =
        |changes: Value| stated_changes(root, &call(STATE_CHANGES, json!({"changes": changes})));
    assert_eq!(state_changes_tool().class, ApprovalClass::B);
    assert_eq!(
        state(json!([
            {"path": "notes/new.md", "does": "create"},
            {"path": "./theirs.md", "does": "change"}
        ])),
        Ok(vec![
            StatedChange {
                shown: "notes/new.md".into(),
                does: Does::Create
            },
            StatedChange {
                shown: "theirs.md".into(),
                does: Does::Change
            },
        ])
    );
    for (bad, why) in [
        (json!([]), "changes"),
        (
            json!([{"path": "../out.md", "does": "create"}]),
            "must stay inside the project's folder",
        ),
        (json!([{"path": ".", "does": "change"}]), "must name a file"),
        (json!([{"path": "a.md", "does": "delete"}]), "does"),
        (
            json!([{"path": "a.md", "does": "create"}, {"path": "./a.md", "does": "change"}]),
            "a.md is listed twice",
        ),
    ] {
        let told = state(bad.clone()).expect_err("refused").correction();
        assert!(told.contains(why), "{bad}: {told}");
    }

    let plan = |args: Value| plan_write(root, &call(WRITE_FILE, args)).expect("planned");
    assert_eq!(
        plan(json!({"path": "notes/new.md", "content": "New.\n"})).stated(),
        Some(StatedChange {
            shown: "notes/new.md".into(),
            does: Does::Create
        })
    );
    assert_eq!(
        plan(json!({"path": "theirs.md", "content": "Replaced.\n"})).stated(),
        Some(StatedChange {
            shown: "theirs.md".into(),
            does: Does::Change
        })
    );
    assert_eq!(
        plan(json!({"path": "theirs.md", "delete": true})).stated(),
        None
    );
    assert_eq!(
        (Does::Create.key(), Does::Change.key()),
        ("create", "change")
    );
    assert_eq!(
        (Does::Create.done(), Does::Change.done()),
        ("created", "changed")
    );
}

/// S343: a text is never written into a file that is not text, by its name or by what it holds, and
/// such a file is never on a list of changes; deleting one is still planned, to be asked as any deletion.
#[test]
fn a_text_is_never_written_into_a_file_that_is_not_text() {
    let t = TempDir::new("tools-files-not-text").expect("temp");
    let root = t.path();
    std::fs::write(root.join("Note.docx"), [0x50, 0x4b, 0x03, 0x04, 0xff, 0xfe]).expect("docx");
    std::fs::write(root.join("data.bin"), [0xff, 0xfe, 0x00, 0x01]).expect("bytes");
    std::fs::write(root.join("plan.md"), "Plan.\n").expect("text");
    let write = |args: Value| ToolCall {
        id: cc_core::EffectId(1),
        name: WRITE_FILE.into(),
        args,
    };
    let why = |r: Result<PlannedWrite, ToolError>| match r.expect_err("refused") {
        ToolError::BadArguments { why, .. } => why,
        other => panic!("{other:?}"),
    };
    // Over a Word document that is there, into a new one, and by its name in any case.
    for path in [
        "Note.docx",
        "New.DOCX",
        "sums.xlsx",
        "deck.pptx",
        "scan.pdf",
    ] {
        let said = why(plan_write(
            root,
            &write(json!({"path": path, "content": "# Text"})),
        ));
        assert!(said.contains("not a text file"), "{said}");
        assert!(
            said.contains("Give the new text as your reply instead"),
            "{said}"
        );
    }
    // Over a file whose name says nothing and whose bytes are not text.
    let said = why(plan_write(
        root,
        &write(json!({"path": "data.bin", "content": "text"})),
    ));
    assert!(
        said.contains("data.bin is not text, not a text file"),
        "{said}"
    );
    assert_eq!(
        std::fs::read(root.join("Note.docx")).expect("docx"),
        [0x50, 0x4b, 0x03, 0x04, 0xff, 0xfe]
    );
    // A text file is planned as before, and a deletion of the document is still planned.
    assert!(
        plan_write(
            root,
            &write(json!({"path": "plan.md", "content": "New plan.\n"}))
        )
        .is_ok()
    );
    assert!(plan_write(root, &write(json!({"path": "Note.docx", "delete": true}))).is_ok());
    // Never on a list of changes.
    let listed = stated_changes(
        root,
        &ToolCall {
            id: cc_core::EffectId(2),
            name: STATE_CHANGES.into(),
            args: json!({"changes": [{"path": "Note.docx", "does": "change"}]}),
        },
    );
    match listed.expect_err("refused") {
        ToolError::BadArguments { why, .. } => {
            assert!(
                why.contains("Note.docx is a Word document, not a text file"),
                "{why}"
            )
        }
        other => panic!("{other:?}"),
    }
}

/// S346: a file is changed by finding a piece of its text and putting other text in its place. The text
/// is found once, as written or with its spacing read loosely; not found, or found more than once,
/// nothing is planned and the model is told how many times it was found. The rest of the file is as it
/// was, byte for byte.
#[test]
fn a_file_is_changed_by_finding_text_and_replacing_it() {
    let t = TempDir::new("tools-files-change").expect("temp");
    let root = t.path();
    let log = "# Log\n\n| Ref | Decision |\n| --- | --- |\n| D-2 | Open in May. |\n| D-1 | Open in March. |\n\nTwo  lines\nof prose here.\n";
    std::fs::write(root.join("log.md"), log).expect("log");
    std::fs::write(root.join("Note.docx"), [0x50, 0x4b, 0x03, 0x04]).expect("docx");
    std::fs::write(root.join("data.bin"), [0xff, 0xfe, 0x00]).expect("bytes");
    let change = |path: &str, find: &str, replace: &str| ToolCall {
        id: cc_core::EffectId(1),
        name: CHANGE_FILE.into(),
        args: json!({"path": path, "find": find, "replace": replace}),
    };
    let after =
        |p: &PlannedWrite| String::from_utf8(p.after.clone().expect("a text")).expect("utf8");
    let why = |r: Result<PlannedWrite, ToolError>| match r.expect_err("refused") {
        ToolError::BadArguments { why, .. } => why,
        other => panic!("{other:?}"),
    };

    // A row added above another: found once as written, and nothing else moves.
    let row = plan_change(
        root,
        &change(
            "log.md",
            "| D-2 | Open in May. |",
            "| D-3 | Open in June. |\n| D-2 | Open in May. |",
        ),
    )
    .expect("planned");
    assert_eq!(
        after(&row),
        log.replace(
            "| D-2 | Open in May. |",
            "| D-3 | Open in June. |\n| D-2 | Open in May. |"
        )
    );
    assert!(row.changes());
    // It is a change to a file that is there, as a list of changes states one.
    assert_eq!(
        row.stated(),
        Some(StatedChange {
            shown: "log.md".into(),
            does: Does::Change
        })
    );
    // The same call through the one door for both tools that write a file.
    assert_eq!(
        plan_file_write(root, &change("log.md", "Open in March.", "Open in April."))
            .map(|p| after(&p)),
        Ok(log.replace("Open in March.", "Open in April."))
    );
    assert!(writes_a_file(CHANGE_FILE) && writes_a_file(WRITE_FILE) && !writes_a_file(READ_FILE));

    // Spacing and line ends given differently from the file's are read loosely, and the file keeps its own.
    let loose = plan_change(
        root,
        &change(
            "log.md",
            "Two lines of prose here.",
            " Two lines of verse here. ",
        ),
    )
    .expect("planned");
    assert_eq!(
        after(&loose),
        log.replace("Two  lines\nof prose here.", "Two lines of verse here.")
    );

    // Read loosely, the words start where a word starts: "in fog" is not the end of "within  fog".
    std::fs::write(
        root.join("fog.md"),
        "Lights fail within  fog. Ships wait in\nfog.\n",
    )
    .expect("fog");
    let word = plan_change(root, &change("fog.md", "in fog", "in thick fog")).expect("planned");
    assert_eq!(
        after(&word),
        "Lights fail within  fog. Ships wait in thick fog.\n"
    );

    // Text taken out; and a change that changes nothing writes nothing.
    let out =
        plan_change(root, &change("log.md", "| D-1 | Open in March. |\n", "")).expect("planned");
    assert_eq!(after(&out), log.replace("| D-1 | Open in March. |\n", ""));
    let same =
        plan_change(root, &change("log.md", "Open in May.", "Open in May.")).expect("planned");
    assert!(!same.changes());

    // Not found, and found more than once: nothing planned, and how many times is said.
    let none = why(plan_change(root, &change("log.md", "Open in July.", "x")));
    assert!(none.contains("is not in log.md as you gave it"), "{none}");
    assert!(
        none.contains("Read the file again with read_file"),
        "{none}"
    );
    let many = why(plan_change(root, &change("log.md", "Open in", "Opens in")));
    assert!(many.contains("is in log.md 2 times"), "{many}");
    let rows = why(plan_change(root, &change("log.md", "Open  in", "x")));
    assert!(rows.contains("is in log.md 2 times"), "{rows}");

    // No file there, a file that is not text, a path that leaves the folder, nothing to find.
    assert!(
        why(plan_change(root, &change("new.md", "a", "b"))).contains("there is no file at new.md")
    );
    assert!(why(plan_change(root, &change("Note.docx", "a", "b"))).contains(NOT_A_TEXT_FILE));
    assert!(why(plan_change(root, &change("data.bin", "a", "b"))).contains(NOT_A_TEXT_FILE));
    assert!(plan_change(root, &change("../log.md", "a", "b")).is_err());
    assert!(
        why(plan_change(root, &change("log.md", "  \n", "b"))).contains("find must hold the words")
    );
    assert_eq!(
        std::fs::read_to_string(root.join("log.md")).expect("log"),
        log
    );

    // Applied, the file holds exactly the planned text.
    row.apply().expect("written");
    assert_eq!(
        std::fs::read_to_string(root.join("log.md")).expect("log"),
        after(&row)
    );
}
