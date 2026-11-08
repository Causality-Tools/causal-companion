//! Spike S4 (S084): files saved by eigenpal's open core in the window keep what the app reads back.
//!
//! `samples/docx/editor-spike/` holds three invented files and, beside each, the saves eigenpal's editor
//! (`@docx-editor.dev/core` 2.35.0, in the `editor_spike` window under the app's own CSP) made of it: once
//! unedited, and once after one word was changed through the editor. Word opened all nine with no repair
//! prompt. These tests read each original and its saves as the app would: the citation anchors and their
//! map, the other side's tracked changes and comment, the bookmarks and the text.

use std::collections::BTreeSet;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use cc_office::{AnchorState, MarkupKind, docx_text, read_anchors, read_markup};

const EDIT: &str = " [edited in the app]";

fn fixture(name: &str) -> Vec<u8> {
    let p: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/docx/editor-spike")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn saves(stem: &str) -> [(&'static str, Vec<u8>); 2] {
    [
        ("unedited", fixture(&format!("{stem}.unedited.docx"))),
        ("edited", fixture(&format!("{stem}.edited.docx"))),
    ]
}

fn part_names(docx: &[u8]) -> BTreeSet<String> {
    let zip = zip::ZipArchive::new(Cursor::new(docx)).expect("a zip");
    zip.file_names()
        .map(|n| n.expect("a part name").to_string())
        .collect()
}

fn part(docx: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(docx)).expect("a zip");
    let mut s = String::new();
    zip.by_name(name)
        .expect("the part")
        .read_to_string(&mut s)
        .expect("utf-8");
    s
}

fn bookmarks(docx: &[u8]) -> Vec<String> {
    let doc = part(docx, "word/document.xml");
    doc.match_indices("<w:bookmarkStart ")
        .filter_map(|(i, _)| {
            let tag = &doc[i..i + doc[i..].find('>')?];
            let n = tag.find("w:name=\"")? + 8;
            Some(tag[n..n + tag[n..].find('"')?].to_string())
        })
        .collect()
}

/// The unedited save reads as the original; the edited one only by the edit, once.
fn text_survives(original: &[u8], round: &str, saved: &[u8]) {
    let (before, after) = (
        docx_text(original).expect("original text"),
        docx_text(saved).expect("saved text"),
    );
    match round {
        "unedited" => assert_eq!(after, before, "the unedited save reads as the original"),
        _ => {
            assert_eq!(
                after.matches(EDIT).count(),
                1,
                "the one edit is in the text"
            );
            assert_eq!(
                after.replacen(EDIT, "", 1),
                before,
                "and nothing else changed"
            );
        }
    }
}

#[test]
fn every_part_of_the_package_survives_the_editors_save() {
    for stem in ["drafted-answer", "structured", "structured-marked"] {
        let original = fixture(&format!("{stem}.docx"));
        for (round, saved) in saves(stem) {
            assert_eq!(
                part_names(&saved),
                part_names(&original),
                "{stem} {round}: no part dropped or added"
            );
            assert_eq!(
                bookmarks(&saved),
                bookmarks(&original),
                "{stem} {round}: bookmarks"
            );
            text_survives(&original, round, &saved);
        }
    }
}

#[test]
fn the_anchors_and_the_citation_map_survive_the_editors_save() {
    let original = fixture("drafted-answer.docx");
    let before = read_anchors(&original).expect("anchors before");
    assert_eq!(before.len(), 7);
    assert!(
        before
            .iter()
            .all(|a| matches!(a, AnchorState::Standing { .. }))
    );
    // The citation map is read again from the saved file, and each claim's text hashes as it did.
    for (round, saved) in saves("drafted-answer") {
        assert_eq!(
            read_anchors(&saved).expect("anchors after"),
            before,
            "{round}: every anchor still stands (the edit is in the title, outside the claims)"
        );
        assert!(
            part(&saved, "customXml/causal-companion-citations.xml")
                .contains("urn:causal-companion:citations:1"),
            "{round}: the citation map is kept"
        );
    }
}

#[test]
fn the_other_sides_tracked_changes_and_comment_survive_the_editors_save() {
    let original = fixture("structured-marked.docx");
    let key = |b: &[u8]| -> Vec<(MarkupKind, Option<String>, String)> {
        read_markup(b)
            .expect("markup")
            .items
            .into_iter()
            .map(|i| (i.kind, i.author, i.text))
            .collect()
    };
    let before = key(&original);
    let kinds: Vec<_> = before.iter().map(|(k, _, _)| *k).collect();
    assert!(kinds.contains(&MarkupKind::Insertion) && kinds.contains(&MarkupKind::Deletion));
    assert!(kinds.contains(&MarkupKind::Comment));
    assert!(
        before
            .iter()
            .all(|(_, a, _)| a.as_deref() == Some("Other Side (invented)"))
    );
    let [(_, unedited), (_, edited)] = saves("structured-marked");
    assert_eq!(
        key(&unedited),
        before,
        "unedited: each change and the comment, with its author"
    );
    // A finding of the spike, held here so a newer editor that changes it is noticed: the edit fell
    // inside the other side's tracked insertion, and the open core (with no review module) wrote it as
    // part of that insertion, under their name. Their deletion and comment are kept as they were.
    let after = key(&edited);
    assert_eq!(after.len(), before.len());
    for ((k, a, t), (bk, ba, bt)) in after.iter().zip(&before) {
        assert_eq!((k, a), (bk, ba), "each change keeps its kind and author");
        if *k == MarkupKind::Insertion {
            assert_eq!(
                t.matches(EDIT).count(),
                1,
                "the person's edit is inside their insertion"
            );
            assert_eq!(&t.replacen(EDIT, "", 1), bt);
        } else {
            assert_eq!(t, bt, "the deletion and the comment are unchanged");
        }
    }
}
