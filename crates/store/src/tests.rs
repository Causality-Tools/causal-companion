//! Story S005: the store opens the person's file and a project's file (E01-Foundations.md).

use super::*;
use std::io::Read;

struct TempDir(PathBuf);
impl TempDir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "cc-store-{name}-{}-{}",
            std::process::id(),
            keys::random_hex(4)
        ));
        std::fs::create_dir_all(&p).expect("temp dir");
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> (TempDir, DataDir, Key, [u8; 32]) {
    let t = TempDir::new(name);
    let dir = DataDir::new(&t.0);
    (t, dir, Key::generate(), keys::random_bytes::<32>())
}

fn header(path: &Path) -> [u8; 16] {
    let mut h = [0u8; 16];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut h))
        .expect("header");
    h
}

#[test]
fn files_are_encrypted_and_hold_no_plaintext_header() {
    let (_t, dir, key, salt) = fixture("header");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    for path in [dir.person_db(), dir.project_db(&p.id)] {
        assert_ne!(
            &header(&path),
            b"SQLite format 3\0",
            "{} is not encrypted",
            path.display()
        );
    }
    assert!(dir.scratch(&p.id).is_dir());
}

#[test]
fn the_person_file_reopens_with_its_key_and_refuses_another() {
    let (_t, dir, key, salt) = fixture("reopen");
    let id = PersonStore::open(&dir, &key, &salt)
        .expect("person")
        .create_project("Demo")
        .expect("project")
        .id;
    let again = PersonStore::open(&dir, &key, &salt).expect("reopen");
    assert_eq!(
        again
            .projects()
            .expect("list")
            .iter()
            .map(|p| p.id.clone())
            .collect::<Vec<_>>(),
        vec![id]
    );
    drop(again);
    assert!(matches!(
        PersonStore::open(&dir, &Key::generate(), &salt),
        Err(StoreError::WrongKey)
    ));
    assert!(matches!(
        PersonStore::open(&dir, &key, &keys::random_bytes::<32>()),
        Err(StoreError::WrongKey)
    ));
}

#[test]
fn deleting_a_project_erases_its_key() {
    let (t, dir, key, salt) = fixture("erase");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    // A copy taken before the delete…
    let copy = t.0.join("copy.db");
    std::fs::copy(dir.project_db(&p.id), &copy).expect("copy");
    person.delete_project(&p.id).expect("delete");
    assert!(!dir.project_dir(&p.id).exists());
    assert!(matches!(
        person.open_project(&p.id, "the app"),
        Err(StoreError::NoSuchProject(_))
    ));
    assert!(person.projects().expect("list").is_empty());
    // …cannot be opened: without the deleted salt, no key derived from the data key fits.
    let guess = FileKey::derive(&key, &p.id, &[0u8; 32]);
    let c = Connection::open(&copy).expect("open copy");
    c.pragma_update(None, "key", guess.sqlcipher_pragma())
        .expect("key");
    assert!(
        c.query_row("SELECT count(*) FROM sqlite_master", [], |r| r
            .get::<_, i64>(0))
            .is_err()
    );
}

#[test]
fn an_edge_needs_a_reason_and_a_non_deterministic_edge_needs_evidence() {
    let (_t, dir, key, salt) = fixture("edges");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    let store = person.open_project(&p.id, "the app").expect("open");
    store.add_node("person:ada", "PERSON").expect("node");
    store.add_node("event:delay", "EVENT").expect("node");
    let edge = |reason, deterministic, evidence: &'static [&'static str]| NewEdge {
        from: "person:ada",
        kind: "DECIDED",
        to: "event:delay",
        reason,
        deterministic,
        evidence_ids: evidence,
    };
    assert!(matches!(
        store.add_edge(&edge("", false, &["ev_1"])),
        Err(StoreError::EdgeRefused(_))
    ));
    assert!(matches!(
        store.add_edge(&edge("   ", true, &[])),
        Err(StoreError::EdgeRefused(_))
    ));
    assert!(matches!(
        store.add_edge(&edge("she signed the memo", false, &[])),
        Err(StoreError::EdgeRefused(_))
    ));
    store
        .add_edge(&edge("she signed the memo", false, &["ev_1"]))
        .expect("a reasoned, evidenced edge");
    assert_eq!(store.edge_count().expect("count"), 1);
}

#[test]
fn a_file_newer_than_the_app_is_refused() {
    let (_t, dir, key, salt) = fixture("newer");
    drop(PersonStore::open(&dir, &key, &salt).expect("person"));
    let raw = Connection::open(dir.person_db()).expect("raw");
    raw.pragma_update(
        None,
        "key",
        FileKey::derive(&key, "person", &salt).sqlcipher_pragma(),
    )
    .expect("key");
    raw.pragma_update(None, "user_version", 99).expect("bump");
    drop(raw);
    match PersonStore::open(&dir, &key, &salt) {
        Err(StoreError::NewerThanApp { found: 99, known }) => {
            assert_eq!(known, migrations::PERSON.steps.len() as i64)
        }
        other => panic!("expected NewerThanApp, got {:?}", other.err()),
    }
}

#[test]
fn a_project_open_elsewhere_is_refused_naming_the_holder() {
    let (_t, dir, key, salt) = fixture("lock");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    let held = person
        .open_project(&p.id, "the Causal Companion app")
        .expect("first");
    match person.open_project(&p.id, "the harness command") {
        Err(StoreError::ProjectInUse { holder }) => assert_eq!(holder, "the Causal Companion app"),
        other => panic!("expected ProjectInUse, got {:?}", other.err()),
    }
    drop(held);
    person
        .open_project(&p.id, "the harness command")
        .expect("free once the holder closes it");
}

#[test]
fn keys_never_print() {
    let k = Key::generate();
    assert_eq!(format!("{k:?}"), "Key(…)");
    assert_eq!(
        format!("{:?}", FileKey::derive(&k, "x", &[1; 32])),
        "FileKey(…)"
    );
}
