//! A Word file's structure as Word shows it (S146): which paragraphs are headings, from their styles'
//! outline levels, and the automatic numbers Word draws before a paragraph ("3.1.4", "(a)", "ii."),
//! counted from the numbering part as Word counts them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use quick_xml::NsReader;
use quick_xml::events::Event;

use super::read::{attributes, in_ns};
use super::xml::W_NS;

/// What a paragraph's properties say: its style, its own numbering and outline level.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ParaProps {
    pub style: Option<String>,
    pub num_id: Option<String>,
    pub ilvl: Option<u8>,
    pub outline: Option<u8>,
}

/// One style: what it is based on, its outline level and numbering.
#[derive(Debug, Clone, Default)]
struct Style {
    based_on: Option<String>,
    name: Option<String>,
    props: ParaProps,
}

/// One level of a list: how it starts, counts and draws its number.
#[derive(Debug, Clone, Default)]
struct Level {
    start: u32,
    format: String,
    text: String,
    legal: bool,
}

#[derive(Debug, Clone, Default)]
struct Abstract {
    levels: BTreeMap<u8, Level>,
    /// A list defined by a numbering style points at it by name.
    style_link: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Num {
    abstract_id: String,
    /// Levels this instance starts again (`startOverride`), and levels it redefines.
    starts: BTreeMap<u8, u32>,
    levels: BTreeMap<u8, Level>,
}

/// The styles and lists of one file, and the counters of the lists read so far.
#[derive(Debug, Default)]
pub(crate) struct Structure {
    styles: HashMap<String, Style>,
    abstracts: HashMap<String, Abstract>,
    nums: HashMap<String, Num>,
    /// Each list's counters by level, kept per abstract list as Word keeps them.
    counters: HashMap<String, BTreeMap<u8, u32>>,
    /// List instances whose start overrides have been applied.
    started: BTreeSet<(String, u8)>,
}

/// What goes before a paragraph's text: its heading level and its number.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Prefix {
    /// 1 for a top heading; none for body text.
    pub heading: Option<u8>,
    /// The number as Word draws it ("3.1.4", "(a)"), or `-` for a bullet; with its list level.
    pub number: Option<(String, u8)>,
}

impl Structure {
    /// Reads the styles and numbering parts (either may be absent).
    pub(crate) fn parse(styles: Option<&str>, numbering: Option<&str>) -> Result<Self, ()> {
        let mut s = Self::default();
        if let Some(xml) = styles {
            s.styles = parse_styles(xml)?;
        }
        if let Some(xml) = numbering {
            (s.abstracts, s.nums) = parse_numbering(xml)?;
        }
        Ok(s)
    }

    /// The paragraph's prefix, counting its number: call once per paragraph, in document order.
    pub(crate) fn prefix(&mut self, p: &ParaProps, in_table: bool) -> Prefix {
        let style = p.style.clone().or_else(|| self.default_style());
        let chain = self.chain(style.as_deref());
        let outline = p
            .outline
            .or_else(|| chain.iter().find_map(|s| s.props.outline));
        let named = chain
            .iter()
            .find_map(|s| heading_by_name(s.name.as_deref()));
        let heading = if in_table {
            None
        } else {
            outline.filter(|l| *l < 9).map(|l| l + 1).or(named)
        };
        // Direct numbering wins; numId 0 takes the style's away.
        let num_id = p
            .num_id
            .clone()
            .or_else(|| chain.iter().find_map(|s| s.props.num_id.clone()));
        let ilvl = p
            .ilvl
            .or_else(|| chain.iter().find_map(|s| s.props.ilvl))
            .unwrap_or(0);
        let number = num_id
            .filter(|id| id != "0")
            .and_then(|id| self.count(&id, ilvl.min(8)));
        Prefix { heading, number }
    }

    fn default_style(&self) -> Option<String> {
        self.styles
            .iter()
            .find(|(_, s)| s.name.as_deref() == Some("Normal"))
            .map(|(id, _)| id.clone())
    }

    /// The style and those it is based on, nearest first.
    fn chain(&self, style: Option<&str>) -> Vec<Style> {
        let mut out = Vec::new();
        let mut next = style.map(str::to_string);
        while let Some(id) = next {
            if out.len() > 16 {
                break;
            }
            let Some(s) = self.styles.get(&id) else {
                break;
            };
            next = s.based_on.clone();
            out.push(s.clone());
        }
        out
    }

    /// Counts a numbered paragraph and draws its number.
    fn count(&mut self, num_id: &str, ilvl: u8) -> Option<(String, u8)> {
        let num = self.nums.get(num_id)?.clone();
        let abstract_id = self.resolve_abstract(&num.abstract_id);
        let abs = self.abstracts.get(&abstract_id)?.clone();
        let level_of =
            |l: u8| -> Option<Level> { num.levels.get(&l).or_else(|| abs.levels.get(&l)).cloned() };
        let level = level_of(ilvl)?;
        let counters = self.counters.entry(abstract_id).or_default();
        // A list instance that starts a level again does so the first time it is used.
        if let Some(start) = num.starts.get(&ilvl)
            && self.started.insert((num_id.to_string(), ilvl))
        {
            counters.insert(ilvl, start.saturating_sub(1));
        }
        let n = counters
            .get(&ilvl)
            .map_or(level.start, |c| c.saturating_add(1));
        counters.insert(ilvl, n);
        // A deeper level starts again under a new number at this one.
        counters.retain(|l, _| *l <= ilvl);
        if level.format == "bullet" {
            return Some(("-".into(), ilvl));
        }
        if level.format == "none" && !level.text.contains('%') {
            return (!level.text.trim().is_empty()).then(|| (level.text.trim().to_string(), ilvl));
        }
        let mut text = level.text.clone();
        for l in (0..=ilvl).rev() {
            let place = format!("%{}", l + 1);
            if !text.contains(&place) {
                continue;
            }
            let lv = level_of(l).unwrap_or_default();
            let value = counters.get(&l).copied().unwrap_or(lv.start);
            let format = if level.legal {
                "decimal"
            } else {
                lv.format.as_str()
            };
            text = text.replace(&place, &format_number(value, format));
        }
        let text = text.trim().to_string();
        (!text.is_empty()).then_some((text, ilvl))
    }

    /// A list defined by a numbering style: the abstract list that style's numbering uses.
    fn resolve_abstract(&self, id: &str) -> String {
        let Some(link) = self.abstracts.get(id).and_then(|a| a.style_link.clone()) else {
            return id.to_string();
        };
        let linked = self
            .styles
            .get(&link)
            .and_then(|s| s.props.num_id.clone())
            .and_then(|n| self.nums.get(&n))
            .map(|n| n.abstract_id.clone());
        match linked {
            Some(a) if a != id && self.abstracts.get(&a).is_some_and(|x| !x.levels.is_empty()) => a,
            _ => id.to_string(),
        }
    }
}

/// "heading 2" is level 2; "Title" is level 1.
fn heading_by_name(name: Option<&str>) -> Option<u8> {
    let name = name?.to_lowercase();
    if name == "title" {
        return Some(1);
    }
    name.strip_prefix("heading ")?
        .parse::<u8>()
        .ok()
        .filter(|n| (1..=9).contains(n))
}

/// A counter in a list's format, as Word draws it.
pub(crate) fn format_number(n: u32, format: &str) -> String {
    match format {
        "lowerLetter" => letters(n).to_lowercase(),
        "upperLetter" => letters(n),
        "lowerRoman" => roman(n).to_lowercase(),
        "upperRoman" => roman(n),
        "decimalZero" => format!("{n:02}"),
        "ordinal" => format!("{n}{}", ordinal_suffix(n)),
        _ => n.to_string(),
    }
}

/// Word's letters: A to Z, then AA, BB.
fn letters(n: u32) -> String {
    if n == 0 {
        return String::new();
    }
    let c = char::from(b'A' + ((n - 1) % 26) as u8);
    std::iter::repeat_n(c, ((n - 1) / 26 + 1) as usize).collect()
}

fn roman(mut n: u32) -> String {
    const NUMERALS: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (value, numeral) in NUMERALS {
        while n >= value {
            out.push_str(numeral);
            n -= value;
        }
    }
    out
}

fn ordinal_suffix(n: u32) -> &'static str {
    match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    }
}

/// An element of a part: its local name, whether it starts (else ends), and its attributes.
type Element = (String, bool, HashMap<String, String>);

/// The abstract lists and the list instances of a numbering part, by id.
type Lists = (HashMap<String, Abstract>, HashMap<String, Num>);

/// Every element of a part, in order, in the main namespace; an empty element as a start then an end.
pub(super) fn events(xml: &str) -> Result<Vec<Element>, ()> {
    let mut reader = NsReader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match reader.read_resolved_event().map_err(|_| ())? {
            (ns, Event::Start(e)) if in_ns(&ns, W_NS) => {
                out.push((
                    e.local_name().into_inner().to_string(),
                    true,
                    attributes(&e)?,
                ));
            }
            (ns, Event::Empty(e)) if in_ns(&ns, W_NS) => {
                let name = e.local_name().into_inner().to_string();
                out.push((name.clone(), true, attributes(&e)?));
                out.push((name, false, HashMap::new()));
            }
            (ns, Event::End(e)) if in_ns(&ns, W_NS) => {
                out.push((
                    e.local_name().into_inner().to_string(),
                    false,
                    HashMap::new(),
                ));
            }
            (_, Event::Eof) => break,
            _ => {}
        }
    }
    Ok(out)
}

fn val(a: &HashMap<String, String>) -> Option<String> {
    a.get("val").cloned()
}

fn parse_styles(xml: &str) -> Result<HashMap<String, Style>, ()> {
    let mut out = HashMap::new();
    let mut current: Option<(String, Style)> = None;
    // Inside the style's run properties nothing is a paragraph's.
    let mut in_rpr = 0usize;
    for (name, start, a) in events(xml)? {
        match (name.as_str(), start) {
            ("style", true) => {
                current = a.get("styleId").cloned().map(|id| (id, Style::default()));
            }
            ("style", false) => {
                if let Some((id, s)) = current.take() {
                    out.insert(id, s);
                }
            }
            ("rPr", true) => in_rpr += 1,
            ("rPr", false) => in_rpr = in_rpr.saturating_sub(1),
            _ if in_rpr > 0 => {}
            (n, true) => {
                if let Some((_, s)) = current.as_mut() {
                    match n {
                        "basedOn" => s.based_on = val(&a),
                        "name" => s.name = val(&a),
                        "outlineLvl" => s.props.outline = val(&a).and_then(|v| v.parse().ok()),
                        "numId" => s.props.num_id = val(&a),
                        "ilvl" => s.props.ilvl = val(&a).and_then(|v| v.parse().ok()),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn parse_numbering(xml: &str) -> Result<Lists, ()> {
    let mut abstracts = HashMap::new();
    let mut nums = HashMap::new();
    let mut abs: Option<(String, Abstract)> = None;
    let mut num: Option<(String, Num)> = None;
    let mut level: Option<(u8, Level)> = None;
    // A num's `lvlOverride` names the level its `startOverride` or `lvl` is for.
    let mut override_level: Option<u8> = None;
    for (name, start, a) in events(xml)? {
        match (name.as_str(), start) {
            ("abstractNum", true) => {
                abs = a
                    .get("abstractNumId")
                    .cloned()
                    .map(|id| (id, Abstract::default()));
            }
            ("abstractNum", false) => {
                if let Some((id, x)) = abs.take() {
                    abstracts.insert(id, x);
                }
            }
            ("num", true) => {
                num = a.get("numId").cloned().map(|id| (id, Num::default()));
            }
            ("num", false) => {
                if let Some((id, x)) = num.take() {
                    nums.insert(id, x);
                }
            }
            ("abstractNumId", true) => {
                if let Some((_, n)) = num.as_mut() {
                    n.abstract_id = val(&a).unwrap_or_default();
                }
            }
            ("lvlOverride", true) => override_level = a.get("ilvl").and_then(|v| v.parse().ok()),
            ("lvlOverride", false) => override_level = None,
            ("startOverride", true) => {
                if let (Some((_, n)), Some(l)) = (num.as_mut(), override_level) {
                    n.starts
                        .insert(l, val(&a).and_then(|v| v.parse().ok()).unwrap_or(1));
                }
            }
            ("lvl", true) => {
                let l = a
                    .get("ilvl")
                    .and_then(|v| v.parse().ok())
                    .or(override_level)
                    .unwrap_or(0);
                level = Some((
                    l,
                    Level {
                        start: 1,
                        format: "decimal".into(),
                        ..Level::default()
                    },
                ));
            }
            ("lvl", false) => {
                if let Some((l, lv)) = level.take() {
                    if let Some((_, n)) = num.as_mut() {
                        n.levels.insert(l, lv);
                    } else if let Some((_, x)) = abs.as_mut() {
                        x.levels.insert(l, lv);
                    }
                }
            }
            ("start", true) => {
                if let Some((_, lv)) = level.as_mut() {
                    lv.start = val(&a).and_then(|v| v.parse().ok()).unwrap_or(1);
                }
            }
            ("numFmt", true) => {
                if let Some((_, lv)) = level.as_mut() {
                    lv.format = val(&a).unwrap_or_else(|| "decimal".into());
                }
            }
            ("lvlText", true) => {
                if let Some((_, lv)) = level.as_mut() {
                    lv.text = val(&a).unwrap_or_default();
                }
            }
            ("isLgl", true) => {
                if let Some((_, lv)) = level.as_mut() {
                    lv.legal = val(&a).is_none_or(|v| v != "0" && v != "false");
                }
            }
            ("numStyleLink" | "styleLink", true) if level.is_none() => {
                if let Some((_, x)) = abs.as_mut()
                    && name == "numStyleLink"
                {
                    x.style_link = val(&a);
                }
            }
            _ => {}
        }
    }
    Ok((abstracts, nums))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_drawn_in_words_formats() {
        assert_eq!(format_number(3, "decimal"), "3");
        assert_eq!(format_number(1, "lowerLetter"), "a");
        assert_eq!(format_number(27, "upperLetter"), "AA");
        assert_eq!(format_number(4, "lowerRoman"), "iv");
        assert_eq!(format_number(14, "upperRoman"), "XIV");
        assert_eq!(format_number(7, "decimalZero"), "07");
        assert_eq!(format_number(22, "ordinal"), "22nd");
        assert_eq!(format_number(12, "ordinal"), "12th");
    }
}
