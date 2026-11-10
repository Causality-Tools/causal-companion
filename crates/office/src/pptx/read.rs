//! Reads a deck's anchors back: each tagged shape is found by its `CC_SHAPE` tag, and each claim is
//! looked for inside its shape, in any one paragraph, by the hash and length the map recorded.

use std::collections::BTreeMap;
use std::io::Cursor;

use quick_xml::NsReader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::parts::{A, P};
use crate::docx::package::{Rel, Types, parse_rels, rels_part_for, resolve};
use crate::docx::read::{Mapped, attributes, citation_map, in_ns, part};
use crate::docx::xml::text_hash;
use crate::{AnchorState, OfficeError};

/// Reads the anchors of a `.pptx` written by [`crate::write_pptx`] and reports each one as standing
/// (its shape holds the claim's text unchanged), edited (the shape is there, the text is not) or gone
/// (the shape was deleted), in the order the map lists them.
pub fn read_deck_anchors(pptx: &[u8]) -> Result<Vec<AnchorState>, OfficeError> {
    anchor_states(pptx).map_err(super::in_deck_words)
}

fn anchor_states(pptx: &[u8]) -> Result<Vec<AnchorState>, OfficeError> {
    let mut zip =
        ZipArchive::new(Cursor::new(pptx)).map_err(|_| OfficeError::NotAPowerPointFile)?;
    let types = part(&mut zip, "[Content_Types].xml")?.ok_or(OfficeError::NotAPowerPointFile)?;
    let types = Types::parse(&types).map_err(|_| OfficeError::Damaged {
        part: "[Content_Types].xml".into(),
    })?;
    if !types.overrides.iter().any(|(_, t)| {
        t.contains(".presentationml.presentation.main")
            || t.contains(".presentationml.template.main")
    }) {
        return Err(OfficeError::NotAPowerPointFile);
    }
    let mapped = citation_map(&mut zip)?;
    let slides: Vec<String> = types
        .overrides
        .iter()
        .filter(|(_, t)| t.ends_with(".presentationml.slide+xml"))
        .map(|(p, _)| p.clone())
        .collect();
    // Each tagged shape's paragraphs, by its key.
    let mut shapes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for slide in slides {
        let Some(xml) = part(&mut zip, &slide)? else {
            continue;
        };
        let rels = match part(&mut zip, &rels_part_for(&slide))? {
            Some(r) => parse_rels(&r).map_err(|_| OfficeError::Damaged {
                part: rels_part_for(&slide),
            })?,
            None => Vec::new(),
        };
        for (key, paragraphs) in keyed_shapes(&mut zip, &slide, &xml, &rels)? {
            shapes.entry(key).or_default().extend(paragraphs);
        }
    }
    Ok(mapped.into_iter().map(|m| state(m, &shapes).0).collect())
}

/// One slide's tagged shapes: each one's key (its `CC_SHAPE` tag) and its paragraphs' text.
pub(super) fn keyed_shapes(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    slide: &str,
    xml: &str,
    rels: &[Rel],
) -> Result<Vec<(String, Vec<String>)>, OfficeError> {
    let found = tagged_shapes(xml).map_err(|_| OfficeError::Damaged {
        part: slide.to_string(),
    })?;
    let mut out = Vec::new();
    for (rel_id, paragraphs) in found {
        let Some(rel) = rels.iter().find(|r| r.id == rel_id) else {
            continue;
        };
        let tag_part = resolve(slide, &rel.target);
        let Some(tags) = part(zip, &tag_part)? else {
            continue;
        };
        if let Some(key) = shape_key(&tags).map_err(|_| OfficeError::Damaged { part: tag_part })? {
            out.push((key, paragraphs));
        }
    }
    Ok(out)
}

/// What became of a mapped claim among the tagged shapes, and its words when it still stands.
pub(super) fn state(
    m: Mapped,
    shapes: &BTreeMap<String, Vec<String>>,
) -> (AnchorState, Option<String>) {
    let Some(paragraphs) = shapes.get(&m.place) else {
        return (AnchorState::Gone { id: m.id }, None);
    };
    let len = m.length.unwrap_or(0) as usize;
    let found = paragraphs.iter().find_map(|p| {
        let chars: Vec<char> = p.chars().collect();
        if chars.len() < len {
            return None;
        }
        (0..=chars.len() - len).find_map(|i| {
            let window: String = chars[i..i + len].iter().collect();
            (text_hash(&window) == m.text_hash).then_some(window)
        })
    });
    match found {
        Some(text) => (AnchorState::Standing { id: m.id }, Some(text)),
        None => (AnchorState::Edited { id: m.id }, None),
    }
}

/// Each shape in the slide that carries tags: the tags relationship's id and its paragraphs' text.
fn tagged_shapes(xml: &str) -> Result<Vec<(String, Vec<String>)>, ()> {
    let mut out = Vec::new();
    let mut reader = NsReader::from_str(xml);
    // Within a shape: its tags relationship, its paragraphs so far, the paragraph being read.
    let mut shape: Option<(Option<String>, Vec<String>)> = None;
    let mut para: Option<String> = None;
    let mut in_text = false;
    let mut depth = 0usize;
    loop {
        let (ns, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (
                if in_ns(&ns, P) {
                    'p'
                } else if in_ns(&ns, A) {
                    'a'
                } else {
                    ' '
                },
                e,
            ),
            Err(_) => return Err(()),
        };
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let local = e.local_name().into_inner();
                let start = matches!(event, Event::Start(_));
                match (ns, local) {
                    ('p', "sp") if start && shape.is_none() => {
                        shape = Some((None, Vec::new()));
                        depth = 0;
                    }
                    ('p', "tags") => {
                        if let (Some(s), Some(id)) = (shape.as_mut(), attributes(e)?.remove("id")) {
                            s.0 = Some(id);
                        }
                    }
                    ('a', "p") if shape.is_some() => {
                        if start {
                            para = Some(String::new());
                        } else if let Some(s) = shape.as_mut() {
                            s.1.push(String::new());
                        }
                    }
                    ('a', "t") if start => in_text = true,
                    ('a', "br") => {
                        if let Some(p) = para.as_mut() {
                            p.push('\n');
                        }
                    }
                    _ => {}
                }
                if start && shape.is_some() {
                    depth += 1;
                }
            }
            Event::End(e) => {
                let local = e.local_name().into_inner();
                if shape.is_some() {
                    depth = depth.saturating_sub(1);
                }
                match (ns, local) {
                    ('a', "t") => in_text = false,
                    ('a', "p") => {
                        if let (Some(s), Some(p)) = (shape.as_mut(), para.take()) {
                            s.1.push(p);
                        }
                    }
                    ('p', "sp") if depth == 0 => {
                        if let Some((Some(rel), paragraphs)) = shape.take() {
                            out.push((rel, paragraphs));
                        }
                        shape = None;
                    }
                    _ => {}
                }
            }
            Event::Text(t) if in_text => {
                if let Some(p) = para.as_mut() {
                    p.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) if in_text => {
                if let Some(p) = para.as_mut() {
                    let s = match r.resolve_char_ref().map_err(|_| ())? {
                        Some(c) => c.to_string(),
                        None => quick_xml::escape::resolve_predefined_entity(r)
                            .ok_or(())?
                            .to_string(),
                    };
                    p.push_str(&s);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// The `CC_SHAPE` tag's value in a tags part, if it has one.
pub(crate) fn shape_key(xml: &str) -> Result<Option<String>, ()> {
    let mut reader = NsReader::from_str(xml);
    loop {
        match reader.read_resolved_event().map_err(|_| ())? {
            (ns, Event::Start(e) | Event::Empty(e))
                if in_ns(&ns, P) && e.local_name().into_inner() == "tag" =>
            {
                let mut a = attributes(&e)?;
                if a.get("name")
                    .is_some_and(|n| n.eq_ignore_ascii_case("CC_SHAPE"))
                {
                    return Ok(a.remove("val"));
                }
            }
            (_, Event::Eof) => return Ok(None),
            _ => {}
        }
    }
}
