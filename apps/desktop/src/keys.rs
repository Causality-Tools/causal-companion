//! The shell's side of the keys (S106, Product/Security/Data-at-Rest.md): only a composition root
//! touches the keychain or a hardware key, so the data key is unlocked here and handed to the app in
//! memory, a search engine's API key is reached through the search's own port, and what protects the data
//! key is kept for Settings to say.

use cc_app::{App, IfMissing};
use cc_catalogue::{Catalogued, Entry};
use cc_ipc::{Failure, KeyProtectionView};
use cc_keychain::{DataDirState, HardwareKey, Keychain, KeychainError, Protection};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use crate::core::{Core, HOLDER};

/// What protects the data key, as the shell found when it unlocked it: nothing until then.
#[derive(Debug, Clone, Default)]
pub struct KeyGuard(Arc<OnceLock<Protection>>);

impl KeyGuard {
    /// What protects the data key, once it has been unlocked.
    pub fn protection(&self) -> Option<Protection> {
        self.0.get().copied()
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
    let unlocked =
        cc_keychain::unlock(keychain, hardware, state).map_err(|e| Failure::from(e.entry()))?;
    let _ = guard.0.set(unlocked.protection);
    let keys = cc_app::Keys::new(
        *unlocked.data_key.as_bytes(),
        *unlocked.person_salt.as_bytes(),
    );
    App::open(root, &keys, IfMissing::Create, HOLDER).map_err(crate::commands::open_failure)
}

/// The shell's keychain behind the port a search engine's API key is kept and read through (S079), so
/// the app and the search never touch the keychain itself.
pub struct SearchKeys(pub Arc<dyn Keychain>);

/// Why the keychain refused, in its own words; never a secret.
fn why(e: KeychainError) -> String {
    match e {
        KeychainError::Refused { reason } => reason,
        other => other.to_string(),
    }
}

impl cc_app::SearchKeys for SearchKeys {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.0
            .get(name)
            .map(|kept| kept.map(|k| k.to_vec()))
            .map_err(why)
    }

    fn put(&self, name: &str, secret: &[u8]) -> Result<(), String> {
        self.0.put(name, secret).map_err(why)
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        self.0.delete(name).map_err(why)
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
