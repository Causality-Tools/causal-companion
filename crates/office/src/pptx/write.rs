//! Writes a [`DeckDraft`] as a PresentationML package on the same zip and XML layer as Word.
//!
//! Citation anchors follow ADR 0058: PowerPoint has no bookmarks, so each shape holding claims carries a
//! tag (`CC_SHAPE`, in a tags part, which PowerPoint keeps through editing) naming its key, and the
//! citation map lists each claim's anchor with that key, the hash of the claim's text and its length,
//! so the claim can be found inside the shape when the deck comes back. The sources go in each slide's
//! notes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::parts::{
    TREE_START, notes_master, ns, pres_props, slide_layout, slide_master, table_styles, theme,
    view_props,
};
use crate::docx::package::{Rel, Types, XML_DECL, rels_part_for, rels_xml};
use crate::docx::write::{
    MAP_PART, MAP_RELS_PART, OFFICE_REL, Written, app_props, core_props, map_props, map_rels,
};
use crate::docx::xml::{CITATIONS_NS, attribute_safe, esc, text_hash, writable};
use crate::{DeckDraft, OfficeError, Paragraph, Span};

pub(crate) const MAIN: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
const PML: &str = "application/vnd.openxmlformats-officedocument.presentationml";
pub(crate) const SLIDE_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
pub(crate) const NOTES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
pub(crate) const TAGS_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.tags+xml";
pub(crate) const PROPS_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.customXmlProperties+xml";

/// The layout a slide uses, and the placeholders it fills, as the layout names them.
pub(crate) struct LayoutUse {
    pub(crate) part: String,
    pub(crate) title: String,
    pub(crate) body: Option<String>,
}

/// The slides written, ready to put into a package.
pub(crate) struct Built {
    /// New parts by name.
    pub(crate) parts: BTreeMap<String, Vec<u8>>,
    /// Content types for the new parts.
    pub(crate) types: Vec<(String, String)>,
    /// The slide parts, in order.
    pub(crate) slides: Vec<String>,
    /// The citation map.
    pub(crate) map: String,
}

/// Writes the deck as a `.pptx`: plain, or in a template (a `.potx`, or a `.pptx` used as one), whose
/// master, layouts and theme are used as they are and whose own slides are left out.
pub fn write_pptx(draft: &DeckDraft, template: Option<&[u8]>) -> Result<Vec<u8>, OfficeError> {
    write_pptx_reporting(draft, template).map(|w| w.bytes)
}

/// [`write_pptx`], saying which of the template's links to outside content were taken out.
pub fn write_pptx_reporting(
    draft: &DeckDraft,
    template: Option<&[u8]>,
) -> Result<Written, OfficeError> {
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
    let written = match template {
        // The template is the only file read here: a damaged part of it is the template unreadable.
        Some(t) => super::template::write_in_template(draft, t).map_err(|e| match e {
            OfficeError::Damaged { .. } => OfficeError::TemplateUnreadable,
            e => e,
        }),
        None => write_plain(draft).map(|bytes| Written {
            bytes,
            plain_styles: Vec::new(),
            stripped: Vec::new(),
        }),
    };
    written.map_err(super::in_deck_words)
}

fn write_plain(draft: &DeckDraft) -> Result<Vec<u8>, OfficeError> {
    let title = LayoutUse {
        part: "ppt/slideLayouts/slideLayout1.xml".into(),
        title: r#"<p:ph type="ctrTitle"/>"#.into(),
        body: None,
    };
    let content = LayoutUse {
        part: "ppt/slideLayouts/slideLayout2.xml".into(),
        title: r#"<p:ph type="title"/>"#.into(),
        body: Some(r#"<p:ph idx="1"/>"#.into()),
    };
    let built = build(
        draft,
        &title,
        &content,
        "ppt/notesMasters/notesMaster1.xml",
        &BTreeSet::new(),
    );
    let mut parts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut types = Types::default();
    types.defaults.push((
        "rels".into(),
        "application/vnd.openxmlformats-package.relationships+xml".into(),
    ));
    types
        .defaults
        .push(("xml".into(), "application/xml".into()));
    let mut put = |name: &str, ty: Option<String>, body: String| {
        if let Some(t) = ty {
            types.set(name, &t);
        }
        parts.insert(name.to_string(), body.into_bytes());
    };
    put(
        "_rels/.rels",
        None,
        rels_xml(&[
            Rel::new(
                "rId1",
                &format!("{OFFICE_REL}/officeDocument"),
                "ppt/presentation.xml",
            ),
            Rel::new(
                "rId2",
                "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",
                "docProps/core.xml",
            ),
            Rel::new(
                "rId3",
                &format!("{OFFICE_REL}/extended-properties"),
                "docProps/app.xml",
            ),
        ]),
    );
    put(
        "docProps/core.xml",
        Some("application/vnd.openxmlformats-package.core-properties+xml".into()),
        core_props(&draft.title),
    );
    put(
        "docProps/app.xml",
        Some("application/vnd.openxmlformats-officedocument.extended-properties+xml".into()),
        app_props(),
    );
    let mut pres_rels = vec![
        Rel::new(
            "rId1",
            &format!("{OFFICE_REL}/slideMaster"),
            "slideMasters/slideMaster1.xml",
        ),
        Rel::new(
            "rId2",
            &format!("{OFFICE_REL}/notesMaster"),
            "notesMasters/notesMaster1.xml",
        ),
        Rel::new("rId3", &format!("{OFFICE_REL}/theme"), "theme/theme1.xml"),
        Rel::new("rId4", &format!("{OFFICE_REL}/presProps"), "presProps.xml"),
        Rel::new("rId5", &format!("{OFFICE_REL}/viewProps"), "viewProps.xml"),
        Rel::new(
            "rId6",
            &format!("{OFFICE_REL}/tableStyles"),
            "tableStyles.xml",
        ),
        Rel::new(
            "rId7",
            &format!("{OFFICE_REL}/customXml"),
            "../customXml/causal-companion-citations.xml",
        ),
    ];
    let mut ids = String::new();
    for (i, slide) in built.slides.iter().enumerate() {
        let rid = format!("rIdS{}", i + 1);
        let _ = write!(ids, r#"<p:sldId id="{}" r:id="{rid}"/>"#, 256 + i);
        pres_rels.push(Rel::new(
            &rid,
            &format!("{OFFICE_REL}/slide"),
            &relative_to_ppt(slide),
        ));
    }
    let id_list = if ids.is_empty() {
        String::new()
    } else {
        format!("<p:sldIdLst>{ids}</p:sldIdLst>")
    };
    put(
        "ppt/presentation.xml",
        Some(MAIN.into()),
        format!(
            r#"{XML_DECL}<p:presentation {} saveSubsetFonts="1"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:notesMasterIdLst><p:notesMasterId r:id="rId2"/></p:notesMasterIdLst>{id_list}<p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#,
            ns()
        ),
    );
    put(
        "ppt/_rels/presentation.xml.rels",
        None,
        rels_xml(&pres_rels),
    );
    put(
        "ppt/slideMasters/slideMaster1.xml",
        Some(format!("{PML}.slideMaster+xml")),
        slide_master(),
    );
    put(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        None,
        rels_xml(&[
            Rel::new(
                "rId1",
                &format!("{OFFICE_REL}/slideLayout"),
                "../slideLayouts/slideLayout1.xml",
            ),
            Rel::new(
                "rId2",
                &format!("{OFFICE_REL}/slideLayout"),
                "../slideLayouts/slideLayout2.xml",
            ),
            Rel::new(
                "rId3",
                &format!("{OFFICE_REL}/theme"),
                "../theme/theme1.xml",
            ),
        ]),
    );
    for n in 1..=2u8 {
        put(
            &format!("ppt/slideLayouts/slideLayout{n}.xml"),
            Some(format!("{PML}.slideLayout+xml")),
            slide_layout(n),
        );
        put(
            &format!("ppt/slideLayouts/_rels/slideLayout{n}.xml.rels"),
            None,
            rels_xml(&[Rel::new(
                "rId1",
                &format!("{OFFICE_REL}/slideMaster"),
                "../slideMasters/slideMaster1.xml",
            )]),
        );
    }
    put(
        "ppt/notesMasters/notesMaster1.xml",
        Some(format!("{PML}.notesMaster+xml")),
        notes_master(),
    );
    put(
        "ppt/notesMasters/_rels/notesMaster1.xml.rels",
        None,
        rels_xml(&[Rel::new(
            "rId1",
            &format!("{OFFICE_REL}/theme"),
            "../theme/theme2.xml",
        )]),
    );
    let theme_type = "application/vnd.openxmlformats-officedocument.theme+xml".to_string();
    put(
        "ppt/theme/theme1.xml",
        Some(theme_type.clone()),
        theme("Plain"),
    );
    put(
        "ppt/theme/theme2.xml",
        Some(theme_type),
        theme("Plain notes"),
    );
    put(
        "ppt/presProps.xml",
        Some(format!("{PML}.presProps+xml")),
        pres_props(),
    );
    put(
        "ppt/viewProps.xml",
        Some(format!("{PML}.viewProps+xml")),
        view_props(),
    );
    put(
        "ppt/tableStyles.xml",
        Some(format!("{PML}.tableStyles+xml")),
        table_styles(),
    );
    put(
        "customXml/itemProps1.xml",
        Some(PROPS_TYPE.into()),
        map_props(&built.map),
    );
    put(MAP_RELS_PART, None, map_rels("itemProps1.xml"));
    put(MAP_PART, None, built.map.clone());
    for (name, body) in built.parts {
        parts.insert(name, body);
    }
    for (name, ty) in built.types {
        types.set(&name, &ty);
    }
    parts.insert("[Content_Types].xml".into(), types.xml().into_bytes());
    zip_in_order(parts)
}

/// `slides/slide1.xml` for `ppt/slides/slide1.xml`, as the presentation part names it.
fn relative_to_ppt(part: &str) -> String {
    part.strip_prefix("ppt/").unwrap_or(part).to_string()
}

/// The package with `[Content_Types].xml` first, then the rest by name.
fn zip_in_order(mut parts: BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, OfficeError> {
    let mut ordered: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(t) = parts.remove("[Content_Types].xml") {
        ordered.push(("[Content_Types].xml".into(), t));
    }
    ordered.extend(parts);
    crate::docx::package::zip_new(&ordered)
}

/// The first `prefix<n>.xml` not taken.
pub(crate) fn free_name(prefix: &str, taken: &BTreeSet<String>, used: &BTreeSet<String>) -> String {
    (1..)
        .map(|n| format!("{prefix}{n}.xml"))
        .find(|n| !taken.contains(n) && !used.contains(n))
        .unwrap_or_default()
}

/// Slides being written into a package: the new parts so far, and the names they took. `taken` names
/// parts already in the package, so new ones never collide with them.
pub(crate) struct Slides<'a> {
    pub(crate) taken: &'a BTreeSet<String>,
    pub(crate) used: BTreeSet<String>,
    pub(crate) notes_master: &'a str,
    pub(crate) out: Built,
}

impl<'a> Slides<'a> {
    pub(crate) fn new(taken: &'a BTreeSet<String>, notes_master: &'a str) -> Self {
        Self {
            taken,
            used: BTreeSet::new(),
            notes_master,
            out: Built {
                parts: BTreeMap::new(),
                types: Vec::new(),
                slides: Vec::new(),
                map: String::new(),
            },
        }
    }

    /// A part name not taken, kept as used.
    pub(crate) fn name(&mut self, prefix: &str) -> String {
        let name = free_name(prefix, self.taken, &self.used);
        self.used.insert(name.clone());
        name
    }

    /// One slide in `layout`: its title, its body in the layout's body placeholder (tagged with `tag`,
    /// the key of a shape holding claims), and its notes. Gives the slide's part.
    pub(crate) fn add(
        &mut self,
        layout: &LayoutUse,
        title: &str,
        body: Option<String>,
        tag: Option<&str>,
        notes: &[String],
    ) -> String {
        let name = self.name("ppt/slides/slide");
        let mut rels = vec![Rel::new(
            "rId1",
            &format!("{OFFICE_REL}/slideLayout"),
            &relative_link(&name, &layout.part),
        )];
        let mut shapes = shape(2, "Title 1", &layout.title, None, &paragraph_runs(title));
        if let (Some(ph), Some(body)) = (&layout.body, body) {
            let tags = tag.map(|k| {
                let tag_name = self.name("ppt/tags/tag");
                self.out
                    .parts
                    .insert(tag_name.clone(), tags_part(k).into_bytes());
                self.out.types.push((tag_name.clone(), TAGS_TYPE.into()));
                rels.push(Rel::new(
                    "rId3",
                    &format!("{OFFICE_REL}/tags"),
                    &relative_link(&name, &tag_name),
                ));
                r#"<p:custDataLst><p:tags r:id="rId3"/></p:custDataLst>"#.to_string()
            });
            shapes.push_str(&shape(
                3,
                "Content Placeholder 2",
                ph,
                tags.as_deref(),
                &body,
            ));
        }
        if !notes.is_empty() {
            let notes_name = self.name("ppt/notesSlides/notesSlide");
            rels.push(Rel::new(
                "rId2",
                &format!("{OFFICE_REL}/notesSlide"),
                &relative_link(&name, &notes_name),
            ));
            self.out
                .parts
                .insert(notes_name.clone(), notes_slide(notes).into_bytes());
            self.out.parts.insert(
                rels_part_for(&notes_name),
                notes_rels(&notes_name, self.notes_master, &name).into_bytes(),
            );
            self.out.types.push((notes_name, NOTES_TYPE.into()));
        }
        self.out.parts.insert(
            name.clone(),
            format!(
                r#"{XML_DECL}<p:sld {}><p:cSld><p:spTree>{TREE_START}{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#,
                ns()
            )
            .into_bytes(),
        );
        self.out
            .parts
            .insert(rels_part_for(&name), rels_xml(&rels).into_bytes());
        self.out.types.push((name.clone(), SLIDE_TYPE.into()));
        self.out.slides.push(name.clone());
        name
    }
}

/// A tags part naming its shape's key.
pub(crate) fn tags_part(key: &str) -> String {
    format!(
        r#"{XML_DECL}<p:tagLst {}><p:tag name="CC_SHAPE" val="{}"/></p:tagLst>"#,
        ns(),
        esc(key)
    )
}

/// A notes page holding these lines, a paragraph each.
pub(crate) fn notes_slide(lines: &[String]) -> String {
    let paras: String = lines
        .iter()
        .map(|n| paragraph(&[Span::Plain(n.clone())]))
        .collect();
    format!(
        r#"{XML_DECL}<p:notes {}><p:cSld><p:spTree>{TREE_START}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#,
        ns(),
        notes_body(&paras)
    )
}

/// A notes page's body placeholder holding `paragraphs`.
pub(crate) fn notes_body(paragraphs: &str) -> String {
    shape(
        2,
        "Notes Placeholder 1",
        r#"<p:ph type="body" idx="1"/>"#,
        None,
        paragraphs,
    )
}

/// A notes page's relationships: its notes master and its slide.
pub(crate) fn notes_rels(notes: &str, notes_master: &str, slide: &str) -> String {
    rels_xml(&[
        Rel::new(
            "rId1",
            &format!("{OFFICE_REL}/notesMaster"),
            &relative_link(notes, notes_master),
        ),
        Rel::new(
            "rId2",
            &format!("{OFFICE_REL}/slide"),
            &relative_link(notes, slide),
        ),
    ])
}

/// The claims in a shape's paragraphs: their entries for the citation map under the shape's key, and
/// a line for the notes naming each claim's sources.
pub(crate) fn claims(paragraphs: &[Paragraph], key: &str) -> (String, Vec<String>) {
    let (mut map, mut sources) = (String::new(), Vec::new());
    for span in paragraphs.iter().flat_map(|p| &p.spans) {
        if let Span::Claim { text, anchor } = span {
            let text = writable(text);
            let claim = text.trim();
            let _ = write!(
                map,
                r#"<anchor id="{}" shape="{}" text-hash="{}" length="{}">"#,
                esc(&anchor.id),
                esc(key),
                text_hash(claim),
                claim.chars().count()
            );
            let mut spans = Vec::new();
            for e in &anchor.evidence {
                let _ = write!(
                    map,
                    r#"<evidence doc="{}" start="{}" end="{}" snippet-hash="{}"/>"#,
                    esc(&e.doc),
                    e.start,
                    e.end,
                    esc(&e.snippet_hash)
                );
                spans.push(source_words(e));
            }
            map.push_str("</anchor>");
            sources.push(format!("{claim} ({})", spans.join("; ")));
        }
    }
    (map, sources)
}

/// `notes.docx, characters 10 to 40`, as the notes name a source.
pub(crate) fn source_words(e: &crate::EvidenceRef) -> String {
    format!("{}, characters {} to {}", e.doc, e.start, e.end)
}

/// The deck's slides, notes and tags, and the citation map. `taken` names parts already in the
/// package, so new ones never collide with them.
pub(crate) fn build(
    draft: &DeckDraft,
    title_layout: &LayoutUse,
    content_layout: &LayoutUse,
    notes_master: &str,
    taken: &BTreeSet<String>,
) -> Built {
    let mut slides = Slides::new(taken, notes_master);
    let mut map = String::new();
    let mut key = 0usize;
    if !draft.title.trim().is_empty() {
        slides.add(title_layout, &draft.title, None, None, &[]);
    }
    for s in &draft.slides {
        let mut notes: Vec<String> = s
            .notes
            .iter()
            .flat_map(|n| n.lines())
            .map(str::to_string)
            .collect();
        let has_claims = s.bullets.iter().any(|b| b.anchors().next().is_some());
        let tag = has_claims.then(|| {
            key += 1;
            key.to_string()
        });
        let (entries, sources) = claims(&s.bullets, tag.as_deref().unwrap_or("0"));
        map.push_str(&entries);
        if !sources.is_empty() {
            notes.push("Sources:".into());
            notes.extend(sources);
        }
        slides.add(
            content_layout,
            &s.title,
            Some(body_paragraphs(&s.bullets)),
            tag.as_deref(),
            &notes,
        );
    }
    let mut out = slides.out;
    out.map = citations(&map, &draft.run, &draft.harness);
    out
}

/// A body's paragraphs, one for each bullet; an empty one when there are none.
pub(crate) fn body_paragraphs(bullets: &[Paragraph]) -> String {
    let body: String = bullets.iter().map(|b| paragraph(&b.spans)).collect();
    if body.is_empty() {
        "<a:p/>".to_string()
    } else {
        body
    }
}

/// The citation map: its anchors, with the run and the harness's hash that wrote them.
pub(crate) fn citations(anchors: &str, run: &Option<String>, harness: &Option<String>) -> String {
    let provenance = |name: &str, value: &Option<String>| {
        value.as_ref().map_or(String::new(), |v| {
            let v: String = v
                .chars()
                .filter(|c| attribute_safe(&c.to_string()))
                .collect();
            format!(r#" {name}="{}""#, esc(&v))
        })
    };
    format!(
        r#"{XML_DECL}<citations xmlns="{CITATIONS_NS}" version="1"{}{}>{anchors}</citations>"#,
        provenance("run", run),
        provenance("harness", harness)
    )
}

/// A target for `to` from the part `from`, both full part names.
pub(crate) fn relative_link(from: &str, to: &str) -> String {
    let from_dir: Vec<&str> = from.split('/').collect();
    let to_parts: Vec<&str> = to.split('/').collect();
    let common = from_dir[..from_dir.len() - 1]
        .iter()
        .zip(&to_parts)
        .take_while(|(a, b)| a == b)
        .count();
    let ups = from_dir.len() - 1 - common;
    format!("{}{}", "../".repeat(ups), to_parts[common..].join("/"))
}

/// A slide's shape filling a layout placeholder; its text box holds `paragraphs`.
fn shape(id: u32, name: &str, ph: &str, extra: Option<&str>, paragraphs: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr>{ph}{}</p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{paragraphs}</p:txBody></p:sp>"#,
        extra.unwrap_or("")
    )
}

fn paragraph_runs(text: &str) -> String {
    paragraph(&[Span::Plain(text.to_string())])
}

/// One `a:p` of spans: text in runs, a line break as `a:br`.
fn paragraph(spans: &[Span]) -> String {
    let mut out = String::from("<a:p>");
    for span in spans {
        let text = match span {
            Span::Plain(t) | Span::Claim { text: t, .. } | Span::Styled { text: t, .. } => {
                writable(t)
            }
        };
        let mut lines = text.split('\n').peekable();
        while let Some(line) = lines.next() {
            if !line.is_empty() {
                let _ = write!(
                    out,
                    r#"<a:r><a:rPr lang="en-GB" dirty="0"/><a:t>{}</a:t></a:r>"#,
                    esc(line)
                );
            }
            if lines.peek().is_some() {
                out.push_str(r#"<a:br><a:rPr lang="en-GB"/></a:br>"#);
            }
        }
    }
    out.push_str("</a:p>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_between_parts_are_relative_to_the_source_folder() {
        assert_eq!(
            relative_link("ppt/slides/slide1.xml", "ppt/slideLayouts/slideLayout2.xml"),
            "../slideLayouts/slideLayout2.xml"
        );
        assert_eq!(
            relative_link("ppt/slides/slide1.xml", "ppt/slides/slide2.xml"),
            "slide2.xml"
        );
    }
}
