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
    write(r, "scan.pdf", b"%PDF-1.7 not read yet");
    write(r, "bad.txt", &[0xff, 0xfe, 0x00, 0x41]);
    write(r, ".hidden.txt", b"never read");
    write(r, "node_modules/pkg/readme.txt", b"never read");
    t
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
        report.files_seen, 4,
        "hidden files and dependency folders are skipped"
    );
    assert_eq!(report.parsed, 2);
    assert_eq!(report.unchanged, 0);
    assert_eq!(
        report
            .unreadable
            .iter()
            .map(|n| (n.path.as_str(), n.why.as_str()))
            .collect::<Vec<_>>(),
        [
            ("bad.txt", "it is not plain text (UTF-8)"),
            ("scan.pdf", ".pdf files are not read yet")
        ]
    );
    assert_eq!(seen.last(), Some(&(4, 4, "scan.pdf".to_string())));

    let docs = documents(&store).expect("documents");
    assert_eq!(docs.len(), 4);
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
            end: text.text.chars().count()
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
