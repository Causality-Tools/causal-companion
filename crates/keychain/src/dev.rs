//! A development keychain (feature `dev-keychain`, off by default): the keys in plain files inside a
//! scratch data folder, for unattended runs where a keychain prompt would block. Anyone who can read the
//! folder can read the data, so every run says so, and with no folder named it refuses, so it can never put
//! keys beside the app's own data. Both composition roots use this one copy.

use crate::{Keychain, KeychainError, Protection, Result};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// The folder inside the data folder that holds the keys.
pub const FOLDER: &str = "dev-keychain";

/// Keys in plain files, one per item.
#[derive(Debug, Clone)]
pub struct DevKeychain {
    folder: Option<PathBuf>,
    /// How the person names the data folder in this composition root (`--data-dir`, `CC_DATA_DIR`).
    named_with: &'static str,
}

impl DevKeychain {
    /// Keys under `<data_dir>/dev-keychain`; with no data folder named, every request is refused.
    /// `named_with` says how the data folder is named in this composition root, for the warning.
    pub fn new(data_dir: Option<&Path>, named_with: &'static str) -> Self {
        Self {
            folder: data_dir.map(|d| d.join(FOLDER)),
            named_with,
        }
    }

    /// The warning printed on every run.
    pub fn warning(&self) -> String {
        match &self.folder {
            Some(f) => format!(
                "Warning: a development build keeps its keys in plain files in {}; never use it for real data.",
                f.display()
            ),
            None => format!(
                "Warning: a development build with no keychain; name a scratch folder with {}.",
                self.named_with
            ),
        }
    }

    fn path(&self, name: &str) -> Result<PathBuf> {
        let folder = self.folder.as_ref().ok_or_else(|| KeychainError::Refused {
            reason: format!(
                "a development build keeps its keys only in a folder named with {}",
                self.named_with
            ),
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
            private_folder(parent).map_err(refused)?;
        }
        write_private(&path, secret).map_err(refused)
    }

    fn delete(&self, name: &str) -> Result<()> {
        match std::fs::remove_file(self.path(name)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(refused(e)),
        }
    }

    fn guards(&self) -> Protection {
        Protection::PlainFiles
    }
}

/// Makes the keys' folder readable by this user alone (0700 on Unix).
fn private_folder(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Writes a key readable by this user alone (0600 on Unix), even if the file was there before.
fn write_private(path: &Path, secret: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        let mut f = options.open(path)?;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        f.write_all(secret)
    }
    #[cfg(not(unix))]
    {
        options.open(path)?.write_all(secret)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_live_in_the_named_folder_and_nowhere_else() {
        let root = std::env::temp_dir().join(format!("cc-dev-keychain-{}", std::process::id()));
        let kc = DevKeychain::new(Some(&root), "--data-dir");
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

        let none = DevKeychain::new(None, "--data-dir");
        assert_eq!(
            none.get("data-key").unwrap_err().to_string(),
            "the keychain refused: a development build keeps its keys only in a folder named with --data-dir"
        );
    }

    #[cfg(unix)]
    #[test]
    fn keys_are_readable_by_this_user_alone() {
        use std::os::unix::fs::PermissionsExt;
        let root =
            std::env::temp_dir().join(format!("cc-dev-keychain-mode-{}", std::process::id()));
        let kc = DevKeychain::new(Some(&root), "--data-dir");
        kc.put("data-key", &[7; 32]).expect("put");
        let mode = |p: &Path| std::fs::metadata(p).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode(&root.join(FOLDER)), 0o700);
        assert_eq!(mode(&root.join(FOLDER).join("data-key")), 0o600);
        // A key file made looser by hand is put back to this user alone on the next write.
        std::fs::set_permissions(
            root.join(FOLDER).join("data-key"),
            std::fs::Permissions::from_mode(0o644),
        )
        .expect("loosen");
        kc.put("data-key", &[8; 32]).expect("put again");
        assert_eq!(mode(&root.join(FOLDER).join("data-key")), 0o600);
        let _ = std::fs::remove_dir_all(&root);
    }
}
