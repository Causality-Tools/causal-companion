//! Writing a draft in a template: the template's styles, header, footer and page set-up survive, its
//! style ids are found by name, a missing style is added plain and reported, and a template with macros
//! or one that is broken is refused.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

use cc_office::{
    Anchor, AnchorState, DocumentDraft, EvidenceRef, OfficeError, Paragraph, Section, read_anchors,
    write_docx, write_docx_reporting,
};
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;

/// Styles in another language's ids: the title is "Titel" and Heading 1 "berschrift1", in red.
fn styles() -> String {
    format!(
        r#"{DECL}<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:default="1" w:styleId="Standard"><w:name w:val="Normal"/><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Titel"><w:name w:val="Title"/><w:basedOn w:val="Standard"/><w:rPr><w:sz w:val="60"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="berschrift1"><w:name w:val="heading 1"/><w:basedOn w:val="Standard"/><w:rPr><w:color w:val="C00000"/></w:rPr></w:style></w:styles>"#
    )
}

fn template(main_type: &str, styles: Option<String>, extra: &[(&str, &str)]) -> Vec<u8> {
    let mut parts: Vec<(String, String)> = vec![
        (
            "[Content_Types].xml".into(),
            format!(
                r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{main_type}"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/><Override PartName="/word/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels".into(),
            format!(
                r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R}/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#
            ),
        ),
        (
            "docProps/core.xml".into(),
            format!(
                r#"{DECL}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>House template</dc:title></cp:coreProperties>"#
            ),
        ),
        (
            "word/document.xml".into(),
            format!(
                r#"{DECL}<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body><w:p><w:r><w:t>Delete this sample text.</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rId8"/><w:footerReference w:type="default" r:id="rId9"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1000" w:right="1000" w:bottom="1000" w:left="1000" w:header="500" w:footer="500" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels".into(),
            format!(
                r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R}/styles" Target="styles.xml"/><Relationship Id="rId7" Type="{R}/theme" Target="theme/theme1.xml"/><Relationship Id="rId8" Type="{R}/header" Target="header1.xml"/><Relationship Id="rId9" Type="{R}/footer" Target="footer1.xml"/><Relationship Id="rId10" Type="{R}/hyperlink" Target="https://example.org/" TargetMode="External"/></Relationships>"#
            ),
        ),
        (
            "word/header1.xml".into(),
            format!(
                r#"{DECL}<w:hdr xmlns:w="{W}"><w:p><w:r><w:t>House header</w:t></w:r></w:p></w:hdr>"#
            ),
        ),
        (
            "word/footer1.xml".into(),
            format!(
                r#"{DECL}<w:ftr xmlns:w="{W}"><w:p><w:r><w:t>House footer</w:t></w:r></w:p></w:ftr>"#
            ),
        ),
        (
            "word/theme/theme1.xml".into(),
            format!(
                r#"{DECL}<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="House"/>"#
            ),
        ),
    ];
    match styles {
        Some(s) => parts.push(("word/styles.xml".into(), s)),
        None => {
            // No styles part: no relationship to one, and no content type for it.
            for (_, body) in parts.iter_mut() {
                *body = body
                    .replace(&format!(r#"<Relationship Id="rId1" Type="{R}/styles" Target="styles.xml"/>"#), "")
                    .replace(r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#, "");
            }
        }
    }
    for (n, b) in extra {
        parts.push(((*n).into(), (*b).into()));
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in parts {
        zip.start_file(name, SimpleFileOptions::default())
            .expect("starts");
        zip.write_all(body.as_bytes()).expect("writes");
    }
    zip.finish().expect("finishes").into_inner()
}

const DOTX: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml";
const DOCX: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";

fn draft() -> DocumentDraft {
    DocumentDraft {
        title: "What led to the delay".into(),
        sections: vec![Section {
            heading: "Cause".into(),
            paragraphs: vec![Paragraph::claim(
                "The supplier missed the March delivery.",
                Anchor {
                    id: "a1".into(),
                    evidence: vec![EvidenceRef {
                        doc: "notes.docx".into(),
                        start: 1,
                        end: 9,
                        snippet_hash: "ab".into(),
                    }],
                },
            )],
        }],
        run: None,
        harness: None,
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

#[test]
fn a_dotx_becomes_a_document_with_its_styles_header_footer_and_page_kept() {
    let t = template(DOTX, Some(styles()), &[]);
    let written = write_docx_reporting(&draft(), Some(&t)).expect("writes");
    assert!(written.plain_styles.is_empty());
    // The template's hyperlink is kept: a link opens nothing by itself.
    assert!(written.stripped.is_empty());
    let (before, after) = (parts(&t), parts(&written.bytes));
    for kept in [
        "word/styles.xml",
        "word/header1.xml",
        "word/footer1.xml",
        "word/theme/theme1.xml",
    ] {
        assert_eq!(after[kept], before[kept], "{kept} changed");
    }
    assert!(after["[Content_Types].xml"].contains(DOCX));
    assert!(!after["[Content_Types].xml"].contains(DOTX));
    let doc = &after["word/document.xml"];
    assert!(!doc.contains("Delete this sample text."));
    assert!(doc.contains(r#"<w:pStyle w:val="Titel"/>"#));
    assert!(doc.contains(r#"<w:pStyle w:val="berschrift1"/>"#));
    assert!(doc.contains(
        r#"<w:sectPr><w:headerReference w:type="default" r:id="rId8"/><w:footerReference w:type="default" r:id="rId9"/><w:pgSz w:w="12240" w:h="15840"/>"#
    ));
    assert!(doc.contains("The supplier missed the March delivery."));
    let rels = &after["word/_rels/document.xml.rels"];
    for kept in [
        r#"Id="rId8""#,
        r#"Id="rId9""#,
        r#"TargetMode="External""#,
        "../customXml/causal-companion-citations.xml",
    ] {
        assert!(rels.contains(kept), "{kept} missing from the relationships");
    }
    assert!(after["docProps/core.xml"].contains("What led to the delay"));
    assert_eq!(
        read_anchors(&written.bytes),
        Ok(vec![AnchorState::Standing { id: "a1".into() }])
    );
}

#[test]
fn a_style_the_template_lacks_is_added_plain_and_reported() {
    let no_title = styles().replace(
        r#"<w:style w:type="paragraph" w:styleId="Titel"><w:name w:val="Title"/><w:basedOn w:val="Standard"/><w:rPr><w:sz w:val="60"/></w:rPr></w:style>"#,
        "",
    );
    let t = template(DOCX, Some(no_title.clone()), &[]);
    let written = write_docx_reporting(&draft(), Some(&t)).expect("writes");
    assert_eq!(written.plain_styles, ["Title"]);
    let after = parts(&written.bytes);
    let styles = &after["word/styles.xml"];
    // The template's own styles are kept as they were; the plain Title is added, based on its Normal.
    assert!(styles.starts_with(no_title.trim_end_matches("</w:styles>")));
    assert!(
        styles.contains(
            r#"w:styleId="CcTitle"><w:name w:val="Title"/><w:basedOn w:val="Standard"/>"#
        )
    );
    assert!(after["word/document.xml"].contains(r#"<w:pStyle w:val="CcTitle"/>"#));
    // With no styles part at all, the plain styles are added as one.
    let bare = write_docx_reporting(&draft(), Some(&template(DOCX, None, &[]))).expect("writes");
    assert_eq!(bare.plain_styles, ["Title", "heading 1"]);
    let after = parts(&bare.bytes);
    assert!(after["word/styles.xml"].contains(r#"w:styleId="Heading1""#));
    assert!(after["[Content_Types].xml"].contains("/word/styles.xml"));
}

#[test]
fn a_document_the_app_wrote_can_be_a_template_and_its_old_map_goes() {
    let first = write_docx(&draft(), None).expect("writes");
    let mut second_draft = draft();
    second_draft.sections[0].paragraphs = vec![Paragraph::claim(
        "A different claim.",
        Anchor {
            id: "b1".into(),
            evidence: draft().sections[0].paragraphs[0]
                .anchors()
                .next()
                .expect("an anchor")
                .evidence
                .clone(),
        },
    )];
    let second = write_docx(&second_draft, Some(&first)).expect("writes");
    let after = parts(&second);
    let maps = after
        .values()
        .filter(|b| b.contains("urn:causal-companion:citations:1") && b.contains("<citations"))
        .count();
    assert_eq!(maps, 1);
    assert_eq!(
        read_anchors(&second),
        Ok(vec![AnchorState::Standing { id: "b1".into() }])
    );
}

#[test]
fn a_template_with_macros_or_one_that_is_broken_is_refused() {
    let macro_doc = template(
        "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
        Some(styles()),
        &[],
    );
    assert_eq!(
        write_docx(&draft(), Some(&macro_doc)),
        Err(OfficeError::TemplateHasMacros)
    );
    let with_vba = template(DOCX, Some(styles()), &[("word/vbaProject.bin", "x")]);
    assert_eq!(
        write_docx(&draft(), Some(&with_vba)),
        Err(OfficeError::TemplateHasMacros)
    );
    let broken = template(DOCX, Some("<w:styles".into()), &[]);
    assert_eq!(
        write_docx(&draft(), Some(&broken)),
        Err(OfficeError::TemplateUnreadable)
    );
    let deck = template(
        "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
        Some(styles()),
        &[],
    );
    assert_eq!(
        write_docx(&draft(), Some(&deck)),
        Err(OfficeError::TemplateUnreadable)
    );
}

#[test]
fn a_template_with_controls_or_embedded_programs_is_refused() {
    for (part, body) in [
        ("word/activeX/activeX1.xml", "<ax:ocx xmlns:ax=\"x\"/>"),
        ("word/embeddings/oleObject1.bin", "binary"),
        ("word/embeddings/Book1.xlsm", "binary"),
    ] {
        let t = template(DOCX, Some(styles()), &[(part, body)]);
        let e = write_docx(&draft(), Some(&t)).expect_err("refused");
        assert_eq!(e, OfficeError::TemplateHasActiveContent, "{part}");
    }
}

#[test]
fn an_attached_template_from_elsewhere_is_taken_out_and_reported() {
    let settings = format!(
        r#"{DECL}<w:settings xmlns:w="{W}" xmlns:r="{R}"><w:attachedTemplate r:id="rId1"/><w:defaultTabStop w:val="720"/></w:settings>"#
    );
    let settings_rels = format!(
        r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R}/attachedTemplate" Target="https://example.org/evil.dotm" TargetMode="External"/></Relationships>"#
    );
    let t = template(
        DOCX,
        Some(styles()),
        &[
            ("word/settings.xml", settings.as_str()),
            ("word/_rels/settings.xml.rels", settings_rels.as_str()),
        ],
    );
    let written = write_docx_reporting(&draft(), Some(&t)).expect("writes");
    assert_eq!(
        written.stripped,
        ["attachedTemplate: https://example.org/evil.dotm"]
    );
    let after = parts(&written.bytes);
    assert!(!after["word/settings.xml"].contains("attachedTemplate"));
    assert!(after["word/settings.xml"].contains(r#"<w:defaultTabStop w:val="720"/>"#));
    assert!(!after["word/_rels/settings.xml.rels"].contains("example.org"));
    // The hyperlink in the document's own relationships stays.
    assert!(after["word/_rels/document.xml.rels"].contains("https://example.org/"));
}
