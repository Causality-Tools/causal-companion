//! Story S216 (the Backlog's E09): the person writes a page of their own from the Wiki's view, and changes
//! one. It is a Markdown file in the Wiki's folder, theirs, indexed at once; a page the app writes from
//! the map is not opened for editing. The chat model is a stub on this machine.

use super::wiki_folder::{app_and_folder, mapped, project};
use super::*;
use crate::wiki_pages;

fn problem<T: std::fmt::Debug>(r: crate::Result<T>) -> String {
    match r.expect_err("refused") {
        AppError::Work(e) => e.problem.to_string(),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_new_page_is_a_file_of_the_persons_in_the_wikis_folder_indexed_at_once() {
    let t = TempDir::new("wiki-pages-new").expect("temp");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let (app, folder) = app_and_folder(&t, &stub).await;
    let entry = project(&app, &folder);
    let store = app.open_project(&entry.id).expect("store");

    let path = wiki_pages::write_new(&store, "  House style ", "Write dates as 14 March 2026.")
        .expect("written");
    assert_eq!(path, "House-style.md");
    let file = folder.join("wiki").join(&path);
    assert_eq!(
        std::fs::read_to_string(&file).expect("file"),
        "# House style\n\nWrite dates as 14 March 2026.\n"
    );
    // Theirs, listed and found by its words, with no further reading of the folder asked for.
    let codex = cc_codex::Codex::new(&store).expect("codex");
    assert!(codex.is_the_persons(&path).expect("read"));
    let page = codex.page(&path).expect("read").expect("indexed");
    assert_eq!(page.title, "House style");
    let found = codex.search("March", 5).expect("search");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, path);

    // A text that opens with its own heading keeps it, and is titled by it.
    let own = wiki_pages::write_new(&store, "Terms", "# Our terms\n\nPHI is public health.")
        .expect("written");
    assert_eq!(
        std::fs::read_to_string(folder.join("wiki").join(&own)).expect("file"),
        "# Our terms\n\nPHI is public health.\n"
    );

    // Refused beside the field: no title, no text, a name already there in any case.
    assert_eq!(
        problem(wiki_pages::write_new(&store, " ?! ", "Some text.")),
        "wiki/page-untitled"
    );
    assert_eq!(
        problem(wiki_pages::write_new(&store, "Notes", "  \n")),
        "wiki/page-empty"
    );
    assert_eq!(
        problem(wiki_pages::write_new(&store, "house STYLE", "Other text.")),
        "wiki/page-exists"
    );
    assert_eq!(
        std::fs::read_to_string(&file).expect("file"),
        "# House style\n\nWrite dates as 14 March 2026.\n",
        "the page there is as it was"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_page_of_the_persons_is_changed_and_a_page_the_map_writes_is_not_opened() {
    let t = TempDir::new("wiki-pages-edit").expect("temp");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let (app, folder) = app_and_folder(&t, &stub).await;
    let entry = project(&app, &folder);
    mapped(&app, &entry, &stub).await;
    let store = app.open_project(&entry.id).expect("store");
    let wiki = folder.join("wiki");

    // A page written in another editor is theirs too, and opens as its file holds it.
    std::fs::write(
        wiki.join("How-we-bid.md"),
        "# How we bid\n\nTwo people sign off.\n",
    )
    .expect("write");
    let source = wiki_pages::source(&store, "How-we-bid.md").expect("source");
    assert_eq!(source.text, "# How we bid\n\nTwo people sign off.\n");

    wiki_pages::save(
        &store,
        "How-we-bid.md",
        "# How we bid\n\nThree people sign off.",
    )
    .expect("saved");
    assert_eq!(
        std::fs::read_to_string(wiki.join("How-we-bid.md")).expect("file"),
        "# How we bid\n\nThree people sign off.\n"
    );
    let codex = cc_codex::Codex::new(&store).expect("codex");
    assert_eq!(codex.search("Three", 5).expect("search").len(), 1);
    assert!(codex.search("Two", 5).expect("search").is_empty());

    // The map's own page: neither opened for editing nor written, and its file is as the map left it.
    let before = std::fs::read(wiki.join("index.md")).expect("the map's index");
    assert_eq!(
        problem(wiki_pages::source(&store, "index.md")),
        "wiki/page-not-yours"
    );
    assert_eq!(
        problem(wiki_pages::save(&store, "index.md", "Mine now.")),
        "wiki/page-not-yours"
    );
    assert_eq!(std::fs::read(wiki.join("index.md")).expect("index"), before);

    // Failures: an empty save, and a path that leaves the folder, change nothing.
    assert_eq!(
        problem(wiki_pages::save(&store, "How-we-bid.md", " ")),
        "wiki/page-empty"
    );
    assert!(wiki_pages::save(&store, "../memo.md", "Not this.").is_err());
    assert_eq!(
        std::fs::read_to_string(folder.join("memo.md")).expect("memo"),
        "# Memo\n\nAda Byron decided to delay the launch."
    );
    // Nothing is left beside a page that was saved.
    assert!(
        std::fs::read_dir(&wiki)
            .expect("wiki")
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().ends_with(".saving"))
    );
}
