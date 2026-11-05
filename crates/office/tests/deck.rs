//! PowerPoint decks: the package is consistent, each claim's shape carries its tag and the map its
//! anchor, the sources go in the notes, edits to a written deck produce each anchor state, and a deck
//! written in a template uses its master, layouts and theme and leaves its own slides out.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};

use cc_office::{
    Anchor, AnchorState, DeckDraft, EvidenceRef, OfficeError, Paragraph, SlideDraft, Span,
    read_deck_anchors, write_docx, write_pptx, write_pptx_reporting,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

fn cite(id: &str, doc: &str) -> Anchor {
    Anchor {
        id: id.into(),
        evidence: vec![EvidenceRef {
            doc: doc.into(),
            start: 10,
            end: 40,
            snippet_hash: "ab".into(),
        }],
    }
}

fn deck() -> DeckDraft {
    DeckDraft {
        title: "What led to the delay".into(),
        slides: vec![
            SlideDraft {
                title: "Cause".into(),
                bullets: vec![
                    Paragraph::claim(
                        "The supplier missed the March delivery.",
                        cite("c1", "notes.docx"),
                    ),
                    Paragraph {
                        spans: vec![
                            Span::Claim {
                                text: "The board decided to wait".into(),
                                anchor: cite("c2", "minutes.pdf"),
                            },
                            Span::Plain(" \u{2014} costs < budget & the café's line.".into()),
                        ],
                    },
                ],
                notes: Some("Say who was in the room.".into()),
            },
            SlideDraft {
                title: "Next steps".into(),
                bullets: vec![Paragraph::plain("Agree a new date.")],
                notes: None,
            },
        ],
        run: Some("run-3".into()),
        harness: Some("h-9".into()),
    }
}

fn parts(file: &[u8]) -> BTreeMap<String, String> {
    let mut zip = ZipArchive::new(Cursor::new(file)).expect("a zip");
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
    let mut names: Vec<&String> = parts.keys().collect();
    names.sort_by_key(|n| *n != "[Content_Types].xml");
    for name in names {
        zip.start_file(name.as_str(), SimpleFileOptions::default())
            .expect("starts");
        zip.write_all(parts[name].as_bytes()).expect("writes");
    }
    zip.finish().expect("finishes").into_inner()
}

fn edited(file: &[u8], part: &str, f: impl FnOnce(&str) -> String) -> Vec<u8> {
    let mut p = parts(file);
    let body = f(&p[part]);
    p.insert(part.to_string(), body);
    rezip(&p)
}

/// Every element of a part, by qualified name, with its attributes; panics if the XML does not parse.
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

/// Every part parses, every internal relationship lands on a part, every part has a content type,
/// and every content-type override names a part.
fn consistent(p: &BTreeMap<String, String>) {
    for body in p.values() {
        elements(body);
    }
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
        assert!(p.contains_key(*o), "a content type for a missing part {o}");
    }
    for (rels, body) in p.iter().filter(|(n, _)| n.ends_with(".rels")) {
        let base = rels.split("_rels/").next().unwrap_or("");
        for (_, a) in elements(body).iter().filter(|(n, _)| n == "Relationship") {
            if a.get("TargetMode").is_some() {
                continue;
            }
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
        }
    }
}

/// The text of every `a:t` in a part, joined with spaces.
fn texts(xml: &str) -> String {
    let mut r = Reader::from_str(xml);
    let (mut out, mut in_t) = (Vec::new(), false);
    loop {
        match r.read_event().expect("parses") {
            Event::Start(e) if e.name().into_inner() == "a:t" => in_t = true,
            Event::End(e) if e.name().into_inner() == "a:t" => in_t = false,
            Event::Text(t) if in_t => out.push(t.xml10_content().into_owned()),
            Event::GeneralRef(g) if in_t => out.push(
                quick_xml::escape::resolve_predefined_entity(&g.into_inner())
                    .unwrap_or("")
                    .to_string(),
            ),
            Event::Eof => break,
            _ => {}
        }
    }
    out.join("")
}

#[test]
fn a_plain_deck_is_a_consistent_package_with_its_slides_notes_and_tags() {
    let p = parts(&write_pptx(&deck(), None).expect("writes"));
    consistent(&p);
    let slides = elements(&p["ppt/presentation.xml"])
        .into_iter()
        .filter(|(n, _)| n == "p:sldId")
        .count();
    assert_eq!(slides, 3);
    assert_eq!(texts(&p["ppt/slides/slide1.xml"]), "What led to the delay");
    assert_eq!(
        texts(&p["ppt/slides/slide2.xml"]),
        "CauseThe supplier missed the March delivery.The board decided to wait \u{2014} costs < budget & the café's line."
    );
    let notes = texts(&p["ppt/notesSlides/notesSlide1.xml"]);
    assert_eq!(
        notes,
        "Say who was in the room.Sources:The supplier missed the March delivery. (notes.docx, characters 10 to 40)The board decided to wait (minutes.pdf, characters 10 to 40)"
    );
    assert!(p["ppt/tags/tag1.xml"].contains(r#"<p:tag name="CC_SHAPE" val="1"/>"#));
    assert!(
        p["ppt/slides/slide2.xml"]
            .contains(r#"<p:custDataLst><p:tags r:id="rId3"/></p:custDataLst>"#)
    );
    // The slide with no claim has no tag and no notes.
    assert!(!p["ppt/slides/_rels/slide3.xml.rels"].contains("tags"));
    let map = elements(&p["customXml/causal-companion-citations.xml"]);
    assert_eq!(map[0].1["run"], "run-3");
    let anchors: Vec<(&str, &str, &str)> = map
        .iter()
        .filter(|(n, _)| n == "anchor")
        .map(|(_, a)| (a["id"].as_str(), a["shape"].as_str(), a["length"].as_str()))
        .collect();
    assert_eq!(anchors, [("c1", "1", "39"), ("c2", "1", "25")]);
}

#[test]
fn a_deck_just_written_reads_back_standing_and_edits_produce_each_state() {
    let pptx = write_pptx(&deck(), None).expect("writes");
    let standing = |id: &str| AnchorState::Standing { id: id.into() };
    assert_eq!(
        read_deck_anchors(&pptx),
        Ok(vec![standing("c1"), standing("c2")])
    );
    // PowerPoint splits runs and the plain text beside a claim changes: the claims still stand.
    let resplit = edited(&pptx, "ppt/slides/slide2.xml", |x| {
        x.replace(
            "The supplier missed the March delivery.",
            r#"The supplier </a:t></a:r><a:r><a:rPr lang="en-GB" b="1"/><a:t>missed the March delivery."#,
        )
        .replace(" \u{2014} costs", ", and costs")
    });
    assert_eq!(
        read_deck_anchors(&resplit),
        Ok(vec![standing("c1"), standing("c2")])
    );
    let changed = edited(&pptx, "ppt/slides/slide2.xml", |x| {
        x.replace("March", "April")
    });
    assert_eq!(
        read_deck_anchors(&changed),
        Ok(vec![
            AnchorState::Edited { id: "c1".into() },
            standing("c2")
        ])
    );
    let gone = edited(&pptx, "ppt/slides/slide2.xml", |x| {
        let start = x
            .find(r#"<p:sp><p:nvSpPr><p:cNvPr id="3""#)
            .expect("the shape");
        let end = start + x[start..].find("</p:sp>").expect("its end") + "</p:sp>".len();
        format!("{}{}", &x[..start], &x[end..])
    });
    assert_eq!(
        read_deck_anchors(&gone),
        Ok(vec![
            AnchorState::Gone { id: "c1".into() },
            AnchorState::Gone { id: "c2".into() }
        ])
    );
    let docx = write_docx(
        &cc_office::DocumentDraft {
            title: "T".into(),
            sections: vec![],
            run: None,
            harness: None,
        },
        None,
    )
    .expect("writes");
    assert_eq!(
        read_deck_anchors(&docx),
        Err(OfficeError::NotAPowerPointFile)
    );
    assert_eq!(
        read_deck_anchors(b"no"),
        Err(OfficeError::NotAPowerPointFile)
    );
}

/// A template: a written deck, saved as a `.potx`, its layouts named in another language.
fn template() -> Vec<u8> {
    let sample = DeckDraft {
        title: "Sample deck".into(),
        slides: vec![SlideDraft {
            title: "Sample slide".into(),
            bullets: vec![Paragraph::claim("Sample claim.", cite("s1", "sample.docx"))],
            notes: Some("Sample notes.".into()),
        }],
        run: None,
        harness: None,
    };
    let mut p = parts(&write_pptx(&sample, None).expect("writes"));
    let types = p["[Content_Types].xml"].replace(
        "presentationml.presentation.main+xml",
        "presentationml.template.main+xml",
    );
    p.insert("[Content_Types].xml".into(), types);
    for (n, name) in [(1, "Titelfolie"), (2, "Titel und Inhalt")] {
        let part = format!("ppt/slideLayouts/slideLayout{n}.xml");
        let renamed = p[&part]
            .replace(r#"name="Title Slide""#, &format!(r#"name="{name}""#))
            .replace(r#"name="Title and Content""#, &format!(r#"name="{name}""#));
        p.insert(part, renamed);
    }
    rezip(&p)
}

#[test]
fn a_deck_in_a_template_uses_its_master_layouts_and_theme_and_leaves_its_slides_out() {
    let t = template();
    let out = write_pptx(&deck(), Some(&t)).expect("writes");
    let (before, after) = (parts(&t), parts(&out));
    consistent(&after);
    for kept in [
        "ppt/slideMasters/slideMaster1.xml",
        "ppt/slideLayouts/slideLayout1.xml",
        "ppt/slideLayouts/slideLayout2.xml",
        "ppt/theme/theme1.xml",
        "ppt/notesMasters/notesMaster1.xml",
    ] {
        assert_eq!(after[kept], before[kept], "{kept} changed");
    }
    assert!(after["[Content_Types].xml"].contains("presentationml.presentation.main+xml"));
    assert!(!after["[Content_Types].xml"].contains("presentationml.template.main+xml"));
    let all: String = after.values().map(String::as_str).collect();
    assert!(
        !all.contains("Sample slide")
            && !all.contains("Sample notes.")
            && !all.contains("Sample claim.")
    );
    let slides = elements(&after["ppt/presentation.xml"])
        .into_iter()
        .filter(|(n, _)| n == "p:sldId")
        .count();
    assert_eq!(slides, 3);
    assert_eq!(
        read_deck_anchors(&out),
        Ok(vec![
            AnchorState::Standing { id: "c1".into() },
            AnchorState::Standing { id: "c2".into() }
        ])
    );
    let maps = after.values().filter(|b| b.contains("<citations")).count();
    assert_eq!(maps, 1);
}

#[test]
fn a_deck_template_with_macros_or_one_that_is_broken_is_refused() {
    let with_macros = edited(&template(), "[Content_Types].xml", |x| {
        x.replace(
            "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml",
            "application/vnd.ms-powerpoint.template.macroEnabled.main+xml",
        )
    });
    assert_eq!(
        write_pptx(&deck(), Some(&with_macros)),
        Err(OfficeError::TemplateHasMacros)
    );
    assert_eq!(
        write_pptx(&deck(), Some(b"no")),
        Err(OfficeError::TemplateUnreadable)
    );
    let docx = write_docx(
        &cc_office::DocumentDraft {
            title: "T".into(),
            sections: vec![],
            run: None,
            harness: None,
        },
        None,
    )
    .expect("writes");
    assert_eq!(
        write_pptx(&deck(), Some(&docx)),
        Err(OfficeError::TemplateUnreadable)
    );
}

#[test]
fn a_deck_template_with_controls_or_programs_is_refused_and_outside_links_are_taken_out() {
    for part in ["ppt/activeX/activeX1.xml", "ppt/embeddings/oleObject1.bin"] {
        let mut p = parts(&template());
        p.insert(part.into(), "x".into());
        assert_eq!(
            write_pptx(&deck(), Some(&rezip(&p))),
            Err(OfficeError::TemplateHasActiveContent),
            "{part}"
        );
    }
    let linked = edited(
        &template(),
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        |x| {
            x.replace(
            "</Relationships>",
            r#"<Relationship Id="rId90" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/oleObject" Target="file://server/share/run.exe" TargetMode="External"/><Relationship Id="rId91" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/" TargetMode="External"/></Relationships>"#,
        )
        },
    );
    let written = write_pptx_reporting(&deck(), Some(&linked)).expect("writes");
    assert_eq!(written.stripped, ["oleObject: file://server/share/run.exe"]);
    let after = parts(&written.bytes);
    consistent(&after);
    let rels = &after["ppt/slideMasters/_rels/slideMaster1.xml.rels"];
    assert!(!rels.contains("run.exe"));
    assert!(rels.contains("https://example.org/"));
}
