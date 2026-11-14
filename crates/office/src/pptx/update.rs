//! Updates an existing deck (S088): slides added in the deck's own layouts, and a shape's text
//! replaced in place.
//!
//! Every part the update does not touch is copied as it is, compressed bytes and all: the masters,
//! layouts, themes, media and every slide left alone. A new slide uses the deck's own Title and Content
//! layout and fills its placeholders. A changed shape keeps its own text properties: each new
//! paragraph takes the paragraph and run properties of the one it replaces. PowerPoint has no tracked
//! changes, so each change is listed in its slide's notes, with what the shape read before, why, and
//! the sources it stands on. A shape holding claims is tagged and its claims entered in the citation
//! map, as the writer does (ADR 0058); the claims a changed shape held before leave the map.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Cursor;

use quick_xml::NsReader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::parts::{A, P, R, ns};
use super::read::shape_key;
use super::template::{SlideId, deck_layouts, notes_master_for, with_slides};
use super::write::{
    MAIN, NOTES_TYPE, PROPS_TYPE, Slides, TAGS_TYPE, body_paragraphs, citations, claims, free_name,
    notes_body, notes_rels, notes_slide, relative_link, source_words, tags_part,
};
use crate::docx::package::{
    Changed, Rel, Types, elements, fresh_id, parse_rels, rebuild, refuse_active_content,
    rels_part_for, rels_xml, resolve, root_in,
};
use crate::docx::read::{Mapped, attributes, in_ns, parse_map, part};
use crate::docx::write::{MAP_PART, MAP_RELS_PART, OFFICE_REL, map_props, map_rels};
use crate::docx::xml::{CITATIONS_NS, attribute_safe, esc, writable};
use crate::{Explanation, OfficeError, Paragraph, Revision, SlideDraft, Span};

/// Which shape of a slide to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShapeTarget {
    /// The slide's title placeholder.
    Title,
    /// Its body: the first content placeholder (a body, a content or a subtitle placeholder).
    Body,
    /// The shape with this id, as PowerPoint numbers a slide's shapes.
    Id(u32),
}

impl std::fmt::Display for ShapeTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ShapeTarget::Title => write!(f, "the title"),
            ShapeTarget::Body => write!(f, "the body"),
            ShapeTarget::Id(n) => write!(f, "shape {n}"),
        }
    }
}

/// A slide to add, in the deck's own Title and Content layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideAdd {
    /// The slide it follows, counting from 1 as the deck stands before the update; 0 puts it first.
    pub after: usize,
    pub slide: SlideDraft,
    /// Why, and the sources the change stands on, listed in the new slide's notes.
    pub because: Explanation,
}

/// A shape whose text is replaced, in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeChange {
    /// The slide, counting from 1 as the deck stands before the update.
    pub slide: usize,
    pub shape: ShapeTarget,
    /// Its new text, a paragraph each; a claim carries its anchor.
    pub paragraphs: Vec<Paragraph>,
    /// Why, and the sources the change stands on, listed in the slide's notes.
    pub because: Explanation,
}

/// What an update does to a deck.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeckUpdate {
    pub add: Vec<SlideAdd>,
    pub replace: Vec<ShapeChange>,
}

/// An updated deck: the new file, and the slides the update added and changed, as the new file
/// numbers them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckUpdated {
    pub bytes: Vec<u8>,
    pub added: Vec<usize>,
    pub changed: Vec<usize>,
}

type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn damaged(part: &str) -> OfficeError {
    OfficeError::Damaged {
        part: part.to_string(),
    }
}

/// A part's text: as this update has written it so far, or as the deck holds it.
fn text(zip: &mut Zip<'_>, changed: &Changed, name: &str) -> Result<Option<String>, OfficeError> {
    match changed.get(name) {
        Some(bytes) => Ok(Some(String::from_utf8_lossy(bytes).into_owned())),
        None => part(zip, name),
    }
}

/// Updates the deck and returns the new file; the original bytes are not touched. Slides are added
/// after the slides named, in the deck's own Title and Content layout; shapes' text is replaced in
/// place. Each change is listed in its slide's notes under `revision`'s name and time.
pub fn update_pptx(
    pptx: &[u8],
    update: &DeckUpdate,
    revision: &Revision,
) -> Result<DeckUpdated, OfficeError> {
    updated(pptx, update, revision).map_err(super::in_deck_words)
}

fn updated(
    pptx: &[u8],
    update: &DeckUpdate,
    revision: &Revision,
) -> Result<DeckUpdated, OfficeError> {
    let mut zip =
        ZipArchive::new(Cursor::new(pptx)).map_err(|_| OfficeError::NotAPowerPointFile)?;
    let names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.into_owned())
        .collect();
    let types = part(&mut zip, "[Content_Types].xml")?.ok_or(OfficeError::NotAPowerPointFile)?;
    let mut types = Types::parse(&types).map_err(|_| damaged("[Content_Types].xml"))?;
    refuse_active_content(&names, &types).map_err(|_| OfficeError::DeckCanRunCode)?;
    let root = part(&mut zip, "_rels/.rels")?.ok_or(OfficeError::NotAPowerPointFile)?;
    let main = parse_rels(&root)
        .map_err(|_| OfficeError::NotAPowerPointFile)?
        .iter()
        .find(|r| r.ty.ends_with("/relationships/officeDocument"))
        .map(|r| resolve("", &r.target))
        .ok_or(OfficeError::NotAPowerPointFile)?;
    if types.of(&main) != Some(MAIN) {
        return Err(OfficeError::NotAPowerPointFile);
    }
    let presentation = part(&mut zip, &main)?.ok_or(OfficeError::NotAPowerPointFile)?;
    let pres_rels_name = rels_part_for(&main);
    let mut pres_rels = match part(&mut zip, &pres_rels_name)? {
        Some(r) => parse_rels(&r).map_err(|_| damaged(&pres_rels_name))?,
        None => Vec::new(),
    };
    let rels_before = pres_rels.len();
    let listed = slide_list(&presentation).map_err(|_| damaged(&main))?;
    let mut slide_parts = Vec::new();
    for s in &listed {
        let rel = pres_rels
            .iter()
            .find(|r| r.id == s.rel)
            .ok_or_else(|| damaged(&main))?;
        slide_parts.push(resolve(&main, &rel.target));
    }

    // What is asked is checked before anything is put together.
    let count = slide_parts.len();
    let no_slide = |slide: usize| OfficeError::SlideNotFound {
        slide,
        slides: count,
    };
    if let Some(a) = update.add.iter().find(|a| a.after > count) {
        return Err(no_slide(a.after));
    }
    if let Some(c) = update
        .replace
        .iter()
        .find(|c| c.slide == 0 || c.slide > count)
    {
        return Err(no_slide(c.slide));
    }
    let asked = update
        .add
        .iter()
        .flat_map(|a| &a.slide.bullets)
        .chain(update.replace.iter().flat_map(|c| &c.paragraphs));
    for a in asked.flat_map(Paragraph::anchors) {
        let sound = !a.id.trim().is_empty()
            && attribute_safe(&a.id)
            && !a.evidence.is_empty()
            && a.evidence.iter().all(|e| {
                e.end >= e.start && attribute_safe(&e.doc) && attribute_safe(&e.snippet_hash)
            });
        if !sound {
            return Err(OfficeError::BadAnchor { id: a.id.clone() });
        }
    }
    if update.add.is_empty() && update.replace.is_empty() {
        return Ok(DeckUpdated {
            bytes: pptx.to_vec(),
            added: Vec::new(),
            changed: Vec::new(),
        });
    }

    // The citation map the deck has, if it has one, and the shape keys already given out.
    let mut map_names: Vec<&String> = names
        .iter()
        .filter(|n| n.starts_with("customXml/") && n.ends_with(".xml") && !n.contains("/_rels/"))
        .collect();
    map_names.sort();
    let mut map: Option<(String, String)> = None;
    for name in map_names {
        if let Some(x) = part(&mut zip, name)?.filter(|x| root_in(x, CITATIONS_NS)) {
            map = Some((name.clone(), x));
            break;
        }
    }
    let mut mapped: Vec<Mapped> = match &map {
        Some((name, x)) => parse_map(x)
            .map_err(|_| damaged(name))?
            .ok_or_else(|| damaged(name))?,
        None => Vec::new(),
    };
    let mapped_before = mapped.len();
    let mut keys: BTreeSet<String> = mapped.iter().map(|m| m.place.clone()).collect();
    for name in &names {
        if types.of(name) == Some(TAGS_TYPE) {
            let tags = part(&mut zip, name)?.ok_or_else(|| damaged(name))?;
            keys.extend(shape_key(&tags).map_err(|_| damaged(name))?);
        }
    }
    let mut last_key = keys
        .iter()
        .filter_map(|k| k.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    let mut next_key = || {
        last_key += 1;
        last_key.to_string()
    };
    // The new claims' entries for the map, each under its shape's key, with the claims' ids.
    let mut entries: Vec<(String, String, Vec<&str>)> = Vec::new();

    let overrides_before = types.overrides.len();
    let mut changed = Changed::new();
    let taken: BTreeSet<String> = names.iter().cloned().collect();

    // A notes master, when a slide's notes are written anew: the deck's, or a plain one.
    let mut lacks_notes = !update.add.is_empty();
    for c in &update.replace {
        let rels = slide_rels(&mut zip, &changed, &slide_parts[c.slide - 1])?;
        lacks_notes |= !rels.iter().any(|r| r.ty.ends_with("/notesSlide"));
    }
    let (notes_master, notes_master_id) = if lacks_notes {
        notes_master_for(&mut pres_rels, &main, &taken, &mut changed, &mut types)
    } else {
        (String::new(), None)
    };
    let mut taken = taken;
    taken.extend(changed.keys().cloned());

    // The slides added, in the deck's own layout.
    let mut slides = Slides::new(&taken, &notes_master);
    let mut new_slides: Vec<(usize, String)> = Vec::new();
    if !update.add.is_empty() {
        let (_, layout) =
            deck_layouts(&mut zip, &main, &pres_rels).map_err(|_| OfficeError::DeckHasNoLayout)?;
        for add in &update.add {
            let has_claims = add
                .slide
                .bullets
                .iter()
                .any(|b| b.anchors().next().is_some());
            let key = has_claims.then(&mut next_key);
            let (anchors, sources) = claims(&add.slide.bullets, key.as_deref().unwrap_or("0"));
            let mut notes: Vec<String> = add
                .slide
                .notes
                .iter()
                .flat_map(|n| n.lines())
                .map(str::to_string)
                .collect();
            notes.push(change_line(
                revision,
                "added this slide",
                None,
                &add.because,
            ));
            if !sources.is_empty() {
                notes.push("Sources:".into());
                notes.extend(sources);
            }
            let name = slides.add(
                &layout,
                &add.slide.title,
                Some(body_paragraphs(&add.slide.bullets)),
                key.as_deref(),
                &notes,
            );
            if let Some(k) = key {
                entries.push((k, anchors, anchor_ids(&add.slide.bullets)));
            }
            new_slides.push((add.after, name));
        }
    }
    let Slides { mut used, out, .. } = slides;
    for (name, ty) in &out.types {
        types.set(name, ty);
    }
    changed.extend(out.parts);

    // The shapes changed, each in its slide, with the change listed in the slide's notes.
    for c in &update.replace {
        let slide_part = &slide_parts[c.slide - 1];
        let xml = text(&mut zip, &changed, slide_part)?.ok_or_else(|| damaged(slide_part))?;
        let scan = scan(&xml).map_err(|_| damaged(slide_part))?;
        let shape = pick(&scan.shapes, &c.shape, c.slide)?;
        let Some(body) = &shape.tx else {
            return Err(OfficeError::ShapeNotFound {
                slide: c.slide,
                target: c.shape.to_string(),
            });
        };
        let mut rels = slide_rels(&mut zip, &changed, slide_part)?;
        let mut rels_changed = false;
        // Edits to the slide by place, applied from the end backwards.
        let mut edits: Vec<(usize, usize, String)> = vec![(
            body.paragraphs_start.unwrap_or(body.end),
            body.end,
            new_paragraphs(body, &c.paragraphs),
        )];

        // The shape's key: the one its tag already names, or a new one. The claims it held leave the map.
        let tags_part_name = match &shape.tags_rel {
            Some(id) => Some(
                rels.iter()
                    .find(|r| &r.id == id)
                    .map(|r| resolve(slide_part, &r.target))
                    .ok_or_else(|| damaged(slide_part))?,
            ),
            None => None,
        };
        let existing = match &tags_part_name {
            Some(name) => {
                let tags = text(&mut zip, &changed, name)?.ok_or_else(|| damaged(name))?;
                shape_key(&tags).map_err(|_| damaged(name))?
            }
            None => None,
        };
        if let Some(k) = &existing {
            mapped.retain(|m| &m.place != k);
            entries.retain(|(key, ..)| key != k);
        }
        let has_claims = c.paragraphs.iter().any(|p| p.anchors().next().is_some());
        let key = match (has_claims, existing, &tags_part_name) {
            (false, _, _) => None,
            (true, Some(k), _) => Some(k),
            // Its tags part names no key yet: the key joins the tags it has.
            (true, None, Some(name)) => {
                let k = next_key();
                let tags = text(&mut zip, &changed, name)?.ok_or_else(|| damaged(name))?;
                let tagged = with_tag(&tags, &k).map_err(|_| damaged(name))?;
                changed.insert(name.clone(), tagged.into_bytes());
                Some(k)
            }
            (true, None, None) => {
                let k = next_key();
                let name = free_name("ppt/tags/tag", &taken, &used);
                used.insert(name.clone());
                changed.insert(name.clone(), tags_part(&k).into_bytes());
                types.set(&name, TAGS_TYPE);
                let id = fresh_id(&rels);
                rels.push(Rel::new(
                    &id,
                    &format!("{OFFICE_REL}/tags"),
                    &relative_link(slide_part, &name),
                ));
                rels_changed = true;
                edits.push(tag_edit(shape, &id, scan.binds_r).ok_or_else(|| damaged(slide_part))?);
                Some(k)
            }
        };
        let (anchors, sources) = claims(&c.paragraphs, key.as_deref().unwrap_or("0"));
        if let Some(k) = key {
            entries.push((k, anchors, anchor_ids(&c.paragraphs)));
        }

        let was: Vec<&str> = body
            .paragraphs
            .iter()
            .map(|p| p.text.trim())
            .filter(|t| !t.is_empty())
            .collect();
        let mut lines = vec![change_line(
            revision,
            &format!("replaced the text of {}", c.shape),
            Some(&was.join(" ")),
            &c.because,
        )];
        if !sources.is_empty() {
            lines.push("Sources:".into());
            lines.extend(sources);
        }
        match rels.iter().find(|r| r.ty.ends_with("/notesSlide")) {
            Some(n) => {
                let name = resolve(slide_part, &n.target);
                let notes = text(&mut zip, &changed, &name)?.ok_or_else(|| damaged(&name))?;
                let noted = with_notes(&notes, &lines).map_err(|_| damaged(&name))?;
                changed.insert(name, noted.into_bytes());
            }
            None => {
                let name = free_name("ppt/notesSlides/notesSlide", &taken, &used);
                used.insert(name.clone());
                changed.insert(name.clone(), notes_slide(&lines).into_bytes());
                changed.insert(
                    rels_part_for(&name),
                    notes_rels(&name, &notes_master, slide_part).into_bytes(),
                );
                types.set(&name, NOTES_TYPE);
                let id = fresh_id(&rels);
                rels.push(Rel::new(
                    &id,
                    &format!("{OFFICE_REL}/notesSlide"),
                    &relative_link(slide_part, &name),
                ));
                rels_changed = true;
            }
        }
        if rels_changed {
            changed.insert(rels_part_for(slide_part), rels_xml(&rels).into_bytes());
        }
        edits.sort_by_key(|e| std::cmp::Reverse(e.0));
        let mut updated = xml;
        for (start, end, with) in edits {
            updated.replace_range(start..end, &with);
        }
        changed.insert(slide_part.clone(), updated.into_bytes());
    }

    // The deck's order: each new slide after the slide it follows.
    let mut ids = Vec::new();
    let (mut added, mut numbers) = (Vec::new(), Vec::new());
    let mut next_id = listed.iter().map(|s| s.id).max().unwrap_or(0).max(255) + 1;
    let mut number = 0usize;
    for k in 0..=count {
        if k > 0 {
            ids.push(SlideId::Kept(&listed[k - 1].raw));
            number += 1;
            numbers.push(number);
        }
        for (_, slide) in new_slides.iter().filter(|(after, _)| *after == k) {
            let id = fresh_id(&pres_rels);
            pres_rels.push(Rel::new(
                &id,
                &format!("{OFFICE_REL}/slide"),
                &relative_link(&main, slide),
            ));
            ids.push(SlideId::New(next_id, id));
            next_id += 1;
            number += 1;
            added.push(number);
        }
    }
    let mut touched: Vec<usize> = update
        .replace
        .iter()
        .map(|c| numbers[c.slide - 1])
        .collect();
    touched.sort_unstable();
    touched.dedup();

    // A claim's id is used once in the deck: among the claims that stand once the update is made.
    let mut seen = BTreeSet::new();
    let twice = mapped
        .iter()
        .map(|m| m.id.as_str())
        .chain(entries.iter().flat_map(|(_, _, ids)| ids.iter().copied()))
        .find(|id| !seen.insert(*id));
    if let Some(id) = twice {
        return Err(OfficeError::AnchorTaken { id: id.to_string() });
    }

    // The citation map: the deck's own with the changes made, or a new one for the first claims.
    let new_anchors: String = entries.iter().map(|(_, x, _)| x.as_str()).collect();
    match &map {
        Some((name, x)) => {
            if mapped.len() != mapped_before || !new_anchors.is_empty() {
                let root = elements(x, "citations")
                    .map_err(|_| damaged(name))?
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                let kept: String = mapped.iter().map(mapped_xml).collect();
                changed.insert(
                    name.clone(),
                    citations(
                        &format!("{kept}{new_anchors}"),
                        &root.get("run").cloned(),
                        &root.get("harness").cloned(),
                    )
                    .into_bytes(),
                );
            }
        }
        None if !new_anchors.is_empty() => {
            let mut all = taken.clone();
            all.extend(used.iter().cloned());
            let props = free_name("customXml/itemProps", &all, &BTreeSet::new());
            let written = citations(&new_anchors, &None, &None);
            let id = fresh_id(&pres_rels);
            pres_rels.push(Rel::new(
                &id,
                &format!("{OFFICE_REL}/customXml"),
                &relative_link(&main, MAP_PART),
            ));
            types.set(&props, PROPS_TYPE);
            changed.insert(props.clone(), map_props(&written).into_bytes());
            changed.insert(
                MAP_RELS_PART.into(),
                map_rels(props.trim_start_matches("customXml/")).into_bytes(),
            );
            changed.insert(MAP_PART.into(), written.into_bytes());
        }
        None => {}
    }

    if !new_slides.is_empty() || notes_master_id.is_some() {
        let with = with_slides(&presentation, &ids, notes_master_id.as_deref())
            .map_err(|_| damaged(&main))?;
        changed.insert(main.clone(), with.into_bytes());
    }
    if pres_rels.len() != rels_before {
        changed.insert(pres_rels_name, rels_xml(&pres_rels).into_bytes());
    }
    if types.overrides.len() != overrides_before {
        changed.insert("[Content_Types].xml".into(), types.xml().into_bytes());
    }
    let bytes = rebuild(&mut zip, &changed, &BTreeSet::new())?;
    Ok(DeckUpdated {
        bytes,
        added,
        changed: touched,
    })
}

/// The ids of the claims these paragraphs hold.
fn anchor_ids(paragraphs: &[Paragraph]) -> Vec<&str> {
    paragraphs
        .iter()
        .flat_map(Paragraph::anchors)
        .map(|a| a.id.as_str())
        .collect()
}

/// A slide's relationships, none when it has no relationships part.
fn slide_rels(zip: &mut Zip<'_>, changed: &Changed, slide: &str) -> Result<Vec<Rel>, OfficeError> {
    let name = rels_part_for(slide);
    match text(zip, changed, &name)? {
        Some(r) => parse_rels(&r).map_err(|_| damaged(&name)),
        None => Ok(Vec::new()),
    }
}

/// A change as the notes list it: who and when, what was done, what the shape read before, why, and
/// the sources the change stands on.
fn change_line(
    revision: &Revision,
    what: &str,
    before: Option<&str>,
    because: &Explanation,
) -> String {
    let mut line = format!("Change by {}, {}: {what}.", revision.author, revision.date);
    if let Some(was) = before {
        let was: Vec<&str> = was.split_whitespace().collect();
        let was = was.join(" ");
        if was.is_empty() {
            line.push_str(" Before: no text.");
        } else if was.chars().count() > BEFORE_LIMIT {
            let cut: String = was.chars().take(BEFORE_LIMIT).collect();
            let _ = write!(line, " Before: \"{cut}\u{2026}\"");
        } else {
            let _ = write!(line, " Before: \"{was}\"");
        }
    }
    let why: Vec<&str> = because.why.split_whitespace().collect();
    let why = why.join(" ");
    if !why.is_empty() {
        let _ = write!(line, " Why: {why}");
        if !why.ends_with(['.', '!', '?']) {
            line.push('.');
        }
    }
    if !because.sources.is_empty() {
        let sources: Vec<String> = because.sources.iter().map(source_words).collect();
        let _ = write!(line, " It stands on {}.", sources.join("; "));
    }
    line
}

/// The most of a shape's old text a change's line in the notes quotes, in characters.
const BEFORE_LIMIT: usize = 300;

/// One anchor the map already listed, written again as it was.
fn mapped_xml(m: &Mapped) -> String {
    let mut out = format!(
        r#"<anchor id="{}" shape="{}" text-hash="{}""#,
        esc(&m.id),
        esc(&m.place),
        esc(&m.text_hash)
    );
    if let Some(length) = m.length {
        let _ = write!(out, r#" length="{length}""#);
    }
    out.push('>');
    for e in &m.evidence {
        let _ = write!(
            out,
            r#"<evidence doc="{}" start="{}" end="{}" snippet-hash="{}"/>"#,
            esc(&e.doc),
            e.start,
            e.end,
            esc(&e.snippet_hash)
        );
    }
    out.push_str("</anchor>");
    out
}

/// One slide as the presentation lists it: its entry as written, its relationship and its id.
struct Listed {
    raw: String,
    rel: String,
    id: u64,
}

/// The presentation's slide list (`p:sldIdLst`), in the deck's order.
fn slide_list(xml: &str) -> Result<Vec<Listed>, ()> {
    let mut reader = NsReader::from_str(xml);
    let mut out = Vec::new();
    let mut open: Option<(usize, String, u64)> = None;
    loop {
        let before = place(&reader)?;
        let (ns, event) = reader.read_resolved_event().map_err(|_| ())?;
        let is_p = in_ns(&ns, P);
        let after = place(&reader)?;
        match &event {
            Event::Start(e) | Event::Empty(e) if is_p && e.local_name().into_inner() == "sldId" => {
                let (mut rel, mut id) = (String::new(), 0u64);
                for a in e.attributes() {
                    let a = a.map_err(|_| ())?;
                    if a.key.local_name().into_inner() != "id" {
                        continue;
                    }
                    // The slide's own `id` has no prefix; its relationship's `r:id` has one.
                    if a.key.prefix().is_some() {
                        rel = a.value.to_string();
                    } else {
                        id = a.value.to_string().parse().map_err(|_| ())?;
                    }
                }
                if matches!(event, Event::Empty(_)) {
                    out.push(Listed {
                        raw: xml[before..after].to_string(),
                        rel,
                        id,
                    });
                } else {
                    open = Some((before, rel, id));
                }
            }
            Event::End(e) if is_p && e.local_name().into_inner() == "sldId" => {
                if let Some((start, rel, id)) = open.take() {
                    out.push(Listed {
                        raw: xml[start..after].to_string(),
                        rel,
                        id,
                    });
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

fn place(reader: &NsReader<&[u8]>) -> Result<usize, ()> {
    usize::try_from(reader.buffer_position()).map_err(|_| ())
}

/// A paragraph of a shape as it stands: its properties as written, and its text.
#[derive(Debug, Default)]
struct OldParagraph {
    /// `a:pPr`, as written.
    properties: Option<String>,
    /// Its first run's `a:rPr`, as written.
    run: Option<String>,
    /// `a:endParaRPr`, as written.
    end: Option<String>,
    text: String,
}

/// A shape's text body: where its paragraphs start and end, and the paragraphs.
#[derive(Debug, Default)]
struct TextBody {
    /// Where its first paragraph starts; `None` when it has none.
    paragraphs_start: Option<usize>,
    /// Where its end tag starts.
    end: usize,
    /// The prefix its DrawingML elements are written with.
    prefix: String,
    paragraphs: Vec<OldParagraph>,
}

/// One shape of a slide (`p:sp`), a group's shapes included.
#[derive(Debug, Default)]
struct Shape {
    /// The prefix its PresentationML elements are written with.
    prefix: String,
    id: Option<u32>,
    /// `Some` for a placeholder, with its type when it names one.
    placeholder: Option<Option<String>>,
    /// `p:nvPr` written as an empty element: its start and end.
    nv_empty: Option<(usize, usize)>,
    /// Where `p:nvPr`'s end tag starts.
    nv_end: Option<usize>,
    /// Where an extension list in `p:nvPr` starts: custom data goes before it.
    extensions: Option<usize>,
    /// `p:custDataLst` written as an empty element: its start and end.
    data_empty: Option<(usize, usize)>,
    /// Where `p:custDataLst`'s end tag starts.
    data_end: Option<usize>,
    /// The relationship of its tags part.
    tags_rel: Option<String>,
    tx: Option<TextBody>,
}

/// What a slide (or a notes page) holds, for editing it by place.
#[derive(Debug, Default)]
struct Scan {
    shapes: Vec<Shape>,
    /// Where the shape tree's end tag starts.
    tree_end: Option<usize>,
    /// Whether the root binds the prefix `r` to the relationships namespace.
    binds_r: bool,
}

/// What a property element being read through will be kept as.
#[derive(Clone, Copy)]
enum Keep {
    Properties,
    Run,
    End,
}

fn prefix_of(qname: &str) -> String {
    qname
        .split_once(':')
        .map_or(String::new(), |(p, _)| p.to_string())
}

/// `p:sp` for the prefix `p`, `sp` for none.
fn qualified(prefix: &str, local: &str) -> String {
    if prefix.is_empty() {
        local.to_string()
    } else {
        format!("{prefix}:{local}")
    }
}

/// Reads a slide's shapes with the places an update edits.
fn scan(xml: &str) -> Result<Scan, ()> {
    let mut reader = NsReader::from_str(xml);
    let mut out = Scan::default();
    // The open elements: each one's namespace ('p', 'a' or another) and local name.
    let mut stack: Vec<(char, String)> = Vec::new();
    // The shape being read, and how deep its element is.
    let mut shape: Option<(Shape, usize)> = None;
    let mut in_body = false;
    let mut paragraph: Option<OldParagraph> = None;
    let mut keeping: Option<(usize, usize, Keep)> = None;
    let mut in_text = false;
    loop {
        let before = place(&reader)?;
        let (ns, event) = reader.read_resolved_event().map_err(|_| ())?;
        let ns = if in_ns(&ns, P) {
            'p'
        } else if in_ns(&ns, A) {
            'a'
        } else {
            ' '
        };
        let after = place(&reader)?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let open = matches!(event, Event::Start(_));
                let local = e.local_name().into_inner().to_string();
                let prefix = prefix_of(e.name().into_inner());
                if stack.is_empty() {
                    out.binds_r = e.attributes_raw().contains(&format!(r#"xmlns:r="{R}""#));
                }
                if ns == 'p' && local == "sp" && open && shape.is_none() {
                    shape = Some((
                        Shape {
                            prefix: prefix.clone(),
                            ..Shape::default()
                        },
                        stack.len(),
                    ));
                }
                let parent = stack.last().map(|(n, l)| (*n, l.as_str()));
                if let Some((s, _)) = shape.as_mut() {
                    match (ns, local.as_str(), parent) {
                        ('p', "cNvPr", Some(('p', "nvSpPr"))) => {
                            s.id = attributes(e)?.get("id").and_then(|v| v.parse().ok());
                        }
                        ('p', "nvPr", Some(('p', "nvSpPr"))) if !open => {
                            s.nv_empty = Some((before, after));
                        }
                        ('p', "ph", Some(('p', "nvPr"))) => {
                            s.placeholder = Some(attributes(e)?.remove("type"));
                        }
                        ('p', "custDataLst", Some(('p', "nvPr"))) if !open => {
                            s.data_empty = Some((before, after));
                        }
                        ('p', "tags", Some(('p', "custDataLst"))) => {
                            s.tags_rel = attributes(e)?.remove("id");
                        }
                        ('p', "extLst", Some(('p', "nvPr"))) => s.extensions = Some(before),
                        ('p', "txBody", Some(('p', "sp"))) if open => {
                            s.tx = Some(TextBody {
                                prefix: "a".into(),
                                ..TextBody::default()
                            });
                            in_body = true;
                        }
                        _ => {}
                    }
                    if let Some(body) = s.tx.as_mut().filter(|_| in_body) {
                        match (ns, local.as_str(), parent) {
                            ('a', "p", Some(('p', "txBody"))) => {
                                body.prefix = prefix.clone();
                                body.paragraphs_start.get_or_insert(before);
                                if open {
                                    paragraph = Some(OldParagraph::default());
                                } else {
                                    body.paragraphs.push(OldParagraph::default());
                                }
                            }
                            ('a', "bodyPr", Some(('p', "txBody"))) => body.prefix = prefix.clone(),
                            ('a', "pPr" | "rPr" | "endParaRPr", Some(('a', within))) => {
                                let keep = match (local.as_str(), within) {
                                    ("pPr", "p") => Some(Keep::Properties),
                                    ("rPr", "r") => Some(Keep::Run),
                                    ("endParaRPr", "p") => Some(Keep::End),
                                    _ => None,
                                };
                                if let (Some(keep), Some(p)) = (keep, paragraph.as_mut()) {
                                    if open {
                                        keeping = Some((stack.len(), before, keep));
                                    } else {
                                        kept(p, keep, &xml[before..after]);
                                    }
                                }
                            }
                            ('a', "t", _) if open => in_text = true,
                            ('a', "br", _) => {
                                if let Some(p) = paragraph.as_mut() {
                                    p.text.push(' ');
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if open {
                    stack.push((ns, local));
                }
            }
            Event::End(_) => {
                let (ns, local) = stack.pop().ok_or(())?;
                if let Some((depth, start, keep)) = keeping
                    && stack.len() == depth
                {
                    if let Some(p) = paragraph.as_mut() {
                        kept(p, keep, &xml[start..after]);
                    }
                    keeping = None;
                }
                let parent = stack.last().map(|(n, l)| (*n, l.as_str()));
                match (ns, local.as_str()) {
                    ('p', "spTree") => out.tree_end = Some(before),
                    ('a', "t") => in_text = false,
                    _ => {}
                }
                let Some((s, depth)) = shape.as_mut() else {
                    continue;
                };
                match (ns, local.as_str(), parent) {
                    ('a', "p", Some(('p', "txBody"))) if in_body => {
                        if let (Some(body), Some(p)) = (s.tx.as_mut(), paragraph.take()) {
                            body.paragraphs.push(p);
                        }
                    }
                    ('p', "txBody", Some(('p', "sp"))) if in_body => {
                        if let Some(body) = s.tx.as_mut() {
                            body.end = before;
                        }
                        in_body = false;
                    }
                    ('p', "nvPr", Some(('p', "nvSpPr"))) => s.nv_end = Some(before),
                    ('p', "custDataLst", Some(('p', "nvPr"))) => s.data_end = Some(before),
                    ('p', "sp", _) if stack.len() == *depth => {
                        if let Some((done, _)) = shape.take() {
                            out.shapes.push(done);
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(t) if in_text => {
                if let Some(p) = paragraph.as_mut() {
                    p.text.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) if in_text => {
                if let Some(p) = paragraph.as_mut() {
                    let s = match r.resolve_char_ref().map_err(|_| ())? {
                        Some(c) => c.to_string(),
                        None => quick_xml::escape::resolve_predefined_entity(r)
                            .ok_or(())?
                            .to_string(),
                    };
                    p.text.push_str(&s);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// Keeps a paragraph's property element as written; only its first run's properties are kept.
fn kept(p: &mut OldParagraph, keep: Keep, raw: &str) {
    match keep {
        Keep::Properties => p.properties = Some(raw.to_string()),
        Keep::Run => {
            p.run.get_or_insert_with(|| raw.to_string());
        }
        Keep::End => p.end = Some(raw.to_string()),
    }
}

/// The shape the target names: the first title or body that holds text, or the one shape with the id.
fn pick<'s>(
    shapes: &'s [Shape],
    target: &ShapeTarget,
    slide: usize,
) -> Result<&'s Shape, OfficeError> {
    fn kind(s: &Shape) -> Option<Option<&str>> {
        s.placeholder.as_ref().map(|t| t.as_deref())
    }
    let with_text = shapes.iter().filter(|s| s.tx.is_some());
    let found: Vec<&Shape> = match target {
        ShapeTarget::Title => with_text
            .filter(|s| matches!(kind(s), Some(Some("title" | "ctrTitle"))))
            .take(1)
            .collect(),
        ShapeTarget::Body => with_text
            .filter(|s| matches!(kind(s), Some(None | Some("body" | "obj" | "subTitle"))))
            .take(1)
            .collect(),
        ShapeTarget::Id(n) => shapes.iter().filter(|s| s.id == Some(*n)).collect(),
    };
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(OfficeError::ShapeNotFound {
            slide,
            target: target.to_string(),
        }),
        _ => Err(OfficeError::ShapeUnclear {
            slide,
            target: target.to_string(),
        }),
    }
}

/// The new paragraphs of a shape: each takes the paragraph properties, the run properties and the
/// end-of-paragraph properties of the paragraph it replaces (the last one's, past the end), so the
/// shape's own look is kept and nothing is added to it.
fn new_paragraphs(body: &TextBody, paragraphs: &[Paragraph]) -> String {
    let el = |local: &str| qualified(&body.prefix, local);
    let blank = OldParagraph::default();
    let empty = [Paragraph { spans: Vec::new() }];
    let paragraphs = if paragraphs.is_empty() {
        &empty[..]
    } else {
        paragraphs
    };
    let mut out = String::new();
    for (i, p) in paragraphs.iter().enumerate() {
        let old = body
            .paragraphs
            .get(i)
            .or(body.paragraphs.last())
            .unwrap_or(&blank);
        let _ = write!(out, "<{}>", el("p"));
        out.push_str(old.properties.as_deref().unwrap_or(""));
        for span in &p.spans {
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
                        "<{r}>{}<{t}>{}</{t}></{r}>",
                        old.run.as_deref().unwrap_or(""),
                        esc(line),
                        r = el("r"),
                        t = el("t"),
                    );
                }
                if lines.peek().is_some() {
                    let _ = write!(out, "<{}/>", el("br"));
                }
            }
        }
        out.push_str(old.end.as_deref().unwrap_or(""));
        let _ = write!(out, "</{}>", el("p"));
    }
    out
}

/// The edit that gives a shape its tags relationship: custom data in its `p:nvPr`, after its
/// placeholder and before any extension list, where the schema has it.
fn tag_edit(shape: &Shape, rel: &str, binds_r: bool) -> Option<(usize, usize, String)> {
    let el = |local: &str| qualified(&shape.prefix, local);
    let tags = if binds_r {
        format!(r#"<{} r:id="{}"/>"#, el("tags"), esc(rel))
    } else {
        format!(r#"<{} xmlns:r="{R}" r:id="{}"/>"#, el("tags"), esc(rel))
    };
    let list = format!("<{0}>{tags}</{0}>", el("custDataLst"));
    if let Some((start, end)) = shape.data_empty {
        return Some((start, end, list));
    }
    if let Some(at) = shape.data_end {
        return Some((at, at, tags));
    }
    if let Some((start, end)) = shape.nv_empty {
        return Some((start, end, format!("<{0}>{list}</{0}>", el("nvPr"))));
    }
    let at = shape.extensions.or(shape.nv_end)?;
    Some((at, at, list))
}

/// A tags part with the shape's key added to the tags it has.
fn with_tag(xml: &str, key: &str) -> Result<String, ()> {
    let mut reader = NsReader::from_str(xml);
    let mut depth = 0usize;
    loop {
        let before = place(&reader)?;
        let (_, event) = reader.read_resolved_event().map_err(|_| ())?;
        let after = place(&reader)?;
        match &event {
            Event::Empty(e) if depth == 0 => {
                let name = e.name().into_inner().to_string();
                let tag = key_tag(&prefix_of(&name), key);
                let start = xml[before..after].trim_end_matches("/>").to_string();
                return Ok(format!(
                    "{}{start}>{tag}</{name}>{}",
                    &xml[..before],
                    &xml[after..]
                ));
            }
            Event::Start(_) => depth += 1,
            Event::End(e) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let tag = key_tag(&prefix_of(e.name().into_inner()), key);
                    return Ok(format!("{}{tag}{}", &xml[..before], &xml[before..]));
                }
            }
            Event::Eof => return Err(()),
            _ => {}
        }
    }
}

fn key_tag(prefix: &str, key: &str) -> String {
    format!(
        r#"<{} name="CC_SHAPE" val="{}"/>"#,
        qualified(prefix, "tag"),
        esc(key)
    )
}

/// A notes page with these lines added after the notes it has, a paragraph each; a page with no
/// notes body is given one.
fn with_notes(xml: &str, lines: &[String]) -> Result<String, ()> {
    let scan = scan(xml)?;
    let body = scan.shapes.iter().find_map(|s| {
        let is_body = matches!(
            s.placeholder.as_ref().map(|t| t.as_deref()),
            Some(None | Some("body"))
        );
        s.tx.as_ref().filter(|_| is_body)
    });
    let mut out = xml.to_string();
    match body {
        Some(body) => {
            let el = |local: &str| qualified(&body.prefix, local);
            let paragraphs: String = lines
                .iter()
                .map(|l| {
                    format!(
                        "<{p}><{r}><{t}>{}</{t}></{r}></{p}>",
                        esc(&writable(l)),
                        p = el("p"),
                        r = el("r"),
                        t = el("t"),
                    )
                })
                .collect();
            out.insert_str(body.end, &paragraphs);
        }
        None => {
            let at = scan.tree_end.ok_or(())?;
            let paragraphs: String = lines
                .iter()
                .map(|l| format!("<a:p><a:r><a:t>{}</a:t></a:r></a:p>", esc(&writable(l))))
                .collect();
            // Written with its own namespaces, whatever prefixes the page uses.
            let shape = notes_body(&paragraphs).replacen("<p:sp>", &format!("<p:sp {}>", ns()), 1);
            out.insert_str(at, &shape);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_reads_in_the_notes_with_what_was_there_why_and_its_sources() {
        let revision = Revision::agent("2026-11-10T09:00:00Z");
        let because = Explanation {
            why: "the dates\nmoved".into(),
            sources: vec![crate::EvidenceRef {
                doc: "plan.docx".into(),
                start: 10,
                end: 40,
                snippet_hash: "ab".into(),
            }],
        };
        assert_eq!(
            change_line(
                &revision,
                "replaced the text of the body",
                Some("Two days.\n Then a report."),
                &because
            ),
            "Change by Causal Companion, 2026-11-10T09:00:00Z: replaced the text of the body. \
             Before: \"Two days. Then a report.\" Why: the dates moved. \
             It stands on plan.docx, characters 10 to 40."
        );
        assert_eq!(
            change_line(&revision, "added this slide", None, &"".into()),
            "Change by Causal Companion, 2026-11-10T09:00:00Z: added this slide."
        );
        let long = "x".repeat(BEFORE_LIMIT + 5);
        let line = change_line(
            &revision,
            "replaced the text of the title",
            Some(&long),
            &"".into(),
        );
        assert!(line.ends_with(&format!("{}\u{2026}\"", "x".repeat(BEFORE_LIMIT))));
        assert!(
            change_line(
                &revision,
                "replaced the text of shape 4",
                Some(" "),
                &"".into()
            )
            .ends_with("Before: no text.")
        );
    }

    #[test]
    fn a_tags_part_takes_the_key_beside_the_tags_it_has() {
        let open = r#"<p:tagLst xmlns:p="x"><p:tag name="OTHER" val="1"/></p:tagLst>"#;
        assert_eq!(
            with_tag(open, "7"),
            Ok(r#"<p:tagLst xmlns:p="x"><p:tag name="OTHER" val="1"/><p:tag name="CC_SHAPE" val="7"/></p:tagLst>"#.to_string())
        );
        assert_eq!(
            with_tag(r#"<p:tagLst xmlns:p="x"/>"#, "7"),
            Ok(r#"<p:tagLst xmlns:p="x"><p:tag name="CC_SHAPE" val="7"/></p:tagLst>"#.to_string())
        );
    }

    #[test]
    fn a_shape_is_given_its_tags_where_the_schema_has_custom_data() {
        let slide = |nv: &str| {
            format!(
                r#"<p:sld xmlns:a="{A}" xmlns:r="{R}" xmlns:p="{P}"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="4" name="s"/><p:cNvSpPr/>{nv}</p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p/></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
            )
        };
        let tagged = |nv: &str| {
            let xml = slide(nv);
            let scan = scan(&xml).expect("scans");
            let (start, end, with) =
                tag_edit(&scan.shapes[0], "rId9", scan.binds_r).expect("an edit");
            let mut out = xml.clone();
            out.replace_range(start..end, &with);
            let from = out.find("<p:nvPr").expect("nvPr");
            let to = out.find("</p:nvSpPr>").expect("its end");
            out[from..to].to_string()
        };
        let list = r#"<p:custDataLst><p:tags r:id="rId9"/></p:custDataLst>"#;
        assert_eq!(tagged("<p:nvPr/>"), format!("<p:nvPr>{list}</p:nvPr>"));
        assert_eq!(
            tagged(r#"<p:nvPr><p:ph idx="1"/><p:extLst><p:ext uri="u"/></p:extLst></p:nvPr>"#),
            format!(
                r#"<p:nvPr><p:ph idx="1"/>{list}<p:extLst><p:ext uri="u"/></p:extLst></p:nvPr>"#
            )
        );
        assert_eq!(
            tagged(r#"<p:nvPr><p:ph idx="1"/><p:custDataLst/></p:nvPr>"#),
            format!(r#"<p:nvPr><p:ph idx="1"/>{list}</p:nvPr>"#)
        );
        assert_eq!(
            tagged(r#"<p:nvPr><p:custDataLst><p:custData r:id="rId2"/></p:custDataLst></p:nvPr>"#),
            r#"<p:nvPr><p:custDataLst><p:custData r:id="rId2"/><p:tags r:id="rId9"/></p:custDataLst></p:nvPr>"#
        );
    }

    #[test]
    fn a_notes_page_with_no_body_is_given_one_and_keeps_what_it_has() {
        let page = format!(
            r#"<p:notes xmlns:a="{A}" xmlns:p="{P}"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="2" name="i"/><p:cNvSpPr/><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp></p:spTree></p:cSld></p:notes>"#
        );
        let noted = with_notes(&page, &["A change & why.".to_string()]).expect("notes");
        assert!(noted.contains(r#"<p:ph type="sldImg"/>"#));
        assert!(noted.contains("<a:t>A change &amp; why.</a:t>"));
        assert!(noted.ends_with("</p:sp></p:spTree></p:cSld></p:notes>"));
        assert!(scan(&noted).is_ok());
    }
}
