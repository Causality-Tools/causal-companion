//! An add-on's files, read without following a link, hashed as one set, and copied, never linked.

use crate::ExtensionError;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// The most files an add-on may hold.
pub const MAX_FILES: usize = 5_000;
/// The most bytes its files may hold together.
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;

/// One file of an add-on.
#[derive(Debug, Clone)]
pub(crate) struct TreeFile {
    /// Its path inside the add-on, with `/` between folders.
    pub rel: String,
    pub abs: PathBuf,
    pub size: u64,
    /// Whether it may be run as a program (Unix's execute bit).
    pub executable: bool,
    /// Its first two bytes are `#!`.
    pub shebang: bool,
}

/// Every file of an add-on and the hash of them all.
#[derive(Debug, Clone)]
pub(crate) struct Tree {
    pub files: Vec<TreeFile>,
    pub bytes: u64,
    /// The SHA-256, as hex, over every file's path, mode and contents in path order: what the person
    /// approves, so a file changed after they looked is caught.
    pub content: String,
}

impl Tree {
    pub fn has(&self, rel: &str) -> bool {
        self.files.iter().any(|f| f.rel == rel)
    }
}

/// Reads every file under `root`. A link anywhere inside is refused, never followed; a folder's `.git`
/// is not part of the add-on.
pub(crate) fn walk(root: &Path) -> Result<Tree, ExtensionError> {
    let mut files = Vec::new();
    let mut bytes = 0u64;
    visit(root, root, &mut files, &mut bytes)?;
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    let mut whole = Sha256::new();
    for f in &files {
        whole.update(f.rel.as_bytes());
        whole.update([0, u8::from(f.executable)]);
        whole.update(f.size.to_le_bytes());
        whole.update(hash_file(&f.abs)?);
    }
    Ok(Tree {
        files,
        bytes,
        content: hex::encode(whole.finalize()),
    })
}

fn visit(
    root: &Path,
    dir: &Path,
    files: &mut Vec<TreeFile>,
    bytes: &mut u64,
) -> Result<(), ExtensionError> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| ExtensionError::io(format!("Reading {}", dir.display()), e))?;
    let mut entries: Vec<_> = entries
        .collect::<Result<_, _>>()
        .map_err(|e| ExtensionError::io(format!("Reading {}", dir.display()), e))?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let rel = relative(root, &path)?;
        // The link itself, never what it points to.
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|err| ExtensionError::io(format!("Reading {rel}"), err))?;
        if meta.file_type().is_symlink() {
            return Err(ExtensionError::Link(rel));
        }
        if meta.is_dir() {
            if rel == ".git" {
                continue;
            }
            visit(root, &path, files, bytes)?;
        } else if meta.is_file() {
            if files.len() >= MAX_FILES {
                return Err(ExtensionError::TooLarge {
                    why: format!("holds more than {MAX_FILES} files"),
                });
            }
            *bytes += meta.len();
            if *bytes > MAX_BYTES {
                return Err(ExtensionError::TooLarge {
                    why: format!("holds more than {} MB", MAX_BYTES / 1024 / 1024),
                });
            }
            files.push(TreeFile {
                rel,
                size: meta.len(),
                executable: executable(&meta),
                shebang: starts_with_shebang(&path),
                abs: path,
            });
        } else {
            return Err(ExtensionError::BadManifest {
                file: rel,
                why: "is neither a file nor a folder".into(),
            });
        }
    }
    Ok(())
}

fn relative(root: &Path, path: &Path) -> Result<String, ExtensionError> {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let mut parts = Vec::new();
    for c in rel.components() {
        match c.as_os_str().to_str() {
            Some(s) => parts.push(s.to_string()),
            None => {
                return Err(ExtensionError::BadManifest {
                    file: rel.to_string_lossy().into_owned(),
                    why: "has a name that is not text".into(),
                });
            }
        }
    }
    Ok(parts.join("/"))
}

#[cfg(unix)]
fn executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_meta: &std::fs::Metadata) -> bool {
    false
}

fn starts_with_shebang(path: &Path) -> bool {
    let mut head = [0u8; 2];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"#!"
}

fn hash_file(path: &Path) -> Result<[u8; 32], ExtensionError> {
    let what = || format!("Reading {}", path.display());
    let mut f = std::fs::File::open(path).map_err(|e| ExtensionError::io(what(), e))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| ExtensionError::io(what(), e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}

/// Copies every file of `tree` under `to`, as new files with their own contents: never a link, so the
/// source changing later changes nothing installed.
pub(crate) fn copy(tree: &Tree, to: &Path) -> Result<(), ExtensionError> {
    for f in &tree.files {
        let dest = to.join(&f.rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ExtensionError::io(format!("Making {}", parent.display()), e))?;
        }
        let mut src = std::fs::File::open(&f.abs)
            .map_err(|e| ExtensionError::io(format!("Reading {}", f.rel), e))?;
        let mut out = std::fs::File::create_new(&dest)
            .map_err(|e| ExtensionError::io(format!("Writing {}", dest.display()), e))?;
        std::io::copy(&mut src, &mut out)
            .map_err(|e| ExtensionError::io(format!("Copying {}", f.rel), e))?;
        set_executable(&dest, f.executable)?;
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn set_executable(path: &Path, executable: bool) -> Result<(), ExtensionError> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if executable { 0o755 } else { 0o644 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|e| ExtensionError::io(format!("Setting {}", path.display()), e))
}

#[cfg(not(unix))]
pub(crate) fn set_executable(_path: &Path, _executable: bool) -> Result<(), ExtensionError> {
    Ok(())
}
