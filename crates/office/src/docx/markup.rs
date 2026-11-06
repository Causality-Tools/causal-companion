//! Reading a Word file's tracked changes and comments, with who made them and when, as spans of the
//! document's text so each can be cited as evidence (S085).
//!
//! The text is the document as it reads now: insertions in, deletions out, each paragraph on its own
//! line and table cells separated by tabs. Offsets count characters in it, as chunk offsets do. A
//! deletion is an empty span where the deleted text was, carrying that text; a comment spans the text
//! it is anchored on and carries its own words.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use quick_xml::NsReader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use super::package::{parse_rels, rels_part_for, resolve};
use super::read::{attributes, in_ns, main_document_part, part};
use super::xml::W_NS;
use crate::OfficeError;

/// A Word file's text and the tracked changes and comments in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Markup {
    pub text: String,
    pub items: Vec<MarkupItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkupKind {
    /// Tracked inserted (or moved-to) text.
    Insertion,
    /// Tracked deleted (or moved-from) text.
    Deletion,
    Comment,
}

/// One tracked change or comment: who, when, its words, and where it sits in [`Markup::text`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkupItem {
    pub kind: MarkupKind,
    pub author: Option<String>,
    pub date: Option<String>,
    /// The text inserted or deleted, or the comment's own words.
    pub text: String,
    /// Character offsets in [`Markup::text`]: the inserted text, the place of a deletion (an empty
    /// span), or the text a comment is anchored on.
    pub start: u64,
    pub end: u64,
}

/// A Word file's text as it reads now, the text ingest indexes and evidence offsets count in.
pub fn docx_text(docx: &[u8]) -> Result<String, OfficeError> {
    read_markup(docx).map(|m| m.text)
}

/// The date an Office file's properties give it, `YYYY-MM-DD`: its last change (`dcterms:modified`),
/// else its creation (`dcterms:created`). None when it has no properties part, neither date, or is not
/// an Office file (S125: a document's own date, when its text states none).
pub fn office_date(file: &[u8]) -> Option<String> {
    let mut zip = ZipArchive::new(Cursor::new(file)).ok()?;
    let core = part(&mut zip, "docProps/core.xml").ok()??;
    ["modified", "created"].into_iter().find_map(|tag| {
        let at = core.find(&format!(":{tag}"))?;
        let value = &core[at..];
        let value = &value[value.find('>')? + 1..];
        let day = value.get(..10)?;
        let b = day.as_bytes();
        let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
        (b[4] == b'-' && b[7] == b'-' && digits(0..4) && digits(5..7) && digits(8..10))
            .then(|| day.to_string())
    })
}

/// Reads a Word file's tracked insertions, deletions and comments, in the order they appear.
pub fn read_markup(docx: &[u8]) -> Result<Markup, OfficeError> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).map_err(|_| OfficeError::NotAWordFile)?;
    let main = main_document_part(&mut zip)?;
    let document = part(&mut zip, &main)?.ok_or(OfficeError::NotAWordFile)?;
    let comments = comments(&mut zip, &main)?;
    walk(&document, &comments).map_err(|_| OfficeError::Damaged { part: main })
}

/// A comment's author, date and words, by id.
type Comments = BTreeMap<String, (Option<String>, Option<String>, String)>;

fn comments(zip: &mut ZipArchive<Cursor<&[u8]>>, main: &str) -> Result<Comments, OfficeError> {
    let rels_name = rels_part_for(main);
    let Some(rels) = part(zip, &rels_name)? else {
        return Ok(Comments::new());
    };
    let rels = parse_rels(&rels).map_err(|_| OfficeError::Damaged {
        part: rels_name.clone(),
    })?;
    let Some(name) = rels
        .iter()
        .find(|r| r.ty.ends_with("/relationships/comments"))
        .map(|r| resolve(main, &r.target))
    else {
        return Ok(Comments::new());
    };
    let Some(xml) = part(zip, &name)? else {
        return Ok(Comments::new());
    };
    parse_comments(&xml).map_err(|_| OfficeError::Damaged { part: name })
}

fn parse_comments(xml: &str) -> Result<Comments, ()> {
    let mut out = Comments::new();
    let mut reader = NsReader::from_str(xml);
    let mut current: Option<(String, Option<String>, Option<String>, String)> = None;
    let mut in_text = false;
    loop {
        let (is_w, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, W_NS), e),
            Err(_) => return Err(()),
        };
        match &event {
            Event::Start(e) if is_w => match e.local_name().into_inner() {
                "comment" => {
                    let mut a = attributes(e)?;
                    current = Some((
                        a.remove("id").unwrap_or_default(),
                        a.remove("author"),
                        a.remove("date"),
                        String::new(),
                    ));
                }
                "t" => in_text = true,
                _ => {}
            },
            Event::End(e) if is_w => match e.local_name().into_inner() {
                "t" => in_text = false,
                "p" => {
                    if let Some(c) = current.as_mut() {
                        c.3.push('\n');
                    }
                }
                "comment" => {
                    if let Some((id, author, date, text)) = current.take() {
                        out.insert(id, (author, date, text.trim_end().to_string()));
                    }
                }
                _ => {}
            },
            Event::Text(t) if in_text => {
                if let Some(c) = current.as_mut() {
                    c.3.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) if in_text => {
                if let Some(c) = current.as_mut() {
                    c.3.push_str(&resolve_ref(r)?);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

fn resolve_ref(r: &quick_xml::events::BytesRef<'_>) -> Result<String, ()> {
    match r.resolve_char_ref().map_err(|_| ())? {
        Some(c) => Ok(c.to_string()),
        None => quick_xml::escape::resolve_predefined_entity(r)
            .map(str::to_string)
            .ok_or(()),
    }
}

/// The text so far, counting characters as it grows.
#[derive(Default)]
struct Text {
    s: String,
    chars: u64,
}

impl Text {
    fn push(&mut self, s: &str) {
        self.s.push_str(s);
        self.chars += s.chars().count() as u64;
    }
    fn pop_if(&mut self, c: char) {
        if self.s.ends_with(c) {
            self.s.pop();
            self.chars -= 1;
        }
    }
}

fn walk(document: &str, comments: &Comments) -> Result<Markup, ()> {
    let mut text = Text::default();
    let mut items: Vec<MarkupItem> = Vec::new();
    // Open changes: their index in `items`, so text read inside goes to them too.
    let mut open: Vec<usize> = Vec::new();
    let mut ranges: BTreeMap<String, u64> = BTreeMap::new();
    let mut emitted: BTreeSet<String> = BTreeSet::new();
    let (mut in_text, mut in_deleted_text, mut in_run, mut in_fallback) =
        (false, false, 0usize, 0usize);
    let mut reader = NsReader::from_str(document);
    loop {
        let (is_w, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, W_NS), e),
            Err(_) => return Err(()),
        };
        let add = |text: &mut Text,
                   items: &mut Vec<MarkupItem>,
                   open: &[usize],
                   s: &str,
                   deleted: bool| {
            if !deleted {
                text.push(s);
            }
            for &i in open {
                let item = &mut items[i];
                if (item.kind == MarkupKind::Deletion) == deleted {
                    item.text.push_str(s);
                }
            }
        };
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
                    "ins" | "moveTo" | "del" | "moveFrom" if is_start => {
                        let a = attributes(e)?;
                        let kind = if matches!(local, "ins" | "moveTo") {
                            MarkupKind::Insertion
                        } else {
                            MarkupKind::Deletion
                        };
                        open.push(items.len());
                        items.push(MarkupItem {
                            kind,
                            author: a.get("author").cloned(),
                            date: a.get("date").cloned(),
                            text: String::new(),
                            start: text.chars,
                            end: text.chars,
                        });
                    }
                    "commentRangeStart" => {
                        if let Some(id) = attributes(e)?.remove("id") {
                            ranges.insert(id, text.chars);
                        }
                    }
                    // A comment spans from its range's start to its end; one with no range sits
                    // where its reference is.
                    "commentRangeEnd" | "commentReference" => {
                        if let Some(id) = attributes(e)?.remove("id")
                            && let Some((author, date, words)) = comments.get(&id)
                            && (local == "commentRangeEnd" || !ranges.contains_key(&id))
                            && emitted.insert(id.clone())
                        {
                            items.push(MarkupItem {
                                kind: MarkupKind::Comment,
                                author: author.clone(),
                                date: date.clone(),
                                text: words.clone(),
                                start: ranges.get(&id).copied().unwrap_or(text.chars),
                                end: text.chars,
                            });
                        }
                    }
                    "r" if is_start => in_run += 1,
                    "t" if is_start => in_text = true,
                    "delText" if is_start => in_deleted_text = true,
                    "tab" if in_run > 0 => add(&mut text, &mut items, &open, "\t", false),
                    "br" | "cr" if in_run > 0 => add(&mut text, &mut items, &open, "\n", false),
                    _ => {}
                }
            }
            Event::End(e) => {
                let local = e.local_name().into_inner();
                if local == "Fallback" {
                    in_fallback = in_fallback.saturating_sub(1);
                    continue;
                }
                if !is_w || in_fallback > 0 {
                    continue;
                }
                match local {
                    "ins" | "moveTo" | "del" | "moveFrom" => {
                        if let Some(i) = open.pop() {
                            items[i].end = text.chars;
                        }
                    }
                    "r" => in_run = in_run.saturating_sub(1),
                    "t" => in_text = false,
                    "delText" => in_deleted_text = false,
                    "p" => add(&mut text, &mut items, &open, "\n", false),
                    "tc" => {
                        text.pop_if('\n');
                        text.push("\t");
                    }
                    "tr" => {
                        text.pop_if('\t');
                        text.push("\n");
                    }
                    _ => {}
                }
            }
            Event::Text(t) if in_fallback == 0 && (in_text || in_deleted_text) => {
                add(
                    &mut text,
                    &mut items,
                    &open,
                    &t.xml10_content(),
                    in_deleted_text,
                );
            }
            Event::GeneralRef(r) if in_fallback == 0 && (in_text || in_deleted_text) => {
                add(
                    &mut text,
                    &mut items,
                    &open,
                    &resolve_ref(r)?,
                    in_deleted_text,
                );
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let trimmed = text.s.trim_end().to_string();
    let len = trimmed.chars().count() as u64;
    for i in &mut items {
        i.start = i.start.min(len);
        i.end = i.end.min(len);
        if i.kind != MarkupKind::Comment {
            i.text = i.text.trim_end_matches('\n').to_string();
        }
    }
    Ok(Markup {
        text: trimmed,
        items,
    })
}
