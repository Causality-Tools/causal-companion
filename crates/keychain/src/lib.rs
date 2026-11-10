//! The single owner of the system keychain, used by both composition roots (the app and `harness`).
//!
//! It keeps three items, by name (Product/Security/Data-at-Rest.md, Keys):
//!
//! - [`DATA_KEY`]: the person's 256-bit data key, made at first run. Every file key is derived from it.
//! - [`PERSON_SALT`]: the salt of the person's own file, kept beside the data key.
//! - [`APPROVAL_KEY`]: the key that signs approvals, made on first use.
//!
//! A search engine's API key is kept here too, under a name of its own that `cc-research` holds: the one
//! secret that is the person's own account elsewhere, never made here (Product/Security/Supply-Chain.md).
//!
//! [`Keychain`] is the port: get, put and delete a secret by name. [`system_keychain`] is the real one (the
//! macOS keychain); `MockKeychain` (feature `mock`) is for tests, which never touch the real keychain.
//!
//! [`HardwareKey`] is the port for a key the computer's secure hardware holds: where there is one,
//! [`unlock`] keeps the data key only wrapped by it ([`DATA_KEY_WRAPPED`]), and wraps a key kept unwrapped
//! before. [`Unlocked::protection`] says what guards the data key as it was just read, for Settings to say
//! ([`Protection`]).
//!
//! [`recovery`] is the recovery code (S107): a second copy of the data key and the person file's salt,
//! sealed under a key derived from a code the person keeps, in a file in the data folder. On a new
//! computer the code reads them back and they are kept in its keychain, wrapped by its hardware.
//!
//! Only a composition root may depend on this crate (the gate's owner rule, `cargo xtask deps`): it unlocks
//! the keys and hands them to the app in memory, so no other crate touches the keychain or a hardware key.
//!
//! Not yet: a [`HardwareKey`] of the system's ([`system_hardware_key`] gives none). A Secure Enclave key
//! needs the signed app's keychain entitlement, and a TPM seal a Linux build. Until then the keychain alone
//! guards the data key, the fallback Data-at-Rest names for a machine without the hardware.

#[cfg(any(test, feature = "mock"))]
mod mock;
#[cfg(any(test, feature = "mock"))]
pub use mock::{MockHardwareKey, MockKeychain};

// The development keychain writes keys to plain files: it must never reach a release build.
#[cfg(all(feature = "dev-keychain", not(debug_assertions)))]
compile_error!(
    "The dev-keychain feature keeps keys in plain files and is for development builds only; build a release without it."
);

#[cfg(feature = "dev-keychain")]
mod dev;
#[cfg(feature = "dev-keychain")]
pub use dev::DevKeychain;

pub mod recovery;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::MacKeychain;

use cc_catalogue::{Catalogued, Entry};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// The data key's item, where no hardware key wraps it.
pub const DATA_KEY: &str = "data-key";
/// The data key wrapped by a hardware key: only that hardware unwraps it.
pub const DATA_KEY_WRAPPED: &str = "data-key-wrapped";
/// The person file's salt.
pub const PERSON_SALT: &str = "person-salt";
/// The approval signing key's item.
pub const APPROVAL_KEY: &str = "approval-key";

/// The service the app's items are filed under: the app's bundle identifier.
pub const APP_SERVICE: &str = "tools.causality.companion";

/// Why the keychain could not give what was asked. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeychainError {
    /// The item should be there, because the data is, and it is not.
    #[error("the keychain holds no {item}")]
    Missing { item: &'static str },
    /// The item is there but is not 32 bytes.
    #[error("the keychain's {item} is damaged")]
    Damaged { item: &'static str },
    /// The keychain refused: locked, the person said no, or no one is there to ask.
    #[error("the keychain refused: {reason}")]
    Refused { reason: String },
    /// This platform has no keychain the app can use yet.
    #[error("this computer has no keychain the app can use")]
    NoKeychain,
    /// The data key is kept wrapped by a hardware key, and this computer has none.
    #[error("the hardware key that wraps the data key is not here")]
    NoHardware,
    /// The hardware would not unwrap the data key: another computer's wrapped it, or it refused.
    #[error("the hardware would not unwrap the data key: {reason}")]
    Hardware { reason: String },
}

impl Catalogued for KeychainError {
    fn entry(&self) -> Entry {
        match self {
            KeychainError::Missing { .. } => Entry::new(
                "keychain/missing",
                "This computer can't unlock your data: its key is missing from the keychain.",
                "Use your recovery code.",
            ),
            KeychainError::Damaged { .. } => Entry::new(
                "keychain/damaged",
                "This computer can't unlock your data: its key in the keychain is damaged.",
                "Use your recovery code.",
            ),
            KeychainError::Refused { reason } => Entry::new(
                "keychain/refused",
                format!(
                    "This computer can't unlock your data: the keychain would not hand over its key ({reason})."
                ),
                "Unlock your keychain and allow the app when asked, then try again.",
            ),
            KeychainError::NoKeychain => Entry::new(
                "keychain/none",
                "This computer can't unlock your data: it has no keychain the app can use yet.",
                "Run it on a Mac for now; unlocking with your recovery code on other computers is still to come.",
            ),
            KeychainError::NoHardware => Entry::new(
                "keychain/hardware-missing",
                "This computer can't unlock your data: its key is wrapped by secure hardware that is not here.",
                "Use your recovery code.",
            ),
            KeychainError::Hardware { reason } => Entry::new(
                "keychain/hardware",
                format!(
                    "This computer can't unlock your data: its secure hardware would not unwrap the key ({reason})."
                ),
                "Use your recovery code.",
            ),
        }
    }
}

pub type Result<T> = std::result::Result<T, KeychainError>;

/// The port: a secret by name. Getting an item that is not there is `Ok(None)`; deleting one is no error.
pub trait Keychain: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>>;
    fn put(&self, name: &str, secret: &[u8]) -> Result<()>;
    fn delete(&self, name: &str) -> Result<()>;
    /// What guards a secret kept here as it is, with no hardware key wrapping it: the keychain alone,
    /// unless this is the development build's plain files.
    fn guards(&self) -> Protection {
        Protection::KeychainAlone
    }
}

/// What guards the data key on this computer (Product/Security/Data-at-Rest.md, Platforms). Settings says
/// it, so a person whose computer has no secure hardware knows what protects the key instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    /// A key the secure hardware holds wraps it; the keychain keeps only the wrapped copy.
    Hardware,
    /// The keychain alone: no hardware key wraps it.
    KeychainAlone,
    /// Plain files in the data folder: a development build, for scratch data only.
    PlainFiles,
}

impl Protection {
    /// What protects the data key, in the words Settings shows.
    pub fn words(self) -> &'static str {
        match self {
            Protection::Hardware => {
                "Your data is encrypted, and its key is wrapped by this computer's secure hardware: \
                 a copy of the disk cannot be opened on another computer."
            }
            Protection::KeychainAlone => {
                "Your data is encrypted, and its key is kept in this computer's keychain, which opens \
                 when you log in. No secure hardware key wraps it, so the keychain alone protects it."
            }
            Protection::PlainFiles => {
                "This is a development build: the key to your data is in a plain file in the data \
                 folder, so nothing protects it. Never use it for real data."
            }
        }
    }
}

/// The port for a key the computer's secure hardware holds and never gives up (a Secure Enclave key, a
/// TPM's): it wraps the data key, and only the same hardware unwraps it, so a copied disk and its keychain
/// are useless elsewhere.
pub trait HardwareKey: Send + Sync {
    /// `secret`, wrapped: safe to keep in the keychain.
    fn wrap(&self, secret: &[u8]) -> Result<Vec<u8>>;
    /// What `wrapped` holds; refused for what another computer's hardware wrapped.
    fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>>;
}

/// The hardware key of the computer this runs on, where it has one the app can use. None yet on every
/// platform: the Secure Enclave key needs the signed app's keychain entitlement, the TPM seal a Linux
/// build. The keychain alone then guards the data key, and [`Unlocked::protection`] says so.
pub fn system_hardware_key() -> Option<Box<dyn HardwareKey>> {
    None
}

/// The keychain of the computer this runs on. Nothing is read until it is asked.
pub fn system_keychain() -> Box<dyn Keychain> {
    #[cfg(target_os = "macos")]
    {
        Box::new(MacKeychain::new(APP_SERVICE))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Box::new(NoKeychain)
    }
}

/// A platform with no keychain the app can use yet: every request says so.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoKeychain;

impl Keychain for NoKeychain {
    fn get(&self, _: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        Err(KeychainError::NoKeychain)
    }
    fn put(&self, _: &str, _: &[u8]) -> Result<()> {
        Err(KeychainError::NoKeychain)
    }
    fn delete(&self, _: &str) -> Result<()> {
        Err(KeychainError::NoKeychain)
    }
}

/// 32 secret bytes. Never printed; wiped from memory when dropped.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct Secret32([u8; 32]);

impl Secret32 {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
    fn random() -> Self {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b)
            .unwrap_or_else(|e| panic!("the operating system gave no randomness: {e}"));
        Self(b)
    }
}

impl std::fmt::Debug for Secret32 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret32(…)")
    }
}

/// Whether the data directory already holds the person's file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataDirState {
    /// First run: the keys are made if the keychain does not hold them yet.
    Empty,
    /// The data exists, so its keys must too; a missing one is refused, never replaced.
    HasData,
}

/// What opening the person's file needs: the data key and that file's salt, in memory, and what guards
/// the data key where it is kept.
#[derive(Debug, Clone)]
pub struct Unlocked {
    pub data_key: Secret32,
    pub person_salt: Secret32,
    /// What guards the data key as it was just read or made.
    pub protection: Protection,
}

/// The data key and the person file's salt. On first run they are made and stored; afterwards they are read,
/// and a missing one is refused, since a new key could never open the existing files.
///
/// With `hardware`, the data key is kept only wrapped by it: a new key is wrapped before it is stored, and
/// one kept unwrapped before is wrapped and its unwrapped copy deleted, each only once the wrapped copy
/// kept is seen to unwrap to the same key. Where that cannot be done the key stays with the keychain
/// alone, and `protection` says so. A wrapped key with no hardware here, or one this hardware will not
/// unwrap, is refused, never replaced, unless its unwrapped copy is still kept, which then opens the data.
pub fn unlock(
    keychain: &dyn Keychain,
    hardware: Option<&dyn HardwareKey>,
    state: DataDirState,
) -> Result<Unlocked> {
    let (data_key, protection) = data_key(keychain, hardware, state)?;
    let person_salt = match state {
        DataDirState::Empty => get_or_create(keychain, PERSON_SALT)?,
        DataDirState::HasData => {
            read(keychain, PERSON_SALT)?.ok_or(KeychainError::Missing { item: PERSON_SALT })?
        }
    };
    Ok(Unlocked {
        data_key,
        person_salt,
        protection,
    })
}

/// The data key, and what guards it: unwrapped by the hardware where a wrapped copy is kept, else read
/// from the keychain (or made, on a first run) and wrapped where there is hardware to wrap it.
///
/// The unwrapped copy is the one a wrapped copy was made from, so while it is still kept it is the key:
/// it opens the data where the hardware is missing or refuses, and it is deleted only once the wrapped
/// copy, read back from the keychain, unwraps to the same key.
fn data_key(
    keychain: &dyn Keychain,
    hardware: Option<&dyn HardwareKey>,
    state: DataDirState,
) -> Result<(Secret32, Protection)> {
    if let Some(wrapped) = keychain.get(DATA_KEY_WRAPPED)? {
        let unwrapped = hardware
            .ok_or(KeychainError::NoHardware)
            .and_then(|h| h.unwrap(&wrapped))
            .and_then(|bytes| secret32(&bytes, DATA_KEY_WRAPPED));
        // An unwrapped copy left behind (its delete failed once, or the wrapped copy would not unwrap
        // and could not be removed): while it is there, the keychain alone is what guards the key.
        let left = keychain
            .get(DATA_KEY)?
            .and_then(|bytes| secret32(&bytes, DATA_KEY).ok());
        return match (unwrapped, left) {
            (Ok(key), Some(left)) if left == key => Ok(without_the_copy(keychain, key)),
            (unwrapped, Some(left)) => {
                // A wrapped copy that unwraps to another key could never open the data: it is removed
                // where it can be, so the next unlock wraps the key again.
                if unwrapped.is_ok() {
                    let _ = keychain.delete(DATA_KEY_WRAPPED);
                }
                Ok((left, keychain.guards()))
            }
            // No copy that is a key: one that is damaged is no use, and is deleted where it can be.
            (Ok(key), None) => Ok(without_the_copy(keychain, key)),
            (Err(e), None) => Err(e),
        };
    }
    let kept = read(keychain, DATA_KEY)?;
    let key = match (kept.clone(), state) {
        (Some(key), _) => key,
        (None, DataDirState::Empty) => Secret32::random(),
        (None, DataDirState::HasData) => return Err(KeychainError::Missing { item: DATA_KEY }),
    };
    if hardware.is_some_and(|h| keep_wrapped(keychain, h, &key)) {
        return Ok(without_the_copy(keychain, key));
    }
    if kept.is_none() {
        keychain.put(DATA_KEY, key.as_bytes())?;
    }
    Ok((key, keychain.guards()))
}

/// Wraps `key` and keeps the wrapped copy, then reads that copy back and unwraps it: true only when what
/// the keychain now holds unwraps to the same key, so the unwrapped copy is never given up for a wrapped
/// one that could not open the data. A wrapped copy that fails the check is removed.
fn keep_wrapped(keychain: &dyn Keychain, hardware: &dyn HardwareKey, key: &Secret32) -> bool {
    let holds = hardware
        .wrap(key.as_bytes())
        .and_then(|wrapped| keychain.put(DATA_KEY_WRAPPED, &wrapped))
        .and_then(|()| keychain.get(DATA_KEY_WRAPPED))
        .and_then(|kept| {
            kept.ok_or(KeychainError::Missing {
                item: DATA_KEY_WRAPPED,
            })
        })
        .and_then(|kept| hardware.unwrap(&kept))
        .is_ok_and(|unwrapped| unwrapped.as_slice() == key.as_bytes());
    if !holds {
        // Best effort: where it stays, the unwrapped copy beside it is still the key.
        let _ = keychain.delete(DATA_KEY_WRAPPED);
    }
    holds
}

/// `key`, held wrapped, with any unwrapped copy deleted: the hardware guards it, unless the copy could
/// not be deleted, when the keychain alone still does.
fn without_the_copy(keychain: &dyn Keychain, key: Secret32) -> (Secret32, Protection) {
    let left = !matches!(keychain.get(DATA_KEY), Ok(None)) && keychain.delete(DATA_KEY).is_err();
    let protection = if left {
        keychain.guards()
    } else {
        Protection::Hardware
    };
    (key, protection)
}

/// The approval signing key, made and stored on first use. A new one only voids earlier approvals, which
/// then fail closed, so it is safe to make whenever it is missing.
pub fn approval_key(keychain: &dyn Keychain) -> Result<Secret32> {
    get_or_create(keychain, APPROVAL_KEY)
}

fn get_or_create(keychain: &dyn Keychain, item: &'static str) -> Result<Secret32> {
    if let Some(s) = read(keychain, item)? {
        return Ok(s);
    }
    let s = Secret32::random();
    keychain.put(item, s.as_bytes())?;
    Ok(s)
}

fn read(keychain: &dyn Keychain, item: &'static str) -> Result<Option<Secret32>> {
    let Some(bytes) = keychain.get(item)? else {
        return Ok(None);
    };
    secret32(&bytes, item).map(Some)
}

/// `bytes` as a key: refused as damaged unless it is 32 bytes.
fn secret32(bytes: &[u8], item: &'static str) -> Result<Secret32> {
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| KeychainError::Damaged { item })?;
    Ok(Secret32::from_bytes(arr))
}

#[cfg(test)]
mod tests;
