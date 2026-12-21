//! Story S005: the store opens the person's file and a project's file (the Backlog's E01).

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

// ---- Export and erasure (S108) ----

/// Whether `needle` lies anywhere in the bytes of `path`.
fn file_holds(path: &Path, needle: &[u8]) -> bool {
    std::fs::read(path)
        .map(|bytes| bytes.windows(needle.len()).any(|w| w == needle))
        .unwrap_or(false)
}

/// A project with a table, a full-text index and a row in each, and its file's key.
fn project_to_export(person: &PersonStore, key: &Key) -> (ProjectEntry, FileKey) {
    let p = person.create_project("Demo").expect("project");
    let store = person.open_project(&p.id, "the app").expect("open");
    store
        .migrate((
            "export-owner",
            &[
                "CREATE TABLE note (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
               CREATE VIRTUAL TABLE passage USING fts5(body, ref UNINDEXED);",
            ],
        ))
        .expect("migrate");
    let db = store.db();
    db.exec(
        "INSERT INTO note (body) VALUES (?)",
        &["the heron flies at dusk".into()],
    )
    .expect("insert");
    db.exec(
        "INSERT INTO passage (body, ref) VALUES (?, ?)",
        &[
            "The launch was delayed because the supplier missed March.".into(),
            "one".into(),
        ],
    )
    .expect("insert");
    let salt: Vec<u8> = person
        .conn
        .query_row("SELECT salt FROM project WHERE id = ?", [&p.id], |r| {
            r.get(0)
        })
        .expect("salt");
    let file_key = FileKey::derive(key, &p.id, &salt.try_into().expect("32 bytes"));
    (p, file_key)
}

/// Opens an exported file with `key` as SQLCipher's key pragma takes it, proving it with a read.
fn open_export(file: &Path, key: &str) -> rusqlite::Result<Connection> {
    let c = Connection::open(file)?;
    c.pragma_update(None, "key", key)?;
    c.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })?;
    Ok(c)
}

#[test]
fn an_export_opens_with_its_passphrase_and_with_no_key_of_the_apps() {
    let (t, dir, key, salt) = fixture("export");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let (p, file_key) = project_to_export(&person, &key);
    let to = t.0.join("taken away");
    let out = person
        .export_project(&p.id, &to, "correct horse battery")
        .expect("exported");
    assert_eq!(out.folder, to);
    assert_eq!(out.file, to.join(EXPORT_FILE));
    assert_eq!(out.manifest, to.join(EXPORT_MANIFEST));
    let mut names: Vec<_> = std::fs::read_dir(&to)
        .expect("folder")
        .map(|e| e.expect("entry").file_name().into_string().expect("name"))
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["manifest.json", "project.db"],
        "the file and its manifest, and no journal left beside them"
    );
    assert_ne!(
        &header(&out.file),
        b"SQLite format 3\0",
        "the export is encrypted"
    );
    assert!(!file_holds(&out.file, b"the heron flies at dusk"));

    // The passphrase opens it, with everything the project held and the file's own version.
    let c = open_export(&out.file, "correct horse battery").expect("the passphrase opens it");
    let body: String = c
        .query_row("SELECT body FROM note", [], |r| r.get(0))
        .expect("row");
    assert_eq!(body, "the heron flies at dusk");
    let hit: String = c
        .query_row(
            "SELECT ref FROM passage WHERE passage MATCH 'delayed supplier'",
            [],
            |r| r.get(0),
        )
        .expect("the full-text index came too");
    assert_eq!(hit, "one");
    let owner: i64 = c
        .query_row(
            "SELECT step FROM store_migration WHERE owner = 'export-owner'",
            [],
            |r| r.get(0),
        )
        .expect("the owners' ledger came too");
    assert_eq!(owner, 1);
    let version: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("version");
    assert_eq!(version, migrations::PROJECT.steps.len() as i64);
    drop(c);

    // Nothing else does: another passphrase, the project's file key, or the data key itself.
    assert!(open_export(&out.file, "correct horse batterz").is_err());
    assert!(open_export(&out.file, &file_key.sqlcipher_pragma()).is_err());
    assert!(
        open_export(&out.file, &format!("x'{}'", hex::encode(key.as_bytes()))).is_err(),
        "the data key opens nothing"
    );

    // The project's own file is as it was: it still opens under its key, with its row.
    let store = person.open_project(&p.id, "the app").expect("still opens");
    assert_eq!(
        store
            .db()
            .rows("SELECT body FROM note", &[])
            .expect("rows")
            .len(),
        1
    );
}

#[test]
fn an_exports_manifest_gives_the_files_hash_and_no_key() {
    let (t, dir, key, salt) = fixture("export-manifest");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let (p, file_key) = project_to_export(&person, &key);
    let out = person
        .export_project(&p.id, &t.0.join("out"), "correct horse battery")
        .expect("exported");

    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(&out.file).expect("file");
    let sha256 = hex::encode(Sha256::digest(&bytes));
    assert_eq!(out.sha256, sha256);
    assert_eq!(out.bytes, bytes.len() as u64);

    let manifest = std::fs::read_to_string(&out.manifest).expect("manifest");
    for line in [
        "\"format\": \"causal-companion project export\"".to_string(),
        "\"format_version\": 1".to_string(),
        format!("\"app_version\": \"{}\"", env!("CARGO_PKG_VERSION")),
        format!("\"schema_version\": {}", migrations::PROJECT.steps.len()),
        "\"key\": \"a passphrase\"".to_string(),
        "\"kdf\": \"PBKDF2_HMAC_SHA512\"".to_string(),
        "\"kdf_iterations\": 256000".to_string(),
        format!(
            "{{ \"name\": \"project.db\", \"bytes\": {}, \"sha256\": \"{sha256}\" }}",
            bytes.len()
        ),
    ] {
        assert!(manifest.contains(&line), "{line} in {manifest}");
    }
    assert!(
        manifest.contains("\"cipher\": \"SQLCipher 4."),
        "{manifest}"
    );
    assert!(manifest.contains("\"exported_at\": \"20"), "{manifest}");

    // No key, in any form a key is written in, and not the passphrase or the project's name or id.
    let lower = manifest.to_lowercase();
    for secret in [
        hex::encode(key.as_bytes()),
        hex::encode(salt),
        file_key.sqlcipher_pragma()[2..66].to_string(),
        "correct horse battery".to_string(),
        p.id.clone(),
        "demo".to_string(),
    ] {
        assert!(!lower.contains(&secret), "the manifest holds {secret}");
    }
    for path in [&out.file, &out.manifest] {
        assert!(!file_holds(path, key.as_bytes()), "{}", path.display());
        let raw = hex::decode(&file_key.sqlcipher_pragma()[2..66]).expect("hex");
        assert!(!file_holds(path, &raw), "{}", path.display());
    }
}

#[test]
fn an_export_is_refused_with_its_words_and_leaves_nothing_behind() {
    let (t, dir, key, salt) = fixture("export-refused");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let (p, _) = project_to_export(&person, &key);

    // A passphrase too short to protect anything, an empty one above all: nothing is made.
    let to = t.0.join("out");
    for weak in ["", "short", "        "] {
        let e = person
            .export_project(&p.id, &to, weak)
            .expect_err("refused");
        assert!(matches!(e, StoreError::ExportPassphrase), "{e:?}");
        assert!(!to.exists());
    }
    assert_eq!(
        StoreError::ExportPassphrase.entry().words(),
        "An export's passphrase needs at least 8 characters: it is all that protects the export. \
         Nothing was written. Choose a longer passphrase, then export again."
    );

    // A place that is taken is never replaced, a file or a folder, and what is there stays.
    let taken = t.0.join("taken");
    std::fs::create_dir(&taken).expect("dir");
    std::fs::write(taken.join("mine.txt"), "kept").expect("file");
    for place in [taken.clone(), taken.join("mine.txt")] {
        let e = person
            .export_project(&p.id, &place, "correct horse battery")
            .expect_err("refused");
        assert!(
            matches!(&e, StoreError::ExportExists(at) if *at == place),
            "{e:?}"
        );
        assert_eq!(
            e.entry().words(),
            format!(
                "There is already something at {}, and an export never replaces it. \
                 Nothing was written. Choose another name or place, then export again.",
                place.display()
            )
        );
    }
    assert_eq!(
        std::fs::read_to_string(taken.join("mine.txt")).expect("still there"),
        "kept"
    );
    assert_eq!(std::fs::read_dir(&taken).expect("dir").count(), 1);

    // A project that is not listed, and a place whose folder does not exist.
    assert!(matches!(
        person.export_project("nope", &to, "correct horse battery"),
        Err(StoreError::NoSuchProject(_))
    ));
    assert!(!to.exists());
    assert!(matches!(
        person.export_project(&p.id, &t.0.join("no/such/place"), "correct horse battery"),
        Err(StoreError::Io(_))
    ));

    // A file newer than the app is not copied and guessed at; the folder made for it is removed.
    let store = person.open_project(&p.id, "the app").expect("open");
    store
        .conn
        .pragma_update(None, "user_version", 99)
        .expect("a newer file");
    drop(store);
    let e = person
        .export_project(&p.id, &to, "correct horse battery")
        .expect_err("refused");
    assert!(
        matches!(e, StoreError::NewerThanApp { found: 99, .. }),
        "{e:?}"
    );
    assert!(!to.exists(), "nothing half-written is left");
}

#[test]
fn an_export_is_of_one_moment_while_the_project_is_open_and_written() {
    let (t, dir, key, salt) = fixture("export-open");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let (p, _) = project_to_export(&person, &key);
    // The project is open under its lock, with a change not yet committed: the export takes no lock,
    // waits for nothing and holds what was committed.
    let store = person.open_project(&p.id, "the app").expect("open");
    store.conn.execute_batch("BEGIN IMMEDIATE").expect("begin");
    store
        .conn
        .execute("INSERT INTO note (body) VALUES ('not yet')", [])
        .expect("insert");
    let out = person
        .export_project(&p.id, &t.0.join("out"), "correct horse battery")
        .expect("exported");
    store.conn.execute_batch("COMMIT").expect("commit");
    let c = open_export(&out.file, "correct horse battery").expect("opens");
    let notes: i64 = c
        .query_row("SELECT count(*) FROM note", [], |r| r.get(0))
        .expect("count");
    assert_eq!(
        notes, 1,
        "the row committed after the export began is not in it"
    );
}

/// The salt is gone from the person's file, not only unlisted. The same deletion is run here on a
/// file with no encryption, where its bytes can be read: the salt is overwritten in its page and the
/// write-ahead log that held the page as it was is emptied.
#[test]
fn a_deleted_projects_salt_is_overwritten_in_the_persons_file() {
    let t = TempDir::new("erase-salt");
    let path = t.0.join("person.db");
    let wal = t.0.join("person.db-wal");
    let conn = Connection::open(&path).expect("open");
    conn.pragma_update(None, "journal_mode", "WAL")
        .expect("wal");
    migrations::run(&conn, &migrations::PERSON).expect("migrate");
    let salt = keys::random_bytes::<32>();
    let other = keys::random_bytes::<32>();
    for (id, s) in [("gone", &salt), ("kept", &other)] {
        conn.execute(
            "INSERT INTO project (id, name, salt, created_at) VALUES (?, ?, ?, datetime('now'))",
            params![id, id, s.as_slice()],
        )
        .expect("insert");
    }
    let held = |s: &[u8; 32]| file_holds(&path, s) || file_holds(&wal, s);
    assert!(
        held(&salt),
        "the salt is on the disk while the project lives"
    );

    assert!(erase_project_row(&conn, "gone").expect("erased"));
    assert!(
        !held(&salt),
        "no byte of the file or its log holds the salt"
    );
    assert!(held(&other), "another project's salt is untouched");
    assert!(!erase_project_row(&conn, "gone").expect("nothing to erase"));

    // The person's own file is opened to overwrite what is deleted from it.
    let (_t, dir, key, person_salt) = fixture("erase-salt-person");
    let person = PersonStore::open(&dir, &key, &person_salt).expect("person");
    let on: i64 = person
        .conn
        .query_row("PRAGMA secure_delete", [], |r| r.get(0))
        .expect("pragma");
    assert_eq!(on, 1);
}

/// One holder's threads share a project: a thread taking the lock while another lets go of it is never
/// refused, though the system releases the file a moment after this process stops counting it.
#[test]
fn a_lock_let_go_on_one_thread_is_taken_on_another_by_the_same_holder() {
    let t = TempDir::new("lock-race");
    let path = t.0.join("open.lock");
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let path = path.clone();
            std::thread::spawn(move || {
                for i in 0..2000 {
                    match take_lock(&path, "the test") {
                        Ok(lock) => drop(lock),
                        Err(e) => panic!("taken {i} times, then refused: {e:?}"),
                    }
                }
            })
        })
        .collect();
    for t in threads {
        t.join().expect("no thread refused");
    }
}

/// A copy of the lock's file held for a moment, as a child holds one from its fork until its program
/// starts, delays taking the lock and never refuses it.
#[test]
fn a_lock_held_a_moment_by_a_copy_of_its_file_is_waited_for() {
    let t = TempDir::new("lock-copy");
    let path = t.0.join("open.lock");
    let copy = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .expect("lock file");
    copy.try_lock().expect("the copy locks it");
    let let_go = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop(copy);
    });
    // Taken at all is the claim: past the patience it is refused. Time on the clock is not asserted, as a
    // loaded machine can wake the thread letting go late, and the last try before the patience ends.
    take_lock(&path, "the test").expect("taken once the copy lets go");
    let_go.join().expect("let go");
}

/// S449: a project's file counts the time its statements take, whether run alone or in a
/// transaction, so a step's time in the database can be told from the rest of it. The count is a
/// number: a file opened again starts from nothing.
#[test]
fn a_project_file_counts_the_time_its_statements_take() {
    let (_t, dir, key, salt) = fixture("spent");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    let store = person.open_project(&p.id, "the test").expect("open");
    let opened = store.time_in_database();
    store
        .db()
        .exec("CREATE TABLE spent_test (a TEXT)", &[])
        .expect("made");
    let made = store.time_in_database();
    assert!(made > opened, "a statement counts");
    store
        .db()
        .tx(|tx| {
            for n in 0..200 {
                tx.exec(
                    "INSERT INTO spent_test (a) VALUES (?1)",
                    &[Val::from(format!("row {n}"))],
                )?;
            }
            Ok::<_, StoreError>(())
        })
        .expect("rows");
    let written = store.time_in_database();
    assert!(written > made, "statements in a transaction count");
    let rows = store
        .db()
        .rows("SELECT a FROM spent_test", &[])
        .expect("read");
    assert_eq!(rows.len(), 200);
    assert!(store.time_in_database() > written, "a query counts");
    drop(store);
    let again = person.open_project(&p.id, "the test").expect("open");
    assert!(again.time_in_database() < written);
}

/// S464: two connections to one file, as a map and an ask in the window are. One transaction reads,
/// another connection writes meanwhile, then the first writes: it waits its turn rather than being
/// refused with "database is locked".
#[test]
fn a_transaction_that_writes_after_another_connection_wrote_waits_its_turn() {
    let t = TempDir::new("tx-turn");
    let path = t.0.join("p.db");
    let open = || {
        let c = Connection::open(&path).expect("open");
        c.pragma_update(None, "journal_mode", "WAL").expect("wal");
        c.busy_timeout(std::time::Duration::from_secs(10))
            .expect("busy");
        c
    };
    open()
        .execute_batch("CREATE TABLE n (v INTEGER)")
        .expect("table");
    let (read, wrote) = (
        std::sync::Arc::new(std::sync::Barrier::new(2)),
        std::sync::Arc::new(std::sync::Barrier::new(2)),
    );
    let other = {
        let (read, wrote) = (read.clone(), wrote.clone());
        let c = open();
        std::thread::spawn(move || {
            read.wait();
            // Writes while the first holds its transaction: with the first a writer from the
            // start, this waits until it commits.
            let done = std::thread::spawn(move || c.execute("INSERT INTO n VALUES (2)", []));
            std::thread::sleep(std::time::Duration::from_millis(100));
            wrote.wait();
            done.join().expect("joined")
        })
    };
    let c = open();
    let first = crate::sql::Db::new(&c).tx(|tx| {
        let rows = tx.rows("SELECT count(*) FROM n", &[])?;
        read.wait();
        wrote.wait();
        tx.exec("INSERT INTO n VALUES (1)", &[])?;
        Ok::<_, StoreError>(rows.len())
    });
    assert!(first.is_ok(), "{first:?}");
    assert_eq!(other.join().expect("joined").expect("the other wrote"), 1);
    let n: i64 = c
        .query_row("SELECT count(*) FROM n", [], |r| r.get(0))
        .expect("count");
    assert_eq!(n, 2);
}

/// S464's review: a walk that only reads runs beside another connection's write, where a transaction
/// that takes its turn to write waits for it.
#[test]
fn a_read_snapshot_runs_beside_a_writer() {
    let t = TempDir::new("tx-read");
    let path = t.0.join("p.db");
    let open = || {
        let c = Connection::open(&path).expect("open");
        c.pragma_update(None, "journal_mode", "WAL").expect("wal");
        c
    };
    let writer = open();
    writer
        .execute_batch("CREATE TABLE n (v INTEGER); BEGIN IMMEDIATE; INSERT INTO n VALUES (1);")
        .expect("a write held open");
    let reader = open();
    reader
        .busy_timeout(std::time::Duration::ZERO)
        .expect("no wait");
    let db = crate::sql::Db::new(&reader);
    let read = db.read_tx(|tx| tx.rows("SELECT v FROM n", &[]));
    assert_eq!(read.expect("read beside the writer").len(), 0);
    let turn = db.tx(|tx| tx.rows("SELECT v FROM n", &[]));
    assert!(
        turn.is_err(),
        "with no wait, a writer's turn is refused: {turn:?}"
    );
    writer.execute_batch("COMMIT").expect("commit");
}

/// S486: emptying tables deletes every row of each, in one go, passes over a table not made here
/// yet, runs each table's triggers, and refuses a name that is not a plain table's.
#[test]
fn tables_are_emptied_together_and_one_not_made_yet_is_passed_over() {
    let (_t, dir, key, salt) = fixture("empty");
    let person = PersonStore::open(&dir, &key, &salt).expect("person");
    let p = person.create_project("Demo").expect("project");
    let store = person.open_project(&p.id, "the app").expect("open");
    const OWNER: Migrations = (
        "empty-owner",
        &[
            "CREATE TABLE a (x INTEGER); CREATE TABLE b (y INTEGER); CREATE TABLE gone (z INTEGER);
           CREATE TRIGGER a_gone AFTER DELETE ON a BEGIN INSERT INTO gone (z) VALUES (OLD.x); END;
           INSERT INTO a (x) VALUES (1), (2); INSERT INTO b (y) VALUES (3);",
        ],
    );
    store.migrate(OWNER).expect("migrate");
    let count = |t: &str| {
        store
            .db()
            .rows(&format!("SELECT count(*) FROM {t}"), &[])
            .expect("count")[0]
            .int(0)
            .expect("n")
    };
    assert_eq!(
        store.empty(&["a", "not_made_yet", "b"]).expect("emptied"),
        3
    );
    assert_eq!((count("a"), count("b"), count("gone")), (0, 0, 2));
    assert!(matches!(
        store.empty(&["a; DROP TABLE b"]),
        Err(StoreError::Refused(_))
    ));
}
