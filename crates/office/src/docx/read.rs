//! Reads a `.docx` back and reports what became of each citation anchor.
//!
//! The citation map is found by its namespace among the custom XML parts, not by its name, because
//! Word renames custom XML parts (`customXml/item1.xml`) when it saves. Each anchor's bookmark is found
//! by name; the text between its start and its end is hashed as the writer hashed it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read};

use quick_xml::NsReader;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use zip::ZipArchive;

use super::package::elements;
use super::xml::{CITATIONS_NS, W_NS, text_hash};
use crate::{AnchorState, OfficeError};

/// The most any one XML part may hold when read: a guard against a file that unpacks without end.
const PART_LIMIT: u64 = 256 * 1024 * 1024;

/// One anchor as the map lists it.
pub(crate) struct Mapped {
    pub(crate) id: String,
    /// Where the claim is: the bookmark's name in Word, the shape's key in a deck.
    pub(crate) place: String,
    /// The claim's length in characters (decks only, where the claim is found inside its shape).
    pub(crate) length: Option<u64>,
    pub(crate) text_hash: String,
    /// The spans the claim stands on, as the map lists them (S166's margin opens them).
    pub(crate) evidence: Vec<crate::EvidenceRef>,
}

/// Reads the anchors of a `.docx` written by [`crate::write_docx`] and reports each one as standing
/// (bookmark present, text unchanged), edited (present, text changed) or gone (bookmark missing), in
/// the order the map lists them.
pub fn read_anchors(docx: &[u8]) -> Result<Vec<AnchorState>, OfficeError> {
    Ok(read_anchored_claims(docx)?
        .into_iter()
        .map(|c| c.state)
        .collect())
}

/// One claim anchored in a `.docx` the app wrote, as the file reads now: its anchor's state, and the text
/// between its bookmark's start and end when both are there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchoredClaim {
    pub state: AnchorState,
    pub text: Option<String>,
    /// Where the claim is: its bookmark's name in Word.
    pub bookmark: String,
    /// The spans it stands on, as the map lists them.
    pub evidence: Vec<crate::EvidenceRef>,
}

/// [`read_anchors`], with each claim's text as the file now has it (S095 scores a response by it).
pub fn read_anchored_claims(docx: &[u8]) -> Result<Vec<AnchoredClaim>, OfficeError> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).map_err(|_| OfficeError::NotAWordFile)?;
    let main = main_document_part(&mut zip)?;
    let mapped = citation_map(&mut zip)?;
    let document = part(&mut zip, &main)?.ok_or(OfficeError::NotAWordFile)?;
    let found =
        bookmarked_text(&document, &mapped).map_err(|_| OfficeError::Damaged { part: main })?;
    Ok(mapped
        .into_iter()
        .map(|m| {
            let text = found.get(&m.place).cloned().flatten();
            let state = match found.get(&m.place) {
                None => AnchorState::Gone { id: m.id },
                Some(Some(text)) if text_hash(text) == m.text_hash => {
                    AnchorState::Standing { id: m.id }
                }
                // A changed text, or a bookmark whose end is missing: either way the claim is not
                // vouched for.
                Some(_) => AnchorState::Edited { id: m.id },
            };
            AnchoredClaim {
                state,
                text,
                bookmark: m.place,
                evidence: m.evidence,
            }
        })
        .collect())
}

/// One part's text, `None` when the package has no such part.
pub(crate) fn part(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
) -> Result<Option<String>, OfficeError> {
    let damaged = || OfficeError::Damaged {
        part: name.to_string(),
    };
    let mut file = match zip.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err(damaged()),
    };
    let mut bytes = Vec::new();
    (&mut file)
        .take(PART_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| damaged())?;
    if bytes.len() as u64 > PART_LIMIT {
        return Err(damaged());
    }
    // A byte-order mark is legal before a part's XML, but the reader counts its places after it, and every
    // edit made by place would land that much early: it is left out, and a part written again goes without.
    let text = String::from_utf8(bytes).map_err(|_| damaged())?;
    Ok(Some(match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_string(),
        None => text,
    }))
}

/// The main document part, from the package relationships; refuses a package that is not Word's.
pub(crate) fn main_document_part(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
) -> Result<String, OfficeError> {
    let types = part(zip, "[Content_Types].xml")?.ok_or(OfficeError::NotAWordFile)?;
    let rels = part(zip, "_rels/.rels")?.ok_or(OfficeError::NotAWordFile)?;
    let target = elements(&rels, "Relationship")
        .map_err(|_| OfficeError::Damaged {
            part: "_rels/.rels".into(),
        })?
        .into_iter()
        .find(|r| {
            r.get("Type")
                .is_some_and(|t| t.ends_with("/officeDocument/2006/relationships/officeDocument"))
        })
        .and_then(|r| r.get("Target").cloned())
        .ok_or(OfficeError::NotAWordFile)?;
    let main = target.trim_start_matches('/').to_string();
    let is_word = elements(&types, "Override")
        .map_err(|_| OfficeError::Damaged {
            part: "[Content_Types].xml".into(),
        })?
        .iter()
        .any(|o| {
            o.get("PartName").map(|p| p.trim_start_matches('/')) == Some(main.as_str())
                && o.get("ContentType")
                    .is_some_and(|t| t.contains(".wordprocessingml."))
        });
    if is_word {
        Ok(main)
    } else {
        Err(OfficeError::NotAWordFile)
    }
}

/// The citation map: the first custom XML part whose root is in the map's namespace.
pub(crate) fn citation_map(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
) -> Result<Vec<Mapped>, OfficeError> {
    let mut candidates: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.into_owned())
        .filter(|n| n.starts_with("customXml/") && n.ends_with(".xml") && !n.contains("/_rels/"))
        .collect();
    candidates.sort();
    for name in candidates {
        let Some(text) = part(zip, &name)? else {
            continue;
        };
        match parse_map(&text) {
            Ok(Some(mapped)) => return Ok(mapped),
            Ok(None) => continue,
            Err(()) => return Err(OfficeError::Damaged { part: name }),
        }
    }
    Err(OfficeError::NoAnchorMap)
}

/// `Ok(None)` when the part is some other custom XML; `Err` when it is the map and is malformed.
pub(crate) fn parse_map(text: &str) -> Result<Option<Vec<Mapped>>, ()> {
    let mut reader = NsReader::from_str(text);
    let mut is_map = None;
    let mut mapped = Vec::new();
    loop {
        let (ns, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, CITATIONS_NS), e),
            // Some other part that does not parse is not ours to judge; the map that does not is damaged.
            Err(_) => {
                return if is_map == Some(true) {
                    Err(())
                } else {
                    Ok(None)
                };
            }
        };
        match event {
            Event::Start(e) | Event::Empty(e) => {
                let local = e.local_name().into_inner();
                match is_map {
                    None if !(ns && local == "citations") => return Ok(None),
                    None => is_map = Some(true),
                    Some(_) if ns && local == "anchor" => {
                        let a = attributes(&e)?;
                        let get = |k: &str| a.get(k).cloned().ok_or(());
                        mapped.push(Mapped {
                            id: get("id")?,
                            place: get("bookmark").or_else(|_| get("shape"))?,
                            length: a.get("length").and_then(|l| l.parse().ok()),
                            text_hash: get("text-hash")?,
                            evidence: Vec::new(),
                        });
                    }
                    Some(_) if ns && local == "evidence" => {
                        let a = attributes(&e)?;
                        if let Some(last) = mapped.last_mut() {
                            last.evidence.push(crate::EvidenceRef {
                                doc: a.get("doc").cloned().unwrap_or_default(),
                                start: a.get("start").and_then(|s| s.parse().ok()).unwrap_or(0),
                                end: a.get("end").and_then(|s| s.parse().ok()).unwrap_or(0),
                                snippet_hash: a.get("snippet-hash").cloned().unwrap_or_default(),
                            });
                        }
                    }
                    Some(_) => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(is_map.map(|_| mapped))
}

pub(crate) fn in_ns(ns: &ResolveResult<'_>, want: &str) -> bool {
    matches!(ns, ResolveResult::Bound(n) if n.0 == want)
}

/// Each mapped bookmark found in the document: `Some(text)` when it closes, `None` when its end is missing.
fn bookmarked_text(
    document: &str,
    mapped: &[Mapped],
) -> Result<HashMap<String, Option<String>>, ()> {
    let wanted: HashSet<&str> = mapped.iter().map(|m| m.place.as_str()).collect();
    let mut found: HashMap<String, Option<String>> = HashMap::new();
    // Open bookmarks by their `w:id`: the bookmark's name and the text read so far.
    let mut open: BTreeMap<String, (String, String)> = BTreeMap::new();
    let push = |open: &mut BTreeMap<String, (String, String)>, s: &str| {
        for (_, text) in open.values_mut() {
            text.push_str(s);
        }
    };
    let (mut in_run, mut in_fallback, mut in_text) = (0usize, 0usize, false);
    let mut reader = NsReader::from_str(document);
    loop {
        let (is_w, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, W_NS), e),
            Err(_) => return Err(()),
        };
        let (element, empty) = match &event {
            Event::Start(e) => (Some(e), false),
            Event::Empty(e) => (Some(e), true),
            _ => (None, false),
        };
        if let Some(e) = element {
            let local = e.local_name().into_inner();
            // Markup-compatibility fallbacks repeat their choice's text: read it once.
            if local == "Fallback" {
                in_fallback += usize::from(!empty);
                continue;
            }
            if !is_w {
                continue;
            }
            match local {
                "bookmarkStart" => {
                    let a = attributes(e)?;
                    if let (Some(id), Some(name)) = (a.get("id"), a.get("name"))
                        && wanted.contains(name.as_str())
                        && !found.contains_key(name)
                    {
                        found.insert(name.clone(), None);
                        open.insert(id.clone(), (name.clone(), String::new()));
                    }
                }
                "bookmarkEnd" => {
                    let a = attributes(e)?;
                    if let Some(id) = a.get("id")
                        && let Some((key, text)) = open.remove(id)
                    {
                        found.insert(key, Some(text));
                    }
                }
                "r" if !empty => in_run += 1,
                "t" if !empty && in_run > 0 => in_text = true,
                "tab" if in_run > 0 && in_fallback == 0 => push(&mut open, "\t"),
                "br" | "cr" if in_run > 0 && in_fallback == 0 => push(&mut open, "\n"),
                _ => {}
            }
            continue;
        }
        match event {
            Event::End(e) => match e.local_name().into_inner() {
                "Fallback" => in_fallback = in_fallback.saturating_sub(1),
                "r" if is_w => in_run = in_run.saturating_sub(1),
                "t" if is_w => in_text = false,
                "p" if is_w && in_fallback == 0 => push(&mut open, "\n"),
                _ => {}
            },
            Event::Text(t) if in_text && in_fallback == 0 => {
                push(&mut open, &t.xml_content(XmlVersion::Implicit1_0));
            }
            Event::GeneralRef(r) if in_text && in_fallback == 0 => {
                let resolved = match r.resolve_char_ref().map_err(|_| ())? {
                    Some(c) => c.to_string(),
                    None => quick_xml::escape::resolve_predefined_entity(&r.into_inner())
                        .ok_or(())?
                        .to_string(),
                };
                push(&mut open, &resolved);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(found)
}

/// An element's attributes by local name, values unescaped.
pub(crate) fn attributes(e: &BytesStart<'_>) -> Result<HashMap<String, String>, ()> {
    let mut out = HashMap::new();
    for a in e.attributes() {
        let a = a.map_err(|_| ())?;
        let value = a
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|_| ())?;
        out.insert(
            a.key.local_name().into_inner().to_string(),
            value.into_owned(),
        );
    }
    Ok(out)
}
