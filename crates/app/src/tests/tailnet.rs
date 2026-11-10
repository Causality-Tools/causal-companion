//! Story S130: the app's own tailnet connection over the person's file, against the stand-in library
//! (E02-Model-Hosts.md). The connection's own behaviour is held in `cc_egress`'s tests.

use super::*;
use crate::tailnet::{LEFT, NODE_KEYS, TailnetReport};
use cc_egress::TailnetState;
use cc_egress::testing::StandInTailnet;
use std::sync::Arc;

/// An auth key, invented.
const AUTH_KEY: &str = "tskey-auth-invented-0001";

fn open(root: &Path, kc: &MockKeychain, lib: &StandInTailnet) -> App {
    App::open(root, kc, IfMissing::Create, HOLDER)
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
    let (kc, lib) = (MockKeychain::new(), StandInTailnet::new());

    let app = open(&root, &kc, &lib);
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
    let app = open(&root, &kc, &lib);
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
    let app = open(&root, &kc, &lib);
    assert!(!app.tailnet().joined());
    assert_eq!(app.tailnet().refresh().await.state, TailnetState::Off);
    assert_eq!(lib.starts().len(), 2, "nothing starts once left");
    assert!(LEFT.contains("its keys are deleted"));
}

#[tokio::test]
async fn the_state_is_shown_in_a_word_with_what_each_state_carries() {
    let t = TempDir::new("app-tailnet-report").expect("temp");
    let (kc, lib) = (MockKeychain::new(), StandInTailnet::new());
    let app = open(&t.path().join("data"), &kc, &lib);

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
        &MockKeychain::new(),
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
