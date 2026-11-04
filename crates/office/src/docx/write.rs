//! Writes a [`DocumentDraft`] as a WordprocessingML package, built part by part on a plain zip and XML
//! layer (the spike S4 fallback in Outputs.md): the parts are written as text and zipped with `zip`.
//!
//! Each claim span is wrapped in a hidden bookmark `_cc_<n>` (a name that starts with an underscore is
//! hidden in Word), and the custom XML part `customXml/causal-companion-citations.xml` maps each anchor
//! to its bookmark, its evidence and the hash of the claim's text as written, with the run and the
//! harness's hash on the map itself.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use sha2::{Digest, Sha256};
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::xml::{CITATIONS_NS, W_NS, attribute_safe, esc, text_hash, writable};
use crate::{DocumentDraft, OfficeError, Paragraph, Span};

/// The custom XML part that holds the citation map.
pub(crate) const MAP_PART: &str = "customXml/causal-companion-citations.xml";
const MAP_PROPS_PART: &str = "customXml/itemProps1.xml";
const MAP_RELS_PART: &str = "customXml/_rels/causal-companion-citations.xml.rels";

const XML_DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// Writes the draft as a `.docx`. A template is refused for now ([`OfficeError::TemplateNotYetSupported`]):
/// using a template's styles and numbering as they are is the next slice.
pub fn write_docx(draft: &DocumentDraft, template: Option<&[u8]>) -> Result<Vec<u8>, OfficeError> {
    if template.is_some() {
        return Err(OfficeError::TemplateNotYetSupported);
    }
    draft.validate()?;
    for a in draft.anchors() {
        let safe = attribute_safe(&a.id)
            && a.evidence
                .iter()
                .all(|e| attribute_safe(&e.doc) && attribute_safe(&e.snippet_hash));
        if !safe {
            return Err(OfficeError::BadAnchor { id: a.id.clone() });
        }
    }

    let (document, map) = document_and_map(draft);
    let parts: [(&str, String); 11] = [
        ("[Content_Types].xml", content_types()),
        ("_rels/.rels", package_rels()),
        ("docProps/core.xml", core_props(&draft.title)),
        ("docProps/app.xml", app_props()),
        ("word/document.xml", document),
        ("word/styles.xml", styles()),
        ("word/settings.xml", settings()),
        ("word/_rels/document.xml.rels", document_rels()),
        (MAP_PROPS_PART, map_props(&map)),
        (MAP_RELS_PART, map_rels()),
        (MAP_PART, map),
    ];
    zip_parts(&parts)
}

fn zip_parts(parts: &[(&str, String)]) -> Result<Vec<u8>, OfficeError> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, body) in parts {
        let failed = || OfficeError::NotWritten {
            part: (*name).to_string(),
        };
        zip.start_file(*name, options).map_err(|_| failed())?;
        zip.write_all(body.as_bytes()).map_err(|_| failed())?;
    }
    let cursor = zip.finish().map_err(|_| OfficeError::NotWritten {
        part: "the zip directory".into(),
    })?;
    Ok(cursor.into_inner())
}

/// `word/document.xml` and the citation map, written together so bookmark numbers and hashes agree.
fn document_and_map(draft: &DocumentDraft) -> (String, String) {
    let mut body = String::new();
    let mut map = String::new();
    let mut n = 0usize;
    if !draft.title.trim().is_empty() {
        styled_paragraph(&mut body, "Title", &draft.title);
    }
    for section in &draft.sections {
        if !section.heading.trim().is_empty() {
            styled_paragraph(&mut body, "Heading1", &section.heading);
        }
        for p in &section.paragraphs {
            claim_paragraph(&mut body, &mut map, &mut n, p);
        }
    }
    let document = format!(
        r#"{XML_DECL}<w:document xmlns:w="{W_NS}" xmlns:r="{OFFICE_REL}"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let provenance = |name: &str, value: &Option<String>| match value {
        Some(v) => {
            let v: String = v
                .chars()
                .filter(|c| attribute_safe(&c.to_string()))
                .collect();
            format!(r#" {name}="{}""#, esc(&v))
        }
        None => String::new(),
    };
    let map = format!(
        r#"{XML_DECL}<citations xmlns="{CITATIONS_NS}" version="1"{}{}>{map}</citations>"#,
        provenance("run", &draft.run),
        provenance("harness", &draft.harness),
    );
    (document, map)
}

fn styled_paragraph(out: &mut String, style: &str, text: &str) {
    let _ = write!(out, r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>"#);
    run(out, &writable(text));
    out.push_str("</w:p>");
}

/// A paragraph of spans: plain text as it is, each claim wrapped in a bookmark of its own.
fn claim_paragraph(body: &mut String, map: &mut String, n: &mut usize, p: &Paragraph) {
    body.push_str("<w:p>");
    for span in &p.spans {
        match span {
            Span::Plain(text) => run(body, &writable(text)),
            Span::Claim { text, anchor } => {
                *n += 1;
                let text = writable(text);
                let _ = write!(body, r#"<w:bookmarkStart w:id="{n}" w:name="_cc_{n}"/>"#);
                run(body, &text);
                let _ = write!(body, r#"<w:bookmarkEnd w:id="{n}"/>"#);
                let _ = write!(
                    map,
                    r#"<anchor id="{}" bookmark="_cc_{n}" text-hash="{}">"#,
                    esc(&anchor.id),
                    text_hash(&text)
                );
                for e in &anchor.evidence {
                    let _ = write!(
                        map,
                        r#"<evidence doc="{}" start="{}" end="{}" snippet-hash="{}"/>"#,
                        esc(&e.doc),
                        e.start,
                        e.end,
                        esc(&e.snippet_hash)
                    );
                }
                map.push_str("</anchor>");
            }
        }
    }
    body.push_str("</w:p>");
}

/// One run: text in `w:t`, a tab as `w:tab`, a line break as `w:br`.
fn run(out: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    out.push_str("<w:r>");
    let mut pieces = text.split(['\t', '\n']).peekable();
    let mut breaks = text.chars().filter(|c| matches!(c, '\t' | '\n'));
    while let Some(piece) = pieces.next() {
        if !piece.is_empty() {
            let _ = write!(out, r#"<w:t xml:space="preserve">{}</w:t>"#, esc(piece));
        }
        if pieces.peek().is_some() {
            match breaks.next() {
                Some('\t') => out.push_str("<w:tab/>"),
                _ => out.push_str("<w:br/>"),
            }
        }
    }
    out.push_str("</w:r>");
}

fn content_types() -> String {
    let o = |part: &str, ty: &str| format!(r#"<Override PartName="/{part}" ContentType="{ty}"/>"#);
    let ooxml = "application/vnd.openxmlformats-officedocument";
    format!(
        r#"{XML_DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{}{}{}{}{}{}</Types>"#,
        o(
            "word/document.xml",
            &format!("{ooxml}.wordprocessingml.document.main+xml")
        ),
        o(
            "word/styles.xml",
            &format!("{ooxml}.wordprocessingml.styles+xml")
        ),
        o(
            "word/settings.xml",
            &format!("{ooxml}.wordprocessingml.settings+xml")
        ),
        o(MAP_PROPS_PART, &format!("{ooxml}.customXmlProperties+xml")),
        o(
            "docProps/core.xml",
            "application/vnd.openxmlformats-package.core-properties+xml"
        ),
        o(
            "docProps/app.xml",
            &format!("{ooxml}.extended-properties+xml")
        ),
    )
}

fn rels(items: &[(&str, &str, &str)]) -> String {
    let mut out = format!(r#"{XML_DECL}<Relationships xmlns="{REL_NS}">"#);
    for (id, ty, target) in items {
        let _ = write!(
            out,
            r#"<Relationship Id="{id}" Type="{ty}" Target="{target}"/>"#
        );
    }
    out.push_str("</Relationships>");
    out
}

fn package_rels() -> String {
    rels(&[
        (
            "rId1",
            &format!("{OFFICE_REL}/officeDocument"),
            "word/document.xml",
        ),
        (
            "rId2",
            "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",
            "docProps/core.xml",
        ),
        (
            "rId3",
            &format!("{OFFICE_REL}/extended-properties"),
            "docProps/app.xml",
        ),
    ])
}

fn document_rels() -> String {
    rels(&[
        ("rId1", &format!("{OFFICE_REL}/styles"), "styles.xml"),
        ("rId2", &format!("{OFFICE_REL}/settings"), "settings.xml"),
        (
            "rId3",
            &format!("{OFFICE_REL}/customXml"),
            "../customXml/causal-companion-citations.xml",
        ),
    ])
}

fn map_rels() -> String {
    rels(&[(
        "rId1",
        &format!("{OFFICE_REL}/customXmlProps"),
        "itemProps1.xml",
    )])
}

/// The map's item properties. Its id is taken from the map's own hash, so the same draft always writes
/// the same bytes.
fn map_props(map: &str) -> String {
    let h = hex::encode_upper(Sha256::digest(map.as_bytes()));
    let guid = format!(
        "{{{}-{}-{}-{}-{}}}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    );
    format!(
        r#"{XML_DECL}<ds:datastoreItem ds:itemID="{guid}" xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml"><ds:schemaRefs><ds:schemaRef ds:uri="{CITATIONS_NS}"/></ds:schemaRefs></ds:datastoreItem>"#
    )
}

fn core_props(title: &str) -> String {
    format!(
        r#"{XML_DECL}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>{}</dc:title><dc:creator>Causal Companion</dc:creator></cp:coreProperties>"#,
        esc(&writable(title))
    )
}

fn app_props() -> String {
    format!(
        r#"{XML_DECL}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><Application>Causal Companion</Application></Properties>"#
    )
}

/// Word opens a file without compatibility settings in compatibility mode; this says "current Word".
fn settings() -> String {
    format!(
        r#"{XML_DECL}<w:settings xmlns:w="{W_NS}"><w:defaultTabStop w:val="720"/><w:characterSpacingControl w:val="doNotCompress"/><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
    )
}

/// Normal, Title and Heading 1 to 2, with British English for proofing. No template means plain styles.
fn styles() -> String {
    let heading = |id: &str, name: &str, level: u8, size: u8| {
        format!(
            r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="{level}"/></w:pPr><w:rPr><w:b/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/></w:rPr></w:style>"#
        )
    };
    format!(
        r#"{XML_DECL}<w:styles xmlns:w="{W_NS}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-GB" w:eastAsia="en-GB" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/><w:unhideWhenUsed/></w:style><w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="10"/><w:qFormat/><w:pPr><w:spacing w:after="80" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr><w:rPr><w:kern w:val="28"/><w:sz w:val="56"/><w:szCs w:val="56"/></w:rPr></w:style>{}{}</w:styles>"#,
        heading("Heading1", "heading 1", 0, 32),
        heading("Heading2", "heading 2", 1, 26),
    )
}
