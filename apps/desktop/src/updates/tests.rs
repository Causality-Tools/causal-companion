//! S112: updates only when the person allows or asks, read through the gateway and logged, and only
//! genuine ones: a bad signature or an older version is refused and said. The key and every signature
//! here are invented for the tests, apart from minisign's own published test vectors.

use super::*;
use crate::testing;
use cc_egress::JsonlFileSink;
use cc_egress::testing::{StubServer, unused_local_url};
use cc_store::testing::TempDir;
use ring::signature::{Ed25519KeyPair, KeyPair};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// An invented updater key, as `tauri signer generate` would give it: an id and an Ed25519 pair.
struct TestKey {
    id: [u8; 8],
    pair: Ed25519KeyPair,
}

impl TestKey {
    fn new(seed: u8) -> Self {
        Self {
            id: [seed, 1, 2, 3, 4, 5, 6, 7],
            pair: Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).expect("key"),
        }
    }

    /// The public key file in base64, as Tauri's configuration holds it.
    fn public(&self) -> String {
        let mut raw = b"Ed".to_vec();
        raw.extend_from_slice(&self.id);
        raw.extend_from_slice(self.pair.public_key().as_ref());
        let text = format!(
            "untrusted comment: minisign public key {}\n{}\n",
            hex(&self.id),
            B64.encode(raw)
        );
        B64.encode(text)
    }

    /// A prehashed signature of `data` (minisign's default, and Tauri's), in base64 as the feed gives it.
    fn sign(&self, data: &[u8]) -> String {
        let hash = Blake2b512::digest(data);
        let sig = self.pair.sign(&hash);
        let mut raw = b"ED".to_vec();
        raw.extend_from_slice(&self.id);
        raw.extend_from_slice(sig.as_ref());
        let trusted = "timestamp:1762819200\tfile:Invented.app.tar.gz";
        let mut covered = sig.as_ref().to_vec();
        covered.extend_from_slice(trusted.as_bytes());
        let global = self.pair.sign(&covered);
        let text = format!(
            "untrusted comment: signature from tauri secret key\n{}\ntrusted comment: {trusted}\n{}\n",
            B64.encode(raw),
            B64.encode(global.as_ref())
        );
        B64.encode(text)
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

fn v(s: &str) -> Version {
    Version::parse(s).expect("version")
}

fn tar_header(name: &str, size: usize, kind: u8) -> [u8; 512] {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[100..107].copy_from_slice(b"0000644");
    h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    h[156] = kind;
    h[257..263].copy_from_slice(b"ustar ");
    h[263..265].copy_from_slice(b" \0");
    // The checksum: the header's bytes summed with the field itself as spaces.
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
    h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    h
}

fn tar_entry(out: &mut Vec<u8>, name: &str, body: &[u8], kind: u8) {
    if name.len() > 100 {
        let mut long = name.as_bytes().to_vec();
        long.push(0);
        tar_entry(out, "././@LongLink", &long, b'L');
        out.extend_from_slice(&tar_header(&name[..100], body.len(), kind));
    } else {
        out.extend_from_slice(&tar_header(name, body.len(), kind));
    }
    out.extend_from_slice(body);
    out.resize(out.len().div_ceil(512) * 512, 0);
}

fn info_plist(version: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Invented</string>
<key>CFBundleShortVersionString</key><string>{version}</string>
<key>CFBundleVersion</key><string>{version}</string>
</dict></plist>"#
    )
}

/// A macOS update bundle as Tauri makes one: the app as a `.tar.gz`, its version in its Info.plist. A
/// framework inside it has an Info.plist of its own, with another version, ahead of the app's.
fn bundle(version: &str) -> Vec<u8> {
    bundle_named("Invented.app", version)
}

fn bundle_named(app: &str, version: &str) -> Vec<u8> {
    let mut tar = Vec::new();
    tar_entry(&mut tar, &format!("{app}/"), b"", b'5');
    tar_entry(
        &mut tar,
        &format!("{app}/Contents/Frameworks/Lib.framework/Resources/Info.plist"),
        info_plist("99.0.0").as_bytes(),
        b'0',
    );
    tar_entry(
        &mut tar,
        &format!("{app}/Contents/Info.plist"),
        info_plist(version).as_bytes(),
        b'0',
    );
    tar.extend_from_slice(&[0; 1024]);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&tar).expect("gzip");
    gz.finish().expect("gzip")
}

// ---- minisign ----

/// Minisign's own published test vectors (its `verify_det` and `verify_prehashed_det`): a signature of
/// the four bytes `test`, of the file itself and of its hash. Read as the app reads them, they verify.
#[test]
fn minisigns_own_test_vectors_verify() {
    let key =
        PublicKey::decode("RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3").expect("key");
    let plain = SignatureBox::decode(
        "untrusted comment: signature from minisign secret key
RWQf6LRCGA9i59SLOFxz6NxvASXDJeRtuZykwQepbDEGt87ig1BNpWaVWuNrm73YiIiJbq71Wi+dP9eKL8OC351vwIasSSbXxwA=
trusted comment: timestamp:1555779966\tfile:test
QtKMXWyYcwdpZAlPF7tE2ENJkRd1ujvKjlj1m9RtHTBnZPa5WKU5uWRs5GoP5M/VqE81QFuMKI5k/SfNQUaOAA==",
    )
    .expect("signature");
    assert!(!plain.prehashed);
    assert_eq!(plain.trusted_comment(), "timestamp:1555779966\tfile:test");
    plain.verify(&key, b"test").expect("verifies");
    let hashed = SignatureBox::decode(
        "untrusted comment: signature from minisign secret key
RUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=
trusted comment: timestamp:1556193335\tfile:test
y/rUw2y8/hOUYjZU71eHp/Wo1KZ40fGy2VJEDl34XMJM+TX48Ss/17u3IvIfbVR1FkZZSNCisQbuQY+bHwhEBg==",
    )
    .expect("signature");
    assert!(hashed.prehashed);
    hashed.verify(&key, b"test").expect("verifies");
    // One byte changed, and neither holds.
    for sig in [&plain, &hashed] {
        assert!(matches!(
            sig.verify(&key, b"tesT"),
            Err(UpdateError::BadSignature { .. })
        ));
    }
}

/// A signature is refused when the file changed, when another key made it, and when its trusted comment
/// was changed after signing; the key and the signature are read whether in base64 or as text.
#[test]
fn a_changed_file_another_key_or_a_changed_comment_is_refused() {
    let key = TestKey::new(7);
    let data = b"an invented bundle";
    let ours = PublicKey::decode(&key.public()).expect("key");
    let sig = SignatureBox::decode(&key.sign(data)).expect("signature");
    sig.verify(&ours, data).expect("verifies");
    let refused = |r: Result<(), UpdateError>| match r {
        Err(UpdateError::BadSignature { why }) => why,
        other => panic!("not refused: {other:?}"),
    };
    assert!(refused(sig.verify(&ours, b"an invented bundlE")).contains("not what was signed"));
    // Another key, even one that claims our key's id, does not verify.
    let theirs = TestKey::new(9);
    let other_sig = SignatureBox::decode(&theirs.sign(data)).expect("signature");
    assert!(refused(other_sig.verify(&ours, data)).contains("another key"));
    let mut forged = other_sig.clone();
    forged.id = key.id;
    assert!(refused(forged.verify(&ours, data)).contains("not what was signed"));
    let mut recommented = sig.clone();
    recommented.trusted = "timestamp:1762819200\tfile:Other.app.tar.gz".into();
    assert!(refused(recommented.verify(&ours, data)).contains("trusted comment"));
    // As text, too.
    let text = String::from_utf8(B64.decode(key.sign(data)).expect("b64")).expect("text");
    SignatureBox::decode(&text)
        .expect("signature")
        .verify(&ours, data)
        .expect("verifies");
    assert!(SignatureBox::decode("not a signature").is_err());
    assert!(PublicKey::decode("not a key").is_err());
}

// ---- the feed and the bundle ----

/// The feed offers a newer version for this computer only: the same or an older one is up to date, a
/// feed with nothing for this computer says so, and a feed that is not one is a failed check.
#[test]
fn the_feed_offers_only_a_newer_version_for_this_computer() {
    let feed = |version: &str| {
        serde_json::json!({
            "version": version,
            "notes": "Invented notes.",
            "pub_date": "2026-11-11T00:00:00Z",
            "platforms": {
                "darwin-aarch64": {"signature": "c2ln", "url": "https://example.org/a.app.tar.gz"},
                "linux-x86_64": {"signature": "c2ln", "url": "https://example.org/a.AppImage"}
            }
        })
        .to_string()
    };
    let running = v("0.2.0");
    match read_feed(feed("v0.3.0").as_bytes(), "darwin-aarch64", &running).expect("read") {
        Checked::Newer(o) => {
            assert_eq!(o.version, v("0.3.0"));
            assert_eq!(o.url, "https://example.org/a.app.tar.gz");
            assert_eq!(o.notes.as_deref(), Some("Invented notes."));
        }
        other => panic!("{other:?}"),
    }
    for same_or_older in ["0.2.0", "0.1.9"] {
        assert_eq!(
            read_feed(feed(same_or_older).as_bytes(), "darwin-aarch64", &running).expect("read"),
            Checked::UpToDate
        );
    }
    assert!(matches!(
        read_feed(feed("0.3.0").as_bytes(), "windows-x86_64", &running),
        Err(UpdateError::NoBuildHere { .. })
    ));
    assert!(matches!(
        read_feed(b"<html>", "darwin-aarch64", &running),
        Err(UpdateError::CouldNotCheck { .. })
    ));
    assert!(platform().contains('-'));
}

/// The version inside a bundle is the app's own Info.plist's, not a framework's inside it, and is read
/// under a long path too; a file that is not a bundle has none.
#[test]
fn the_version_inside_is_the_apps_own() {
    let t = TempDir::new("updates-inside").expect("temp");
    let at = t.path().join("a.tar.gz");
    std::fs::write(&at, bundle("0.3.1")).expect("write");
    assert_eq!(version_inside(&at).expect("version"), v("0.3.1"));
    let long = format!("{}.app", "A".repeat(90));
    std::fs::write(&at, bundle_named(&long, "1.4")).expect("write");
    assert_eq!(version_inside(&at).expect("version"), v("1.4.0"));
    std::fs::write(&at, b"not a bundle").expect("write");
    assert!(matches!(
        version_inside(&at),
        Err(UpdateError::NoVersionInside { .. })
    ));
}

// ---- the commands, against a stub feed ----

/// Updates whose feed is the stub's, with the invented key, running `running`.
async fn set_up(
    t: &TempDir,
    key: &TestKey,
    running: &str,
) -> (crate::core::Core, StubServer, Updates) {
    let core = testing::core(t);
    let stub = StubServer::start().await.expect("stub");
    // The stub stands in for the public release page the feed is on.
    let host = stub.host_port();
    core.call(move |app, _| {
        app.gateway().stand_in_for_public(host);
        Ok(())
    })
    .await
    .expect("stand-in");
    let setup = Setup::from(
        Some(&format!("{}/latest.json", stub.url())),
        Some(&key.public()),
    );
    (core, stub, Updates::new(setup, v(running)))
}

/// The feed offers `version`; the bundle at its address holds `inside`, signed by `signer`.
fn serve(stub: &StubServer, version: &str, inside: &str, signer: &TestKey) {
    let bytes = bundle(inside);
    let feed = serde_json::json!({
        "version": version,
        "platforms": {platform(): {
            "signature": signer.sign(&bytes),
            "url": format!("{}/Invented.app.tar.gz", stub.url()),
        }}
    });
    stub.respond_json("/latest.json", 200, &feed);
    stub.respond(
        "/Invented.app.tar.gz",
        200,
        "application/octet-stream",
        bytes,
    );
}

fn update_checks_logged(t: &TempDir) -> Vec<cc_egress::LogEntry> {
    JsonlFileSink::read_all(t.path().join("data").join(cc_app::OUTBOUND_LOG))
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.purpose == Purpose::UpdateCheck)
        .collect()
}

fn failure_of(view: &UpdatesView) -> &Failure {
    match &view.state {
        UpdateStateView::Failed { failure } => failure,
        other => panic!("not failed: {other:?}"),
    }
}

fn updates_folder(t: &TempDir) -> Vec<String> {
    std::fs::read_dir(t.path().join("data").join("updates"))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// Off by default: at launch nothing is read and nothing logged. Turned on, the launch check reads the
/// feed through the gateway, as the update check, and the outbound log records it.
#[tokio::test(flavor = "multi_thread")]
async fn the_feed_is_read_only_when_the_person_allows_or_asks_and_each_check_is_logged() {
    let t = TempDir::new("updates-consent").expect("temp");
    let key = TestKey::new(7);
    let (core, stub, updates) = set_up(&t, &key, "0.2.0").await;
    serve(&stub, "0.3.0", "0.3.0", &key);
    let view = updates.view(&core).await.expect("view");
    assert!(view.set_up);
    assert!(!view.automatic, "off until the person turns it on");
    assert_eq!(view.state, UpdateStateView::NotChecked);
    assert_eq!(updates.at_launch(&core).await.expect("launch"), None);
    assert!(stub.requests().is_empty(), "nothing read at launch");
    assert!(update_checks_logged(&t).is_empty());

    // Turned on: the launch check reads the feed.
    assert!(
        updates
            .set_automatic(&core, true)
            .await
            .expect("set")
            .automatic
    );
    let checked = updates
        .at_launch(&core)
        .await
        .expect("launch")
        .expect("checked");
    assert_eq!(
        checked.state,
        UpdateStateView::Available {
            version: "0.3.0".into(),
            notes: None
        }
    );
    assert!(checked.last_checked.is_some_and(|w| w.ends_with(" UTC")));
    let logged = update_checks_logged(&t);
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert_eq!(logged[0].host, stub.host_port().to_string());
    assert_eq!(stub.requests().len(), 1);

    // Turned off again, launch reads nothing; "Check now" still asks, and is logged.
    updates.set_automatic(&core, false).await.expect("set");
    assert_eq!(updates.at_launch(&core).await.expect("launch"), None);
    assert_eq!(stub.requests().len(), 1);
    updates.check_now(&core).await.expect("check");
    assert_eq!(update_checks_logged(&t).len(), 2);
}

/// A genuine newer version is downloaded through the gateway only when asked, its signature checked
/// and the version inside it read: it is kept in the data folder, ready.
#[tokio::test(flavor = "multi_thread")]
async fn a_genuine_newer_version_is_downloaded_and_checked() {
    let t = TempDir::new("updates-good").expect("temp");
    let key = TestKey::new(7);
    let (core, stub, updates) = set_up(&t, &key, "0.2.0").await;
    serve(&stub, "0.3.0", "0.3.0", &key);
    updates.check_now(&core).await.expect("check");
    assert_eq!(stub.requests().len(), 1, "the check downloads nothing");
    let view = updates.fetch_offered(&core).await.expect("download");
    match view.state {
        UpdateStateView::Ready { version, words } => {
            assert_eq!(version, "0.3.0");
            assert!(words.contains("signature checked"), "{words}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(updates_folder(&t), vec!["0.3.0-Invented.app.tar.gz"]);
}

/// A download with a bad signature, by another key or of other bytes, is deleted and not taken, and the
/// person is told.
#[tokio::test(flavor = "multi_thread")]
async fn a_bad_signature_is_refused_and_said() {
    let t = TempDir::new("updates-bad-sig").expect("temp");
    let key = TestKey::new(7);
    let (core, stub, updates) = set_up(&t, &key, "0.2.0").await;
    serve(&stub, "0.3.0", "0.3.0", &TestKey::new(9));
    updates.check_now(&core).await.expect("check");
    let view = updates.fetch_offered(&core).await.expect("download");
    let f = failure_of(&view);
    assert_eq!(f.problem, "desktop/update-bad-signature");
    assert!(f.message.contains("not installed"), "{}", f.message);
    assert!(updates_folder(&t).is_empty(), "the download was deleted");

    // Signed by our key, but the bytes served are not the ones signed.
    serve(&stub, "0.3.0", "0.3.0", &key);
    stub.respond(
        "/Invented.app.tar.gz",
        200,
        "application/octet-stream",
        bundle("0.3.0").into_iter().rev().collect::<Vec<u8>>(),
    );
    updates.check_now(&core).await.expect("check");
    let view = updates.fetch_offered(&core).await.expect("download");
    assert_eq!(failure_of(&view).problem, "desktop/update-bad-signature");
    assert!(updates_folder(&t).is_empty());
}

/// The feed is not signed: an older build, genuinely signed, offered as newer, is refused once the
/// version inside it is read, and the person is told which versions.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_version_offered_as_newer_is_refused_and_said() {
    let t = TempDir::new("updates-older").expect("temp");
    let key = TestKey::new(7);
    let (core, stub, updates) = set_up(&t, &key, "0.2.0").await;
    for inside in ["0.1.0", "0.2.0"] {
        serve(&stub, "9.0.0", inside, &key);
        updates.check_now(&core).await.expect("check");
        let view = updates.fetch_offered(&core).await.expect("download");
        let f = failure_of(&view);
        assert_eq!(f.problem, "desktop/update-not-newer");
        assert!(
            f.message.contains(&format!("version {inside}")) && f.message.contains("(0.2.0)"),
            "{}",
            f.message
        );
        assert!(updates_folder(&t).is_empty());
    }
}

/// A feed that cannot be reached is a failed check that changes nothing, naming when a check last worked.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreachable_feed_says_when_a_check_last_worked() {
    let t = TempDir::new("updates-unreachable").expect("temp");
    let key = TestKey::new(7);
    let (core, stub, _) = set_up(&t, &key, "0.2.0").await;
    serve(&stub, "0.2.0", "0.2.0", &key);
    let dead = unused_local_url().expect("port");
    let dead_host = cc_egress::HostPort::from_url(&dead).expect("host");
    core.call(move |app, _| {
        app.gateway().stand_in_for_public(dead_host);
        Ok(())
    })
    .await
    .expect("stand-in");
    let working = Updates::new(
        Setup::from(
            Some(&format!("{}/latest.json", stub.url())),
            Some(&key.public()),
        ),
        v("0.2.0"),
    );
    assert_eq!(
        working.check_now(&core).await.expect("check").state,
        UpdateStateView::UpToDate
    );
    let gone = Updates::new(
        Setup::from(Some(&format!("{dead}/latest.json")), Some(&key.public())),
        v("0.2.0"),
    );
    let view = gone.check_now(&core).await.expect("check");
    let f = failure_of(&view);
    assert_eq!(f.problem, "desktop/update-check-failed");
    assert!(
        f.message.starts_with("Couldn't check for updates")
            && f.message.contains("The last check that worked was"),
        "{}",
        f.message
    );
    // Nothing offered, so nothing to download.
    let view = gone.fetch_offered(&core).await.expect("download");
    assert_eq!(failure_of(&view).problem, "desktop/update-nothing-offered");
}

/// A build with no feed or no key built in never checks, and says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_build_with_no_key_says_updates_arent_set_up() {
    let t = TempDir::new("updates-none").expect("temp");
    let core = testing::core(&t);
    assert_eq!(
        Setup::from(Some("https://example.org/latest.json"), None),
        None
    );
    assert_eq!(Setup::from(Some(" "), Some("key")), None);
    let updates = Updates::new(None, v("0.2.0"));
    assert!(!updates.view(&core).await.expect("view").set_up);
    updates.set_automatic(&core, true).await.expect("set");
    assert_eq!(updates.at_launch(&core).await.expect("launch"), None);
    let view = updates.check_now(&core).await.expect("check");
    let f = failure_of(&view);
    assert_eq!(f.problem, "desktop/updates-not-set-up");
    assert_eq!(f.message, "Updates aren't set up in this build.");
    assert!(update_checks_logged(&t).is_empty());
}

/// The webview holds no updater permission: the window's capability grants none, no updater plugin is
/// configured or built in, and the window's bindings reach updates only through the app's own commands.
#[test]
fn the_webview_holds_no_updater_permission() {
    let cap: serde_json::Value =
        serde_json::from_str(include_str!("../../capabilities/main.json")).expect("capability");
    let perms = cap["permissions"].to_string();
    assert!(!perms.contains("updater"), "{perms}");
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).expect("conf");
    assert!(conf["plugins"]["updater"].is_null(), "{}", conf["plugins"]);
    let manifest = include_str!("../../Cargo.toml");
    assert!(!manifest.contains("tauri-plugin-updater"));
    let ts = include_str!("../../../ui/src/bindings.ts");
    assert!(!ts.contains("plugin:updater"));
    assert!(ts.contains("checkForUpdate") && ts.contains("downloadUpdate"));
}
