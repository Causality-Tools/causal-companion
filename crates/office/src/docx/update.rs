//! Updates a Word file as tracked changes: a paragraph's text replaced, its old runs deleted and the new
//! text inserted, both under the agent's name and the time given (Outputs.md, "Updating a document").
//!
//! With an [`Explanation`], the change carries a Word comment saying why and citing its sources; the
//! document's own comments are kept, and the agent's is added after them.
//!
//! This is the spike S4 fallback: every part but the main document is copied as it is, compressed bytes
//! and all, and in the main document only the changed paragraph is rewritten; every other byte is kept.
//! Anyone else's tracked changes are left alone and never accepted or rejected: their deletions stay as
//! they are, and text they inserted is marked deleted inside their insertion, as Word itself does.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Cursor;

use quick_xml::events::Event;
use quick_xml::{NsReader, Reader};
use zip::ZipArchive;

use super::package::{
    Rel, Types, XML_DECL, fresh_id, parse_rels, rebuild, rels_part_for, rels_xml, resolve,
};
use super::read::{attributes, citation_map, in_ns, main_document_part, part};
use super::write::OFFICE_REL;
use super::xml::{W_NS, esc, writable};
use crate::{EvidenceRef, OfficeError};

pub(crate) const COMMENTS_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";

/// Why a change was made, and the evidence it stands on: written as a Word comment on the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    pub why: String,
    pub sources: Vec<EvidenceRef>,
}

impl From<&str> for Explanation {
    /// Why alone, with no sources.
    fn from(why: &str) -> Self {
        Self {
            why: why.into(),
            sources: Vec::new(),
        }
    }
}

/// Who made a change, and when (ISO 8601, for example `2026-11-04T23:50:00Z`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub author: String,
    pub date: String,
}

impl Revision {
    /// A change made by the agent, at the time given.
    pub fn agent(date: impl Into<String>) -> Self {
        Self {
            author: "Causal Companion".into(),
            date: date.into(),
        }
    }
}

/// Which paragraph to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParagraphTarget {
    /// The paragraph holding this claim's anchor, in a file the app wrote.
    Anchor(String),
    /// The n-th paragraph in the document, counting from 0 in reading order (tables included).
    Index(usize),
}

impl std::fmt::Display for ParagraphTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParagraphTarget::Anchor(id) => write!(f, "the claim \"{id}\""),
            ParagraphTarget::Index(n) => write!(f, "paragraph {}", n + 1),
        }
    }
}

/// Replaces one paragraph's text as a tracked deletion of what it says now and a tracked insertion of
/// `text`, with a comment giving the explanation if there is one, and returns the new file. The
/// original bytes are not touched.
pub fn replace_paragraph_tracked(
    docx: &[u8],
    target: &ParagraphTarget,
    text: &str,
    revision: &Revision,
    explanation: Option<&Explanation>,
) -> Result<Vec<u8>, OfficeError> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).map_err(|_| OfficeError::NotAWordFile)?;
    let main = main_document_part(&mut zip)?;
    let document = part(&mut zip, &main)?.ok_or(OfficeError::NotAWordFile)?;
    let damaged = || OfficeError::Damaged { part: main.clone() };
    let (start, end, max_id) = locate(&mut zip, &document, &main, target)?;
    let mut changed: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut next_id = max_id + 1;
    let comment_id = match explanation {
        Some(e) => {
            let id = add_comment(&mut zip, &main, e, revision, max_id, &mut changed)?;
            next_id = id + 1;
            Some(id)
        }
        None => None,
    };
    let rewritten = rewrite_paragraph(&document[start..end], text, revision, next_id, comment_id)
        .map_err(|_| damaged())?;
    let updated = format!("{}{rewritten}{}", &document[..start], &document[end..]);
    changed.insert(main, updated.into_bytes());
    rebuild(&mut zip, &changed, &BTreeSet::new())
}

/// The target paragraph's byte range in the main document, start tag to end tag, and the largest numeric
/// `w:id` in the document, so new revision ids are unique.
pub(super) fn locate(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    document: &str,
    main: &str,
    target: &ParagraphTarget,
) -> Result<(usize, usize, u64), OfficeError> {
    let not_found = || OfficeError::ParagraphNotFound {
        target: target.to_string(),
    };
    let bookmark = match target {
        ParagraphTarget::Anchor(id) => Some(
            citation_map(zip)?
                .into_iter()
                .find(|m| &m.id == id)
                .map(|m| m.place)
                .ok_or_else(not_found)?,
        ),
        ParagraphTarget::Index(_) => None,
    };
    let scan = scan(document, target, bookmark.as_deref()).map_err(|_| OfficeError::Damaged {
        part: main.to_string(),
    })?;
    let (start, end) = scan.paragraph.ok_or_else(not_found)?;
    Ok((start, end, scan.max_id))
}

/// Adds the agent's comment to the document's comments part, making the part if there is none, and
/// returns the comment's id: past every id in the document and in the comments.
pub(super) fn add_comment(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    main: &str,
    explanation: &Explanation,
    revision: &Revision,
    document_max_id: u64,
    changed: &mut BTreeMap<String, Vec<u8>>,
) -> Result<u64, OfficeError> {
    let rels_name = rels_part_for(main);
    let damaged = |part: &str| OfficeError::Damaged {
        part: part.to_string(),
    };
    let mut rels = match part(zip, &rels_name)? {
        Some(x) => parse_rels(&x).map_err(|_| damaged(&rels_name))?,
        None => Vec::new(),
    };
    let existing = rels
        .iter()
        .find(|r| r.ty.ends_with("/relationships/comments"))
        .map(|r| resolve(main, &r.target));
    let (name, xml) = match existing {
        Some(name) => {
            let xml = part(zip, &name)?.ok_or_else(|| damaged(&name))?;
            (name, Some(xml))
        }
        None => (resolve(main, "comments.xml"), None),
    };
    let (comments_max, root_end, prefix) = match &xml {
        Some(x) => comments_layout(x).map_err(|_| damaged(&name))?,
        None => (0, 0, "w:".to_string()),
    };
    let id = document_max_id.max(comments_max) + 1;
    let comment = comment_xml(&prefix, id, explanation, revision);
    let body = match xml {
        Some(x) => format!("{}{comment}{}", &x[..root_end], &x[root_end..]),
        None => {
            let rel_id = fresh_id(&rels);
            let target = name
                .rsplit('/')
                .next()
                .unwrap_or("comments.xml")
                .to_string();
            rels.push(Rel::new(
                &rel_id,
                &format!("{OFFICE_REL}/comments"),
                &target,
            ));
            changed.insert(rels_name, rels_xml(&rels).into_bytes());
            let types_xml = part(zip, "[Content_Types].xml")?.ok_or(OfficeError::NotAWordFile)?;
            let mut types = Types::parse(&types_xml).map_err(|_| damaged("[Content_Types].xml"))?;
            types.set(&name, COMMENTS_TYPE);
            changed.insert("[Content_Types].xml".into(), types.xml().into_bytes());
            format!(r#"{XML_DECL}<w:comments xmlns:w="{W_NS}">{comment}</w:comments>"#)
        }
    };
    changed.insert(name, body.into_bytes());
    Ok(id)
}

/// The largest comment id, where the root's end tag starts, and the root's prefix.
pub(crate) fn comments_layout(xml: &str) -> Result<(u64, usize, String), ()> {
    let mut reader = NsReader::from_str(xml);
    let (mut max, mut depth, mut end, mut prefix) = (0u64, 0usize, None, None);
    loop {
        let before = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        let (is_w, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, W_NS), e),
            Err(_) => return Err(()),
        };
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                if depth == 0 {
                    if !is_w || e.local_name().into_inner() != "comments" {
                        return Err(());
                    }
                    prefix = Some(qualified_prefix(e.name().into_inner()));
                }
                if is_w
                    && e.local_name().into_inner() == "comment"
                    && let Some(id) = attributes(e)?.get("id").and_then(|v| v.parse::<u64>().ok())
                {
                    max = max.max(id);
                }
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = Some(before);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok((max, end.ok_or(())?, prefix.ok_or(())?))
}

/// The agent's comment: why, then its sources, under its name and the time.
pub(crate) fn comment_xml(prefix: &str, id: u64, e: &Explanation, revision: &Revision) -> String {
    let p = prefix;
    let para = |text: &str, mark: bool| {
        let mark = if mark {
            format!("<{p}r><{p}annotationRef/></{p}r>")
        } else {
            String::new()
        };
        format!("<{p}p>{mark}{}</{p}p>", run(p, &writable(text)))
    };
    let mut body = para(&e.why, true);
    if !e.sources.is_empty() {
        let spans: Vec<String> = e
            .sources
            .iter()
            .map(|s| format!("{}, characters {} to {}", s.doc, s.start, s.end))
            .collect();
        body.push_str(&para(&format!("Sources: {}", spans.join("; ")), false));
    }
    format!(
        r#"<{p}comment {p}id="{id}" {p}author="{}" {p}date="{}" {p}initials="CC">{body}</{p}comment>"#,
        esc(&revision.author),
        esc(&revision.date)
    )
}

struct Scan {
    /// The target paragraph's byte range, start tag to end tag.
    paragraph: Option<(usize, usize)>,
    /// The largest numeric `w:id` in the document, so new revision ids are unique.
    max_id: u64,
}

/// Finds the target paragraph and the largest `w:id` in one pass.
fn scan(document: &str, target: &ParagraphTarget, bookmark: Option<&str>) -> Result<Scan, ()> {
    let mut reader = NsReader::from_str(document);
    let (mut count, mut max_id) = (0usize, 0u64);
    // Open paragraphs: their start offset; the target once found.
    let mut open: Vec<usize> = Vec::new();
    let mut chosen: Option<usize> = None;
    let mut paragraph = None;
    loop {
        let before = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        let (is_w, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, W_NS), e),
            Err(_) => return Err(()),
        };
        let after = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        match &event {
            Event::Start(e) | Event::Empty(e) if is_w => {
                let a = attributes(e)?;
                if let Some(id) = a.get("id").and_then(|v| v.parse::<u64>().ok()) {
                    max_id = max_id.max(id);
                }
                let local = e.local_name().into_inner();
                let is_start = matches!(event, Event::Start(_));
                if local == "p" {
                    if *target == ParagraphTarget::Index(count) && paragraph.is_none() {
                        chosen = Some(open.len());
                        if !is_start {
                            paragraph = Some((before, after));
                        }
                    }
                    count += 1;
                    if is_start {
                        open.push(before);
                    }
                } else if local == "bookmarkStart"
                    && bookmark.is_some()
                    && a.get("name").map(String::as_str) == bookmark
                    && chosen.is_none()
                    && !open.is_empty()
                {
                    chosen = Some(open.len() - 1);
                }
            }
            Event::End(e) if is_w && e.local_name().into_inner() == "p" => {
                let start = open.pop().ok_or(())?;
                if chosen == Some(open.len()) && paragraph.is_none() {
                    paragraph = Some((start, after));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(Scan { paragraph, max_id })
}

/// The paragraph with its current runs marked deleted and `text` inserted before its end.
fn rewrite_paragraph(
    xml: &str,
    text: &str,
    revision: &Revision,
    first_id: u64,
    comment: Option<u64>,
) -> Result<String, ()> {
    // The paragraph alone does not declare its namespaces: an element is WordprocessingML when it shares
    // the paragraph's prefix, which the whole-document scan resolved.
    let mut reader = Reader::from_str(xml);
    let mut out = String::with_capacity(xml.len() * 2);
    let mut id = first_id;
    let author = esc(&revision.author).into_owned();
    let date = esc(&revision.date).into_owned();
    // The local names open above the current event.
    let mut stack: Vec<String> = Vec::new();
    let mut prefix = String::new();
    let insertion = |prefix: &str, id: u64| {
        let ins = format!(
            r#"<{prefix}ins {prefix}id="{id}" {prefix}author="{author}" {prefix}date="{date}">{}</{prefix}ins>"#,
            run(prefix, &writable(text))
        );
        match comment {
            Some(c) => format!(
                r#"<{prefix}commentRangeStart {prefix}id="{c}"/>{ins}<{prefix}commentRangeEnd {prefix}id="{c}"/><{prefix}r><{prefix}commentReference {prefix}id="{c}"/></{prefix}r>"#
            ),
            None => ins,
        }
    };
    loop {
        let before = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        let event = reader.read_event().map_err(|_| ())?;
        let after = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        let raw = &xml[before..after];
        let is_w = match &event {
            Event::Start(e) | Event::Empty(e) => {
                stack.is_empty() || qualified_prefix(e.name().into_inner()) == prefix
            }
            Event::End(e) => qualified_prefix(e.name().into_inner()) == prefix,
            _ => false,
        };
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let qname = e.name().into_inner();
                let local = e.local_name().into_inner().to_string();
                let is_start = matches!(event, Event::Start(_));
                let top = stack.is_empty();
                if top {
                    prefix = qualified_prefix(qname);
                }
                if is_w && top && local == "p" && !is_start {
                    // An empty paragraph: open it, insert, close it.
                    let open = raw.trim_end_matches('>').trim_end_matches('/');
                    let _ = write!(out, "{open}>{}</{qname}>", insertion(&prefix, id));
                } else if is_w && local == "r" && wraps(&stack) {
                    let _ = write!(
                        out,
                        r#"<{prefix}del {prefix}id="{id}" {prefix}author="{author}" {prefix}date="{date}">{raw}"#
                    );
                    id += 1;
                    if !is_start {
                        let _ = write!(out, "</{prefix}del>");
                    }
                } else if is_w && renames(&stack, &local) {
                    out.push_str(&renamed(raw, qname, &local));
                } else {
                    out.push_str(raw);
                }
                if is_start {
                    stack.push(local);
                }
            }
            Event::End(e) => {
                let qname = e.name().into_inner();
                let local = e.local_name().into_inner().to_string();
                stack.pop();
                if is_w && renames(&stack, &local) {
                    out.push_str(&renamed(raw, qname, &local));
                } else if is_w && local == "p" && stack.is_empty() {
                    out.push_str(&insertion(&prefix, id));
                    out.push_str(raw);
                } else {
                    out.push_str(raw);
                    if is_w && local == "r" && wraps(&stack) {
                        let _ = write!(out, "</{prefix}del>");
                    }
                }
            }
            Event::Eof => break,
            _ => out.push_str(raw),
        }
    }
    Ok(out)
}

/// `w:` for `w:p`; empty for an unprefixed name.
pub(super) fn qualified_prefix(qname: &str) -> String {
    qname
        .rsplit_once(':')
        .map_or(String::new(), |(p, _)| format!("{p}:"))
}

/// Whether a run opened under these elements is the agent's to delete: not inside another run (a text
/// box's runs go with the run that holds them) and not already deleted by anyone.
fn wraps(stack: &[String]) -> bool {
    !stack
        .iter()
        .any(|n| matches!(n.as_str(), "r" | "del" | "moveFrom"))
}

/// Whether this element is a run's text that becomes deleted text: the direct child of a run being
/// deleted.
fn renames(stack: &[String], local: &str) -> bool {
    matches!(local, "t" | "instrText")
        && stack.last().is_some_and(|n| n == "r")
        && wraps(&stack[..stack.len() - 1])
}

/// `<w:t …>` as `<w:delText …>`, `</w:instrText>` as `</w:delInstrText>`.
fn renamed(raw: &str, qname: &str, local: &str) -> String {
    let to = if local == "t" {
        "delText"
    } else {
        "delInstrText"
    };
    let new = match qname.rsplit_once(':') {
        Some((p, _)) => format!("{p}:{to}"),
        None => to.to_string(),
    };
    raw.replacen(qname, &new, 1)
}

/// One run of new text with the document's prefix: a tab as `tab`, a line break as `br`.
fn run(prefix: &str, text: &str) -> String {
    let mut out = format!("<{prefix}r>");
    let mut breaks = text.chars().filter(|c| matches!(c, '\t' | '\n'));
    let mut pieces = text.split(['\t', '\n']).peekable();
    while let Some(piece) = pieces.next() {
        if !piece.is_empty() {
            let _ = write!(
                out,
                r#"<{prefix}t xml:space="preserve">{}</{prefix}t>"#,
                esc(piece)
            );
        }
        if pieces.peek().is_some() {
            let tag = if breaks.next() == Some('\t') {
                "tab"
            } else {
                "br"
            };
            let _ = write!(out, "<{prefix}{tag}/>");
        }
    }
    let _ = write!(out, "</{prefix}r>");
    out
}
