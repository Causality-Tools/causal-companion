//! Story S041 (and the chunking part of S044): map a folder, hash and skip, chunk into FTS5.

use super::*;
use cc_store::testing::{TempDir, temp_project};

fn write(root: &Path, rel: &str, text: &[u8]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().expect("parent")).expect("dirs");
    std::fs::write(p, text).expect("write");
}

fn folder() -> TempDir {
    let t = TempDir::new("ingest-folder").expect("temp");
    let r = t.path();
    write(
        r,
        "notes/memo.md",
        b"# Memo\n\nAda Byron decided to delay the launch.\n\nThe parts arrived late.",
    );
    write(
        r,
        "minutes.txt",
        "Le comit\u{e9} a vot\u{e9}. The delay was agreed on 1 March.".as_bytes(),
    );
    write(r, "broken.pdf", b"%PDF-1.7 not really a PDF");
    write(r, "broken.docx", b"PK not a Word package");
    write(r, "sheet.numbers", b"PK not read yet");
    write(r, "bad.txt", &[0xff, 0xfe, 0x00, 0x41]);
    write(r, ".hidden.txt", b"never read");
    write(r, ".DS_Store", b"never read");
    write(r, "~$broken.docx", b"Word's lock file, never read");
    write(r, "notes/Thumbs.db", b"never read");
    write(r, "node_modules/pkg/readme.txt", b"never read");
    t
}

/// The Finder's hidden flag, read from a file's flags: such a file or folder is no part of the folder's
/// documents. (Setting the flag takes a system call the tests may not make; the walk was seen to pass
/// over a flagged file and a flagged folder by hand.)
#[cfg(target_os = "macos")]
#[test]
fn what_the_finder_hides_is_told_by_its_flag() {
    assert!(hides(0x8000));
    assert!(hides(0x8000 | 0x0020));
    assert!(!hides(0));
    assert!(!hides(0x0020), "a compressed file is not hidden");
}

#[test]
fn files_the_system_or_an_office_program_keeps_are_hidden_by_name() {
    for name in [
        ".DS_Store",
        ".hidden.txt",
        "~$report.docx",
        "~$budget.xlsx",
        "Thumbs.db",
        "desktop.ini",
        "Icon\r",
    ] {
        assert!(is_hidden_name(name), "{name:?}");
    }
    for name in [
        "report.docx",
        "~report.docx",
        "$budget.xlsx",
        "thumbs.md",
        "Icon",
    ] {
        assert!(!is_hidden_name(name), "{name:?}");
    }
}

#[test]
fn a_folder_is_mapped_chunked_and_searchable() {
    let f = folder();
    let (_t, store) = temp_project("map").expect("project");
    let mut seen = Vec::new();
    let report = map_folder(f.path(), &store, |p| {
        seen.push((p.done, p.total, p.path.to_string()))
    })
    .expect("map");
    assert_eq!(
        report.files_seen, 6,
        "hidden files and dependency folders are skipped"
    );
    assert_eq!(report.parsed, 2);
    assert_eq!(report.unchanged, 0);
    assert_eq!(
        report
            .unreadable
            .iter()
            .map(|n| (n.path.as_str(), n.problem.entry().problem))
            .collect::<Vec<_>>(),
        [
            ("bad.txt", "ingest/not-text"),
            ("broken.docx", "ingest/damaged"),
            ("broken.pdf", "ingest/damaged"),
            ("sheet.numbers", "ingest/not-read-yet")
        ]
    );
    assert_eq!(
        report.unreadable[0].why,
        "Couldn't open this file: it is not plain text (UTF-8)."
    );
    assert_eq!(seen.last(), Some(&(6, 6, "sheet.numbers".to_string())));

    let docs = documents(&store).expect("documents");
    assert_eq!(docs.len(), 6);
    let memo = docs
        .iter()
        .find(|d| d.path == "notes/memo.md")
        .expect("memo");
    assert_eq!(memo.state, DocState::Parsed);
    let text = parsed(&store, &memo.id).expect("parsed").expect("has text");
    assert_eq!(
        text.pages,
        [PageSpan {
            number: 1,
            start: 0,
            end: text.text.chars().count(),
            kind: PageKind::Page,
        }]
    );
    // Every chunk is a verbatim slice of the parsed text at its offsets.
    for c in chunks(&store, &memo.id).expect("chunks") {
        let slice: String = text
            .text
            .chars()
            .skip(c.start)
            .take(c.end - c.start)
            .collect();
        assert_eq!(slice, c.text);
    }

    let hits = search(&store, "delay launch", 10).expect("search");
    assert_eq!(hits.len(), 2);
    assert_eq!(
        hits[0].chunk.doc_id, memo.id,
        "the chunk with both words ranks first"
    );
    assert!(hits[0].snippet.contains("[delay]"));
    // Diacritics fold, and query syntax never reaches FTS5.
    assert_eq!(search(&store, "comite", 10).expect("folded").len(), 1);
    assert!(search(&store, "\"unbalanced AND (", 10).is_ok());
    assert!(search(&store, "  ", 10).expect("empty").is_empty());
}

#[test]
fn unchanged_files_are_skipped_changed_ones_remapped_and_gone_ones_marked_missing() {
    let f = folder();
    let (_t, store) = temp_project("remap").expect("project");
    map_folder(f.path(), &store, |_| {}).expect("first");
    write(f.path(), "minutes.txt", b"The delay was cancelled.");
    std::fs::remove_file(f.path().join("notes/memo.md")).expect("remove");
    let report = map_folder(f.path(), &store, |_| {}).expect("second");
    assert_eq!(report.parsed, 1, "only the changed file is parsed again");
    assert_eq!(
        report.unchanged, 0,
        "the unreadable files are tried again, the rest changed"
    );
    assert_eq!(report.missing, ["notes/memo.md"]);
    assert_eq!(search(&store, "cancelled", 10).expect("new text").len(), 1);
    assert!(
        search(&store, "comite", 10)
            .expect("old text gone")
            .is_empty()
    );
    // The missing document keeps its text, so evidence pointing at it still opens.
    let memo = doc_id("notes/memo.md");
    assert!(parsed(&store, &memo).expect("parsed").is_some());
    let report = map_folder(f.path(), &store, |_| {}).expect("third");
    assert_eq!(report.parsed, 0);
    assert_eq!(report.unchanged, 1);
}

#[test]
fn a_stop_after_one_file_stops_before_the_second_and_the_next_mapping_picks_up() {
    let f = folder();
    let (_t, store) = temp_project("stop").expect("project");
    let done = std::cell::Cell::new(0);
    let report = map_folder_until(
        f.path(),
        &store,
        &Caps::default(),
        |p| done.set(p.done),
        &|| done.get() >= 1,
    )
    .expect("stopped, not failed");
    assert!(report.stopped);
    assert_eq!(done.get(), 1, "the second file was never started");
    assert_eq!(documents(&store).expect("docs").len(), 1);
    assert!(
        report.missing.is_empty(),
        "nothing is marked missing by a stop"
    );

    let report = map_folder(f.path(), &store, |_| {}).expect("again");
    assert!(!report.stopped);
    assert_eq!(report.files_seen, 6);
    assert_eq!(
        documents(&store).expect("docs").len(),
        6,
        "it picks up the rest"
    );
}

#[test]
fn chunks_cover_the_text_and_break_at_paragraphs() {
    let para = "word ".repeat(100);
    let text = format!("{para}\n\n{para}\n\n{para}\n\n{para}");
    let cs = chunk_text(&text);
    assert!(cs.len() >= 2);
    for (s, e, body) in &cs {
        assert!(e - s <= MAX_CHUNK_CHARS);
        assert_eq!(&text.chars().skip(*s).take(e - s).collect::<String>(), body);
        assert!(!body.starts_with(char::is_whitespace) && !body.ends_with(char::is_whitespace));
    }
    let covered: usize = cs
        .iter()
        .map(|(_, _, b)| b.chars().filter(|c| !c.is_whitespace()).count())
        .sum();
    assert_eq!(covered, text.chars().filter(|c| !c.is_whitespace()).count());
    assert!(chunk_text("   ").is_empty());
}

#[test]
fn a_folder_that_is_not_there_says_so() {
    let (_t, store) = temp_project("nofolder").expect("project");
    let e = map_folder(Path::new("/no/such/folder/here"), &store, |_| {}).expect_err("missing");
    assert_eq!(e.entry().problem, "ingest/no-such-folder");
    assert_eq!(
        e.entry().words(),
        "The folder /no/such/folder/here could not be found. Check it has not been moved or renamed, then choose it again."
    );
}

/// The demo folder's answer key: `(file, verbatim quote)` from its "Supporting quotes" table.
fn key_quotes(key: &str) -> Vec<(String, String)> {
    key.lines()
        .skip_while(|l| !l.starts_with("## Supporting quotes"))
        .filter_map(|l| {
            let cells: Vec<&str> = l.split('|').map(str::trim).collect();
            let file = cells.get(2)?.strip_prefix('`')?.strip_suffix('`')?;
            Some((file.to_string(), cells.get(3)?.to_string()))
        })
        .collect()
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn the_demo_folder_is_parsed_chunked_searchable_and_skipped_when_unchanged() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    // A copy of its files alone: a Wiki a person's own window kept in the samples is no part of them (git
    // ignores it).
    let copy = TempDir::new("demo-files").expect("temp");
    let folder = copy.path().to_path_buf();
    for e in std::fs::read_dir(root.join("demo-folder")).expect("the demo folder") {
        let e = e.expect("entry");
        if e.path().is_file() {
            std::fs::copy(e.path(), folder.join(e.file_name())).expect("copy");
        }
    }
    let (_t, store) = temp_project("demo").expect("project");
    let report = map_folder(&folder, &store, |_| {}).expect("map");
    assert_eq!(report.files_seen, 13);
    // Every file is read, its two PDFs included (S143).
    assert_eq!(report.parsed, 13, "unreadable: {:?}", report.unreadable);
    assert!(report.unreadable.is_empty());
    assert!(report.read_in_part.is_empty());
    assert_eq!(report.caps, Caps::default());

    let docs = documents(&store).expect("documents");
    let by_path = |p: &str| docs.iter().find(|d| d.path == p).expect(p);
    for d in docs.iter().filter(|d| d.state == DocState::Parsed) {
        let text = parsed(&store, &d.id).expect("parsed").expect("text").text;
        for c in chunks(&store, &d.id).expect("chunks") {
            let slice: String = text.chars().skip(c.start).take(c.end - c.start).collect();
            assert_eq!(slice, c.text, "{} chunk {}", d.path, c.id);
        }
    }

    let quotes =
        key_quotes(&std::fs::read_to_string(root.join("demo-folder.key.md")).expect("key"));
    assert_eq!(quotes.len(), 22);
    let mut missed_by_search = Vec::new();
    for (file, quote) in &quotes {
        let doc = by_path(file);
        let text = parsed(&store, &doc.id).expect("parsed").expect("text").text;
        assert!(
            text.contains(quote.as_str()) || squash(&text).contains(&squash(quote)),
            "{file}: {quote:?} is not in the parsed text:\n{text}"
        );
        let hits = search(&store, quote, 5).expect("search");
        if !hits
            .iter()
            .any(|h| h.chunk.doc_id == doc.id && squash(&h.chunk.text).contains(&squash(quote)))
        {
            missed_by_search.push(format!("{file}: {quote}"));
        }
    }
    assert!(
        missed_by_search.is_empty(),
        "search's top five missed: {missed_by_search:#?}"
    );

    // The documents' own dates, for the timeline.
    let dates: Vec<(&str, Option<&str>)> = docs
        .iter()
        .map(|d| (d.path.as_str(), d.date.as_deref()))
        .collect();
    eprintln!("{dates:#?}");
    assert_eq!(
        by_path("08-display-cases-furnace-failure.eml")
            .date
            .as_deref(),
        Some("2026-02-19")
    );
    assert_eq!(
        by_path("02-conservation-cover-note.txt").date.as_deref(),
        Some("2026-01-16")
    );
    assert_eq!(
        by_path("05-fit-out-handover.docx").date.as_deref(),
        Some("2026-02-06")
    );
    assert_eq!(
        by_path("07-fire-safety-inspection.pdf").date.as_deref(),
        Some("2026-02-17")
    );

    let again = map_folder(&folder, &store, |_| {}).expect("again");
    assert_eq!(
        (again.unchanged, again.parsed),
        (13, 0),
        "a second mapping skips every unchanged file"
    );
}

#[test]
fn caps_skip_or_cut_a_file_and_say_so() {
    let f = folder();
    let (_t, store) = temp_project("caps").expect("project");
    let caps = Caps {
        max_file_bytes: 60,
        max_chars: 20,
        ..Caps::default()
    };
    let report = map_folder_with(f.path(), &store, &caps, |_| {}).expect("map");
    assert_eq!(report.caps, caps);
    let memo = report
        .unreadable
        .iter()
        .find(|n| n.path == "notes/memo.md")
        .expect("memo too large");
    assert_eq!(
        memo.why,
        "Couldn't open this file: it is 71 bytes, over the 60 bytes a file may be."
    );
    let minutes = report
        .read_in_part
        .iter()
        .find(|n| n.path == "minutes.txt")
        .expect("cut");
    assert_eq!(minutes.problem.entry().problem, "ingest/too-long");
    assert_eq!(
        minutes.problem.entry().words(),
        "Read in part: the file has 50 characters and the first 20 were read. The rest of it is not in the project; split the file to read it all."
    );
    let doc = documents(&store)
        .expect("docs")
        .into_iter()
        .find(|d| d.path == "minutes.txt")
        .expect("doc");
    assert_eq!(doc.state, DocState::ReadInPart);
    assert_eq!(
        parsed(&store, &doc.id)
            .expect("p")
            .expect("t")
            .text
            .chars()
            .count(),
        20
    );
}

#[test]
fn dates_are_read_in_the_common_forms() {
    for (s, want) in [
        ("Tuesday 24 February 2026", Some("2026-02-24")),
        ("Thu, 19 Feb 2026 16:05:00 +0000", Some("2026-02-19")),
        ("February 24, 2026", Some("2026-02-24")),
        ("2026-03-12", Some("2026-03-12")),
        ("next spring", None),
        ("March 2026", None),
    ] {
        assert_eq!(parse_date(s).as_deref(), want, "{s}");
    }
}

#[test]
fn a_documents_date_and_status_are_read_from_the_fields_at_its_top() {
    let page = "# Strategy\n\n_Part of: Workshop · Owner: Sales · Last updated: 2026-10-21 · Status: **draft for leadership decision**_\n\nBody.";
    assert_eq!(parse::date_line(page).as_deref(), Some("2026-10-21"));
    assert_eq!(
        parse::status_line(page).as_deref(),
        Some("draft for leadership decision")
    );
    assert_eq!(
        parse::date_line("Date: Tuesday 24 February 2026").as_deref(),
        Some("2026-02-24")
    );
    // A field in code marks is about code, not the page; a long value is a sentence, not a status.
    assert_eq!(
        parse::status_line("*   **`status: \"published\"`** is the switch for sectors"),
        None
    );
    assert_eq!(
        parse::status_line(&format!("Status: {}", "very long ".repeat(10))),
        None
    );
}

#[test]
fn a_mapped_documents_date_and_status_are_read_again_when_their_rules_change() {
    let t = TempDir::new("ingest-stated").expect("temp");
    write(
        t.path(),
        "plan.md",
        "_Owner: Sales · Last updated: 2026-10-21 · Status: **plan**_\n\nWe will do it.".as_bytes(),
    );
    let (_t, store) = temp_project("stated").expect("project");
    map_folder(t.path(), &store, |_| {}).expect("map");
    let doc = |store: &ProjectStore| documents(store).expect("docs").remove(0);
    let d = doc(&store);
    assert_eq!(
        (d.date.as_deref(), d.status.as_deref()),
        (Some("2026-10-21"), Some("plan"))
    );
    // As if mapped under older rules: the next mapping reads them again with no new parse.
    store
        .db()
        .exec(
            "UPDATE document SET doc_date = NULL, doc_status = NULL, stated = NULL",
            &[],
        )
        .expect("cleared");
    let again = map_folder(t.path(), &store, |_| {}).expect("again");
    assert_eq!((again.parsed, again.unchanged), (0, 1));
    let d = doc(&store);
    assert_eq!(
        (d.date.as_deref(), d.status.as_deref()),
        (Some("2026-10-21"), Some("plan"))
    );
}

#[test]
fn the_walk_skips_links_and_deep_folders_and_never_writes_a_source() {
    let f = folder();
    let deep: String = (0..=MAX_DEPTH).map(|i| format!("d{i}/")).collect();
    write(f.path(), &format!("{deep}too-deep.txt"), b"never read");
    std::os::unix::fs::symlink(f.path().join("minutes.txt"), f.path().join("link.txt"))
        .expect("link");
    let hashes = |root: &Path| {
        let root = Root {
            path: root.to_path_buf(),
            prefix: String::new(),
            skip: Vec::new(),
            links: false,
            keep: Vec::new(),
        };
        let mut walking = Walking::of(&root);
        walk(&mut walking, &root.path, 0, false).expect("walk");
        walking
            .out
            .iter()
            .map(|(p, rel)| {
                (
                    rel.clone(),
                    hex::encode(Sha256::digest(std::fs::read(p).expect("read"))),
                )
            })
            .collect::<Vec<_>>()
    };
    let before = hashes(f.path());
    assert!(
        before
            .iter()
            .all(|(rel, _)| rel != "link.txt" && !rel.ends_with("too-deep.txt"))
    );
    {
        let (_t, store) = temp_project("untouched").expect("project");
        let report = map_folder(f.path(), &store, |_| {}).expect("map");
        assert_eq!(report.files_seen, before.len());
    }
    assert_eq!(
        hashes(f.path()),
        before,
        "mapping and dropping the project left every source as it was"
    );
}

#[test]
fn a_document_is_found_by_its_path_or_a_unique_end_of_it() {
    let f = folder();
    write(f.path(), "other/memo.md", b"Another memo.");
    let (_t, store) = temp_project("by-path").expect("project");
    map_folder(f.path(), &store, |_| {}).expect("map");
    let by = |p: &str| document_by_path(&store, p);
    assert_eq!(
        by("minutes.txt").expect("ok").map(|d| d.path),
        Some("minutes.txt".into())
    );
    assert_eq!(
        by("notes/memo.md").expect("ok").map(|d| d.path),
        Some("notes/memo.md".into())
    );
    assert_eq!(by("nothing.md").expect("ok"), None);
    let e = by("memo.md").expect_err("two end that way");
    assert_eq!(
        e.entry().words(),
        "More than one document ends with memo.md: notes/memo.md, other/memo.md. Give more of the path, so that only one matches."
    );
}

#[test]
fn a_percent_encoded_name_is_found_in_either_spelling() {
    let f = folder();
    write(f.path(), "Workshop/Strategy-26%2D27.md", b"The strategy.");
    write(f.path(), "Workshop/Plan 2027.md", b"The plan.");
    let (_t, store) = temp_project("by-encoded-path").expect("project");
    map_folder(f.path(), &store, |_| {}).expect("map");
    let by = |p: &str| document_by_path(&store, p).expect("ok").map(|d| d.path);
    let encoded = Some("Workshop/Strategy-26%2D27.md".to_string());
    assert_eq!(by("Workshop/Strategy-26%2D27.md"), encoded, "as saved");
    assert_eq!(by("Workshop/Strategy-26-27.md"), encoded, "decoded");
    assert_eq!(by("Strategy-26-27.md"), encoded, "decoded, by its end");
    assert_eq!(
        by("Workshop/Plan%202027.md"),
        Some("Workshop/Plan 2027.md".to_string()),
        "encoded, of a plain name"
    );
    assert_eq!(by("Workshop/Strategy-26-28.md"), None);
}

/// Why OCR reads nothing on `pages` pages that paint shapes and no picture: there is nothing to give the
/// engine where there is one, and no engine elsewhere.
fn no_picture(pages: usize) -> String {
    if cfg!(all(feature = "ocr", target_os = "macos")) {
        Unread::NoPicture.words(pages)
    } else {
        Unread::NoEngine.words(pages)
    }
}

/// S143: PDFs (made by macOS's Quartz, `samples/pdf.sources/`) are read a span a page; a locked one and a
/// scan are named with why, and a scanned page among read ones is named, never dropped.
#[test]
fn pdfs_are_read_a_span_a_page_and_locked_or_scanned_ones_are_named() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pdf");
    let f = TempDir::new("pdf-folder").expect("temp");
    for name in ["terms.pdf", "locked.pdf", "scan.pdf", "part-scan.pdf"] {
        std::fs::copy(samples.join(name), f.path().join(name)).expect("copy");
    }
    let (_t, store) = temp_project("pdf").expect("project");
    let report = map_folder(f.path(), &store, |_| {}).expect("map");
    assert_eq!(report.parsed, 2);
    let notes = |list: &[FileNote]| {
        list.iter()
            .map(|n| (n.path.clone(), n.why.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        notes(&report.unreadable),
        [
            (
                "locked.pdf".to_string(),
                "Couldn't open this .pdf file: it is locked with a password.".to_string()
            ),
            (
                "scan.pdf".to_string(),
                format!(
                    "Couldn't read this file: none of its 2 pages has text the app can read, and {} (it may be a scan).",
                    no_picture(2)
                )
            )
        ]
    );
    assert_eq!(
        notes(&report.read_in_part),
        [(
            "part-scan.pdf".to_string(),
            format!(
                "Read in part: couldn't read page 2, which has no text the app can read, and {}.",
                no_picture(1)
            )
        )]
    );

    let docs = documents(&store).expect("documents");
    let terms = docs.iter().find(|d| d.path == "terms.pdf").expect("terms");
    assert_eq!(terms.state, DocState::Parsed);
    assert!(terms.date.is_some(), "a PDF's properties give its date");
    let parsed = parsed(&store, &terms.id).expect("parsed").expect("text");
    let page = |p: &PageSpan| -> String {
        parsed
            .text
            .chars()
            .skip(p.start)
            .take(p.end - p.start)
            .collect()
    };
    assert_eq!(
        parsed.pages.iter().map(|p| p.number).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(
        page(&parsed.pages[1]),
        "2. Budget\n2.1 The budget is 40,000 pounds, travel included."
    );
    // A search hit's span lies in the page its words are on.
    let hit = &search(&store, "review closes", 5).expect("search")[0];
    let at = hit.chunk.start + hit.chunk.text.find("review closes").expect("in the chunk");
    let on = parsed
        .pages
        .iter()
        .find(|p| (p.start..p.end).contains(&at))
        .expect("on a page");
    assert_eq!(on.number, 3);

    let part = docs
        .iter()
        .find(|d| d.path == "part-scan.pdf")
        .expect("part");
    assert_eq!(part.state, DocState::ReadInPart);
}

/// S043: a tool that maps a folder of its own reads a scan in process: its pages' words, read by OCR from
/// their pictures, are chunked, found and cited by page as any other text, each marked as read by OCR.
#[cfg(all(feature = "ocr", target_os = "macos"))]
#[test]
fn a_scan_mapped_in_process_is_read_by_ocr_chunked_and_cited_by_its_page() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pdf");
    let f = TempDir::new("scan-folder").expect("temp");
    std::fs::copy(samples.join("scanned.pdf"), f.path().join("scanned.pdf")).expect("copy");
    let (_t, store) = temp_project("scan").expect("project");
    // Room for the engine's first reading on a computer that has never read with it.
    let caps = Caps {
        parse_seconds: 180,
        ocr_seconds: Some(120),
        ..Caps::default()
    };
    let report = map_folder_with(f.path(), &store, &caps, |_| {}).expect("map");
    assert_eq!(
        (
            report.parsed,
            report.unreadable.len(),
            report.read_in_part.len()
        ),
        (1, 0, 0),
        "{report:?}"
    );
    assert!(report.chunks >= 1);
    let doc = &documents(&store).expect("documents")[0];
    assert_eq!(doc.state, DocState::Parsed);
    assert_eq!(doc.note.as_deref(), Some("Pages 1 and 2 were read by OCR."));
    let parsed = parsed(&store, &doc.id).expect("parsed").expect("text");
    let hit = &search(&store, "slates replaced", 5).expect("search")[0];
    let at = hit.chunk.start + hit.chunk.text.find("slates").expect("in the chunk");
    assert_eq!(
        place(&parsed, at, at + 6).as_deref(),
        Some("page 2, read by OCR")
    );
    assert!(unread_pages(&store).expect("unread").is_empty());
    // With OCR off, the scan is named, its pages listed as not read, and nothing of it is found.
    let (_t2, off) = temp_project("scan-off").expect("project");
    let no_ocr = Caps {
        ocr_seconds: None,
        ..Caps::default()
    };
    let report = map_folder_with(f.path(), &off, &no_ocr, |_| {}).expect("map");
    assert_eq!(
        report.unreadable[0].why,
        "Couldn't read this file: none of its 2 pages has text the app can read, and OCR was not run on them (it may be a scan)."
    );
    assert_eq!(unread_pages(&off).expect("unread")[0].pages, [1, 2]);
    assert!(
        search(&off, "slates replaced", 5)
            .expect("search")
            .is_empty()
    );
}

/// A parser that answers every PDF as a scan no page of which was read, for `why`, and counts its readings.
struct Scans {
    why: std::sync::Mutex<Unread>,
    read: std::sync::atomic::AtomicUsize,
    asked: std::sync::atomic::AtomicUsize,
}

impl Scans {
    fn new(why: Unread) -> Self {
        Self {
            why: std::sync::Mutex::new(why),
            read: std::sync::atomic::AtomicUsize::new(0),
            asked: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn says(&self, why: Unread) {
        *self.why.lock().expect("why") = why;
    }

    fn readings(&self) -> usize {
        self.read.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Parser for Scans {
    fn parse(
        &self,
        _kind: &str,
        _path: &Path,
        _bytes: Vec<u8>,
        _caps: &Caps,
    ) -> std::result::Result<ParseOut, FileProblem> {
        self.read.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Err(FileProblem::NeedsOcr {
            pages: 2,
            why: self.why.lock().expect("why").clone(),
        })
    }

    fn check_again(&self) {
        self.asked
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// S043: a scan OCR had its turn on and read no words in is not read again at every map, which would
/// take the OCR worker's time each time: unchanged, it stays listed as it is, and "Try again" reads it.
/// One OCR was never run on is read again at the next map, and so is one whose file changed.
#[test]
fn a_scan_ocr_could_not_read_waits_for_try_again_and_one_it_never_ran_on_is_read_at_the_next_map() {
    let f = TempDir::new("settled").expect("folder");
    write(
        f.path(),
        "scan.pdf",
        b"%PDF-1.7 a scan, as the stub reads it",
    );
    let (_t, store) = temp_project("settled").expect("project");
    let roots = [Root {
        path: f.path().to_path_buf(),
        prefix: String::new(),
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
    }];
    let caps = Caps::default();
    let map = |parser: &Scans| {
        map_roots_with(&roots, &store, &caps, parser, |_| {}, &|| false).expect("mapped")
    };
    let no_words = "Couldn't read this file: none of its 2 pages has text the app can read, and OCR found no words on them (it may be a scan).";
    let listed = || {
        unread_pages(&store)
            .expect("unread")
            .into_iter()
            .map(|u| (u.pages, u.whole, u.why))
            .collect::<Vec<_>>()
    };

    // Never run: read again at each map.
    let scans = Scans::new(Unread::NotRun("its reader could not be started".into()));
    map(&scans);
    map(&scans);
    assert_eq!(scans.readings(), 2);
    // Run, and no words: read once more, then left as it is, still named and still listed.
    scans.says(Unread::NoWords);
    let third = map(&scans);
    assert_eq!(scans.readings(), 3);
    for _ in 0..2 {
        let later = map(&scans);
        assert_eq!(later.unreadable, third.unreadable);
        assert_eq!(later.unreadable[0].why, no_words);
        assert_eq!((later.parsed, later.unchanged), (0, 0));
    }
    assert_eq!(scans.readings(), 3, "not read again by the map");
    assert_eq!(listed(), [(vec![1, 2], true, no_words.to_string())]);
    // "Try again" reads it, whatever the map would do, and asks for the engine to be checked again.
    let asked = scans.asked.load(std::sync::atomic::Ordering::Relaxed);
    let again = read_again(&roots, &store, &caps, &scans, "scan.pdf").expect("read again");
    assert_eq!(scans.readings(), 4);
    assert_eq!(again.unreadable[0].why, no_words);
    assert_eq!(
        scans.asked.load(std::sync::atomic::Ordering::Relaxed),
        asked + 1
    );
    map(&scans);
    assert_eq!(scans.readings(), 4, "left as it is again");
    // Each of the engine's own answers is left; a changed file is read whatever it said.
    for why in [
        Unread::NoPicture,
        Unread::Stored,
        Unread::Failed,
        Unread::NoTime,
    ] {
        scans.says(why);
        let before = scans.readings();
        read_again(&roots, &store, &caps, &scans, "scan.pdf").expect("read again");
        map(&scans);
        assert_eq!(scans.readings(), before + 1);
    }
    write(f.path(), "scan.pdf", b"%PDF-1.7 a scan, saved again");
    map(&scans);
    assert_eq!(scans.readings(), 9, "a changed file is read");
}

/// S043: what the person reads of pages kept in a way the app does not open, and of pages not read in a
/// file a cap also cut short: both are said, the pages first.
#[test]
fn pages_not_read_are_said_beside_a_cap_and_a_way_not_read_yet_promises_no_try_again() {
    let stored = FileProblem::NeedsOcr {
        pages: 1,
        why: Unread::Stored,
    }
    .entry();
    assert_eq!(
        (stored.message.as_str(), stored.next_step.as_str()),
        (
            "Couldn't read this file: its page has no text the app can read, and its picture is kept in a way the app does not read yet (it may be a scan).",
            "It is kept on the list, and will be read once the app reads pictures kept this way."
        )
    );
    let both = FileProblem::cut_short(
        Some(FileProblem::PagesNeedOcr {
            pages: vec![4, 9],
            why: Unread::NoWords,
            cut: None,
        }),
        FileProblem::TooManyPages {
            pages: 450,
            cap: 200,
        },
    );
    let entry = both.entry();
    assert_eq!(
        (
            entry.problem,
            entry.message.as_str(),
            entry.next_step.as_str()
        ),
        (
            "ingest/pages-need-ocr",
            "Read in part: couldn't read pages 4 and 9, which have no text the app can read, and OCR found no words on them; and the file has 450 pages and the first 200 were read.",
            "The other pages are in the project. Try again reads it once more. The rest of it is not in the project; split the file to read it all."
        )
    );
    // A later cap takes an earlier one's place beside the pages; with no pages named, the cap stands alone.
    let later = FileProblem::cut_short(Some(both), FileProblem::TooManyChunks { cap: 4_000 });
    assert!(
        matches!(&later, FileProblem::PagesNeedOcr { pages, cut: Some(cut), .. }
            if pages == &[4, 9] && **cut == FileProblem::TooManyChunks { cap: 4_000 }),
        "{later:?}"
    );
    assert_eq!(
        FileProblem::cut_short(
            Some(FileProblem::TooLong { chars: 9, cap: 4 }),
            FileProblem::TooManyChunks { cap: 4_000 }
        ),
        FileProblem::TooManyChunks { cap: 4_000 }
    );
    // The parser keeps both: a scanned page inside the page cap, with OCR off as in the parser worker.
    let bytes = include_bytes!("../../../samples/pdf/part-read.pdf");
    let caps = Caps {
        max_pages: 2,
        ocr_seconds: None,
        ..Caps::default()
    };
    let read = parse::parse("pdf", bytes, &caps).expect("read in part");
    assert_eq!(
        read.in_part,
        Some(FileProblem::PagesNeedOcr {
            pages: vec![2],
            why: Unread::NotRun(String::new()),
            cut: Some(Box::new(FileProblem::TooManyPages { pages: 3, cap: 2 })),
        })
    );
}

/// S144: a workbook is read a sheet a page, each page named by its sheet, and a span names its place as
/// a person cites it: a cell (`'Cost model'!C5`), cells, or a sheet; a PDF's span names its page.
#[test]
fn a_workbook_is_read_a_sheet_a_page_and_a_span_names_its_cell() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let f = TempDir::new("xlsx-folder").expect("temp");
    std::fs::copy(samples.join("xlsx/costs.xlsx"), f.path().join("costs.xlsx")).expect("copy");
    std::fs::copy(samples.join("pdf/terms.pdf"), f.path().join("terms.pdf")).expect("copy");
    write(f.path(), "note.txt", b"One page of plain text.");
    let (_t, store) = temp_project("xlsx").expect("project");
    let report = map_folder(f.path(), &store, |_| {}).expect("map");
    assert_eq!(report.parsed, 3, "{:?}", report.unreadable);

    let docs = documents(&store).expect("documents");
    let doc = |path: &str| docs.iter().find(|d| d.path == path).expect(path);
    let costs = doc("costs.xlsx");
    assert_eq!(
        costs.date.as_deref(),
        Some("2026-03-14"),
        "its properties' date"
    );
    let book = parsed(&store, &costs.id).expect("parsed").expect("text");
    assert_eq!(
        book.pages
            .iter()
            .map(|p| (p.number, p.kind.clone()))
            .collect::<Vec<_>>(),
        [
            (1, PageKind::Sheet("Cost model".into())),
            (2, PageKind::Sheet("Rates".into()))
        ]
    );
    let span = |p: &Parsed, quote: &str| {
        let b = p.text.find(quote).expect(quote);
        let start = p.text[..b].chars().count();
        (start, start + quote.chars().count())
    };
    let place_of = |p: &Parsed, quote: &str| {
        let (s, e) = span(p, quote);
        place(p, s, e)
    };
    assert_eq!(
        place_of(&book, "1525.5").as_deref(),
        Some("'Cost model'!C5")
    );
    assert_eq!(
        place_of(&book, "Travel | 2").as_deref(),
        Some("'Cost model'!A3:B3")
    );
    assert_eq!(place_of(&book, "Day rate").as_deref(), Some("Rates!A1"));
    assert_eq!(
        place_of(&book, "| 3 | Travel | 2 | 1440 | Rail \\| coach |").as_deref(),
        Some("'Cost model'!A3:E3"),
        "a whole row names the row"
    );
    let whole = &book.text[..book.text.find("\n\n## Rates").expect("two sheets")];
    assert_eq!(
        place_of(&book, whole).as_deref(),
        Some("sheet Cost model"),
        "a whole sheet names the sheet"
    );
    assert_eq!(
        place_of(&book, "## Rates").as_deref(),
        Some("sheet Rates"),
        "a span in no cell names its sheet"
    );
    // A figure the model quotes is found exactly, as extraction finds a quote.
    let hits = search(&store, "1525.5", 5).expect("search");
    assert!(hits.iter().any(|h| h.chunk.doc_id == costs.id));

    let terms = parsed(&store, &doc("terms.pdf").id)
        .expect("parsed")
        .expect("text");
    assert_eq!(place_of(&terms, "review closes").as_deref(), Some("page 3"));
    let note = parsed(&store, &doc("note.txt").id)
        .expect("parsed")
        .expect("text");
    assert_eq!(
        place_of(&note, "plain text"),
        None,
        "one page names no place"
    );
}

/// S145: a deck is read a slide a page, in the deck's order with its notes and hidden slides, and a span
/// names its slide; a locked deck and a damaged one are named with why.
#[test]
fn a_deck_is_read_a_slide_a_page_and_a_span_names_its_slide() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let f = TempDir::new("pptx-folder").expect("temp");
    std::fs::copy(samples.join("pptx/deck.pptx"), f.path().join("deck.pptx")).expect("copy");
    let mut ole = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    ole.extend_from_slice(&[0; 504]);
    write(f.path(), "locked.pptx", &ole);
    write(f.path(), "broken.pptx", b"PK not a deck");
    let (_t, store) = temp_project("pptx").expect("project");
    let report = map_folder(f.path(), &store, |_| {}).expect("map");
    assert_eq!(report.parsed, 1);
    assert_eq!(
        report
            .unreadable
            .iter()
            .map(|n| (n.path.as_str(), n.why.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                "broken.pptx",
                "Couldn't open this .pptx file: it is not a deck the app can read."
            ),
            (
                "locked.pptx",
                "Couldn't open this .pptx file: it is locked with a password."
            )
        ]
    );
    let docs = documents(&store).expect("documents");
    let deck = docs.iter().find(|d| d.path == "deck.pptx").expect("deck");
    assert_eq!(
        deck.date.as_deref(),
        Some("2026-04-02"),
        "its properties' date"
    );
    let parsed = parsed(&store, &deck.id).expect("parsed").expect("text");
    assert_eq!(
        parsed
            .pages
            .iter()
            .map(|p| p.kind.clone())
            .collect::<Vec<_>>(),
        [PageKind::Slide, PageKind::Slide, PageKind::Slide]
    );
    let place_of = |quote: &str| {
        let b = parsed.text.find(quote).expect(quote);
        let start = parsed.text[..b].chars().count();
        place(&parsed, start, start + quote.chars().count())
    };
    assert_eq!(
        place_of("Ask who books the room.").as_deref(),
        Some("slide 1"),
        "notes are their slide's"
    );
    assert_eq!(place_of("960").as_deref(), Some("slide 2"));
    assert_eq!(place_of("An idea set aside.").as_deref(), Some("slide 3"));
}

/// S151: a meeting transcript is read an utterance a line, its cues' times kept with the stored text, so a
/// span names its moment; a file that is not WebVTT is named with why.
#[test]
fn a_transcript_is_read_with_its_speakers_and_a_span_names_its_time() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let f = TempDir::new("vtt-folder").expect("temp");
    std::fs::copy(
        samples.join("vtt/meeting.vtt"),
        f.path().join("meeting.vtt"),
    )
    .expect("copy");
    write(
        f.path(),
        "captions.vtt",
        b"1\n00:00:01,000 --> 00:00:02,000\nAn SRT file.\n",
    );
    let (_t, store) = temp_project("vtt").expect("project");
    let report = map_folder(f.path(), &store, |_| {}).expect("map");
    assert_eq!(report.parsed, 1);
    assert_eq!(
        report
            .unreadable
            .iter()
            .map(|n| (n.path.as_str(), n.why.as_str()))
            .collect::<Vec<_>>(),
        [(
            "captions.vtt",
            "Couldn't open this .vtt file: it does not begin with WEBVTT, so it is not a WebVTT transcript."
        )]
    );
    let docs = documents(&store).expect("documents");
    let meeting = docs
        .iter()
        .find(|d| d.path == "meeting.vtt")
        .expect("meeting");
    let parsed = parsed(&store, &meeting.id).expect("parsed").expect("text");
    assert!(
        parsed
            .text
            .starts_with("[00:14:32] Sam Okafor: The display cases"),
        "{}",
        parsed.text
    );
    let place_of = |quote: &str| {
        let b = parsed.text.find(quote).expect(quote);
        let start = parsed.text[..b].chars().count();
        place(&parsed, start, start + quote.chars().count())
    };
    assert_eq!(
        place_of("the first of May").as_deref(),
        Some("00:14:36, Sam Okafor")
    );
    assert_eq!(place_of("Right.").as_deref(), Some("00:14:35, Ann Lee"));
    assert_eq!(
        place_of("I will tell the volunteers.").as_deref(),
        Some("00:15:10, Ann Lee")
    );
}

/// S146: a Word file is read with its structure, and every chunk of it, found by words or listed, knows
/// the headings it is under.
#[test]
fn a_word_files_chunks_know_their_headings() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let f = TempDir::new("docx-folder").expect("temp");
    std::fs::copy(
        samples.join("docx/structured.docx"),
        f.path().join("invitation.docx"),
    )
    .expect("copy");
    let (_t, store) = temp_project("docx").expect("project");
    map_folder(f.path(), &store, |_| {}).expect("map");
    let doc = &documents(&store).expect("documents")[0];
    let text = parsed(&store, &doc.id).expect("parsed").expect("text").text;
    assert!(text.contains("\n### 2.1.1 Hosting\na) The service is hosted in the UK.\n"));
    let hit = &search(&store, "hosted", 5).expect("search")[0];
    assert_eq!(
        hit.chunk.heading.as_deref(),
        Some("Invitation to respond"),
        "the whole short file is one chunk, under its title"
    );
    // Listed chunks carry their headings too; a chunk starting under a heading names its path.
    let listed = chunks(&store, &doc.id).expect("chunks");
    assert_eq!(listed[0].heading.as_deref(), Some("Invitation to respond"));
    let h = Headings::of(&text);
    let at = text[..text.find("a) The service").expect("item")]
        .chars()
        .count();
    // The title and the first-level headings share a level, so a section's path starts at its number.
    assert_eq!(
        h.path_at(at).as_deref(),
        Some("2 Requirements > 2.1 Security > 2.1.1 Hosting")
    );
}

#[test]
fn a_question_searches_and_reads_the_projects_it_draws_on_each_in_its_own_file() {
    // Two projects with a file at the same path: its id is the same in both, so the drawn one's is
    // qualified with its project and never meets the asking project's.
    let (_a, own) = temp_project("asking").expect("asking");
    let (_b, theirs) = temp_project("drawn").expect("drawn");
    let mine = TempDir::new("ingest-own").expect("temp");
    write(
        mine.path(),
        "notes.md",
        b"# Notes\n\nThe harbour needs a new crane by spring.",
    );
    let company = TempDir::new("ingest-drawn").expect("temp");
    write(
        company.path(),
        "notes.md",
        b"# Case study\n\nWe installed a harbour crane for the port authority in 2024.",
    );
    map_folder(mine.path(), &own, |_| {}).expect("own mapped");
    map_folder(company.path(), &theirs, |_| {}).expect("drawn mapped");
    let drawn = [Drawn {
        id: "p2",
        name: "Company project",
        store: &theirs,
    }];
    let (hits, passed_over) =
        search_across(&own, &drawn, "harbour crane", 10, None).expect("search");
    assert!(passed_over.is_empty());
    assert_eq!(hits.len(), 2, "one passage from each project");
    let ids: Vec<&str> = hits.iter().map(|h| h.chunk.doc_id.as_str()).collect();
    let own_doc = documents(&own).expect("docs")[0].id.clone();
    assert!(ids.contains(&own_doc.as_str()));
    let theirs_doc = qualify("p2", &own_doc);
    assert!(
        ids.contains(&theirs_doc.as_str()),
        "the same path, qualified: {ids:?}"
    );
    assert_eq!(unqualify(&theirs_doc), (Some("p2"), own_doc.as_str()));

    // Its text, chunks and name are read from its own file.
    let text = parsed_across(&own, &drawn, &theirs_doc)
        .expect("read")
        .expect("text")
        .text;
    assert!(text.contains("port authority"));
    let own_text = parsed_across(&own, &drawn, &own_doc)
        .expect("read")
        .expect("text")
        .text;
    assert!(own_text.contains("new crane by spring"));
    assert!(
        chunks_across(&own, &drawn, &theirs_doc).expect("chunks")[0]
            .id
            .starts_with("p2/")
    );
    let docs = documents_across(&own, &drawn).expect("docs");
    assert_eq!(
        docs.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(),
        vec!["notes.md", "Company project › notes.md"]
    );
    // A project not drawn on is never read.
    assert!(
        parsed_across(&own, &drawn, &qualify("p9", &own_doc))
            .expect("none")
            .is_none()
    );
    // With nothing drawn on, it is the project's own search.
    let (alone, _) = search_across(&own, &[], "harbour crane", 10, None).expect("search");
    assert_eq!(alone.len(), 1);
}

// ---- S149 a newer reader reads an unchanged file again ----

#[test]
fn an_unchanged_file_read_by_an_older_reader_is_read_again_and_one_it_cannot_read_keeps_its_reading()
 {
    let f = TempDir::new("reread").expect("folder");
    let docx = include_bytes!("../../../samples/docx/editor-spike/structured.docx");
    write(f.path(), "response.docx", docx);
    write(
        f.path(),
        "notes.md",
        b"# Notes\n\nA note that never changes.",
    );
    let (_t, store) = temp_project("reread").expect("project");
    let first = map_folder(f.path(), &store, |_| {}).expect("first");
    assert_eq!(first.parsed, 2);
    assert!(first.read_again.is_empty());

    // As a reading stored before versions were kept: version 1, older than Word's reader now.
    store
        .db()
        .exec("UPDATE document SET reader = NULL", &[])
        .expect("older");
    let again = map_folder(f.path(), &store, |_| {}).expect("again");
    assert_eq!(
        again.read_again,
        [("response.docx".to_string(), "docx".to_string())]
    );
    assert_eq!(again.unchanged, 1, "the text file's reader is no newer");
    assert_eq!(
        again.read_again_words().as_deref(),
        Some("1 Word file read again by a newer reader.")
    );
    let id = doc_id("response.docx");
    let reader = store
        .db()
        .rows(
            "SELECT reader FROM document WHERE id = ?",
            &[id.as_str().into()],
        )
        .expect("rows")[0]
        .int(0)
        .expect("int");
    assert_eq!(
        reader,
        parse::reader_version("docx"),
        "the newer reader's version is stored"
    );
    assert!(
        !chunks(&store, &id).expect("chunks").is_empty(),
        "its chunks are redone"
    );
    let third = map_folder(f.path(), &store, |_| {}).expect("third");
    assert!(
        third.read_again.is_empty(),
        "read once by the newer reader is enough"
    );

    // A file the newer reader cannot read keeps its older reading, and is named.
    let garbled = b"not a zip at all";
    write(f.path(), "old.docx", garbled);
    let sha = hex::encode(sha2::Sha256::digest(garbled));
    let old = doc_id("old.docx");
    store
        .db()
        .exec(
            "INSERT INTO document (id, path, kind, sha256, bytes, state) VALUES (?, 'old.docx', 'docx', ?, 16, 'parsed')",
            &[old.as_str().into(), sha.as_str().into()],
        )
        .expect("an older reading");
    let kept = map_folder(f.path(), &store, |_| {}).expect("kept");
    assert_eq!(kept.kept_older.len(), 1);
    assert_eq!(kept.kept_older[0].path, "old.docx");
    let state = store
        .db()
        .rows(
            "SELECT state FROM document WHERE id = ?",
            &[old.as_str().into()],
        )
        .expect("rows")[0]
        .text(0)
        .expect("text")
        .to_string();
    assert_eq!(state, "parsed", "its older reading stands");
}

/// S085: a Word file's tracked changes and comments are read with who made them and when, each a line of the
/// document's text after its body, so search finds them and a claim can cite them.
#[test]
fn a_word_files_tracked_changes_and_comments_are_evidence() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let f = TempDir::new("docx-markup").expect("temp");
    std::fs::copy(
        samples.join("docx/editor-spike/structured-marked.docx"),
        f.path().join("marked.docx"),
    )
    .expect("copy");
    let (_t, store) = temp_project("docx-markup").expect("project");
    map_folder(f.path(), &store, |_| {}).expect("map");
    let doc = document_by_path(&store, "marked.docx")
        .expect("ok")
        .expect("doc");
    let text = parsed(&store, &doc.id).expect("parsed").expect("text").text;
    let tail = &text[text
        .find("## Tracked changes and comments\n")
        .expect("the section")..];
    let lines: Vec<&str> = tail.lines().skip(1).collect();
    assert!(
        lines.iter().any(|l| l.starts_with("- Inserted by ")),
        "{tail}"
    );
    assert!(
        lines.iter().any(|l| l.starts_with("- Deleted by ")),
        "{tail}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("- Comment by ") && l.contains(" on \"")),
        "{tail}"
    );
    let comment = lines
        .iter()
        .find(|l| l.starts_with("- Comment by "))
        .expect("a comment");
    let words: String = comment
        .rsplit(": \"")
        .next()
        .unwrap_or_default()
        .trim_end_matches('"')
        .to_string();
    let (hits, _) = crate::search_across(&store, &[], &words, 5, None).expect("search");
    assert!(
        hits.iter().any(|h| h.chunk.doc_id == doc.id),
        "the comment is found: {words}"
    );
}

/// S087: a tracked formatting change is read as evidence too, a line naming who made it, when, and the
/// text it changed.
#[test]
fn a_word_files_tracked_formatting_change_is_evidence() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let original =
        std::fs::read(samples.join("docx/editor-spike/structured-marked.docx")).expect("sample");
    let formatted = cc_office::format_paragraph_tracked(
        &original,
        &cc_office::ParagraphTarget::Index(2),
        &cc_office::Formatting {
            bold: Some(true),
            ..cc_office::Formatting::default()
        },
        &cc_office::Revision::agent("2026-11-10T08:30:00Z"),
        None,
    )
    .expect("formats");
    let f = TempDir::new("docx-formatting").expect("temp");
    std::fs::write(f.path().join("formatted.docx"), &formatted.bytes).expect("write");
    let (_t, store) = temp_project("docx-formatting").expect("project");
    map_folder(f.path(), &store, |_| {}).expect("map");
    let doc = document_by_path(&store, "formatted.docx")
        .expect("ok")
        .expect("doc");
    let text = parsed(&store, &doc.id).expect("parsed").expect("text").text;
    assert!(
        text.lines().any(|l| l
            == "- Formatting changed by Causal Companion, 2026-11-10: \"Answer every requirement in order.\""),
        "{text}"
    );

    // A Word file mapped by the reader before this one is read again, though its bytes are unchanged.
    store
        .db()
        .exec("UPDATE document SET reader = 4", &[])
        .expect("older");
    let again = map_folder(f.path(), &store, |_| {}).expect("again");
    assert_eq!(
        again.read_again,
        [("formatted.docx".to_string(), "docx".to_string())]
    );
}

/// S336: a name a folder is told to pass over is passed over at its own top, in any case, and nowhere
/// else: the project's Wiki, kept as a folder in its Working Folder, is never read as documents.
#[test]
fn a_folder_passes_over_a_named_folder_at_its_top_in_any_case_and_reads_one_further_down() {
    let f = TempDir::new("skip-wiki").expect("folder");
    write(f.path(), "memo.md", b"The launch was delayed.");
    for dir in ["Wiki", "notes/wiki", "WIKI-notes"] {
        std::fs::create_dir_all(f.path().join(dir)).expect("dir");
    }
    write(f.path(), "Wiki/overview.md", b"What the project knows.");
    write(f.path(), "notes/wiki/deep.md", b"A note kept deep down.");
    write(f.path(), "WIKI-notes/other.md", b"Another name altogether.");
    let (_t, store) = temp_project("skip-wiki").expect("project");
    let roots = [Root {
        path: f.path().to_path_buf(),
        prefix: String::new(),
        skip: vec!["wiki".into()],
        links: false,
        keep: Vec::new(),
    }];
    let report =
        map_roots_until(&roots, &store, &Caps::default(), |_| {}, &|| false).expect("mapped");
    assert_eq!(report.files_seen, 3);
    let mut paths: Vec<String> = documents(&store)
        .expect("documents")
        .into_iter()
        .map(|d| d.path)
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        ["WIKI-notes/other.md", "memo.md", "notes/wiki/deep.md"]
    );
    // With nothing to pass over, the same folder gives its Wiki's page too.
    let all = [Root {
        skip: Vec::new(),
        links: false,
        keep: Vec::new(),
        ..roots[0].clone()
    }];
    let report =
        map_roots_until(&all, &store, &Caps::default(), |_| {}, &|| false).expect("mapped");
    assert_eq!(report.files_seen, 4);
}

/// S344: inside a name a folder passes over, the files it names to keep are read as documents, by
/// their paths under the folder, and nothing else there is: the pages the person wrote in the
/// project's Wiki are evidence, the app's are not. No link is followed on the way to one.
#[test]
fn a_folder_reads_the_files_it_keeps_inside_a_name_it_passes_over_and_no_other() {
    let f = TempDir::new("keep-wiki").expect("folder");
    let outside = TempDir::new("keep-wiki-outside").expect("outside");
    write(f.path(), "memo.md", b"The launch was delayed.");
    for dir in ["Wiki/How-We-Work", "Wiki/entities"] {
        std::fs::create_dir_all(f.path().join(dir)).expect("dir");
    }
    write(f.path(), "Wiki/Decisions.md", b"We decided to open in May.");
    write(
        f.path(),
        "Wiki/How-We-Work/Style.md",
        b"Dates are written in full.",
    );
    write(f.path(), "Wiki/index.md", b"The app's index.");
    write(f.path(), "Wiki/entities/ada.md", b"The app's page on Ada.");
    write(outside.path(), "Linked.md", b"Kept elsewhere.");
    std::os::unix::fs::symlink(
        outside.path().join("Linked.md"),
        f.path().join("Wiki/Linked.md"),
    )
    .expect("link");
    let (_t, store) = temp_project("keep-wiki").expect("project");
    let roots = [Root {
        path: f.path().to_path_buf(),
        prefix: String::new(),
        skip: vec!["wiki".into()],
        links: true,
        keep: vec![
            "Wiki/Decisions.md".into(),
            "Wiki/How-We-Work/Style.md".into(),
            "Wiki/Linked.md".into(),
            "Wiki/Gone.md".into(),
        ],
    }];
    let report =
        map_roots_until(&roots, &store, &Caps::default(), |_| {}, &|| false).expect("mapped");
    assert_eq!(report.files_seen, 3);
    let paths = |store: &ProjectStore| {
        let mut paths: Vec<String> = documents(store)
            .expect("documents")
            .into_iter()
            .filter(|d| d.state != DocState::Missing)
            .map(|d| d.path)
            .collect();
        paths.sort();
        paths
    };
    assert_eq!(
        paths(&store),
        ["Wiki/Decisions.md", "Wiki/How-We-Work/Style.md", "memo.md"]
    );
    // A page no longer kept, as one the person removed or the app now writes, leaves the documents.
    let fewer = [Root {
        keep: vec!["Wiki/Decisions.md".into()],
        ..roots[0].clone()
    }];
    let report =
        map_roots_until(&fewer, &store, &Caps::default(), |_| {}, &|| false).expect("mapped");
    assert_eq!(report.files_seen, 2);
    assert_eq!(report.missing, ["Wiki/How-We-Work/Style.md"]);
    assert_eq!(paths(&store), ["Wiki/Decisions.md", "memo.md"]);
}

/// S339: a folder whose links are followed reads a linked file and a linked folder, each named by
/// where its link is, one level only; a link inside a linked folder, a link back into the folder or to
/// a folder that holds it, a second link to the same place and a link that leads nowhere are passed
/// over. A folder whose links are not followed passes every link over, as before.
#[test]
fn a_folders_links_are_followed_one_level_when_it_says_so_and_never_round_in_a_ring() {
    let f = TempDir::new("links").expect("folder");
    let outside = TempDir::new("links-outside").expect("outside");
    write(f.path(), "memo.md", b"The launch was delayed.");
    std::fs::create_dir_all(f.path().join("inner")).expect("inner");
    write(f.path(), "inner/own.md", b"The folder's own file.");
    // A reference folder kept elsewhere, with a link of its own to yet another place.
    let reference = outside.path().join("reference");
    let further = outside.path().join("further");
    std::fs::create_dir_all(reference.join("policies")).expect("reference");
    std::fs::create_dir_all(&further).expect("further");
    write(
        &reference,
        "policies/leave.md",
        b"Leave is twenty-five days.",
    );
    write(&reference, "handbook.md", b"The handbook.");
    write(&further, "deeper.md", b"Two links away.");
    write(outside.path(), "single.md", b"One linked file.");
    let link =
        |to: &Path, at: &str| std::os::unix::fs::symlink(to, f.path().join(at)).expect("link");
    std::os::unix::fs::symlink(&further, reference.join("onward"))
        .expect("a link in the linked folder");
    link(&reference, "refs");
    link(&reference, "refs-again");
    link(&outside.path().join("single.md"), "one.md");
    link(&f.path().join("inner"), "back-inside");
    link(f.path(), "itself");
    link(f.path().parent().expect("parent"), "above");
    link(&outside.path().join("gone.md"), "nowhere.md");

    let paths = |links: bool| {
        let (_t, store) = temp_project("links").expect("project");
        let roots = [Root {
            path: f.path().to_path_buf(),
            prefix: String::new(),
            skip: Vec::new(),
            links,
            keep: Vec::new(),
        }];
        map_roots_until(&roots, &store, &Caps::default(), |_| {}, &|| false).expect("mapped");
        let mut paths: Vec<String> = documents(&store)
            .expect("documents")
            .into_iter()
            .map(|d| d.path)
            .collect();
        paths.sort();
        paths
    };
    assert_eq!(paths(false), ["inner/own.md", "memo.md"]);
    assert_eq!(
        paths(true),
        [
            "inner/own.md",
            "memo.md",
            "one.md",
            "refs/handbook.md",
            "refs/policies/leave.md"
        ]
    );
}

/// S362, criterion 1: a source is stored whole as it was parsed, and its passages lose none of it:
/// every passage is the text's own characters at its offsets, the passages are in order and apart, and
/// what lies between two of them is white space alone. Accents, a script of several bytes a character,
/// an emoji and both line endings (a text file's are made one kind, and nothing else of it changes); a
/// preview's ranges lie in the same text. A source past the caps is cut and said, as before
/// (`caps_skip_or_cut_a_file_and_say_so`). Every file is made up.
#[test]
fn nothing_of_a_source_is_lost_and_every_passage_is_its_text_at_its_offsets() {
    let t = TempDir::new("ingest-whole").expect("temp");
    let r = t.path();
    let para = "Zoë Brontë told Jürgen that the café's order of 明子's lamps 😀 would be late; the glass furnace had failed. ";
    let memo = format!(
        "# Lamp Room\r\n\r\nDate: 24 February 2026\r\n\r\n{}\r\n\r\n## Furnace\r\n\r\n{}\r\n\r\nTable 1: Works outstanding\r\n\r\n{}\r\n",
        para.repeat(9).trim_end(),
        para.repeat(14).trim_end(),
        para.repeat(5).trim_end()
    );
    let plain = format!(
        "{}\n\n{}\n",
        para.repeat(20).trim_end(),
        para.repeat(3).trim_end()
    );
    write(r, "memo.md", memo.as_bytes());
    write(r, "plain.txt", plain.as_bytes());
    write(
        r,
        "page.html",
        format!("<html><body><h1>Lamp Room</h1><p>{para}</p><p>{para}</p></body></html>")
            .as_bytes(),
    );
    write(
        r,
        "note.eml",
        format!("From: zoe@example.org\r\nTo: jurgen@example.org\r\nSubject: Lamps\r\nDate: Tue, 24 Feb 2026 10:00:00 +0000\r\n\r\n{para}\r\n").as_bytes(),
    );
    let (_t, store) = temp_project("whole").expect("project");
    let report = map_folder(r, &store, |_| {}).expect("map");
    assert_eq!((report.parsed, report.unreadable.len()), (4, 0));
    for d in documents(&store).expect("documents") {
        let p = parsed(&store, &d.id).expect("parsed").expect("text");
        let chars: Vec<char> = p.text.chars().collect();
        // A text file is kept character for character, its line endings alone made one kind.
        match d.path.as_str() {
            "memo.md" => assert!(p.text == memo.replace("\r\n", "\n"), "memo.md"),
            "plain.txt" => assert!(p.text == plain, "plain.txt"),
            _ => assert!(p.text.contains(para.trim_end()), "{}", d.path),
        }
        let chunks = chunks(&store, &d.id).expect("chunks");
        assert!(!chunks.is_empty(), "{}", d.path);
        let mut at = 0;
        for c in &chunks {
            assert!(at <= c.start && c.start < c.end && c.end <= chars.len());
            assert!(
                chars[at..c.start].iter().all(|ch| ch.is_whitespace()),
                "{}: only white space lies between two passages",
                d.path
            );
            assert_eq!(chars[c.start..c.end].iter().collect::<String>(), c.text);
            assert_eq!(slice_chars(&p.text, c.start, c.end), Some(c.text.as_str()));
            at = c.end;
        }
        assert!(chars[at..].iter().all(|ch| ch.is_whitespace()));
        // Every passage is found by its own words: the whole of it is indexed.
        let pv = preview(&p.text);
        for range in &pv.ranges {
            assert!(slice_chars(&p.text, range.start, range.end).is_some());
        }
        assert!(!pv.ranges.is_empty());
    }
    assert_eq!(
        search(&store, "furnace", 50).expect("search").len(),
        chunks_in_all(&store),
        "every passage holds the word and every one is found"
    );
}

fn chunks_in_all(store: &ProjectStore) -> usize {
    documents(store)
        .expect("documents")
        .iter()
        .map(|d| chunks(store, &d.id).expect("chunks").len())
        .sum()
}
