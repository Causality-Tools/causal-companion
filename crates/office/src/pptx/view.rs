//! A deck read for the app to show (S090): each slide in the deck's own order with its title, its
//! text, its pictures, its speaker notes and its sources. A slide's text and notes are read as they
//! are for a source (S145); its pictures are the files its `p:pic` shapes embed, found through the
//! slide's relationships; its sources are the claims the citation map anchors in its tagged shapes,
//! each standing or edited, with the spans it stands on; a claim whose shape is gone is on no slide,
//! and is not listed. A deck the app did not write has no map, and so no sources beyond what its
//! notes say.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use quick_xml::NsReader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::parts::{A, P};
use super::read::{keyed_shapes, state};
use super::text::slides_in;
use crate::docx::package::{Types, resolve};
use crate::docx::read::{attributes, citation_map, in_ns, part};
use crate::{AnchorState, EvidenceRef, OfficeError};

/// The most of one picture that is read: a larger one is named, with no bytes.
const PICTURE_LIMIT: u64 = 32 * 1024 * 1024;

/// One slide of a deck, as the app shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckSlide {
    /// The slide's number in the deck, from 1.
    pub number: u32,
    /// Hidden from the show; still read, and shown saying so.
    pub hidden: bool,
    pub title: Option<String>,
    /// Its text in the order of its shapes, a line a paragraph; a table as Markdown rows.
    pub lines: Vec<String>,
    /// Its speaker notes, a line a paragraph: where the sources of a deck the app wrote are listed.
    pub notes: Vec<String>,
    pub pictures: Vec<SlidePicture>,
    /// The claims anchored on this slide, in the order the map lists them.
    pub claims: Vec<SlideClaim>,
}

/// A picture a slide embeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlidePicture {
    /// The file's name in the deck (`image1.png`).
    pub name: String,
    /// Its media type as the deck declares it, or as its extension says.
    pub media_type: String,
    /// What the deck says the picture shows (its alternative text), when it says.
    pub description: Option<String>,
    /// The file's bytes; empty when it is over the limit or cannot be read.
    pub bytes: Vec<u8>,
}

/// A claim anchored on a slide: how it stands, its words while it stands, and its sources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideClaim {
    pub state: AnchorState,
    pub text: Option<String>,
    pub evidence: Vec<EvidenceRef>,
}

/// Reads a `.pptx` deck's slides for showing, in the deck's order.
pub fn deck_view(pptx: &[u8]) -> Result<Vec<DeckSlide>, OfficeError> {
    slides(pptx).map_err(super::in_deck_words)
}

fn slides(pptx: &[u8]) -> Result<Vec<DeckSlide>, OfficeError> {
    let mut zip =
        ZipArchive::new(Cursor::new(pptx)).map_err(|_| OfficeError::NotAPowerPointFile)?;
    let read = slides_in(&mut zip)?;
    let types = match part(&mut zip, "[Content_Types].xml")? {
        Some(t) => Types::parse(&t).unwrap_or_default(),
        None => Types::default(),
    };
    // A deck the app did not write has no map; one whose map is damaged says so.
    let mapped = match citation_map(&mut zip) {
        Ok(m) => m,
        Err(OfficeError::NoAnchorMap) => Vec::new(),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    let mut placed: Vec<Vec<(String, Vec<String>)>> = Vec::new();
    for s in &read {
        placed.push(keyed_shapes(&mut zip, &s.part, &s.xml, &s.rels)?);
    }
    // A claim's shape is looked for across the deck, as the anchors are read; it is listed on the slide
    // that holds its shape. A claim whose shape is gone is on no slide, and is not listed.
    let mut all: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, paragraphs) in placed.iter().flatten() {
        all.entry(key.clone())
            .or_default()
            .extend(paragraphs.iter().cloned());
    }
    let mut claims: Vec<Vec<SlideClaim>> = read.iter().map(|_| Vec::new()).collect();
    for m in mapped {
        let Some(at) = placed
            .iter()
            .position(|shapes| shapes.iter().any(|(key, _)| key == &m.place))
        else {
            continue;
        };
        let evidence = m.evidence.clone();
        let (state, text) = state(m, &all);
        claims[at].push(SlideClaim {
            state,
            text,
            evidence,
        });
    }
    for (s, claims) in read.into_iter().zip(claims) {
        let damaged = || OfficeError::Damaged {
            part: s.part.clone(),
        };
        let mut pictures = Vec::new();
        for (rel_id, description) in pictures_of(&s.xml).map_err(|()| damaged())? {
            let Some(rel) = s.rels.iter().find(|r| r.id == rel_id) else {
                continue;
            };
            // A picture linked from outside the deck is not fetched: the deck does not hold it.
            if rel.mode.as_deref() == Some("External") {
                continue;
            }
            let file = resolve(&s.part, &rel.target);
            let name = file.rsplit('/').next().unwrap_or(&file).to_string();
            pictures.push(SlidePicture {
                media_type: media_type(&types, &file),
                description: description.filter(|d| !d.trim().is_empty()),
                bytes: bytes_of(&mut zip, &file),
                name,
            });
        }
        out.push(DeckSlide {
            number: s.number,
            hidden: s.slide.hidden,
            title: s.slide.title,
            lines: s.slide.lines,
            notes: s.notes,
            pictures,
            claims,
        });
    }
    Ok(out)
}

/// A media file's bytes, or none when it is missing, unreadable or over the limit.
fn bytes_of(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Vec<u8> {
    let Ok(mut file) = zip.by_name(name) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    match (&mut file).take(PICTURE_LIMIT + 1).read_to_end(&mut bytes) {
        Ok(_) if bytes.len() as u64 <= PICTURE_LIMIT => bytes,
        _ => Vec::new(),
    }
}

/// A media file's type: the deck's own word for the part or its extension, else the extension's usual one.
fn media_type(types: &Types, file: &str) -> String {
    if let Some(t) = types.of(file) {
        return t.to_string();
    }
    let ext = file
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if let Some((_, t)) = types
        .defaults
        .iter()
        .find(|(e, _)| e.eq_ignore_ascii_case(&ext))
    {
        return t.clone();
    }
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
    .to_string()
}

/// Each picture shape in the slide, in order: its embedded file's relationship id and its description.
fn pictures_of(xml: &str) -> Result<Vec<(String, Option<String>)>, ()> {
    let mut reader = NsReader::from_str(xml);
    let mut out = Vec::new();
    // Within a `p:pic`: its description, and how deep the reader is inside it.
    let mut pic: Option<(Option<String>, usize)> = None;
    loop {
        let (ns, event) = reader.read_resolved_event().map_err(|_| ())?;
        let (p, a) = (in_ns(&ns, P), in_ns(&ns, A));
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let local = e.local_name().into_inner();
                let start = matches!(event, Event::Start(_));
                match local {
                    "pic" if p && start && pic.is_none() => pic = Some((None, 0)),
                    "cNvPr" if p => {
                        if let Some((description, _)) = pic.as_mut() {
                            *description = attributes(e)?.remove("descr");
                        }
                    }
                    "blip" if a => {
                        if let Some((description, _)) = pic.as_ref() {
                            // `r:embed` holds the file in the deck; `r:link` alone points outside it.
                            let mut embed = None;
                            for at in e.attributes() {
                                let at = at.map_err(|_| ())?;
                                if at.key.prefix().is_some()
                                    && at.key.local_name().into_inner() == "embed"
                                {
                                    embed = Some(at.value.to_string());
                                }
                            }
                            if let Some(id) = embed {
                                out.push((id, description.clone()));
                            }
                        }
                    }
                    _ => {}
                }
                if start && let Some((_, depth)) = pic.as_mut() {
                    *depth += 1;
                }
            }
            Event::End(_) => {
                if let Some((_, depth)) = pic.as_mut() {
                    *depth -= 1;
                    if *depth == 0 {
                        pic = None;
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}
