//! The profile's rules, and a confined child (this test binary started again) refused everything the model
//! worker's policy refuses. The network is tried through a Unix socket this test listens on: only
//! `cc-egress` may open a network socket, even in a test, and Seatbelt's `network*` rule refuses an
//! outbound connection of either kind.

use super::*;
use std::io::ErrorKind;
use std::process::Command;

/// Names the folder the confined child works in; unset, the child's test does nothing.
const CHILD: &str = "CC_SANDBOX_TEST_CONFINED_CHILD";

#[test]
fn the_profile_refuses_the_network_and_writes_and_reads_only_the_models() {
    let p = model_worker_profile(
        Path::new("/d/models"),
        &[PathBuf::from("/home"), PathBuf::from("/d")],
    );
    assert!(p.starts_with("(version 1)\n"), "{p}");
    assert!(p.contains("(deny network*)"), "{p}");
    assert!(!p.contains("(allow network"), "{p}");
    assert!(p.contains("(deny file-write*)"), "{p}");
    assert!(p.contains("(deny process-exec*)"), "{p}");
    // The data folder is refused before the models inside it are allowed: the last rule to match wins.
    let refused = p
        .find(r#"(deny file-read* (subpath "/d"))"#)
        .expect("refused");
    let allowed = p
        .find(r#"(allow file-read* (subpath "/d/models"))"#)
        .expect("allowed");
    assert!(refused < allowed, "{p}");
    assert!(p.contains(r#"(deny file-read* (subpath "/home"))"#), "{p}");
    assert!(
        p.contains(r#"(allow file-read-metadata (literal "/d"))"#),
        "{p}"
    );
}

#[test]
fn a_quote_in_a_path_cannot_end_the_profiles_string() {
    let p = model_worker_profile(Path::new("/d/a\"b\\c"), &[]);
    assert!(p.contains(r#"(subpath "/d/a\"b\\c")"#), "{p}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_confined_worker_reads_its_models_and_nothing_else_writes_nothing_and_reaches_nothing() {
    use std::os::unix::net::UnixListener;
    let root = std::env::temp_dir().join(format!("cc-sandbox-confined-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("data/models")).expect("folders");
    std::fs::write(root.join("data/models/model.bin"), "weights").expect("model");
    std::fs::write(root.join("data/person.db"), "private").expect("data");
    let listener = UnixListener::bind(root.join("s")).expect("listening");
    let out = Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", "confine::tests::confined_child", "--nocapture"])
        .env(CHILD, &root)
        .output()
        .expect("the child ran");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains("1 passed"),
        "the child's test did not run: {said}"
    );
    assert!(!root.join("data/models/written").exists() && !root.join("written").exists());
    drop(listener);
    let _ = std::fs::remove_dir_all(&root);
}

/// The confined child: does nothing unless [`CHILD`] names its folder.
#[test]
fn confined_child() {
    use std::os::unix::net::UnixStream;
    let Some(root) = std::env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    let data = root.join("data");
    let models = data.join("models");
    // Before the sandbox the socket answers, so its refusal below is the sandbox's.
    drop(UnixStream::connect(root.join("s")).expect("connects before the sandbox"));
    confine_model_worker(&models, Some(&data)).expect("confined");
    let refused = |what: &str, r: std::io::Result<()>| {
        assert_eq!(
            r.map_err(|e| e.kind()),
            Err(ErrorKind::PermissionDenied),
            "{what} was not refused"
        );
    };
    assert_eq!(
        std::fs::read_to_string(models.join("model.bin")).expect("the model file is read"),
        "weights"
    );
    refused(
        "reading the data folder",
        std::fs::read(data.join("person.db")).map(drop),
    );
    if let Some(home) = std::env::home_dir() {
        refused("listing the home folder", std::fs::read_dir(home).map(drop));
    }
    refused(
        "writing beside the models",
        std::fs::write(models.join("written"), "x"),
    );
    refused("writing outside", std::fs::write(root.join("written"), "x"));
    refused(
        "an outbound connection",
        UnixStream::connect(root.join("s")).map(drop),
    );
    assert!(
        Command::new("/usr/bin/true")
            .status()
            .map_or(true, |s| !s.success()),
        "a process was started"
    );
}
