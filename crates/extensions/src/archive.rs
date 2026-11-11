//! A .zip archive checked against its SHA-256 before anything in it is read, then unpacked as plain
//! files: an entry that would land outside its folder, a link or a name given twice is refused.

use crate::ExtensionError;
use crate::tree::{self, MAX_BYTES, MAX_FILES};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};

/// The largest archive read, here or downloaded: the gateway's own limit on a body.
pub const MAX_ARCHIVE: u64 = cc_egress::DEFAULT_BODY_LIMIT;

/// The archive's SHA-256 as hex.
pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Checks `bytes` against `expected`; a mismatch is never unpacked.
pub(crate) fn check_pin(bytes: &[u8], expected: &str) -> Result<(), ExtensionError> {
    let found = sha256(bytes);
    if found != expected.to_ascii_lowercase() {
        return Err(ExtensionError::PinMismatch {
            expected: expected.to_ascii_lowercase(),
            found,
        });
    }
    Ok(())
}

/// Reads an archive file, refusing one larger than [`MAX_ARCHIVE`].
pub(crate) fn read_file(path: &Path) -> Result<Vec<u8>, ExtensionError> {
    let what = || format!("Reading {}", path.display());
    let f = std::fs::File::open(path).map_err(|e| ExtensionError::io(what(), e))?;
    let mut bytes = Vec::new();
    f.take(MAX_ARCHIVE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ExtensionError::io(what(), e))?;
    if bytes.len() as u64 > MAX_ARCHIVE {
        return Err(ExtensionError::TooLarge {
            why: format!("is an archive larger than {} MB", MAX_ARCHIVE / 1024 / 1024),
        });
    }
    Ok(bytes)
}

/// Unpacks `bytes`, already checked, under `to`, and returns the add-on's top: `to` itself, or the one
/// folder the archive holds when it holds nothing else.
pub(crate) fn unpack(bytes: &[u8], what: &str, to: &Path) -> Result<PathBuf, ExtensionError> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| ExtensionError::NotAnArchive {
            what: what.into(),
            why: e.to_string(),
        })?;
    if zip.len() > MAX_FILES * 2 {
        return Err(ExtensionError::TooLarge {
            why: format!("is an archive of more than {} entries", MAX_FILES * 2),
        });
    }
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| ExtensionError::NotAnArchive {
            what: what.into(),
            why: e.to_string(),
        })?;
        let raw = file.name().map(|n| n.into_owned()).unwrap_or_default();
        let unsafe_entry = |why: &str| ExtensionError::UnsafeEntry {
            entry: raw.clone(),
            why: why.into(),
        };
        if file.is_symlink() {
            return Err(unsafe_entry("is a link, and links are never followed"));
        }
        if file.encrypted() {
            return Err(unsafe_entry(
                "is encrypted, so what it holds cannot be shown",
            ));
        }
        let rel = file
            .enclosed_name()
            .filter(|p| plain(p) && !raw.contains('\\') && !raw.split('/').any(|c| c == ".."))
            .ok_or_else(|| unsafe_entry("would land outside the add-on's folder"))?;
        let key = rel.to_string_lossy().trim_end_matches('/').to_lowercase();
        if !seen.insert(key) {
            return Err(unsafe_entry("is given twice"));
        }
        let dest = to.join(&rel);
        if file.is_dir() {
            std::fs::create_dir_all(&dest)
                .map_err(|e| ExtensionError::io(format!("Making {}", dest.display()), e))?;
            continue;
        }
        total = total.saturating_add(file.size());
        if total > MAX_BYTES {
            return Err(ExtensionError::TooLarge {
                why: format!("unpacks to more than {} MB", MAX_BYTES / 1024 / 1024),
            });
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ExtensionError::io(format!("Making {}", parent.display()), e))?;
        }
        let mut out = std::fs::File::create_new(&dest)
            .map_err(|e| ExtensionError::io(format!("Writing {}", dest.display()), e))?;
        // An entry that says less than it holds is cut off at what it said, and refused.
        let size = file.size();
        let written = std::io::copy(&mut (&mut file).take(size + 1), &mut out).map_err(|e| {
            ExtensionError::NotAnArchive {
                what: what.into(),
                why: e.to_string(),
            }
        })?;
        if written > size {
            return Err(unsafe_entry("holds more than its header says"));
        }
        let executable = file.unix_mode().is_some_and(|m| m & 0o111 != 0);
        drop(out);
        tree::set_executable(&dest, executable)?;
    }
    one_folder_inside(to)
}

fn plain(p: &Path) -> bool {
    p.components().all(|c| matches!(c, Component::Normal(_)))
}

fn one_folder_inside(to: &Path) -> Result<PathBuf, ExtensionError> {
    let entries: Vec<_> = std::fs::read_dir(to)
        .map_err(|e| ExtensionError::io(format!("Reading {}", to.display()), e))?
        .collect::<Result<_, _>>()
        .map_err(|e| ExtensionError::io(format!("Reading {}", to.display()), e))?;
    if let [only] = entries.as_slice()
        && only.file_type().is_ok_and(|t| t.is_dir())
    {
        return Ok(only.path());
    }
    Ok(to.to_path_buf())
}
