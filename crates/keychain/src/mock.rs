//! A keychain in memory, for tests and examples. It never touches the real keychain.

use crate::{Keychain, KeychainError, Result};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use zeroize::Zeroizing;

/// A keychain held in memory. `refusing` makes one that answers every request as a locked keychain would.
#[derive(Debug, Default)]
pub struct MockKeychain {
    items: Mutex<HashMap<String, Zeroizing<Vec<u8>>>>,
    refusal: Option<String>,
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
        self.items().remove(name);
        Ok(())
    }
}
