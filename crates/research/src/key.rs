//! A search engine's API key (Brave's): kept in the keychain under its own name and read from there each
//! time a search runs, never kept in the person's file, a setting or a log (Product/Security/
//! Privacy-and-Security.md, named exceptions). Nothing here prints it: errors carry why, never the key.

use crate::ResearchError;

/// Where a search engine's API key is kept: a secret by name. The shell's keychain is behind it, and only
/// the shell touches that (Architecture.md, Dependency direction), so this crate knows the port
/// alone. A refusal carries why in plain words, never a secret.
pub trait KeyStore: Send + Sync {
    /// The secret kept under `name`; none when there is none.
    fn get(&self, name: &str) -> Result<Option<Secret>, String>;
    /// Keeps `secret` under `name`, in place of any kept before.
    fn put(&self, name: &str, secret: &[u8]) -> Result<(), String>;
    /// Removes what is kept under `name`; removing nothing is no error.
    fn delete(&self, name: &str) -> Result<(), String>;
}

/// A secret as a [`KeyStore`] hands it over: its bytes are wiped from memory when it is dropped.
pub type Secret = zeroize::Zeroizing<Vec<u8>>;

/// The keychain item Brave Search's API key is kept under.
pub const BRAVE_KEY: &str = "search-key-brave";

/// The longest key kept, in characters: Brave's are 31.
const KEY_MAX: usize = 512;

fn refused(reason: String) -> ResearchError {
    ResearchError::Keychain { reason }
}

/// Keeps a pasted Brave Search API key in the keychain, or removes it with `None`. Spaces and line breaks
/// around it are dropped; an empty key, or one holding a space or anything but printable ASCII, is
/// refused before the keychain is asked, since no header could carry it.
pub fn set_brave_key(keychain: &dyn KeyStore, key: Option<&str>) -> Result<(), ResearchError> {
    let Some(pasted) = key else {
        return keychain.delete(BRAVE_KEY).map_err(refused);
    };
    let key = pasted.trim();
    let why = if key.is_empty() {
        Some("it is empty")
    } else if key.chars().count() > KEY_MAX {
        Some("it is far longer than a key")
    } else if !key.chars().all(|c| c.is_ascii_graphic()) {
        Some("it holds a space, a line break or a character no key has")
    } else {
        None
    };
    match why {
        Some(why) => Err(ResearchError::BadKey { why }),
        None => keychain.put(BRAVE_KEY, key.as_bytes()).map_err(refused),
    }
}

/// Whether the keychain holds a Brave Search API key.
pub fn has_brave_key(keychain: &dyn KeyStore) -> Result<bool, ResearchError> {
    Ok(brave_key(keychain)?.is_some())
}

/// The key as a search sends it; none when the keychain holds none, or one no header could carry.
pub(crate) fn brave_key(keychain: &dyn KeyStore) -> Result<Option<String>, ResearchError> {
    let Some(bytes) = keychain.get(BRAVE_KEY).map_err(refused)? else {
        return Ok(None);
    };
    Ok(std::str::from_utf8(&bytes)
        .ok()
        .map(str::trim)
        .filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_graphic()))
        .map(str::to_string))
}

/// A key store in memory, for tests: it never touches a keychain. `refusing` makes one that answers every
/// request as a locked keychain would.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
pub struct MemoryKeys {
    items: std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>,
    refusal: Option<String>,
}

#[cfg(any(test, feature = "test-support"))]
impl MemoryKeys {
    pub fn new() -> Self {
        Self::default()
    }

    /// A store that refuses every request with `reason`.
    pub fn refusing(reason: &str) -> Self {
        Self {
            items: Default::default(),
            refusal: Some(reason.to_string()),
        }
    }

    /// Whether a secret is kept under `name`.
    pub fn contains(&self, name: &str) -> bool {
        self.items().contains_key(name)
    }

    fn items(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, Vec<u8>>> {
        // A test that panicked while holding the lock leaves the map as it was; carry on with it.
        self.items.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn check(&self) -> Result<(), String> {
        self.refusal.clone().map_or(Ok(()), Err)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl KeyStore for MemoryKeys {
    fn get(&self, name: &str) -> Result<Option<Secret>, String> {
        self.check()?;
        Ok(self.items().get(name).cloned().map(Secret::new))
    }

    fn put(&self, name: &str, secret: &[u8]) -> Result<(), String> {
        self.check()?;
        self.items().insert(name.to_string(), secret.to_vec());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        self.check()?;
        self.items().remove(name);
        Ok(())
    }
}
