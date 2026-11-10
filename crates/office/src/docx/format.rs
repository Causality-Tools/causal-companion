//! Changes a paragraph's formatting as tracked changes: bold, italic and underline on its runs, each
//! run keeping what it was in a `w:rPrChange`, and its paragraph style, the paragraph keeping what it
//! was in a `w:pPrChange`, all under the agent's name and the time given (Outputs.md, "Updating a
//! document"). With an [`Explanation`] the change carries a Word comment saying why, as a replaced
//! paragraph's does.
//!
//! As in the text updater, every part but the main document is copied as it is, and in the main
//! document only the changed paragraph is rewritten. A style is one of the document's own, found in its
//! styles part by the name Word shows or by its id; none is ever added. Nobody else's markup is
//! altered: text inside another author's tracked insertion, or carrying their formatting change, is
//! left byte for byte and its author reported, and deleted text is never formatted.
//!
//! Whether a run is bold already is read from the run itself, then its character style, the
//! paragraph's style and the document's defaults, each style through what it is based on. Table styles
//! and the toggling of a property set at two levels are not followed: such a run is given the
//! formatting asked for outright, which reads the same.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::Cursor;

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::markup::related;
use super::package::rebuild;
use super::read::{attributes, main_document_part, part};
use super::structure::events;
use super::update::{
    Explanation, ParagraphTarget, Revision, add_comment, locate, qualified_prefix,
};
use super::xml::esc;
use crate::OfficeError;

/// The formatting to give a paragraph. What is `None` is left as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Formatting {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    /// One of the document's own paragraph styles, by the name Word shows ("Heading 2") or its id.
    pub style: Option<String>,
}

impl Formatting {
    /// Whether nothing is asked for.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A file with a paragraph's formatting changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Formatted {
    pub bytes: Vec<u8>,
    /// The other authors whose tracked changes hold some of the paragraph's text: that text is left
    /// exactly as it was.
    pub held_by: Vec<String>,
}

/// Bold, italic, underline: the elements that carry each, the first deciding whether it is on.
const TOGGLES: [&[&str]; 3] = [&["b", "bCs"], &["i", "iCs"], &["u"]];

/// The order Word writes a run's properties in.
const RUN_ORDER: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
];

/// Changes one paragraph's formatting as tracked changes by `revision`, with a comment giving the
/// explanation if there is one, and returns the new file. The original bytes are not touched. Refused
/// when the style is not one of the document's, when the paragraph already reads as asked, and when
/// all it would change is inside another author's tracked changes.
pub fn format_paragraph_tracked(
    docx: &[u8],
    target: &ParagraphTarget,
    formatting: &Formatting,
    revision: &Revision,
    explanation: Option<&Explanation>,
) -> Result<Formatted, OfficeError> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).map_err(|_| OfficeError::NotAWordFile)?;
    let main = main_document_part(&mut zip)?;
    let document = part(&mut zip, &main)?.ok_or(OfficeError::NotAWordFile)?;
    let (start, end, max_id) = locate(&mut zip, &document, &main, target)?;
    let styles = match related(&mut zip, &main)?
        .into_iter()
        .find(|(kind, _)| kind == "styles")
    {
        Some((_, name)) => match part(&mut zip, &name)? {
            Some(xml) => Styles::parse(&xml).map_err(|_| OfficeError::Damaged { part: name })?,
            None => Styles::default(),
        },
        None => Styles::default(),
    };
    let xml = &document[start..end];
    let para = read_paragraph(xml, &revision.author)
        .map_err(|_| OfficeError::Damaged { part: main.clone() })?;
    let ppr = para.ppr.as_ref();

    // The style: one of the document's own, and only when it is not the paragraph's already.
    let style_now = child(ppr, "pStyle")
        .and_then(|c| c.val.clone())
        .or_else(|| styles.default_paragraph().map(|d| d.id.clone()));
    let new_style = match formatting.style.as_deref() {
        Some(asked) => {
            let found = styles
                .named(asked)
                .ok_or_else(|| OfficeError::StyleNotFound {
                    style: asked.trim().to_string(),
                    styles: styles.names(),
                })?;
            (style_now.as_deref() != Some(found.id.as_str())).then(|| found.id.clone())
        }
        None => None,
    };
    let style_change = child(ppr, "pPrChange");
    if new_style.is_some()
        && let Some(theirs) = style_change.and_then(|c| other_author(c, &revision.author))
    {
        return Err(OfficeError::FormattingHeld {
            target: target.to_string(),
            author: theirs,
        });
    }
    let style_after = new_style.as_deref().or(style_now.as_deref());

    // The runs: each one's bold, italic and underline as it reads now, against what is asked.
    let asked = [formatting.bold, formatting.italic, formatting.underline];
    let mut held_by: Vec<String> = Vec::new();
    let mut run_changes: Vec<(&Run, [Option<bool>; 3])> = Vec::new();
    if asked.iter().any(Option::is_some) {
        for run in para.runs.iter().filter(|r| r.text) {
            let rpr = run.rpr.as_ref();
            let holder = run.held_by.clone().or_else(|| {
                child(rpr, "rPrChange").and_then(|c| other_author(c, &revision.author))
            });
            if let Some(author) = holder {
                if !held_by.contains(&author) {
                    held_by.push(author);
                }
                continue;
            }
            let character_style = child(rpr, "rStyle").and_then(|c| c.val.as_deref());
            let from_styles = styles.resolve(&[character_style, style_after]);
            let mut set = [None; 3];
            for (i, want) in asked.iter().enumerate() {
                let now = child(rpr, TOGGLES[i][0])
                    .map_or(from_styles[i], |c| is_on(TOGGLES[i][0], c.val.as_deref()));
                if let Some(want) = *want
                    && want != now
                {
                    set[i] = Some(want);
                }
            }
            if set.iter().any(Option::is_some) {
                run_changes.push((run, set));
            }
        }
    }
    if new_style.is_none() && run_changes.is_empty() {
        let target = target.to_string();
        return Err(match held_by.into_iter().next() {
            Some(author) => OfficeError::FormattingHeld { target, author },
            None => OfficeError::FormattingUnchanged { target },
        });
    }

    let mut changed: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut id = max_id + 1;
    let comment = match explanation {
        Some(e) => {
            let c = add_comment(&mut zip, &main, e, revision, max_id, &mut changed)?;
            id = c + 1;
            Some(c)
        }
        None => None,
    };
    let p = para.prefix.as_str();
    let author = esc(&revision.author).into_owned();
    let date = esc(&revision.date).into_owned();
    let mut stamp = || {
        let s = format!(r#"{p}id="{id}" {p}author="{author}" {p}date="{date}""#);
        id += 1;
        s
    };
    let raw = |c: &Child| &xml[c.start..c.end];
    let no_children: &[Child] = &[];

    // The paragraph's properties with the new style first, and what they were kept in the change.
    let new_ppr = new_style.as_deref().map(|style| {
        let old = ppr.map_or(no_children, |p| p.children.as_slice());
        let mut out = format!(r#"<{p}pPr><{p}pStyle {p}val="{}"/>"#, esc(style));
        for c in old.iter().filter(|c| c.local != "pStyle") {
            out.push_str(raw(c));
        }
        // A change of the agent's own already holds what the paragraph was before it.
        if style_change.is_none() {
            let was: String = old
                .iter()
                .filter(|c| !matches!(c.local.as_str(), "rPr" | "sectPr" | "pPrChange"))
                .map(raw)
                .collect();
            let _ = write!(
                out,
                "<{p}pPrChange {}>{}</{p}pPrChange>",
                stamp(),
                wrapped(p, "pPr", &was)
            );
        }
        let _ = write!(out, "</{p}pPr>");
        out
    });
    let (range_start, range_end) = match comment {
        Some(c) => (
            format!(r#"<{p}commentRangeStart {p}id="{c}"/>"#),
            format!(
                r#"<{p}commentRangeEnd {p}id="{c}"/><{p}r><{p}commentReference {p}id="{c}"/></{p}r>"#
            ),
        ),
        None => (String::new(), String::new()),
    };
    let Some(close_start) = para.close_start else {
        // `<w:p/>`: opened, to hold its new properties.
        let open = xml.trim_end_matches('>').trim_end_matches('/');
        let rewritten = format!(
            "{open}>{}{range_start}{range_end}</{p}p>",
            new_ppr.unwrap_or_default()
        );
        let updated = format!("{}{rewritten}{}", &document[..start], &document[end..]);
        changed.insert(main, updated.into_bytes());
        return Ok(Formatted {
            bytes: rebuild(&mut zip, &changed, &BTreeSet::new())?,
            held_by,
        });
    };

    // Each edit replaces a byte range of the paragraph, in the order they come.
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let (head_start, head_end) = ppr.map_or((para.open_end, para.open_end), |p| (p.start, p.end));
    let head = new_ppr.unwrap_or_else(|| xml[head_start..head_end].to_string());
    edits.push((head_start, head_end, format!("{head}{range_start}")));
    for (run, set) in run_changes {
        let old = run
            .rpr
            .as_ref()
            .map_or(no_children, |p| p.children.as_slice());
        let replaced: Vec<&str> = (0..3)
            .filter(|&i| set[i].is_some())
            .flat_map(|i| TOGGLES[i].iter().copied())
            .collect();
        let mut kept: Vec<(usize, String)> = old
            .iter()
            .filter(|c| c.local != "rPrChange" && !replaced.contains(&c.local.as_str()))
            .map(|c| (rank(&c.local), raw(c).to_string()))
            .collect();
        for (i, want) in set.iter().enumerate() {
            let Some(want) = *want else { continue };
            for name in TOGGLES[i] {
                let element = match (*name, want) {
                    ("u", true) => format!(r#"<{p}u {p}val="single"/>"#),
                    ("u", false) => format!(r#"<{p}u {p}val="none"/>"#),
                    (_, true) => format!("<{p}{name}/>"),
                    (_, false) => format!(r#"<{p}{name} {p}val="0"/>"#),
                };
                let r = rank(name);
                let at = kept.iter().position(|(k, _)| *k > r).unwrap_or(kept.len());
                kept.insert(at, (r, element));
            }
        }
        let mut rpr = format!("<{p}rPr>");
        for (_, element) in &kept {
            rpr.push_str(element);
        }
        match old.iter().find(|c| c.local == "rPrChange") {
            // A change of the agent's own already holds what the run was before it.
            Some(own) => rpr.push_str(raw(own)),
            None => {
                let was: String = old.iter().map(raw).collect();
                let _ = write!(
                    rpr,
                    "<{p}rPrChange {}>{}</{p}rPrChange>",
                    stamp(),
                    wrapped(p, "rPr", &was)
                );
            }
        }
        let _ = write!(rpr, "</{p}rPr>");
        let (from, to) = run
            .rpr
            .as_ref()
            .map_or((run.open_end, run.open_end), |p| (p.start, p.end));
        edits.push((from, to, rpr));
    }
    edits.push((close_start, close_start, range_end));
    let mut rewritten = String::with_capacity(xml.len() * 2);
    let mut at = 0;
    for (from, to, with) in &edits {
        rewritten.push_str(&xml[at..*from]);
        rewritten.push_str(with);
        at = *to;
    }
    rewritten.push_str(&xml[at..]);
    let updated = format!("{}{rewritten}{}", &document[..start], &document[end..]);
    changed.insert(main, updated.into_bytes());
    Ok(Formatted {
        bytes: rebuild(&mut zip, &changed, &BTreeSet::new())?,
        held_by,
    })
}

/// `<w:rPr>…</w:rPr>` around what it holds, or `<w:rPr/>` around nothing.
fn wrapped(prefix: &str, name: &str, inner: &str) -> String {
    if inner.is_empty() {
        format!("<{prefix}{name}/>")
    } else {
        format!("<{prefix}{name}>{inner}</{prefix}{name}>")
    }
}

/// Where Word writes this run property among the others; one it does not list goes last.
fn rank(local: &str) -> usize {
    RUN_ORDER
        .iter()
        .position(|n| *n == local)
        .unwrap_or(usize::MAX)
}

/// Whether a bold, italic or underline element turns it on: `<w:b/>` does, `<w:b w:val="0"/>` does
/// not; an underline is on with any kind but `none`.
fn is_on(local: &str, val: Option<&str>) -> bool {
    match (local, val) {
        ("u", v) => v.is_some_and(|v| v != "none"),
        (_, None) => true,
        (_, Some(v)) => !matches!(v, "0" | "false" | "off"),
    }
}

/// The author of a tracked change when it is not the agent's own.
fn other_author(change: &Child, agent: &str) -> Option<String> {
    let author = change.author.as_deref().unwrap_or("another author");
    (author != agent).then(|| author.to_string())
}

/// One style of the document: what it is based on, and the bold, italic and underline it sets.
#[derive(Debug, Default)]
struct StyleDef {
    id: String,
    paragraph: bool,
    default: bool,
    name: Option<String>,
    based_on: Option<String>,
    toggles: [Option<bool>; 3],
}

/// The document's styles, and the bold, italic and underline of its defaults.
#[derive(Debug, Default)]
struct Styles {
    defs: Vec<StyleDef>,
    defaults: [Option<bool>; 3],
}

impl Styles {
    fn parse(xml: &str) -> Result<Self, ()> {
        let mut out = Styles::default();
        let mut stack: Vec<String> = Vec::new();
        let mut current: Option<StyleDef> = None;
        let toggle = |name: &str, a: &HashMap<String, String>| {
            TOGGLES
                .iter()
                .position(|t| t[0] == name)
                .map(|i| (i, is_on(name, a.get("val").map(String::as_str))))
        };
        for (name, start, a) in events(xml)? {
            if !start {
                stack.pop();
                if name == "style"
                    && stack.len() == 1
                    && let Some(def) = current.take()
                {
                    out.defs.push(def);
                }
                continue;
            }
            let path: Vec<&str> = stack.iter().map(String::as_str).collect();
            match (path.as_slice(), name.as_str()) {
                (["styles"], "style") => {
                    current = Some(StyleDef {
                        id: a.get("styleId").cloned().unwrap_or_default(),
                        paragraph: a.get("type").is_none_or(|t| t == "paragraph"),
                        default: a
                            .get("default")
                            .is_some_and(|d| is_on("default", Some(d.as_str()))),
                        ..StyleDef::default()
                    });
                }
                (["styles", "style"], "name") => {
                    if let Some(def) = current.as_mut() {
                        def.name = a.get("val").cloned();
                    }
                }
                (["styles", "style"], "basedOn") => {
                    if let Some(def) = current.as_mut() {
                        def.based_on = a.get("val").cloned();
                    }
                }
                (["styles", "style", "rPr"], n) => {
                    if let (Some((i, on)), Some(def)) = (toggle(n, &a), current.as_mut()) {
                        def.toggles[i] = Some(on);
                    }
                }
                (["styles", "docDefaults", "rPrDefault", "rPr"], n) => {
                    if let Some((i, on)) = toggle(n, &a) {
                        out.defaults[i] = Some(on);
                    }
                }
                _ => {}
            }
            stack.push(name);
        }
        Ok(out)
    }

    /// The paragraph style with this id, else the one Word shows under this name, whatever its case.
    fn named(&self, asked: &str) -> Option<&StyleDef> {
        let asked = asked.trim();
        let paragraph = || self.defs.iter().filter(|d| d.paragraph && !d.id.is_empty());
        paragraph().find(|d| d.id == asked).or_else(|| {
            paragraph().find(|d| {
                d.name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(asked))
            })
        })
    }

    /// The document's paragraph styles, by the names Word shows.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .defs
            .iter()
            .filter(|d| d.paragraph && !d.id.is_empty())
            .map(|d| d.name.clone().unwrap_or_else(|| d.id.clone()))
            .collect();
        names.sort();
        names
    }

    /// The style a paragraph has when it names none.
    fn default_paragraph(&self) -> Option<&StyleDef> {
        self.defs.iter().find(|d| d.paragraph && d.default)
    }

    /// Bold, italic and underline as these styles give them, the first that says: each style through
    /// what it is based on, then the document's defaults; off when nothing says.
    fn resolve(&self, styles: &[Option<&str>]) -> [bool; 3] {
        let mut out = [false; 3];
        for (i, slot) in out.iter_mut().enumerate() {
            let from_style = styles.iter().flatten().find_map(|start| {
                let mut id = Some(*start);
                // A chain longer than this is a loop.
                for _ in 0..32 {
                    let def = self.defs.iter().find(|d| Some(d.id.as_str()) == id)?;
                    if let Some(on) = def.toggles[i] {
                        return Some(on);
                    }
                    id = def.based_on.as_deref();
                }
                None
            });
            *slot = from_style.or(self.defaults[i]).unwrap_or(false);
        }
        out
    }
}

/// One element directly inside a paragraph's or a run's properties.
struct Child {
    /// Its local name; `?` and its whole name when it is not WordprocessingML.
    local: String,
    start: usize,
    end: usize,
    val: Option<String>,
    author: Option<String>,
}

/// A paragraph's or a run's properties element: its byte range and what it holds.
struct Props {
    start: usize,
    end: usize,
    children: Vec<Child>,
}

fn child<'a>(props: Option<&'a Props>, local: &str) -> Option<&'a Child> {
    props?.children.iter().find(|c| c.local == local)
}

/// A run of the paragraph that is not deleted.
struct Run {
    /// Where its start tag ends: its properties go here when it has none.
    open_end: usize,
    rpr: Option<Props>,
    /// Whether it holds text, a tab or a symbol: a run holding only a reference mark is not formatted.
    text: bool,
    /// The other author whose tracked insertion it is inside.
    held_by: Option<String>,
}

struct Para {
    /// `w:` in most files.
    prefix: String,
    /// Where its start tag ends.
    open_end: usize,
    /// Where its end tag starts; none for `<w:p/>`.
    close_start: Option<usize>,
    ppr: Option<Props>,
    runs: Vec<Run>,
}

/// Reads one paragraph's properties and runs with their byte ranges. As in the text updater, the
/// paragraph alone does not declare its namespaces: an element is WordprocessingML when it shares the
/// paragraph's prefix. A run inside another run (a text box's) goes with the run that holds it.
fn read_paragraph(xml: &str, agent: &str) -> Result<Para, ()> {
    let mut reader = Reader::from_str(xml);
    // The open elements: local name, whether WordprocessingML, and the other author whose tracked
    // insertion it is.
    let mut stack: Vec<(String, bool, Option<String>)> = Vec::new();
    let mut para: Option<Para> = None;
    // The properties being read and the run being read, each with the depth it opened at.
    let mut props: Option<(Props, usize)> = None;
    let mut run: Option<(Run, usize)> = None;
    let mut in_text = false;
    loop {
        let before = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        let event = reader.read_event().map_err(|_| ())?;
        let after = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let is_start = matches!(event, Event::Start(_));
                let depth = stack.len();
                let qname = e.name().into_inner();
                let local = e.local_name().into_inner();
                let is_w = match &para {
                    Some(p) => qualified_prefix(qname) == p.prefix,
                    None => true,
                };
                let opened = |start: usize| Props {
                    start,
                    end: if is_start { 0 } else { after },
                    children: Vec::new(),
                };
                if para.is_none() {
                    if local != "p" {
                        return Err(());
                    }
                    para = Some(Para {
                        prefix: qualified_prefix(qname),
                        open_end: after,
                        close_start: None,
                        ppr: None,
                        runs: Vec::new(),
                    });
                } else if let Some((p, d)) = props.as_mut() {
                    if depth == *d + 1 {
                        let mut a = attributes(e)?;
                        p.children.push(Child {
                            local: if is_w {
                                local.to_string()
                            } else {
                                format!("?{qname}")
                            },
                            start: before,
                            end: if is_start { 0 } else { after },
                            val: a.remove("val"),
                            author: a.remove("author"),
                        });
                    }
                } else if let Some((r, d)) = run.as_mut() {
                    if is_w && depth == *d + 1 {
                        match local {
                            "rPr" if is_start => props = Some((opened(before), depth)),
                            "rPr" => r.rpr = Some(opened(before)),
                            "t" if is_start => in_text = true,
                            "tab" | "sym" | "noBreakHyphen" => r.text = true,
                            _ => {}
                        }
                    }
                } else if is_w && depth == 1 && local == "pPr" {
                    if is_start {
                        props = Some((opened(before), depth));
                    } else if let Some(p) = para.as_mut() {
                        p.ppr = Some(opened(before));
                    }
                } else if is_w
                    && is_start
                    && local == "r"
                    && !stack
                        .iter()
                        .any(|(n, w, _)| *w && matches!(n.as_str(), "del" | "moveFrom"))
                {
                    let held_by = stack.iter().rev().find_map(|(_, _, other)| other.clone());
                    run = Some((
                        Run {
                            open_end: after,
                            rpr: None,
                            text: false,
                            held_by,
                        },
                        depth,
                    ));
                }
                if is_start {
                    let other = if is_w && matches!(local, "ins" | "moveTo") {
                        let author = attributes(e)?
                            .remove("author")
                            .unwrap_or_else(|| "another author".into());
                        (author != agent).then_some(author)
                    } else {
                        None
                    };
                    stack.push((local.to_string(), is_w, other));
                }
            }
            Event::End(_) => {
                stack.pop();
                let depth = stack.len();
                if let Some((p, d)) = props.as_mut() {
                    if depth == *d + 1 {
                        if let Some(c) = p.children.last_mut() {
                            c.end = after;
                        }
                    } else if depth == *d {
                        p.end = after;
                        let done = props.take().map(|(p, _)| p);
                        match (run.as_mut(), para.as_mut()) {
                            (Some((r, _)), _) => r.rpr = done,
                            (None, Some(p)) => p.ppr = done,
                            (None, None) => {}
                        }
                    }
                } else if let Some((_, d)) = run.as_ref() {
                    if depth == *d + 1 {
                        in_text = false;
                    } else if depth == *d
                        && let (Some((r, _)), Some(p)) = (run.take(), para.as_mut())
                    {
                        p.runs.push(r);
                    }
                } else if depth == 0
                    && let Some(p) = para.as_mut()
                {
                    p.close_start = Some(before);
                }
            }
            Event::Text(_) | Event::GeneralRef(_) if in_text => {
                if let Some((r, _)) = run.as_mut() {
                    r.text = true;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    para.ok_or(())
}
