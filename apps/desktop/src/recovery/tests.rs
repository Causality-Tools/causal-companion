//! The recovery code as the shell runs it (S107), over a temp data folder with stand-in keychains and
//! hardware keys: two keychains are two computers, and a new `Core` is the app started again.

use super::*;
use crate::commands::{list_projects, new_project};
use cc_keychain::{DATA_KEY, DATA_KEY_WRAPPED, MockHardwareKey, MockKeychain, PERSON_SALT};
use cc_store::testing::TempDir;

/// One computer: its keychain and, where it has one, its hardware key.
#[derive(Clone)]
struct Computer {
    keychain: Arc<dyn Keychain>,
    hardware: Option<Arc<MockHardwareKey>>,
}

impl Computer {
    fn new(hardware: bool) -> (Self, Arc<MockKeychain>) {
        let kc = Arc::new(MockKeychain::new());
        let computer = Self {
            keychain: kc.clone(),
            hardware: hardware.then(|| Arc::new(MockHardwareKey::new())),
        };
        (computer, kc)
    }

    fn hardware(&self) -> Option<&dyn HardwareKey> {
        self.hardware.as_deref().map(|h| h as &dyn HardwareKey)
    }

    /// The app started on this computer over the data folder at `root`, as the shell opens it.
    fn launch(&self, root: &Path) -> (Core, KeyGuard) {
        let (root, here, guard) = (root.to_path_buf(), self.clone(), KeyGuard::default());
        let found = guard.clone();
        let core = Core::start(move || {
            crate::keys::open(root, here.keychain.as_ref(), here.hardware(), &found)
        });
        (core, guard)
    }

    /// The app started here over `root`, its data opened, and quit, with the window never asking
    /// about a recovery code.
    async fn run_once(&self, root: &Path) {
        let (core, _) = self.launch(root);
        list_projects(&core).await.expect("the data opens");
    }

    fn recover(&self, root: &Path, typed: &str, guard: &KeyGuard) -> Result<String, Failure> {
        recover(
            Some(root),
            typed,
            self.keychain.as_ref(),
            self.hardware(),
            guard,
        )
    }
}

fn demo_folder() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/demo-folder")
        .display()
        .to_string()
}

/// Whether `code` reads as 7 groups of 5 of Crockford's characters.
fn seven_groups_of_five(code: &str) -> bool {
    let groups: Vec<&str> = code.split('-').collect();
    groups.len() == 7
        && groups.iter().all(|g| {
            g.len() == 5
                && g.chars()
                    .all(|c| "0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(c))
        })
}

/// The first criterion: at first run a code is made and handed to the window once, as 7 groups of 5
/// characters; no later ask, in this run or the next, hands one over again, and nothing is typed back.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_run_hands_the_window_a_recovery_code_once() {
    let t = TempDir::new("recovery-first-run").expect("temp");
    let root = t.path().join("data");
    let (computer, kc) = Computer::new(false);
    let (core, guard) = computer.launch(&root);

    let first = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked");
    let code = first.code.expect("a first run is owed a code");
    assert!(seven_groups_of_five(&code), "{code}");
    assert!(
        !first.entry && !first.replaces_key,
        "the data is open: no code is asked for"
    );
    assert!(recovery::kept(&root), "its file is in the data folder");

    // The code wraps the keys the keychain holds: it is the backup of exactly them.
    let wrapped = recovery::open(&root, &code).expect("the code opens its file");
    let held = |item| kc.get(item).expect("get").expect("held").to_vec();
    assert_eq!(wrapped.data_key.as_bytes().to_vec(), held(DATA_KEY));
    assert_eq!(wrapped.person_salt.as_bytes().to_vec(), held(PERSON_SALT));

    // Handed over once: the window asking again is given nothing, and the file is as it was.
    let file = std::fs::read(recovery::file(&root)).expect("the file");
    let again = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked again");
    assert_eq!(
        again,
        RecoveryView {
            code: None,
            entry: false,
            replaces_key: false,
        }
    );
    drop(core);

    // Nor at the next launch: everyday use never shows or asks for it.
    let (core, guard) = computer.launch(&root);
    let later = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked at the next launch");
    assert_eq!(
        later,
        RecoveryView {
            code: None,
            entry: false,
            replaces_key: false,
        }
    );
    assert_eq!(
        std::fs::read(recovery::file(&root)).expect("the file"),
        file
    );
}

/// A data folder made before there were recovery codes is owed one the first time it opens.
#[tokio::test(flavor = "multi_thread")]
async fn data_with_no_recovery_file_is_given_a_code_the_next_time_it_opens() {
    let t = TempDir::new("recovery-existing").expect("temp");
    let root = t.path().join("data");
    let (computer, _) = Computer::new(false);
    // Opened and closed with the window never asking: data, and no recovery file.
    computer.run_once(&root).await;
    let (core, guard) = computer.launch(&root);
    list_projects(&core).await.expect("the data opens");
    assert!(!recovery::kept(&root));

    let asked = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked");
    assert!(asked.code.is_some_and(|c| seven_groups_of_five(&c)));
    assert!(recovery::kept(&root));
}

/// A development build keeps its keys in plain files in the data folder, so they travel with it: no
/// code is made, and no sheet interrupts an unattended run.
#[tokio::test(flavor = "multi_thread")]
async fn a_development_build_s_plain_file_keys_are_given_no_code() {
    let t = TempDir::new("recovery-dev").expect("temp");
    let root = t.path().join("data");
    let computer = Computer {
        keychain: Arc::new(MockKeychain::plain_files()),
        hardware: None,
    };
    let (core, guard) = computer.launch(&root);
    let asked = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked");
    assert_eq!(
        asked,
        RecoveryView {
            code: None,
            entry: false,
            replaces_key: false,
        }
    );
    assert!(!recovery::kept(&root));
}

/// The second and third criteria: on a new computer, which cannot unlock the data, the window is told to
/// offer the code's entry; a wrong code says so and changes nothing; the right one restores the data,
/// its key wrapped under the new computer's hardware, and a new code replaces the old.
#[tokio::test(flavor = "multi_thread")]
async fn on_a_new_computer_the_code_restores_the_data_and_a_new_code_replaces_it() {
    let t = TempDir::new("recovery-new-computer").expect("temp");
    let root = t.path().join("data");

    // The old computer: a first run, its code, and a project.
    let (old, _) = Computer::new(false);
    let (core, guard) = old.launch(&root);
    let old_code = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked")
        .code
        .expect("the first code");
    let made = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    drop(core);

    // The new computer has the data folder, a hardware key and an empty keychain.
    let (new, new_kc) = Computer::new(true);
    let (core, guard) = new.launch(&root);
    let shut = list_projects(&core).await.expect_err("no key here");
    assert_eq!(shut.problem, "keychain/missing");
    assert_eq!(shut.next_step, "Use your recovery code.");
    let asked = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked");
    assert_eq!(
        asked,
        RecoveryView {
            code: None,
            entry: true,
            replaces_key: false,
        },
        "the window offers the code's entry, and is handed no code"
    );

    // A wrong code says so: one mistyped, and one well formed that is not this data's.
    let mut mistyped = old_code.clone();
    let last = if mistyped.ends_with('A') { "B" } else { "A" };
    mistyped.replace_range(mistyped.len() - 1.., last);
    let other_root = t.path().join("other");
    std::fs::create_dir_all(&other_root).expect("dir");
    let other = recovery::new_code(
        &other_root,
        &cc_keychain::Secret32::from_bytes([1; 32]),
        &cc_keychain::Secret32::from_bytes([2; 32]),
    )
    .expect("another folder's code")
    .groups()
    .to_string();
    for wrong in [mistyped.as_str(), other.as_str(), ""] {
        let said = new.recover(&root, wrong, &guard).expect_err("a wrong code");
        assert_eq!(said.problem, "recovery/wrong-code", "{wrong}");
        assert_eq!(said.message, "That code doesn't match.");
    }
    assert!(
        !new_kc.contains(DATA_KEY) && !new_kc.contains(DATA_KEY_WRAPPED),
        "a wrong code puts nothing in the keychain"
    );
    assert!(
        recovery::open(&root, &old_code).is_ok(),
        "and the code that is right still is"
    );

    // The right code, typed as a person might: lower case, spaces for hyphens.
    let typed = old_code.to_lowercase().replace('-', " ");
    let new_code = new.recover(&root, &typed, &guard).expect("restored");
    assert!(seven_groups_of_five(&new_code), "{new_code}");
    assert_ne!(new_code, old_code);
    // The key is wrapped under the new computer's hardware: the keychain holds only the wrapped copy.
    assert!(new_kc.contains(DATA_KEY_WRAPPED) && !new_kc.contains(DATA_KEY));
    // The new code replaced the old, which opens nothing now.
    assert_eq!(
        recovery::open(&root, &old_code),
        Err(recovery::RecoveryError::WrongCode)
    );
    assert!(recovery::open(&root, &new_code).is_ok());
    drop(core);

    // The app started again on the new computer: the data is back, guarded by its hardware, and
    // nothing about the code is shown or asked.
    let (core, guard) = new.launch(&root);
    let listed = list_projects(&core).await.expect("the data opens");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, made.id);
    let said = crate::keys::key_protection(&core, &guard)
        .await
        .expect("said");
    assert!(said.hardware);
    let asked = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked");
    assert_eq!(
        asked,
        RecoveryView {
            code: None,
            entry: false,
            replaces_key: false,
        }
    );
    // A computer that unlocks its data recovers nothing: its keys are never written over.
    let refused = new
        .recover(&root, &new_code, &guard)
        .expect_err("not needed");
    assert_eq!(refused.problem, "shell/recovery-not-needed");
    assert!(recovery::open(&root, &new_code).is_ok());
}

/// A new computer the app already ran on has keys of its own, which do not open data copied from the
/// old one: the code's entry is offered there too, and the code restores the data. The computer has one
/// keychain item for the data key, so the restored key takes the place of its own, and the window is
/// told so before the person restores: the folder its own key opened stays shut afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn a_computer_holding_another_folder_s_keys_is_offered_the_code_too() {
    let t = TempDir::new("recovery-other-keys").expect("temp");
    let root = t.path().join("data");
    let (old, _) = Computer::new(false);
    let (core, guard) = old.launch(&root);
    let code = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked")
        .code
        .expect("the first code");
    drop(core);

    // The new computer ran the app once, over a folder of its own: its keychain holds those keys.
    let (new, new_kc) = Computer::new(false);
    new.run_once(&t.path().join("its-own")).await;
    let its_own = new_kc.get(DATA_KEY).expect("get").expect("its own key");

    let (core, guard) = new.launch(&root);
    let shut = list_projects(&core)
        .await
        .expect_err("another folder's key");
    assert_eq!(shut.problem, "store/wrong-key");
    let asked = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked");
    assert_eq!(
        asked,
        RecoveryView {
            code: None,
            entry: true,
            replaces_key: true,
        },
        "the entry is offered, and says the key this computer holds is replaced"
    );
    // Asking changes nothing: the key is replaced only when the person restores.
    assert_eq!(new_kc.get(DATA_KEY).expect("get").expect("kept"), its_own);
    new.recover(&root, &code, &guard).expect("restored");
    assert_ne!(new_kc.get(DATA_KEY).expect("get").expect("kept"), its_own);
    drop(core);
    let (core, guard) = new.launch(&root);
    list_projects(&core).await.expect("the data opens");
    let asked = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked");
    assert!(!asked.entry && !asked.replaces_key);
    drop(core);

    // What the window said would happen: the folder its own key opened is shut now. It was opened
    // with the window never asking, so it has no recovery file, and no code's entry is offered.
    let (core, guard) = new.launch(&t.path().join("its-own"));
    let shut = list_projects(&core)
        .await
        .expect_err("its key was replaced");
    assert_eq!(shut.problem, "store/wrong-key");
    let asked = recovery(&core, &guard, Some(t.path().join("its-own")))
        .await
        .expect("asked");
    assert!(!asked.entry && !asked.replaces_key);
}

/// The code's entry is offered only where a code would mend it: not where the keychain is locked, and
/// not where the data folder has no recovery file to open.
#[tokio::test(flavor = "multi_thread")]
async fn the_code_is_not_asked_for_where_it_would_not_help() {
    let t = TempDir::new("recovery-no-help").expect("temp");
    let root = t.path().join("data");
    let (old, _) = Computer::new(false);
    // Data with no recovery file: the window never asked.
    old.run_once(&root).await;

    let (new, _) = Computer::new(false);
    let (core, guard) = new.launch(&root);
    assert_eq!(
        list_projects(&core).await.expect_err("no key").problem,
        "keychain/missing"
    );
    let asked = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked");
    assert!(!asked.entry, "there is no recovery file for a code to open");
    let said = new
        .recover(&root, "00000-00000-00000-00000-00000-00000-00000", &guard)
        .expect_err("nothing to open");
    assert_eq!(said.problem, "recovery/wrong-code", "its checksum fails");
    drop(core);

    // A locked keychain: the person unlocks it; no code is asked for, and none is taken.
    let (core, guard) = old.launch(&root);
    let code = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked")
        .code
        .expect("a code");
    drop(core);
    let locked = Computer {
        keychain: Arc::new(MockKeychain::refusing("the keychain is locked")),
        hardware: None,
    };
    let (core, guard) = locked.launch(&root);
    assert_eq!(
        list_projects(&core).await.expect_err("locked").problem,
        "keychain/refused"
    );
    let asked = recovery(&core, &guard, Some(root.clone()))
        .await
        .expect("asked");
    assert!(!asked.entry);
    assert_eq!(
        locked
            .recover(&root, &code, &guard)
            .expect_err("not offered")
            .problem,
        "shell/recovery-not-needed"
    );
}

/// A code is kept only once its keys are seen to open the person's file: a recovery file from another
/// data folder changes nothing in the keychain or the folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_whose_keys_do_not_open_the_data_changes_nothing() {
    let t = TempDir::new("recovery-other-data").expect("temp");
    let root = t.path().join("data");
    let (old, _) = Computer::new(false);
    old.run_once(&root).await;
    // A recovery file that is another data folder's, put in this one.
    let code = recovery::new_code(
        &root,
        &cc_keychain::Secret32::from_bytes([1; 32]),
        &cc_keychain::Secret32::from_bytes([2; 32]),
    )
    .expect("a code")
    .groups()
    .to_string();
    let file = std::fs::read(recovery::file(&root)).expect("the file");

    let (new, new_kc) = Computer::new(false);
    let (core, guard) = new.launch(&root);
    assert!(list_projects(&core).await.is_err());
    let said = new.recover(&root, &code, &guard).expect_err("other data");
    assert_eq!(said.problem, "shell/recovery-other-data");
    assert!(!new_kc.contains(DATA_KEY) && !new_kc.contains(PERSON_SALT));
    assert_eq!(
        std::fs::read(recovery::file(&root)).expect("the file"),
        file
    );
}
