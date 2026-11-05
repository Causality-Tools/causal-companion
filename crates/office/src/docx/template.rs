//! Writing a draft in a template: a `.dotx`, or a `.docx` used as one.
//!
//! The template's package is kept as it is (styles, theme, numbering, settings, fonts, headers and
//! footers are copied byte for byte) and only what a new document needs is changed: the body is the
//! draft's, ending with the template's own page set-up; a `.dotx`'s main content type becomes a
//! document's; the citation map is added; the title goes into the core properties. Title and Heading 1
//! are the template's own styles, found by Word's style name because ids differ by language. A style the
//! template lacks is added as the plain one, and reported.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Cursor;

use quick_xml::NsReader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::package::{
    Rel, Types, fresh_id, parse_rels, rebuild, relative, rels_part_for, rels_xml, resolve,
};
use super::read::{attributes, in_ns, part};
use super::write::{
    MAP_PART, MAP_RELS_PART, OFFICE_REL, PLAIN_SECTION, StyleIds, Written, body_and_map,
    core_props, map_props, map_rels, plain_style,
};
use super::xml::{CITATIONS_NS, W_NS};
use crate::{DocumentDraft, OfficeError};

const MAIN_DOCUMENT: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const MAIN_TEMPLATE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml";
const PROPS_TYPE: &str = "application/vnd.openxmlformats-officedocument.customXmlProperties+xml";
const STYLES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml";

pub(crate) fn write_in_template(
    draft: &DocumentDraft,
    template: &[u8],
) -> Result<Written, OfficeError> {
    let unreadable = |_| OfficeError::TemplateUnreadable;
    let mut zip =
        ZipArchive::new(Cursor::new(template)).map_err(|_| OfficeError::TemplateUnreadable)?;
    let names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.into_owned())
        .collect();
    if names
        .iter()
        .any(|n| n.to_lowercase().ends_with("vbaproject.bin"))
    {
        return Err(OfficeError::TemplateHasMacros);
    }
    let text = |zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str| {
        part(zip, name)
            .map_err(|_| OfficeError::TemplateUnreadable)?
            .ok_or(OfficeError::TemplateUnreadable)
    };

    let mut types = Types::parse(&text(&mut zip, "[Content_Types].xml")?).map_err(unreadable)?;
    let package_rels = parse_rels(&text(&mut zip, "_rels/.rels")?).map_err(unreadable)?;
    let main = package_rels
        .iter()
        .find(|r| r.ty.ends_with("/relationships/officeDocument"))
        .map(|r| resolve("", &r.target))
        .map(|p| p.trim_start_matches('/').to_string())
        .ok_or(OfficeError::TemplateUnreadable)?;
    match types.of(&main) {
        Some(t) if t.to_lowercase().contains("macroenabled") => {
            return Err(OfficeError::TemplateHasMacros);
        }
        Some(MAIN_DOCUMENT) => {}
        Some(MAIN_TEMPLATE) => types.set(&main, MAIN_DOCUMENT),
        _ => return Err(OfficeError::TemplateUnreadable),
    }
    let document = text(&mut zip, &main)?;
    let doc_rels_name = rels_part_for(&main);
    let mut doc_rels =
        match part(&mut zip, &doc_rels_name).map_err(|_| OfficeError::TemplateUnreadable)? {
            Some(x) => parse_rels(&x).map_err(unreadable)?,
            None => Vec::new(),
        };
    let mut changed: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut removed: BTreeSet<String> = BTreeSet::new();

    // Styles: the template's own, found by name; a missing one added as the plain style.
    let mut plain_styles = Vec::new();
    let styles_name = doc_rels
        .iter()
        .find(|r| r.ty.ends_with("/relationships/styles"))
        .map(|r| resolve(&main, &r.target));
    let ids = match styles_name {
        Some(name) => {
            let styles = text(&mut zip, &name)?;
            let (ids, edited) = template_styles(&styles, &mut plain_styles).map_err(unreadable)?;
            if let Some(edited) = edited {
                changed.insert(name, edited.into_bytes());
            }
            ids
        }
        None => {
            let name = resolve(&main, "styles.xml");
            let styles = format!(
                r#"{}<w:styles xmlns:w="{W_NS}">{}{}</w:styles>"#,
                super::package::XML_DECL,
                plain_style("Title", "Title", None),
                plain_style("heading 1", "Heading1", None)
            );
            let id = fresh_id(&doc_rels);
            doc_rels.push(Rel::new(&id, &format!("{OFFICE_REL}/styles"), "styles.xml"));
            types.set(&name, STYLES_TYPE);
            changed.insert(name, styles.into_bytes());
            plain_styles.extend(["Title".to_string(), "heading 1".to_string()]);
            StyleIds {
                title: "Title".into(),
                heading: "Heading1".into(),
            }
        }
    };

    // An older citation map (a document the app wrote, used as a template) goes, with its parts.
    for name in names
        .iter()
        .filter(|n| n.starts_with("customXml/") && n.ends_with(".xml") && !n.contains("/_rels/"))
    {
        let Some(x) = part(&mut zip, name).map_err(|_| OfficeError::TemplateUnreadable)? else {
            continue;
        };
        if !root_in(&x, CITATIONS_NS) {
            continue;
        }
        let rels_name = rels_part_for(name);
        if let Some(r) = part(&mut zip, &rels_name).map_err(|_| OfficeError::TemplateUnreadable)? {
            for rel in parse_rels(&r).map_err(unreadable)? {
                removed.insert(resolve(name, &rel.target));
            }
        }
        removed.insert(rels_name);
        removed.insert(name.clone());
    }
    doc_rels.retain(|r| r.mode.is_some() || !removed.contains(&resolve(&main, &r.target)));
    types.overrides.retain(|(p, _)| !removed.contains(p));

    // The new body, the map and its parts.
    let (body, map) = body_and_map(draft, &ids);
    let document = with_body(&document, &body).map_err(unreadable)?;
    let props_name = (1..)
        .map(|n| format!("customXml/itemProps{n}.xml"))
        .find(|p| !names.contains(p) || removed.contains(p))
        .unwrap_or_default();
    let props_target = props_name.trim_start_matches("customXml/").to_string();
    let id = fresh_id(&doc_rels);
    doc_rels.push(Rel::new(
        &id,
        &format!("{OFFICE_REL}/customXml"),
        &relative(&main, MAP_PART),
    ));
    types.set(&props_name, PROPS_TYPE);
    changed.insert(props_name.clone(), map_props(&map).into_bytes());
    changed.insert(MAP_RELS_PART.into(), map_rels(&props_target).into_bytes());
    changed.insert(MAP_PART.into(), map.into_bytes());
    for p in [
        &props_name,
        &MAP_PART.to_string(),
        &MAP_RELS_PART.to_string(),
    ] {
        removed.remove(p);
    }
    if let Some(core) = package_rels
        .iter()
        .find(|r| r.ty.ends_with("/metadata/core-properties"))
    {
        changed.insert(
            resolve("", &core.target),
            core_props(&draft.title).into_bytes(),
        );
    }
    changed.insert(main, document.into_bytes());
    changed.insert(doc_rels_name, rels_xml(&doc_rels).into_bytes());
    changed.insert("[Content_Types].xml".into(), types.xml().into_bytes());
    let bytes = rebuild(&mut zip, &changed, &removed)?;
    Ok(Written {
        bytes,
        plain_styles,
    })
}

/// The ids of the template's Title and Heading 1 styles, and the styles part with any missing one added.
fn template_styles(
    styles: &str,
    plain: &mut Vec<String>,
) -> Result<(StyleIds, Option<String>), ()> {
    let mut by_name: HashMap<String, String> = HashMap::new();
    let mut ids: BTreeSet<String> = BTreeSet::new();
    let mut default_paragraph: Option<String> = None;
    let mut current: Option<String> = None;
    let mut root_end = None;
    let mut reader = NsReader::from_str(styles);
    let mut depth = 0usize;
    loop {
        let before = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        let (is_w, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, W_NS), e),
            Err(_) => return Err(()),
        };
        match &event {
            Event::Start(e) | Event::Empty(e) if is_w => {
                let local = e.local_name().into_inner();
                if depth == 0 && e.name().into_inner() != "w:styles" {
                    return Err(());
                }
                let a = attributes(e)?;
                if local == "style" {
                    let id = a.get("styleId").cloned();
                    if let Some(id) = &id {
                        ids.insert(id.clone());
                    }
                    let paragraph = a.get("type").map(String::as_str) == Some("paragraph");
                    if paragraph && a.get("default").is_some_and(|d| d == "1" || d == "true") {
                        default_paragraph = id.clone();
                    }
                    current = if paragraph { id } else { None };
                } else if local == "name"
                    && let (Some(id), Some(name)) = (&current, a.get("val"))
                {
                    by_name
                        .entry(name.to_lowercase())
                        .or_insert_with(|| id.clone());
                }
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::Start(_) => depth += 1,
            Event::End(e) => {
                depth = depth.saturating_sub(1);
                if is_w && e.local_name().into_inner() == "style" {
                    current = None;
                }
                if depth == 0 {
                    root_end = Some(before);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let root_end = root_end.ok_or(())?;
    let mut added = String::new();
    let mut pick = |name: &str, fallback_id: &str| -> String {
        match by_name.get(&name.to_lowercase()) {
            Some(id) => id.clone(),
            None => {
                let id = (0..)
                    .map(|n| {
                        if n == 0 {
                            fallback_id.to_string()
                        } else {
                            format!("{fallback_id}{n}")
                        }
                    })
                    .find(|id| !ids.contains(id))
                    .unwrap_or_default();
                added.push_str(&plain_style(name, &id, default_paragraph.as_deref()));
                plain.push(name.to_string());
                id
            }
        }
    };
    let title = pick("Title", "CcTitle");
    let heading = pick("heading 1", "CcHeading1");
    let edited = (!added.is_empty())
        .then(|| format!("{}{added}{}", &styles[..root_end], &styles[root_end..]));
    Ok((StyleIds { title, heading }, edited))
}

/// The document with its body's content replaced by `body`, ending with the template's last section
/// properties (its page set-up, headers and footers), or plain A4 when it has none.
fn with_body(document: &str, body: &str) -> Result<String, ()> {
    let mut reader = NsReader::from_str(document);
    let mut depth = 0usize;
    let (mut open, mut close) = (None, None);
    let mut section: Option<(usize, usize)> = None;
    let mut section_start = None;
    loop {
        let before = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        let (is_w, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, W_NS), e),
            Err(_) => return Err(()),
        };
        let after = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        match &event {
            Event::Start(e) => {
                let local = e.local_name().into_inner();
                if is_w && depth == 1 && local == "body" {
                    if e.name().into_inner() != "w:body" {
                        return Err(());
                    }
                    open = Some(after);
                } else if is_w && depth == 2 && local == "sectPr" && open.is_some() {
                    section_start = Some(before);
                }
                depth += 1;
            }
            Event::Empty(e) => {
                let local = e.local_name().into_inner();
                if is_w && depth == 1 && local == "body" {
                    // `<w:body/>`: nothing to keep.
                    return Ok(format!(
                        "{}<w:body>{body}{PLAIN_SECTION}</w:body>{}",
                        &document[..before],
                        &document[after..]
                    ));
                }
                if is_w && depth == 2 && local == "sectPr" && open.is_some() {
                    section = Some((before, after));
                }
            }
            Event::End(e) => {
                depth = depth.saturating_sub(1);
                let local = e.local_name().into_inner();
                if is_w && depth == 2 && local == "sectPr" {
                    if let Some(s) = section_start.take() {
                        section = Some((s, after));
                    }
                } else if is_w && depth == 1 && local == "body" {
                    close = Some(before);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let (open, close) = (open.ok_or(())?, close.ok_or(())?);
    let section = section.map_or(PLAIN_SECTION, |(s, e)| &document[s..e]);
    Ok(format!(
        "{}{body}{section}{}",
        &document[..open],
        &document[close..]
    ))
}

/// Whether the part's root element is in this namespace.
fn root_in(xml: &str, ns: &str) -> bool {
    let mut reader = NsReader::from_str(xml);
    loop {
        match reader.read_resolved_event() {
            Ok((n, Event::Start(_) | Event::Empty(_))) => return in_ns(&n, ns),
            Ok((_, Event::Eof)) | Err(_) => return false,
            Ok(_) => {}
        }
    }
}
