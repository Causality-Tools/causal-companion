//! The recovery code (S107, Product/Security/Data-at-Rest.md, Recovery): a backup that gets the data back
//! on a new computer, never a sign-in.
//!
//! - [`RecoveryCode`] is 128 random bits, shown as 7 groups of 5 characters in Crockford's base 32 (no
//!   I, L, O or U). Each group's first four characters carry the code and its fifth checks them, so a
//!   mistyped code is told before anything is derived from it.
//! - The recovery key is derived from the code with Argon2id (RFC 9106's second recommended setting)
//!   and a salt of the file's own, and is never
//!   stored. It seals a second copy of the data key and the person file's salt (ChaCha20-Poly1305) into
//!   the recovery file, [`FILE`], kept in the data folder so it travels with the data it opens. The file
//!   ends with a checksum of its own bytes, so one damaged in a copy is told from a code that does not match.
//! - [`new_code`] makes a code and its file, and replaces an older file only once the new one, read back
//!   from the disk, is seen to open under the new code: from then on the old code opens nothing.
//! - [`open`] reads the keys back with a typed code; [`keep`] puts them into this computer's keychain,
//!   wrapped by its hardware key where it has one, and makes a new code in place of the old.

use crate::{
    DATA_KEY, DATA_KEY_WRAPPED, DataDirState, HardwareKey, Keychain, KeychainError, PERSON_SALT,
    Secret32, Unlocked,
};
use cc_catalogue::{Catalogued, Entry};
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// The recovery file's name, in the data folder.
pub const FILE: &str = "recovery.key";

/// Where the data folder at `root` keeps its recovery file.
pub fn file(root: &Path) -> PathBuf {
    root.join(FILE)
}

/// Whether the data folder at `root` has a recovery file, so a code was made for it.
pub fn kept(root: &Path) -> bool {
    file(root).exists()
}

/// Why a recovery code could not be made, or could not give the data back. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecoveryError {
    /// The code is mistyped, or is not the one that wraps this data: an older one, or another folder's.
    #[error("the recovery code does not match")]
    WrongCode,
    /// The data folder holds no recovery file, so no code can open it.
    #[error("the data folder has no recovery file")]
    NoFile,
    /// The recovery file is not one this app wrote, is cut short, or its bytes have changed since it was
    /// written: its own checksum does not hold.
    #[error("the recovery file is damaged")]
    Damaged,
    /// The recovery file could not be read.
    #[error("the recovery file could not be read: {reason}")]
    Unread { reason: String },
    /// A new code's file could not be written, or did not read back as written; the file kept before,
    /// if any, is as it was.
    #[error("a new recovery code could not be kept: {reason}")]
    NotKept { reason: String },
    /// The keychain would not take the keys, or gave back others.
    #[error(transparent)]
    Keychain(#[from] KeychainError),
}

impl Catalogued for RecoveryError {
    fn entry(&self) -> Entry {
        match self {
            RecoveryError::WrongCode => Entry::new(
                "recovery/wrong-code",
                "That code doesn't match.",
                "Check it against the code you kept, group by group, and type it again. A code that a newer one replaced no longer works.",
            ),
            RecoveryError::NoFile => Entry::new(
                "recovery/no-file",
                "There is nothing here for a recovery code to open: the data folder has no recovery file.",
                "Copy the whole data folder from your old computer or its backup, then try again.",
            ),
            RecoveryError::Damaged => Entry::new(
                "recovery/damaged",
                "The recovery file in the data folder is damaged, so no code can open it.",
                "Copy the whole data folder again from your old computer or its backup, then try again.",
            ),
            RecoveryError::Unread { reason } => Entry::new(
                "recovery/unread",
                format!("The recovery file in the data folder could not be read ({reason})."),
                "Check the data folder can be read, then try again.",
            ),
            RecoveryError::NotKept { reason } => Entry::new(
                "recovery/not-kept",
                format!("A new recovery code could not be kept ({reason})."),
                "Check the data folder can be written to and the disk is not full, then quit the app and open it again. A code you already have still works.",
            ),
            RecoveryError::Keychain(e) => e.entry(),
        }
    }
}

type Result<T> = std::result::Result<T, RecoveryError>;

/// Crockford's base 32: the digits and the letters without I, L, O and U.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// The code's random bits, in bytes.
const CODE_BYTES: usize = 16;
/// The groups shown, and the characters in each: four that carry the code, then one that checks them.
const GROUPS: usize = 7;
const GROUP: usize = 5;
const CARRIED: usize = GROUP - 1;
/// The characters shown: 7 groups of 5.
const CHARS: usize = GROUPS * GROUP;
/// The bits the carrying characters hold, 5 each: the code's 128, then 12 that check the whole code.
const CARRIED_BITS: usize = GROUPS * CARRIED * 5;
const CARRIED_BYTES: usize = CARRIED_BITS.div_ceil(8);

/// A recovery code: 128 random bits. Never printed by `Debug`; wiped from memory when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct RecoveryCode(Zeroizing<[u8; CODE_BYTES]>);

impl std::fmt::Debug for RecoveryCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryCode(…)")
    }
}

impl RecoveryCode {
    fn random() -> Self {
        Self(Zeroizing::new(random()))
    }

    /// The code as the person keeps it: 7 groups of 5 characters, with a hyphen between groups.
    pub fn groups(&self) -> Zeroizing<String> {
        let chars = self.chars();
        let mut out = Zeroizing::new(String::with_capacity(CHARS + GROUPS));
        for (i, c) in chars.iter().enumerate() {
            if i > 0 && i % GROUP == 0 {
                out.push('-');
            }
            out.push(char::from(*c));
        }
        out
    }

    /// The code a person typed: in either case, with or without the hyphens or spaces, and with the
    /// letters Crockford's alphabet leaves out read as the digits they look like (O as 0, I and L as 1).
    /// Anything else, a wrong length, a group whose check character does not hold or a code whose own
    /// check does not is a code that does not match.
    pub fn parse(typed: &str) -> Result<Self> {
        let mut values = Zeroizing::new([0u8; CHARS]);
        let mut n = 0;
        for c in typed.chars() {
            if c == '-' || c.is_whitespace() {
                continue;
            }
            let c = match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            let value = u8::try_from(c)
                .ok()
                .and_then(|b| ALPHABET.iter().position(|a| *a == b));
            match value {
                Some(v) if n < CHARS => values[n] = v as u8,
                _ => return Err(RecoveryError::WrongCode),
            }
            n += 1;
        }
        if n != CHARS {
            return Err(RecoveryError::WrongCode);
        }
        // The carrying characters' bits, 5 each, in order: the code is the first 128.
        let mut carried = Zeroizing::new([0u8; CARRIED_BYTES]);
        for g in 0..GROUPS {
            for i in 0..CARRIED {
                let v = values[g * GROUP + i];
                for b in 0..5 {
                    let bit = (g * CARRIED + i) * 5 + b;
                    if v >> (4 - b) & 1 == 1 {
                        carried[bit / 8] |= 1 << (7 - bit % 8);
                    }
                }
            }
        }
        let mut code = [0u8; CODE_BYTES];
        code.copy_from_slice(&carried[..CODE_BYTES]);
        let code = Self(Zeroizing::new(code));
        // Every check holds when the code shows as exactly what was typed.
        let shown = code.chars();
        let typed = values.map(|v| ALPHABET[usize::from(v)]);
        if *shown == typed {
            Ok(code)
        } else {
            Err(RecoveryError::WrongCode)
        }
    }

    /// The 35 characters. Each group's first four carry 20 bits: the code's 128 bits, then the first 12
    /// bits of a SHA-256 over the code, which check the whole. Each group's fifth checks its four
    /// ([`group_check`]).
    fn chars(&self) -> Zeroizing<[u8; CHARS]> {
        let mut carried = Zeroizing::new([0u8; CARRIED_BYTES]);
        carried[..CODE_BYTES].copy_from_slice(self.0.as_slice());
        let mut hashed = Zeroizing::new(Vec::with_capacity(CHECKSUM_OF.len() + CODE_BYTES));
        hashed.extend_from_slice(CHECKSUM_OF);
        hashed.extend_from_slice(self.0.as_slice());
        let sum = ring::digest::digest(&ring::digest::SHA256, &hashed);
        // The 12 bits after the code's 128: a byte, then the top half of the next.
        carried[CODE_BYTES] = sum.as_ref()[0];
        carried[CODE_BYTES + 1] = sum.as_ref()[1] & 0xF0;
        let mut chars = Zeroizing::new([0u8; CHARS]);
        for g in 0..GROUPS {
            let mut four = Zeroizing::new([0u8; CARRIED]);
            for (i, v) in four.iter_mut().enumerate() {
                for b in 0..5 {
                    let bit = (g * CARRIED + i) * 5 + b;
                    *v = *v << 1 | (carried[bit / 8] >> (7 - bit % 8) & 1);
                }
                chars[g * GROUP + i] = ALPHABET[usize::from(*v)];
            }
            chars[g * GROUP + CARRIED] = ALPHABET[usize::from(group_check(g, &four))];
        }
        chars
    }
}

/// The value of a group's check character: the group's place, plus its four values each times an odd
/// weight of its own, modulo 32. An odd weight has an inverse modulo 32, so any one character typed
/// wrong changes the sum, and the place makes a group typed in another's position fail too.
fn group_check(group: usize, four: &[u8; CARRIED]) -> u8 {
    const WEIGHTS: [usize; CARRIED] = [1, 3, 5, 7];
    let sum = four
        .iter()
        .zip(WEIGHTS)
        .fold(group + 1, |sum, (v, w)| sum + usize::from(*v) * w);
    (sum % 32) as u8
}

/// What the whole code's check hashes first, so it is no other use's hash of the code.
const CHECKSUM_OF: &[u8] = b"causal companion recovery code checksum v1";

// The recovery file: what it is, the salt the recovery key is derived with, the nonce, the data key and
// the person file's salt sealed with their tag, then a checksum of all before it. What comes before the
// nonce is authenticated too. The checksum keeps nothing shut (anyone can work it out): it tells a file
// whose bytes changed, in a copy or on a failing disk, from a code that does not match.
const MAGIC: &[u8; 4] = b"CCRK";
const VERSION: u8 = 1;
const SALT_BYTES: usize = 16;
const NONCE_BYTES: usize = 12;
const HEADER: usize = MAGIC.len() + 1 + SALT_BYTES;
const SEALED: usize = 64 + 16;
const CHECK_BYTES: usize = 8;
const CHECKED: usize = HEADER + NONCE_BYTES + SEALED;
const FILE_BYTES: usize = CHECKED + CHECK_BYTES;
/// What the file's checksum hashes first, so it is no other use's hash of those bytes.
const FILE_CHECK_OF: &[u8] = b"causal companion recovery file checksum v1";

/// The recovery file's checksum: the first bytes of a SHA-256 over what the file holds before it.
fn file_check(checked: &[u8]) -> [u8; CHECK_BYTES] {
    let mut hashed = ring::digest::Context::new(&ring::digest::SHA256);
    hashed.update(FILE_CHECK_OF);
    hashed.update(checked);
    let mut check = [0u8; CHECK_BYTES];
    check.copy_from_slice(&hashed.finish().as_ref()[..CHECK_BYTES]);
    check
}

// Argon2id at RFC 9106's second recommended setting (ADR 0013): 64 MiB, three passes, four lanes. The
// code is 128 random bits, so the stretching is a margin, not what keeps the file closed.
const ARGON_MEMORY_KIB: u32 = 64 * 1024;
const ARGON_PASSES: u32 = 3;
const ARGON_LANES: u32 = 4;

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b)
        .unwrap_or_else(|e| panic!("the operating system gave no randomness: {e}"));
    b
}

/// The recovery key: Argon2id over the code with the file's salt. Held only while a file is sealed or
/// opened.
fn recovery_key(code: &RecoveryCode, salt: &[u8]) -> Zeroizing<[u8; 32]> {
    let params = argon2::Params::new(ARGON_MEMORY_KIB, ARGON_PASSES, ARGON_LANES, Some(32))
        .unwrap_or_else(|e| unreachable!("the Argon2id settings are within its limits: {e}"));
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(code.0.as_slice(), salt, key.as_mut_slice())
        .unwrap_or_else(|e| {
            unreachable!("a 16-byte code and salt are within Argon2id's limits: {e}")
        });
    key
}

fn cipher(key: &[u8; 32]) -> LessSafeKey {
    let key = UnboundKey::new(&CHACHA20_POLY1305, key)
        .unwrap_or_else(|_| unreachable!("a 32-byte key is a ChaCha20-Poly1305 key"));
    LessSafeKey::new(key)
}

/// The recovery file's bytes: the two keys sealed under a key derived from `code`.
fn seal(code: &RecoveryCode, data_key: &Secret32, person_salt: &Secret32) -> Vec<u8> {
    let mut out = Vec::with_capacity(FILE_BYTES);
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&random::<SALT_BYTES>());
    let nonce = random::<NONCE_BYTES>();
    let key = recovery_key(code, &out[MAGIC.len() + 1..HEADER]);
    let mut sealed = Zeroizing::new(Vec::with_capacity(SEALED));
    sealed.extend_from_slice(data_key.as_bytes());
    sealed.extend_from_slice(person_salt.as_bytes());
    // Sealing fails only for an input longer than the cipher's limit, which 64 bytes never is.
    cipher(&key)
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(&out[..HEADER]),
            &mut *sealed,
        )
        .unwrap_or_else(|_| unreachable!("64 bytes are within the cipher's limit"));
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    let check = file_check(&out);
    out.extend_from_slice(&check);
    out
}

/// The keys a recovery file holds, read with the code that wraps them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    pub data_key: Secret32,
    pub person_salt: Secret32,
}

/// The two keys in a recovery file's `bytes`, if `code` is the one that sealed them. A file whose bytes
/// are not as they were written is damaged, said before anything is derived from the code; one that is
/// whole and does not open is another code's.
fn unseal(code: &RecoveryCode, bytes: &[u8]) -> Result<Recovered> {
    if bytes.len() != FILE_BYTES || &bytes[..MAGIC.len()] != MAGIC || bytes[MAGIC.len()] != VERSION
    {
        return Err(RecoveryError::Damaged);
    }
    let (bytes, check) = bytes.split_at(CHECKED);
    if file_check(bytes) != check {
        return Err(RecoveryError::Damaged);
    }
    let (header, rest) = bytes.split_at(HEADER);
    let (nonce, sealed) = rest.split_at(NONCE_BYTES);
    let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| RecoveryError::Damaged)?;
    let key = recovery_key(code, &header[MAGIC.len() + 1..]);
    let mut sealed = Zeroizing::new(sealed.to_vec());
    let plain = cipher(&key)
        .open_in_place(nonce, Aad::from(header), &mut sealed)
        .map_err(|_| RecoveryError::WrongCode)?;
    let (data_key, person_salt) = plain.split_at(32);
    let key = |bytes: &[u8]| -> Result<Secret32> {
        let arr: [u8; 32] = bytes.try_into().map_err(|_| RecoveryError::Damaged)?;
        Ok(Secret32::from_bytes(arr))
    };
    Ok(Recovered {
        data_key: key(data_key)?,
        person_salt: key(person_salt)?,
    })
}

/// Reads the keys back from the recovery file of the data folder at `root` with the code as `typed`.
/// Nothing is changed: [`keep`] puts them into this computer's keychain.
pub fn open(root: &Path, typed: &str) -> Result<Recovered> {
    let code = RecoveryCode::parse(typed)?;
    let bytes = match std::fs::read(file(root)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(RecoveryError::NoFile),
        Err(e) => {
            return Err(RecoveryError::Unread {
                reason: e.to_string(),
            });
        }
    };
    unseal(&code, &bytes)
}

/// Makes a new recovery code for the data folder at `root`, wrapping `data_key` and `person_salt`, and
/// keeps its file in place of any before it. The new file is written beside the old, read back and
/// opened under the new code first: only then does it replace the old one, whose code stops working.
/// Where that cannot be done the old file is left as it was.
pub fn new_code(root: &Path, data_key: &Secret32, person_salt: &Secret32) -> Result<RecoveryCode> {
    let not_kept = |e: std::io::Error| RecoveryError::NotKept {
        reason: e.to_string(),
    };
    let code = RecoveryCode::random();
    let path = file(root);
    let new = root.join(format!("{FILE}.new"));
    write_private(&new, &seal(&code, data_key, person_salt)).map_err(not_kept)?;
    let checked = std::fs::read(&new)
        .map_err(not_kept)
        .and_then(|bytes| unseal(&code, &bytes))
        .and_then(|read| {
            if read.data_key == *data_key && read.person_salt == *person_salt {
                Ok(())
            } else {
                Err(RecoveryError::NotKept {
                    reason: "the file did not read back as written".into(),
                })
            }
        })
        .map_err(|e| match e {
            RecoveryError::NotKept { .. } => e,
            other => RecoveryError::NotKept {
                reason: other.to_string(),
            },
        })
        .and_then(|()| std::fs::rename(&new, &path).map_err(not_kept));
    if checked.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    checked.map(|()| code)
}

/// Puts recovered keys into this computer's keychain, wrapped by its hardware key where it has one, and
/// makes a new recovery code in place of the one they were read with. A wrapped copy left in the keychain
/// (another computer's, or this one's key to other data) is removed first where it can be; one that
/// stays is passed over for the recovered key, as at any launch. The keychain is then read as at any
/// launch, and must give back the same keys before the old code is replaced.
pub fn keep(
    root: &Path,
    recovered: &Recovered,
    keychain: &dyn Keychain,
    hardware: Option<&dyn HardwareKey>,
) -> Result<(Unlocked, RecoveryCode)> {
    let _ = keychain.delete(DATA_KEY_WRAPPED);
    keychain.put(DATA_KEY, recovered.data_key.as_bytes())?;
    keychain.put(PERSON_SALT, recovered.person_salt.as_bytes())?;
    let unlocked = crate::unlock(keychain, hardware, DataDirState::HasData)?;
    if unlocked.data_key != recovered.data_key || unlocked.person_salt != recovered.person_salt {
        return Err(KeychainError::Refused {
            reason: "it did not keep the recovered keys".into(),
        }
        .into());
    }
    let code = new_code(root, &unlocked.data_key, &unlocked.person_salt)?;
    Ok((unlocked, code))
}

/// Writes a file readable by this user alone (0600 on Unix), synced to the disk.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    f.write_all(bytes)?;
    f.sync_all()
}

#[cfg(test)]
mod tests;
