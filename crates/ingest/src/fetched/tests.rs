//! Story S080: a page read from the web is kept as a document of the project (E11-Web-Research.md).
//! The bytes are given here as a fetch would give them: nothing in this crate fetches.

use super::*;
use crate::{InProcess, ParseOut, documents, folder_documents, map_folder, parsed, search};
use cc_store::testing::{TempDir, temp_project};
use std::path::PathBuf;
use std::sync::Mutex;

const DAY: u64 = 24 * 60 * 60;
/// 10 November 2026, 14:02 UTC.
const NOW: u64 = 1_794_319_320;

const LIGHTS: &str = "<html><head><title>Leading lights</title><script>track()</script></head>\
    <body><h1>Leading lights</h1><p>Leading lights are a pair of beacons that mark a channel.</p>\
    <p>A vessel keeps the two in line to stay in safe water.</p></body></html>";

fn page<'a>(address: &'a str, query: Option<&'a str>, at: u64) -> FetchedPage<'a> {
    FetchedPage {
        asked: address,
        address,
        host: "ports.example.org",
        kind: "html",
        query,
        at,
    }
}

fn keep(
    store: &ProjectStore,
    scratch: &TempDir,
    page: &FetchedPage<'_>,
    bytes: &str,
) -> (Document, Kept) {
    keep_fetched(
        store,
        &InProcess,
        scratch.path(),
        page,
        bytes.as_bytes().to_vec(),
        &Caps::default(),
    )
    .expect("kept")
}

/// A parser that reads in process and keeps which file it was given, and whether it was there.
#[derive(Default)]
struct Watching {
    read: Mutex<Vec<(String, PathBuf, bool)>>,
}

impl Parser for Watching {
    fn parse(
        &self,
        kind: &str,
        path: &Path,
        bytes: Vec<u8>,
        caps: &Caps,
    ) -> std::result::Result<ParseOut, FileProblem> {
        let on_disk = std::fs::read(path).is_ok_and(|b| b == bytes);
        self.read
            .lock()
            .expect("read")
            .push((kind.to_string(), path.to_path_buf(), on_disk));
        InProcess.parse(kind, path, bytes, caps)
    }
}

/// A fetched page becomes a document of origin "fetched", Public, whose path is its address, with its
/// host, when it was fetched and the search that found it; its text is read by the parser under the
/// caps and chunked and indexed like a file's.
#[test]
fn a_fetched_page_is_kept_as_a_public_document_with_where_it_came_from() {
    let (_t, store) = temp_project("fetched-kept").expect("project");
    let scratch = TempDir::new("fetched-scratch").expect("scratch");
    let address = "https://ports.example.org/lights";

    let (doc, how) = keep(
        &store,
        &scratch,
        &page(address, Some("harbour lighting"), NOW),
        LIGHTS,
    );
    assert_eq!(how, Kept::New);
    assert_eq!(doc.path, address);
    assert_eq!(doc.id, doc_id(address));
    assert_eq!(doc.kind, "html");
    assert_eq!(doc.state, DocState::Parsed);
    assert_eq!(doc.sha256, hex::encode(Sha256::digest(LIGHTS.as_bytes())));
    assert_eq!(
        doc.fetched,
        Some(Fetched {
            host: "ports.example.org".into(),
            at: NOW,
            at_words: "2026-11-10 14:02 UTC".into(),
            query: Some("harbour lighting".into()),
            also_at: Vec::new(),
        })
    );
    let row = store
        .db()
        .rows(
            "SELECT d.origin, f.level FROM document d JOIN fetched_page f ON f.doc_id = d.id",
            &[],
        )
        .expect("rows");
    assert_eq!(row.len(), 1);
    assert_eq!(row[0].text(0).expect("origin"), FETCHED);
    assert_eq!(row[0].text(1).expect("level"), PUBLIC);

    // Its text is the page's, with no script, and a search finds its passage.
    let text = parsed(&store, &doc.id).expect("parsed").expect("text").text;
    assert_eq!(
        text,
        "Leading lights\nLeading lights\nLeading lights are a pair of beacons that mark a channel.\n\
         A vessel keeps the two in line to stay in safe water."
    );
    let hits = search(&store, "beacons channel", 5).expect("search");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].chunk.doc_id, doc.id);
    assert!(scratch.path().read_dir().expect("dir").next().is_none());
}

/// The page's bytes are read through the parser the caller gives, as a file put by for it and
/// removed once read: in the app that parser is the worker under the parser's policy.
#[test]
fn a_fetched_page_is_read_through_the_parser_it_is_given() {
    let (_t, store) = temp_project("fetched-parser").expect("project");
    let scratch = TempDir::new("fetched-scratch").expect("scratch");
    let watching = Watching::default();
    keep_fetched(
        &store,
        &watching,
        scratch.path(),
        &page("https://ports.example.org/lights", None, NOW),
        LIGHTS.as_bytes().to_vec(),
        &Caps::default(),
    )
    .expect("kept");
    let read = watching.read.lock().expect("read");
    assert_eq!(read.len(), 1, "read once, by the parser");
    let (kind, file, on_disk) = &read[0];
    assert_eq!(kind, "html");
    assert!(file.starts_with(scratch.path()), "{file:?}");
    assert!(on_disk, "the parser was given the page's bytes as a file");
    assert!(!file.exists(), "removed once read");
}

/// Read once: an address fetched under 7 days ago is answered from the project; at 7 days it is not.
/// Fetched again with the same bytes, its document is kept as it is, with the new time.
#[test]
fn an_address_is_answered_from_the_project_for_7_days_and_unchanged_content_keeps_its_document() {
    let (_t, store) = temp_project("fetched-once").expect("project");
    let scratch = TempDir::new("fetched-scratch").expect("scratch");
    let address = "https://ports.example.org/lights";
    let (first, _) = keep(
        &store,
        &scratch,
        &page(address, Some("lights"), NOW),
        LIGHTS,
    );
    let within = |now: u64| {
        fetched_fresh(&store, address, now)
            .expect("looked up")
            .map(|d| d.id)
    };
    assert_eq!(READ_AGAIN_SECS, 7 * DAY);
    assert_eq!(within(NOW), Some(first.id.clone()));
    assert_eq!(within(NOW + 7 * DAY - 1), Some(first.id.clone()));
    assert_eq!(within(NOW + 7 * DAY), None, "at 7 days it is fetched again");
    assert_eq!(
        fetched_since(&store, "https://ports.example.org/other", 0).expect("looked up"),
        None
    );

    // The same bytes again, 8 days on and found by no search: the document stands, its chunks as they
    // were, the time moved on and the search that first found it kept.
    let chunk = |s: &ProjectStore| {
        s.db()
            .rows("SELECT n FROM chunk ORDER BY n", &[])
            .expect("chunks")
            .iter()
            .map(|r| r.int(0).expect("n"))
            .collect::<Vec<_>>()
    };
    let before = chunk(&store);
    let watching = Watching::default();
    let (again, how) = keep_fetched(
        &store,
        &watching,
        scratch.path(),
        &page(address, None, NOW + 8 * DAY),
        LIGHTS.as_bytes().to_vec(),
        &Caps::default(),
    )
    .expect("kept");
    assert_eq!(how, Kept::Same);
    assert_eq!(again.id, first.id);
    assert_eq!(chunk(&store), before, "nothing was read or written again");
    assert!(watching.read.lock().expect("read").is_empty());
    let from = again.fetched.expect("fetched");
    assert_eq!(from.at, NOW + 8 * DAY);
    assert_eq!(from.query.as_deref(), Some("lights"));
    assert_eq!(within(NOW + 9 * DAY), Some(first.id.clone()));

    // Changed content at the address: the same document, read again.
    let changed = LIGHTS.replace("safe water", "the dredged channel");
    let (third, how) = keep(
        &store,
        &scratch,
        &page(address, None, NOW + 20 * DAY),
        &changed,
    );
    assert_eq!(how, Kept::Changed);
    assert_eq!(third.id, first.id);
    assert_ne!(third.sha256, first.sha256);
    let text = parsed(&store, &third.id)
        .expect("parsed")
        .expect("text")
        .text;
    assert!(text.ends_with("to stay in the dredged channel."), "{text}");
    assert_eq!(documents(&store).expect("documents").len(), 1);
}

/// The same content at another address is the same document, both addresses kept for it; a page
/// that redirected is kept under the address it was read at, and the address asked for answers too.
#[test]
fn the_same_content_at_another_address_is_the_same_document() {
    let (_t, store) = temp_project("fetched-same").expect("project");
    let scratch = TempDir::new("fetched-scratch").expect("scratch");
    let (first, _) = keep(
        &store,
        &scratch,
        &page("https://ports.example.org/lights", None, NOW),
        LIGHTS,
    );
    let mirror = "https://mirror.example.net/copies/lights.html";
    let (second, how) = keep(
        &store,
        &scratch,
        &FetchedPage {
            host: "mirror.example.net",
            ..page(mirror, Some("leading lights"), NOW + DAY)
        },
        LIGHTS,
    );
    assert_eq!(how, Kept::Same);
    assert_eq!(second.id, first.id);
    assert_eq!(second.path, "https://ports.example.org/lights");
    let from = second.fetched.expect("fetched");
    assert_eq!(from.also_at, vec![mirror.to_string()]);
    assert_eq!(from.at, NOW, "its own address was fetched when it was");
    assert_eq!(documents(&store).expect("documents").len(), 1);
    assert_eq!(
        fetched_since(&store, mirror, NOW + DAY)
            .expect("looked up")
            .map(|d| d.id),
        Some(first.id.clone())
    );

    // A redirect: asked for at one address, read at another.
    let (moved, how) = keep(
        &store,
        &scratch,
        &FetchedPage {
            asked: "https://ports.example.org/old",
            ..page("https://ports.example.org/tides", None, NOW)
        },
        "<p>High water at noon.</p>",
    );
    assert_eq!(how, Kept::New);
    assert_eq!(moved.path, "https://ports.example.org/tides");
    for address in [
        "https://ports.example.org/old",
        "https://ports.example.org/tides",
    ] {
        assert_eq!(
            fetched_since(&store, address, NOW)
                .expect("looked up")
                .map(|d| d.id),
            Some(moved.id.clone()),
            "{address}"
        );
    }

    // The mirror's content changes: it gets a document of its own, and the first keeps its own.
    let (own, how) = keep(
        &store,
        &scratch,
        &FetchedPage {
            host: "mirror.example.net",
            ..page(mirror, None, NOW + 9 * DAY)
        },
        "<p>The mirror now says something else.</p>",
    );
    assert_eq!(how, Kept::New);
    assert_eq!(own.path, mirror);
    assert_ne!(own.id, first.id);
    let first_again = documents(&store)
        .expect("documents")
        .into_iter()
        .find(|d| d.id == first.id)
        .expect("kept");
    assert_eq!(
        first_again.fetched.expect("fetched").also_at,
        Vec::<String>::new()
    );
}

/// An address has one document. One whose content becomes another page's, or that now redirects to a
/// page of other content, reads as that document, and the document it had of its own is dropped with
/// its passages: nothing is left under its address holding what it no longer says. Another address
/// that shared the dropped document is fetched afresh.
#[test]
fn an_address_that_reads_as_another_document_leaves_none_of_its_own_behind() {
    let (_t, store) = temp_project("fetched-moved").expect("project");
    let scratch = TempDir::new("fetched-scratch").expect("scratch");
    let (lights, tides) = (
        "https://ports.example.org/lights",
        "https://ports.example.org/tides",
    );
    let mirror = "https://mirror.example.net/lights";
    const TIDES: &str = "<p>High water at noon.</p>";
    let (first, _) = keep(&store, &scratch, &page(lights, None, NOW), LIGHTS);
    keep(&store, &scratch, &page(mirror, None, NOW), LIGHTS);
    let (second, _) = keep(&store, &scratch, &page(tides, None, NOW), TIDES);
    let listed = |store: &ProjectStore| -> Vec<String> {
        documents(store)
            .expect("documents")
            .into_iter()
            .map(|d| d.path)
            .collect()
    };
    assert_eq!(listed(&store), [lights, tides]);

    // The first address now serves what the second does: it reads as the second's document.
    let (moved, how) = keep(&store, &scratch, &page(lights, None, NOW + 8 * DAY), TIDES);
    assert_eq!(how, Kept::Same);
    assert_eq!(moved.id, second.id);
    assert_eq!(listed(&store), [tides], "its own document is dropped");
    assert_eq!(
        moved.fetched.expect("fetched").also_at,
        vec![lights.to_string()]
    );
    assert!(
        crate::document_by_path(&store, lights)
            .expect("looked up")
            .is_none(),
        "nothing under the address holds what it no longer says"
    );
    assert!(parsed(&store, &first.id).expect("parsed").is_none());
    assert!(
        search(&store, "beacons channel", 5)
            .expect("search")
            .is_empty(),
        "its passages left the index"
    );
    assert_eq!(
        fetched_since(&store, lights, NOW + 8 * DAY)
            .expect("looked up")
            .map(|d| d.id),
        Some(second.id.clone())
    );
    assert!(
        fetched_since(&store, mirror, 0)
            .expect("looked up")
            .is_none(),
        "the address that shared the dropped document is fetched afresh"
    );
    for d in documents(&store).expect("documents") {
        let from = d.fetched.expect("fetched");
        assert!(!from.host.is_empty() && from.at > 0, "{}", d.path);
    }

    // An address with a document of its own now redirects to a page of other content: it reads as
    // that page's document, and its own is dropped.
    let (old, _) = keep(
        &store,
        &scratch,
        &page("https://ports.example.org/old", None, NOW),
        "<p>The old notice.</p>",
    );
    let (new, how) = keep(
        &store,
        &scratch,
        &FetchedPage {
            asked: "https://ports.example.org/old",
            ..page("https://ports.example.org/new", None, NOW + 8 * DAY)
        },
        "<p>The new notice.</p>",
    );
    assert_eq!(how, Kept::New);
    assert_ne!(new.id, old.id);
    assert_eq!(listed(&store), ["https://ports.example.org/new", tides]);
    assert_eq!(
        fetched_since(&store, "https://ports.example.org/old", NOW + 8 * DAY)
            .expect("looked up")
            .map(|d| d.id),
        Some(new.id)
    );
    let rows = store
        .db()
        .rows(
            "SELECT count(*) FROM document d WHERE d.origin = 'fetched'
             AND NOT EXISTS (SELECT 1 FROM fetched_page f WHERE f.doc_id = d.id AND f.url = d.path)",
            &[],
        )
        .expect("rows");
    assert_eq!(
        rows[0].int(0).expect("count"),
        0,
        "every kept page has its own address"
    );
}

/// Mapping the folder never marks a page read from the web missing, and the folder's documents are
/// the map's own: a fetched page is not among them.
#[test]
fn mapping_never_marks_a_fetched_page_missing_and_it_is_not_one_of_the_folders_documents() {
    let (_t, store) = temp_project("fetched-map").expect("project");
    let scratch = TempDir::new("fetched-scratch").expect("scratch");
    let folder = TempDir::new("fetched-folder").expect("folder");
    std::fs::write(folder.path().join("memo.md"), "The quay lights failed.").expect("write");
    std::fs::write(folder.path().join("gone.md"), "Soon removed.").expect("write");
    map_folder(folder.path(), &store, |_| {}).expect("mapped");
    let (doc, _) = keep(
        &store,
        &scratch,
        &page("https://ports.example.org/lights", None, NOW),
        LIGHTS,
    );

    std::fs::remove_file(folder.path().join("gone.md")).expect("removed");
    let report = map_folder(folder.path(), &store, |_| {}).expect("mapped again");
    assert_eq!(report.missing, vec!["gone.md".to_string()]);
    let all = documents(&store).expect("documents");
    let fetched = all.iter().find(|d| d.id == doc.id).expect("still listed");
    assert_eq!(fetched.state, DocState::Parsed);
    assert!(parsed(&store, &doc.id).expect("parsed").is_some());
    assert_eq!(all.len(), 3);
    assert_eq!(
        folder_documents(&store)
            .expect("folder's")
            .iter()
            .map(|d| d.path.as_str())
            .collect::<Vec<_>>(),
        ["gone.md", "memo.md"]
    );
}

/// A page that cannot be read is kept listed with why, in a page's words, its address kept; one over
/// a cap is read in part and says so.
#[test]
fn a_page_that_cannot_be_read_is_listed_with_why_and_its_address_kept() {
    let (_t, store) = temp_project("fetched-unread").expect("project");
    let scratch = TempDir::new("fetched-scratch").expect("scratch");
    let image = "https://ports.example.org/chart.png";
    let (doc, how) = keep(
        &store,
        &scratch,
        &FetchedPage {
            kind: "image/png",
            ..page(image, None, NOW)
        },
        "\u{89}PNG",
    );
    assert_eq!(how, Kept::New);
    assert_eq!(doc.state, DocState::Unreadable);
    assert_eq!(
        doc.problem.as_deref(),
        Some(
            "Couldn't read this page: it is a file of type image/png, which the app does not read yet."
        )
    );
    assert_eq!(doc.path, image);
    assert!(parsed(&store, &doc.id).expect("parsed").is_none());
    assert!(
        fetched_since(&store, image, NOW)
            .expect("looked up")
            .is_some()
    );

    let (broken, _) = keep(
        &store,
        &scratch,
        &FetchedPage {
            kind: "pdf",
            ..page("https://ports.example.org/report.pdf", None, NOW)
        },
        "%PDF-1.7 not really a PDF",
    );
    assert_eq!(broken.state, DocState::Unreadable);
    assert!(
        broken
            .problem
            .as_deref()
            .is_some_and(|p| p.starts_with("Couldn't read this page, a .pdf file: ")),
        "{:?}",
        broken.problem
    );

    let long = format!("<p>{}</p>", "Tide tables are long. ".repeat(40));
    let (cut, _) = keep_fetched(
        &store,
        &InProcess,
        scratch.path(),
        &page("https://ports.example.org/long", None, NOW),
        long.into_bytes(),
        &Caps {
            max_chars: 100,
            ..Caps::default()
        },
    )
    .expect("kept");
    assert_eq!(cut.state, DocState::ReadInPart);
    assert!(
        cut.problem
            .as_deref()
            .is_some_and(|p| p.starts_with("Read in part: the page has ")),
        "{:?}",
        cut.problem
    );
    assert_eq!(
        parsed(&store, &cut.id)
            .expect("parsed")
            .expect("text")
            .text
            .chars()
            .count(),
        100
    );
}
