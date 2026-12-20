//! Story S336 (the Backlog's E09): every project's Wiki is kept as a folder named `wiki` in its Working
//! Folder, from the moment it is made; a map passes that folder over and writes each page's file as it
//! writes the page; a folder already there is taken over, a page of the person's at a path a map
//! writes kept as a copy before the map's takes its place; and a link is never written through. The chat model is a stub on this machine.

use super::*;
use crate::wiki_folder;

const MEMO: &str = r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"},{"type":"EVENT","name":"the delay","quote":"decided to delay the launch"}],"relations":[{"from":"Ada Byron","type":"DECIDED","to":"the delay","reason":"she made the call","quote":"Ada Byron decided to delay"}]}"#;
const SUMMARY: &str = r#"{"sentences":[{"text":"It is about the delay.","quote":"the"}]}"#;
const WHOLE: &str = r#"{"sentences":[{"text":"The folder tells of a delay.","rests_on":["S1"]}]}"#;
const DIGEST: &str = r#"{"summary":"Ada Byron decided the delay [c1.2]."}"#;
const OVERVIEW: &str =
    r#"{"overview":"Ada Byron decided to delay the launch [e1], and nothing else here says why."}"#;

/// An app with a chat host, and a Working Folder holding one memo. No project yet.
pub(super) async fn app_and_folder(t: &TempDir, stub: &StubServer) -> (App, PathBuf) {
    script_probe(stub);
    let folder = t.path().join("work");
    std::fs::create_dir_all(&folder).expect("folder");
    // As the app keeps a folder's path: with every link on the way to it followed.
    let folder = folder.canonicalize().expect("canonical");
    std::fs::write(
        folder.join("memo.md"),
        "# Memo\n\nAda Byron decided to delay the launch.",
    )
    .expect("memo");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    (app, folder)
}

pub(super) fn project(app: &App, folder: &Path) -> ProjectEntry {
    app.new_project("Memo", folder).expect("made");
    app.projects().expect("list").remove(0)
}

/// Maps the folder and reads it with the stub's answers: the memo, its summary, the folder's, the
/// chapter's digest and the front page's overview.
pub(super) async fn mapped(app: &App, entry: &ProjectEntry, stub: &StubServer) -> ExtractionRan {
    mapped_telling(app, entry, stub).await.0
}

/// [`mapped`], with what the map told of each Wiki page as it was through with it.
async fn mapped_telling(
    app: &App,
    entry: &ProjectEntry,
    stub: &StubServer,
) -> (ExtractionRan, Vec<(String, crate::PageState)>) {
    mapped_answering(app, entry, stub, &[MEMO, SUMMARY, WHOLE, DIGEST, OVERVIEW]).await
}

/// [`mapped_telling`], the stub answering the map's calls with `answers`, in order.
async fn mapped_answering(
    app: &App,
    entry: &ProjectEntry,
    stub: &StubServer,
    answers: &[&str],
) -> (ExtractionRan, Vec<(String, crate::PageState)>) {
    app.map(entry, |_| {}).expect("mapped");
    for answer in answers {
        stub.script_chat(ChatScript::answer(answer));
    }
    let routes = app.routes(app.level(entry)).await.expect("routes");
    let told = std::cell::RefCell::new(Vec::new());
    let ran = app
        .extract(entry, &routes, |s| {
            if let ExtractStep::WikiPage(p) = s
                && p.state != crate::PageState::Writing
            {
                told.borrow_mut().push((p.path.clone(), p.state.clone()));
            }
        })
        .await
        .expect("ran");
    match ran {
        Extraction::Ran(ran) => (*ran, told.into_inner()),
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    }
}

/// Every file under `dir`, by its path inside it, with its bytes.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).expect("read dir") {
            let p = e.expect("entry").path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.push((
                    p.strip_prefix(dir).expect("under").display().to_string(),
                    std::fs::read(&p).expect("bytes"),
                ));
            }
        }
    }
    out.sort();
    out
}

fn documents(app: &App, entry: &ProjectEntry) -> Vec<String> {
    let store = app.open_project(&entry.id).expect("open");
    let mut paths: Vec<String> = cc_ingest::documents(&store)
        .expect("documents")
        .into_iter()
        .map(|d| d.path)
        .collect();
    paths.sort();
    paths
}

#[tokio::test(flavor = "current_thread")]
async fn every_project_keeps_its_wiki_in_its_working_folder_from_the_moment_it_is_made() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-folder-every").expect("temp");
    let (app, folder) = app_and_folder(&t, &stub).await;
    // Made by the app itself, as `harness` makes one: no window, no act of opening its Wiki.
    let entry = project(&app, &folder);
    let store = app.open_project(&entry.id).expect("open");
    assert_eq!(
        wiki_folder::kept(&store).expect("kept"),
        Some(folder.join("wiki"))
    );
    drop(store);
    // Nothing is made until there is a page to write; the map writes each page there.
    assert!(!folder.join("wiki").exists());
    let ran = mapped(&app, &entry, &stub).await;
    assert!(ran.wiki.expect("wiki").pages >= 4);
    assert!(folder.join("wiki/overview.md").is_file());
    assert_eq!(documents(&app, &entry), ["memo.md"]);
}

/// A project made before the folder was kept (ADR 0121) starts it the first time it is mapped: its
/// pages are written out, and nothing is taken from its file.
#[tokio::test(flavor = "current_thread")]
async fn a_project_made_before_starts_its_wiki_folder_when_it_is_next_mapped() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-folder-before").expect("temp");
    let (app, folder) = app_and_folder(&t, &stub).await;
    let entry = project(&app, &folder);
    // As it was before: no folder kept, a page in its file alone.
    let store = app.open_project(&entry.id).expect("open");
    cc_codex::keep_wiki_in(&store, None).expect("as before");
    cc_codex::Codex::new(&store)
        .expect("codex")
        .at("2026-11-01T00:00:00Z")
        .write(
            cc_codex::Writer::Brief,
            &cc_codex::Page {
                path: "brief.md".into(),
                title: "Brief".into(),
                description: "What the project is for.".into(),
                body_md: "Find out why the launch was late.\n".into(),
                written_by_run: "ask-1".into(),
                as_of: "ask-1".into(),
                ..cc_codex::Page::default()
            },
        )
        .expect("page");
    assert_eq!(wiki_folder::kept(&store).expect("kept"), None);
    drop(store);
    app.map(&entry, |_| {}).expect("mapped");
    assert!(
        std::fs::read_to_string(folder.join("wiki/brief.md"))
            .expect("written out")
            .ends_with("Find out why the launch was late.\n")
    );
    let store = app.open_project(&entry.id).expect("open");
    assert!(
        cc_codex::Codex::new(&store)
            .expect("codex")
            .page("brief.md")
            .expect("read")
            .is_some()
    );
    assert_eq!(documents(&app, &entry), ["memo.md"]);
}

#[tokio::test(flavor = "current_thread")]
async fn once_started_each_page_is_a_file_in_the_working_folders_wiki_and_no_map_reads_it() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-folder-started").expect("temp");
    let (app, folder) = app_and_folder(&t, &stub).await;
    let entry = project(&app, &folder);
    // A folder of the same name further down, and one in a second folder, are read as any other.
    std::fs::create_dir_all(folder.join("notes/wiki")).expect("nested");
    std::fs::write(folder.join("notes/wiki/deep.md"), "A note kept deep down.").expect("deep");
    let second = t.path().join("second");
    std::fs::create_dir_all(second.join("wiki")).expect("second");
    std::fs::write(second.join("wiki/theirs.md"), "Another folder's own wiki.").expect("theirs");
    app.add_folder(&entry.id, &second).expect("added");

    let store = app.open_project(&entry.id).expect("open");
    let started = wiki_folder::start(&store).expect("started");
    let wiki = folder.join("wiki");
    assert_eq!(started.folder.as_deref(), Some(wiki.as_path()));
    assert_eq!(
        started.words,
        format!(
            "The Wiki is the folder {}: each page is a Markdown file there, yours to read and change in any editor.",
            wiki.display()
        )
    );
    // Nothing is made until there is a page to write.
    assert!(!wiki.exists());
    drop(store);

    mapped(&app, &entry, &stub).await;
    let store = app.open_project(&entry.id).expect("open");
    let codex = cc_codex::Codex::new(&store).expect("codex");
    let pages: Vec<String> = codex
        .list()
        .expect("list")
        .into_iter()
        .map(|p| p.path)
        .collect();
    let on_disk: Vec<String> = files(&wiki).into_iter().map(|(p, _)| p).collect();
    assert!(pages.contains(&"overview.md".to_string()), "{pages:?}");
    assert_eq!(on_disk, pages, "the files are exactly the pages");
    assert!(codex.folder_notes().expect("notes").is_empty());
    // The Wiki's own files are no documents; the two other folders named wiki are read.
    let docs = documents(&app, &entry);
    assert!(docs.iter().all(|d| !d.starts_with("wiki/")), "{docs:?}");
    assert!(docs.contains(&"notes/wiki/deep.md".to_string()), "{docs:?}");
    assert!(
        docs.iter().any(|d| d.ends_with("wiki/theirs.md")),
        "{docs:?}"
    );
    // Mapped again, its own pages are still no documents.
    app.map(&entry, |_| {}).expect("mapped again");
    assert_eq!(documents(&app, &entry), docs);
}

#[tokio::test(flavor = "current_thread")]
async fn a_wiki_the_person_already_keeps_is_taken_over_and_a_page_a_map_writes_over_is_kept_as_a_copy()
 {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-folder-own").expect("temp");
    let (app, folder) = app_and_folder(&t, &stub).await;
    // The person's own wiki, named with a capital as they like it, with pages at paths a map writes.
    let wiki = folder.join("Wiki");
    std::fs::create_dir_all(wiki.join("how-we-work")).expect("wiki");
    std::fs::create_dir_all(wiki.join(".git")).expect("git");
    for (path, text) in [
        (
            "index.md",
            "# My index\n\n- [House style](how-we-work/House-Style.md)\n",
        ),
        (
            "overview.md",
            "# Overview\n\nWhat I think this project is about.\n",
        ),
        (
            "how-we-work/House-Style.md",
            "---\nstatus: BINDING\ndescription: How we write here.\n---\n\n# House style\n\nShort sentences.\n",
        ),
        (".git/HEAD", "ref: refs/heads/main\n"),
        ("diagram.svg", "<svg/>"),
    ] {
        std::fs::write(wiki.join(path), text).expect("theirs");
    }
    let theirs = files(&wiki);
    // The window makes the project and starts its Wiki before its first map.
    let entry = project(&app, &folder);
    let store = app.open_project(&entry.id).expect("open");
    let started = wiki_folder::start(&store).expect("started");
    assert_eq!(started.folder.as_deref(), Some(wiki.as_path()));
    // Its three pages were indexed as the project was made, before any map.
    assert_eq!((started.read.indexed, started.read.unchanged), (0, 3));
    drop(store);

    // Two documents now: the memo, and the page of theirs that is no page of the app's (S344).
    const NOTHING: &str = r#"{"entities":[],"relations":[]}"#;
    const STYLE: &str =
        r#"{"sentences":[{"text":"It asks for short sentences.","quote":"Short sentences"}]}"#;
    let (ran, told) = mapped_answering(
        &app,
        &entry,
        &stub,
        // Asked in the documents' order, the page in `Wiki` before the memo.
        &[
            NOTHING, MEMO, STYLE, SUMMARY, WHOLE, WHOLE, WHOLE, DIGEST, OVERVIEW,
        ],
    )
    .await;
    assert!(ran.wiki.expect("wiki").pages >= 4);
    // The folder is taken over: the map says it wrote every page it writes, those at the paths of
    // two pages of theirs among them.
    let state_of = |path: &str| {
        told.iter()
            .rev()
            .find(|(p, _)| p == path)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| panic!("{path} was told"))
    };
    for path in ["timeline.md", "index.md", "overview.md"] {
        assert_eq!(state_of(path), crate::PageState::Written, "{path}");
    }
    // The page they wrote at a path of its own is a document too, read with the memo (ADR 0123,
    // S344). Their pages at the paths a map writes are not: those are the app's pages now.
    assert_eq!(
        documents(&app, &entry),
        ["Wiki/how-we-work/House-Style.md", "memo.md"]
    );
    // The two pages of theirs at paths the map writes are kept as copies, byte for byte, in the Working
    // Folder's backups; every other file of theirs is as it was, where it was.
    let after = files(&wiki);
    for (path, bytes) in &theirs {
        if path == "index.md" || path == "overview.md" {
            assert_eq!(
                &std::fs::read(folder.join("Backups/wiki").join(path)).expect("the copy"),
                bytes,
                "{path} is kept as a copy"
            );
            assert_ne!(
                after.iter().find(|(p, _)| p == path).map(|(_, b)| b),
                Some(bytes),
                "{path} is the map's page now"
            );
        } else {
            assert_eq!(
                after.iter().find(|(p, _)| p == path).map(|(_, b)| b),
                Some(bytes),
                "{path} is as the person left it"
            );
        }
    }
    assert!(wiki.join("timeline.md").is_file());
    assert!(wiki.join("documents").is_dir());
    let store = app.open_project(&entry.id).expect("open");
    let codex = cc_codex::Codex::new(&store).expect("codex");
    assert!(
        codex
            .is_the_persons("how-we-work/House-Style.md")
            .expect("whose")
    );
    for path in ["index.md", "overview.md"] {
        assert!(!codex.is_the_persons(path).expect("whose"), "{path}");
    }
    assert_eq!(
        codex.page("index.md").expect("read").expect("page").title,
        cc_codex::INDEX_TITLE
    );
    assert_eq!(
        codex
            .page("how-we-work/House-Style.md")
            .expect("read")
            .expect("page")
            .description,
        "How we write here."
    );
    // Each page of theirs a map wrote over is named, with where theirs is kept.
    let replaced: Vec<(String, String)> = codex
        .folder_notes()
        .expect("notes")
        .into_iter()
        .filter(|n| n.kind == cc_codex::NoteKind::Held)
        .map(|n| (n.path, n.why))
        .collect();
    assert_eq!(replaced.len(), 2, "{replaced:?}");
    assert_eq!(
        replaced[0],
        (
            "index.md".to_string(),
            "index.md was yours: a run wrote its own page in its place, and yours is kept as Backups/wiki/index.md.".to_string()
        )
    );
    // The copies are no documents: a map never enters the backups. Nor are the map's own pages, at
    // the paths it wrote over theirs or anywhere else in the folder.
    let again = app.map(&entry, |_| {}).expect("mapped again");
    assert_eq!(
        documents(&app, &entry),
        ["Wiki/how-we-work/House-Style.md", "memo.md"]
    );
    // A passage of the page they wrote is evidence like any document's: the search a run looks things
    // up with finds it, in that document, and that is what a claim cites. Words only the app's own
    // pages hold are found in no document.
    {
        let store = app.open_project(&entry.id).expect("open");
        let found = cc_ingest::search(&store, "Short sentences", 5).expect("search");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            found[0].chunk.doc_id,
            cc_ingest::doc_id("Wiki/how-we-work/House-Style.md")
        );
        assert!(
            cc_ingest::search(&store, cc_codex::INDEX_TITLE, 5)
                .expect("search")
                .is_empty(),
            "the map's index is no document"
        );
    }
    // The map says how many of the files it saw are pages they wrote.
    assert_eq!(again.own_pages, 1);
    assert_eq!(
        again.own_pages_words().as_deref(),
        Some("1 of them is a page you wrote in the Wiki's folder, read as a document.")
    );
    // A page of the app's that they change is theirs to the Wiki, and still no document: the next
    // map copies it aside and writes its own again (S337).
    let changed = wiki.join("timeline.md");
    let was = std::fs::read_to_string(&changed).expect("the map's timeline");
    std::fs::write(&changed, format!("{was}\nMy own line.\n")).expect("changed");
    app.map(&entry, |_| {}).expect("mapped once more");
    let store = app.open_project(&entry.id).expect("open");
    assert!(
        cc_codex::Codex::new(&store)
            .expect("codex")
            .is_the_persons("timeline.md")
            .expect("whose")
    );
    drop(store);
    assert_eq!(
        documents(&app, &entry),
        ["Wiki/how-we-work/House-Style.md", "memo.md"]
    );
    // A page the Companion itself made there, on their yes, is the app's own words and no document;
    // once they have edited it, it is theirs and is read (ADR 0123).
    {
        let store = app.open_project(&entry.id).expect("open");
        crate::changes::write_as_agent(
            &store,
            "ask-1",
            "Wiki/Run-Note.md",
            Some("# A note the run made\n\nThe launch was delayed.\n"),
        )
        .expect("the run's page");
    }
    app.map(&entry, |_| {}).expect("mapped");
    assert_eq!(
        documents(&app, &entry),
        ["Wiki/how-we-work/House-Style.md", "memo.md"],
        "a page the run wrote is no document"
    );
    std::fs::write(
        wiki.join("Run-Note.md"),
        "# A note the run made\n\nThe launch was delayed, and I agree.\n",
    )
    .expect("edited by hand");
    app.map(&entry, |_| {}).expect("mapped");
    assert_eq!(
        documents(&app, &entry),
        [
            "Wiki/Run-Note.md",
            "Wiki/how-we-work/House-Style.md",
            "memo.md"
        ],
        "edited by the person, it is theirs"
    );
    // A page of their own that they remove is a document whose file is gone, as any removed file is:
    // the next map says so, and keeps what was read of it.
    std::fs::remove_file(wiki.join("how-we-work/House-Style.md")).expect("removed");
    let again = app.map(&entry, |_| {}).expect("mapped a last time");
    assert_eq!(again.report.missing, ["Wiki/how-we-work/House-Style.md"]);
    let store = app.open_project(&entry.id).expect("open");
    let gone = cc_ingest::documents(&store)
        .expect("documents")
        .into_iter()
        .find(|d| d.path == "Wiki/how-we-work/House-Style.md")
        .expect("still listed");
    assert_eq!(gone.state, cc_ingest::DocState::Missing);
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_wiki_that_is_a_link_is_not_taken_and_nothing_is_written_through_it() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-folder-link").expect("temp");
    let (app, folder) = app_and_folder(&t, &stub).await;
    let elsewhere = t.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("elsewhere");
    std::fs::write(elsewhere.join("mine.md"), "My own page.\n").expect("mine");
    std::os::unix::fs::symlink(&elsewhere, folder.join("wiki")).expect("link");
    let before = files(&elsewhere);
    let entry = project(&app, &folder);
    let store = app.open_project(&entry.id).expect("open");
    let started = wiki_folder::start(&store).expect("started");
    assert_eq!(started.folder, None);
    assert!(
        started
            .words
            .contains("is a link, and the app writes nothing through a link"),
        "{}",
        started.words
    );
    drop(store);
    let ran = mapped(&app, &entry, &stub).await;
    assert!(ran.wiki.expect("wiki").pages >= 4);
    assert_eq!(files(&elsewhere), before);
    // What the link leads to is another source: read as documents, as any link in the folder is.
    assert_eq!(documents(&app, &entry), ["memo.md", "wiki/mine.md"]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_changed_working_folder_takes_the_wiki_with_it_and_a_changed_page_is_copied_before_a_map_writes_over_it()
 {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-folder-moved").expect("temp");
    let (app, folder) = app_and_folder(&t, &stub).await;
    let entry = project(&app, &folder);
    let store = app.open_project(&entry.id).expect("open");
    wiki_folder::start(&store).expect("started");
    drop(store);
    mapped(&app, &entry, &stub).await;
    let wiki = folder.join("wiki");
    let old = files(&wiki);
    assert!(!old.is_empty());

    // The person changes a page in their own editor. The next map reads the folder first, then writes
    // the page again: its page takes the place of theirs, and theirs is kept as a copy.
    let timeline = wiki.join("timeline.md");
    std::fs::write(&timeline, "# Timeline\n\nMy own timeline.\n").expect("edit");
    stub.script_chat(ChatScript::answer(WHOLE));
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    app.extract(&entry, &routes, |_| {}).await.expect("ran");
    assert_eq!(
        std::fs::read_to_string(folder.join("Backups/wiki/timeline.md")).expect("the copy"),
        "# Timeline\n\nMy own timeline.\n"
    );
    let store = app.open_project(&entry.id).expect("open");
    let now = cc_codex::Codex::new(&store)
        .expect("codex")
        .page("timeline.md")
        .expect("read")
        .expect("page");
    assert!(
        now.written_by_run.starts_with("map-"),
        "{}",
        now.written_by_run
    );
    assert_ne!(now.body_md, "# Timeline\n\nMy own timeline.\n");
    drop(store);

    // A second folder becomes the Working Folder: the Wiki is kept there from then on, every page
    // written into it by the next reading, and the old folder's files are left as they are.
    let old = files(&wiki);
    let second = t.path().join("second");
    std::fs::create_dir_all(&second).expect("second");
    let second = second.canonicalize().expect("canonical");
    app.add_folder(&entry.id, &second).expect("added");
    app.set_working_folder(&entry.id, &second).expect("working");
    let store = app.open_project(&entry.id).expect("open");
    assert_eq!(
        wiki_folder::kept(&store).expect("kept"),
        Some(second.join("wiki"))
    );
    let read = wiki_folder::read(&store).expect("read");
    assert_eq!(read.written_out, old.len());
    assert_eq!(files(&wiki), old);
    assert_eq!(
        files(&second.join("wiki"))
            .into_iter()
            .map(|(p, _)| p)
            .collect::<Vec<_>>(),
        old.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>()
    );
}

/// S339: a link in the Working Folder is followed one level by a map, so a reference folder kept
/// elsewhere is read with the folder's own files; a link in another of the project's folders is not.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn a_map_follows_a_link_in_the_working_folder_and_in_no_other_folder() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-links").expect("temp");
    let (app, folder) = app_and_folder(&t, &stub).await;
    let reference = t.path().join("reference");
    std::fs::create_dir_all(reference.join("policies")).expect("reference");
    std::fs::write(
        reference.join("policies/leave.md"),
        "Leave is twenty-five days.",
    )
    .expect("file");
    std::os::unix::fs::symlink(&reference, folder.join("refs")).expect("link");
    let second = t.path().join("second");
    std::fs::create_dir_all(&second).expect("second");
    std::fs::write(second.join("own.md"), "The second folder's own file.").expect("own");
    std::os::unix::fs::symlink(&reference, second.join("refs")).expect("link");
    let entry = project(&app, &folder);
    app.add_folder(&entry.id, &second).expect("added");
    app.map(&entry, |_| {}).expect("mapped");
    let docs = documents(&app, &entry);
    assert!(docs.contains(&"memo.md".to_string()), "{docs:?}");
    assert!(
        docs.contains(&"refs/policies/leave.md".to_string()),
        "{docs:?}"
    );
    assert_eq!(
        docs.iter().filter(|d| d.ends_with("leave.md")).count(),
        1,
        "the other folder's link is passed over: {docs:?}"
    );
    assert!(docs.iter().any(|d| d.ends_with("own.md")), "{docs:?}");
    // The linked file is found where its document says it is, and its words are searched.
    let store = app.open_project(&entry.id).expect("open");
    let file = crate::folders::file_for(&store, "refs/policies/leave.md")
        .expect("found")
        .expect("a file");
    assert_eq!(
        std::fs::read_to_string(file).expect("read"),
        "Leave is twenty-five days."
    );
}
