//! Finding a response document's slots (S147): where a buyer's form or the person's own template wants an
//! answer, before anything is written.
//!
//! The document is read paragraph by paragraph, counted as [`super::ParagraphSpan::index`] counts them
//! (every `w:p`, tables and content controls included), each with its words as the document reads now
//! (insertions in, deletions out), its heading level and number as Word draws them, and the table cell and
//! content control it sits in. A **form** has slots of five kinds, found by rules:
//!
//! - an empty content control, or one showing its placeholder;
//! - a placeholder written as text ("[Insert response]", "Click or tap here to enter text.");
//! - a table cell left empty beside its label, or under its column's heading;
//! - a question in a cell, with the cell's (or the next row's) space for its answer;
//! - a question or numbered requirement in the body followed by empty paragraphs.
//!
//! A document with none of those is read as a **template**: each heading is a section to fill. A limit the
//! label states ("maximum 500 words", "one page") is kept in its words.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use quick_xml::NsReader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use super::markup::{related, resolve_ref};
use super::read::{attributes, in_ns, main_document_part, part};
use super::structure::{ParaProps, Structure};
use super::xml::W_NS;
use crate::OfficeError;

/// How the document was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reading {
    /// A form: its questions, cells, placeholders and content controls.
    Form,
    /// A template: its sections, by heading.
    Template,
}

/// How a slot marks the space for its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotKind {
    ContentControl,
    Placeholder,
    EmptyCell,
    CellAfterQuestion,
    SpaceAfterQuestion,
    Section,
}

/// One place an answer goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub kind: SlotKind,
    /// The question, requirement, label or heading, as the document words it, its number first.
    pub label: String,
    /// The paragraph holding the label, by its order in the file; `None` when the slot has no label of
    /// its own (a content control named by nothing).
    pub label_paragraph: Option<u32>,
    /// The paragraphs where the answer goes, by their order in the file.
    pub answer_paragraphs: Vec<u32>,
    /// What those paragraphs hold already: empty for a blank form.
    pub existing: String,
    /// The limit the label states, in its words.
    pub limit: Option<String>,
}

/// A response document's slots, in document order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slots {
    pub reading: Reading,
    pub slots: Vec<Slot>,
}

/// One paragraph as the slot rules see it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Block {
    pub index: u32,
    pub text: String,
    pub heading: Option<u8>,
    /// Its number as Word draws it ("2.1", "a)"); none for a bullet or plain text.
    pub number: Option<String>,
    pub style: Option<String>,
    /// The top-level table, row and cell it sits in (a nested table is read as part of its cell).
    pub cell: Option<(usize, usize, usize)>,
    /// The innermost content control it sits in.
    pub control: Option<usize>,
}

impl Block {
    /// The paragraph as a reader sees it: its number, then its words.
    pub fn label(&self) -> String {
        match &self.number {
            Some(n) => format!("{n} {}", self.text),
            None => self.text.clone(),
        }
    }
    fn empty(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// A content control: whether it shows its placeholder, and the name it is given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Control {
    placeholder: bool,
    name: Option<String>,
    /// A table of contents, a cover-page part or the like: Word's own furniture, not a slot.
    furniture: bool,
}

/// Finds the slots of a response document, a paragraph asking to be answered by [`asks_by_rules`].
pub fn find_slots(docx: &[u8]) -> Result<Slots, OfficeError> {
    let (blocks, controls) = read_blocks(docx)?;
    Ok(slots_of(&blocks, &controls_info(&controls), &|b| {
        asks_by_rules(&b.label())
    }))
}

/// Finds the slots of a response document with each paragraph's call made elsewhere (System One's), by
/// its order in the file, beside the rules': a paragraph asks when either says so.
pub fn find_slots_with(docx: &[u8], asks: &BTreeMap<u32, bool>) -> Result<Slots, OfficeError> {
    let (blocks, controls) = read_blocks(docx)?;
    let called =
        |b: &Block| asks.get(&b.index).copied().unwrap_or(false) || asks_by_rules(&b.label());
    // A form repeats its prompts ("1. The market niche", once for each outcome): the same words as a
    // paragraph called a question are a question too.
    let asked: BTreeSet<String> = blocks
        .iter()
        .filter(|b| called(b))
        .map(|b| b.text.to_lowercase())
        .collect();
    Ok(slots_of(&blocks, &controls_info(&controls), &|b| {
        called(b) || asked.contains(&b.text.to_lowercase())
    }))
}

/// The paragraphs of a `.docx` as the slot rules see them, in file order.
pub fn read_blocks_of(docx: &[u8]) -> Result<Vec<Block>, OfficeError> {
    Ok(read_blocks(docx)?.0)
}

fn read_blocks(docx: &[u8]) -> Result<(Vec<Block>, Vec<Control>), OfficeError> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).map_err(|_| OfficeError::NotAWordFile)?;
    let main = main_document_part(&mut zip)?;
    let document = part(&mut zip, &main)?.ok_or(OfficeError::NotAWordFile)?;
    let parts = related(&mut zip, &main)?;
    let mut first = |kind: &str| -> Result<Option<String>, OfficeError> {
        match parts.iter().find(|(t, _)| t == kind) {
            Some((_, name)) => part(&mut zip, name),
            None => Ok(None),
        }
    };
    let styles = first("styles")?;
    let numbering = first("numbering")?;
    let mut structure =
        Structure::parse(styles.as_deref(), numbering.as_deref()).map_err(|_| {
            OfficeError::Damaged {
                part: "the styles or numbering".into(),
            }
        })?;
    walk(&document, &mut structure).map_err(|_| OfficeError::Damaged { part: main })
}

fn walk(document: &str, structure: &mut Structure) -> Result<(Vec<Block>, Vec<Control>), ()> {
    let mut blocks = Vec::new();
    let mut controls: Vec<Control> = Vec::new();
    let mut control_stack: Vec<usize> = Vec::new();
    let mut in_sdt_pr = 0usize;
    // Top-level tables are counted; each open table keeps its row and cell.
    let mut table_count = 0usize;
    let mut tables: Vec<(usize, usize, usize)> = Vec::new();
    let mut index = 0u32;
    let mut current: Option<Block> = None;
    let mut props = ParaProps::default();
    let (mut in_ppr, mut in_ppr_rpr) = (false, 0usize);
    let mut in_ppr_change = false;
    let (mut in_text, mut in_fallback) = (false, 0usize);
    let mut reader = NsReader::from_str(document);
    loop {
        let (is_w, event) = match reader.read_resolved_event() {
            Ok((ns, e)) => (in_ns(&ns, W_NS), e),
            Err(_) => return Err(()),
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
                if in_sdt_pr > 0 {
                    if let Some(&c) = control_stack.last() {
                        let a = attributes(e)?;
                        match local {
                            "showingPlcHdr" => {
                                controls[c].placeholder = a.get("val").is_none_or(|v| v != "0")
                            }
                            "alias" | "tag" if controls[c].name.is_none() => {
                                controls[c].name = a.get("val").cloned()
                            }
                            "docPartGallery" => controls[c].furniture = true,
                            _ => {}
                        }
                    }
                    if local == "sdtPr" && is_start {
                        in_sdt_pr += 1;
                    }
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
                        // What the paragraph was before a tracked change is not what it is.
                        "pPrChange" => in_ppr_change = is_start,
                        _ => {}
                    }
                    continue;
                }
                match local {
                    "sdt" if is_start => {
                        controls.push(Control::default());
                        control_stack.push(controls.len() - 1);
                    }
                    "sdtPr" if is_start => in_sdt_pr = 1,
                    "p" => {
                        let cell = tables.first().map(|&(t, r, c)| (t, r, c));
                        let block = Block {
                            index,
                            cell,
                            control: control_stack.last().copied(),
                            ..Block::default()
                        };
                        index += 1;
                        props = ParaProps::default();
                        if is_start {
                            current = Some(block);
                        } else {
                            // `<w:p/>`: an empty paragraph, still counted and numbered.
                            let prefix = structure.prefix(&props, !tables.is_empty());
                            blocks.push(Block {
                                heading: prefix.heading,
                                ..block
                            });
                        }
                    }
                    "pPr" if is_start => in_ppr = true,
                    "tbl" if is_start => {
                        if tables.is_empty() {
                            tables.push((table_count, 0, 0));
                            table_count += 1;
                        } else {
                            tables.push((0, 0, 0));
                        }
                    }
                    "tr" if is_start => {
                        if let Some(t) = tables.last_mut() {
                            t.2 = 0;
                        }
                    }
                    "t" if is_start => in_text = true,
                    "tab" | "br" | "cr" if current.is_some() => {
                        if let Some(b) = current.as_mut() {
                            b.text.push(' ');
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
                if !is_w || in_fallback > 0 {
                    continue;
                }
                if in_sdt_pr > 0 {
                    if local == "sdtPr" {
                        in_sdt_pr -= 1;
                    }
                    continue;
                }
                if in_ppr_change {
                    in_ppr_change = local != "pPrChange";
                    continue;
                }
                if in_ppr {
                    match local {
                        "rPr" if in_ppr_rpr > 0 => in_ppr_rpr -= 1,
                        "pPr" => in_ppr = false,
                        _ => {}
                    }
                    continue;
                }
                match local {
                    "t" => in_text = false,
                    "p" => {
                        if let Some(mut b) = current.take() {
                            let prefix = structure.prefix(&props, !tables.is_empty());
                            b.heading = prefix.heading;
                            b.number = prefix.number.map(|(n, _)| n).filter(|n| n != "-");
                            b.style = props.style.clone();
                            b.text = b.text.split_whitespace().collect::<Vec<_>>().join(" ");
                            blocks.push(b);
                        }
                    }
                    "sdt" => {
                        control_stack.pop();
                    }
                    "tc" => {
                        if tables.len() == 1
                            && let Some(t) = tables.last_mut()
                        {
                            t.2 += 1;
                        }
                    }
                    "tr" => {
                        if tables.len() == 1
                            && let Some(t) = tables.last_mut()
                        {
                            t.1 += 1;
                        }
                    }
                    "tbl" => {
                        tables.pop();
                    }
                    _ => {}
                }
            }
            Event::Text(t) if in_text && in_fallback == 0 => {
                if let Some(b) = current.as_mut() {
                    b.text.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) if in_text && in_fallback == 0 => {
                if let Some(b) = current.as_mut() {
                    b.text.push_str(&resolve_ref(r)?);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok((blocks, controls))
}

fn controls_info(controls: &[Control]) -> BTreeMap<usize, Control> {
    controls.iter().cloned().enumerate().collect()
}

/// Words that open an instruction to answer ("Describe your approach").
const ASKING: &[&str] = &[
    "describe",
    "explain",
    "provide",
    "outline",
    "summarise",
    "summarize",
    "set",
    "detail",
    "state",
    "list",
    "give",
    "confirm",
    "demonstrate",
    "identify",
    "please",
    "specify",
    "indicate",
    "discuss",
    "tell",
    "show",
];

/// Whether a paragraph asks to be answered, by rules alone: a question, or an instruction opening with an
/// asking word, of three to sixty words.
pub fn asks_by_rules(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 3 || words.len() > 60 {
        return false;
    }
    let t = text.trim_end_matches(|c: char| c == ')' || c == ']' || c.is_whitespace());
    if t.ends_with('?') {
        return true;
    }
    // Past a leading label such as "Q3.", "1.2" or "(a)".
    let first = words
        .iter()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .find(|w| !w.is_empty() && !w.chars().all(|c| c.is_ascii_digit()) && !is_label(w));
    first.is_some_and(|w| ASKING.contains(&w.as_str()))
}

fn is_label(w: &str) -> bool {
    (w.len() <= 3 && w.starts_with('q') && w[1..].chars().all(|c| c.is_ascii_digit()))
        || (w.len() == 1 && w.chars().all(|c| c.is_ascii_lowercase()))
        || ["i", "ii", "iii", "iv", "v", "vi"].contains(&w)
}

/// Placeholder text a form leaves for its answer.
pub fn is_placeholder(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    if t.starts_with("click or tap here to enter text") || t.starts_with("click here to enter text")
    {
        return true;
    }
    let inner = t
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .or_else(|| t.strip_prefix('<').and_then(|s| s.strip_suffix('>')));
    inner.is_some_and(|s| {
        [
            "insert", "enter", "type", "add", "response", "answer", "your", "complete", "tbc",
            "text",
        ]
        .iter()
        .any(|w| s.split_whitespace().next() == Some(w) || s.contains(&format!("{w} ")))
    })
}

/// The limit a label states, in its words: "maximum 500 words", "one page", "up to 2,000 characters".
pub fn stated_limit(label: &str) -> Option<String> {
    let words: Vec<&str> = label.split_whitespace().collect();
    let unit = |w: &str| {
        let w = w
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        [
            "word",
            "words",
            "page",
            "pages",
            "side",
            "sides",
            "character",
            "characters",
        ]
        .contains(&w.as_str())
            || w.ends_with("-word")
            || w.ends_with("-page")
    };
    let counted = |w: &str| {
        let w = w
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        w.chars().next().is_some_and(|c| c.is_ascii_digit())
            || [
                "one", "two", "three", "four", "five", "six", "ten", "half", "a", "single",
            ]
            .contains(&w.as_str())
    };
    for (i, w) in words.iter().enumerate() {
        if !unit(w) {
            continue;
        }
        let w_clean = w
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        let hyphenated = w_clean.contains('-');
        if !hyphenated && (i == 0 || !counted(words[i - 1])) {
            continue;
        }
        let mut start = if hyphenated { i } else { i - 1 };
        while start > 0
            && [
                "max",
                "max.",
                "maximum",
                "up",
                "to",
                "no",
                "more",
                "than",
                "not",
                "exceed",
                "exceeding",
                "limit",
                "of",
                "at",
                "most",
            ]
            .contains(
                &words[start - 1]
                    .trim_matches(|c: char| c == '(' || c == '[' || c == ':' || c == ',')
                    .to_lowercase()
                    .as_str(),
            )
        {
            start -= 1;
        }
        let phrase = words[start..=i]
            .join(" ")
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_string();
        return Some(phrase);
    }
    None
}

/// The slots of a document's paragraphs, by the rules above.
fn slots_of(
    blocks: &[Block],
    controls: &BTreeMap<usize, Control>,
    asks: &dyn Fn(&Block) -> bool,
) -> Slots {
    let mut slots: Vec<Slot> = Vec::new();
    let mut used: BTreeSet<u32> = BTreeSet::new();
    let label_before = |at: usize, in_cell: Option<(usize, usize, usize)>| -> Option<&Block> {
        blocks[..at]
            .iter()
            .rev()
            .find(|b| !b.empty() && (in_cell.is_none() || b.cell == in_cell))
    };
    let slot = |kind, label: Option<&Block>, answers: Vec<&Block>| {
        let label_text = label.map(Block::label).unwrap_or_default();
        Slot {
            kind,
            limit: stated_limit(&label_text),
            label: label_text,
            label_paragraph: label.map(|b| b.index),
            answer_paragraphs: answers.iter().map(|b| b.index).collect(),
            existing: answers
                .iter()
                .filter(|b| !b.empty())
                .map(|b| b.text.clone())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    };

    // 1. Content controls left empty or showing their placeholder.
    let mut seen_controls = BTreeSet::new();
    for (i, b) in blocks.iter().enumerate() {
        let Some(c) = b.control else { continue };
        let Some(info) = controls.get(&c) else {
            continue;
        };
        if info.furniture || !seen_controls.insert(c) {
            continue;
        }
        let inside: Vec<&Block> = blocks.iter().filter(|x| x.control == Some(c)).collect();
        let blank = inside.iter().all(|x| x.empty() || is_placeholder(&x.text));
        if !(info.placeholder || blank) {
            continue;
        }
        let label = label_before(i, b.cell).filter(|l| l.control != Some(c));
        let mut s = slot(SlotKind::ContentControl, label, inside.clone());
        if info.placeholder {
            s.existing.clear();
        }
        if s.label.is_empty()
            && let Some(name) = &info.name
        {
            s.label = name.clone();
        }
        used.extend(inside.iter().map(|x| x.index));
        slots.push(s);
    }

    // 2. Placeholders written as text.
    for (i, b) in blocks.iter().enumerate() {
        if used.contains(&b.index) || !is_placeholder(&b.text) {
            continue;
        }
        let label = label_before(i, b.cell);
        let mut s = slot(SlotKind::Placeholder, label, vec![b]);
        s.existing.clear();
        used.insert(b.index);
        slots.push(s);
    }

    // 3. Tables: an empty cell beside its label or under its heading, and a question cell with its
    // answer's space.
    let mut cells: BTreeMap<(usize, usize, usize), Vec<&Block>> = BTreeMap::new();
    for b in blocks {
        if let Some(c) = b.cell {
            cells.entry(c).or_default().push(b);
        }
    }
    let text_of = |c: &[&Block]| {
        c.iter()
            .filter(|b| !b.empty())
            .map(|b| b.label())
            .collect::<Vec<_>>()
            .join(" ")
    };
    // A table of one column whose short first row heads what is under it is a question laid out as a
    // form lays one out: its label above, its answer's space below.
    let columns = |t: usize| -> usize {
        cells
            .keys()
            .filter(|(tt, _, _)| *tt == t)
            .map(|(_, _, c)| c + 1)
            .max()
            .unwrap_or(0)
    };
    let heads_a_column = |t: usize, r: usize, c: usize, inside: &[&Block]| -> bool {
        let words = text_of(inside).split_whitespace().count();
        r == 0
            && c == 0
            && columns(t) == 1
            && (1..=15).contains(&words)
            && inside.iter().filter(|b| !b.empty()).count() == 1
            && cells.contains_key(&(t, 1, 0))
    };
    // A table's first row is a row of column headings when it has two columns or more, rows under it,
    // and a short label in every cell of it.
    let heading_row = |t: usize| -> bool {
        let first: Vec<_> = cells
            .iter()
            .filter(|((tt, r, _), _)| *tt == t && *r == 0)
            .collect();
        columns(t) >= 2
            && cells.keys().any(|(tt, r, _)| *tt == t && *r > 0)
            && first.iter().all(|(_, inside)| {
                let n = text_of(inside).split_whitespace().count();
                (1..=8).contains(&n)
            })
    };
    for (&(t, r, c), inside) in &cells {
        if r == 0 && heading_row(t) {
            continue;
        }
        if inside.iter().all(|b| b.empty()) {
            if inside.iter().any(|b| used.contains(&b.index)) {
                continue;
            }
            // An empty cell: under its column's heading, named with its row's label; or else labelled by
            // the cell before it in the row.
            fn first_of<'b>(cell: Option<&Vec<&'b Block>>) -> Option<&'b Block> {
                cell.and_then(|x| x.iter().find(|b| !b.empty()).copied())
            }
            let (label, name) = if r > 0 && heading_row(t) {
                let heading = first_of(cells.get(&(t, 0, c)));
                let row_label = (c > 0).then(|| cells.get(&(t, r, 0))).flatten();
                let name = match (heading, row_label.map(|x| text_of(x))) {
                    (Some(h), Some(rl)) if !rl.is_empty() => Some(format!("{rl}: {}", h.label())),
                    (Some(h), _) => Some(h.label()),
                    _ => None,
                };
                (heading, name)
            } else {
                let beside = c
                    .checked_sub(1)
                    .and_then(|pc| cells.get(&(t, r, pc)))
                    .filter(|p| {
                        !text_of(p).is_empty() && text_of(p).split_whitespace().count() <= 40
                    });
                (first_of(beside), None)
            };
            if let Some(l) = label {
                let mut s = slot(SlotKind::EmptyCell, Some(l), inside.clone());
                if let Some(n) = name {
                    s.label = n;
                }
                used.extend(inside.iter().map(|b| b.index));
                slots.push(s);
            }
            continue;
        }
        // Each question in the cell, with the paragraphs after it up to the next question; a question
        // alone in its cell is answered in the cell beside it, or else in the same column of the next
        // row.
        let heads = heads_a_column(t, r, c, inside);
        let questions: Vec<usize> = inside
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.empty() && !used.contains(&b.index) && (asks(b) || heads))
            .map(|(i, _)| i)
            .collect();
        for (k, &qi) in questions.iter().enumerate() {
            let q = inside[qi];
            let end = questions.get(k + 1).copied().unwrap_or(inside.len());
            let after: Vec<&Block> = inside[qi + 1..end].to_vec();
            let free = |cell: &Vec<&Block>| {
                cell.iter().all(|b| !used.contains(&b.index))
                    && cell.iter().find(|b| !b.empty()).is_none_or(|b| !asks(b))
            };
            let answers = if !after.is_empty() {
                after
            } else if let Some(next) = cells.get(&(t, r, c + 1)).filter(|n| free(n)) {
                next.clone()
            } else {
                cells
                    .get(&(t, r + 1, c))
                    .filter(|n| free(n))
                    .cloned()
                    .unwrap_or_default()
            };
            if answers.iter().any(|b| used.contains(&b.index)) {
                continue;
            }
            used.insert(q.index);
            used.extend(answers.iter().map(|b| b.index));
            slots.push(slot(SlotKind::CellAfterQuestion, Some(q), answers));
        }
    }

    // 4. A question or numbered requirement in the body, then empty paragraphs.
    let mut spaced = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        if b.cell.is_some()
            || b.control.is_some()
            || used.contains(&b.index)
            || b.empty()
            || is_contents(b)
        {
            continue;
        }
        // A heading is a section, unless its own words ask ("3.1 Describe your approach").
        if b.heading.is_some() && !asks_by_rules(&b.label()) {
            continue;
        }
        let space: Vec<&Block> = blocks[i + 1..]
            .iter()
            .take_while(|x| x.empty() && x.cell.is_none() && !used.contains(&x.index))
            .collect();
        let asking = asks(b) || (b.number.is_some() && b.heading.is_none() && space.len() >= 2);
        if asking && !space.is_empty() {
            spaced.push(slot(SlotKind::SpaceAfterQuestion, Some(b), space));
        }
    }
    // A form is known by its own marks, or by three questions or more each left space; a question or two
    // with space after them in a document of sections is a stray line, not a form.
    if !slots.is_empty() || spaced.len() >= 3 {
        slots.extend(spaced);
    }

    if !slots.is_empty() {
        slots.sort_by_key(|s| {
            s.label_paragraph
                .or_else(|| s.answer_paragraphs.first().copied())
                .unwrap_or(0)
        });
        return Slots {
            reading: Reading::Form,
            slots,
        };
    }

    // 5. No form: each heading is a section, its body the paragraphs to the next heading at its level
    // or above.
    let mut sections = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        let Some(level) = b.heading else { continue };
        let title = b
            .style
            .as_deref()
            .is_some_and(|s| matches!(s.to_lowercase().as_str(), "title" | "subtitle"));
        if b.empty() || is_contents(b) || title {
            continue;
        }
        let body: Vec<&Block> = blocks[i + 1..]
            .iter()
            .take_while(|x| x.heading.is_none_or(|l| l > level))
            .filter(|x| x.heading.is_none())
            .collect();
        sections.push(slot(SlotKind::Section, Some(b), body));
    }
    Slots {
        reading: Reading::Template,
        slots: sections,
    }
}

/// A table of contents' heading or entries, which no answer fills.
fn is_contents(b: &Block) -> bool {
    let t = b.text.trim().to_lowercase();
    t == "contents"
        || t == "table of contents"
        || b.style
            .as_deref()
            .is_some_and(|s| s.to_lowercase().starts_with("toc"))
}
