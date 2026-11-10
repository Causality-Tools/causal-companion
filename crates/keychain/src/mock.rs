//! A keychain in memory, and a stand-in for a hardware key, for tests and examples. Neither touches the
//! real keychain or any hardware.

use crate::{HardwareKey, Keychain, KeychainError, Protection, Result};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use zeroize::Zeroizing;

/// A keychain held in memory. `refusing` makes one that answers every request as a locked keychain would.
#[derive(Debug, Default)]
pub struct MockKeychain {
    items: Mutex<HashMap<String, Zeroizing<Vec<u8>>>>,
    refusal: Option<String>,
    keeps_all: bool,
    plain_files: bool,
}

impl MockKeychain {
    pub fn new() -> Self {
        Self::default()
    }

    /// A keychain that refuses every request with `reason`.
    pub fn refusing(reason: &str) -> Self {
        Self {
            items: Mutex::default(),
            refusal: Some(reason.to_string()),
            ..Self::default()
        }
    }

    /// A keychain that keeps what it is given but refuses every delete, as one that failed part way.
    pub fn never_deleting() -> Self {
        Self {
            keeps_all: true,
            ..Self::default()
        }
    }

    /// A keychain that says of itself what a development build's plain files do: nothing guards a key
    /// kept here.
    pub fn plain_files() -> Self {
        Self {
            plain_files: true,
            ..Self::default()
        }
    }

    /// Whether an item is held.
    pub fn contains(&self, name: &str) -> bool {
        self.items().contains_key(name)
    }

    fn items(&self) -> MutexGuard<'_, HashMap<String, Zeroizing<Vec<u8>>>> {
        // A test that panicked while holding the lock leaves the map as it was; carry on with it.
        self.items.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn check(&self) -> Result<()> {
        match &self.refusal {
            Some(reason) => Err(KeychainError::Refused {
                reason: reason.clone(),
            }),
            None => Ok(()),
        }
    }
}

impl Keychain for MockKeychain {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        self.check()?;
        Ok(self.items().get(name).cloned())
    }

    fn put(&self, name: &str, secret: &[u8]) -> Result<()> {
        self.check()?;
        self.items()
            .insert(name.to_string(), Zeroizing::new(secret.to_vec()));
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<()> {
        self.check()?;
        if self.keeps_all {
            return Err(KeychainError::Refused {
                reason: "nothing is deleted here".into(),
            });
        }
        self.items().remove(name);
        Ok(())
    }

    fn guards(&self) -> Protection {
        if self.plain_files {
            Protection::PlainFiles
        } else {
            Protection::KeychainAlone
        }
    }
}

/// A stand-in for one computer's hardware key. Each one made is another computer's: it unwraps only what
/// it wrapped itself. Nothing about it is secure; it holds the port's contract for tests.
#[derive(Debug)]
pub struct MockHardwareKey {
    pad: [u8; 32],
    refusal: Option<String>,
    faulty: bool,
}

impl Default for MockHardwareKey {
    fn default() -> Self {
        Self::new()
    }
}

impl MockHardwareKey {
    pub fn new() -> Self {
        Self {
            pad: *crate::Secret32::random().as_bytes(),
            refusal: None,
            faulty: false,
        }
    }

    /// Hardware with a fault: what it wraps unwraps without complaint, to something else.
    pub fn faulty() -> Self {
        Self {
            faulty: true,
            ..Self::new()
        }
    }

    /// Hardware that refuses to wrap or unwrap, with `reason`.
    pub fn refusing(reason: &str) -> Self {
        Self {
            refusal: Some(reason.to_string()),
            ..Self::new()
        }
    }

    fn check(&self) -> Result<()> {
        match &self.refusal {
            Some(reason) => Err(KeychainError::Hardware {
                reason: reason.clone(),
            }),
            None => Ok(()),
        }
    }

    fn mixed(&self, bytes: &[u8]) -> Vec<u8> {
        bytes
            .iter()
            .zip(self.pad.iter().cycle())
            .map(|(b, p)| b ^ p)
            .collect()
    }
}

impl HardwareKey for MockHardwareKey {
    /// The pad's first eight bytes, to tell whose it is, then the secret mixed with the pad.
    fn wrap(&self, secret: &[u8]) -> Result<Vec<u8>> {
        self.check()?;
        let mut out = self.pad[..8].to_vec();
        out.extend(self.mixed(secret));
        if self.faulty
            && let Some(last) = out.last_mut()
        {
            *last ^= 1;
        }
        Ok(out)
    }

    fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        self.check()?;
        match wrapped.split_at_checked(8) {
            Some((whose, mixed)) if whose == &self.pad[..8] => {
                Ok(Zeroizing::new(self.mixed(mixed)))
            }
            _ => Err(KeychainError::Hardware {
                reason: "another computer's hardware wrapped it".into(),
            }),
        }
    }
}
