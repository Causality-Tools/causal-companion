//! Story S074: install from a pinned source (E14-Extensions.md), through the app: an invented add-on
//! staged, shown and installed into the data folder, and an archive downloaded through the app's own
//! gateway from a stub standing in for a public host.

use super::*;
use crate::addons::{AddonKind, Approval};
use std::io::Write as _;

const MANIFEST: &str = r#"{"name": "note-search", "version": "0.1.0", "command": "server.sh",
  "hosts": ["api.example.org"], "tools": [{"name": "find", "description": "Finds a note."}]}"#;

fn app_in(t: &TempDir) -> App {
    App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
}

#[tokio::test(flavor = "current_thread")]
async fn an_add_on_is_shown_then_installed_into_the_data_folder() {
    let t = TempDir::new("app-addon").expect("temp");
    let app = app_in(&t);
    let src = t.path().join("addon");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("mcp-server.json"), MANIFEST).unwrap();
    std::fs::write(src.join("server.sh"), "echo ready\n").unwrap();

    let staged = app
        .stage_addon(src.to_str().unwrap())
        .await
        .expect("staged");
    assert_eq!(staged.inspection.kind, AddonKind::McpServer);
    assert_eq!(staged.inspection.hosts, ["api.example.org"]);
    assert!(
        app.addons().unwrap().is_empty(),
        "nothing is installed by looking"
    );
    let approval = Approval {
        content: staged.inspection.content.clone(),
        hosts: vec!["api.example.org".into()],
    };
    let record = app.install_addon(&staged, &approval).expect("installed");
    assert!(record.folder.starts_with(app.extensions_dir()));
    assert!(record.folder.join("server.sh").is_file());
    assert_eq!(app.addons().unwrap(), [record]);

    // A source that is not pinned is refused in its catalogue words.
    let e = app
        .stage_addon("https://example.org/addon.zip")
        .await
        .unwrap_err();
    assert_eq!(e.entry().problem, "extensions/not-a-source");
}

#[tokio::test(flavor = "current_thread")]
async fn an_archive_at_a_web_address_comes_through_the_apps_gateway() {
    let t = TempDir::new("app-addon-download").expect("temp");
    let app = app_in(&t);
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in [("mcp-server.json", MANIFEST), ("server.sh", "echo ready\n")] {
        z.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(text.as_bytes()).unwrap();
    }
    let bytes = z.finish().unwrap().into_inner();
    let host = StubServer::start().await.expect("host");
    host.respond("/a.zip", 200, "application/zip", bytes.clone());
    app.gateway().stand_in_for_public(host.host_port());
    let source = format!(
        "{}/a.zip#sha256:{}",
        host.url(),
        cc_extensions::sha256(&bytes)
    );
    let staged = app.stage_addon(&source).await.expect("downloaded");
    assert_eq!(staged.inspection.name, "note-search");
    let downloads: Vec<serde_json::Value> =
        std::fs::read_to_string(t.path().join("data").join(OUTBOUND_LOG))
            .expect("log")
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).expect("entry"))
            .filter(|e| e["purpose"] == "download")
            .collect();
    assert_eq!(downloads.len(), 1, "the download is in the outbound log");
    assert_eq!(downloads[0]["decision"], "allowed");
}
