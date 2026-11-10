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
fn the_sql_surface_writes_reads_and_rolls_back() {
    let (_t, dir, key, salt) = fixture("sql");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    let store = person.open_project(&p.id, "the app").expect("open");
    const OWNER: Migrations = (
        "test-owner",
        &[
            "CREATE TABLE thing (id TEXT PRIMARY KEY, n INTEGER, r REAL, b BLOB, note TEXT,
              label TEXT NOT NULL CHECK (length(trim(label)) > 0));",
        ],
    );
    store.migrate(OWNER).expect("migrate");
    let db = store.db();
    assert_eq!(
        db.exec(
            "INSERT INTO thing VALUES (?, ?, ?, ?, ?, ?)",
            &[
                "a".into(),
                3i64.into(),
                1.5.into(),
                vec![1u8, 2].into(),
                Val::Null,
                "x".into()
            ],
        )
        .expect("insert"),
        1
    );
    let rows = db
        .rows("SELECT id, n, r, b, note FROM thing", &[])
        .expect("rows");
    let r = &rows[0];
    assert_eq!(r.text(0).expect("id"), "a");
    assert_eq!(r.int(1).expect("n"), 3);
    assert_eq!(r.real(2).expect("r"), 1.5);
    assert_eq!(r.blob(3).expect("b"), &[1, 2]);
    assert_eq!(r.opt_text(4).expect("note"), None);
    assert!(matches!(r.int(0), Err(StoreError::Column { index: 0, .. })));
    // A rule of the table refuses a row, through the surface.
    assert!(matches!(
        db.exec("INSERT INTO thing (id, label) VALUES ('b', '  ')", &[]),
        Err(StoreError::Refused(_))
    ));
    // A transaction that fails leaves nothing behind; one that succeeds keeps everything.
    let failed: Result<()> = db.tx(|tx| {
        tx.exec("INSERT INTO thing (id, label) VALUES ('c', 'y')", &[])?;
        Err(StoreError::Database("planted".into()))
    });
    assert!(failed.is_err());
    db.tx(|tx| -> Result<()> {
        tx.exec("INSERT INTO thing (id, label) VALUES ('d', 'z')", &[])?;
        assert_eq!(tx.rows("SELECT count(*) FROM thing", &[])?[0].int(0)?, 2);
        Ok(())
    })
    .expect("tx");
    let ids: Vec<String> = db
        .rows("SELECT id FROM thing ORDER BY id", &[])
        .expect("rows")
        .iter()
        .map(|r| r.text(0).expect("id").to_string())
        .collect();
    assert_eq!(ids, ["a", "d"]);
}

#[test]
fn full_text_search_works_through_the_surface() {
    let (_t, dir, key, salt) = fixture("fts");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    let store = person.open_project(&p.id, "the app").expect("open");
    store
        .migrate((
            "fts-owner",
            &["CREATE VIRTUAL TABLE passage USING fts5(body, ref UNINDEXED);"],
        ))
        .expect("migrate");
    let db = store.db();
    for (body, r) in [
        (
            "The launch was delayed because the supplier missed March.",
            "one",
        ),
        ("Lunch was served at noon.", "two"),
    ] {
        db.exec(
            "INSERT INTO passage (body, ref) VALUES (?, ?)",
            &[body.into(), r.into()],
        )
        .expect("insert");
    }
    let hits = db
        .rows(
            "SELECT ref, snippet(passage, 0, '[', ']', '…', 6) FROM passage WHERE passage MATCH ? ORDER BY bm25(passage)",
            &["delayed supplier".into()],
        )
        .expect("match");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].text(0).expect("ref"), "one");
    assert!(hits[0].text(1).expect("snippet").contains("[delayed]"));
}

#[test]
fn owner_migrations_run_in_order_once_and_refuse_a_newer_file() {
    let (_t, dir, key, salt) = fixture("owners");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    const V1: Migrations = ("owner", &["CREATE TABLE a (x INTEGER);"]);
    const V2: Migrations = (
        "owner",
        &[
            "CREATE TABLE a (x INTEGER);",
            "ALTER TABLE a ADD COLUMN y INTEGER;",
        ],
    );
    {
        let store = person.open_project(&p.id, "the app").expect("open");
        store.migrate(V1).expect("v1");
        store.migrate(V1).expect("v1 again is a no-op");
        store.migrate(V2).expect("v2 runs only its new step");
        store
            .db()
            .exec("INSERT INTO a (x, y) VALUES (1, 2)", &[])
            .expect("both columns");
        // A step that fails leaves the file as it was, and its step uncounted.
        let broken: Migrations = (
            "owner",
            &[
                "CREATE TABLE a (x INTEGER);",
                "ALTER TABLE a ADD COLUMN y INTEGER;",
                "CREATE TABLE b (z INTEGER); THIS IS NOT SQL;",
            ],
        );
        assert!(store.migrate(broken).is_err());
        assert!(store.db().rows("SELECT * FROM b", &[]).is_err());
    }
    // Reopened by an app that knows only V1: the file is newer for this owner, and is refused.
    let store = person.open_project(&p.id, "the app").expect("reopen");
    match store.migrate(V1) {
        Err(StoreError::NewerThanApp { found: 2, known: 1 }) => {}
        other => panic!("expected NewerThanApp, got {other:?}"),
    }
    // The person's file takes owners too.
    person
        .migrate(("person-owner", &["CREATE TABLE pref (k TEXT);"]))
        .expect("person owner");
    person
        .db()
        .exec("INSERT INTO pref VALUES ('a')", &[])
        .expect("person table");
}

#[test]
fn store_failures_have_their_words() {
    let e = StoreError::NewerThanApp { found: 3, known: 2 }.entry();
    assert_eq!(e.problem, "store/newer-than-app");
    assert_eq!(
        e.words(),
        "This file was written by a newer version of the app. Update the app to open this project."
    );
    let e = StoreError::ProjectInUse {
        holder: "the harness command".into(),
    }
    .entry();
    assert_eq!(
        e.words(),
        "This project is open in the harness command. Close it there, then try again."
    );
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
fn the_same_holder_shares_its_lock_so_a_job_and_a_view_each_have_a_connection() {
    let (_t, dir, key, salt) = fixture("shared");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    let job = person.open_project(&p.id, "the app").expect("the long job");
    let view = person
        .reopen()
        .expect("a second connection to the person's file")
        .open_project(&p.id, "the app")
        .expect("a view, beside the job");
    job.db()
        .exec("CREATE TABLE note (text TEXT NOT NULL)", &[])
        .expect("the job writes");
    job.db()
        .exec("INSERT INTO note (text) VALUES ('written by the job')", &[])
        .expect("the job writes");
    let rows = view
        .db()
        .rows("SELECT text FROM note", &[])
        .expect("the view reads");
    assert_eq!(rows[0].text(0).expect("text"), "written by the job");

    match person.open_project(&p.id, "the harness command") {
        Err(StoreError::ProjectInUse { holder }) => assert_eq!(holder, "the app"),
        other => panic!("another holder is refused, got {:?}", other.err()),
    }
    drop(job);
    assert!(
        person.open_project(&p.id, "the harness command").is_err(),
        "still held while the view is open"
    );
    drop(view);
    person
        .open_project(&p.id, "the harness command")
        .expect("free once every connection has closed");
}

#[test]
fn a_lock_another_process_holds_is_refused_naming_it() {
    let (_t, dir, key, salt) = fixture("other-process");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    // Another process's lock: the OS lock taken on the file directly, outside this process's record.
    let path = dir.project_dir(&p.id).join("open.lock");
    let mut other = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .expect("lock file");
    other.try_lock().expect("the other process locks it");
    other.write_all(b"the harness command").expect("its name");
    match person.open_project(&p.id, "the app") {
        Err(StoreError::ProjectInUse { holder }) => assert_eq!(holder, "the harness command"),
        other => panic!("expected ProjectInUse, got {:?}", other.err()),
    }
    drop(other);
    person
        .open_project(&p.id, "the app")
        .expect("free once it closes");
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

#[test]
fn a_relative_data_folder_is_held_as_an_absolute_one() {
    let dir = DataDir::new(".dev-data");
    assert!(dir.root().is_absolute(), "{}", dir.root().display());
    assert!(dir.root().ends_with(".dev-data"));
    assert_eq!(dir.root().parent(), std::env::current_dir().ok().as_deref());
}

/// S090: a setting the person chose is kept in their file, and is nothing until chosen.
#[test]
fn a_setting_is_kept_until_it_is_changed() {
    let (_t, dir, key, salt) = fixture("setting");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    assert_eq!(person.setting("editor.pictures").expect("read"), None);
    person.set_setting("editor.pictures", "off").expect("write");
    person
        .set_setting("editor.pictures", "on")
        .expect("write again");
    drop(person);
    let again = PersonStore::open(&dir, &key, &salt).expect("reopen");
    assert_eq!(
        again.setting("editor.pictures").expect("read").as_deref(),
        Some("on")
    );
}

/// S130: a setting removed is gone from the person's file, for this connection and the next.
#[test]
fn a_setting_removed_is_gone() {
    let (_t, dir, key, salt) = fixture("setting-removed");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    person.set_setting("node.keys", "kept").expect("write");
    assert!(person.remove_setting("node.keys").expect("remove"));
    assert_eq!(person.setting("node.keys").expect("read"), None);
    assert!(!person.remove_setting("node.keys").expect("remove again"));
    drop(person);
    let again = PersonStore::open(&dir, &key, &salt).expect("reopen");
    assert_eq!(again.setting("node.keys").expect("read"), None);
}

#[test]
fn a_project_is_shared_unless_marked_private_and_older_projects_become_shared() {
    let (_t, dir, key, salt) = fixture("sharing");
    // A person's file from before the step: the two steps before it, and a project made then.
    std::fs::create_dir_all(dir.root()).expect("folder");
    let raw = Connection::open(dir.person_db()).expect("raw");
    raw.pragma_update(
        None,
        "key",
        FileKey::derive(&key, "person", &salt).sqlcipher_pragma(),
    )
    .expect("key");
    for step in &migrations::PERSON.steps[..2] {
        raw.execute_batch(step).expect("old step");
    }
    raw.pragma_update(None, "user_version", 2).expect("version");
    raw.execute(
        "INSERT INTO project (id, name, salt, created_at) VALUES ('old', 'Made before', ?1, datetime('now'))",
        [keys::random_bytes::<32>().as_slice()],
    )
    .expect("old project");
    drop(raw);

    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let shared = person.create_project("Shared one").expect("shared");
    let private = person
        .create_project_as("Private one", true)
        .expect("private");
    assert!(!shared.private && private.private);
    let marks = |person: &PersonStore| -> std::collections::BTreeMap<String, bool> {
        person
            .projects()
            .expect("list")
            .into_iter()
            .map(|p| (p.name, p.private))
            .collect()
    };
    let want = |a: bool, b: bool, c: bool| {
        std::collections::BTreeMap::from([
            ("Made before".to_string(), a),
            ("Shared one".to_string(), b),
            ("Private one".to_string(), c),
        ])
    };
    assert_eq!(marks(&person), want(false, false, true));
    person.set_private(&shared.id, true).expect("mark private");
    person.set_private(&private.id, false).expect("mark shared");
    assert_eq!(marks(&person), want(false, true, false));
    assert!(matches!(
        person.set_private("no-such", true),
        Err(StoreError::NoSuchProject(_))
    ));
}

#[test]
fn a_project_draws_on_others_and_a_deleted_source_stays_listed_by_name() {
    let (_t, dir, key, salt) = fixture("sources");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let reply = person.create_project("Reply").expect("reply");
    let company = person.create_project("Company").expect("company");
    person.add_source(&reply.id, &company.id).expect("added");
    person
        .add_source(&reply.id, &company.id)
        .expect("added again, once");
    assert_eq!(
        person.sources(&reply.id).expect("sources"),
        vec![(company.id.clone(), "Company".to_string())]
    );
    assert_eq!(
        person.drawn_on_by(&company.id).expect("by"),
        vec![reply.id.clone()]
    );
    assert!(matches!(
        person.add_source(&reply.id, &reply.id),
        Err(StoreError::Refused(_))
    ));
    assert!(matches!(
        person.add_source(&reply.id, "no-such"),
        Err(StoreError::NoSuchProject(_))
    ));
    // Deleting the source keeps its row and name; deleting the project drawing on it removes its rows.
    person.delete_project(&company.id).expect("deleted");
    assert_eq!(person.sources(&reply.id).expect("sources").len(), 1);
    assert!(
        person
            .remove_source(&reply.id, &company.id)
            .expect("removed")
    );
    assert!(!person.remove_source(&reply.id, &company.id).expect("gone"));
    let other = person.create_project("Other").expect("other");
    person.add_source(&reply.id, &other.id).expect("added");
    person.delete_project(&reply.id).expect("deleted");
    assert!(person.drawn_on_by(&other.id).expect("by").is_empty());
}

#[test]
fn a_project_drawn_on_is_read_with_no_lock_and_never_written() {
    let (_t, dir, key, salt) = fixture("read-only");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Company").expect("made");
    let held = person.open_project(&p.id, "the app").expect("held");
    held.db()
        .exec("CREATE TABLE note (text TEXT)", &[])
        .expect("table");
    held.db()
        .exec("INSERT INTO note (text) VALUES ('kept')", &[])
        .expect("row");
    // Another holder is refused the lock, but may read it.
    assert!(matches!(
        person.open_project(&p.id, "the harness command"),
        Err(StoreError::ProjectInUse { .. })
    ));
    let read = person.open_project_to_read(&p.id).expect("read");
    let rows = read.db().rows("SELECT text FROM note", &[]).expect("rows");
    assert_eq!(rows[0].text(0).expect("text"), "kept");
    assert!(
        read.db()
            .exec("INSERT INTO note (text) VALUES ('x')", &[])
            .is_err(),
        "query-only"
    );
    assert!(matches!(
        person.open_project_to_read("no-such"),
        Err(StoreError::NoSuchProject(_))
    ));
}
