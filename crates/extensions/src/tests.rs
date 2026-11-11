//! Story S074, install from a pinned source (E14-Extensions.md): invented add-ons in temporary folders,
//! and an archive downloaded from a stub on this machine standing in for a public host.

use crate::*;
use cc_approvals::ApprovalClass;
use cc_catalogue::Catalogued;
use cc_egress::testing::StubServer;
use cc_egress::{EgressConfig, Gateway, Mode, OutboundLog};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

pub(crate) fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cc-extensions-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp folder");
    dir
}

pub(crate) fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

const MANIFEST: &str = r#"{
  "name": "weather-lookup",
  "version": "1.2.0",
  "description": "Looks up a forecast.",
  "command": "bin/server",
  "args": ["--stdio"],
  "hosts": ["api.example.org", "files.example.net:8443"],
  "tools": [
    {"name": "forecast", "description": "A day's forecast."},
    {"name": "forget", "description": "Clears what it kept.", "destructive": true}
  ]
}"#;

/// An invented MCP server: its manifest, its program, a helper script and a read-me.
pub(crate) fn server(root: &Path) -> PathBuf {
    let dir = root.join("server");
    write(&dir, MCP_MANIFEST, MANIFEST);
    write(&dir, "bin/server", "#!/bin/sh\necho ready\n");
    write(&dir, "lib/helper.py", "print('help')\n");
    write(&dir, "README.md", "An invented server.\n");
    dir
}

/// An invented skill with a script and a reference page, in a folder named as the skill is.
pub(crate) fn skill(root: &Path, front: &str) -> PathBuf {
    let dir = root.join("tidy-notes");
    write(
        &dir,
        SKILL_FILE,
        &format!("---\n{front}---\n# Tidy notes\nSteps.\n"),
    );
    write(&dir, "scripts/tidy.sh", "echo tidy\n");
    write(&dir, "reference.md", "More.\n");
    dir
}

const SKILL_FRONT: &str = "name: tidy-notes\ndescription: Tidies a folder of notes.\nlicense: MIT\nallowed-tools: [Read]\n";

fn zip_of(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in entries {
        z.start_file(*name, SimpleFileOptions::default().unix_permissions(0o644))
            .unwrap();
        z.write_all(text.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn server_zip(prefix: &str) -> Vec<u8> {
    zip_of(&[
        (&format!("{prefix}{MCP_MANIFEST}"), MANIFEST),
        (&format!("{prefix}bin/server"), "#!/bin/sh\necho ready\n"),
        (&format!("{prefix}README.md"), "An invented server.\n"),
    ])
}

fn archive_source(root: &Path, bytes: &[u8], sha: &str) -> Source {
    let path = root.join("addon.zip");
    std::fs::write(&path, bytes).unwrap();
    Source::parse(&format!("{}#sha256:{sha}", path.display())).unwrap()
}

pub(crate) fn approve(staged: &Staged) -> Approval {
    Approval {
        content: staged.inspection.content.clone(),
        hosts: staged.inspection.hosts.clone(),
        short: None,
    }
}

fn staging_is_empty(ext: &Path) -> bool {
    std::fs::read_dir(ext.join(".staging")).map_or(true, |mut d| d.next().is_none())
}

#[test]
fn a_server_is_shown_with_every_host_tool_class_script_and_file_before_install() {
    let root = temp("show-server");
    let dir = server(&root);
    let i = inspect(&dir).unwrap();
    assert_eq!(i.kind, Kind::McpServer);
    assert_eq!(i.name, "weather-lookup");
    assert_eq!(i.version.as_deref(), Some("1.2.0"));
    assert_eq!(i.hosts, ["api.example.org", "files.example.net:8443"]);
    let tools: Vec<(&str, ApprovalClass)> =
        i.tools.iter().map(|t| (t.name.as_str(), t.class)).collect();
    // Every add-on tool asks at least as (b); one that says it destroys asks as (c).
    assert_eq!(
        tools,
        [("forecast", ApprovalClass::B), ("forget", ApprovalClass::C)]
    );
    assert_eq!(i.scripts, ["bin/server", "lib/helper.py"]);
    assert_eq!(
        i.files,
        ["README.md", "bin/server", "lib/helper.py", MCP_MANIFEST]
    );
    assert_eq!(i.content.len(), 64);
}

#[test]
fn a_skill_is_shown_with_its_scripts_and_what_is_not_used_here() {
    let root = temp("show-skill");
    let dir = skill(&root, SKILL_FRONT);
    let i = inspect(&dir).unwrap();
    assert_eq!(i.kind, Kind::Skill);
    assert_eq!(i.name, "tidy-notes");
    assert_eq!(i.description, "Tidies a folder of notes.");
    assert!(i.hosts.is_empty());
    assert_eq!(i.scripts, ["scripts/tidy.sh"]);
    // Its script is a tool at class (b), off until it can run in the add-on sandbox (S077).
    let tools: Vec<(&str, ApprovalClass)> =
        i.tools.iter().map(|t| (t.name.as_str(), t.class)).collect();
    assert_eq!(tools, [("scripts/tidy.sh", ApprovalClass::B)]);
    assert_eq!(i.files.len(), 3);
    assert_eq!(i.not_used, ["allowed-tools"]);
}

#[test]
fn risky_skill_front_matter_is_refused_with_why() {
    for (front, key, says) in [
        (
            "name: a\ndescription: b\nhooks:\n  PreToolUse:\n    - matcher: x\n",
            "hooks",
            "outside the steps you approve",
        ),
        (
            "name: a\ndescription: b\nsandbox: off\n",
            "sandbox",
            "always run in the sandbox",
        ),
        (
            "name: a\ndescription: b\npermission-mode: bypassPermissions\n",
            "permission-mode",
            "asks as its class says",
        ),
        (
            "name: a\ndescription: b\nmetadata:\n  dangerously-disable-sandbox: true\n",
            "dangerously-disable-sandbox",
            "sandbox",
        ),
    ] {
        let root = temp("risky-skill");
        let dir = skill(&root, front);
        match inspect(&dir) {
            Err(e @ ExtensionError::Risky { .. }) => {
                let ExtensionError::Risky { key: k, why, .. } = &e else {
                    unreachable!()
                };
                assert_eq!(k, key);
                assert!(why.contains(says), "{why}");
                assert!(
                    e.entry().message.contains("refused"),
                    "{}",
                    e.entry().message
                );
            }
            other => panic!("{front:?} was not refused as risky: {other:?}"),
        }
    }
}

#[test]
fn a_server_asking_for_no_sandbox_or_starting_a_program_outside_it_is_refused() {
    let root = temp("risky-server");
    let dir = server(&root);
    write(
        &dir,
        MCP_MANIFEST,
        &MANIFEST.replace("\"args\"", "\"sandbox\": false, \"args\""),
    );
    assert!(matches!(inspect(&dir), Err(ExtensionError::Risky { key, .. }) if key == "sandbox"));
    for command in ["/bin/sh", "../server", "bin/missing"] {
        write(&dir, MCP_MANIFEST, &MANIFEST.replace("bin/server", command));
        assert!(
            matches!(inspect(&dir), Err(ExtensionError::CommandOutside(c)) if c == command),
            "{command}"
        );
    }
    write(
        &dir,
        MCP_MANIFEST,
        &MANIFEST.replace("api.example.org", "*.example.org"),
    );
    assert!(matches!(inspect(&dir), Err(ExtensionError::BadHost { .. })));
    write(
        &dir,
        MCP_MANIFEST,
        &MANIFEST.replace("\"args\"", "\"extra\": 1, \"args\""),
    );
    assert!(matches!(
        inspect(&dir),
        Err(ExtensionError::BadManifest { .. })
    ));
}

#[cfg(unix)]
#[test]
fn a_link_inside_an_add_on_is_never_followed() {
    let root = temp("link");
    let dir = server(&root);
    write(&root, "outside/secret.txt", "not the add-on's");
    std::os::unix::fs::symlink(root.join("outside/secret.txt"), dir.join("lib/secret.txt"))
        .unwrap();
    assert!(matches!(inspect(&dir), Err(ExtensionError::Link(p)) if p == "lib/secret.txt"));
}

#[test]
fn an_archive_whose_sha256_matches_is_unpacked_and_shown() {
    let root = temp("archive-ok");
    let ext = root.join("extensions");
    let bytes = server_zip("weather-lookup-1.2.0/");
    let source = archive_source(&root, &bytes, &sha256(&bytes));
    let staged = stage_local(&source, &ext).unwrap();
    assert_eq!(staged.inspection.name, "weather-lookup");
    assert_eq!(staged.pin, format!("sha256-{}", &sha256(&bytes)[..16]));
    assert_eq!(staged.inspection.files.len(), 3);
    drop(staged);
    assert!(
        staging_is_empty(&ext),
        "the unpacked archive is removed once it is not needed"
    );
}

#[test]
fn an_archive_whose_sha256_does_not_match_is_never_unpacked() {
    let root = temp("archive-mismatch");
    let ext = root.join("extensions");
    let bytes = server_zip("");
    let wrong = sha256(b"another archive");
    let source = archive_source(&root, &bytes, &wrong);
    let e = stage_local(&source, &ext).unwrap_err();
    assert!(matches!(&e, ExtensionError::PinMismatch { expected, .. } if *expected == wrong));
    assert!(
        e.entry()
            .message
            .starts_with("This is not the version you chose; it was not installed.")
    );
    assert!(!ext.join(".staging").exists(), "nothing was unpacked");
    assert!(installed(&ext).unwrap().is_empty());
}

#[test]
fn an_archive_entry_outside_its_folder_a_link_or_a_name_twice_is_refused() {
    let root = temp("archive-unsafe");
    let ext = root.join("extensions");
    for bytes in [
        zip_of(&[(MCP_MANIFEST, MANIFEST), ("../escape.sh", "x")]),
        zip_of(&[(MCP_MANIFEST, MANIFEST), ("a/../../escape.sh", "x")]),
        zip_of(&[(MCP_MANIFEST, MANIFEST), ("dir\\..\\..\\escape.sh", "x")]),
        zip_of(&[
            (MCP_MANIFEST, MANIFEST),
            ("README.md", "a"),
            ("readme.md", "b"),
        ]),
        {
            let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
            z.start_file(MCP_MANIFEST, SimpleFileOptions::default())
                .unwrap();
            z.write_all(MANIFEST.as_bytes()).unwrap();
            z.add_symlink("bin/server", "/bin/sh", SimpleFileOptions::default())
                .unwrap();
            z.finish().unwrap().into_inner()
        },
    ] {
        let source = archive_source(&root, &bytes, &sha256(&bytes));
        let e = stage_local(&source, &ext).unwrap_err();
        assert!(matches!(e, ExtensionError::UnsafeEntry { .. }), "{e:?}");
        assert!(
            !root.join("escape.sh").exists() && !root.parent().unwrap().join("escape.sh").exists()
        );
        assert!(staging_is_empty(&ext));
    }
}

#[test]
fn a_skill_does_not_install_from_an_archive() {
    let root = temp("archive-skill");
    let bytes = zip_of(&[(SKILL_FILE, &format!("---\n{SKILL_FRONT}---\nBody\n"))]);
    let source = archive_source(&root, &bytes, &sha256(&bytes));
    let e = stage_local(&source, &root.join("extensions")).unwrap_err();
    assert!(matches!(e, ExtensionError::SkillFromArchive), "{e:?}");
}

#[test]
fn a_git_source_is_accepted_in_shape_but_not_fetched_yet() {
    let root = temp("git");
    let source =
        Source::parse("git+https://example.org/a/b.git#0123456789abcdef0123456789abcdef01234567")
            .unwrap();
    let e = stage_local(&source, &root).unwrap_err();
    assert!(matches!(e, ExtensionError::GitNotYet { .. }));
    assert!(e.entry().next_step.contains("SHA-256"));
}

#[test]
fn an_add_on_is_copied_in_never_linked_with_its_record() {
    let root = temp("install");
    let ext = root.join("extensions");
    let dir = server(&root);
    let source = Source::parse(dir.to_str().unwrap()).unwrap();
    let staged = stage_local(&source, &ext).unwrap();
    let record = install(&staged, &approve(&staged), &ext).unwrap();
    assert_eq!(record.folder, ext.join("weather-lookup").join(&staged.pin));
    assert!(staged.pin.starts_with("files-"));
    assert_eq!(record.files, 4);
    for rel in ["bin/server", MCP_MANIFEST] {
        let installed = record.folder.join(rel);
        let meta = std::fs::symlink_metadata(&installed).unwrap();
        assert!(meta.is_file() && !meta.file_type().is_symlink(), "{rel}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_ne!(
                meta.ino(),
                std::fs::metadata(dir.join(rel)).unwrap().ino(),
                "{rel} is its own file"
            );
        }
    }
    // The source changing afterwards changes nothing installed.
    write(&dir, "bin/server", "#!/bin/sh\necho changed\n");
    assert_eq!(
        std::fs::read_to_string(record.folder.join("bin/server")).unwrap(),
        "#!/bin/sh\necho ready\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(record.folder.join("bin/server"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(
            mode & 0o111,
            0,
            "a file not executable at its source is not made so"
        );
    }
    assert_eq!(installed(&ext).unwrap(), [record]);
    assert!(staging_is_empty(&ext));
}

#[test]
fn an_update_is_a_new_pin_and_folder_and_is_approved_again() {
    let root = temp("update");
    let ext = root.join("extensions");
    let dir = server(&root);
    let source = Source::parse(dir.to_str().unwrap()).unwrap();
    let first = stage_local(&source, &ext).unwrap();
    let approved_first = approve(&first);
    install(&first, &approved_first, &ext).unwrap();
    // The same pin again is already there.
    assert!(matches!(
        install(&first, &approved_first, &ext),
        Err(ExtensionError::AlreadyInstalled { .. })
    ));
    write(&dir, MCP_MANIFEST, &MANIFEST.replace("1.2.0", "1.3.0"));
    let second = stage_local(&source, &ext).unwrap();
    assert_ne!(second.pin, first.pin);
    // What was approved for the first version does not install the second: it is shown again.
    assert!(matches!(
        install(&second, &approved_first, &ext),
        Err(ExtensionError::NotApproved)
    ));
    let record = install(&second, &approve(&second), &ext).unwrap();
    assert_eq!(record.version.as_deref(), Some("1.3.0"));
    let all = installed(&ext).unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|r| r.folder.is_dir()));
}

#[test]
fn every_host_is_approved_or_nothing_is_installed() {
    let root = temp("hosts");
    let ext = root.join("extensions");
    let source = Source::parse(server(&root).to_str().unwrap()).unwrap();
    let staged = stage_local(&source, &ext).unwrap();
    let mut approval = approve(&staged);
    approval.hosts.retain(|h| h != "files.example.net:8443");
    assert!(matches!(
        install(&staged, &approval, &ext),
        Err(ExtensionError::HostNotApproved(h)) if h == "files.example.net:8443"
    ));
    assert!(installed(&ext).unwrap().is_empty());
}

#[test]
fn a_folder_changed_after_it_was_shown_is_not_installed() {
    let root = temp("changed");
    let ext = root.join("extensions");
    let dir = server(&root);
    let staged = stage_local(&Source::parse(dir.to_str().unwrap()).unwrap(), &ext).unwrap();
    write(&dir, "lib/helper.py", "print('something else')\n");
    assert!(matches!(
        install(&staged, &approve(&staged), &ext),
        Err(ExtensionError::NotApproved)
    ));
    assert!(installed(&ext).unwrap().is_empty());
    assert!(!ext.join("weather-lookup").join(&staged.pin).exists());
    assert!(staging_is_empty(&ext));
}

fn gateway(mode: Mode, stub: &StubServer) -> Gateway {
    let (log, _) = OutboundLog::memory();
    let g = Gateway::new(
        EgressConfig {
            mode,
            model_hosts: Vec::new(),
        },
        log,
    )
    .unwrap();
    g.stand_in_for_public(stub.host_port());
    g
}

#[tokio::test]
async fn an_archive_at_a_web_address_is_downloaded_through_the_gateway_and_checked() {
    let root = temp("download");
    let ext = root.join("extensions");
    let stub = StubServer::start().await.unwrap();
    let bytes = server_zip("");
    stub.respond("/addon.zip", 200, "application/zip", bytes.clone());
    let url = format!("{}/addon.zip", stub.url());
    let g = gateway(Mode::Standard, &stub);

    let good = Source::parse(&format!("{url}#sha256:{}", sha256(&bytes))).unwrap();
    let staged = stage(&good, Some(&g), &ext).await.unwrap();
    assert_eq!(staged.inspection.name, "weather-lookup");
    let record = install(&staged, &approve(&staged), &ext).unwrap();
    assert!(record.folder.join("bin/server").is_file());
    assert_eq!(stub.requests().len(), 1);

    let wrong = Source::parse(&format!("{url}#sha256:{}", sha256(b"other"))).unwrap();
    assert!(matches!(
        stage(&wrong, Some(&g), &ext).await,
        Err(ExtensionError::PinMismatch { .. })
    ));
    assert!(matches!(
        stage(&good, None, &ext).await,
        Err(ExtensionError::NoGateway(_))
    ));
    // Offline, nothing leaves: the gateway refuses the download.
    let offline = gateway(Mode::Offline, &stub);
    assert!(matches!(
        stage(&good, Some(&offline), &ext).await,
        Err(ExtensionError::Egress(_))
    ));
    assert_eq!(
        stub.requests().len(),
        2,
        "the refused download never reached the host"
    );
    stub.respond("/gone.zip", 404, "text/plain", "gone");
    let gone = Source::parse(&format!(
        "{}/gone.zip#sha256:{}",
        stub.url(),
        sha256(&bytes)
    ))
    .unwrap();
    assert!(matches!(
        stage(&gone, Some(&g), &ext).await,
        Err(ExtensionError::DownloadFailed { status: 404, .. })
    ));
}
