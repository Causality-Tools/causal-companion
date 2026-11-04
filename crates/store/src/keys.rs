//! Keys: the person's data key, and a key per database file derived from it with a salt.
//!
//! `FileKey = HKDF-SHA256(data key, salt, "causal-companion file key v1:" + file id)`. Without the salt the key
//! cannot be derived again, which is how deleting a project erases it (Product/Security/Data-at-Rest.md).

use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop};

/// The person's 256-bit data key. Never printed; wiped from memory when dropped.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct Key([u8; 32]);

impl Key {
    /// A fresh random key, made once at first run.
    pub fn generate() -> Self {
        Self(random_bytes::<32>())
    }
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(…)")
    }
}

/// The key one database file is encrypted under.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct FileKey([u8; 32]);

impl FileKey {
    pub fn derive(data_key: &Key, file_id: &str, salt: &[u8; 32]) -> Self {
        let hk = Hkdf::<Sha256>::new(Some(salt), data_key.as_bytes());
        let mut out = [0u8; 32];
        let info = format!("causal-companion file key v1:{file_id}");
        // A 32-byte output is always within HKDF-SHA256's limit.
        hk.expand(info.as_bytes(), &mut out)
            .unwrap_or_else(|_| unreachable!("32 bytes is a valid length"));
        Self(out)
    }

    /// SQLCipher's raw-key form: the key is used as is, with no passphrase derivation.
    pub(crate) fn sqlcipher_pragma(&self) -> String {
        format!("x'{}'", hex::encode(self.0))
    }
}

impl std::fmt::Debug for FileKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileKey(…)")
    }
}

/// `N` random bytes from the operating system.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b)
        .unwrap_or_else(|e| panic!("the operating system gave no randomness: {e}"));
    b
}

/// `n` random bytes as lower-case hex.
pub(crate) fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b)
        .unwrap_or_else(|e| panic!("the operating system gave no randomness: {e}"));
    hex::encode(b)
}
