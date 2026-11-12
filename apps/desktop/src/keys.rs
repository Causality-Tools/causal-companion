//! The shell's side of the keys (S106, Product/Security/Data-at-Rest.md): only a composition root
//! touches the keychain or a hardware key, so the data key is unlocked here and handed to the app in
//! memory, a search engine's API key is reached through the search's own port, and what protects the data
//! key is kept for Settings to say.

use cc_app::{App, IfMissing};
use cc_catalogue::{Catalogued, Entry};
use cc_ipc::{Failure, KeyProtectionView};
use cc_keychain::{DataDirState, HardwareKey, Keychain, KeychainError, Protection, Unlocked};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use crate::core::{Core, HOLDER};

/// What the shell found when it unlocked the data key: what protects it, the keys themselves once the
/// data opened with them (so a recovery code can wrap them, S107), and whether the data stayed shut for
/// want of its key. Nothing until then.
#[derive(Debug, Clone, Default)]
pub struct KeyGuard(Arc<Found>);

#[derive(Debug, Default)]
struct Found {
    protection: OnceLock<Protection>,
    unlocked: OnceLock<Unlocked>,
    shut: OnceLock<Shut>,
}

/// Why the data stayed shut, where a recovery code mends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shut {
    /// The keychain's key is missing or damaged, or its hardware would not unwrap it.
    NoKey,
    /// The keychain's key works, and is another data folder's.
    AnotherKey,
}

impl KeyGuard {
    /// What protects the data key, once it has been unlocked.
    pub fn protection(&self) -> Option<Protection> {
        self.0.protection.get().copied()
    }

    /// The keys the data opened with, in memory, for a recovery code to wrap; none where it did not open.
    pub(crate) fn unlocked(&self) -> Option<&Unlocked> {
        self.0.unlocked.get()
    }

    /// Whether the data stayed shut because this computer has no key that opens it: the keychain's is
    /// missing or damaged, its hardware would not unwrap it, or the key it holds is another data folder's.
    /// A recovery code mends each of these.
    pub fn shut_for_want_of_its_key(&self) -> bool {
        self.0.shut.get().is_some()
    }

    /// Whether the data stayed shut because the keychain's key, which works, is another data folder's.
    /// A recovery replaces that key, so whatever it opens stays shut after it: the window says so
    /// before the person restores.
    pub fn holds_another_data_s_key(&self) -> bool {
        self.0.shut.get() == Some(&Shut::AnotherKey)
    }
}

/// Whether a recovery code mends what the keychain said: its key is not here, or cannot be used. One
/// that is locked or refused is opened by the person, and no code helps a computer with no keychain.
fn a_code_mends(e: &KeychainError) -> bool {
    match e {
        KeychainError::Missing { .. }
        | KeychainError::Damaged { .. }
        | KeychainError::NoHardware
        | KeychainError::Hardware { .. } => true,
        KeychainError::Refused { .. } | KeychainError::NoKeychain => false,
    }
}

/// Opens the data folder at `root` for the window with the keys unlocked from `keychain`, and from
/// `hardware` where the computer has a hardware key. A first run makes the keys; with data there a
/// missing key is refused, never made, since a new key could never open the existing files. What protects
/// the data key is kept in `guard`.
pub fn open(
    root: impl Into<PathBuf>,
    keychain: &dyn Keychain,
    hardware: Option<&dyn HardwareKey>,
    guard: &KeyGuard,
) -> Result<App, Failure> {
    let root = root.into();
    let state = match cc_app::data_folder(&root, IfMissing::Create)
        .map_err(crate::commands::open_failure)?
    {
        cc_app::DataFolder::Empty => DataDirState::Empty,
        cc_app::DataFolder::HasData => DataDirState::HasData,
    };
    let unlocked = cc_keychain::unlock(keychain, hardware, state).map_err(|e| {
        if a_code_mends(&e) {
            let _ = guard.0.shut.set(Shut::NoKey);
        }
        Failure::from(e.entry())
    })?;
    let _ = guard.0.protection.set(unlocked.protection);
    let keys = cc_app::Keys::new(
        *unlocked.data_key.as_bytes(),
        *unlocked.person_salt.as_bytes(),
    );
    match App::open(root, &keys, IfMissing::Create, HOLDER).map(|a| a.with_box_skills(box_skills()))
    {
        Ok(app) => {
            let _ = guard.0.unlocked.set(unlocked);
            // Scheduled tasks are approved under the keychain's approval key, so an approval holds from
            // one launch to the next (S114); with none, a task cannot be approved, and says so.
            Ok(match cc_keychain::approval_key(keychain) {
                Ok(key) => app.with_task_key(cc_app::ApprovalKey::new(*key.as_bytes())),
                Err(_) => app,
            })
        }
        Err(e) => {
            // The keychain's key is another data folder's: this one came from another computer.
            if matches!(e, cc_app::AppError::Store(cc_store::StoreError::WrongKey)) {
                let _ = guard.0.shut.set(Shut::AnotherKey);
            }
            Err(crate::commands::open_failure(e))
        }
    }
}

/// The shell's keychain behind the port a search engine's API key is kept and read through (S079). Only
/// a search engine's key passes: every other name is refused before the keychain is asked, so the handle
/// the app and the search hold reaches none of the keychain's other items (the data key, wrapped or not,
/// the person file's salt, the approval key).
pub struct SearchKeys(Arc<dyn Keychain>);

/// What every search engine's key is kept under: the only names [`SearchKeys`] serves.
const SEARCH_KEY: &str = "search-key-";

impl SearchKeys {
    pub fn new(keychain: Arc<dyn Keychain>) -> Self {
        Self(keychain)
    }

    /// The keychain, for `name` alone when it is a search engine's key.
    fn keychain(&self, name: &str) -> Result<&dyn Keychain, String> {
        match name.strip_prefix(SEARCH_KEY) {
            Some(engine) if !engine.is_empty() => Ok(self.0.as_ref()),
            _ => Err("only a search engine's key is kept or read here".into()),
        }
    }
}

/// Why the keychain refused, in its own words; never a secret.
fn why(e: KeychainError) -> String {
    match e {
        KeychainError::Refused { reason } => reason,
        other => other.to_string(),
    }
}

impl cc_app::SearchKeys for SearchKeys {
    fn get(&self, name: &str) -> Result<Option<cc_app::SearchSecret>, String> {
        self.keychain(name)?.get(name).map_err(why)
    }

    fn put(&self, name: &str, secret: &[u8]) -> Result<(), String> {
        self.keychain(name)?.put(name, secret).map_err(why)
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        self.keychain(name)?.delete(name).map_err(why)
    }
}

/// What protects the data key, for Settings › Security: whether a hardware key wraps it, and where none
/// does, what protects it instead, in words. Where the data could not be opened, that is what is said.
pub async fn key_protection(core: &Core, guard: &KeyGuard) -> Result<KeyProtectionView, Failure> {
    core.call(|_, _| Ok(())).await?;
    let protection = guard.protection().ok_or_else(|| {
        Failure::from(Entry::new(
            "shell/key-protection-unknown",
            "What protects your data's key could not be read.",
            "Quit the app and open it again.",
        ))
    })?;
    Ok(KeyProtectionView {
        hardware: protection == Protection::Hardware,
        words: protection.words().to_string(),
    })
}

/// Where the skills in the box ship (S220): in the app bundle's resources, beside the program; in a
/// development build, the repository's own `skills/` folder.
pub(crate) fn box_skills() -> std::path::PathBuf {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("../Resources/skills")))
        .filter(|d| d.is_dir());
    bundled.unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills"))
}
