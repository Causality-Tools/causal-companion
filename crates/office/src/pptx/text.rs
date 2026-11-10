//! A deck read as a source (S145): each slide in the deck's own order, with its title, its text in the
//! order of its shapes (groups included), its tables as Markdown rows and its speaker notes. A hidden
//! slide is read and says so; slide numbers drawn on the slide are left out.

use std::io::Cursor;

use quick_xml::NsReader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::parts::{A, P};
use crate::OfficeError;
use crate::docx::package::{Rel, parse_rels, rels_part_for, resolve};
use crate::docx::read::{attributes, in_ns, part};

/// One slide's text, as a page of the deck.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideText {
    /// The slide's number in the deck, from 1.
    pub number: u32,
    pub text: String,
}

/// Reads a `.pptx` deck's slides as text, in the deck's order.
pub fn deck_text(pptx: &[u8]) -> Result<Vec<SlideText>, OfficeError> {
    slides_text(pptx).map_err(super::in_deck_words)
}

fn slides_text(pptx: &[u8]) -> Result<Vec<SlideText>, OfficeError> {
    let mut zip =
        ZipArchive::new(Cursor::new(pptx)).map_err(|_| OfficeError::NotAPowerPointFile)?;
    Ok(slides_in(&mut zip)?
        .into_iter()
        .map(|s| SlideText {
            number: s.number,
            text: slide_page(s.number, &s.slide, &s.notes),
        })
        .collect())
}

/// One slide as the deck holds it: its number, its part and that part's relationships, what it says
/// and its notes.
pub(super) struct SlideRead {
    pub(super) number: u32,
    pub(super) part: String,
    pub(super) xml: String,
    pub(super) rels: Vec<Rel>,
    pub(super) slide: Slide,
    pub(super) notes: Vec<String>,
}

/// The deck's slides in its own order (`p:sldIdLst`), each read with its notes.
pub(super) fn slides_in(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
) -> Result<Vec<SlideRead>, OfficeError> {
    let root = part(zip, "_rels/.rels")?.ok_or(OfficeError::NotAPowerPointFile)?;
    let root = parse_rels(&root).map_err(|_| OfficeError::NotAPowerPointFile)?;
    let main = root
        .iter()
        .find(|r| r.ty.ends_with("/officeDocument"))
        .map(|r| resolve("", &r.target))
        .ok_or(OfficeError::NotAPowerPointFile)?;
    let presentation = part(zip, &main)?.ok_or(OfficeError::NotAPowerPointFile)?;
    let damaged = |part: &str| OfficeError::Damaged { part: part.into() };
    let slide_ids = slide_ids(&presentation).map_err(|_| OfficeError::NotAPowerPointFile)?;
    let rels = match part(zip, &rels_part_for(&main))? {
        Some(r) => parse_rels(&r).map_err(|_| damaged(&rels_part_for(&main)))?,
        None => Vec::new(),
    };
    let mut out = Vec::new();
    for (i, rel_id) in slide_ids.iter().enumerate() {
        let Some(rel) = rels.iter().find(|r| &r.id == rel_id) else {
            continue;
        };
        let slide_part = resolve(&main, &rel.target);
        let Some(xml) = part(zip, &slide_part)? else {
            continue;
        };
        let slide = read_slide(&xml, false).map_err(|_| damaged(&slide_part))?;
        let slide_rels = match part(zip, &rels_part_for(&slide_part))? {
            Some(r) => parse_rels(&r).map_err(|_| damaged(&rels_part_for(&slide_part)))?,
            None => Vec::new(),
        };
        let notes = match slide_rels.iter().find(|r| r.ty.ends_with("/notesSlide")) {
            Some(n) => {
                let notes_part = resolve(&slide_part, &n.target);
                match part(zip, &notes_part)? {
                    Some(x) => {
                        read_slide(&x, true)
                            .map_err(|_| damaged(&notes_part))?
                            .lines
                    }
                    None => Vec::new(),
                }
            }
            None => Vec::new(),
        };
        out.push(SlideRead {
            number: u32::try_from(i + 1).unwrap_or(u32::MAX),
            part: slide_part,
            xml,
            rels: slide_rels,
            slide,
            notes,
        });
    }
    Ok(out)
}

/// A slide's page: `## Slide 3: its title`, its lines, then its notes.
fn slide_page(number: u32, slide: &Slide, notes: &[String]) -> String {
    let hidden = if slide.hidden {
        " (a hidden slide)"
    } else {
        ""
    };
    let mut page = match &slide.title {
        Some(t) => format!("## Slide {number}{hidden}: {t}"),
        None => format!("## Slide {number}{hidden}"),
    };
    for line in &slide.lines {
        page.push('\n');
        page.push_str(line);
    }
    if !notes.is_empty() {
        page.push_str("\n\nNotes: ");
        page.push_str(&notes.join("\n"));
    }
    page
}

/// The relationship ids of the deck's slides, in the deck's order (`p:sldIdLst`).
fn slide_ids(presentation: &str) -> Result<Vec<String>, ()> {
    let mut reader = NsReader::from_str(presentation);
    let mut out = Vec::new();
    loop {
        match reader.read_resolved_event().map_err(|_| ())? {
            (ns, Event::Start(e) | Event::Empty(e))
                if in_ns(&ns, P) && e.local_name().into_inner() == "sldId" =>
            {
                // The slide's own `id` has no prefix; its relationship's `r:id` has one.
                for a in e.attributes() {
                    let a = a.map_err(|_| ())?;
                    if a.key.prefix().is_some() && a.key.local_name().into_inner() == "id" {
                        out.push(a.value.to_string());
                    }
                }
            }
            (_, Event::Eof) => break,
            _ => {}
        }
    }
    Ok(out)
}

/// What a slide (or its notes page) holds.
#[derive(Debug, Default)]
pub(super) struct Slide {
    pub(super) hidden: bool,
    pub(super) title: Option<String>,
    pub(super) lines: Vec<String>,
}

/// Reads a slide's shapes in order. On a notes page only the notes body is kept.
fn read_slide(xml: &str, notes: bool) -> Result<Slide, ()> {
    let mut reader = NsReader::from_str(xml);
    let mut slide = Slide::default();
    // The placeholder type of the shape being read, once its `p:ph` is seen ("" for none).
    let mut shape: Option<String> = None;
    let mut shape_lines: Vec<String> = Vec::new();
    let mut para: Option<String> = None;
    let mut in_text = false;
    // A table: its rows so far, the row and the cell being read.
    let mut table: Option<Vec<Vec<String>>> = None;
    let mut cell: Option<String> = None;
    let mut merged = false;
    loop {
        let (ns, event) = reader.read_resolved_event().map_err(|_| ())?;
        let (p, a) = (in_ns(&ns, P), in_ns(&ns, A));
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let local = e.local_name().into_inner();
                let empty = matches!(event, Event::Empty(_));
                match local {
                    "sld" if p => {
                        slide.hidden = attributes(e)?.get("show").is_some_and(|v| v == "0");
                    }
                    "sp" if p && !empty => {
                        shape = Some(String::new());
                        shape_lines.clear();
                    }
                    "ph" if p => {
                        if let Some(s) = shape.as_mut() {
                            *s = attributes(e)?
                                .get("type")
                                .cloned()
                                .unwrap_or_else(|| "body".into());
                        }
                    }
                    "tbl" if a && !empty => table = Some(Vec::new()),
                    "tr" if a && !empty => {
                        if let Some(t) = table.as_mut() {
                            t.push(Vec::new());
                        }
                    }
                    "tc" if a => {
                        let at = attributes(e)?;
                        merged = at.get("hMerge").is_some_and(|v| v == "1" || v == "true")
                            || at.get("vMerge").is_some_and(|v| v == "1" || v == "true");
                        if empty {
                            if let Some(row) = table.as_mut().and_then(|t| t.last_mut()) {
                                row.push(String::new());
                            }
                        } else {
                            cell = Some(String::new());
                        }
                    }
                    "p" if a && !empty => para = Some(String::new()),
                    "t" if a && !empty => in_text = true,
                    "br" if a => {
                        if let Some(p) = para.as_mut() {
                            p.push('\n');
                        }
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
            Event::End(e) => {
                let local = e.local_name().into_inner();
                match local {
                    "t" if a => in_text = false,
                    "p" if a => {
                        let text = para.take().unwrap_or_default();
                        let text = text.trim();
                        if text.is_empty() {
                            continue;
                        }
                        if let Some(c) = cell.as_mut() {
                            if !c.is_empty() {
                                c.push(' ');
                            }
                            c.push_str(&text.replace('\n', " "));
                        } else if shape.is_some() {
                            shape_lines.push(text.to_string());
                        }
                    }
                    "tc" if a => {
                        let text = cell.take().unwrap_or_default();
                        let text = if merged { String::new() } else { text };
                        if let Some(row) = table.as_mut().and_then(|t| t.last_mut()) {
                            row.push(text.replace('|', "\\|"));
                        }
                    }
                    "tbl" if a => {
                        if let Some(rows) = table.take() {
                            slide.lines.extend(markdown_table(&rows));
                        }
                    }
                    "sp" if p => {
                        let kind = shape.take().unwrap_or_default();
                        let lines = std::mem::take(&mut shape_lines);
                        match kind.as_str() {
                            // Notes pages hold the slide's image and number too; only the body is notes.
                            _ if notes => {
                                if kind == "body" {
                                    slide.lines.extend(lines);
                                }
                            }
                            "title" | "ctrTitle" if slide.title.is_none() && !lines.is_empty() => {
                                slide.title = Some(lines.join(" ").replace('\n', " "));
                            }
                            "sldNum" => {}
                            _ => slide.lines.extend(lines),
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(slide)
}

/// A table's rows as Markdown, the first row its header; rows with no text are left out.
fn markdown_table(rows: &[Vec<String>]) -> Vec<String> {
    let rows: Vec<&Vec<String>> = rows
        .iter()
        .filter(|r| r.iter().any(|c| !c.is_empty()))
        .collect();
    let mut out = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        out.push(format!("| {} |", row.join(" | ")));
        if i == 0 {
            out.push(format!("|{}", "---|".repeat(row.len())));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pptx/deck.pptx");
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    #[test]
    fn each_slide_is_read_in_the_decks_order_with_its_title_text_tables_and_notes() {
        let slides = deck_text(&sample()).expect("read");
        let pages: Vec<(u32, &str)> = slides.iter().map(|s| (s.number, s.text.as_str())).collect();
        assert_eq!(
            pages,
            [
                (
                    1,
                    "## Slide 1: Mobilisation plan\n\
                     Two days on site, then a written report.\n\
                     Travel & hotel are booked by the team.\n\
                     Day one: interviews\n\
                     Day two: workshop\n\
                     \n\
                     Notes: Say the dates aloud.\n\
                     Ask who books the room."
                ),
                (
                    2,
                    "## Slide 2: Costs\n\
                     | Item | Cost |\n\
                     |---|---|\n\
                     | Travel | 920 |\n\
                     | Hotel \\| two nights | 960 |\n\
                     | Total across both |  |"
                ),
                (3, "## Slide 3 (a hidden slide)\nAn idea set aside."),
            ]
        );
    }

    #[test]
    fn what_is_not_a_deck_is_refused() {
        assert_eq!(
            deck_text(b"PK not a zip"),
            Err(OfficeError::NotAPowerPointFile)
        );
        assert_eq!(deck_text(b""), Err(OfficeError::NotAPowerPointFile));
    }
}
