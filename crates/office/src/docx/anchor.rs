//! Claims the person put into their Word file from an answer (S166), entered in its citation map on save.
//!
//! The editor wraps each claim in a hidden bookmark (`_cc_<n>`) as it goes in; the file's map does not know
//! them yet. On save, each new anchor whose bookmark the saved file holds is entered in the map the file has,
//! beside every anchor it had, or in a new map when it has none. An anchor whose bookmark is not in the file
//! (the insertion was undone) is left out and said, so it can be entered on a later save.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::io::Cursor;

use quick_xml::NsReader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::package::{
    Rel, Types, elements, fresh_id, parse_rels, rebuild, relative, rels_part_for, root_in,
};
use super::read::{main_document_part, part};
use super::template::PROPS_TYPE;
use super::write::{MAP_PART, MAP_RELS_PART, OFFICE_REL, citations_part, map_props, map_rels};
use super::xml::{CITATIONS_NS, esc, text_hash, writable};
use crate::{Anchor, ClaimInput, OfficeError};

/// One claim put in by the editor: its bookmark's name, its anchor (id and evidence), the claim's text as
/// it went in, and the run that answered it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NewAnchor {
    pub bookmark: String,
    pub anchor: Anchor,
    pub text: String,
    pub run: Option<String>,
}

/// An answer as the editor puts it in at the cursor (S166): its text, a line a paragraph, and each claim's
/// anchor with the hidden bookmark the editor wraps it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertPlan {
    pub text: String,
    pub anchors: Vec<NewAnchor>,
}

/// Plans putting claims into a document whose bookmarks are `taken`: the claims grouped into paragraphs as a
/// response is filled (three a paragraph, each as it is written), and each given a bookmark `_cc_<n>`
/// numbered past every `_cc_` bookmark the document has, and an anchor id from the run and that name.
pub fn plan_insert(claims: &[ClaimInput], taken: &[String], run: &str) -> InsertPlan {
    let mut n = taken
        .iter()
        .filter_map(|t| {
            t.to_lowercase()
                .strip_prefix("_cc_")
                .and_then(|d| d.parse::<u64>().ok())
        })
        .max()
        .unwrap_or(0);
    let mut lines = Vec::new();
    let mut anchors = Vec::new();
    for chunk in claims.chunks(super::fill::CLAIMS_A_PARAGRAPH) {
        let mut line: Vec<String> = Vec::new();
        for c in chunk {
            let text = writable(c.text.trim()).replace('\n', " ");
            if text.is_empty() {
                continue;
            }
            n += 1;
            let bookmark = format!("_cc_{n}");
            anchors.push(NewAnchor {
                anchor: Anchor {
                    id: format!("{run}/{bookmark}"),
                    evidence: c.evidence.clone(),
                },
                bookmark,
                text: text.clone(),
                run: Some(run.to_string()),
            });
            line.push(text);
        }
        if !line.is_empty() {
            lines.push(line.join(" "));
        }
    }
    InsertPlan {
        text: lines.join("\n"),
        anchors,
    }
}

/// The file with its new anchors mapped, and which of them were (by bookmark name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorsMapped {
    pub bytes: Vec<u8>,
    pub mapped: Vec<String>,
}

/// Enters each new anchor whose bookmark the file holds, and the map does not list yet, in the file's
/// citation map. The text is hashed as it went in, so a claim edited before the save reads as edited.
/// Nothing else in the file changes; with nothing to map, the bytes come back as they were.
pub fn map_new_anchors(
    docx: &[u8],
    new: &[NewAnchor],
    harness: Option<String>,
) -> Result<AnchorsMapped, OfficeError> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).map_err(|_| OfficeError::NotAWordFile)?;
    let names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.into_owned())
        .collect();
    let main = main_document_part(&mut zip)?;
    let damaged = |p: &str| OfficeError::Damaged {
        part: p.to_string(),
    };
    let document = part(&mut zip, &main)?.ok_or(OfficeError::NotAWordFile)?;
    let held: BTreeSet<String> = elements(&document, "bookmarkStart")
        .map_err(|_| damaged(&main))?
        .into_iter()
        .filter_map(|a| a.get("name").cloned())
        .collect();
    let existing = find_map(&mut zip, &names)?;
    let listed: BTreeSet<String> = match &existing {
        Some((_, xml)) => elements(xml, "anchor")
            .map_err(|_| damaged(MAP_PART))?
            .into_iter()
            .filter_map(|a| a.get("bookmark").cloned())
            .collect(),
        None => BTreeSet::new(),
    };
    let todo: Vec<&NewAnchor> = new
        .iter()
        .filter(|a| held.contains(&a.bookmark) && !listed.contains(&a.bookmark))
        .collect();
    if todo.is_empty() {
        return Ok(AnchorsMapped {
            bytes: docx.to_vec(),
            mapped: vec![],
        });
    }

    let mut changed: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    match existing {
        Some((name, xml)) => {
            let spliced = splice(&xml, &todo).map_err(|_| damaged(&name))?;
            changed.insert(name, spliced.into_bytes());
        }
        None => {
            let types_xml =
                part(&mut zip, "[Content_Types].xml")?.ok_or(OfficeError::NotAWordFile)?;
            let mut types = Types::parse(&types_xml).map_err(|_| damaged("[Content_Types].xml"))?;
            let doc_rels_name = rels_part_for(&main);
            let mut doc_rels = match part(&mut zip, &doc_rels_name)? {
                Some(x) => parse_rels(&x).map_err(|_| damaged(&doc_rels_name))?,
                None => Vec::new(),
            };
            let map = citations_part(&anchors_xml(&todo, ""), &None, &harness);
            let props_name = (1..)
                .map(|n| format!("customXml/itemProps{n}.xml"))
                .find(|p| !names.contains(p))
                .unwrap_or_default();
            let props_target = props_name.trim_start_matches("customXml/").to_string();
            let id = fresh_id(&doc_rels);
            doc_rels.push(Rel::new(
                &id,
                &format!("{OFFICE_REL}/customXml"),
                &relative(&main, MAP_PART),
            ));
            types.set(&props_name, PROPS_TYPE);
            changed.insert(props_name, map_props(&map).into_bytes());
            changed.insert(MAP_RELS_PART.into(), map_rels(&props_target).into_bytes());
            changed.insert(MAP_PART.into(), map.into_bytes());
            changed.insert(
                doc_rels_name,
                super::package::rels_xml(&doc_rels).into_bytes(),
            );
            changed.insert("[Content_Types].xml".into(), types.xml().into_bytes());
        }
    }
    let bytes = rebuild(&mut zip, &changed, &BTreeSet::new())?;
    // Read back before it is handed over: a file whose anchors would not read is never written.
    super::read::read_anchors(&bytes)?;
    Ok(AnchorsMapped {
        bytes,
        mapped: todo.iter().map(|a| a.bookmark.clone()).collect(),
    })
}

/// The style a Word file's body text takes: its default paragraph style, by id (`Normal` in most files).
pub fn body_style(docx: &[u8]) -> Option<String> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).ok()?;
    let main = main_document_part(&mut zip).ok()?;
    let rels = part(&mut zip, &rels_part_for(&main)).ok()??;
    let target = parse_rels(&rels)
        .ok()?
        .into_iter()
        .find(|r| r.ty.ends_with("/relationships/styles"))?
        .target;
    let styles = part(&mut zip, &super::package::resolve(&main, &target)).ok()??;
    elements(&styles, "style")
        .ok()?
        .into_iter()
        .find(|s| {
            s.get("type").map(String::as_str) == Some("paragraph")
                && matches!(
                    s.get("default").map(String::as_str),
                    Some("1" | "true" | "on")
                )
        })
        .and_then(|s| s.get("styleId").cloned())
}

/// The citation map the file holds, found by its namespace as the reader finds it: its part's name and XML.
fn find_map(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    names: &[String],
) -> Result<Option<(String, String)>, OfficeError> {
    let mut candidates: Vec<&String> = names
        .iter()
        .filter(|n| n.starts_with("customXml/") && n.ends_with(".xml") && !n.contains("/_rels/"))
        .collect();
    candidates.sort();
    for name in candidates {
        if let Some(x) = part(zip, name)?
            && root_in(&x, CITATIONS_NS)
        {
            return Ok(Some((name.clone(), x)));
        }
    }
    Ok(None)
}

/// Each anchor as the writer writes it, its elements named with the map's own prefix (`""` for none),
/// and the run named on each, as these come from runs other than the map's.
fn anchors_xml(anchors: &[&NewAnchor], prefix: &str) -> String {
    let mut out = String::new();
    for a in anchors {
        let run = a
            .run
            .as_deref()
            .map(|r| format!(r#" run="{}""#, esc(r)))
            .unwrap_or_default();
        let _ = write!(
            out,
            r#"<{prefix}anchor id="{}" bookmark="{}" text-hash="{}"{run}>"#,
            esc(&a.anchor.id),
            esc(&a.bookmark),
            text_hash(&writable(&a.text))
        );
        for e in &a.anchor.evidence {
            let _ = write!(
                out,
                r#"<{prefix}evidence doc="{}" start="{}" end="{}" snippet-hash="{}"/>"#,
                esc(&e.doc),
                e.start,
                e.end,
                esc(&e.snippet_hash)
            );
        }
        let _ = write!(out, "</{prefix}anchor>");
    }
    out
}

/// The map with the new anchors added at its end, whatever prefix a save gave its elements.
fn splice(xml: &str, anchors: &[&NewAnchor]) -> Result<String, ()> {
    let mut reader = NsReader::from_str(xml);
    loop {
        let at = reader.buffer_position() as usize;
        match reader.read_event().map_err(|_| ())? {
            Event::Start(e) => {
                let qname = e.name().into_inner().to_string();
                let prefix = qname
                    .split_once(':')
                    .map(|(p, _)| format!("{p}:"))
                    .unwrap_or_default();
                let close = format!("</{qname}>");
                let end = xml.rfind(&close).ok_or(())?;
                return Ok(format!(
                    "{}{}{}",
                    &xml[..end],
                    anchors_xml(anchors, &prefix),
                    &xml[end..]
                ));
            }
            Event::Empty(e) => {
                // An empty map, `<citations …/>`: opened, filled and closed.
                let qname = e.name().into_inner().to_string();
                let prefix = qname
                    .split_once(':')
                    .map(|(p, _)| format!("{p}:"))
                    .unwrap_or_default();
                let end = reader.buffer_position() as usize;
                let open = xml[at..end].trim_end_matches("/>").trim_end();
                return Ok(format!(
                    "{}{open}>{}</{qname}>{}",
                    &xml[..at],
                    anchors_xml(anchors, &prefix),
                    &xml[end..]
                ));
            }
            Event::Eof => return Err(()),
            _ => {}
        }
    }
}
