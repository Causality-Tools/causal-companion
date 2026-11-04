//! The keychain crate, against `MockKeychain` only: a real keychain prompt would block an unattended run.

use super::*;

#[test]
fn first_run_makes_the_keys_and_later_runs_read_the_same_ones() {
    let kc = MockKeychain::new();
    let first = unlock(&kc, DataDirState::Empty).expect("first run");
    assert!(kc.contains(DATA_KEY) && kc.contains(PERSON_SALT));
    assert_ne!(first.data_key, first.person_salt);

    let later = unlock(&kc, DataDirState::HasData).expect("later run");
    assert_eq!(later.data_key, first.data_key);
    assert_eq!(later.person_salt, first.person_salt);

    // A first run against a keychain that already holds keys keeps them, never replaces them.
    let again = unlock(&kc, DataDirState::Empty).expect("again");
    assert_eq!(again.data_key, first.data_key);
}

#[test]
fn a_missing_key_with_existing_data_is_refused_never_replaced() {
    let kc = MockKeychain::new();
    let err = unlock(&kc, DataDirState::HasData).expect_err("no key");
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
    let err = unlock(&kc, DataDirState::HasData).expect_err("damaged");
    assert_eq!(err, KeychainError::Damaged { item: DATA_KEY });
    let words = err.entry().words();
    assert!(words.contains("This computer can't unlock your data"));
    assert!(words.contains("Use your recovery code."));
}

#[test]
fn a_refusing_keychain_says_so_and_how_to_go_on() {
    let kc = MockKeychain::refusing("the keychain is locked");
    let err = unlock(&kc, DataDirState::Empty).expect_err("refused");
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
    let err = unlock(&NoKeychain, DataDirState::HasData).expect_err("none");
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
