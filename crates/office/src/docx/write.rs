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
pub(crate) const MAP_RELS_PART: &str = "customXml/_rels/causal-companion-citations.xml.rels";

const XML_DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const OFFICE_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// What writing a document or deck did: the file; which of the template's styles were missing, so the
/// plain style stood in for them (by Word's own style name, such as `heading 1`); and which of the
/// template's links to outside content were taken out (`attachedTemplate: https://…`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub bytes: Vec<u8>,
    pub plain_styles: Vec<String>,
    pub stripped: Vec<String>,
}

/// Writes the draft as a `.docx`: with plain styles, or in a template (a `.dotx`, or a `.docx` used as
/// one), whose styles, theme, numbering, settings, headers, footers and page set-up are kept.
pub fn write_docx(draft: &DocumentDraft, template: Option<&[u8]>) -> Result<Vec<u8>, OfficeError> {
    write_docx_reporting(draft, template).map(|w| w.bytes)
}

/// [`write_docx`], saying which template styles were missing and stood in for by plain ones.
pub fn write_docx_reporting(
    draft: &DocumentDraft,
    template: Option<&[u8]>,
) -> Result<Written, OfficeError> {
    check(draft)?;
    match template {
        Some(t) => super::template::write_in_template(draft, t),
        None => write_plain(draft).map(|bytes| Written {
            bytes,
            plain_styles: Vec::new(),
            stripped: Vec::new(),
        }),
    }
}

/// The draft can be written: valid anchors, and nothing in an attribute that would not read back.
fn check(draft: &DocumentDraft) -> Result<(), OfficeError> {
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
    Ok(())
}

fn write_plain(draft: &DocumentDraft) -> Result<Vec<u8>, OfficeError> {
    let (body, map) = body_and_map(draft, &StyleIds::plain());
    let document = format!(
        r#"{XML_DECL}<w:document xmlns:w="{W_NS}" xmlns:r="{OFFICE_REL}"><w:body>{body}{PLAIN_SECTION}</w:body></w:document>"#
    );
    // A draft with no claim, an unchecked kind's (S204), carries no citation map at all.
    let mapped = draft.anchors().next().is_some();
    let mut parts: Vec<(&str, String)> = vec![
        ("[Content_Types].xml", content_types(mapped)),
        ("_rels/.rels", package_rels()),
        ("docProps/core.xml", core_props(&draft.title)),
        ("docProps/app.xml", app_props()),
        ("word/document.xml", document),
        ("word/styles.xml", styles()),
        ("word/settings.xml", settings()),
        ("word/_rels/document.xml.rels", document_rels(mapped)),
    ];
    if mapped {
        parts.extend([
            (MAP_PROPS_PART, map_props(&map)),
            (MAP_RELS_PART, map_rels("itemProps1.xml")),
            (MAP_PART, map),
        ]);
    }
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

/// The style ids the body uses for the title and the section headings.
pub(crate) struct StyleIds {
    pub(crate) title: String,
    pub(crate) heading: String,
}

impl StyleIds {
    fn plain() -> Self {
        Self {
            title: "Title".into(),
            heading: "Heading1".into(),
        }
    }
}

/// A4 with 2.54 cm margins: the page when there is no template.
pub(crate) const PLAIN_SECTION: &str = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>"#;

/// The body's paragraphs and the citation map, written together so bookmark numbers and hashes agree.
pub(crate) fn body_and_map(draft: &DocumentDraft, styles: &StyleIds) -> (String, String) {
    let mut body = String::new();
    let mut map = String::new();
    let mut n = 0usize;
    if !draft.title.trim().is_empty() {
        styled_paragraph(&mut body, &styles.title, &draft.title);
    }
    for section in &draft.sections {
        if !section.heading.trim().is_empty() {
            styled_paragraph(&mut body, &styles.heading, &section.heading);
        }
        for p in &section.paragraphs {
            claim_paragraph(&mut body, &mut map, &mut n, p);
        }
    }
    // A body always has a paragraph, as Word writes it: with none an editor has nowhere to put the cursor.
    if body.is_empty() {
        body.push_str("<w:p/>");
    }
    (body, citations_part(&map, &draft.run, &draft.harness))
}

/// The citation map's part around its anchors, with the run and the harness that wrote them.
pub(crate) fn citations_part(
    anchors: &str,
    run: &Option<String>,
    harness: &Option<String>,
) -> String {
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
    format!(
        r#"{XML_DECL}<citations xmlns="{CITATIONS_NS}" version="1"{}{}>{anchors}</citations>"#,
        provenance("run", run),
        provenance("harness", harness),
    )
}

fn styled_paragraph(out: &mut String, style: &str, text: &str) {
    let _ = write!(
        out,
        r#"<w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr>"#,
        esc(style)
    );
    run(out, &writable(text));
    out.push_str("</w:p>");
}

/// A paragraph of spans: plain text as it is, each claim wrapped in a bookmark of its own.
fn claim_paragraph(body: &mut String, map: &mut String, n: &mut usize, p: &Paragraph) {
    body.push_str("<w:p>");
    for span in &p.spans {
        match span {
            Span::Plain(text) => run(body, &writable(text)),
            Span::Styled { text, bold, italic } => {
                styled_run(body, &writable(text), *bold, *italic)
            }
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
pub(crate) fn run(out: &mut String, text: &str) {
    styled_run(out, text, false, false);
}

/// A run in bold, in italic or in both (S264): Word's own `w:b` and `w:i`, in the order its schema asks.
pub(crate) fn styled_run(out: &mut String, text: &str, bold: bool, italic: bool) {
    if text.is_empty() {
        return;
    }
    out.push_str("<w:r>");
    if bold || italic {
        out.push_str("<w:rPr>");
        if bold {
            out.push_str("<w:b/>");
        }
        if italic {
            out.push_str("<w:i/>");
        }
        out.push_str("</w:rPr>");
    }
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

fn content_types(mapped: bool) -> String {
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
        if mapped {
            o(MAP_PROPS_PART, &format!("{ooxml}.customXmlProperties+xml"))
        } else {
            String::new()
        },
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

fn document_rels(mapped: bool) -> String {
    let custom = format!("{OFFICE_REL}/customXml");
    let mut items = vec![
        ("rId1", format!("{OFFICE_REL}/styles"), "styles.xml"),
        ("rId2", format!("{OFFICE_REL}/settings"), "settings.xml"),
    ];
    if mapped {
        items.push((
            "rId3",
            custom,
            "../customXml/causal-companion-citations.xml",
        ));
    }
    let items: Vec<(&str, &str, &str)> =
        items.iter().map(|(a, b, c)| (*a, b.as_str(), *c)).collect();
    rels(&items)
}

pub(crate) fn map_rels(props_target: &str) -> String {
    rels(&[(
        "rId1",
        &format!("{OFFICE_REL}/customXmlProps"),
        props_target,
    )])
}

/// The map's item properties. Its id is taken from the map's own hash, so the same draft always writes
/// the same bytes.
pub(crate) fn map_props(map: &str) -> String {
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

pub(crate) fn core_props(title: &str) -> String {
    format!(
        r#"{XML_DECL}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>{}</dc:title><dc:creator>Causal Companion</dc:creator></cp:coreProperties>"#,
        esc(&writable(title))
    )
}

pub(crate) fn app_props() -> String {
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
    format!(
        r#"{XML_DECL}<w:styles xmlns:w="{W_NS}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-GB" w:eastAsia="en-GB" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/><w:unhideWhenUsed/></w:style>{}{}{}</w:styles>"#,
        plain_style("Title", "Title", Some("Normal")),
        plain_style("heading 1", "Heading1", Some("Normal")),
        plain_style("heading 2", "Heading2", Some("Normal")),
    )
}

/// One plain paragraph style, by Word's name (`Title`, `heading 1`, `heading 2`), under the id given.
/// In a template it is based on the template's default paragraph style, so its fonts carry through.
pub(crate) fn plain_style(name: &str, id: &str, based_on: Option<&str>) -> String {
    let based = based_on.map_or(String::new(), |b| {
        format!(
            r#"<w:basedOn w:val="{}"/><w:next w:val="{}"/>"#,
            esc(b),
            esc(b)
        )
    });
    let (level, size, priority) = match name {
        "heading 1" => (Some(0), 32, 9),
        "heading 2" => (Some(1), 26, 9),
        _ => (None, 56, 10),
    };
    let ppr = match level {
        Some(l) => format!(
            r#"<w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="{l}"/></w:pPr><w:rPr><w:b/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/></w:rPr>"#
        ),
        None => format!(
            r#"<w:pPr><w:spacing w:after="80" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr><w:rPr><w:kern w:val="28"/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/></w:rPr>"#
        ),
    };
    format!(
        r#"<w:style w:type="paragraph" w:styleId="{}"><w:name w:val="{}"/>{based}<w:uiPriority w:val="{priority}"/><w:qFormat/>{ppr}</w:style>"#,
        esc(id),
        esc(name)
    )
}
