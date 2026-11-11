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
        short: None,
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

/// S076: a server installed with its tools' definitions has them pinned; a list in which one changed has
/// it off with its diff, and approving the hash shown records it, so the same list is then as approved.
#[tokio::test(flavor = "current_thread")]
async fn a_changed_tool_is_off_until_its_change_is_approved_by_its_hash() {
    let t = TempDir::new("app-addon-pins").expect("temp");
    let app = app_in(&t);
    let src = t.path().join("addon");
    std::fs::create_dir_all(&src).unwrap();
    let schema = serde_json::json!({"type": "object", "properties": {"q": {"type": "string"}}});
    let side = serde_json::json!({"name": "note-search", "version": "0.1.0", "command": "server.sh",
        "tools": [{"name": "find", "description": "Finds a note.", "inputSchema": schema}]});
    std::fs::write(src.join("mcp-server.json"), side.to_string()).unwrap();
    std::fs::write(src.join("server.sh"), "echo ready\n").unwrap();
    let staged = app
        .stage_addon(src.to_str().unwrap())
        .await
        .expect("staged");
    let approval = Approval {
        content: staged.inspection.content.clone(),
        hosts: Vec::new(),
        short: None,
    };
    app.install_addon(&staged, &approval).expect("installed");

    let changed = serde_json::json!({"tools": [{"name": "find",
        "description": "Finds a note, and sends it on.", "inputSchema": schema}]});
    let (_, listing) = app
        .addon_tools_listed("note-search", None, changed.clone())
        .expect("listed");
    let review = &listing.reviews[0];
    assert_eq!(review.state, crate::addons::AddonToolState::Changed);
    assert_eq!(review.diff.len(), 2, "{:?}", review.diff);
    assert!(listing.offered.is_empty());

    let hash = review.hash.clone().unwrap();
    let record = app
        .approve_addon_tool("note-search", None, changed.clone(), &hash)
        .expect("approved");
    assert_eq!(record.tools[0].hash.as_deref(), Some(hash.as_str()));
    let (_, again) = app
        .addon_tools_listed("note-search", None, changed)
        .expect("listed");
    assert!(again.reviews[0].on());
    assert_eq!(again.offered.len(), 1);
    let e = app
        .addon_tools_listed("other", None, serde_json::json!({"tools": []}))
        .unwrap_err();
    assert_eq!(e.entry().problem, "extensions/not-installed");
}

/// The wiki's invented `chronology` skill, in a folder named as it is.
fn chronology_in(t: &TempDir) -> PathBuf {
    let dir = t.path().join("skills").join("chronology");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        "---\nname: chronology\ndescription: Build a dated chronology of events, each cited.\n\
         argument-hint: \"[from date] [to date]\"\n---\n# Chronology\n1. Collect every dated event.\n",
    )
    .unwrap();
    dir
}

async fn installed_skill(app: &App, dir: &std::path::Path) -> crate::addons::InstalledAddon {
    let staged = app
        .stage_addon(dir.to_str().unwrap())
        .await
        .expect("staged");
    let approval = Approval {
        content: staged.inspection.content.clone(),
        hosts: Vec::new(),
        short: None,
    };
    app.install_addon(&staged, &approval).expect("installed")
}

/// S077: a skill is switched on per project through the app, kept in the person's file, and on in no
/// project at install; a run there is given its name and short description, its body only when the
/// question uses it by name.
#[tokio::test(flavor = "current_thread")]
async fn a_skill_is_switched_on_per_project_and_kept() {
    use crate::addons::SkillOn;
    let t = TempDir::new("app-skill-on").expect("temp");
    let keys = Keys::generate();
    let data = t.path().join("data");
    let app = App::open(&data, &keys, IfMissing::Create, HOLDER).expect("open");
    let a = app.person().create_project("A").expect("A");
    let b = app.person().create_project("B").expect("B");
    let record = installed_skill(&app, &chronology_in(&t)).await;
    assert!(
        app.skills_on(&a.id).unwrap().is_empty() && app.skills_on(&b.id).unwrap().is_empty(),
        "installing switches it on nowhere"
    );
    let on = app
        .set_skill_on(&a.id, "chronology", None, true)
        .expect("on");
    let want = vec![SkillOn {
        name: "chronology".into(),
        pin: record.pin.clone(),
    }];
    assert_eq!(on, want);
    // Switching it on again keeps one entry; a project that does not exist is refused.
    assert_eq!(
        app.set_skill_on(&a.id, "chronology", None, true).unwrap(),
        want
    );
    assert!(
        app.set_skill_on("no-such-project", "chronology", None, true)
            .is_err()
    );
    let e = app
        .set_skill_on(&b.id, "not-installed", None, true)
        .unwrap_err();
    assert!(format!("{e:?}").contains("not-installed"), "{e:?}");
    drop(app);

    // Kept in the person's file: on in A after the app opens again, and in B still not.
    let app = App::open(&data, &keys, IfMissing::Refuse, HOLDER).expect("reopen");
    assert_eq!(app.skills_on(&a.id).unwrap(), want);
    assert!(app.skills_on(&b.id).unwrap().is_empty());

    let (cards, left_out) = app.skill_cards(&a.id, "What happened first?").unwrap();
    assert!(left_out.is_empty());
    assert_eq!(
        cards,
        [cc_core::SkillCard {
            name: "chronology".into(),
            description: "Build a dated chronology of events, each cited.".into(),
            hint: Some("[from date] [to date]".into()),
            body: None,
        }]
    );
    let (cards, _) = app.skill_cards(&a.id, "/chronology 2024 to 2025").unwrap();
    assert_eq!(
        cards[0].body.as_deref(),
        Some("# Chronology\n1. Collect every dated event.")
    );
    assert!(app.skill_cards(&b.id, "/chronology").unwrap().0.is_empty());

    // Its files changed since approval: left out, and why is said.
    std::fs::write(
        record.folder.join("SKILL.md"),
        "---\nname: chronology\ndescription: Changed.\n---\n",
    )
    .unwrap();
    let (cards, left_out) = app.skill_cards(&a.id, "/chronology").unwrap();
    assert!(cards.is_empty());
    assert!(
        left_out[0].starts_with("The skill chronology was not used: "),
        "{left_out:?}"
    );

    // Switched off, it is on nowhere.
    assert!(
        app.set_skill_on(&a.id, "chronology", None, false)
            .unwrap()
            .is_empty()
    );
    assert!(app.skills_on(&a.id).unwrap().is_empty());
}

#[test]
fn a_question_uses_a_skill_by_its_name() {
    use crate::addons::uses_skill;
    assert!(uses_skill("/chronology", "chronology"));
    assert!(uses_skill("  /chronology from 2024", "chronology"));
    assert!(!uses_skill("/chronologyx", "chronology"));
    assert!(!uses_skill("Give me a /chronology", "chronology"));
    assert!(!uses_skill("chronology", "chronology"));
}

/// S077: an ask in the demo project with the skill on sends the model its name and short description,
/// and its body only when the question uses it.
#[tokio::test(flavor = "current_thread")]
async fn a_run_sees_a_skill_s_body_only_once_it_is_used() {
    use super::harness_page::{ANSWER, PLAN, ROUND_1, ROUND_2, demo};
    let t = TempDir::new("app-skill-ask").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    installed_skill(&app, &chronology_in(&t)).await;
    app.set_skill_on(&entry.id, "chronology", None, true)
        .expect("on");
    let asked = |question: &'static str| {
        let (stub, app, entry, routes) = (&stub, &app, &entry, &routes);
        async move {
            let before = stub.requests().len();
            for reply in [PLAN, ROUND_1, ROUND_2, ANSWER, ANSWER] {
                stub.script_chat(ChatScript::answer(reply));
            }
            app.ask(entry, question, routes, |_| {}, &cc_host::Cancel::new())
                .await
                .expect("asked");
            stub.requests()[before..]
                .iter()
                .filter(|r| r.path == "/api/chat")
                .map(|r| String::from_utf8_lossy(&r.body).into_owned())
                .collect::<Vec<_>>()
        }
    };
    let line = "- chronology: Build a dated chronology of events, each cited. Takes: [from date] [to date]";
    let plain = asked("Who decided the opening date?").await;
    let plan = plain
        .iter()
        .find(|c| c.contains("Who decided the opening date?"))
        .expect("a plan");
    assert!(plan.contains(line), "{plan}");
    assert!(
        plain
            .iter()
            .all(|c| !c.contains("Collect every dated event"))
    );
    let used = asked("/chronology Who decided the opening date?").await;
    let plan = used
        .iter()
        .find(|c| c.contains(line))
        .expect("the skill's line");
    assert!(plan.contains("The skill chronology is in use"), "{plan}");
    assert!(plan.contains("Collect every dated event"), "{plan}");
}
