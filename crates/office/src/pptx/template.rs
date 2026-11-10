//! Writing a deck in a template: a `.potx`, or a `.pptx` used as one.
//!
//! The template's master, layouts, theme and everything else they use are kept byte for byte. Its own
//! slides are left out, with every part only they used (their notes, pictures, charts). The deck's
//! slides use the template's Title Slide and Title and Content layouts, found by layout type, which
//! does not change with the language, then by name; and they fill the placeholders those layouts have.

use std::collections::BTreeSet;
use std::io::Cursor;

use quick_xml::NsReader;
use quick_xml::events::Event;
use quick_xml::name::QName;
use zip::ZipArchive;

use super::parts::{P, R, notes_master, theme};
use super::write::{LayoutUse, MAIN, PROPS_TYPE, build, free_name, relative_link};
use crate::docx::package::{
    Changed, Rel, Types, describe, external_allowed, fresh_id, parse_rels, rebuild,
    refuse_active_content, rels_part_for, rels_xml, resolve, stale_maps, strip_external,
};
use crate::docx::read::{attributes, in_ns, part};
use crate::docx::write::{
    MAP_PART, MAP_RELS_PART, OFFICE_REL, Written, core_props, map_props, map_rels,
};
use crate::{DeckDraft, OfficeError};

const TEMPLATE_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml";

/// A layout of the template: its part, type, name and the placeholders it offers.
struct Layout {
    part: String,
    ty: Option<String>,
    name: Option<String>,
    title: Option<String>,
    body: Option<String>,
}

pub(crate) fn write_in_template(
    draft: &DeckDraft,
    template: &[u8],
) -> Result<Written, OfficeError> {
    let bad = |_| OfficeError::TemplateUnreadable;
    let mut zip =
        ZipArchive::new(Cursor::new(template)).map_err(|_| OfficeError::TemplateUnreadable)?;
    let names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.into_owned())
        .collect();
    let text = |zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str| {
        part(zip, name)
            .map_err(|_| OfficeError::TemplateUnreadable)?
            .ok_or(OfficeError::TemplateUnreadable)
    };
    let mut types = Types::parse(&text(&mut zip, "[Content_Types].xml")?).map_err(bad)?;
    refuse_active_content(&names, &types)?;
    let package_rels = parse_rels(&text(&mut zip, "_rels/.rels")?).map_err(bad)?;
    let main = package_rels
        .iter()
        .find(|r| r.ty.ends_with("/relationships/officeDocument"))
        .map(|r| resolve("", &r.target))
        .ok_or(OfficeError::TemplateUnreadable)?;
    match types.of(&main) {
        Some(t) if t.to_lowercase().contains("macroenabled") => {
            return Err(OfficeError::TemplateHasMacros);
        }
        Some(MAIN) => {}
        Some(TEMPLATE_MAIN) => types.set(&main, MAIN),
        _ => return Err(OfficeError::TemplateUnreadable),
    }
    let presentation = text(&mut zip, &main)?;
    let pres_rels_name = rels_part_for(&main);
    let mut pres_rels = parse_rels(&text(&mut zip, &pres_rels_name)?).map_err(bad)?;

    // The master's layouts, and the two the deck uses.
    let (title_use, content_use) = deck_layouts(&mut zip, &main, &pres_rels).map_err(bad)?;

    // The template's own slides go, with every part only they used, and any older citation map.
    let mut removed: BTreeSet<String> = pres_rels
        .iter()
        .filter(|r| r.ty.ends_with("/relationships/slide"))
        .map(|r| resolve(&main, &r.target))
        .collect();
    removed.extend(stale_maps(&mut zip, &names).map_err(|_| OfficeError::TemplateUnreadable)?);
    collect_unused(&mut zip, &names, &mut removed)?;
    pres_rels.retain(|r| r.mode.is_some() || !removed.contains(&resolve(&main, &r.target)));
    // Links that fetch content from elsewhere go, from the presentation and every other part kept.
    let mut stripped: Vec<String> = pres_rels
        .iter()
        .filter(|r| !external_allowed(r))
        .map(describe)
        .collect();
    pres_rels.retain(external_allowed);
    types.overrides.retain(|(p, _)| !removed.contains(p));
    let (mut changed, more) =
        strip_external(&mut zip, &names, &removed, &[pres_rels_name.as_str()])?;
    stripped.extend(more);
    let taken: BTreeSet<String> = names
        .iter()
        .filter(|n| !removed.contains(*n))
        .cloned()
        .collect();

    // A notes master: the template's, or a plain one with its own theme.
    let (notes_master_part, notes_master_id) =
        notes_master_for(&mut pres_rels, &main, &taken, &mut changed, &mut types);
    let mut taken_now = taken.clone();
    taken_now.extend(changed.keys().cloned());
    let built = build(
        draft,
        &title_use,
        &content_use,
        &notes_master_part,
        &taken_now,
    );

    let mut ids = Vec::new();
    for (id, slide) in (256u64..).zip(&built.slides) {
        let rid = fresh_id(&pres_rels);
        pres_rels.push(Rel::new(
            &rid,
            &format!("{OFFICE_REL}/slide"),
            &relative_link(&main, slide),
        ));
        ids.push(SlideId::New(id, rid));
    }
    let presentation = with_slides(&presentation, &ids, notes_master_id.as_deref()).map_err(bad)?;

    // The citation map.
    let props = free_name("customXml/itemProps", &taken_now, &BTreeSet::new());
    let id = fresh_id(&pres_rels);
    pres_rels.push(Rel::new(
        &id,
        &format!("{OFFICE_REL}/customXml"),
        &relative_link(&main, MAP_PART),
    ));
    types.set(&props, PROPS_TYPE);
    changed.insert(props.clone(), map_props(&built.map).into_bytes());
    changed.insert(
        MAP_RELS_PART.into(),
        map_rels(props.trim_start_matches("customXml/")).into_bytes(),
    );
    changed.insert(MAP_PART.into(), built.map.into_bytes());
    for (name, ty) in &built.types {
        types.set(name, ty);
    }
    changed.extend(built.parts);
    if let Some(core) = package_rels
        .iter()
        .find(|r| r.ty.ends_with("/metadata/core-properties"))
    {
        changed.insert(
            resolve("", &core.target),
            core_props(&draft.title).into_bytes(),
        );
    }
    for name in changed.keys() {
        removed.remove(name);
    }
    changed.insert(main, presentation.into_bytes());
    changed.insert(pres_rels_name, rels_xml(&pres_rels).into_bytes());
    changed.insert("[Content_Types].xml".into(), types.xml().into_bytes());
    let bytes = rebuild(&mut zip, &changed, &removed)?;
    Ok(Written {
        bytes,
        plain_styles: Vec::new(),
        stripped,
    })
}

/// The two layouts new slides use, from the deck's first master: its Title Slide and its Title and
/// Content, found by layout type, which does not change with the language, then by name.
pub(crate) fn deck_layouts(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    main: &str,
    pres_rels: &[Rel],
) -> Result<(LayoutUse, LayoutUse), ()> {
    let mut text = |name: &str| part(zip, name).map_err(|_| ())?.ok_or(());
    let master = pres_rels
        .iter()
        .find(|r| r.ty.ends_with("/relationships/slideMaster"))
        .map(|r| resolve(main, &r.target))
        .ok_or(())?;
    let master_rels = parse_rels(&text(&rels_part_for(&master))?)?;
    let mut layouts = Vec::new();
    for r in master_rels
        .iter()
        .filter(|r| r.ty.ends_with("/relationships/slideLayout"))
    {
        let name = resolve(&master, &r.target);
        let xml = text(&name)?;
        layouts.push(layout(&name, &xml)?);
    }
    let pick = |ty: &str, name: &str| {
        layouts
            .iter()
            .find(|l| l.ty.as_deref() == Some(ty))
            .or_else(|| layouts.iter().find(|l| l.name.as_deref() == Some(name)))
    };
    let content = pick("obj", "Title and Content")
        .or_else(|| pick("tx", "Title and Text"))
        .or_else(|| {
            layouts
                .iter()
                .find(|l| l.title.is_some() && l.body.is_some())
        })
        .ok_or(())?;
    let title = pick("title", "Title Slide").unwrap_or(content);
    Ok((
        LayoutUse {
            part: title.part.clone(),
            title: title.title.clone().ok_or(())?,
            body: None,
        },
        LayoutUse {
            part: content.part.clone(),
            title: content.title.clone().ok_or(())?,
            body: content.body.clone(),
        },
    ))
}

/// The deck's notes master, or a plain one with its own theme, written into `changed` and entered in
/// the presentation's relationships; with the new relationship's id when one was added.
pub(crate) fn notes_master_for(
    pres_rels: &mut Vec<Rel>,
    main: &str,
    taken: &BTreeSet<String>,
    changed: &mut Changed,
    types: &mut Types,
) -> (String, Option<String>) {
    if let Some(r) = pres_rels
        .iter()
        .find(|r| r.ty.ends_with("/relationships/notesMaster"))
    {
        return (resolve(main, &r.target), None);
    }
    let nm = free_name("ppt/notesMasters/notesMaster", taken, &BTreeSet::new());
    let th = free_name("ppt/theme/theme", taken, &BTreeSet::new());
    changed.insert(nm.clone(), notes_master().into_bytes());
    changed.insert(
        rels_part_for(&nm),
        rels_xml(&[Rel::new(
            "rId1",
            &format!("{OFFICE_REL}/theme"),
            &relative_link(&nm, &th),
        )])
        .into_bytes(),
    );
    changed.insert(th.clone(), theme("Plain notes").into_bytes());
    types.set(
        &nm,
        "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml",
    );
    types.set(
        &th,
        "application/vnd.openxmlformats-officedocument.theme+xml",
    );
    let id = fresh_id(pres_rels);
    pres_rels.push(Rel::new(
        &id,
        &format!("{OFFICE_REL}/notesMaster"),
        &relative_link(main, &nm),
    ));
    (nm, Some(id))
}

/// Adds to `removed` every part that only removed parts point at, and the relationships of every
/// removed part, until nothing more goes.
fn collect_unused(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    names: &[String],
    removed: &mut BTreeSet<String>,
) -> Result<(), OfficeError> {
    // Every internal relationship in the package: its source part and its target.
    let mut links: Vec<(String, String)> = Vec::new();
    for rels_name in names.iter().filter(|n| n.ends_with(".rels")) {
        let source = rels_name
            .replace("_rels/", "")
            .trim_end_matches(".rels")
            .to_string();
        let Some(xml) = part(zip, rels_name)? else {
            continue;
        };
        let rels = parse_rels(&xml).map_err(|_| OfficeError::TemplateUnreadable)?;
        for r in rels.iter().filter(|r| r.mode.is_none()) {
            let from = if rels_name == "_rels/.rels" {
                ""
            } else {
                source.as_str()
            };
            links.push((source.clone(), resolve(from, &r.target)));
        }
    }
    loop {
        let before = removed.len();
        let kept_targets: BTreeSet<&String> = links
            .iter()
            .filter(|(s, _)| !removed.contains(s))
            .map(|(_, t)| t)
            .collect();
        let orphans: Vec<String> = links
            .iter()
            .filter(|(s, t)| removed.contains(s) && !kept_targets.contains(t))
            .map(|(_, t)| t.clone())
            .collect();
        removed.extend(orphans);
        if removed.len() == before {
            break;
        }
    }
    let rels: Vec<String> = removed.iter().map(|p| rels_part_for(p)).collect();
    removed.extend(rels);
    Ok(())
}

/// A layout's type, name and title and body placeholders, written as the slide's `p:ph` will be.
fn layout(part: &str, xml: &str) -> Result<Layout, ()> {
    let mut out = Layout {
        part: part.to_string(),
        ty: None,
        name: None,
        title: None,
        body: None,
    };
    let mut reader = NsReader::from_str(xml);
    loop {
        let (is_p, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, P), e),
            Err(_) => return Err(()),
        };
        match &event {
            Event::Start(e) | Event::Empty(e) if is_p => {
                let a = attributes(e)?;
                match e.local_name().into_inner() {
                    "sldLayout" => out.ty = a.get("type").cloned(),
                    "cSld" => out.name = a.get("name").cloned(),
                    "ph" => {
                        let ty = a.get("type").map(String::as_str);
                        let idx = a.get("idx");
                        let ph = format!(
                            "<p:ph{}{}/>",
                            ty.map_or(String::new(), |t| format!(r#" type="{t}""#)),
                            idx.map_or(String::new(), |i| format!(r#" idx="{i}""#))
                        );
                        match ty {
                            Some("title" | "ctrTitle") if out.title.is_none() => {
                                out.title = Some(ph)
                            }
                            Some("body" | "obj" | "subTitle") | None if out.body.is_none() => {
                                out.body = Some(ph);
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// One entry of the presentation's slide list.
pub(crate) enum SlideId<'a> {
    /// A slide the deck lists already: its entry, as written.
    Kept(&'a str),
    /// A new slide: its id in the list, and its relationship.
    New(u64, String),
}

/// The presentation's slide list (`p:sldIdLst`) as it stands, by place.
enum SlideList {
    /// Written as an empty element: its start and end.
    Empty(usize, usize),
    /// With a start and an end tag: the list's start and end, and its entries' between the tags.
    Holding {
        start: usize,
        inner: usize,
        inner_end: usize,
        end: usize,
    },
}

/// Whether, where the reader stands, the prefix `p` is bound to PresentationML and `r` to the
/// relationships namespace, as the elements written here use them.
fn plain(reader: &NsReader<&[u8]>) -> bool {
    let bound = reader.resolver();
    in_ns(&bound.resolve_element(QName("p:sldId")).0, P)
        && in_ns(&bound.resolve_attribute(QName("r:id")).0, R)
}

/// The two namespaces declared, for an element written where `p` or `r` is not bound to them.
fn declared(plain: bool) -> String {
    if plain {
        String::new()
    } else {
        format!(r#" xmlns:p="{P}" xmlns:r="{R}""#)
    }
}

/// The presentation part with its slide list holding `slides` (and a notes master list added when
/// one was added), every other byte as it was. The deck may write its elements with any prefix, or
/// with none: what is added declares its own namespaces where the deck's prefixes are not `p` and `r`.
pub(crate) fn with_slides(
    xml: &str,
    slides: &[SlideId<'_>],
    notes_master: Option<&str>,
) -> Result<String, ()> {
    let mut reader = NsReader::from_str(xml);
    let mut depth = 0usize;
    let (mut after_masters, mut after_lists, mut after_root) = (None, None, None);
    let mut list = None;
    let mut list_open = None;
    let (mut root_plain, mut list_plain) = (false, false);
    loop {
        let before = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        let (is_p, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, P), e),
            Err(_) => return Err(()),
        };
        let after = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        match &event {
            Event::Start(e) => {
                let local = e.local_name().into_inner();
                if depth == 0 {
                    if !is_p || local != "presentation" {
                        return Err(());
                    }
                    after_root = Some(after);
                    root_plain = plain(&reader);
                }
                if is_p && depth == 1 && local == "sldIdLst" {
                    list_open = Some((before, after));
                    list_plain = plain(&reader);
                }
                depth += 1;
            }
            Event::Empty(e) if is_p && depth == 1 => match e.local_name().into_inner() {
                "sldIdLst" => list = Some(SlideList::Empty(before, after)),
                "notesMasterIdLst" | "handoutMasterIdLst" => after_lists = Some(after),
                _ => {}
            },
            Event::End(e) => {
                depth = depth.saturating_sub(1);
                if is_p && depth == 1 {
                    match e.local_name().into_inner() {
                        "sldIdLst" => {
                            if let Some((start, inner)) = list_open.take() {
                                list = Some(SlideList::Holding {
                                    start,
                                    inner,
                                    inner_end: before,
                                    end: after,
                                });
                            }
                        }
                        "sldMasterIdLst" => {
                            after_masters = Some(after);
                            after_lists = Some(after);
                        }
                        "notesMasterIdLst" | "handoutMasterIdLst" => after_lists = Some(after),
                        _ => {}
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    // A deck with no master list of its own takes the lists first, where the schema has them.
    let after_masters = after_masters.or(after_root).ok_or(())?;
    let entries = |plain: bool| -> String {
        slides
            .iter()
            .map(|s| match s {
                SlideId::Kept(raw) => (*raw).to_string(),
                SlideId::New(id, rel) => {
                    format!(r#"<p:sldId{} id="{id}" r:id="{rel}"/>"#, declared(plain))
                }
            })
            .collect()
    };
    // A list written anew declares what the root does not, so its entries need not.
    let new_list = || {
        format!(
            "<p:sldIdLst{}>{}</p:sldIdLst>",
            declared(root_plain),
            entries(true)
        )
    };
    let notes = notes_master.map_or(String::new(), |id| {
        format!(
            r#"<p:notesMasterIdLst{}><p:notesMasterId r:id="{id}"/></p:notesMasterIdLst>"#,
            declared(root_plain)
        )
    });
    // Edits from the end backwards, so earlier offsets stay true.
    let mut out = xml.to_string();
    match list {
        Some(SlideList::Empty(start, end) | SlideList::Holding { start, end, .. })
            if slides.is_empty() =>
        {
            out.replace_range(start..end, "");
        }
        // The deck's own list keeps its tags as written, and takes the entries between them.
        Some(SlideList::Holding {
            inner, inner_end, ..
        }) => out.replace_range(inner..inner_end, &entries(list_plain)),
        Some(SlideList::Empty(start, end)) => out.replace_range(start..end, &new_list()),
        None if slides.is_empty() => {}
        None => out.insert_str(after_lists.unwrap_or(after_masters), &new_list()),
    }
    if !notes.is_empty() {
        out.insert_str(after_masters, &notes);
    }
    Ok(out)
}
