//! Claims put into a Word file by the editor (S166), entered in its citation map on save: beside the map's
//! own anchors, or in a new map; never twice; left out when their bookmark is not in the file; hashed as
//! they went in, so a claim edited before the save reads as edited.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

use cc_office::{
    Anchor, AnchorState, ClaimInput, DocumentDraft, EvidenceRef, NewAnchor, Paragraph, Section,
    map_new_anchors, plan_insert, read_anchored_claims, read_anchors, write_docx,
};
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

fn anchor(id: &str) -> Anchor {
    Anchor {
        id: id.into(),
        evidence: vec![EvidenceRef {
            doc: "minutes.docx".into(),
            start: 10,
            end: 40,
            snippet_hash: format!("hash-of-{id}"),
        }],
    }
}

fn draft(with_claim: bool) -> DocumentDraft {
    let mut paragraphs = vec![Paragraph::plain("Answer every requirement in order.")];
    if with_claim {
        paragraphs.push(Paragraph::claim(
            "The supplier missed the March delivery.",
            anchor("a1"),
        ));
    }
    DocumentDraft {
        title: "Response".into(),
        sections: vec![Section {
            heading: "Answers".into(),
            paragraphs,
        }],
        run: Some("run-1".into()),
        harness: Some("harness-ab12".into()),
    }
}

fn parts(docx: &[u8]) -> BTreeMap<String, String> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).expect("a zip");
    let mut out = BTreeMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("an entry");
        let mut s = String::new();
        f.read_to_string(&mut s).expect("text");
        out.insert(f.name().expect("a name").into_owned(), s);
    }
    out
}

fn rezip(parts: &BTreeMap<String, String>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in parts {
        zip.start_file(name.as_str(), SimpleFileOptions::default())
            .expect("starts");
        zip.write_all(body.as_bytes()).expect("writes");
    }
    zip.finish().expect("finishes").into_inner()
}

fn edited(docx: &[u8], part: &str, f: impl FnOnce(&str) -> String) -> Vec<u8> {
    let mut p = parts(docx);
    let body = f(&p[part]);
    p.insert(part.to_string(), body);
    rezip(&p)
}

/// What the editor does: the words wrapped in a hidden bookmark, as a person's insertion leaves them.
fn bookmarked(docx: &[u8], words: &str, name: &str) -> Vec<u8> {
    edited(docx, "word/document.xml", |x| {
        let at = x.find(words).expect("the words are in the document");
        // The run that holds the words starts at the last `<w:r>` before them.
        let run = x[..at].rfind("<w:r>").expect("a run");
        let end = at + x[at..].find("</w:r>").expect("the run ends") + "</w:r>".len();
        format!(
            r#"{}<w:bookmarkStart w:id="90" w:name="{name}"/>{}<w:bookmarkEnd w:id="90"/>{}"#,
            &x[..run],
            &x[run..end],
            &x[end..]
        )
    })
}

fn put_in(name: &str, text: &str) -> NewAnchor {
    NewAnchor {
        bookmark: name.into(),
        anchor: anchor(&format!("run-2/{name}")),
        text: text.into(),
        run: Some("run-2".into()),
    }
}

const NEW: &str = "Answer every requirement in order.";

#[test]
fn a_claim_put_in_is_mapped_beside_the_anchors_the_file_had() {
    let file = write_docx(&draft(true), None).expect("writes");
    let saved = bookmarked(&file, NEW, "_cc_5");
    let out = map_new_anchors(&saved, &[put_in("_cc_5", NEW)], Some("h".into())).expect("maps");
    assert_eq!(out.mapped, ["_cc_5"]);
    let claims = read_anchored_claims(&out.bytes).expect("reads");
    assert_eq!(
        claims.iter().map(|c| c.state.clone()).collect::<Vec<_>>(),
        [
            AnchorState::Standing { id: "a1".into() },
            AnchorState::Standing {
                id: "run-2/_cc_5".into()
            },
        ]
    );
    assert_eq!(claims[1].text.as_deref(), Some(NEW));
    assert_eq!(claims[1].bookmark, "_cc_5");
    assert_eq!(
        claims[1].evidence,
        anchor("run-2/_cc_5").evidence,
        "each claim reads back with its evidence"
    );
    let map = parts(&out.bytes)
        .into_iter()
        .find(|(n, x)| {
            n.starts_with("customXml/") && x.contains("urn:causal-companion:citations:1")
        })
        .expect("one map")
        .1;
    assert!(
        map.contains(r#"run="run-2""#),
        "the new anchor names its run: {map}"
    );
    assert!(map.contains(
        r#"<evidence doc="minutes.docx" start="10" end="40" snippet-hash="hash-of-run-2/_cc_5"/>"#
    ));
}

/// An invented sample with no citation map (spike S4's).
const NO_MAP: &[u8] = include_bytes!("../../../samples/docx/editor-spike/structured.docx");

#[test]
fn a_file_with_no_map_gets_one() {
    let file = NO_MAP.to_vec();
    assert!(read_anchors(&file).is_err(), "no map to begin with");
    let saved = bookmarked(&file, NEW, "_cc_1");
    let out = map_new_anchors(&saved, &[put_in("_cc_1", NEW)], Some("h".into())).expect("maps");
    assert_eq!(
        read_anchors(&out.bytes).expect("reads"),
        [AnchorState::Standing {
            id: "run-2/_cc_1".into()
        }]
    );
    let p = parts(&out.bytes);
    assert!(
        p["[Content_Types].xml"].contains("customXml/itemProps"),
        "the map's properties have a type"
    );
    assert!(
        p["word/_rels/document.xml.rels"].contains("/customXml\""),
        "and the document points at the map"
    );
}

#[test]
fn nothing_is_mapped_whose_bookmark_is_not_in_the_file_or_is_mapped_already() {
    let file = write_docx(&draft(true), None).expect("writes");
    let out = map_new_anchors(&file, &[put_in("_cc_5", NEW)], None).expect("runs");
    assert!(
        out.mapped.is_empty(),
        "the insertion was undone before the save"
    );
    assert_eq!(out.bytes, file, "the file is as it was");
    let again = map_new_anchors(
        &file,
        &[put_in("_cc_1", "The supplier missed the March delivery.")],
        None,
    )
    .expect("runs");
    assert!(
        again.mapped.is_empty(),
        "a bookmark the map lists is not entered twice"
    );
}

#[test]
fn a_claim_edited_before_the_save_reads_as_edited() {
    let file = write_docx(&draft(true), None).expect("writes");
    let saved = bookmarked(&file, NEW, "_cc_5");
    let out = map_new_anchors(
        &saved,
        &[put_in("_cc_5", "Answer every requirement, as it went in.")],
        None,
    )
    .expect("maps");
    assert_eq!(
        read_anchors(&out.bytes).expect("reads")[1],
        AnchorState::Edited {
            id: "run-2/_cc_5".into()
        }
    );
}

#[test]
fn a_map_a_save_gave_a_prefix_keeps_it_for_the_anchors_added() {
    let file = write_docx(&draft(true), None).expect("writes");
    let map_name = parts(&file)
        .into_iter()
        .find(|(n, x)| {
            n.starts_with("customXml/") && x.contains("urn:causal-companion:citations:1")
        })
        .expect("a map")
        .0;
    let prefixed = edited(&file, &map_name, |x| {
        x.replace(r#"<citations xmlns="#, r#"<c:citations xmlns:c="#)
            .replace("</citations>", "</c:citations>")
            .replace("<anchor ", "<c:anchor ")
            .replace("</anchor>", "</c:anchor>")
            .replace("<evidence ", "<c:evidence ")
    });
    assert_eq!(read_anchors(&prefixed).expect("still reads").len(), 1);
    let saved = bookmarked(&prefixed, NEW, "_cc_5");
    let out = map_new_anchors(&saved, &[put_in("_cc_5", NEW)], None).expect("maps");
    assert_eq!(
        read_anchors(&out.bytes).expect("reads"),
        [
            AnchorState::Standing { id: "a1".into() },
            AnchorState::Standing {
                id: "run-2/_cc_5".into()
            },
        ]
    );
}

#[test]
fn a_file_with_no_map_takes_the_anchors_put_in() {
    // A draft with no claim carries no citation map (S204); the first anchors put in make one.
    let file = write_docx(&draft(false), None).expect("writes");
    assert!(matches!(
        read_anchors(&file),
        Err(cc_office::OfficeError::NoAnchorMap)
    ));
    let saved = bookmarked(&file, NEW, "_cc_1");
    let out = map_new_anchors(&saved, &[put_in("_cc_1", NEW)], None).expect("maps");
    assert_eq!(
        read_anchors(&out.bytes).expect("reads"),
        [AnchorState::Standing {
            id: "run-2/_cc_1".into()
        }]
    );
}

#[test]
fn an_answer_is_planned_three_claims_a_paragraph_each_numbered_past_the_documents_own() {
    let claims: Vec<ClaimInput> = ["One.", "Two\nlines.", "  Three.  ", "Four."]
        .iter()
        .map(|t| ClaimInput {
            text: t.to_string(),
            evidence: anchor("x").evidence,
        })
        .collect();
    let taken = [
        "_cc_7".to_string(),
        "_CC_12".to_string(),
        "Intro".to_string(),
        "cc_40".to_string(),
    ];
    let plan = plan_insert(&claims, &taken, "run-9");
    assert_eq!(plan.text, "One. Two lines. Three.\nFour.");
    assert_eq!(
        plan.anchors
            .iter()
            .map(|a| (a.bookmark.as_str(), a.text.as_str()))
            .collect::<Vec<_>>(),
        [
            ("_cc_13", "One."),
            ("_cc_14", "Two lines."),
            ("_cc_15", "Three."),
            ("_cc_16", "Four.")
        ]
    );
    assert_eq!(plan.anchors[0].anchor.id, "run-9/_cc_13");
    assert_eq!(plan.anchors[0].run.as_deref(), Some("run-9"));
}
