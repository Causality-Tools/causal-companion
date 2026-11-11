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
        "find (class b: asks every time)",
        "purge (class c: asks every time, in the app's own dialog)",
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
