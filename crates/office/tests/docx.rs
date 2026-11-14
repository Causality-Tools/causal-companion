//! The Word writer and the anchor reader, tested on the package itself: every part parses, every
//! relationship lands on a part, every part has a content type, and edits made to the XML of a written
//! file produce each anchor state. Tracked changes and comments are written and read back.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};

use cc_catalogue::Catalogued;
use cc_office::{
    Anchor, AnchorState, ClaimInput, DocumentDraft, EvidenceRef, Explanation, MarkupKind,
    OfficeError, Paragraph, ParagraphTarget, Revision, Section, Span, docx_text, read_anchors,
    read_markup, replace_paragraph_tracked, write_docx,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

const TRICKY: &str = "Costs < budget & \"quoted\" 'single' \u{2014} the café's \u{1F30D} line";

fn anchor(id: &str, doc: &str) -> Anchor {
    Anchor {
        id: id.into(),
        evidence: vec![EvidenceRef {
            doc: doc.into(),
            start: 10,
            end: 40,
            snippet_hash: format!("hash-of-{id}"),
        }],
    }
}

fn draft() -> DocumentDraft {
    DocumentDraft {
        title: "What led to the delay".into(),
        sections: vec![
            Section {
                heading: "Cause".into(),
                paragraphs: vec![
                    Paragraph::claim(
                        "The supplier missed the March delivery.",
                        anchor("a1", "doc-1"),
                    ),
                    Paragraph::claim(TRICKY, anchor("a2", "doc-2 & <more>")),
                    Paragraph::plain("A plain line with no claim."),
                ],
            },
            Section {
                heading: "Decision".into(),
                paragraphs: vec![Paragraph {
                    spans: vec![
                        Span::Claim {
                            text: "The board decided to wait.".into(),
                            anchor: anchor("a3", "doc-3"),
                        },
                        Span::Plain("\t".into()),
                        Span::Claim {
                            text: "Then it said so.\nIn writing.".into(),
                            anchor: anchor("a4", "doc-4"),
                        },
                    ],
                }],
            },
        ],
        run: Some("run-7".into()),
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

/// Rewrites one part of a written file.
fn edited(docx: &[u8], part: &str, f: impl FnOnce(&str) -> String) -> Vec<u8> {
    let mut p = parts(docx);
    let body = f(&p[part]);
    p.insert(part.to_string(), body);
    rezip(&p)
}

/// Parses a whole part; returns each element's (name, attributes) in order.
fn elements(xml: &str) -> Vec<(String, BTreeMap<String, String>)> {
    let mut r = Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match r.read_event().expect("the XML parses") {
            Event::Start(e) | Event::Empty(e) => {
                let attrs = e
                    .attributes()
                    .map(|a| {
                        let a = a.expect("an attribute");
                        (
                            a.key.into_inner().to_string(),
                            a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                .expect("a value")
                                .into_owned(),
                        )
                    })
                    .collect();
                out.push((e.name().into_inner().to_string(), attrs));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

/// The document's text: each paragraph's `w:t`, `w:tab` and `w:br`, one line per paragraph.
fn document_text(xml: &str) -> Vec<String> {
    let mut r = Reader::from_str(xml);
    let (mut lines, mut line, mut in_t) = (Vec::new(), String::new(), false);
    loop {
        match r.read_event().expect("parses") {
            Event::Start(e) if e.name().into_inner() == "w:t" => in_t = true,
            Event::End(e) if e.name().into_inner() == "w:t" => in_t = false,
            Event::Empty(e) if e.name().into_inner() == "w:tab" => line.push('\t'),
            Event::Empty(e) if e.name().into_inner() == "w:br" => line.push('\n'),
            Event::End(e) if e.name().into_inner() == "w:p" => {
                lines.push(std::mem::take(&mut line))
            }
            Event::Text(t) if in_t => line.push_str(&t.xml10_content()),
            Event::GeneralRef(g) if in_t => match g.resolve_char_ref().expect("a char") {
                Some(c) => line.push(c),
                None => line.push_str(
                    quick_xml::escape::resolve_predefined_entity(&g.into_inner()).expect("known"),
                ),
            },
            Event::Eof => break,
            _ => {}
        }
    }
    lines
}

#[test]
fn the_package_has_every_part_and_every_part_parses() {
    let docx = write_docx(&draft(), None).expect("writes");
    let p = parts(&docx);
    let names: BTreeSet<&str> = p.keys().map(String::as_str).collect();
    for want in [
        "[Content_Types].xml",
        "_rels/.rels",
        "word/document.xml",
        "word/styles.xml",
        "word/settings.xml",
        "word/_rels/document.xml.rels",
        "docProps/core.xml",
        "docProps/app.xml",
        "customXml/causal-companion-citations.xml",
        "customXml/itemProps1.xml",
        "customXml/_rels/causal-companion-citations.xml.rels",
    ] {
        assert!(names.contains(want), "missing {want}");
    }
    for body in p.values() {
        assert!(!elements(body).is_empty());
    }
}

#[test]
fn every_relationship_lands_on_a_part_and_every_part_has_a_content_type() {
    let p = parts(&write_docx(&draft(), None).expect("writes"));
    let types = elements(&p["[Content_Types].xml"]);
    let defaults: BTreeSet<&str> = types
        .iter()
        .filter(|(n, _)| n == "Default")
        .map(|(_, a)| a["Extension"].as_str())
        .collect();
    let overrides: BTreeSet<&str> = types
        .iter()
        .filter(|(n, _)| n == "Override")
        .map(|(_, a)| a["PartName"].trim_start_matches('/'))
        .collect();
    for name in p.keys() {
        let ext = name.rsplit('.').next().unwrap_or("");
        assert!(
            overrides.contains(name.as_str()) || defaults.contains(ext),
            "{name} has no content type"
        );
    }
    for o in &overrides {
        assert!(p.contains_key(*o), "content type for a missing part {o}");
    }
    let mut seen = Vec::new();
    for (rels, body) in p.iter().filter(|(n, _)| n.ends_with(".rels")) {
        // `a/_rels/b.xml.rels` describes `a/b.xml`; its targets are relative to `a/`.
        let base = rels.split("_rels/").next().unwrap_or("");
        for (_, a) in elements(body).iter().filter(|(n, _)| n == "Relationship") {
            let mut path: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
            for seg in a["Target"].split('/') {
                match seg {
                    ".." => {
                        path.pop();
                    }
                    s => path.push(s),
                }
            }
            let target = path.join("/");
            assert!(p.contains_key(&target), "{rels} points at missing {target}");
            seen.push(target);
        }
    }
    assert!(seen.contains(&"customXml/causal-companion-citations.xml".to_string()));
    assert!(seen.contains(&"customXml/itemProps1.xml".to_string()));
}

#[test]
fn the_title_headings_and_paragraphs_are_written_in_order_with_their_styles() {
    let p = parts(&write_docx(&draft(), None).expect("writes"));
    let text = document_text(&p["word/document.xml"]);
    assert_eq!(
        text,
        vec![
            "What led to the delay",
            "Cause",
            "The supplier missed the March delivery.",
            TRICKY,
            "A plain line with no claim.",
            "Decision",
            "The board decided to wait.\tThen it said so.\nIn writing.",
        ]
    );
    let styles: Vec<String> = elements(&p["word/document.xml"])
        .into_iter()
        .filter(|(n, _)| n == "w:pStyle")
        .map(|(_, a)| a["w:val"].clone())
        .collect();
    assert_eq!(styles, ["Title", "Heading1", "Heading1"]);
    let defined: BTreeSet<String> = elements(&p["word/styles.xml"])
        .into_iter()
        .filter(|(n, _)| n == "w:style")
        .map(|(_, a)| a["w:styleId"].clone())
        .collect();
    for s in ["Normal", "Title", "Heading1", "Heading2"] {
        assert!(defined.contains(s), "style {s} is not defined");
    }
}

#[test]
fn each_claim_is_wrapped_in_a_hidden_bookmark_and_mapped_to_its_evidence() {
    let p = parts(&write_docx(&draft(), None).expect("writes"));
    let doc = elements(&p["word/document.xml"]);
    let starts: Vec<&str> = doc
        .iter()
        .filter(|(n, _)| n == "w:bookmarkStart")
        .map(|(_, a)| a["w:name"].as_str())
        .collect();
    assert_eq!(starts, ["_cc_1", "_cc_2", "_cc_3", "_cc_4"]);
    let ends = doc.iter().filter(|(n, _)| n == "w:bookmarkEnd").count();
    assert_eq!(ends, 4);
    let map = elements(&p["customXml/causal-companion-citations.xml"]);
    let anchors: Vec<(&str, &str)> = map
        .iter()
        .filter(|(n, _)| n == "anchor")
        .map(|(_, a)| (a["id"].as_str(), a["bookmark"].as_str()))
        .collect();
    assert_eq!(
        anchors,
        [
            ("a1", "_cc_1"),
            ("a2", "_cc_2"),
            ("a3", "_cc_3"),
            ("a4", "_cc_4")
        ]
    );
    let docs: Vec<&str> = map
        .iter()
        .filter(|(n, _)| n == "evidence")
        .map(|(_, a)| a["doc"].as_str())
        .collect();
    assert_eq!(docs, ["doc-1", "doc-2 & <more>", "doc-3", "doc-4"]);
    // The map holds no document text, only hashes.
    assert!(!p["customXml/causal-companion-citations.xml"].contains("supplier"));
}

#[test]
fn a_file_just_written_reads_back_with_every_anchor_standing() {
    let docx = write_docx(&draft(), None).expect("writes");
    let states = read_anchors(&docx).expect("reads");
    let ids = ["a1", "a2", "a3", "a4"];
    assert_eq!(
        states,
        ids.map(|id| AnchorState::Standing { id: id.into() })
    );
}

#[test]
fn the_same_draft_writes_the_same_bytes() {
    assert_eq!(write_docx(&draft(), None), write_docx(&draft(), None));
}

#[test]
fn changed_text_inside_a_bookmark_reads_as_edited() {
    let docx = write_docx(&draft(), None).expect("writes");
    let changed = edited(&docx, "word/document.xml", |x| {
        x.replace("March delivery", "April delivery")
    });
    let states = read_anchors(&changed).expect("reads");
    assert_eq!(states[0], AnchorState::Edited { id: "a1".into() });
    assert_eq!(states[1], AnchorState::Standing { id: "a2".into() });
}

#[test]
fn a_deleted_bookmark_reads_as_gone() {
    let docx = write_docx(&draft(), None).expect("writes");
    let changed = edited(&docx, "word/document.xml", |x| {
        x.replace(r#"<w:bookmarkStart w:id="2" w:name="_cc_2"/>"#, "")
            .replace(r#"<w:bookmarkEnd w:id="2"/>"#, "")
    });
    let states = read_anchors(&changed).expect("reads");
    assert_eq!(states[1], AnchorState::Gone { id: "a2".into() });
    assert_eq!(states[0], AnchorState::Standing { id: "a1".into() });
}

#[test]
fn a_bookmark_whose_end_was_lost_is_not_vouched_for() {
    let docx = write_docx(&draft(), None).expect("writes");
    let changed = edited(&docx, "word/document.xml", |x| {
        x.replace(r#"<w:bookmarkEnd w:id="1"/>"#, "")
    });
    let states = read_anchors(&changed).expect("reads");
    assert_eq!(states[0], AnchorState::Edited { id: "a1".into() });
}

#[test]
fn what_word_does_on_save_leaves_an_unchanged_claim_standing() {
    // Word renumbers bookmark ids, splits runs, adds proofing marks, can stretch a bookmark past the
    // paragraph mark, writes character references, and renames custom XML parts to item<n>.xml.
    let docx = write_docx(&draft(), None).expect("writes");
    let mut p = parts(&docx);
    let doc = p["word/document.xml"]
        .replace(r#"w:id="1""#, r#"w:id="17""#)
        .replace(
            "The supplier missed the March delivery.",
            r#"The supplier </w:t></w:r><w:proofErr w:type="spellStart"/><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">missed the March</w:t></w:r><w:r><w:t xml:space="preserve"> deliv&#101;ry."#,
        )
        .replace(
            r#"<w:bookmarkEnd w:id="17"/></w:p><w:p>"#,
            r#"</w:p><w:p><w:bookmarkEnd w:id="17"/>"#,
        );
    p.insert("word/document.xml".into(), doc);
    let map = p
        .remove("customXml/causal-companion-citations.xml")
        .expect("map");
    p.insert("customXml/item1.xml".into(), map);
    let states = read_anchors(&rezip(&p)).expect("reads");
    assert_eq!(states[0], AnchorState::Standing { id: "a1".into() });
    assert!(
        states
            .iter()
            .all(|s| matches!(s, AnchorState::Standing { .. }))
    );
}

#[test]
fn each_claim_in_a_paragraph_is_read_on_its_own() {
    let docx = write_docx(&draft(), None).expect("writes");
    let changed = edited(&docx, "word/document.xml", |x| {
        x.replace("In writing.", "In writing, later.")
    });
    let states = read_anchors(&changed).expect("reads");
    assert_eq!(states[2], AnchorState::Standing { id: "a3".into() });
    assert_eq!(states[3], AnchorState::Edited { id: "a4".into() });
    // Plain text between two claims is not part of either.
    let between = edited(&docx, "word/document.xml", |x| {
        x.replace("<w:tab/>", r#"<w:t xml:space="preserve"> and then </w:t>"#)
    });
    let states = read_anchors(&between).expect("reads");
    assert!(
        states
            .iter()
            .all(|s| matches!(s, AnchorState::Standing { .. }))
    );
}

#[test]
fn the_map_records_the_run_and_the_harness() {
    let p = parts(&write_docx(&draft(), None).expect("writes"));
    let map = elements(&p["customXml/causal-companion-citations.xml"]);
    let (root, attrs) = &map[0];
    assert_eq!(root, "citations");
    assert_eq!(attrs["run"], "run-7");
    assert_eq!(attrs["harness"], "harness-ab12");
    let mut bare = draft();
    bare.run = None;
    bare.harness = None;
    let p = parts(&write_docx(&bare, None).expect("writes"));
    let map = elements(&p["customXml/causal-companion-citations.xml"]);
    assert!(!map[0].1.contains_key("run"));
}

#[test]
fn a_checked_answer_writes_a_document_whose_claims_stand() {
    let ev = |doc: &str| EvidenceRef {
        doc: doc.into(),
        start: 3,
        end: 30,
        snippet_hash: "ff".into(),
    };
    let d = DocumentDraft::from_answer(
        "What led to the delay, and who decided it?",
        &[
            ClaimInput {
                text: "The supplier missed the March delivery.".into(),
                evidence: vec![ev("notes.docx")],
            },
            ClaimInput {
                text: "The board decided to wait.".into(),
                evidence: vec![ev("minutes.pdf")],
            },
        ],
        &["Nobody recorded who chose the new date.".into()],
        Some("run-9".into()),
        None,
    );
    let docx = write_docx(&d, None).expect("writes");
    let text = document_text(&parts(&docx)["word/document.xml"]);
    assert_eq!(
        text,
        [
            "What led to the delay, and who decided it?",
            "The supplier missed the March delivery. [1] The board decided to wait. [2]",
            "Caveats",
            "Nobody recorded who chose the new date.",
            "Sources",
            "[1] notes.docx, characters 3 to 30",
            "[2] minutes.pdf, characters 3 to 30",
        ]
    );
    assert_eq!(
        read_anchors(&docx),
        Ok(vec![
            AnchorState::Standing {
                id: "claim-1".into()
            },
            AnchorState::Standing {
                id: "claim-2".into()
            },
        ])
    );
}

#[test]
fn a_file_that_is_not_word_is_refused_in_plain_words() {
    assert_eq!(read_anchors(b"not a zip"), Err(OfficeError::NotAWordFile));
    let docx = write_docx(&draft(), None).expect("writes");
    let deck = edited(&docx, "[Content_Types].xml", |x| {
        x.replace(
            "wordprocessingml.document.main",
            "presentationml.presentation.main",
        )
    });
    assert_eq!(read_anchors(&deck), Err(OfficeError::NotAWordFile));
    let mut p = parts(&docx);
    p.remove("word/document.xml");
    assert_eq!(read_anchors(&rezip(&p)), Err(OfficeError::NotAWordFile));
}

#[test]
fn a_word_file_without_the_map_or_with_damaged_xml_says_so() {
    let docx = write_docx(&draft(), None).expect("writes");
    let mut p = parts(&docx);
    p.remove("customXml/causal-companion-citations.xml");
    let e = read_anchors(&rezip(&p)).expect_err("no map");
    assert_eq!(e, OfficeError::NoAnchorMap);
    assert_eq!(e.entry().problem, "office/no-anchor-map");

    let broken = edited(&docx, "word/document.xml", |x| x.replace("</w:body>", ""));
    assert_eq!(
        read_anchors(&broken),
        Err(OfficeError::Damaged {
            part: "word/document.xml".into()
        })
    );
    let broken_map = edited(&docx, "customXml/causal-companion-citations.xml", |x| {
        x.replace(" bookmark=\"_cc_1\"", "")
    });
    assert!(matches!(
        read_anchors(&broken_map),
        Err(OfficeError::Damaged { .. })
    ));
}

#[test]
fn a_template_that_is_not_one_and_a_malformed_anchor_are_refused() {
    assert_eq!(
        write_docx(&draft(), Some(b"template")),
        Err(OfficeError::TemplateUnreadable)
    );
    let mut d = draft();
    d.sections[0].paragraphs[0] = Paragraph::claim("Text.", anchor("a\u{7}1", "doc-1"));
    assert_eq!(
        write_docx(&d, None),
        Err(OfficeError::BadAnchor {
            id: "a\u{7}1".into()
        })
    );
}

#[test]
fn a_draft_with_no_anchors_reads_back_with_none() {
    let d = DocumentDraft {
        title: String::new(),
        sections: vec![Section {
            heading: "Notes".into(),
            paragraphs: vec![Paragraph::plain("Nothing to cite.")],
        }],
        run: None,
        harness: None,
    };
    let docx = write_docx(&d, None).expect("writes");
    // It carries no citation map at all (S204), which reads as no anchor map.
    assert_eq!(read_anchors(&docx), Err(OfficeError::NoAnchorMap));
}

const WHEN: &str = "2026-11-04T23:50:00Z";

/// The common start and end of two strings: what a change left exactly as it was.
fn common_edges(a: &str, b: &str) -> (usize, usize) {
    let head = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    let tail = a
        .bytes()
        .rev()
        .zip(b.bytes().rev())
        .take_while(|(x, y)| x == y)
        .count()
        .min(a.len().min(b.len()) - head);
    (head, tail)
}

#[test]
fn a_claim_replaced_is_a_tracked_deletion_and_insertion_by_the_agent() {
    let docx = write_docx(&draft(), None).expect("writes");
    let updated = replace_paragraph_tracked(
        &docx,
        &ParagraphTarget::Anchor("a1".into()),
        "The supplier missed the April delivery & said so.",
        &Revision::agent(WHEN),
        None,
    )
    .expect("updates");
    let before = parts(&docx);
    let after = parts(&updated);
    // Every other part is exactly as it was.
    for (name, body) in &before {
        if name != "word/document.xml" {
            assert_eq!(&after[name], body, "{name} changed");
        }
    }
    let (old, new) = (&before["word/document.xml"], &after["word/document.xml"]);
    elements(new);
    // Outside the changed paragraph, the document is the same, byte for byte.
    let p_start = old
        .find(r#"<w:p><w:bookmarkStart w:id="1""#)
        .expect("the paragraph");
    let p_end = p_start + old[p_start..].find("</w:p>").expect("its end") + "</w:p>".len();
    let (head, tail) = common_edges(old, new);
    assert!(head >= p_start && tail >= old.len() - p_end);
    assert!(new.contains(&format!(
        r#"<w:del w:id="5" w:author="Causal Companion" w:date="{WHEN}"><w:r><w:delText xml:space="preserve">The supplier missed the March delivery.</w:delText></w:r></w:del>"#
    )));
    assert!(new.contains(&format!(
        r#"<w:ins w:id="6" w:author="Causal Companion" w:date="{WHEN}"><w:r><w:t xml:space="preserve">The supplier missed the April delivery &amp; said so.</w:t></w:r></w:ins></w:p>"#
    )));
    // Read as the final text, the paragraph says the new thing; the claim's anchor now reads edited.
    let text = document_text(new);
    assert_eq!(text[2], "The supplier missed the April delivery & said so.");
    let states = read_anchors(&updated).expect("reads");
    assert_eq!(states[0], AnchorState::Edited { id: "a1".into() });
    assert!(
        states[1..]
            .iter()
            .all(|s| matches!(s, AnchorState::Standing { .. }))
    );
}

#[test]
fn someone_elses_tracked_changes_are_never_accepted_or_rejected() {
    let theirs_ins = r#"<w:ins w:id="90" w:author="Them" w:date="2026-01-01T00:00:00Z">"#;
    let theirs_del = r#"<w:del w:id="91" w:author="Them" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>removed by them</w:delText></w:r></w:del>"#;
    let docx = write_docx(&draft(), None).expect("writes");
    let marked = edited(&docx, "word/document.xml", |x| {
        x.replace(
            r#"<w:r><w:t xml:space="preserve">A plain line with no claim.</w:t></w:r>"#,
            &format!(
                r#"<w:r><w:t xml:space="preserve">A plain </w:t></w:r>{theirs_ins}<w:r><w:t>added by them</w:t></w:r></w:ins>{theirs_del}"#
            ),
        )
    });
    let updated = replace_paragraph_tracked(
        &marked,
        &ParagraphTarget::Index(4),
        "A new line.",
        &Revision::agent(WHEN),
        None,
    )
    .expect("updates");
    let new = &parts(&updated)["word/document.xml"];
    elements(new);
    // Their deletion is kept byte for byte; their insertion is kept, with the agent's deletion inside.
    assert!(new.contains(theirs_del));
    assert!(new.contains(&format!(
        r#"{theirs_ins}<w:del w:id="93" w:author="Causal Companion" w:date="{WHEN}"><w:r><w:delText>added by them</w:delText></w:r></w:del></w:ins>"#
    )));
    assert!(new.contains(r#"<w:delText xml:space="preserve">A plain </w:delText>"#));
    assert_eq!(document_text(new)[4], "A new line.");
}

#[test]
fn an_empty_paragraph_can_be_filled_and_a_missing_one_is_refused() {
    let docx = write_docx(&draft(), None).expect("writes");
    let with_empty = edited(&docx, "word/document.xml", |x| {
        x.replacen("<w:body>", "<w:body><w:p/>", 1)
    });
    let updated = replace_paragraph_tracked(
        &with_empty,
        &ParagraphTarget::Index(0),
        "An opening line.",
        &Revision::agent(WHEN),
        None,
    )
    .expect("updates");
    let new = &parts(&updated)["word/document.xml"];
    assert!(new.contains(&format!(
        r#"<w:body><w:p><w:ins w:id="5" w:author="Causal Companion" w:date="{WHEN}"><w:r><w:t xml:space="preserve">An opening line.</w:t></w:r></w:ins></w:p>"#
    )));
    for target in [
        ParagraphTarget::Anchor("nope".into()),
        ParagraphTarget::Index(99),
    ] {
        let e = replace_paragraph_tracked(&docx, &target, "x", &Revision::agent(WHEN), None)
            .expect_err("not found");
        assert_eq!(
            e,
            OfficeError::ParagraphNotFound {
                target: target.to_string()
            }
        );
    }
}

fn explanation() -> Explanation {
    Explanation {
        why: "The minutes give April, not March.".into(),
        sources: vec![EvidenceRef {
            doc: "minutes.pdf".into(),
            start: 120,
            end: 180,
            snippet_hash: "cd".into(),
        }],
    }
}

#[test]
fn a_change_with_an_explanation_carries_a_comment_saying_why_and_citing_its_sources() {
    let docx = write_docx(&draft(), None).expect("writes");
    let updated = replace_paragraph_tracked(
        &docx,
        &ParagraphTarget::Anchor("a1".into()),
        "The supplier missed the April delivery.",
        &Revision::agent(WHEN),
        Some(&explanation()),
    )
    .expect("updates");
    let after = parts(&updated);
    let comments = &after["word/comments.xml"];
    elements(comments);
    assert!(comments.contains(&format!(
        r#"<w:comment w:id="5" w:author="Causal Companion" w:date="{WHEN}" w:initials="CC"><w:p><w:r><w:annotationRef/></w:r><w:r><w:t xml:space="preserve">The minutes give April, not March.</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Sources: minutes.pdf, characters 120 to 180</w:t></w:r></w:p></w:comment>"#
    )));
    let doc = &after["word/document.xml"];
    elements(doc);
    assert!(doc.contains(&format!(
        r#"<w:commentRangeStart w:id="5"/><w:ins w:id="7" w:author="Causal Companion" w:date="{WHEN}">"#
    )));
    assert!(doc.contains(
        r#"</w:ins><w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r></w:p>"#
    ));
    assert!(after["word/_rels/document.xml.rels"].contains(r#"Target="comments.xml""#));
    assert!(after["[Content_Types].xml"].contains(
        r#"<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>"#
    ));
    assert_eq!(
        document_text(doc)[2],
        "The supplier missed the April delivery."
    );
}

#[test]
fn the_documents_own_comments_are_kept_and_the_agents_follows_them() {
    let theirs = r#"<w:comment w:id="40" w:author="Them" w:date="2026-01-01T00:00:00Z"><w:p><w:r><w:t>Check this.</w:t></w:r></w:p></w:comment>"#;
    let docx = write_docx(&draft(), None).expect("writes");
    let mut p = parts(&docx);
    p.insert(
        "word/comments.xml".into(),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{theirs}</w:comments>"#
        ),
    );
    let rels = p["word/_rels/document.xml.rels"].replace(
        "</Relationships>",
        r#"<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/></Relationships>"#,
    );
    p.insert("word/_rels/document.xml.rels".into(), rels);
    let with_comments = rezip(&p);
    let updated = replace_paragraph_tracked(
        &with_comments,
        &ParagraphTarget::Index(4),
        "A new line.",
        &Revision::agent(WHEN),
        Some(&explanation()),
    )
    .expect("updates");
    let after = parts(&updated);
    let comments = &after["word/comments.xml"];
    assert!(comments.contains(&format!(
        r#"{theirs}<w:comment w:id="41" w:author="Causal Companion""#
    )));
    // The relationships and content types were already right, so they are as they were.
    assert_eq!(
        after["word/_rels/document.xml.rels"],
        p["word/_rels/document.xml.rels"]
    );
    assert_eq!(after["[Content_Types].xml"], p["[Content_Types].xml"]);
}

/// The characters `start..end` of `text`.
fn slice(text: &str, start: u64, end: u64) -> String {
    text.chars()
        .skip(start as usize)
        .take((end - start) as usize)
        .collect()
}

#[test]
fn tracked_changes_and_comments_read_back_with_who_when_and_where() {
    let docx = write_docx(&draft(), None).expect("writes");
    let updated = replace_paragraph_tracked(
        &docx,
        &ParagraphTarget::Anchor("a1".into()),
        "The supplier missed the April delivery.",
        &Revision::agent(WHEN),
        Some(&explanation()),
    )
    .expect("updates");
    let m = read_markup(&updated).expect("reads");
    let kinds: Vec<MarkupKind> = m.items.iter().map(|i| i.kind).collect();
    assert_eq!(
        kinds,
        [
            MarkupKind::Deletion,
            MarkupKind::Insertion,
            MarkupKind::Comment
        ]
    );
    let (del, ins, comment) = (&m.items[0], &m.items[1], &m.items[2]);
    assert_eq!(del.text, "The supplier missed the March delivery.");
    assert_eq!(del.start, del.end);
    assert_eq!(ins.text, "The supplier missed the April delivery.");
    assert_eq!(slice(&m.text, ins.start, ins.end), ins.text);
    assert_eq!(ins.author.as_deref(), Some("Causal Companion"));
    assert_eq!(ins.date.as_deref(), Some(WHEN));
    assert_eq!(
        comment.text,
        "The minutes give April, not March.\nSources: minutes.pdf, characters 120 to 180"
    );
    assert_eq!((comment.start, comment.end), (ins.start, ins.end));
    assert_eq!(docx_text(&updated), Ok(m.text.clone()));
    // Read with its structure (S146): the title and heading marked as headings.
    assert!(m.text.starts_with(
        "# What led to the delay\n# Cause\nThe supplier missed the April delivery.\n"
    ));
}

#[test]
fn someone_elses_changes_read_with_their_name_and_tables_and_tab_stops_read_as_ingest_expects() {
    let docx = write_docx(&draft(), None).expect("writes");
    let marked = edited(&docx, "word/document.xml", |x| {
        x.replace(
            r#"<w:r><w:t xml:space="preserve">A plain line with no claim.</w:t></w:r>"#,
            r#"<w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr><w:r><w:t xml:space="preserve">A plain </w:t></w:r><w:ins w:id="90" w:author="Them" w:date="2026-01-01T00:00:00Z"><w:r><w:t>line</w:t></w:r></w:ins><w:del w:id="91" w:author="Them" w:date="2026-01-02T00:00:00Z"><w:r><w:delText>row</w:delText></w:r></w:del><w:r><w:t xml:space="preserve"> &amp; more.</w:t></w:r>"#,
        )
        .replacen(
            "<w:body>",
            r#"<w:body><w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
            1,
        )
    });
    let m = read_markup(&marked).expect("reads");
    // A table reads as Markdown rows (S146).
    assert!(
        m.text
            .starts_with("| A | B |\n|---|---|\n# What led to the delay\n")
    );
    assert!(m.text.contains("\nA plain line & more.\n"));
    let ins = &m.items[0];
    assert_eq!(
        (ins.kind, ins.author.as_deref(), ins.text.as_str()),
        (MarkupKind::Insertion, Some("Them"), "line")
    );
    assert_eq!(slice(&m.text, ins.start, ins.end), "line");
    let del = &m.items[1];
    assert_eq!(
        (del.kind, del.date.as_deref(), del.text.as_str()),
        (MarkupKind::Deletion, Some("2026-01-02T00:00:00Z"), "row")
    );
    assert_eq!(del.start, ins.end);
    assert_eq!(read_markup(b"not a zip"), Err(OfficeError::NotAWordFile));
}

/// A package holding only a properties part with `core` as its body.
fn with_core(core: &str) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut out);
        zip.start_file("docProps/core.xml", SimpleFileOptions::default())
            .expect("part");
        zip.write_all(core.as_bytes()).expect("written");
        zip.finish().expect("finished");
    }
    out.into_inner()
}

#[test]
fn an_office_files_date_is_its_last_change_else_its_creation() {
    let props = |inner: &str| {
        format!(
            r#"<cp:coreProperties xmlns:cp="c" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="x">{inner}</cp:coreProperties>"#
        )
    };
    let both = props(
        r#"<dcterms:created xsi:type="dcterms:W3CDTF">2026-01-05T09:00:00Z</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">2026-03-02T10:30:00Z</dcterms:modified>"#,
    );
    assert_eq!(
        cc_office::office_date(&with_core(&both)).as_deref(),
        Some("2026-03-02")
    );
    let created = props(
        r#"<dcterms:created xsi:type="dcterms:W3CDTF">2026-01-05T09:00:00Z</dcterms:created>"#,
    );
    assert_eq!(
        cc_office::office_date(&with_core(&created)).as_deref(),
        Some("2026-01-05")
    );
    assert_eq!(cc_office::office_date(&with_core(&props(""))), None);
    assert_eq!(cc_office::office_date(b"not a zip"), None);
}

/// S146: a Word file reads as Markdown with its structure: headings from their styles' outline levels,
/// automatic numbers as Word draws them, lists, tables, notes, and headers and footers once each; and each
/// paragraph's place in the text maps to its place in the file.
#[test]
fn a_word_file_reads_with_its_structure_and_maps_each_paragraph() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/docx/structured.docx");
    let docx = std::fs::read(&path).expect("the structured sample");
    let m = read_markup(&docx).expect("reads");
    assert_eq!(
        m.text,
        "# Invitation to respond\n\
         # 1 Introduction\n\
         Answer every requirement in order.[^1]\n\
         # 2 Requirements\n\
         ## 2.1 Security\n\
         ### 2.1.1 Hosting\n\
         a) The service is hosted in the UK.\n\
         b) Backups are kept for 30 days.\n\
         (i) Restores are tested monthly.\n\
         ### 2.1.2 Access\n\
         a) Staff sign in with two factors.\n\
         - Logs are kept for a year.[^e1]\n\
         ## 2.2 Pricing\n\
         | Item | Price |\n\
         |---|---|\n\
         | Hosting \\| support | 1200 |\n\
         \n\
         \n\
         # 3 Contact\n\
         \n\
         [^1]: Order matters for scoring.\n\
         [^e1]: Retention follows the policy.\n\
         Header: Invitation 7 of 2026\n\
         Footer: Commercial in confidence"
    );
    assert_eq!(docx_text(&docx), Ok(m.text.clone()));
    // Each mapped paragraph is the text at its span; empty paragraphs map to nothing.
    let at = |p: &cc_office::ParagraphSpan| slice(&m.text, p.start, p.end);
    let mapped: Vec<(u32, String)> = m.paragraphs.iter().map(|p| (p.index, at(p))).collect();
    assert_eq!(mapped.len(), 18);
    assert_eq!(mapped[5], (5, "### 2.1.1 Hosting".to_string()));
    assert_eq!(
        mapped[8],
        (8, "(i) Restores are tested monthly.".to_string())
    );
    // A table cell's paragraph is one of the file's paragraphs, in order.
    assert_eq!(mapped[15], (15, "Hosting \\| support".to_string()));
    assert_eq!(
        mapped[17],
        (19, "# 3 Contact".to_string()),
        "two empty paragraphs before it"
    );
}

/// S152: a table inside a table's cell reads as a table of its own after its outer table, the cell saying
/// where it went; each of its paragraphs, and a tracked change in it, keeps its place; a table three deep is
/// flattened into its cell and counted.
#[test]
fn a_table_inside_a_cell_reads_as_its_own_table_after_its_outer_one() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/docx/nested-tables.docx");
    let docx = std::fs::read(&path).expect("the nested-tables sample");
    let m = read_markup(&docx).expect("reads");
    assert_eq!(
        m.text,
        "Partners and their roles\n\
         | Partner | Role |\n\
         |---|---|\n\
         | Harbour Lab | Contributes: (table below) Lead: Ann Lee |\n\
         | Fen Works | (table below) |\n\
         \n\
         | Task | Months |\n\
         |---|---|\n\
         | Pilot | 6 |\n\
         | Rollout | 4 |\n\
         \n\
         | Site | Detail |\n\
         |---|---|\n\
         | North | Phase one Phase two |\n\
         After the table."
    );
    assert_eq!(docx_text(&docx), Ok(m.text.clone()));
    assert_eq!(m.deep_tables, 1);
    // Every paragraph's span reads as that paragraph of the file.
    let file = document_text(&parts(&docx)["word/document.xml"]);
    let mapped: Vec<(u32, String)> = m
        .paragraphs
        .iter()
        .map(|p| (p.index, slice(&m.text, p.start, p.end)))
        .collect();
    assert_eq!(mapped.len(), file.iter().filter(|l| !l.is_empty()).count());
    for (index, text) in &mapped {
        assert_eq!(&file[*index as usize], text, "paragraph {index}");
    }
    assert!(mapped.contains(&(8, "6".to_string())), "{mapped:?}");
    let insertion = &m.items[0];
    assert_eq!(insertion.kind, MarkupKind::Insertion);
    assert_eq!(
        (
            slice(&m.text, insertion.start, insertion.end),
            insertion.text.as_str()
        ),
        ("6".to_string(), "6")
    );
}

/// S204: a draft with no claim, an unchecked kind's, is written with no anchor and no citation map: no
/// custom XML part, no relationship to one and no content type for one; and it reads back with no anchor.
#[test]
fn a_draft_with_no_claim_carries_no_citation_map() {
    let plain = DocumentDraft {
        title: "Covering letter".into(),
        sections: vec![Section {
            heading: "Dear Panel".into(),
            paragraphs: vec![Paragraph {
                spans: vec![Span::Plain(
                    "We enclose our response, due by [missing: the deadline].".into(),
                )],
            }],
        }],
        run: None,
        harness: None,
    };
    let bytes = write_docx(&plain, None).expect("writes");
    let p = parts(&bytes);
    assert!(
        p.keys().all(|n| !n.starts_with("customXml/")),
        "{:?}",
        p.keys().collect::<Vec<_>>()
    );
    assert!(!p["word/_rels/document.xml.rels"].contains("customXml"));
    assert!(!p["[Content_Types].xml"].contains("customXml"));
    assert_eq!(read_anchors(&bytes), Err(OfficeError::NoAnchorMap));
    assert_eq!(
        document_text(&p["word/document.xml"]),
        vec![
            "Covering letter",
            "Dear Panel",
            "We enclose our response, due by [missing: the deadline]."
        ]
    );
}

/// A blank draft, a new Working Document's, is written with one empty paragraph, as Word writes a blank
/// document: a body with none leaves the editor nowhere to put the cursor.
#[test]
fn a_blank_draft_has_one_empty_paragraph() {
    let blank = DocumentDraft {
        title: String::new(),
        sections: vec![],
        run: None,
        harness: None,
    };
    let bytes = write_docx(&blank, None).expect("writes");
    let p = parts(&bytes);
    assert!(
        p["word/document.xml"].contains("<w:body><w:p/><w:sectPr>"),
        "{}",
        p["word/document.xml"]
    );
}

/// S264: a run in bold, in italic or in both is written with Word's own run properties, bold before
/// italic as the schema orders them, and its words read back with no mark.
#[test]
fn bold_and_italic_runs_are_words_own() {
    let draft = DocumentDraft {
        title: "Note".into(),
        sections: vec![Section {
            heading: String::new(),
            paragraphs: vec![Paragraph {
                spans: vec![
                    Span::Styled {
                        text: "Storm damage.".into(),
                        bold: true,
                        italic: false,
                    },
                    Span::Plain(" Water came in on ".into()),
                    Span::Styled {
                        text: "9 February".into(),
                        bold: false,
                        italic: true,
                    },
                    Span::Styled {
                        text: " indeed".into(),
                        bold: true,
                        italic: true,
                    },
                ],
            }],
        }],
        run: None,
        harness: None,
    };
    let bytes = write_docx(&draft, None).expect("writes");
    let p = parts(&bytes);
    let xml = &p["word/document.xml"];
    assert!(
        xml.contains(
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Storm damage.</w:t></w:r>"#
        ),
        "{xml}"
    );
    assert!(
        xml.contains(
            r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">9 February</w:t></w:r>"#
        ),
        "{xml}"
    );
    assert!(xml.contains(r#"<w:rPr><w:b/><w:i/></w:rPr>"#), "{xml}");
    assert!(
        xml.contains(r#"<w:r><w:t xml:space="preserve"> Water came in on </w:t></w:r>"#),
        "{xml}"
    );
    assert_eq!(
        document_text(xml),
        vec!["Note", "Storm damage. Water came in on 9 February indeed"]
    );
    assert_eq!(read_anchors(&bytes), Err(OfficeError::NoAnchorMap));
}
