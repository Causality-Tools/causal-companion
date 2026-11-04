//! The macOS keychain, through Security.framework: one generic-password item per secret, filed under the
//! app's service. Only a person's run reaches this; tests use `MockKeychain`.

use crate::{Keychain, KeychainError, Result};
use security_framework::passwords::{
    PasswordOptions, delete_generic_password_options, generic_password,
    set_generic_password_options,
};
use zeroize::Zeroizing;

/// The keychain's answer when the item is not there.
const ITEM_NOT_FOUND: i32 = -25300;

/// The logged-in person's keychain, items filed under `service`.
#[derive(Debug, Clone)]
pub struct MacKeychain {
    service: String,
}

impl MacKeychain {
    pub fn new(service: &str) -> Self {
        Self {
            service: service.to_string(),
        }
    }

    fn options(&self, name: &str) -> PasswordOptions {
        PasswordOptions::new_generic_password(&self.service, name)
    }
}

fn refused(e: security_framework::base::Error) -> KeychainError {
    KeychainError::Refused {
        reason: e.to_string(),
    }
}

impl Keychain for MacKeychain {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        match generic_password(self.options(name)) {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(e) if e.code() == ITEM_NOT_FOUND => Ok(None),
            Err(e) => Err(refused(e)),
        }
    }

    fn put(&self, name: &str, secret: &[u8]) -> Result<()> {
        set_generic_password_options(secret, self.options(name)).map_err(refused)
    }

    fn delete(&self, name: &str) -> Result<()> {
        match delete_generic_password_options(self.options(name)) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ITEM_NOT_FOUND => Ok(()),
            Err(e) => Err(refused(e)),
        }
    }
}
