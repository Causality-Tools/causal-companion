//! The shell's side of the recovery code (S107, Product/Security/Data-at-Rest.md, Recovery): a backup
//! that gets the data back on a new computer, never a sign-in.
//!
//! - A data folder with no recovery file is owed a code: it is made when the window first asks, wraps the
//!   keys the data opened with, and is handed over that once. From then the folder has its file, so no
//!   later ask makes or shows a code. A development build's plain-file keys travel with the folder
//!   already, so it makes none.
//! - Where this computer has no key that opens the data and the folder has a recovery file, the window
//!   offers the code's entry. A typed code that opens the file, and whose keys open the person's file, is
//!   kept in this computer's keychain (wrapped by its hardware where it has one), and a new code replaces
//!   it; the app then starts again to open the data.
//! - A computer has one keychain item for the data key. Where it holds a key that works and is another
//!   data folder's, a recovery replaces it, and whatever that key opens stays shut afterwards: the window
//!   is told, and says so beside the code's entry, before the person restores.

use cc_catalogue::{Catalogued, Entry};
use cc_ipc::{Failure, RecoveryView};
use cc_keychain::{HardwareKey, Keychain, Protection, recovery};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::core::Core;
use crate::keys::KeyGuard;

/// The keychain and the hardware key the shell unlocked the data with, kept so a typed recovery code's
/// keys can be put into them.
pub struct Unlocker {
    pub keychain: Arc<dyn Keychain>,
    pub hardware: Option<Arc<dyn HardwareKey>>,
}

/// What the window does about the recovery code as it opens: shows a code just made, once, or offers the
/// person their code's entry where this computer cannot unlock the data.
pub async fn recovery(
    core: &Core,
    guard: &KeyGuard,
    root: Option<PathBuf>,
) -> Result<RecoveryView, Failure> {
    // On the core's thread, one call at a time: two asks can never both find the code owed.
    let (found, at) = (guard.clone(), root.clone());
    match core
        .call(move |_, _| Ok(code_owed(at.as_deref(), &found)))
        .await
    {
        Ok(code) => Ok(RecoveryView {
            code: code?,
            entry: false,
            replaces_key: false,
        }),
        // The data did not open. The failure is said where the person meets it; here, only whether
        // their recovery code would mend it.
        Err(_) => {
            let entry =
                guard.shut_for_want_of_its_key() && root.is_some_and(|r| recovery::kept(&r));
            Ok(RecoveryView {
                code: None,
                entry,
                replaces_key: entry && guard.holds_another_data_s_key(),
            })
        }
    }
}

/// A new recovery code for the data folder at `root`, where it is owed one: the data opened, and the
/// folder has no recovery file yet. Its file is kept before the code is handed over.
fn code_owed(root: Option<&Path>, guard: &KeyGuard) -> Result<Option<String>, Failure> {
    let (Some(root), Some(unlocked)) = (root, guard.unlocked()) else {
        return Ok(None);
    };
    if unlocked.protection == Protection::PlainFiles || recovery::kept(root) {
        return Ok(None);
    }
    recovery::new_code(root, &unlocked.data_key, &unlocked.person_salt)
        .map(|code| Some(code.groups().to_string()))
        .map_err(|e| e.entry().into())
}

/// Restores the data with the recovery code the person typed, on a computer that cannot unlock it: the
/// code opens the folder's recovery file, the keys in it are seen to open the person's file, and only then
/// are they kept in `keychain`, wrapped by `hardware` where there is one. Gives the new code that
/// replaces the typed one, to show once. The app must then start again to open the data.
pub fn recover(
    root: Option<&Path>,
    typed: &str,
    keychain: &dyn Keychain,
    hardware: Option<&dyn HardwareKey>,
    guard: &KeyGuard,
) -> Result<String, Failure> {
    // Never over keys that open the data: a code is for a computer that has none.
    if !guard.shut_for_want_of_its_key() {
        return Err(Entry::new(
            "shell/recovery-not-needed",
            "This computer can already unlock your data, so there is nothing to recover.",
            "Carry on; keep your recovery code for a new computer.",
        )
        .into());
    }
    let root = root.ok_or_else(|| {
        Failure::from(
            crate::checks::DataFolderError::NoFolder("no data folder was named".into()).entry(),
        )
    })?;
    let recovered = recovery::open(root, typed).map_err(|e| Failure::from(e.entry()))?;
    let keys = cc_app::Keys::new(
        *recovered.data_key.as_bytes(),
        *recovered.person_salt.as_bytes(),
    );
    cc_app::opens_with(root, &keys).map_err(|e| match e {
        cc_app::AppError::Store(cc_store::StoreError::WrongKey) => Failure::from(Entry::new(
            "shell/recovery-other-data",
            "That code opens the recovery file, but the keys in it do not open your data: the recovery file is another data folder's, or your data is damaged.",
            "Copy the whole data folder again from your old computer or its backup, then try again.",
        )),
        other => crate::commands::open_failure(other),
    })?;
    let (_, code) = recovery::keep(root, &recovered, keychain, hardware)
        .map_err(|e| Failure::from(e.entry()))?;
    Ok(code.groups().to_string())
}

#[cfg(test)]
mod tests;
