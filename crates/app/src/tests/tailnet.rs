//! Story S130: the app's own tailnet connection over the person's file, against the stand-in library
//! (E02-Model-Hosts.md). The connection's own behaviour is held in `cc_egress`'s tests.

use super::*;
use crate::tailnet::{LEFT, NODE_KEYS, TailnetReport};
use cc_egress::TailnetState;
use cc_egress::testing::StandInTailnet;
use std::sync::Arc;

/// An auth key, invented.
const AUTH_KEY: &str = "tskey-auth-invented-0001";

fn open(root: &Path, data_keys: &Keys, lib: &StandInTailnet) -> App {
    App::open(root, data_keys, IfMissing::Create, HOLDER)
        .expect("open")
        .with_tailnet_library(Arc::new(lib.clone()))
        .expect("the stand-in library")
}

/// Whether any file in the data folder holds `needle` in the clear.
fn in_the_clear(root: &Path, needle: &[u8]) -> bool {
    fn files(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                files(&p, out);
            } else {
                out.push(p);
            }
        }
    }
    let mut all = Vec::new();
    files(root, &mut all);
    all.iter().any(|f| {
        std::fs::read(f)
            .map(|bytes| bytes.windows(needle.len()).any(|w| w == needle))
            .unwrap_or(false)
    })
}

#[tokio::test]
async fn the_nodes_keys_are_kept_in_the_encrypted_person_file_and_leave_deletes_them() {
    let t = TempDir::new("app-tailnet").expect("temp");
    let root = t.path().join("data");
    let (data_keys, lib) = (Keys::generate(), StandInTailnet::new());

    let app = open(&root, &data_keys, &lib);
    assert_eq!(app.person().setting(NODE_KEYS).expect("read"), None);
    let view = app
        .tailnet()
        .join(Some(AUTH_KEY.into()))
        .await
        .expect("join");
    assert!(matches!(view.state, TailnetState::On { .. }), "{view:?}");
    // The keys the node runs on are in the person's file, which is encrypted: nothing in the data
    // folder holds them, or the auth key, in the clear.
    let keys = lib.starts()[0].0.clone();
    assert_eq!(
        app.person().setting(NODE_KEYS).expect("read"),
        Some(hex::encode(&keys))
    );
    for secret in [
        keys.as_slice(),
        hex::encode(&keys).as_bytes(),
        AUTH_KEY.as_bytes(),
    ] {
        assert!(!in_the_clear(&root, secret));
    }
    assert!(
        app.person()
            .setting(NODE_KEYS)
            .expect("read")
            .is_some_and(|kept| !kept.contains(&hex::encode(AUTH_KEY))),
        "the auth key is not among what is kept"
    );
    drop(app);

    // A restart goes on from the kept keys: the same node, nobody signing in again.
    let app = open(&root, &data_keys, &lib);
    assert!(app.tailnet().joined());
    let view = app.tailnet().refresh().await;
    assert!(matches!(view.state, TailnetState::On { .. }), "{view:?}");
    assert_eq!(lib.starts()[1], (keys, None));
    // A twin, on another thread, has the same connection.
    assert_eq!(app.twin().expect("twin").tailnet().status(), view);

    // Leave stops it and deletes the keys.
    let left = app.tailnet().leave().await.expect("leave");
    assert_eq!(left.state, TailnetState::Off);
    assert_eq!(app.person().setting(NODE_KEYS).expect("read"), None);
    assert_eq!(lib.stops(), 1);
    drop(app);
    let app = open(&root, &data_keys, &lib);
    assert!(!app.tailnet().joined());
    assert_eq!(app.tailnet().refresh().await.state, TailnetState::Off);
    assert_eq!(lib.starts().len(), 2, "nothing starts once left");
    assert!(LEFT.contains("its keys are deleted"));
}

#[tokio::test]
async fn the_state_is_shown_in_a_word_with_what_each_state_carries() {
    let t = TempDir::new("app-tailnet-report").expect("temp");
    let (data_keys, lib) = (Keys::generate(), StandInTailnet::new());
    let app = open(&t.path().join("data"), &data_keys, &lib);

    let off = TailnetReport::from(app.tailnet().status());
    assert!(off.available && !off.joined);
    assert_eq!(off.state, "off");
    assert!(off.words.starts_with("Not joined."));

    let signing = TailnetReport::from(app.tailnet().join(None).await.expect("join"));
    assert_eq!(signing.state, "signing-in");
    assert_eq!(signing.link.as_deref(), Some(StandInTailnet::LINK));
    assert_eq!(signing.code.as_ref().map(Vec::len), Some(21));
    assert!(signing.name.is_none() && !signing.joined);

    lib.approve();
    let on = TailnetReport::from(app.tailnet().refresh().await);
    assert_eq!(on.state, "on");
    assert_eq!(on.name.as_deref(), Some(StandInTailnet::NODE_NAME));
    assert_eq!(on.address.as_deref(), Some(StandInTailnet::NODE_ADDRESS));
    assert!(on.link.is_none() && on.code.is_none() && on.joined);
    assert_eq!(on.words, "On, as causal-companion at 100.64.0.1.");

    lib.stop_newest();
    lib.fail_starts(Some("no route to the control server"));
    let unreachable = TailnetReport::from(app.tailnet().refresh().await);
    assert_eq!(unreachable.state, "unreachable");
    assert!(unreachable.joined && unreachable.available);
    assert!(unreachable.words.contains("no route to the control server"));
}

#[test]
fn an_app_has_this_builds_library_and_none_without_the_feature() {
    let t = TempDir::new("app-tailnet-build").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let report = TailnetReport::from(app.tailnet().status());
    assert_eq!(report.available, cc_egress::tailnet::library().is_some());
    assert_eq!(report.available, cfg!(feature = "tailnet"));
    assert_eq!(report.state, "off");
    assert!(
        app.gateway().tailnet().is_some(),
        "the gateway routes by it"
    );
}

// ---- S132: Private trust through the app's own connection asks once ----

/// The app joined to the stand-in's tailnet, with a mapped project and one host holding a measured
/// model: a stub on this machine, so trusted with Private when added.
async fn joined_with_a_host(
    root: &Path,
    data_keys: &Keys,
    lib: &StandInTailnet,
    stub: &StubServer,
) -> (App, ProjectEntry, String) {
    let app = open(root, data_keys, lib);
    let view = app
        .tailnet()
        .join(Some(AUTH_KEY.into()))
        .await
        .expect("join");
    assert!(matches!(view.state, TailnetState::On { .. }), "{view:?}");
    script_probe(stub);
    let host = app
        .add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    assert!(host.trusted_for_private && !host.private_waits);
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    (app, entry, host.id)
}

fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|r| r.target.starts_with("/api/chat"))
        .count()
}

#[tokio::test(flavor = "current_thread")]
async fn a_private_project_waits_for_the_yes_before_a_host_through_the_apps_own_connection_reads_it()
 {
    let t = TempDir::new("app-tailnet-private").expect("temp");
    let root = t.path().join("data");
    let (data_keys, lib) = (Keys::generate(), StandInTailnet::new());
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let (app, entry, id) = joined_with_a_host(&root, &data_keys, &lib, &stub).await;

    // The host's name is found only by the app's own connection now, as when the Tailscale app on
    // this computer is quit: it is reached over plain HTTP through the preview library.
    let name = lose_the_name_of(&app, &stub);
    let port = stub.host_port().port;
    lib.peer(&name, port, &stub.host_port());
    let asked = chats(&stub);

    // The host says Private projects wait, and routing gives it none of their work.
    let listed = app.list_hosts().await.expect("hosts");
    assert!(listed[0].trusted_for_private && listed[0].private_waits);
    assert_eq!(listed[0].problem, None, "it answers through the connection");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert!(Role::ALL.into_iter().all(|r| routes.get(r).is_none()));
    assert!(routes.system_one().is_none());
    let e = app
        .ask(
            &entry,
            "Who decided?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect_err("refused");
    assert_eq!(e.entry().problem, "models/private-waits-for-yes");
    assert_eq!(
        e.entry().words(),
        format!(
            "Private projects are not sent to {name}:{port} yet, so nothing can act as the planner and answerer. It \
             is reached over plain HTTP through the app's own Tailscale connection, and the library that makes that \
             connection is a preview whose encryption has not been independently checked. In Model hosts, read the \
             warning on that host and say yes if you accept it; or start the Tailscale app on this computer, or use \
             a host behind HTTPS."
        )
    );
    let x = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect_err("extraction refused too");
    assert_eq!(x.entry().problem, "models/private-waits-for-yes");
    assert_eq!(chats(&stub), asked, "no chat reached the host");
    // A Shared project's work, Confidential, still goes to it.
    let shared = app
        .routes(cc_models::Sensitivity::Confidential)
        .await
        .expect("routes");
    assert_eq!(
        shared.get(Role::Planner).map(|r| r.host.as_str()),
        Some(&*id)
    );

    // Trusting it again without the yes gives the warning, in plain words; with it, the host reads
    // Private projects, and the call is logged as made through the app's own connection.
    let warning = app
        .set_host_trust(&id, true, false)
        .await
        .expect_err("asked first");
    assert_eq!(warning.entry().problem, "models/preview-connection-risk");
    assert_eq!(
        warning.entry().words(),
        crate::preview_warning(&format!("http://{name}:{port}"))
    );
    assert!(
        crate::preview_warning(&format!("{name}:{port}")).starts_with(&format!(
            "{name}:{port} is reached over plain HTTP through the app's own Tailscale connection. The library that \
             makes that connection is a preview whose encryption has not been independently checked"
        ))
    );
    assert!(app.list_hosts().await.expect("hosts")[0].private_waits);
    app.set_host_trust(&id, true, true).await.expect("agreed");
    let listed = app.list_hosts().await.expect("hosts");
    assert!(listed[0].trusted_for_private && !listed[0].private_waits);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let planner = routes.get(Role::Planner).expect("routed");
    assert_eq!(planner.host, id);
    stub.script_chat(ChatScript::answer("Read."));
    let reply = planner
        .client
        .clone()
        .uncached()
        .chat_reply(&cc_models::ChatRequest {
            purpose: cc_models::ChatPurpose::Measure,
            model: planner.model.clone(),
            system: None,
            messages: vec![cc_models::ChatMessage::user("Who decided?")],
            format: None,
            think: false,
            num_ctx: 8192,
            max_reply: None,
        })
        .await
        .expect("answered");
    assert_eq!(reply.text, "Read.");
    assert_eq!(chats(&stub), asked + 1);
    let log = std::fs::read_to_string(root.join(crate::OUTBOUND_LOG)).expect("log");
    let last = log.lines().last().expect("an entry");
    assert!(
        last.contains("configured model host, through the app's own Tailscale connection"),
        "{last}"
    );
    drop(routes);
    drop(app);

    // Asked once: the yes is kept with the host in the person's file, so a restart asks nothing.
    let app = open(&root, &data_keys, &lib);
    let listed = app.list_hosts().await.expect("hosts");
    assert!(listed[0].trusted_for_private && !listed[0].private_waits);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert_eq!(
        routes.get(Role::Planner).map(|r| r.host.as_str()),
        Some(&*id)
    );
}
