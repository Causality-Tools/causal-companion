//! The keys the app is handed, in memory only (Product/Security/Data-at-Rest.md).
//!
//! Only a composition root touches the keychain or a hardware key (Product/Code-Layout.md, Dependency
//! direction; the gate's owner rule). It unlocks the data key at launch and hands it over here, so this
//! crate and those under it never ask a keychain for it and never see where it is kept.

use crate::{AppError, IfMissing, Result};
use cc_store::{DataDir, Key};
use std::path::PathBuf;

/// What opening the person's file needs: the data key every file key is derived from, and that file's
/// salt. Held in memory, never printed, and the data key is wiped when dropped.
#[derive(Clone)]
pub struct Keys {
    pub(crate) data_key: Key,
    pub(crate) person_salt: [u8; 32],
}

impl Keys {
    /// The keys as the shell unlocked them.
    pub fn new(data_key: [u8; 32], person_salt: [u8; 32]) -> Self {
        Self {
            data_key: Key::from_bytes(data_key),
            person_salt,
        }
    }

    /// Fresh random keys, for tests: a test's data folder is opened with these and never a keychain.
    #[cfg(any(test, feature = "test-support"))]
    pub fn generate() -> Self {
        Self {
            data_key: Key::generate(),
            person_salt: *Key::generate().as_bytes(),
        }
    }
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keys(…)")
    }
}

/// Whether a data folder already holds the person's file: what whoever unlocks its keys must know first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataFolder {
    /// The first run: the keys may be made.
    Empty,
    /// The data exists, so its keys must too: a missing one is refused, never made, since a new key could
    /// never open the existing files.
    HasData,
}

/// What the data folder at `root` holds, asked by a composition root before it unlocks the keys. With
/// [`IfMissing::Refuse`] missing data is refused here, so the keychain is never asked for nothing.
pub fn data_folder(root: impl Into<PathBuf>, if_missing: IfMissing) -> Result<DataFolder> {
    let dir = DataDir::new(root);
    if dir.person_db().exists() {
        Ok(DataFolder::HasData)
    } else if if_missing == IfMissing::Create {
        Ok(DataFolder::Empty)
    } else {
        Err(AppError::NoData(dir.root().to_path_buf()))
    }
}

/// Whether `keys` open the person's file in the data folder at `root`: asked by a composition root before
/// it keeps keys read back with a recovery code (S107), so a code for other data changes nothing. A
/// folder with no data is refused, and keys that do not open the file are the store's wrong key.
pub fn opens_with(root: impl Into<PathBuf>, keys: &Keys) -> Result<()> {
    let dir = DataDir::new(root);
    data_folder(dir.root(), IfMissing::Refuse)?;
    cc_store::PersonStore::open(&dir, &keys.data_key, &keys.person_salt)?;
    Ok(())
}
