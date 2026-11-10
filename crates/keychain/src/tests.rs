//! The keychain crate, against `MockKeychain` only: a real keychain prompt would block an unattended run.

use super::*;

#[test]
fn first_run_makes_the_keys_and_later_runs_read_the_same_ones() {
    let kc = MockKeychain::new();
    let first = unlock(&kc, None, DataDirState::Empty).expect("first run");
    assert!(kc.contains(DATA_KEY) && kc.contains(PERSON_SALT));
    assert_ne!(first.data_key, first.person_salt);

    let later = unlock(&kc, None, DataDirState::HasData).expect("later run");
    assert_eq!(later.data_key, first.data_key);
    assert_eq!(later.person_salt, first.person_salt);

    // A first run against a keychain that already holds keys keeps them, never replaces them.
    let again = unlock(&kc, None, DataDirState::Empty).expect("again");
    assert_eq!(again.data_key, first.data_key);
}

#[test]
fn a_missing_key_with_existing_data_is_refused_never_replaced() {
    let kc = MockKeychain::new();
    let err = unlock(&kc, None, DataDirState::HasData).expect_err("no key");
    assert_eq!(err, KeychainError::Missing { item: DATA_KEY });
    assert!(
        !kc.contains(DATA_KEY),
        "a new key would never open the files"
    );
}

#[test]
fn a_missing_key_says_this_computer_cannot_unlock_the_data_and_what_to_do() {
    let words = KeychainError::Missing { item: DATA_KEY }.entry().words();
    assert!(
        words.contains("This computer can't unlock your data"),
        "{words}"
    );
    assert!(words.ends_with("Use your recovery code."), "{words}");
}

#[test]
fn a_damaged_key_is_refused_with_the_same_words() {
    let kc = MockKeychain::new();
    kc.put(DATA_KEY, b"too short").expect("put");
    kc.put(PERSON_SALT, &[7; 32]).expect("put");
    let err = unlock(&kc, None, DataDirState::HasData).expect_err("damaged");
    assert_eq!(err, KeychainError::Damaged { item: DATA_KEY });
    let words = err.entry().words();
    assert!(words.contains("This computer can't unlock your data"));
    assert!(words.contains("Use your recovery code."));
}

#[test]
fn a_refusing_keychain_says_so_and_how_to_go_on() {
    let kc = MockKeychain::refusing("the keychain is locked");
    let err = unlock(&kc, None, DataDirState::Empty).expect_err("refused");
    let e = err.entry();
    assert_eq!(e.problem, "keychain/refused");
    assert!(
        e.message
            .starts_with("This computer can't unlock your data")
    );
    assert!(e.message.contains("the keychain is locked"));
    assert_eq!(
        e.next_step,
        "Unlock your keychain and allow the app when asked, then try again."
    );
}

#[test]
fn a_computer_with_no_keychain_says_so() {
    let err = unlock(&NoKeychain, None, DataDirState::HasData).expect_err("none");
    assert_eq!(err, KeychainError::NoKeychain);
    assert!(
        err.entry()
            .words()
            .starts_with("This computer can't unlock your data")
    );
}

#[test]
fn the_approval_key_is_made_once_and_kept() {
    let kc = MockKeychain::new();
    let a = approval_key(&kc).expect("made");
    let b = approval_key(&kc).expect("read");
    assert_eq!(a, b);
    kc.delete(APPROVAL_KEY).expect("delete");
    kc.delete(APPROVAL_KEY)
        .expect("deleting what is not there is no error");
    assert_ne!(approval_key(&kc).expect("made again"), a);
}

#[test]
fn every_problem_type_is_the_keychain_s_and_distinct() {
    let all = [
        KeychainError::Missing { item: DATA_KEY },
        KeychainError::Damaged { item: DATA_KEY },
        KeychainError::Refused { reason: "x".into() },
        KeychainError::NoKeychain,
        KeychainError::NoHardware,
        KeychainError::Hardware { reason: "x".into() },
    ];
    let mut seen = std::collections::BTreeSet::new();
    for e in &all {
        let p = e.entry().problem;
        assert!(p.starts_with("keychain/"), "{p}");
        assert!(seen.insert(p), "{p} used twice");
    }
}

#[test]
fn secrets_never_print() {
    assert_eq!(
        format!("{:?}", Secret32::from_bytes([1; 32])),
        "Secret32(…)"
    );
}

/// S106: with no hardware key the keychain alone guards the data key, and unlocking says so.
#[test]
fn with_no_hardware_the_keychain_alone_guards_the_key_and_says_so() {
    assert!(
        system_hardware_key().is_none(),
        "no hardware key of the system's is built yet"
    );
    let kc = MockKeychain::new();
    let first = unlock(&kc, None, DataDirState::Empty).expect("first run");
    assert_eq!(first.protection, Protection::KeychainAlone);
    assert!(kc.contains(DATA_KEY) && !kc.contains(DATA_KEY_WRAPPED));
    let later = unlock(&kc, None, DataDirState::HasData).expect("later run");
    assert_eq!(later.protection, Protection::KeychainAlone);
}

/// S106: where there is a hardware key, the data key is kept only wrapped by it, and read back the same.
#[test]
fn a_hardware_key_wraps_the_data_key_and_the_keychain_never_holds_it_unwrapped() {
    let (kc, hw) = (MockKeychain::new(), MockHardwareKey::new());
    let first = unlock(&kc, Some(&hw), DataDirState::Empty).expect("first run");
    assert_eq!(first.protection, Protection::Hardware);
    assert!(kc.contains(DATA_KEY_WRAPPED));
    assert!(!kc.contains(DATA_KEY), "never kept unwrapped");
    let wrapped = kc.get(DATA_KEY_WRAPPED).expect("get").expect("held");
    assert!(
        !wrapped
            .windows(32)
            .any(|w| w == first.data_key.as_bytes().as_slice()),
        "the wrapped copy does not hold the key as it is"
    );

    let later = unlock(&kc, Some(&hw), DataDirState::HasData).expect("later run");
    assert_eq!(later.data_key, first.data_key);
    assert_eq!(later.protection, Protection::Hardware);
}

/// S106: a wrapped key is useless without the hardware that wrapped it: no hardware here, another
/// computer's, or hardware that refuses, each refused in words, and nothing is replaced.
#[test]
fn a_wrapped_key_is_refused_without_the_hardware_that_wrapped_it() {
    let (kc, hw) = (MockKeychain::new(), MockHardwareKey::new());
    unlock(&kc, Some(&hw), DataDirState::Empty).expect("first run");
    let wrapped = kc.get(DATA_KEY_WRAPPED).expect("get");

    let none = unlock(&kc, None, DataDirState::HasData).expect_err("no hardware");
    assert_eq!(none, KeychainError::NoHardware);
    assert_eq!(
        none.entry().words(),
        "This computer can't unlock your data: its key is wrapped by secure hardware that is not here. \
         Use your recovery code."
    );

    let other = MockHardwareKey::new();
    let elsewhere = unlock(&kc, Some(&other), DataDirState::HasData).expect_err("another's");
    assert_eq!(elsewhere.entry().problem, "keychain/hardware");
    assert!(
        elsewhere
            .entry()
            .message
            .contains("another computer's hardware wrapped it")
    );

    let locked = MockHardwareKey::refusing("it is locked");
    let refused = unlock(&kc, Some(&locked), DataDirState::HasData).expect_err("refused");
    assert_eq!(
        refused.entry().words(),
        "This computer can't unlock your data: its secure hardware would not unwrap the key (it is locked). \
         Use your recovery code."
    );
    // A first run against it is refused too: a wrapped key is never replaced by a new one.
    assert!(unlock(&kc, None, DataDirState::Empty).is_err());
    assert_eq!(kc.get(DATA_KEY_WRAPPED).expect("get"), wrapped);
    assert!(!kc.contains(DATA_KEY));
}

/// S106: a key the keychain alone kept is wrapped once there is hardware, and its unwrapped copy deleted;
/// the data still opens, since the key is the same.
#[test]
fn a_key_kept_unwrapped_is_wrapped_once_there_is_hardware() {
    let kc = MockKeychain::new();
    let before = unlock(&kc, None, DataDirState::Empty).expect("first run");
    let hw = MockHardwareKey::new();
    let after = unlock(&kc, Some(&hw), DataDirState::HasData).expect("wrapped now");
    assert_eq!(after.data_key, before.data_key);
    assert_eq!(after.protection, Protection::Hardware);
    assert!(kc.contains(DATA_KEY_WRAPPED) && !kc.contains(DATA_KEY));
}

/// S106: where wrapping cannot be done, or the unwrapped copy cannot be deleted, the keychain alone still
/// guards the key and unlocking says so, never "hardware".
#[test]
fn a_key_that_could_not_be_wrapped_or_whose_copy_stays_is_said_to_be_the_keychain_s_alone() {
    // Hardware that refuses to wrap: the key is kept as before.
    let kc = MockKeychain::new();
    let locked = MockHardwareKey::refusing("it is locked");
    let first = unlock(&kc, Some(&locked), DataDirState::Empty).expect("first run");
    assert_eq!(first.protection, Protection::KeychainAlone);
    assert!(kc.contains(DATA_KEY) && !kc.contains(DATA_KEY_WRAPPED));

    // A keychain that will not delete: the wrapped copy is kept, and so is the unwrapped one.
    let kc = MockKeychain::never_deleting();
    let before = unlock(&kc, None, DataDirState::Empty).expect("first run");
    let hw = MockHardwareKey::new();
    let after = unlock(&kc, Some(&hw), DataDirState::HasData).expect("unlocked");
    assert_eq!(after.data_key, before.data_key);
    assert!(kc.contains(DATA_KEY_WRAPPED) && kc.contains(DATA_KEY));
    assert_eq!(after.protection, Protection::KeychainAlone);
    let again = unlock(&kc, Some(&hw), DataDirState::HasData).expect("unlocked again");
    assert_eq!(again.protection, Protection::KeychainAlone);
}

/// S106: the unwrapped copy is given up only for a wrapped copy that is seen to unwrap to the same key.
/// Hardware whose wrap does not unwrap to the key, or a keychain that keeps the wrapped copy cut short,
/// leaves the key with the keychain alone, on a first run and for a key kept before, and the data still
/// opens afterwards.
#[test]
fn a_wrap_that_does_not_unwrap_to_the_key_never_costs_the_unwrapped_copy() {
    // A first run on faulty hardware: the new key is kept unwrapped, and no wrapped copy stays.
    let (kc, faulty) = (MockKeychain::new(), MockHardwareKey::faulty());
    let first = unlock(&kc, Some(&faulty), DataDirState::Empty).expect("first run");
    assert_eq!(first.protection, Protection::KeychainAlone);
    assert!(kc.contains(DATA_KEY) && !kc.contains(DATA_KEY_WRAPPED));
    let later = unlock(&kc, Some(&faulty), DataDirState::HasData).expect("later run");
    assert_eq!(later.data_key, first.data_key);
    assert_eq!(later.protection, Protection::KeychainAlone);

    // A key kept before, and a keychain that cuts the wrapped copy short: the same.
    let kc = CuttingShort(MockKeychain::new());
    let before = unlock(&kc, None, DataDirState::Empty).expect("first run");
    let hw = MockHardwareKey::new();
    let after = unlock(&kc, Some(&hw), DataDirState::HasData).expect("unlocked");
    assert_eq!(after.data_key, before.data_key);
    assert_eq!(after.protection, Protection::KeychainAlone);
    assert!(kc.0.contains(DATA_KEY) && !kc.0.contains(DATA_KEY_WRAPPED));
}

/// A keychain that keeps only the first half of a wrapped data key, as a put that failed part way.
struct CuttingShort(MockKeychain);

impl Keychain for CuttingShort {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        self.0.get(name)
    }
    fn put(&self, name: &str, secret: &[u8]) -> Result<()> {
        let kept = if name == DATA_KEY_WRAPPED {
            &secret[..secret.len() / 2]
        } else {
            secret
        };
        self.0.put(name, kept)
    }
    fn delete(&self, name: &str) -> Result<()> {
        self.0.delete(name)
    }
}

/// S106: while the unwrapped copy is still kept beside a wrapped one, it is the key: it opens the data
/// where the hardware is missing, is another computer's, refuses, or unwraps the wrapped copy to
/// something else, and unlocking says the keychain alone guards it.
#[test]
fn an_unwrapped_copy_still_kept_opens_the_data_whatever_the_hardware_does() {
    // The wrapped copy is good, and the unwrapped one could not be deleted.
    let kc = MockKeychain::never_deleting();
    let before = unlock(&kc, None, DataDirState::Empty).expect("first run");
    let hw = MockHardwareKey::new();
    unlock(&kc, Some(&hw), DataDirState::HasData).expect("wrapped, the copy left");
    assert!(kc.contains(DATA_KEY_WRAPPED) && kc.contains(DATA_KEY));
    let other = MockHardwareKey::new();
    let locked = MockHardwareKey::refusing("it is locked");
    for hardware in [None, Some(&other), Some(&locked)] {
        let hardware = hardware.map(|h| h as &dyn HardwareKey);
        let opened = unlock(&kc, hardware, DataDirState::HasData).expect("the copy opens it");
        assert_eq!(opened.data_key, before.data_key);
        assert_eq!(opened.protection, Protection::KeychainAlone);
    }

    // The wrapped copy is faulty and could not be removed: the unwrapped copy is the key, not what the
    // hardware makes of the wrapped one.
    let (kc, faulty) = (MockKeychain::never_deleting(), MockHardwareKey::faulty());
    let first = unlock(&kc, Some(&faulty), DataDirState::Empty).expect("first run");
    assert!(kc.contains(DATA_KEY_WRAPPED) && kc.contains(DATA_KEY));
    let later = unlock(&kc, Some(&faulty), DataDirState::HasData).expect("later run");
    assert_eq!(later.data_key, first.data_key);
    assert_eq!(later.protection, Protection::KeychainAlone);
}

/// S106: the development build's plain files say what they are.
#[cfg(feature = "dev-keychain")]
#[test]
fn a_development_build_s_keys_are_said_to_be_in_plain_files() {
    let root = std::env::temp_dir().join(format!("cc-dev-keychain-guards-{}", std::process::id()));
    let kc = DevKeychain::new(Some(&root), "--data-dir");
    let first = unlock(&kc, None, DataDirState::Empty).expect("first run");
    assert_eq!(first.protection, Protection::PlainFiles);
    let _ = std::fs::remove_dir_all(&root);
}

/// S106: each protection is said in words of its own, and only the hardware's claims the hardware.
#[test]
fn what_protects_the_key_is_said_in_words() {
    assert_eq!(
        Protection::KeychainAlone.words(),
        "Your data is encrypted, and its key is kept in this computer's keychain, which opens when you log \
         in. No secure hardware key wraps it, so the keychain alone protects it."
    );
    assert!(
        Protection::Hardware
            .words()
            .contains("wrapped by this computer's secure hardware")
    );
    assert!(
        Protection::PlainFiles
            .words()
            .contains("nothing protects it")
    );
}
