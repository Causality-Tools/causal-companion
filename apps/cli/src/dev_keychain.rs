//! A development keychain (feature `dev-keychain`, off by default): the keys in plain files inside the
//! data folder named with `--data-dir`, for unattended runs where a keychain prompt would block. Anyone
//! who can read the folder can read the data, so every run says so, and without `--data-dir` it refuses,
//! so it can never put keys beside the app's own data.

use cc_keychain::{Keychain, KeychainError, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// The folder inside the data folder that holds the keys.
pub const FOLDER: &str = "dev-keychain";

/// Keys in plain files, one per item.
#[derive(Debug, Clone)]
pub struct DevKeychain {
    folder: Option<PathBuf>,
}

impl DevKeychain {
    /// Keys under `<data_dir>/dev-keychain`; with no data folder named, every request is refused.
    pub fn new(data_dir: Option<&Path>) -> Self {
        Self {
            folder: data_dir.map(|d| d.join(FOLDER)),
        }
    }

    /// The warning printed on every run.
    pub fn warning(&self) -> String {
        match &self.folder {
            Some(f) => format!(
                "Warning: a development build keeps its keys in plain files in {}; never use it for real data.",
                f.display()
            ),
            None => "Warning: a development build with no keychain; name a scratch folder with --data-dir.".into(),
        }
    }

    fn path(&self, name: &str) -> Result<PathBuf> {
        let folder = self.folder.as_ref().ok_or_else(|| KeychainError::Refused {
            reason: "a development build keeps its keys only in a folder named with --data-dir"
                .into(),
        })?;
        let safe = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !safe {
            return Err(KeychainError::Refused {
                reason: format!("{name} is not a key's name"),
            });
        }
        Ok(folder.join(name))
    }
}

fn refused(e: std::io::Error) -> KeychainError {
    KeychainError::Refused {
        reason: e.to_string(),
    }
}

impl Keychain for DevKeychain {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        match std::fs::read(self.path(name)?) {
            Ok(b) => Ok(Some(Zeroizing::new(b))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(refused(e)),
        }
    }

    fn put(&self, name: &str, secret: &[u8]) -> Result<()> {
        let path = self.path(name)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(refused)?;
        }
        std::fs::write(&path, secret).map_err(refused)
    }

    fn delete(&self, name: &str) -> Result<()> {
        match std::fs::remove_file(self.path(name)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(refused(e)),
        }
    }
}

/// The folder named with `--data-dir FOLDER` or `--data-dir=FOLDER`, read before the command is parsed.
pub fn data_dir_arg(args: &[OsString]) -> Option<PathBuf> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let s = a.to_string_lossy();
        if s == "--data-dir" {
            return it.next().map(PathBuf::from);
        }
        if let Some(v) = s.strip_prefix("--data-dir=") {
            return Some(PathBuf::from(v));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_live_in_the_named_folder_and_nowhere_else() {
        let root = std::env::temp_dir().join(format!("cc-dev-keychain-{}", std::process::id()));
        let kc = DevKeychain::new(Some(&root));
        assert_eq!(kc.get("data-key").expect("get"), None);
        kc.put("data-key", &[7; 32]).expect("put");
        assert_eq!(
            kc.get("data-key").expect("get").map(|z| z.to_vec()),
            Some(vec![7; 32])
        );
        assert!(root.join(FOLDER).join("data-key").exists());
        assert!(
            kc.put("../x", b"no").is_err(),
            "a name never leaves the folder"
        );
        kc.delete("data-key").expect("delete");
        let _ = std::fs::remove_dir_all(&root);

        let none = DevKeychain::new(None);
        assert_eq!(
            none.get("data-key").unwrap_err().to_string(),
            "the keychain refused: a development build keeps its keys only in a folder named with --data-dir"
        );
    }

    #[test]
    fn the_data_folder_is_read_from_either_spelling() {
        let args = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            data_dir_arg(&args(&["harness", "--data-dir", "/x", "projects"])),
            Some(PathBuf::from("/x"))
        );
        assert_eq!(
            data_dir_arg(&args(&["harness", "projects", "--data-dir=/y"])),
            Some(PathBuf::from("/y"))
        );
        assert_eq!(data_dir_arg(&args(&["harness", "projects"])), None);
    }
}
