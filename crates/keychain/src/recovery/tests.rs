//! The recovery code, against stand-in keychains and hardware keys and a temp folder as the data folder:
//! two keychains are two computers.

use super::*;
use crate::{MockHardwareKey, MockKeychain, Protection, unlock};

/// A data folder of this test's own, removed when dropped.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("cc-recovery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp folder");
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn keys() -> (Secret32, Secret32) {
    (
        Secret32::from_bytes(random()),
        Secret32::from_bytes(random()),
    )
}

#[test]
fn a_code_is_128_bits_shown_as_seven_groups_of_five_characters() {
    let code = RecoveryCode::random();
    assert_eq!(code.0.len() * 8, 128);
    let shown = code.groups();
    let groups: Vec<&str> = shown.split('-').collect();
    assert_eq!(groups.len(), 7, "{}", shown.as_str());
    for g in &groups {
        assert_eq!(g.len(), 5, "{}", shown.as_str());
        assert!(
            g.bytes().all(|b| ALPHABET.contains(&b)),
            "only Crockford's characters: {g}"
        );
    }
    // What is shown is the code: read back, it is the same 128 bits.
    assert_eq!(RecoveryCode::parse(&shown).expect("its own code"), code);
    // Each code is random: two made are two codes.
    assert_ne!(RecoveryCode::random(), code);
    // It is never printed by a debug line.
    assert_eq!(format!("{code:?}"), "RecoveryCode(…)");
}

/// Each group's fifth character checks its four, so a slip is told group by group: any one character
/// typed as any other, and any two groups typed in each other's place, is a code that does not match.
#[test]
fn each_group_carries_its_own_check_character() {
    let code = RecoveryCode::random();
    let shown = code.groups().to_string();
    let value = |c: char| {
        ALPHABET
            .iter()
            .position(|a| char::from(*a) == c)
            .expect("known") as u8
    };
    for (g, group) in shown.split('-').enumerate() {
        let values: Vec<u8> = group.chars().map(value).collect();
        let four: [u8; CARRIED] = values[..CARRIED].try_into().expect("four");
        assert_eq!(values[CARRIED], group_check(g, &four), "group {g}: {group}");
    }
    let typed: Vec<char> = shown.chars().collect();
    for at in (0..typed.len()).filter(|at| typed[*at] != '-') {
        for other in ALPHABET.iter().map(|a| char::from(*a)) {
            if other == typed[at] {
                continue;
            }
            let mut wrong = typed.clone();
            wrong[at] = other;
            let wrong: String = wrong.into_iter().collect();
            assert_eq!(
                RecoveryCode::parse(&wrong),
                Err(RecoveryError::WrongCode),
                "{at}: {other}"
            );
        }
    }
    let groups: Vec<&str> = shown.split('-').collect();
    for (a, b) in [(0, 1), (2, 5), (3, 6)] {
        let mut swapped = groups.clone();
        swapped.swap(a, b);
        if swapped == groups {
            continue;
        }
        assert_eq!(
            RecoveryCode::parse(&swapped.join("-")),
            Err(RecoveryError::WrongCode),
            "{a} and {b}"
        );
    }
}

#[test]
fn a_typed_code_is_read_in_either_case_with_or_without_its_hyphens() {
    let code = RecoveryCode::random();
    let shown = code.groups();
    let lower = shown.to_lowercase();
    assert_eq!(RecoveryCode::parse(&lower).expect("lower case"), code);
    let spaced = format!("  {}\n", shown.replace('-', " "));
    assert_eq!(RecoveryCode::parse(&spaced).expect("spaces"), code);
    let run = shown.replace('-', "");
    assert_eq!(RecoveryCode::parse(&run).expect("no hyphens"), code);
    // The letters the alphabet leaves out are read as the digits they look like.
    let alike = shown.replace('0', "O").replace('1', "l");
    assert_eq!(RecoveryCode::parse(&alike).expect("look-alikes"), code);
}

#[test]
fn a_mistyped_code_does_not_match_before_anything_is_opened() {
    let code = RecoveryCode::random();
    let shown = code.groups().to_string();
    // Any one character changed breaks the checksum.
    for at in [0, 7, 20, 40] {
        let mut typed: Vec<char> = shown.chars().collect();
        typed[at] = if typed[at] == 'A' { 'B' } else { 'A' };
        let typed: String = typed.into_iter().collect();
        assert_eq!(
            RecoveryCode::parse(&typed),
            Err(RecoveryError::WrongCode),
            "{at}"
        );
    }
    for typed in [
        "",
        "ABCDE",
        &shown[..shown.len() - 1],
        &format!("{shown}A"),
        &shown.replacen(|c: char| c.is_ascii_alphanumeric(), "U", 1),
        &shown.replacen(|c: char| c.is_ascii_alphanumeric(), "é", 1),
    ] {
        assert_eq!(RecoveryCode::parse(typed), Err(RecoveryError::WrongCode));
    }
    let said = RecoveryError::WrongCode.entry();
    assert_eq!(said.problem, "recovery/wrong-code");
    assert_eq!(said.message, "That code doesn't match.");
}

#[test]
fn the_code_gives_back_the_keys_its_file_wraps_and_the_file_shows_neither() {
    let folder = Folder::new("round-trip");
    let (data_key, person_salt) = keys();
    assert!(!kept(&folder.0));
    let code = new_code(&folder.0, &data_key, &person_salt).expect("a code");
    assert!(kept(&folder.0));
    let read = open(&folder.0, &code.groups()).expect("opened");
    assert_eq!(read.data_key, data_key);
    assert_eq!(read.person_salt, person_salt);

    // The file holds the keys sealed: neither is in it in the clear, nor is the code.
    let bytes = std::fs::read(file(&folder.0)).expect("the file");
    let holds = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(!holds(data_key.as_bytes()) && !holds(person_salt.as_bytes()));
    assert!(!holds(code.0.as_slice()));
    // Nothing else is left behind in the folder.
    let left: Vec<_> = std::fs::read_dir(&folder.0)
        .expect("list")
        .filter_map(|e| e.ok().map(|e| e.file_name()))
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from(FILE)]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(file(&folder.0))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "readable by this user alone");
    }
}

#[test]
fn a_wrong_code_says_it_does_not_match() {
    let folder = Folder::new("wrong");
    let (data_key, person_salt) = keys();
    let _code = new_code(&folder.0, &data_key, &person_salt).expect("a code");
    // A well-formed code that is not this folder's: its checksum holds, and it opens nothing.
    let other = RecoveryCode::random();
    let refused = open(&folder.0, &other.groups()).expect_err("another code");
    assert_eq!(refused, RecoveryError::WrongCode);
    assert_eq!(
        refused.entry().words(),
        "That code doesn't match. Check it against the code you kept, group by group, and type it again. \
         A code that a newer one replaced no longer works."
    );
}

#[test]
fn a_folder_with_no_recovery_file_or_a_damaged_one_says_so() {
    let folder = Folder::new("none");
    let code = RecoveryCode::random();
    assert_eq!(
        open(&folder.0, &code.groups()),
        Err(RecoveryError::NoFile),
        "no file"
    );
    let (data_key, person_salt) = keys();
    let code = new_code(&folder.0, &data_key, &person_salt).expect("a code");
    let bytes = std::fs::read(file(&folder.0)).expect("the file");
    std::fs::write(file(&folder.0), &bytes[..bytes.len() - 1]).expect("cut short");
    assert_eq!(open(&folder.0, &code.groups()), Err(RecoveryError::Damaged));
    // One byte changed anywhere (the salt, the nonce, the sealed keys or the checksum itself) is a
    // damaged file, told from a code that does not match: the right code and a wrong one both hear it.
    let other = RecoveryCode::random();
    for at in [0, 4, 6, HEADER + 3, bytes.len() - 20, bytes.len() - 1] {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        std::fs::write(file(&folder.0), &changed).expect("changed");
        assert_eq!(
            open(&folder.0, &code.groups()),
            Err(RecoveryError::Damaged),
            "byte {at}"
        );
        assert_eq!(
            open(&folder.0, &other.groups()),
            Err(RecoveryError::Damaged),
            "byte {at}, another code"
        );
    }
    // A file that is not a recovery file at all.
    std::fs::write(file(&folder.0), b"not a recovery file").expect("other bytes");
    assert_eq!(open(&folder.0, &code.groups()), Err(RecoveryError::Damaged));
    // The whole file, as written, opens again; and a whole file under another code is a wrong code.
    std::fs::write(file(&folder.0), &bytes).expect("whole again");
    assert!(open(&folder.0, &code.groups()).is_ok());
    assert_eq!(
        open(&folder.0, &other.groups()),
        Err(RecoveryError::WrongCode)
    );
    assert_eq!(RecoveryError::NoFile.entry().problem, "recovery/no-file");
    let said = RecoveryError::Damaged.entry();
    assert_eq!(said.problem, "recovery/damaged");
    assert_eq!(
        said.words(),
        "The recovery file in the data folder is damaged, so no code can open it. Copy the whole data \
         folder again from your old computer or its backup, then try again."
    );
}

/// The second criterion, with two keychains and two hardware keys as two computers: on the new one the
/// code restores the keys, the data key is kept only wrapped by the new computer's hardware, and a new
/// code replaces the old, which then opens nothing.
#[test]
fn on_a_new_computer_the_code_restores_the_keys_under_its_hardware_and_a_new_code_replaces_it() {
    let folder = Folder::new("two-computers");
    // The old computer: first run makes the keys, and a code.
    let (old_kc, old_hw) = (MockKeychain::new(), MockHardwareKey::new());
    let first = unlock(&old_kc, Some(&old_hw), DataDirState::Empty).expect("first run");
    let old_code =
        new_code(&folder.0, &first.data_key, &first.person_salt).expect("the first code");

    // The new computer has the data folder and an empty keychain: it cannot unlock the data.
    let (new_kc, new_hw) = (MockKeychain::new(), MockHardwareKey::new());
    assert_eq!(
        unlock(&new_kc, Some(&new_hw), DataDirState::HasData).expect_err("no key here"),
        KeychainError::Missing { item: DATA_KEY }
    );

    let recovered = open(&folder.0, &old_code.groups()).expect("the code opens the file");
    let (unlocked, new) =
        keep(&folder.0, &recovered, &new_kc, Some(&new_hw)).expect("kept on the new computer");
    assert_eq!(unlocked.data_key, first.data_key);
    assert_eq!(unlocked.person_salt, first.person_salt);
    // Wrapped under the new hardware: the keychain holds only the wrapped copy.
    assert_eq!(unlocked.protection, Protection::Hardware);
    assert!(new_kc.contains(DATA_KEY_WRAPPED) && !new_kc.contains(DATA_KEY));
    assert!(
        old_hw
            .unwrap(&new_kc.get(DATA_KEY_WRAPPED).expect("get").expect("wrapped"))
            .is_err(),
        "the old computer's hardware does not unwrap it"
    );
    // Every later launch on the new computer reads the same keys.
    let later = unlock(&new_kc, Some(&new_hw), DataDirState::HasData).expect("a later launch");
    assert_eq!(later.data_key, first.data_key);
    assert_eq!(later.person_salt, first.person_salt);

    // A new code replaced the old: the old opens nothing, the new opens the same keys.
    assert_ne!(new, old_code);
    assert_eq!(
        open(&folder.0, &old_code.groups()),
        Err(RecoveryError::WrongCode)
    );
    let again = open(&folder.0, &new.groups()).expect("the new code");
    assert_eq!(again.data_key, first.data_key);
    assert_eq!(again.person_salt, first.person_salt);
}

#[test]
fn a_computer_with_no_hardware_key_keeps_the_restored_key_in_its_keychain() {
    let folder = Folder::new("no-hardware");
    let (data_key, person_salt) = keys();
    let code = new_code(&folder.0, &data_key, &person_salt).expect("a code");
    let kc = MockKeychain::new();
    // A wrapped copy from another computer, carried over with the keychain, is removed.
    kc.put(DATA_KEY_WRAPPED, b"another computer's")
        .expect("put");
    let recovered = open(&folder.0, &code.groups()).expect("opened");
    let (unlocked, _new) = keep(&folder.0, &recovered, &kc, None).expect("kept");
    assert_eq!(unlocked.data_key, data_key);
    assert_eq!(unlocked.protection, Protection::KeychainAlone);
    assert!(kc.contains(DATA_KEY) && kc.contains(PERSON_SALT));
    assert!(!kc.contains(DATA_KEY_WRAPPED));
}

/// A new computer the app already ran on holds its own key, wrapped by its hardware, to other data: the
/// recovered key takes its place, wrapped by the same hardware, even where the old copy cannot be deleted.
#[test]
fn a_computer_s_own_wrapped_key_to_other_data_gives_way_to_the_recovered_key() {
    let folder = Folder::new("own-wrapped");
    let (data_key, person_salt) = keys();
    for kc in [MockKeychain::new(), MockKeychain::never_deleting()] {
        let code = new_code(&folder.0, &data_key, &person_salt).expect("a code");
        let hw = MockHardwareKey::new();
        let its_own = unlock(&kc, Some(&hw), DataDirState::Empty).expect("its own first run");
        assert_ne!(its_own.data_key, data_key);
        let recovered = open(&folder.0, &code.groups()).expect("opened");
        let (unlocked, new) = keep(&folder.0, &recovered, &kc, Some(&hw)).expect("kept");
        assert_eq!(unlocked.data_key, data_key);
        assert_eq!(unlocked.person_salt, person_salt);
        let later = unlock(&kc, Some(&hw), DataDirState::HasData).expect("a later launch");
        assert_eq!(later.data_key, data_key);
        // Each recovery replaces the code before it.
        assert!(open(&folder.0, &new.groups()).is_ok());
    }
}

#[test]
fn the_old_code_still_works_where_the_keys_or_a_new_code_could_not_be_kept() {
    let folder = Folder::new("not-kept");
    let (data_key, person_salt) = keys();
    let code = new_code(&folder.0, &data_key, &person_salt).expect("a code");
    let recovered = open(&folder.0, &code.groups()).expect("opened");

    // A keychain that refuses: nothing is kept, and the file is as it was.
    let locked = MockKeychain::refusing("the keychain is locked");
    let refused = keep(&folder.0, &recovered, &locked, None).expect_err("refused");
    assert_eq!(refused.entry().problem, "keychain/refused");
    assert!(open(&folder.0, &code.groups()).is_ok());

    // A new file that cannot be written: said, with the old file and its code as they were.
    std::fs::create_dir(folder.0.join(format!("{FILE}.new"))).expect("in the way");
    let not_kept = new_code(&folder.0, &data_key, &person_salt).expect_err("not written");
    assert!(matches!(not_kept, RecoveryError::NotKept { .. }));
    assert_eq!(not_kept.entry().problem, "recovery/not-kept");
    let still = open(&folder.0, &code.groups()).expect("the old code still opens it");
    assert_eq!(still.data_key, data_key);
}
