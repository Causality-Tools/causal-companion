//! Updates (S112, ADR 0040, ADR 0099): checked only when the person allows or asks, and only genuine.
//!
//! - The feed is Tauri's static `latest.json`, read through the egress gateway as [`Purpose::UpdateCheck`],
//!   so the outbound log records every check. Nothing is read unless the person's setting allows it at
//!   launch or they press "Check now".
//! - A newer version is downloaded only when the person asks, through the gateway as an agreed download,
//!   into the data folder's `updates` folder.
//! - The download's minisign signature (Tauri's updater format) is checked against the public key built
//!   into this build, then the version inside the signed bundle is read: the feed itself is not signed,
//!   so an older build offered as newer is refused there, and said.
//! - A build with no feed or no key built in (`CC_UPDATE_FEED`, `CC_UPDATE_KEY` at build time) never
//!   checks: "Updates aren't set up in this build".
//!
//! Installing a checked download waits for a signed build. The window holds no updater permission:
//! everything here runs in the core, behind the commands in `commands`.

use crate::commands::fail;
use crate::core::Core;
use base64::Engine;
use blake2::{Blake2b512, Digest};
use cc_catalogue::{Catalogued, Entry};
use cc_egress::{Gateway, OutboundRequest, Purpose};
use cc_ipc::{Failure, UpdateStateView, UpdatesView};
use futures_util::StreamExt;
use semver::Version;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Where updates come from and the key they must be signed with, as this build was given them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    /// The address of `latest.json`.
    pub feed: String,
    /// The updater's public key: minisign's public key file, or that file in base64 as Tauri takes it.
    pub key: String,
}

impl Setup {
    /// The feed and key built into this build, if both were: `CC_UPDATE_FEED` and `CC_UPDATE_KEY`.
    pub fn built_in() -> Option<Self> {
        Self::from(option_env!("CC_UPDATE_FEED"), option_env!("CC_UPDATE_KEY"))
    }

    /// A setup from a feed and a key, when both are given and not blank.
    pub fn from(feed: Option<&str>, key: Option<&str>) -> Option<Self> {
        let given = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        Some(Self {
            feed: given(feed)?,
            key: given(key)?,
        })
    }
}

/// Why an update could not be checked, fetched or taken. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    /// This build has no feed or no key.
    NotSetUp,
    /// The feed could not be reached or read; `last` is when a check last succeeded.
    CouldNotCheck { why: String, last: Option<String> },
    /// The feed offers nothing for this computer.
    NoBuildHere { platform: String },
    /// Nothing has been offered to download: check first.
    NothingOffered,
    /// The download did not arrive whole.
    CouldNotDownload { why: String },
    /// The download's signature is bad, missing, or by another key. It was deleted.
    BadSignature { why: String },
    /// The version inside the signed download is not newer than the one running. It was deleted.
    NotNewer { inside: String, running: String },
    /// The version inside the signed download could not be read. It was deleted.
    NoVersionInside { why: String },
    /// The data folder could not be written.
    Disk { why: String },
}

impl Catalogued for UpdateError {
    fn entry(&self) -> Entry {
        let nothing_changed = "Nothing was installed and nothing on this computer changed.";
        match self {
            UpdateError::NotSetUp => Entry::new(
                "desktop/updates-not-set-up",
                "Updates aren't set up in this build.",
                "A release build checks for updates; this one never does.",
            ),
            UpdateError::CouldNotCheck { why, last } => Entry::new(
                "desktop/update-check-failed",
                match last {
                    Some(when) => format!(
                        "Couldn't check for updates ({why}). The last check that worked was {when}."
                    ),
                    None => format!("Couldn't check for updates ({why})."),
                },
                format!("{nothing_changed} Try again later."),
            ),
            UpdateError::NoBuildHere { platform } => Entry::new(
                "desktop/update-not-for-this-computer",
                format!("The update feed has no build for this computer ({platform})."),
                format!("{nothing_changed} Check again later."),
            ),
            UpdateError::NothingOffered => Entry::new(
                "desktop/update-nothing-offered",
                "No newer version has been found to download.",
                "Press Check now first.",
            ),
            UpdateError::CouldNotDownload { why } => Entry::new(
                "desktop/update-download-failed",
                format!("The update couldn't be downloaded ({why})."),
                format!("{nothing_changed} Try again later."),
            ),
            UpdateError::BadSignature { why } => Entry::new(
                "desktop/update-bad-signature",
                format!(
                    "The downloaded update failed its signature check ({why}), so it was deleted and not installed."
                ),
                "Nothing on this computer changed. If it happens again, the feed may have been tampered with: report it.",
            ),
            UpdateError::NotNewer { inside, running } => Entry::new(
                "desktop/update-not-newer",
                format!(
                    "The downloaded update is version {inside}, which is not newer than this one ({running}), so it was deleted and not installed."
                ),
                "Nothing on this computer changed. An older version offered as newer is never taken.",
            ),
            UpdateError::NoVersionInside { why } => Entry::new(
                "desktop/update-no-version-inside",
                format!(
                    "The version inside the downloaded update couldn't be read ({why}), so it was deleted and not installed."
                ),
                format!("{nothing_changed} Check again later."),
            ),
            UpdateError::Disk { why } => Entry::new(
                "desktop/update-disk",
                format!("The update couldn't be saved in the data folder ({why})."),
                "Check the disk has space, then try again.",
            ),
        }
    }
}

// ---- the feed ----

/// A newer version the feed offers this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub version: Version,
    pub notes: Option<String>,
    pub url: String,
    /// The minisign signature of the file at `url`, as the feed gives it.
    pub signature: String,
}

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checked {
    UpToDate,
    Newer(Offer),
}

#[derive(Deserialize)]
struct Feed {
    version: String,
    notes: Option<String>,
    platforms: BTreeMap<String, FeedEntry>,
}

#[derive(Deserialize)]
struct FeedEntry {
    signature: String,
    url: String,
}

/// This computer as Tauri's feed names it: `darwin-aarch64`, `linux-x86_64`, `windows-x86_64`.
pub fn platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    format!("{os}-{}", std::env::consts::ARCH)
}

/// A version as a feed or a bundle writes it: `1.2.3`, `v1.2.3`, or `1.2` taken as `1.2.0`.
pub fn version_of(s: &str) -> Option<Version> {
    let s = s.trim().trim_start_matches('v');
    Version::parse(s)
        .ok()
        .or_else(|| Version::parse(&format!("{s}.0")).ok())
}

/// Reads `latest.json` for `platform`, against the version running.
pub fn read_feed(body: &[u8], platform: &str, running: &Version) -> Result<Checked, UpdateError> {
    let bad = |why: String| UpdateError::CouldNotCheck { why, last: None };
    let feed: Feed = serde_json::from_slice(body)
        .map_err(|e| bad(format!("the feed is not one the app reads: {e}")))?;
    let version = version_of(&feed.version)
        .ok_or_else(|| bad(format!("the feed's version `{}` is not one", feed.version)))?;
    if version <= *running {
        return Ok(Checked::UpToDate);
    }
    let entry = feed
        .platforms
        .get(platform)
        .ok_or_else(|| UpdateError::NoBuildHere {
            platform: platform.to_string(),
        })?;
    Ok(Checked::Newer(Offer {
        version,
        notes: feed.notes.filter(|n| !n.trim().is_empty()),
        url: entry.url.clone(),
        signature: entry.signature.clone(),
    }))
}

/// Reads the feed through the gateway, as the update check, and says whether it offers a newer version.
pub async fn check(
    gateway: &Gateway,
    setup: &Setup,
    running: &Version,
) -> Result<Checked, UpdateError> {
    let failed = |why: String| UpdateError::CouldNotCheck { why, last: None };
    let got = gateway
        .send(OutboundRequest::get(&setup.feed, Purpose::UpdateCheck))
        .await
        .map_err(|e| failed(e.to_string()))?;
    if !got.is_success() {
        return Err(failed(format!("the feed answered {}", got.status)));
    }
    read_feed(&got.body, &platform(), running)
}

// ---- the download ----

/// A download whose signature is good and whose version inside is newer than the one running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// The version read inside the signed bundle.
    pub version: Version,
    pub path: PathBuf,
}

/// Downloads `offer` into `dir` through the gateway, checks its signature against the setup's key and
/// reads the version inside it. Anything refused is deleted, and the error says why.
pub async fn fetch(
    gateway: &Gateway,
    setup: &Setup,
    running: &Version,
    offer: &Offer,
    dir: &Path,
) -> Result<Fetched, UpdateError> {
    // The key and the signature are read before anything is downloaded.
    let key = PublicKey::decode(&setup.key).map_err(|why| UpdateError::BadSignature {
        why: format!("this build's key is not one: {why}"),
    })?;
    let signature =
        SignatureBox::decode(&offer.signature).map_err(|why| UpdateError::BadSignature { why })?;
    let disk = |e: std::io::Error| UpdateError::Disk { why: e.to_string() };
    std::fs::create_dir_all(dir).map_err(disk)?;
    let name = file_name(&offer.url);
    let part = dir.join(format!("{name}.part"));
    download(gateway, &offer.url, &part)
        .await
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })?;
    let checked = {
        let part = part.clone();
        let running = running.clone();
        tokio::task::spawn_blocking(move || {
            signature.verify_file(&key, &part)?;
            let inside = version_inside(&part)?;
            if inside <= running {
                return Err(UpdateError::NotNewer {
                    inside: inside.to_string(),
                    running: running.to_string(),
                });
            }
            Ok(inside)
        })
        .await
        .map_err(|e| UpdateError::Disk { why: e.to_string() })
        .and_then(|r| r)
    };
    let version = match checked {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    let path = dir.join(format!("{version}-{name}"));
    std::fs::rename(&part, &path).map_err(disk)?;
    Ok(Fetched { version, path })
}

/// The last part of an address's path, kept to safe characters: the downloaded file's name.
fn file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let last = path.rsplit('/').next().unwrap_or_default();
    let safe: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe = safe.trim_start_matches('.').to_string();
    if safe.is_empty() {
        "update".into()
    } else {
        safe
    }
}

async fn download(gateway: &Gateway, url: &str, to: &Path) -> Result<(), UpdateError> {
    let failed = |why: String| UpdateError::CouldNotDownload { why };
    let mut got = gateway
        .stream(OutboundRequest::get(url, Purpose::Download))
        .await
        .map_err(|e| failed(e.to_string()))?;
    if !got.is_success() {
        return Err(failed(format!("the host answered {}", got.status)));
    }
    let disk = |e: std::io::Error| UpdateError::Disk { why: e.to_string() };
    let mut file = std::fs::File::create(to).map_err(disk)?;
    while let Some(chunk) = got.next().await {
        let chunk = chunk.map_err(|e| failed(e.to_string()))?;
        file.write_all(&chunk).map_err(disk)?;
    }
    file.sync_all().map_err(disk)
}

// ---- minisign, as Tauri's updater signs ----

/// A minisign public key: its id and its Ed25519 key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    id: [u8; 8],
    key: [u8; 32],
}

/// A minisign signature: of the file itself (`Ed`) or of its BLAKE2b-512 hash (`ED`), with a trusted
/// comment that a second signature covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureBox {
    prehashed: bool,
    id: [u8; 8],
    signature: [u8; 64],
    trusted: String,
    global: [u8; 64],
}

fn b64(s: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .map_err(|e| format!("not base64: {e}"))
}

/// The text of a minisign box: as given, or decoded when given in base64 as Tauri gives it.
fn box_text(s: &str) -> String {
    let s = s.trim();
    if s.contains('\n') {
        return s.to_string();
    }
    b64(s)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .filter(|t| t.contains('\n'))
        .unwrap_or_else(|| s.to_string())
}

/// The lines of a box that are not its untrusted comment.
fn box_lines(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty() && !l.starts_with("untrusted comment:"))
        .collect()
}

impl PublicKey {
    /// Reads a key: minisign's public key file, that file in base64, or its one line of base64.
    pub fn decode(s: &str) -> Result<Self, String> {
        let text = box_text(s);
        let line = box_lines(&text)
            .first()
            .copied()
            .ok_or("it is empty")?
            .to_string();
        let raw = b64(&line)?;
        if raw.len() != 42 || &raw[..2] != b"Ed" {
            return Err("it is not a minisign Ed25519 public key".into());
        }
        let mut id = [0; 8];
        id.copy_from_slice(&raw[2..10]);
        let mut key = [0; 32];
        key.copy_from_slice(&raw[10..]);
        Ok(Self { id, key })
    }

    fn verifies(&self, message: &[u8], signature: &[u8; 64]) -> bool {
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &self.key)
            .verify(message, signature)
            .is_ok()
    }
}

impl SignatureBox {
    /// Reads a signature: minisign's signature file, or that file in base64 as Tauri's feed gives it.
    pub fn decode(s: &str) -> Result<Self, String> {
        let text = box_text(s);
        let lines = box_lines(&text);
        let [sig, trusted, global] = lines[..] else {
            return Err("it is not a minisign signature".into());
        };
        let raw = b64(sig)?;
        let prehashed = match raw.get(..2) {
            Some(b"Ed") => false,
            Some(b"ED") => true,
            _ => return Err("it is not a minisign Ed25519 signature".into()),
        };
        if raw.len() != 74 {
            return Err("its signature is the wrong length".into());
        }
        let trusted = trusted
            .strip_prefix("trusted comment: ")
            .ok_or("it has no trusted comment")?
            .to_string();
        let global_raw = b64(global)?;
        let global: [u8; 64] = global_raw
            .try_into()
            .map_err(|_| "its comment's signature is the wrong length".to_string())?;
        let mut id = [0; 8];
        id.copy_from_slice(&raw[2..10]);
        let mut signature = [0; 64];
        signature.copy_from_slice(&raw[10..]);
        Ok(Self {
            prehashed,
            id,
            signature,
            trusted,
            global,
        })
    }

    /// The comment the signature's second part covers.
    pub fn trusted_comment(&self) -> &str {
        &self.trusted
    }

    /// Checks the signature of `data` and of the trusted comment, both by `key`.
    pub fn verify(&self, key: &PublicKey, data: &[u8]) -> Result<(), UpdateError> {
        self.verify_with(key, &mut std::io::Cursor::new(data))
    }

    /// [`SignatureBox::verify`] for a file, read in pieces when the signature is of its hash.
    pub fn verify_file(&self, key: &PublicKey, path: &Path) -> Result<(), UpdateError> {
        let mut file =
            std::fs::File::open(path).map_err(|e| UpdateError::Disk { why: e.to_string() })?;
        self.verify_with(key, &mut file)
    }

    fn verify_with(&self, key: &PublicKey, data: &mut impl Read) -> Result<(), UpdateError> {
        let bad = |why: &str| UpdateError::BadSignature { why: why.into() };
        if self.id != key.id {
            return Err(bad("it was signed with another key"));
        }
        let disk = |e: std::io::Error| UpdateError::Disk { why: e.to_string() };
        let message = if self.prehashed {
            let mut hasher = Blake2b512::new();
            let mut buf = vec![0; 64 * 1024];
            loop {
                let n = data.read(&mut buf).map_err(disk)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            hasher.finalize().to_vec()
        } else {
            let mut all = Vec::new();
            data.read_to_end(&mut all).map_err(disk)?;
            all
        };
        if !key.verifies(&message, &self.signature) {
            return Err(bad("the file is not what was signed"));
        }
        let mut covered = self.signature.to_vec();
        covered.extend_from_slice(self.trusted.as_bytes());
        if !key.verifies(&covered, &self.global) {
            return Err(bad("its trusted comment is not what was signed"));
        }
        Ok(())
    }
}

// ---- the version inside the signed bundle ----

/// The most an `Info.plist` may hold before it is not taken as one.
const MAX_PLIST: u64 = 1024 * 1024;

/// The version inside a downloaded bundle: a macOS update is the app as a `.tar.gz`, its version in the
/// app's `Contents/Info.plist` (`CFBundleShortVersionString`). Linux's and Windows' bundles come with
/// their packages; until then their version cannot be read, and they are refused.
pub fn version_inside(path: &Path) -> Result<Version, UpdateError> {
    let none = |why: String| UpdateError::NoVersionInside { why };
    let file = std::fs::File::open(path).map_err(|e| UpdateError::Disk { why: e.to_string() })?;
    let plist = info_plist_in(flate2::read::GzDecoder::new(file)).map_err(none)?;
    #[derive(Deserialize)]
    struct Info {
        #[serde(rename = "CFBundleShortVersionString")]
        short: Option<String>,
        #[serde(rename = "CFBundleVersion")]
        build: Option<String>,
    }
    let info: Info =
        plist::from_bytes(&plist).map_err(|e| none(format!("its Info.plist is not one: {e}")))?;
    let written = info
        .short
        .or(info.build)
        .ok_or_else(|| none("its Info.plist names no version".into()))?;
    version_of(&written).ok_or_else(|| none(format!("`{written}` is not a version")))
}

/// Whether a path in the archive is the top app's `Info.plist`: `<name>.app/Contents/Info.plist`.
fn is_app_info_plist(path: &str) -> bool {
    let path = path.trim_start_matches("./");
    let parts: Vec<&str> = path.split('/').collect();
    matches!(parts[..], [app, "Contents", "Info.plist"] if app.ends_with(".app"))
}

/// Finds the top app's `Info.plist` in a tar stream and returns its bytes.
fn info_plist_in(mut tar: impl Read) -> Result<Vec<u8>, String> {
    let unreadable = |e: std::io::Error| format!("it is not a bundle the app reads: {e}");
    let mut long_name: Option<String> = None;
    loop {
        let mut header = [0u8; 512];
        if let Err(e) = tar.read_exact(&mut header) {
            return Err(unreadable(e));
        }
        if header.iter().all(|b| *b == 0) {
            return Err("it holds no app's Info.plist".into());
        }
        let size = tar_size(&header[124..136]).ok_or("it is not a bundle the app reads")?;
        let padded = size.div_ceil(512) * 512;
        let kind = header[156];
        let name = match long_name.take() {
            Some(n) => n,
            None => {
                let field = |r: std::ops::Range<usize>| {
                    let b = &header[r];
                    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
                    String::from_utf8_lossy(&b[..end]).into_owned()
                };
                let (name, prefix) = (field(0..100), field(345..500));
                if &header[257..262] == b"ustar" && header[262] == 0 && !prefix.is_empty() {
                    format!("{prefix}/{name}")
                } else {
                    name
                }
            }
        };
        match kind {
            // A GNU long name, or a POSIX extended header naming the next entry's path.
            b'L' | b'x' if size <= MAX_PLIST => {
                let mut body = vec![0; usize::try_from(size).unwrap_or(0)];
                tar.read_exact(&mut body).map_err(unreadable)?;
                skip(&mut tar, padded - size).map_err(unreadable)?;
                long_name = if kind == b'L' {
                    let end = body.iter().position(|c| *c == 0).unwrap_or(body.len());
                    Some(String::from_utf8_lossy(&body[..end]).into_owned())
                } else {
                    pax_path(&body)
                };
            }
            b'0' | 0 if is_app_info_plist(&name) => {
                if size > MAX_PLIST {
                    return Err("its Info.plist is too large to be one".into());
                }
                let mut body = vec![0; usize::try_from(size).unwrap_or(0)];
                tar.read_exact(&mut body).map_err(unreadable)?;
                return Ok(body);
            }
            _ => skip(&mut tar, padded).map_err(unreadable)?,
        }
    }
}

/// A tar size field: octal, or base-256 when its first byte has the high bit.
fn tar_size(field: &[u8]) -> Option<u64> {
    if field[0] & 0x80 != 0 {
        return field[1..]
            .iter()
            .try_fold(u64::from(field[0] & 0x7f), |n, b| {
                n.checked_mul(256)?.checked_add(u64::from(*b))
            });
    }
    let text: String = field
        .iter()
        .take_while(|b| **b != 0)
        .map(|b| *b as char)
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(text, 8).ok()
}

/// The `path` record of a POSIX extended header (`<len> path=<value>\n`).
fn pax_path(body: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(body);
    text.lines().find_map(|record| {
        let (_, kv) = record.split_once(' ')?;
        kv.strip_prefix("path=").map(String::from)
    })
}

fn skip(r: &mut impl Read, n: u64) -> std::io::Result<()> {
    let copied = std::io::copy(&mut r.take(n), &mut std::io::sink())?;
    if copied == n {
        Ok(())
    } else {
        Err(std::io::ErrorKind::UnexpectedEof.into())
    }
}

// ---- what the window's commands do ----

/// The person's choice to check at launch: `on`, or anything else for off, the default.
pub const AUTOMATIC: &str = "updates.automatic";
/// When a check last reached the feed, as an ISO 8601 UTC time.
pub const LAST_CHECKED: &str = "updates.last-checked";

/// Updates as the app holds them while it runs: where the last check or download left things, the
/// offer a download takes, and the gateway and folder it uses, found once.
pub struct Updates {
    setup: Option<Setup>,
    running: Version,
    held: Mutex<Held>,
    way_out: OnceLock<(Gateway, PathBuf)>,
}

struct Held {
    state: UpdateStateView,
    offer: Option<Offer>,
}

impl Updates {
    /// Updates for this build: its feed and key, and its own version.
    pub fn for_this_build() -> Self {
        Self::new(
            Setup::built_in(),
            version_of(env!("CARGO_PKG_VERSION")).unwrap_or_else(|| Version::new(0, 0, 0)),
        )
    }

    pub fn new(setup: Option<Setup>, running: Version) -> Self {
        Self {
            setup,
            running,
            held: Mutex::new(Held {
                state: UpdateStateView::NotChecked,
                offer: None,
            }),
            way_out: OnceLock::new(),
        }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn set_state(&self, state: UpdateStateView, offer: Option<Option<Offer>>) {
        let mut held = self.held();
        held.state = state;
        if let Some(offer) = offer {
            held.offer = offer;
        }
    }

    /// What Settings › About shows.
    pub async fn view(&self, core: &Core) -> Result<UpdatesView, Failure> {
        let (automatic, last) = core
            .read(|reader| {
                let person = reader.person();
                let automatic = person.setting(AUTOMATIC).map_err(fail)?.as_deref() == Some("on");
                let last = person.setting(LAST_CHECKED).map_err(fail)?;
                Ok((automatic, last))
            })
            .await?;
        Ok(UpdatesView {
            set_up: self.setup.is_some(),
            automatic,
            running: self.running.to_string(),
            last_checked: last.as_deref().map(when_words),
            state: self.held().state.clone(),
        })
    }

    /// Records the person's choice to check at launch.
    pub async fn set_automatic(&self, core: &Core, on: bool) -> Result<UpdatesView, Failure> {
        core.read(move |reader| {
            reader
                .person()
                .set_setting(AUTOMATIC, if on { "on" } else { "off" })
                .map_err(fail)
        })
        .await?;
        self.view(core).await
    }

    /// At launch: checks only when the person's setting allows it, and otherwise reads nothing.
    pub async fn at_launch(&self, core: &Core) -> Result<Option<UpdatesView>, Failure> {
        if self.setup.is_none() || !self.view(core).await?.automatic {
            return Ok(None);
        }
        self.check_now(core).await.map(Some)
    }

    /// "Check now": reads the feed through the gateway, as the update check, which the outbound log records.
    pub async fn check_now(&self, core: &Core) -> Result<UpdatesView, Failure> {
        let Some(setup) = self.setup.clone() else {
            self.set_state(failed(UpdateError::NotSetUp), Some(None));
            return self.view(core).await;
        };
        let (gateway, _) = self.way_out(core).await?;
        match check(&gateway, &setup, &self.running).await {
            Ok(found) => {
                let now = cc_app::utc_now_iso();
                core.read(move |reader| {
                    reader
                        .person()
                        .set_setting(LAST_CHECKED, &now)
                        .map_err(fail)
                })
                .await?;
                match found {
                    Checked::UpToDate => self.set_state(UpdateStateView::UpToDate, Some(None)),
                    Checked::Newer(offer) => self.set_state(
                        UpdateStateView::Available {
                            version: offer.version.to_string(),
                            notes: offer.notes.clone(),
                        },
                        Some(Some(offer)),
                    ),
                }
            }
            Err(UpdateError::CouldNotCheck { why, .. }) => {
                let last = self.view(core).await?.last_checked;
                self.set_state(failed(UpdateError::CouldNotCheck { why, last }), Some(None));
            }
            Err(e) => self.set_state(failed(e), Some(None)),
        }
        self.view(core).await
    }

    /// "Download and check": downloads the version the last check offered, through the gateway, checks its
    /// signature and reads the version inside it. A refused download is deleted, and the state says why.
    pub async fn fetch_offered(&self, core: &Core) -> Result<UpdatesView, Failure> {
        let Some(setup) = self.setup.clone() else {
            self.set_state(failed(UpdateError::NotSetUp), Some(None));
            return self.view(core).await;
        };
        let Some(offer) = self.held().offer.clone() else {
            self.set_state(failed(UpdateError::NothingOffered), None);
            return self.view(core).await;
        };
        let (gateway, dir) = self.way_out(core).await?;
        match fetch(&gateway, &setup, &self.running, &offer, &dir).await {
            Ok(got) => self.set_state(
                UpdateStateView::Ready {
                    version: got.version.to_string(),
                    words: format!(
                        "Version {} is downloaded and its signature checked. Installing it comes with a signed release build.",
                        got.version
                    ),
                },
                None,
            ),
            Err(e) => self.set_state(failed(e), Some(None)),
        }
        self.view(core).await
    }

    /// The gateway (with its own connections, for the shell's runtime) and the folder downloads go in.
    async fn way_out(&self, core: &Core) -> Result<(Gateway, PathBuf), Failure> {
        if let Some(found) = self.way_out.get() {
            return Ok(found.clone());
        }
        let found = core
            .call(|app, _| {
                let gateway = app.gateway().with_own_pool().map_err(fail)?;
                Ok((gateway, app.data_dir().root().join("updates")))
            })
            .await?;
        Ok(self.way_out.get_or_init(|| found).clone())
    }
}

fn failed(e: UpdateError) -> UpdateStateView {
    UpdateStateView::Failed {
        failure: e.entry().into(),
    }
}

/// An ISO 8601 UTC time in words: `2026-11-11T14:02:03Z` as `2026-11-11 14:02 UTC`.
fn when_words(iso: &str) -> String {
    match (iso.get(..10), iso.get(11..16)) {
        (Some(day), Some(time)) => format!("{day} {time} UTC"),
        _ => iso.to_string(),
    }
}

#[cfg(test)]
mod tests;
