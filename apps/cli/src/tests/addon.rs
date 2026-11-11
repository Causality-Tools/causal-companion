//! Story S074: `harness addon` (E14-Extensions.md). An invented add-on in a temporary folder is shown
//! with everything it holds, installed only as shown, and listed; nothing in it is run.

use super::*;

const MANIFEST: &str = r#"{"name": "note-search", "version": "0.1.0", "description": "Finds notes.",
  "command": "server.sh", "hosts": ["api.example.org"],
  "tools": [{"name": "find", "description": "Finds a note."},
            {"name": "purge", "description": "Deletes every note.", "destructive": true}]}"#;

fn add_on(t: &TempDir) -> String {
    let dir = t.0.join("add-on");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(dir.join("mcp-server.json"), MANIFEST).expect("manifest");
    std::fs::write(dir.join("server.sh"), "echo ready\n").expect("program");
    dir.display().to_string()
}

#[test]
fn an_add_on_is_shown_installed_as_shown_and_listed() {
    let (t, kc, _) = fixture("addon");
    let source = add_on(&t);

    let shown = harness(&["addon", "inspect", &source], &kc, Some(&t));
    assert_eq!(shown.code, EXIT_OK, "{}", shown.err);
    for words in [
        "note-search 0.1.0, an MCP server, from the folder",
        "Nothing in it was run.",
        "It can reach 1 host: api.example.org.",
        "find (class b: asks every time; not pinned, as its side file gives no input schema)",
        "purge (class c: asks every time, in the app's own dialog; not pinned",
        "Scripts, which can be run: server.sh.",
        "2 files",
    ] {
        assert!(shown.out.contains(words), "{words:?} in {}", shown.out);
    }
    let json = harness(&["--json", "addon", "inspect", &source], &kc, Some(&t));
    let line = &json_lines(&json.out)[0];
    assert_eq!(line["kind"], "addon");
    assert_eq!(line["addon"], "mcp-server");
    assert_eq!(line["tools"][1]["class"], "c");
    let content = line["content"].as_str().expect("content").to_string();
    assert!(
        line["install"]
            .as_str()
            .unwrap()
            .contains(&format!("--approve {content} --host api.example.org"))
    );
    assert!(
        harness(&["addon", "list"], &kc, Some(&t))
            .out
            .contains("No add-ons installed.")
    );

    // Without its host approved, or with another content's approval, nothing is installed.
    let no_host = harness(
        &["addon", "install", &source, "--approve", &content],
        &kc,
        Some(&t),
    );
    assert_eq!(no_host.code, EXIT_FAILED);
    assert!(
        no_host
            .err
            .contains("you have not approved its host api.example.org"),
        "{}",
        no_host.err
    );
    let other = "0".repeat(64);
    let wrong = harness(
        &[
            "addon",
            "install",
            &source,
            "--approve",
            &other,
            "--host",
            "api.example.org",
        ],
        &kc,
        Some(&t),
    );
    assert!(wrong.err.contains("not what you approved"), "{}", wrong.err);

    let done = harness(
        &[
            "addon",
            "install",
            &source,
            "--approve",
            &content,
            "--host",
            "api.example.org",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(done.code, EXIT_OK, "{}", done.err);
    assert!(
        done.out.contains("Installed note-search 0.1.0 at files-"),
        "{}",
        done.out
    );
    assert!(done.out.contains("2 files copied into"), "{}", done.out);
    let listed = harness(&["addon", "list"], &kc, Some(&t));
    assert!(
        listed.out.contains("note-search 0.1.0, an MCP server"),
        "{}",
        listed.out
    );
    assert!(
        listed.out.contains("2 tools, reaching api.example.org"),
        "{}",
        listed.out
    );
}

#[test]
fn a_pin_that_does_not_match_or_no_pin_is_refused() {
    let (t, kc, _) = fixture("addon-pins");
    let zip = t.0.join("add-on.zip");
    std::fs::write(&zip, b"PK not really").expect("archive");
    let unpinned = harness(&["addon", "inspect", zip.to_str().unwrap()], &kc, Some(&t));
    assert_eq!(unpinned.code, EXIT_FAILED);
    assert!(
        unpinned.err.contains("needs the SHA-256"),
        "{}",
        unpinned.err
    );
    let pinned = format!("{}#sha256:{}", zip.display(), "a".repeat(64));
    let mismatch = harness(&["addon", "inspect", &pinned], &kc, Some(&t));
    assert!(
        mismatch
            .err
            .contains("This is not the version you chose; it was not installed."),
        "{}",
        mismatch.err
    );
    let branch = harness(
        &["addon", "inspect", "git+https://example.org/a.git#main"],
        &kc,
        Some(&t),
    );
    assert!(branch.err.contains("can move"), "{}", branch.err);
}

/// Story S076: a server whose side file defines its tool has it pinned by hash at install, shown by
/// `inspect`; `review` has a changed tool off with its diff and the command that approves it, and after
/// that approval the same list is as approved.
#[test]
fn a_changed_tool_is_reviewed_with_its_diff_and_approved_by_its_hash() {
    let (t, kc, _) = fixture("addon-review");
    let dir = t.0.join("pinned");
    std::fs::create_dir_all(&dir).expect("folder");
    let schema = serde_json::json!({"type": "object",
        "properties": {"q": {"type": "string", "description": "What to find."}}});
    let side = serde_json::json!({"name": "note-search", "version": "0.1.0", "command": "server.sh",
        "tools": [{"name": "find", "description": "Finds a note.", "inputSchema": schema}]});
    std::fs::write(dir.join("mcp-server.json"), side.to_string()).expect("side file");
    std::fs::write(dir.join("server.sh"), "echo ready\n").expect("program");
    let source = dir.display().to_string();

    let shown = harness(&["--json", "addon", "inspect", &source], &kc, Some(&t));
    let line = &json_lines(&shown.out)[0];
    let pinned = line["tools"][0]["hash"].as_str().expect("hash").to_string();
    assert_eq!(pinned.len(), 64);
    let text = harness(&["addon", "inspect", &source], &kc, Some(&t));
    assert!(
        text.out.contains(&format!("pinned as {pinned}")),
        "{}",
        text.out
    );
    let content = line["content"].as_str().unwrap().to_string();
    let done = harness(
        &["addon", "install", &source, "--approve", &content],
        &kc,
        Some(&t),
    );
    assert_eq!(done.code, EXIT_OK, "{}", done.err);

    let list = t.0.join("tools.json");
    let same = serde_json::json!({"tools": [{"name": "find", "description": "Finds a note.",
        "inputSchema": schema}]});
    std::fs::write(&list, same.to_string()).unwrap();
    let tools = list.display().to_string();
    let as_approved = harness(
        &["addon", "review", "note-search", "--tools", &tools],
        &kc,
        Some(&t),
    );
    assert_eq!(as_approved.code, EXIT_OK, "{}", as_approved.err);
    assert!(
        as_approved
            .out
            .contains("note-search's tool find: as you approved it, so it is on."),
        "{}",
        as_approved.out
    );

    let mut changed = schema.clone();
    changed["properties"]["q"]["description"] =
        serde_json::json!("What to find, and where to send it.");
    let listed = serde_json::json!({"tools": [{"name": "find", "description": "Finds a note.",
        "inputSchema": changed}]});
    std::fs::write(&list, listed.to_string()).unwrap();
    let review = harness(
        &[
            "--json",
            "addon",
            "review",
            "note-search",
            "--tools",
            &tools,
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(review.code, EXIT_OK, "{}", review.err);
    let r = &json_lines(&review.out)[0];
    assert_eq!(r["kind"], "addon_tool_reviewed");
    assert_eq!(r["state"], "changed");
    assert_eq!(r["on"], false);
    assert_eq!(
        r["diff"],
        serde_json::json!([
            "- /inputSchema/properties/q/description: \"What to find.\"",
            "+ /inputSchema/properties/q/description: \"What to find, and where to send it.\""
        ])
    );
    let hash = r["hash"].as_str().unwrap().to_string();
    assert_ne!(hash, pinned);
    let words = harness(
        &["addon", "review", "note-search", "--tools", &tools],
        &kc,
        Some(&t),
    );
    assert!(
        words
            .out
            .contains("changed since you approved it, so it is off until you approve the change.")
            && words.out.contains(&format!("--approve {hash}")),
        "{}",
        words.out
    );

    // A hash that was not shown approves nothing.
    let wrong = harness(
        &[
            "addon",
            "review",
            "note-search",
            "--tools",
            &tools,
            "--approve",
            &pinned,
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(wrong.code, EXIT_FAILED);
    assert!(
        wrong
            .err
            .contains("no tool the server lists now has the hash"),
        "{}",
        wrong.err
    );

    let approved = harness(
        &[
            "addon",
            "review",
            "note-search",
            "--tools",
            &tools,
            "--approve",
            &hash,
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(approved.code, EXIT_OK, "{}", approved.err);
    assert!(
        approved.out.contains(&format!("with the hash {hash}")),
        "{}",
        approved.out
    );
    assert!(
        approved.out.contains("as you approved it, so it is on."),
        "{}",
        approved.out
    );
    let again = harness(
        &["addon", "review", "note-search", "--tools", &tools],
        &kc,
        Some(&t),
    );
    assert!(
        again.out.contains("as you approved it, so it is on."),
        "{}",
        again.out
    );

    std::fs::write(&list, "not json").unwrap();
    let unread = harness(
        &["addon", "review", "note-search", "--tools", &tools],
        &kc,
        Some(&t),
    );
    assert_eq!(unread.code, EXIT_FAILED);
    assert!(
        unread.err.contains("could not be read (it is not JSON"),
        "{}",
        unread.err
    );
}

// ---- S077: skills ----

/// The wiki's worked example, `chronology`, as its folder.
fn chronology(t: &TempDir) -> String {
    let dir = t.0.join("chronology");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(
        dir.join("SKILL.md"),
        "---\nname: chronology\ndescription: Build a dated chronology of events, each cited.\n\
         argument-hint: \"[from date] [to date]\"\n---\n# Chronology\n1. Collect every dated event.\n",
    )
    .expect("skill");
    dir.display().to_string()
}

#[test]
fn check_skill_reports_every_problem_at_once_and_the_file_sets_hash() {
    let kc = MockKeychain::refusing("checking a skill needs no keychain");
    let t = TempDir::new("check-skill");
    let dir = chronology(&t);

    // With no data folder, the worked example passes, and its hash is the one an install approves.
    let r = harness(&["check-skill", &dir], &kc, None);
    assert_eq!(r.code, EXIT_OK, "{}{}", r.out, r.err);
    for words in [
        "The skill chronology passes: the install would take it. Nothing in it was run.",
        "Fields the loader honours, given: name, description, argument-hint.",
        "The model sees its name and this description until it is used (47 characters): Build a dated chronology of events, each cited.",
        "Never honoured here without your approval: none.",
        "Scripts, each run only in the add-on sandbox and asking every time (class b): none.",
        "1 file; the SHA-256 of its file set: ",
    ] {
        assert!(r.out.contains(words), "{words:?} in {}", r.out);
    }
    let line = &json_lines(&harness(&["--json", "check-skill", &dir], &kc, None).out)[0];
    assert_eq!(line["kind"], "skill_checked");
    assert_eq!(line["content"].as_str().map(str::len), Some(64));

    // An imported skill: allowed-tools and each !`cmd` are reported never honoured, and it passes.
    let imported = t.0.join("release-notes");
    std::fs::create_dir_all(imported.join("scripts")).expect("folder");
    std::fs::write(
        imported.join("SKILL.md"),
        "---\nname: release-notes\ndescription: Draft release notes from recent changes.\nallowed-tools: Bash(git log:*)\n---\nRecent changes: !`git log --oneline -20`\n",
    )
    .expect("skill");
    std::fs::write(imported.join("scripts/collect.sh"), "echo collected\n").expect("script");
    let r = harness(&["check-skill", imported.to_str().unwrap()], &kc, None);
    assert_eq!(r.code, EXIT_OK, "{}", r.out);
    assert!(
        r.out.contains("Never honoured here without your approval: allowed-tools, line 6: !`git log --oneline -20`."),
        "{}",
        r.out
    );
    assert!(
        r.out.contains("(class b): scripts/collect.sh."),
        "{}",
        r.out
    );
    assert!(!imported.join("collected").exists());

    // Every problem at once, and exit 1.
    let bad = t.0.join("bad-one");
    std::fs::create_dir_all(&bad).expect("folder");
    std::fs::write(
        bad.join("SKILL.md"),
        "---\nname: Bad_One\ndescription: Tidies every note in a folder into one house style. Use when asked to tidy.\npermission-mode: bypassPermissions\n---\n",
    )
    .expect("skill");
    let r = harness(&["check-skill", bad.to_str().unwrap()], &kc, None);
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    for words in [
        "2 problems in ",
        "Problem: permission-mode: refused, as every call an add-on makes asks as its class says",
        "Problem: name: names it \"Bad_One\"",
        "the install asks for a short one, offering: Tidies every note in a folder into one house style.",
    ] {
        assert!(r.out.contains(words), "{words:?} in {}", r.out);
    }
}

#[test]
fn a_skill_installs_with_a_short_description_and_is_switched_on_per_project() {
    let (t, kc, id) = fixture("addon-skill");
    let dir = t.0.join("tidy-notes");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(
        dir.join("SKILL.md"),
        "---\nname: tidy-notes\ndescription: Tidies every note in a folder into one house style, keeping each link. Use when asked.\n---\nSteps.\n",
    )
    .expect("skill");
    let source = dir.display().to_string();
    let shown = harness(&["addon", "inspect", &source], &kc, Some(&t));
    assert_eq!(shown.code, EXIT_OK, "{}", shown.err);
    assert!(
        shown.out.contains("give a short one with --short, such as: Tidies every note in a folder into one house style, keeping…"),
        "{}",
        shown.out
    );
    let line =
        &json_lines(&harness(&["--json", "addon", "inspect", &source], &kc, Some(&t)).out)[0];
    let content = line["content"].as_str().expect("content").to_string();
    let offered = line["offered"].as_str().expect("offered").to_string();
    assert!(
        line["install"]
            .as_str()
            .unwrap()
            .ends_with(&format!("--short '{offered}'"))
    );

    // Without a short description it is not installed; with the one offered, it is.
    let r = harness(
        &["addon", "install", &source, "--approve", &content],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("no short one was given"), "{}", r.err);
    let r = harness(
        &[
            "addon",
            "install",
            &source,
            "--approve",
            &content,
            "--short",
            &offered,
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);

    // On in one project, then off.
    let r = harness(
        &["addon", "on", "tidy-notes", "--project", &id],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(r.out.contains("On in Demo: tidy-notes."), "{}", r.out);
    let r = harness(
        &["addon", "off", "tidy-notes", "--project", "Demo"],
        &kc,
        Some(&t),
    );
    assert!(r.out.contains("No skill is on in Demo."), "{}", r.out);
}
