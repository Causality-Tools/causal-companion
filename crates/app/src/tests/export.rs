//! Story S108: a project is exported under a passphrase, or deleted for good, and the person's own
//! folders are touched by neither (E17-Data-at-Rest.md).

use super::*;
use cc_store::Db;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const PASSPHRASE: &str = "nine lamps over the quay";
/// Text no sample holds, planted in a project's document and in a question asked of it.
const PLANTED: &str = "zephyr-quillon-4471-marmalade";
/// The same for the project that stays.
const STAYS: &str = "osprey-lantern-9920-saffron";

/// Every file under `root` by its path from it: its size, its SHA-256 and when it was last written.
fn tree(root: &Path) -> BTreeMap<PathBuf, (u64, String, std::time::SystemTime)> {
    fn walk(
        root: &Path,
        at: &Path,
        out: &mut BTreeMap<PathBuf, (u64, String, std::time::SystemTime)>,
    ) {
        for e in std::fs::read_dir(at).expect("dir") {
            let path = e.expect("entry").path();
            if path.is_dir() {
                out.insert(
                    path.strip_prefix(root).expect("inside").to_path_buf(),
                    (0, String::new(), std::time::UNIX_EPOCH),
                );
                walk(root, &path, out);
            } else {
                let bytes = std::fs::read(&path).expect("read");
                let written = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .expect("modified");
                out.insert(
                    path.strip_prefix(root).expect("inside").to_path_buf(),
                    (
                        bytes.len() as u64,
                        hex::encode(Sha256::digest(&bytes)),
                        written,
                    ),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// The files under `root` whose bytes hold `needle`, by their paths from it.
fn files_holding(root: &Path, needle: &str) -> Vec<PathBuf> {
    tree(root)
        .into_keys()
        .filter(|p| root.join(p).is_file())
        .filter(|p| {
            std::fs::read(root.join(p))
                .expect("read")
                .windows(needle.len())
                .any(|w| w == needle.as_bytes())
        })
        .collect()
}

/// Whether any row of any table of an opened file holds `needle`, as text or as bytes.
fn rows_hold(db: Db<'_>, needle: &str) -> bool {
    let tables = db
        .rows("SELECT name FROM sqlite_master WHERE type = 'table'", &[])
        .expect("tables");
    tables.iter().any(|t| {
        let name = t.text(0).expect("name");
        // A table whose rows cannot be listed (an index's own bookkeeping) holds no text to find.
        db.rows(&format!("SELECT * FROM \"{name}\""), &[])
            .unwrap_or_default()
            .iter()
            .any(|r| {
                r.values().iter().any(|v| match v {
                    Val::Text(s) => s.contains(needle),
                    Val::Blob(b) => b.windows(needle.len()).any(|w| w == needle.as_bytes()),
                    _ => false,
                })
            })
    })
}

/// A folder of the person's in `t` with one note that holds `text`.
fn folder_with(t: &TempDir, name: &str, text: &str) -> PathBuf {
    let folder = t.path().join(name);
    std::fs::create_dir_all(folder.join("notes")).expect("folder");
    std::fs::write(
        folder.join("notes/quay.md"),
        format!("# The quay\n\nThe harbour master's reference is {text}.\n"),
    )
    .expect("note");
    std::fs::write(folder.join("readme.txt"), "The lamps are lit at dusk.\n").expect("file");
    folder
}

#[test]
fn an_export_is_written_where_the_person_says_and_their_folders_stay_as_they_were() {
    let t = TempDir::new("app-export").expect("temp");
    let keys = Keys::generate();
    let app = App::open(t.path().join("data"), &keys, IfMissing::Create, HOLDER).expect("open");
    let work = folder_with(&t, "work", PLANTED);
    let also = folder_with(&t, "also", "another note");
    let made = app.new_project("Quay: north/east", &work).expect("made");
    app.add_folder(&made.id, &also).expect("a second folder");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let before = (tree(&work), tree(&also));

    let away = t.path().join("away");
    std::fs::create_dir_all(&away).expect("a place of the person's");
    let out = app
        .export_project(&entry.id, &away, PASSPHRASE)
        .expect("exported");

    // A new folder there, named by the project and the day, holding the file and its manifest.
    let away = away.canonicalize().expect("path");
    let name = out
        .folder
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert_eq!(out.folder.parent(), Some(away.as_path()));
    assert!(
        name.starts_with("Quay- north-east export 20")
            && name.len() == "Quay- north-east export 2026-11-10".len(),
        "{name}"
    );
    assert_eq!(out.project, "Quay: north/east");
    assert_eq!(
        tree(&out.folder).into_keys().collect::<Vec<_>>(),
        [PathBuf::from("manifest.json"), PathBuf::from("project.db")]
    );
    assert_eq!(
        out.words(),
        format!(
            "Quay: north/east was exported to {}. It opens only with the passphrase you chose, which is kept nowhere: keep it with the export.",
            out.folder.display()
        )
    );

    // The manifest gives the file's hash and size, and how its key is derived; it holds no key.
    let bytes = std::fs::read(&out.file).expect("file");
    let manifest_text = std::fs::read_to_string(&out.manifest).expect("manifest");
    let manifest: serde_json::Value = serde_json::from_str(&manifest_text).expect("JSON");
    assert_eq!(manifest["format"], "causal-companion project export");
    assert_eq!(manifest["files"][0]["name"], "project.db");
    assert_eq!(
        manifest["files"][0]["sha256"],
        hex::encode(Sha256::digest(&bytes))
    );
    assert_eq!(manifest["files"][0]["sha256"], out.sha256.as_str());
    assert_eq!(manifest["files"][0]["bytes"], bytes.len() as u64);
    assert_eq!(out.bytes, bytes.len() as u64);
    assert_eq!(manifest["files"].as_array().expect("files").len(), 1);
    assert_eq!(manifest["encryption"]["key"], "a passphrase");
    assert_eq!(manifest["encryption"]["kdf"], "PBKDF2_HMAC_SHA512");
    assert_eq!(manifest["app_version"], env!("CARGO_PKG_VERSION"));
    for (what, secret) in [
        ("the data key", hex::encode(keys.data_key.as_bytes())),
        ("the person's salt", hex::encode(keys.person_salt)),
        ("the passphrase", PASSPHRASE.to_string()),
        ("the project's id", entry.id.clone()),
        ("the project's name", "Quay".to_string()),
    ] {
        assert!(
            !manifest_text.contains(&secret),
            "the manifest holds {what}"
        );
    }
    assert!(
        files_holding(&out.folder, PLANTED).is_empty(),
        "the project's text is not readable in the export"
    );
    for key in [keys.data_key.as_bytes(), &keys.person_salt] {
        assert!(!bytes.windows(32).any(|w| w == key), "a key in the export");
    }

    // The passphrase opens it, with what the project read; another opens nothing.
    let export = cc_store::testing::open_export(&out.file, PASSPHRASE).expect("opens");
    assert!(rows_hold(export.db(), PLANTED), "the note's text came too");
    drop(export);
    assert!(matches!(
        cc_store::testing::open_export(&out.file, "nine lamps over the quai"),
        Err(cc_store::StoreError::WrongKey)
    ));

    // A second export the same day is a second folder: nothing is replaced.
    let second = app
        .export_project(&entry.id, &away, PASSPHRASE)
        .expect("exported again");
    assert_eq!(second.folder, away.join(format!("{name} 2")));
    assert_eq!(std::fs::read(&out.file).expect("the first"), bytes);

    // Refused, each in its words, with nothing written: a passphrase too short, or typed two ways…
    let e = app
        .export_project(&entry.id, &away, "short")
        .expect_err("refused");
    assert_eq!(e.entry().problem, "store/export-passphrase");
    let e = crate::export::check_passphrase("short", "short").expect_err("refused");
    assert_eq!(e.entry().problem, "store/export-passphrase");
    let e = crate::export::check_passphrase(PASSPHRASE, "nine lamps over the quai")
        .expect_err("refused");
    assert_eq!(
        e.entry().words(),
        "The two passphrases are not the same. Nothing was written. Type the passphrase again in both boxes, then export again."
    );
    crate::export::check_passphrase(PASSPHRASE, PASSPHRASE).expect("the same, and long enough");
    // …a place that is not a folder, and a folder a project reads, or one inside it.
    let e = app
        .export_project(&entry.id, &away.join("nowhere"), PASSPHRASE)
        .expect_err("refused");
    assert_eq!(e.entry().problem, "app/no-such-folder");
    let work = work.canonicalize().expect("path");
    let e = app
        .export_project(&entry.id, &work, PASSPHRASE)
        .expect_err("refused");
    assert_eq!(
        e.entry().words(),
        format!(
            "{} is a folder the project Quay: north/east reads, and an export is never written into your work. Nothing was written. Choose a folder no project reads, then export again.",
            work.display()
        )
    );
    let also = also.canonicalize().expect("path");
    let e = app
        .export_project(&entry.id, &also.join("notes"), PASSPHRASE)
        .expect_err("refused");
    assert_eq!(
        e.entry().message,
        format!(
            "{} is inside {}, a folder the project Quay: north/east reads, and an export is never written into your work.",
            also.join("notes").display(),
            also.display()
        )
    );
    assert!(matches!(
        app.export_project("nope", &away, PASSPHRASE),
        Err(AppError::Store(cc_store::StoreError::NoSuchProject(_)))
    ));
    assert_eq!(
        std::fs::read_dir(&away).expect("away").count(),
        2,
        "the two exports and nothing else"
    );

    // The person's folders are as they were: after every export and refusal, and after the delete.
    assert_eq!((tree(&work), tree(&also)), before);
    app.delete_project(&entry.id).expect("deleted");
    assert_eq!((tree(&work), tree(&also)), before);
    // The export is the person's now, and outlives the project it was taken from.
    let export = cc_store::testing::open_export(&out.file, PASSPHRASE).expect("still opens");
    assert!(rows_hold(export.db(), PLANTED));
}

#[tokio::test(flavor = "current_thread")]
async fn a_deleted_project_leaves_none_of_its_text_in_the_data_folder() {
    let t = TempDir::new("app-erase").expect("temp");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let root = t.path().join("data");
    let app = App::open(&root, &Keys::generate(), IfMissing::Create, HOLDER).expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let work = folder_with(&t, "work", PLANTED);
    let other = folder_with(&t, "other", STAYS);
    app.new_project("Quay", &work).expect("made");
    app.new_project("Lamp room", &other).expect("made");
    let projects = app.projects().expect("list");
    let (gone, stays) = (projects[0].clone(), projects[1].clone());
    let cancel = cc_host::Cancel::new();
    for (entry, text) in [(&gone, PLANTED), (&stays, STAYS)] {
        app.map(entry, |_| {}).expect("mapped");
        let routes = app.chat_routes(entry).await.expect("routes");
        // The question is kept as a turn of the project's chat, and the host's reply to the run's
        // first call, which repeats the text, is saved in the shared cache.
        stub.script_chat(ChatScript::answer(&format!(
            "The reference {text} is the harbour master's."
        )));
        app.ask_in_chat(
            entry,
            &format!("What is the reference {text} for?"),
            &routes,
            None,
            |_| {},
            &cancel,
        )
        .await
        .expect("asked");
    }
    // Work in progress in the project's scratch folder, which is not a database and not encrypted.
    let dir = app.data_dir().clone();
    std::fs::write(
        dir.scratch(&gone.id).join("draft.txt"),
        format!("A draft about {PLANTED}."),
    )
    .expect("scratch");

    // While the project lives its text is there: in its file's rows, its chat and its scratch folder.
    let store = app.open_project(&gone.id).expect("open");
    assert!(rows_hold(store.db(), PLANTED));
    let turns = store
        .db()
        .rows("SELECT turn FROM chat_turn", &[])
        .expect("turns");
    assert!(turns[0].text(0).expect("turn").contains(PLANTED));
    drop(store);
    let cache = app
        .person()
        .open_shared(cc_models::SHARED_FILE)
        .expect("cache");
    assert!(
        rows_hold(cache.db(), PLANTED),
        "and in the replies saved for it"
    );
    drop(cache);
    assert_eq!(
        files_holding(&root, PLANTED),
        [PathBuf::from("projects")
            .join(&gone.id)
            .join("scratch/draft.txt")]
    );
    let work_before = (tree(&work), tree(&other));
    // A copy of everything of the project's, taken before the delete.
    let copy = t.path().join("copy");
    std::fs::create_dir_all(&copy).expect("dir");
    for e in std::fs::read_dir(dir.project_dir(&gone.id)).expect("project") {
        let e = e.expect("entry");
        if e.path().is_file() {
            std::fs::copy(e.path(), copy.join(e.file_name())).expect("copy");
        }
    }
    assert!(copy.join("project.db").exists());

    app.delete_project(&gone.id).expect("deleted");

    // Its file, its file's log and its scratch folder are gone, and nothing is named for it.
    assert!(!dir.project_dir(&gone.id).exists());
    assert!(
        tree(&root)
            .keys()
            .all(|p| !p.to_string_lossy().contains(&gone.id)),
        "{:?}",
        tree(&root).keys().collect::<Vec<_>>()
    );
    // No byte of the data folder holds its text: every database and its log, the cache, the logs.
    assert_eq!(files_holding(&root, PLANTED), Vec::<PathBuf>::new());
    // Nor does what the app still keeps, read with its keys: the person's file and the shared cache.
    assert!(!rows_hold(app.person().db(), PLANTED));
    let cache = app
        .person()
        .open_shared(cc_models::SHARED_FILE)
        .expect("cache");
    assert!(!rows_hold(cache.db(), PLANTED));
    assert!(
        rows_hold(cache.db(), STAYS),
        "the other project's replies stay"
    );

    // The copy cannot be opened, even put back where it was: its key's salt is gone.
    std::fs::create_dir_all(dir.project_dir(&gone.id)).expect("dir");
    for e in std::fs::read_dir(&copy).expect("copy") {
        let e = e.expect("entry");
        std::fs::copy(e.path(), dir.project_dir(&gone.id).join(e.file_name())).expect("put back");
    }
    assert!(matches!(
        app.open_project(&gone.id),
        Err(AppError::Store(cc_store::StoreError::NoSuchProject(_)))
    ));
    assert!(matches!(
        app.export_project(&gone.id, t.path(), PASSPHRASE),
        Err(AppError::Store(cc_store::StoreError::NoSuchProject(_)))
    ));

    // The project that stays is whole, and both projects' folders are as they were.
    let store = app.open_project(&stays.id).expect("open");
    assert!(rows_hold(store.db(), STAYS));
    assert!(dir.scratch(&stays.id).is_dir());
    assert_eq!((tree(&work), tree(&other)), work_before);
}
