//! Reading a Word file's tracked changes and comments, with who made them and when, as spans of the
//! document's text so each can be cited as evidence (S085).
//!
//! The text is the document as it reads now, as Markdown with its structure (S146): insertions in,
//! deletions out; headings marked from their styles' outline levels; automatic numbers written out as
//! Word draws them; bullets as list items; tables as Markdown rows, a table inside a cell as a table of its own
//! after its outer one (S152); footnotes and endnotes after the body
//! as `[^1]: ...`, and its headers and footers once each at the end. Offsets count characters in it, as
//! chunk offsets do. A deletion is an empty span where the deleted text was, carrying that text; a
//! comment spans the text it is anchored on and carries its own words; a formatting change spans the
//! text it changed, a run's (`w:rPrChange`) or a whole paragraph's (`w:pPrChange`), and carries it; one
//! of no text, such as deleted text's or an empty paragraph's, is left out. A paragraph is read with
//! the properties it has now, never those a tracked change says it had.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use quick_xml::NsReader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use super::package::{parse_rels, rels_part_for, resolve};
use super::read::{attributes, in_ns, main_document_part, part};
use super::structure::{ParaProps, Structure};
use super::xml::W_NS;
use crate::OfficeError;

/// A Word file's text and the tracked changes and comments in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Markup {
    pub text: String,
    pub items: Vec<MarkupItem>,
    /// Each body paragraph's place in [`Markup::text`] and its place in the file (S146).
    #[serde(default)]
    pub paragraphs: Vec<ParagraphSpan>,
    /// Tables nested more than two deep, each read flattened into its cell (S152).
    #[serde(default)]
    pub deep_tables: u32,
}

/// One paragraph of the file: its order among the document's paragraphs (`w:p`, from 0, tables and
/// text boxes included) and the characters of [`Markup::text`] it reads as, its number and heading
/// marks included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParagraphSpan {
    pub index: u32,
    pub start: u64,
    pub end: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkupKind {
    /// Tracked inserted (or moved-to) text.
    Insertion,
    /// Tracked deleted (or moved-from) text.
    Deletion,
    Comment,
    /// A tracked change of formatting: of a run's text, or of a paragraph's style and layout.
    Formatting,
}

/// One tracked change or comment: who, when, its words, and where it sits in [`Markup::text`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkupItem {
    pub kind: MarkupKind,
    pub author: Option<String>,
    pub date: Option<String>,
    /// The text inserted or deleted, the comment's own words, or the text whose formatting changed.
    pub text: String,
    /// Character offsets in [`Markup::text`]: the inserted text, the place of a deletion (an empty
    /// span), the text a comment is anchored on, or the text whose formatting changed.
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

/// Reads a Word file's tracked insertions, deletions, formatting changes and comments, in the order
/// they appear.
pub fn read_markup(docx: &[u8]) -> Result<Markup, OfficeError> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).map_err(|_| OfficeError::NotAWordFile)?;
    let main = main_document_part(&mut zip)?;
    let document = part(&mut zip, &main)?.ok_or(OfficeError::NotAWordFile)?;
    let comments = comments(&mut zip, &main)?;
    let parts = related(&mut zip, &main)?;
    let read = |zip: &mut ZipArchive<Cursor<&[u8]>>,
                kind: &str|
     -> Result<Vec<(String, String)>, OfficeError> {
        let mut out = Vec::new();
        for name in parts.iter().filter(|(t, _)| t == kind).map(|(_, n)| n) {
            if let Some(xml) = part(zip, name)? {
                out.push((name.clone(), xml));
            }
        }
        Ok(out)
    };
    let styles = read(&mut zip, "styles")?;
    let numbering = read(&mut zip, "numbering")?;
    let mut structure = Structure::parse(
        styles.first().map(|(_, x)| x.as_str()),
        numbering.first().map(|(_, x)| x.as_str()),
    )
    .map_err(|_| OfficeError::Damaged {
        part: "the styles or numbering".into(),
    })?;
    let mut notes = Notes::default();
    for (kind, label) in [("footnotes", "footnote"), ("endnotes", "endnote")] {
        for (name, xml) in read(&mut zip, kind)? {
            let found = plain_paragraphs(&xml, Some(label))
                .map_err(|_| OfficeError::Damaged { part: name })?;
            notes.text.extend(
                found
                    .into_iter()
                    .map(|(id, t)| ((label.to_string(), id), t)),
            );
        }
    }
    let mut furniture = Vec::new();
    for (kind, label) in [("header", "Header"), ("footer", "Footer")] {
        for (name, xml) in read(&mut zip, kind)? {
            let found =
                plain_paragraphs(&xml, None).map_err(|_| OfficeError::Damaged { part: name })?;
            let text = found
                .into_iter()
                .map(|(_, t)| t)
                .collect::<Vec<_>>()
                .join(" ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !text.is_empty() && !furniture.contains(&(label, text.clone())) {
                furniture.push((label, text));
            }
        }
    }
    walk(&document, &comments, &mut structure, &mut notes, &furniture)
        .map_err(|_| OfficeError::Damaged { part: main })
}

/// The parts the main document relates to, as (kind, part name): `styles`, `numbering`, `footnotes`,
/// `endnotes`, `header`, `footer`, in the order the relationships list them.
pub(crate) fn related(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    main: &str,
) -> Result<Vec<(String, String)>, OfficeError> {
    let rels_name = rels_part_for(main);
    let Some(rels) = part(zip, &rels_name)? else {
        return Ok(Vec::new());
    };
    let rels = parse_rels(&rels).map_err(|_| OfficeError::Damaged { part: rels_name })?;
    Ok(rels
        .into_iter()
        .filter(|r| r.mode.as_deref() != Some("External"))
        .filter_map(|r| {
            let kind = r.ty.rsplit('/').next()?.to_string();
            [
                "styles",
                "numbering",
                "footnotes",
                "endnotes",
                "header",
                "footer",
            ]
            .contains(&kind.as_str())
            .then(|| (kind, resolve(main, &r.target)))
        })
        .collect())
}

/// The footnotes and endnotes, and the order the body refers to them in.
#[derive(Default)]
struct Notes {
    /// Each note's text by (`footnote` or `endnote`, its id).
    text: BTreeMap<(String, String), String>,
    /// The notes referred to so far, in order: (kind, id, the number shown).
    referred: Vec<(String, String, usize)>,
}

/// A part's paragraphs as plain text: under each `w:footnote` or `w:endnote` (by its id; separators
/// left out) when `under` names one, else every paragraph (id empty). Tabs read as spaces.
fn plain_paragraphs(xml: &str, under: Option<&str>) -> Result<Vec<(String, String)>, ()> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut reader = NsReader::from_str(xml);
    let mut current: Option<String> = if under.is_none() {
        Some(String::new())
    } else {
        None
    };
    let mut buffer = String::new();
    let mut in_text = false;
    loop {
        let (is_w, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, W_NS), e),
            Err(_) => return Err(()),
        };
        match &event {
            Event::Start(e) if is_w => {
                let local = e.local_name().into_inner();
                if Some(local) == under {
                    let a = attributes(e)?;
                    let separator = a.get("type").is_some_and(|t| t.contains("eparator"));
                    current = (!separator).then(|| a.get("id").cloned().unwrap_or_default());
                    buffer.clear();
                } else if local == "t" {
                    in_text = true;
                }
            }
            Event::Empty(e) if is_w && e.local_name().into_inner() == "tab" => buffer.push(' '),
            Event::End(e) if is_w => {
                let local = e.local_name().into_inner();
                if local == "t" {
                    in_text = false;
                } else if local == "p" {
                    if under.is_none() {
                        let t = buffer.trim().to_string();
                        if !t.is_empty() {
                            out.push((String::new(), t));
                        }
                        buffer.clear();
                    } else {
                        buffer.push(' ');
                    }
                } else if Some(local) == under {
                    if let Some(id) = current.take() {
                        let t = buffer.split_whitespace().collect::<Vec<_>>().join(" ");
                        if !t.is_empty() {
                            out.push((id, t));
                        }
                    }
                    buffer.clear();
                }
            }
            Event::Text(t) if in_text && current.is_some() => buffer.push_str(&t.xml10_content()),
            Event::GeneralRef(r) if in_text && current.is_some() => {
                buffer.push_str(&resolve_ref(r)?)
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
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

pub(crate) fn resolve_ref(r: &quick_xml::events::BytesRef<'_>) -> Result<String, ()> {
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
    /// Cuts the text back to `chars` characters.
    fn truncate(&mut self, chars: u64) {
        if let Some((b, _)) = self.s.char_indices().nth(chars as usize) {
            self.s.truncate(b);
            self.chars = chars;
        }
    }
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

/// Writes a paragraph's heading and number marks before its first words, once: when its properties
/// are read, or at its first run when it has none.
fn start_words(
    text: &mut Text,
    structure: &mut Structure,
    props: &ParaProps,
    in_table: bool,
    words_at: &mut Option<u64>,
) {
    if words_at.is_some() {
        return;
    }
    let prefix = structure.prefix(props, in_table);
    let mut marks = String::new();
    if let Some(h) = prefix.heading {
        marks.push_str(&"#".repeat(usize::from(h.min(6))));
        marks.push(' ');
    }
    match prefix.number {
        Some((n, level)) if n == "-" => {
            if !in_table {
                marks.push_str(&"  ".repeat(usize::from(level)));
            }
            marks.push_str("- ");
        }
        Some((n, _)) => {
            marks.push_str(&n);
            marks.push(' ');
        }
        None => {}
    }
    text.push(&marks);
    *words_at = Some(text.chars);
}

/// A table being read: its depth's first row, and how many cells that row had.
struct TableState {
    rows: usize,
    cells: usize,
}

/// The phrase left in a cell whose table was moved after the outer table.
const TABLE_BELOW: &str = "(table below) ";

/// Moves each table written inside a top-level table's cells (`inner`, from where each began to where it
/// ended, in the text so far) to after that table, a blank line before each, as a table of its own (S152);
/// every place recorded inside one moves with it.
fn lift_inner_tables(
    text: &mut Text,
    inner: &[(u64, u64)],
    items: &mut [MarkupItem],
    paragraphs: &mut [ParagraphSpan],
    ranges: &mut BTreeMap<String, u64>,
) {
    let Some(&(first, _)) = inner.first() else {
        return;
    };
    let byte = text
        .s
        .char_indices()
        .nth(first as usize)
        .map_or(text.s.len(), |(b, _)| b);
    let tail: Vec<char> = text.s[byte..].chars().collect();
    let at = |p: u64| (p - first) as usize;
    let removed: u64 = inner.iter().map(|(a, b)| b - a).sum();
    let (mut outer, mut moved) = (String::new(), String::new());
    // Each inner table's old span and where it now begins.
    let mut placed: Vec<(u64, u64, u64)> = Vec::new();
    let (mut from, mut next) = (first, text.chars - removed);
    for &(a, b) in inner {
        outer.extend(&tail[at(from)..at(a)]);
        moved.push('\n');
        next += 1;
        placed.push((a, b, next));
        moved.extend(&tail[at(a)..at(b)]);
        next += b - a;
        from = b;
    }
    outer.extend(&tail[at(from)..]);
    text.s.truncate(byte);
    text.chars = first;
    text.push(&outer);
    text.push(&moved);
    // A place inside an inner table moves with it; one after it moves back by what was taken out before it. A
    // start at a table's first character is inside it, and an end at its last.
    let map = |p: u64, end: bool| -> u64 {
        if p < first {
            return p;
        }
        let mut back = 0;
        for &(a, b, now) in &placed {
            let inside = if end {
                p > a && p <= b
            } else {
                p >= a && p < b
            };
            if inside {
                return now + (p - a);
            }
            if p >= b {
                back += b - a;
            }
        }
        p - back
    };
    for i in items.iter_mut() {
        let start = map(i.start, false);
        let end = if i.end == i.start {
            start
        } else {
            map(i.end, true)
        };
        (i.start, i.end) = (start, end.max(start));
    }
    for p in paragraphs.iter_mut() {
        (p.start, p.end) = (map(p.start, false), map(p.end, true));
    }
    for r in ranges.values_mut() {
        *r = map(*r, false);
    }
}

/// Whether an item is a formatting change whose text has no words: of deleted text, which no change
/// but a deletion carries, of a run with none, or of an empty paragraph.
fn formats_nothing(item: &MarkupItem) -> bool {
    item.kind == MarkupKind::Formatting && item.text.trim().is_empty()
}

fn walk(
    document: &str,
    comments: &Comments,
    structure: &mut Structure,
    notes: &mut Notes,
    furniture: &[(&str, String)],
) -> Result<Markup, ()> {
    let mut text = Text::default();
    let mut items: Vec<MarkupItem> = Vec::new();
    // Open changes: their index in `items`, so text read inside goes to them too.
    let mut open: Vec<usize> = Vec::new();
    let mut ranges: BTreeMap<String, u64> = BTreeMap::new();
    let mut emitted: BTreeSet<String> = BTreeSet::new();
    let (mut in_text, mut in_deleted_text, mut in_run, mut in_fallback) =
        (false, false, 0usize, 0usize);
    // The paragraph being read: its order, where it starts, its properties, whether its number and
    // heading marks are written, and where its own words start.
    let mut paragraphs: Vec<ParagraphSpan> = Vec::new();
    let mut para_index = 0u32;
    let mut para: Option<(u32, u64, usize)> = None;
    let mut props = ParaProps::default();
    let (mut in_ppr, mut in_ppr_rpr) = (false, 0usize);
    // Inside a paragraph's tracked change of properties: what it was before, which is not what it is.
    let mut in_ppr_change = false;
    // The open formatting changes: the paragraph's, and each run's with the depth of its run.
    let mut para_format: Option<usize> = None;
    let mut run_formats: Vec<(usize, usize)> = Vec::new();
    let mut words_at: Option<u64> = None;
    let mut tables: Vec<TableState> = Vec::new();
    let mut in_cell = 0usize;
    // The tables inside the top-level table's cells, and where the one being read began (S152); deeper ones
    // are flattened into their cells and counted.
    let mut inner: Vec<(u64, u64)> = Vec::new();
    let mut inner_from = 0u64;
    let mut deep_tables = 0u32;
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
                if in_ppr_change {
                    continue;
                }
                if in_ppr && in_ppr_rpr == 0 {
                    let a = attributes(e)?;
                    let v = a.get("val").cloned();
                    match local {
                        "pStyle" => props.style = v,
                        "numId" => props.num_id = v,
                        "ilvl" => props.ilvl = v.and_then(|v| v.parse().ok()),
                        "outlineLvl" => props.outline = v.and_then(|v| v.parse().ok()),
                        "rPr" if is_start => in_ppr_rpr += 1,
                        "pPrChange" => {
                            in_ppr_change = is_start;
                            if para_format.is_none() {
                                let at = para.map_or(text.chars, |(_, start, _)| start);
                                para_format = Some(items.len());
                                open.push(items.len());
                                items.push(MarkupItem {
                                    kind: MarkupKind::Formatting,
                                    author: a.get("author").cloned(),
                                    date: a.get("date").cloned(),
                                    text: String::new(),
                                    start: at,
                                    end: at,
                                });
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
                match local {
                    // A run's tracked change of formatting spans the run's text, read after it.
                    "rPrChange"
                        if in_run > 0
                            && !in_ppr
                            && run_formats.last().map(|f| f.0) != Some(in_run) =>
                    {
                        let a = attributes(e)?;
                        run_formats.push((in_run, items.len()));
                        open.push(items.len());
                        items.push(MarkupItem {
                            kind: MarkupKind::Formatting,
                            author: a.get("author").cloned(),
                            date: a.get("date").cloned(),
                            text: String::new(),
                            start: text.chars,
                            end: text.chars,
                        });
                    }
                    "p" if is_start => {
                        para = Some((para_index, text.chars, items.len()));
                        para_index += 1;
                        props = ParaProps::default();
                        words_at = None;
                    }
                    "pPr" if is_start => in_ppr = true,
                    "tbl" if is_start => {
                        match tables.len() {
                            1 => inner_from = text.chars,
                            0 => {}
                            _ => deep_tables += 1,
                        }
                        tables.push(TableState { rows: 0, cells: 0 });
                    }
                    "tr" if is_start && matches!(tables.len(), 1 | 2) => {
                        text.push("| ");
                        if let Some(t) = tables.last_mut() {
                            t.cells = 0;
                        }
                    }
                    "tc" if is_start => in_cell += 1,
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
                    "footnoteReference" | "endnoteReference" => {
                        let kind = local.trim_end_matches("Reference").to_string();
                        if let Some(id) = attributes(e)?.remove("id")
                            && notes.text.contains_key(&(kind.clone(), id.clone()))
                        {
                            let n = notes.referred.iter().filter(|r| r.0 == kind).count() + 1;
                            let mark = if kind == "endnote" {
                                format!("[^e{n}]")
                            } else {
                                format!("[^{n}]")
                            };
                            add(&mut text, &mut items, &open, &mark, false);
                            notes.referred.push((kind, id, n));
                        }
                    }
                    "r" if is_start => {
                        in_run += 1;
                        start_words(
                            &mut text,
                            structure,
                            &props,
                            !tables.is_empty(),
                            &mut words_at,
                        );
                    }
                    "t" if is_start => in_text = true,
                    "delText" if is_start => in_deleted_text = true,
                    "tab" if in_run > 0 => add(&mut text, &mut items, &open, "\t", false),
                    "br" | "cr" if in_run > 0 => {
                        let br = if in_cell > 0 { " " } else { "\n" };
                        add(&mut text, &mut items, &open, br, false);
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
                if !is_w || in_fallback > 0 {
                    continue;
                }
                if in_ppr_change {
                    in_ppr_change = local != "pPrChange";
                    continue;
                }
                if in_ppr {
                    match local {
                        "rPr" if in_ppr_rpr > 0 => in_ppr_rpr -= 1,
                        "pPr" => {
                            in_ppr = false;
                            start_words(
                                &mut text,
                                structure,
                                &props,
                                !tables.is_empty(),
                                &mut words_at,
                            );
                        }
                        _ => {}
                    }
                    continue;
                }
                match local {
                    "ins" | "moveTo" | "del" | "moveFrom" => {
                        if let Some(i) = open.pop() {
                            items[i].end = text.chars;
                        }
                    }
                    "r" => {
                        if run_formats.last().map(|f| f.0) == Some(in_run)
                            && let Some((_, i)) = run_formats.pop()
                        {
                            open.retain(|&o| o != i);
                            items[i].end = text.chars;
                        }
                        in_run = in_run.saturating_sub(1);
                    }
                    "t" => in_text = false,
                    "delText" => in_deleted_text = false,
                    "p" => {
                        start_words(
                            &mut text,
                            structure,
                            &props,
                            !tables.is_empty(),
                            &mut words_at,
                        );
                        let Some((index, start, items_then)) = para.take() else {
                            continue;
                        };
                        // A paragraph with no words keeps no marks, unless a change or comment
                        // already points into it. A formatting change of no text is no such thing.
                        if words_at == Some(text.chars)
                            && items[items_then..].iter().all(formats_nothing)
                        {
                            text.truncate(start);
                        }
                        if text.chars > start {
                            paragraphs.push(ParagraphSpan {
                                index,
                                start,
                                end: text.chars,
                            });
                        }
                        if let Some(i) = para_format.take() {
                            open.retain(|&o| o != i);
                            items[i].start = items[i].start.min(text.chars);
                            items[i].end = text.chars;
                        }
                        let end = if in_cell > 0 { " " } else { "\n" };
                        if text.chars > start || in_cell == 0 {
                            add(&mut text, &mut items, &open, end, false);
                        }
                    }
                    "tc" => {
                        in_cell = in_cell.saturating_sub(1);
                        text.pop_if(' ');
                        if matches!(tables.len(), 1 | 2) {
                            text.push(" | ");
                            if let Some(t) = tables.last_mut() {
                                t.cells += 1;
                            }
                        } else {
                            text.push(" ");
                        }
                    }
                    "tr" if matches!(tables.len(), 1 | 2) => {
                        text.pop_if(' ');
                        text.push("\n");
                        if let Some(t) = tables.last_mut() {
                            t.rows += 1;
                            if t.rows == 1 {
                                text.push(&format!("|{}\n", "---|".repeat(t.cells.max(1))));
                            }
                        }
                    }
                    "tbl" => {
                        match tables.len() {
                            2 => {
                                inner.push((inner_from, text.chars));
                                text.push(TABLE_BELOW);
                            }
                            1 => {
                                lift_inner_tables(
                                    &mut text,
                                    &inner,
                                    &mut items,
                                    &mut paragraphs,
                                    &mut ranges,
                                );
                                inner.clear();
                            }
                            _ => {}
                        }
                        tables.pop();
                    }
                    _ => {}
                }
            }
            Event::Text(t) if in_fallback == 0 && (in_text || in_deleted_text) => {
                let s = t.xml10_content();
                let s = if in_cell > 0 {
                    s.replace('|', "\\|")
                } else {
                    s.to_string()
                };
                add(&mut text, &mut items, &open, &s, in_deleted_text);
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
    let body = text.s.trim_end().to_string();
    let len = body.chars().count() as u64;
    // A formatting change of no text (a run of deleted text, or one holding only a field mark or a
    // drawing; an empty paragraph) is nothing to cite, and is left out.
    items.retain(|i| !formats_nothing(i));
    for i in &mut items {
        i.start = i.start.min(len);
        i.end = i.end.min(len);
        if i.kind != MarkupKind::Comment {
            i.text = i.text.trim_end_matches('\n').to_string();
        }
    }
    for p in &mut paragraphs {
        p.end = p.end.min(len);
    }
    // The notes the body refers to, then the headers and footers once each, after the body.
    let mut tail = String::new();
    for (kind, id, n) in &notes.referred {
        if let Some(t) = notes.text.get(&(kind.clone(), id.clone())) {
            let mark = if kind == "endnote" {
                format!("e{n}")
            } else {
                n.to_string()
            };
            tail.push_str(&format!("\n[^{mark}]: {t}"));
        }
    }
    let furniture: Vec<String> = furniture.iter().map(|(l, t)| format!("{l}: {t}")).collect();
    if !furniture.is_empty() {
        tail.push('\n');
        tail.push_str(&furniture.join("\n"));
    }
    let text = if tail.is_empty() {
        body
    } else {
        format!("{body}\n{tail}")
    };
    Ok(Markup {
        text,
        items,
        paragraphs,
        deep_tables,
    })
}
