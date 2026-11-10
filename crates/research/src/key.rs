//! A search engine's API key (Brave's): kept in the keychain under its own name and read from there each
//! time a search runs, never kept in the person's file, a setting or a log (Product/Security/
//! Supply-Chain.md, named exceptions). Nothing here prints it: errors carry why, never the key.

use crate::ResearchError;
use cc_keychain::{Keychain, KeychainError};

/// The keychain item Brave Search's API key is kept under.
pub const BRAVE_KEY: &str = "search-key-brave";

/// The longest key kept, in characters: Brave's are 31.
const KEY_MAX: usize = 512;

fn refused(e: KeychainError) -> ResearchError {
    ResearchError::Keychain {
        reason: match e {
            KeychainError::Refused { reason } => reason,
            other => other.to_string(),
        },
    }
}

/// Keeps a pasted Brave Search API key in the keychain, or removes it with `None`. Spaces and line breaks
/// around it are dropped; an empty key, or one holding a space or anything but printable ASCII, is
/// refused before the keychain is asked, since no header could carry it.
pub fn set_brave_key(keychain: &dyn Keychain, key: Option<&str>) -> Result<(), ResearchError> {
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
pub fn has_brave_key(keychain: &dyn Keychain) -> Result<bool, ResearchError> {
    Ok(brave_key(keychain)?.is_some())
}

/// The key as a search sends it; none when the keychain holds none, or one no header could carry.
pub(crate) fn brave_key(keychain: &dyn Keychain) -> Result<Option<String>, ResearchError> {
    let Some(bytes) = keychain.get(BRAVE_KEY).map_err(refused)? else {
        return Ok(None);
    };
    Ok(std::str::from_utf8(&bytes)
        .ok()
        .map(str::trim)
        .filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_graphic()))
        .map(str::to_string))
}
