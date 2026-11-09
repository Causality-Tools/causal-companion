//! Filling a response document's slots (S148): each answer written plainly into its slot, in the slot's
//! own paragraph style, each claim in a citation anchor; a slot the project could not answer left empty,
//! with a comment saying what is missing.
//!
//! The file is otherwise kept as it is: every part the filler does not change is copied unchanged, a
//! slot that already holds text is not touched, and the paragraphs it writes into keep their own
//! properties. The answer goes into the slot's first answer paragraph (a placeholder's text and a
//! content control's placeholder are replaced), further paragraphs of it follow with the same properties,
//! and a slot with no space of its own (a heading with nothing under it) gets plain paragraphs after its
//! label. Anchors are numbered past the bookmarks the file has.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::io::Cursor;

use quick_xml::NsReader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::package::{
    Rel, Types, fresh_id, parse_rels, rebuild, relative, rels_part_for, rels_xml, resolve,
    stale_maps,
};
use super::read::{attributes, in_ns, main_document_part, part};
use super::slots::Slot;
use super::template::PROPS_TYPE;
use super::update::{COMMENTS_TYPE, comment_xml, comments_layout};
use super::write::{MAP_PART, MAP_RELS_PART, OFFICE_REL, citations_part, map_props, map_rels, run};
use super::xml::{W_NS, esc, text_hash, writable};
use crate::{ClaimInput, Explanation, OfficeError, Revision};

/// One slot's answer: its claims in order, each with its evidence; or none, and what is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotAnswer {
    pub slot: Slot,
    pub claims: Vec<ClaimInput>,
    /// Said in a comment on the slot's label when no claim answers it.
    pub missing: Option<String>,
}

/// What the filler did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filled {
    pub bytes: Vec<u8>,
    /// Slots written into, and the anchors written.
    pub answered: usize,
    pub anchors: usize,
    /// Slots left empty, with a comment.
    pub left_empty: usize,
    /// Slots that held text already, and were kept as they were.
    pub kept: usize,
}

/// Claims a paragraph holds before the next starts.
pub(crate) const CLAIMS_A_PARAGRAPH: usize = 3;

/// Fills a response document's slots and returns the new file; the original bytes are not touched.
pub fn fill_slots(
    docx: &[u8],
    answers: &[SlotAnswer],
    revision: &Revision,
    run_id: Option<String>,
    harness: Option<String>,
) -> Result<Filled, OfficeError> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).map_err(|_| OfficeError::NotAWordFile)?;
    let names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.into_owned())
        .collect();
    let main = main_document_part(&mut zip)?;
    let document = part(&mut zip, &main)?.ok_or(OfficeError::NotAWordFile)?;
    let damaged = |p: &str| OfficeError::Damaged {
        part: p.to_string(),
    };
    let layout = layout(&document).map_err(|_| damaged(&main))?;

    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut map = String::new();
    let mut bookmark = layout.max_bookmark;
    let mut comments: Vec<(u64, Explanation)> = Vec::new();
    let mut next_comment = layout.max_comment;
    let (mut answered, mut left_empty, mut kept, mut anchors) = (0, 0, 0, 0);
    for (k, a) in answers.iter().enumerate() {
        let slot = &a.slot;
        if !slot.existing.trim().is_empty() {
            kept += 1;
            continue;
        }
        let paragraph = |i: u32| layout.paragraphs.get(i as usize).copied();
        if a.claims.is_empty() {
            // No answer: a comment on the slot's label, or on its space when it has no label.
            let Some(at) = slot
                .label_paragraph
                .or_else(|| slot.answer_paragraphs.first().copied())
                .and_then(paragraph)
            else {
                continue;
            };
            next_comment += 1;
            let id = next_comment;
            let (open, close) = comment_marks(&document[at.start..at.end], at.empty, id);
            edits.push((at.start, at.end, format!("{open}{close}")));
            comments.push((
                id,
                Explanation {
                    why: a.missing.clone().unwrap_or_else(|| {
                        "Not answered: the project holds nothing that answers this.".into()
                    }),
                    sources: Vec::new(),
                },
            ));
            left_empty += 1;
            continue;
        }
        // The answer's paragraphs: claims grouped, each claim in a bookmark of its own.
        let mut groups: Vec<String> = Vec::new();
        for chunk in a.claims.chunks(CLAIMS_A_PARAGRAPH) {
            let mut runs = String::new();
            for (i, c) in chunk.iter().enumerate() {
                let text = writable(c.text.trim());
                if text.is_empty() {
                    continue;
                }
                if i > 0 {
                    run(&mut runs, " ");
                }
                bookmark += 1;
                anchors += 1;
                let n = bookmark;
                let _ = write!(runs, r#"<w:bookmarkStart w:id="{n}" w:name="_cc_{n}"/>"#);
                run(&mut runs, &text);
                let _ = write!(runs, r#"<w:bookmarkEnd w:id="{n}"/>"#);
                let _ = write!(
                    map,
                    r#"<anchor id="slot-{}-claim-{}" bookmark="_cc_{n}" text-hash="{}">"#,
                    k + 1,
                    anchors,
                    text_hash(&text)
                );
                for e in &c.evidence {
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
            if !runs.is_empty() {
                groups.push(runs);
            }
        }
        match slot.answer_paragraphs.first().copied().and_then(paragraph) {
            Some(at) => {
                let original = &document[at.start..at.end];
                let (start_tag, ppr) = start_and_properties(original, at.empty);
                let xml: String = groups
                    .iter()
                    .map(|runs| format!("{start_tag}{ppr}{runs}</w:p>"))
                    .collect();
                edits.push((at.start, at.end, xml));
                // A content control shows its own text from now on, not its placeholder.
                if let Some((s, e)) = placeholder_flag(&document, at.start) {
                    edits.push((s, e, String::new()));
                }
            }
            None => {
                let Some(label) = slot.label_paragraph.and_then(paragraph) else {
                    continue;
                };
                let xml: String = groups
                    .iter()
                    .map(|runs| format!("<w:p>{runs}</w:p>"))
                    .collect();
                edits.push((label.end, label.end, xml));
            }
        }
        answered += 1;
    }
    edits.sort_by_key(|(s, e, _)| (*s, *e));
    let mut out = String::with_capacity(document.len() + map.len());
    let mut at = 0;
    for (s, e, x) in &edits {
        if *s < at {
            return Err(damaged(&main));
        }
        out.push_str(&document[at..*s]);
        out.push_str(x);
        at = *e;
    }
    out.push_str(&document[at..]);

    let mut changed: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut removed: BTreeSet<String> = BTreeSet::new();
    let types_xml = part(&mut zip, "[Content_Types].xml")?.ok_or(OfficeError::NotAWordFile)?;
    let mut types = Types::parse(&types_xml).map_err(|_| damaged("[Content_Types].xml"))?;
    let doc_rels_name = rels_part_for(&main);
    let mut doc_rels = match part(&mut zip, &doc_rels_name)? {
        Some(x) => parse_rels(&x).map_err(|_| damaged(&doc_rels_name))?,
        None => Vec::new(),
    };
    if anchors > 0 {
        // A map the file held before goes; the new one maps every anchor written.
        removed.extend(stale_maps(&mut zip, &names)?);
        doc_rels.retain(|r| r.mode.is_some() || !removed.contains(&resolve(&main, &r.target)));
        types.overrides.retain(|(p, _)| !removed.contains(p));
        let map = citations_part(&map, &run_id, &harness);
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
    }
    if !comments.is_empty() {
        let existing = doc_rels
            .iter()
            .find(|r| r.ty.ends_with("/relationships/comments"))
            .map(|r| resolve(&main, &r.target));
        let (name, xml) = match existing {
            Some(name) => {
                let xml = part(&mut zip, &name)?.ok_or_else(|| damaged(&name))?;
                (name, Some(xml))
            }
            None => (resolve(&main, "comments.xml"), None),
        };
        let body = match xml {
            Some(x) => {
                let (_, root_end, prefix) = comments_layout(&x).map_err(|_| damaged(&name))?;
                let added: String = comments
                    .iter()
                    .map(|(id, e)| comment_xml(&prefix, *id, e, revision))
                    .collect();
                format!("{}{added}{}", &x[..root_end], &x[root_end..])
            }
            None => {
                let rel_id = fresh_id(&doc_rels);
                let target = name
                    .rsplit('/')
                    .next()
                    .unwrap_or("comments.xml")
                    .to_string();
                doc_rels.push(Rel::new(
                    &rel_id,
                    &format!("{OFFICE_REL}/comments"),
                    &target,
                ));
                types.set(&name, COMMENTS_TYPE);
                let added: String = comments
                    .iter()
                    .map(|(id, e)| comment_xml("w:", *id, e, revision))
                    .collect();
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments xmlns:w="{W_NS}">{added}</w:comments>"#
                )
            }
        };
        changed.insert(name, body.into_bytes());
    }
    changed.insert(main, out.into_bytes());
    changed.insert(doc_rels_name, rels_xml(&doc_rels).into_bytes());
    changed.insert("[Content_Types].xml".into(), types.xml().into_bytes());
    let bytes = rebuild(&mut zip, &changed, &removed)?;
    // The file is read back before it is handed over: one that would not read is never written.
    super::markup::read_markup(&bytes)?;
    Ok(Filled {
        bytes,
        answered,
        anchors,
        left_empty,
        kept,
    })
}

/// One paragraph's place in the main part, by its order (counted as the slot finder counts them).
#[derive(Debug, Clone, Copy)]
struct At {
    start: usize,
    end: usize,
    /// Written as `<w:p/>`, with nothing inside.
    empty: bool,
}

struct Layout {
    paragraphs: Vec<At>,
    max_bookmark: u64,
    max_comment: u64,
}

fn layout(document: &str) -> Result<Layout, ()> {
    let mut paragraphs: Vec<At> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let (mut max_bookmark, mut max_comment) = (0u64, 0u64);
    let mut in_fallback = 0usize;
    let mut reader = NsReader::from_str(document);
    loop {
        let before = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        let (is_w, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, W_NS), e),
            Err(_) => return Err(()),
        };
        let after = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let local = e.local_name().into_inner();
                let is_start = matches!(event, Event::Start(_));
                if local == "Fallback" {
                    in_fallback += usize::from(is_start);
                    continue;
                }
                if !is_w || in_fallback > 0 {
                    continue;
                }
                match local {
                    "p" if is_start => {
                        open.push(paragraphs.len());
                        paragraphs.push(At {
                            start: before,
                            end: before,
                            empty: false,
                        });
                    }
                    "p" => paragraphs.push(At {
                        start: before,
                        end: after,
                        empty: true,
                    }),
                    "bookmarkStart" => {
                        if let Some(id) = attributes(e)?.get("id").and_then(|v| v.parse().ok()) {
                            max_bookmark = max_bookmark.max(id);
                        }
                    }
                    "commentRangeStart" | "commentReference" => {
                        if let Some(id) = attributes(e)?.get("id").and_then(|v| v.parse().ok()) {
                            max_comment = max_comment.max(id);
                        }
                    }
                    _ => {}
                }
            }
            Event::End(e) => {
                let local = e.local_name().into_inner();
                if local == "Fallback" {
                    in_fallback = in_fallback.saturating_sub(1);
                    continue;
                }
                if is_w
                    && in_fallback == 0
                    && local == "p"
                    && let Some(i) = open.pop()
                {
                    paragraphs[i].end = after;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(Layout {
        paragraphs,
        max_bookmark,
        max_comment,
    })
}

/// A paragraph's start tag (opened, for an empty `<w:p/>`), its properties, and what follows them (its
/// runs), to write a new paragraph in the same style.
fn start_and_properties(original: &str, empty: bool) -> (String, String) {
    let (tag, ppr, _) = split_paragraph(original, empty);
    (tag, ppr)
}

fn split_paragraph(original: &str, empty: bool) -> (String, String, String) {
    let tag_end = original.find('>').map_or(original.len(), |i| i + 1);
    let tag = &original[..tag_end];
    if empty {
        let open = format!("{}>", tag.trim_end_matches("/>").trim_end());
        return (open, String::new(), String::new());
    }
    let inner = original[tag_end..]
        .strip_suffix("</w:p>")
        .unwrap_or(&original[tag_end..])
        .trim_start();
    let ppr_len = if inner.starts_with("<w:pPr/>") {
        "<w:pPr/>".len()
    } else if inner.starts_with("<w:pPr>") || inner.starts_with("<w:pPr ") {
        inner.find("</w:pPr>").map_or(0, |c| c + "</w:pPr>".len())
    } else {
        0
    };
    (
        tag.to_string(),
        inner[..ppr_len].to_string(),
        inner[ppr_len..].to_string(),
    )
}

/// A comment's range marks around a paragraph's content, and its reference at the end: the paragraph
/// rewritten whole.
fn comment_marks(original: &str, empty: bool, id: u64) -> (String, String) {
    let (start_tag, ppr, inner) = split_paragraph(original, empty);
    (
        format!(r#"{start_tag}{ppr}<w:commentRangeStart w:id="{id}"/>{inner}"#),
        format!(
            r#"<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r></w:p>"#
        ),
    )
}

/// The placeholder flag of the content control around the paragraph at `at`, if it shows one.
fn placeholder_flag(document: &str, at: usize) -> Option<(usize, usize)> {
    let before = &document[..at];
    let sdt = before
        .rfind("<w:sdt>")
        .or_else(|| before.rfind("<w:sdt "))?;
    // The control must still be open: no end of it between its start and the paragraph.
    if before[sdt..].contains("</w:sdt>") {
        return None;
    }
    let flag = before[sdt..].find("<w:showingPlcHdr/>")?;
    Some((sdt + flag, sdt + flag + "<w:showingPlcHdr/>".len()))
}
