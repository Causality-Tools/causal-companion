//! The package layer under the writer, the template and the updater: relationships, content types,
//! part names, and writing a changed package with every untouched part copied as it is.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Write as _};

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::read::attributes;
use super::xml::esc;
use crate::OfficeError;

pub(crate) const XML_DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

/// One relationship.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rel {
    pub(crate) id: String,
    pub(crate) ty: String,
    pub(crate) target: String,
    /// `External` for a link out of the package.
    pub(crate) mode: Option<String>,
}

impl Rel {
    pub(crate) fn new(id: &str, ty: &str, target: &str) -> Self {
        Self {
            id: id.into(),
            ty: ty.into(),
            target: target.into(),
            mode: None,
        }
    }
}

pub(crate) fn parse_rels(xml: &str) -> Result<Vec<Rel>, ()> {
    Ok(elements(xml, "Relationship")?
        .into_iter()
        .filter_map(|mut a| {
            Some(Rel {
                id: a.remove("Id")?,
                ty: a.remove("Type")?,
                target: a.remove("Target")?,
                mode: a.remove("TargetMode"),
            })
        })
        .collect())
}

pub(crate) fn rels_xml(rels: &[Rel]) -> String {
    let mut out = format!(r#"{XML_DECL}<Relationships xmlns="{REL_NS}">"#);
    for r in rels {
        out.push_str(&format!(
            r#"<Relationship Id="{}" Type="{}" Target="{}"{}/>"#,
            esc(&r.id),
            esc(&r.ty),
            esc(&r.target),
            r.mode
                .as_ref()
                .map_or(String::new(), |m| format!(r#" TargetMode="{}""#, esc(m)))
        ));
    }
    out.push_str("</Relationships>");
    out
}

/// An id no relationship in the list has.
pub(crate) fn fresh_id(rels: &[Rel]) -> String {
    (1..)
        .map(|n| format!("rIdCc{n}"))
        .find(|id| rels.iter().all(|r| &r.id != id))
        .unwrap_or_default()
}

/// The package's content types: defaults by extension, overrides by part.
#[derive(Debug, Clone, Default)]
pub(crate) struct Types {
    pub(crate) defaults: Vec<(String, String)>,
    pub(crate) overrides: Vec<(String, String)>,
}

impl Types {
    pub(crate) fn parse(xml: &str) -> Result<Self, ()> {
        let mut t = Types::default();
        for (local, mut a) in all_elements(xml)? {
            match local.as_str() {
                "Default" => {
                    if let (Some(e), Some(c)) = (a.remove("Extension"), a.remove("ContentType")) {
                        t.defaults.push((e, c));
                    }
                }
                "Override" => {
                    if let (Some(p), Some(c)) = (a.remove("PartName"), a.remove("ContentType")) {
                        t.overrides.push((p.trim_start_matches('/').to_string(), c));
                    }
                }
                _ => {}
            }
        }
        Ok(t)
    }

    pub(crate) fn of(&self, part: &str) -> Option<&str> {
        self.overrides
            .iter()
            .find(|(p, _)| p == part)
            .map(|(_, c)| c.as_str())
    }

    pub(crate) fn set(&mut self, part: &str, ty: &str) {
        self.overrides.retain(|(p, _)| p != part);
        self.overrides.push((part.to_string(), ty.to_string()));
    }

    pub(crate) fn xml(&self) -> String {
        let mut out = format!(r#"{XML_DECL}<Types xmlns="{TYPES_NS}">"#);
        for (e, c) in &self.defaults {
            out.push_str(&format!(
                r#"<Default Extension="{}" ContentType="{}"/>"#,
                esc(e),
                esc(c)
            ));
        }
        for (p, c) in &self.overrides {
            out.push_str(&format!(
                r#"<Override PartName="/{}" ContentType="{}"/>"#,
                esc(p),
                esc(c)
            ));
        }
        out.push_str("</Types>");
        out
    }
}

/// `word/_rels/document.xml.rels` for `word/document.xml`.
pub(crate) fn rels_part_for(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// The part a relationship target names, from the part the relationship belongs to.
pub(crate) fn resolve(from_part: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut path: Vec<&str> = from_part.split('/').collect();
    path.pop();
    for seg in target.split('/') {
        match seg {
            ".." => {
                path.pop();
            }
            "." | "" => {}
            s => path.push(s),
        }
    }
    path.join("/")
}

/// A target for `to_part`, relative to the folder of `from_part`.
pub(crate) fn relative(from_part: &str, to_part: &str) -> String {
    let depth = from_part.matches('/').count();
    format!("{}{to_part}", "../".repeat(depth))
}

/// Writes the package again: parts in `removed` left out, parts in `changed` written anew (new ones
/// after the rest), every other part copied as it is, compressed bytes and all.
pub(crate) fn rebuild(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    changed: &BTreeMap<String, Vec<u8>>,
    removed: &BTreeSet<String>,
) -> Result<Vec<u8>, OfficeError> {
    let not_written = |part: &str| OfficeError::NotWritten {
        part: part.to_string(),
    };
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    let mut done = BTreeSet::new();
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i).map_err(|_| not_written("a part"))?;
        let name = file.name().map_err(|_| not_written("a part"))?.into_owned();
        if removed.contains(&name) {
            continue;
        }
        if let Some(body) = changed.get(&name) {
            drop(file);
            out.start_file(name.as_str(), options)
                .map_err(|_| not_written(&name))?;
            out.write_all(body).map_err(|_| not_written(&name))?;
            done.insert(name);
        } else {
            out.raw_copy_file(file).map_err(|_| not_written(&name))?;
        }
    }
    for (name, body) in changed.iter().filter(|(n, _)| !done.contains(*n)) {
        out.start_file(name.as_str(), options)
            .map_err(|_| not_written(name))?;
        out.write_all(body).map_err(|_| not_written(name))?;
    }
    let cursor = out.finish().map_err(|_| not_written("the zip directory"))?;
    Ok(cursor.into_inner())
}

/// Refuses a template that holds anything that can run: macros, ActiveX controls, or embedded OLE
/// programs (an embedded workbook a chart reads, `.xlsx`, is data and is allowed).
pub(crate) fn refuse_active_content(names: &[String], types: &Types) -> Result<(), OfficeError> {
    let lower: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let macro_type = types
        .overrides
        .iter()
        .chain(types.defaults.iter())
        .any(|(_, t)| {
            t.to_lowercase().contains("macroenabled") || t.to_lowercase().contains("vbaproject")
        });
    if macro_type || lower.iter().any(|n| n.ends_with("vbaproject.bin")) {
        return Err(OfficeError::TemplateHasMacros);
    }
    let active_type = types
        .overrides
        .iter()
        .chain(types.defaults.iter())
        .any(|(_, t)| {
            let t = t.to_lowercase();
            t.contains("activex") || t.contains("oleobject")
        });
    let active_part = lower.iter().any(|n| {
        let embedded = n.contains("/embeddings/");
        n.contains("/activex/")
            || n.rsplit('/')
                .next()
                .is_some_and(|f| f.starts_with("oleobject"))
            || embedded
                && [
                    ".bin", ".xlsm", ".xlsb", ".docm", ".pptm", ".dotm", ".exe", ".dll",
                ]
                .iter()
                .any(|ext| n.ends_with(ext))
    });
    if active_type || active_part {
        return Err(OfficeError::TemplateHasActiveContent);
    }
    Ok(())
}

/// Whether an external relationship may stay: only a hyperlink, which opens nothing by itself. Every
/// other external target (an attached template, a linked OLE object, a frame, a sub-document, a linked
/// picture) fetches content from elsewhere when the file opens.
pub(crate) fn external_allowed(rel: &Rel) -> bool {
    rel.mode.is_none() || rel.ty.ends_with("/relationships/hyperlink")
}

/// `attachedTemplate: https://example.org/t.dotm` for a relationship taken out.
pub(crate) fn describe(rel: &Rel) -> String {
    let kind = rel.ty.rsplit('/').next().unwrap_or("link");
    format!("{kind}: {}", rel.target)
}

/// Parts written anew, by name.
pub(crate) type Changed = BTreeMap<String, Vec<u8>>;

/// Takes every external relationship but hyperlinks out of the kept parts' relationships, except the
/// relationship parts named in `skip` (the caller rewrites those itself). A settings part's
/// `attachedTemplate` element goes with its relationship; any other part that still refers to a
/// relationship taken out makes the template refused, since the file would be broken without it.
/// Returns the parts changed and what was taken out.
pub(crate) fn strip_external(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    names: &[String],
    removed: &BTreeSet<String>,
    skip: &[&str],
) -> Result<(Changed, Vec<String>), OfficeError> {
    let mut changed = BTreeMap::new();
    let mut stripped = Vec::new();
    for rels_name in names
        .iter()
        .filter(|n| n.ends_with(".rels") && !removed.contains(*n) && !skip.contains(&n.as_str()))
    {
        let source = if rels_name == "_rels/.rels" {
            None
        } else {
            Some(
                rels_name
                    .replacen("_rels/", "", 1)
                    .trim_end_matches(".rels")
                    .to_string(),
            )
        };
        if source.as_ref().is_some_and(|s| removed.contains(s)) {
            continue;
        }
        let Some(xml) = super::read::part(zip, rels_name)? else {
            continue;
        };
        let rels = parse_rels(&xml).map_err(|_| OfficeError::TemplateUnreadable)?;
        let (keep, out): (Vec<Rel>, Vec<Rel>) = rels.into_iter().partition(external_allowed);
        if out.is_empty() {
            continue;
        }
        if let Some(source) = &source
            && let Some(body) = super::read::part(zip, source)?
        {
            let mut body = body;
            for rel in &out {
                body = without_attached_template(&body, &rel.id)
                    .map_err(|_| OfficeError::TemplateUnreadable)?;
                if refers_to(&body, &rel.id).map_err(|_| OfficeError::TemplateUnreadable)? {
                    return Err(OfficeError::TemplateHasActiveContent);
                }
            }
            changed.insert(source.clone(), body.into_bytes());
        }
        stripped.extend(out.iter().map(describe));
        changed.insert(rels_name.clone(), rels_xml(&keep).into_bytes());
    }
    Ok((changed, stripped))
}

/// The part without any `attachedTemplate` element naming this relationship.
fn without_attached_template(xml: &str, id: &str) -> Result<String, ()> {
    let mut reader = Reader::from_str(xml);
    let mut cut = None;
    loop {
        let before = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        let event = reader.read_event().map_err(|_| ())?;
        let after = usize::try_from(reader.buffer_position()).map_err(|_| ())?;
        match &event {
            Event::Empty(e) if e.local_name().into_inner() == "attachedTemplate" => {
                if relationship_ids(e)?.iter().any(|v| v == id) {
                    cut = Some((before, after));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(match cut {
        Some((s, e)) => format!("{}{}", &xml[..s], &xml[e..]),
        None => xml.to_string(),
    })
}

/// Whether any element in the part refers to this relationship (an `r:` attribute naming it).
fn refers_to(xml: &str, id: &str) -> Result<bool, ()> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event().map_err(|_| ())? {
            Event::Start(e) | Event::Empty(e) => {
                if relationship_ids(&e)?.iter().any(|v| v == id) {
                    return Ok(true);
                }
            }
            Event::Eof => return Ok(false),
            _ => {}
        }
    }
}

/// The values of an element's `r:` attributes (`r:id`, `r:link`, `r:embed`, …).
fn relationship_ids(e: &quick_xml::events::BytesStart<'_>) -> Result<Vec<String>, ()> {
    let mut out = Vec::new();
    for a in e.attributes() {
        let a = a.map_err(|_| ())?;
        if a.key.into_inner().starts_with("r:") {
            out.push(
                a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                    .map_err(|_| ())?
                    .into_owned(),
            );
        }
    }
    Ok(out)
}

/// The parts of any citation map already in the package: the map, its relationships and the item
/// properties they point at.
pub(crate) fn stale_maps(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    names: &[String],
) -> Result<BTreeSet<String>, OfficeError> {
    let mut out = BTreeSet::new();
    for name in names
        .iter()
        .filter(|n| n.starts_with("customXml/") && n.ends_with(".xml") && !n.contains("/_rels/"))
    {
        let Some(x) = super::read::part(zip, name)? else {
            continue;
        };
        if !root_in(&x, super::xml::CITATIONS_NS) {
            continue;
        }
        let rels_name = rels_part_for(name);
        if let Some(r) = super::read::part(zip, &rels_name)? {
            for rel in parse_rels(&r).map_err(|_| OfficeError::Damaged {
                part: rels_name.clone(),
            })? {
                out.insert(resolve(name, &rel.target));
            }
        }
        out.insert(rels_name);
        out.insert(name.clone());
    }
    Ok(out)
}

/// Whether the part's root element is in this namespace.
pub(crate) fn root_in(xml: &str, ns: &str) -> bool {
    let mut reader = quick_xml::NsReader::from_str(xml);
    loop {
        match reader.read_resolved_event() {
            Ok((n, Event::Start(_) | Event::Empty(_))) => return super::read::in_ns(&n, ns),
            Ok((_, Event::Eof)) | Err(_) => return false,
            Ok(_) => {}
        }
    }
}

/// A new package from parts written in this order.
pub(crate) fn zip_new(parts: &[(String, Vec<u8>)]) -> Result<Vec<u8>, OfficeError> {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in parts {
        let failed = || OfficeError::NotWritten { part: name.clone() };
        out.start_file(name.as_str(), options)
            .map_err(|_| failed())?;
        out.write_all(body).map_err(|_| failed())?;
    }
    let cursor = out.finish().map_err(|_| OfficeError::NotWritten {
        part: "the zip directory".into(),
    })?;
    Ok(cursor.into_inner())
}

/// Every element with this local name, as a map of its attributes.
pub(crate) fn elements(xml: &str, local: &str) -> Result<Vec<Attrs>, ()> {
    Ok(all_elements(xml)?
        .into_iter()
        .filter(|(l, _)| l == local)
        .map(|(_, a)| a)
        .collect())
}

/// An element's attributes by local name.
type Attrs = BTreeMap<String, String>;

/// Every element, by local name, with its attributes.
fn all_elements(xml: &str) -> Result<Vec<(String, Attrs)>, ()> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match reader.read_event().map_err(|_| ())? {
            Event::Start(e) | Event::Empty(e) => {
                let local = e.local_name().into_inner().to_string();
                out.push((local, attributes(&e)?.into_iter().collect()));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_resolve_from_their_part_and_back() {
        assert_eq!(
            rels_part_for("word/document.xml"),
            "word/_rels/document.xml.rels"
        );
        assert_eq!(
            resolve("word/document.xml", "styles.xml"),
            "word/styles.xml"
        );
        assert_eq!(
            resolve("word/document.xml", "../customXml/item1.xml"),
            "customXml/item1.xml"
        );
        assert_eq!(resolve("", "/word/document.xml"), "word/document.xml");
        assert_eq!(
            relative("word/document.xml", "customXml/a.xml"),
            "../customXml/a.xml"
        );
    }

    #[test]
    fn relationships_and_content_types_read_and_write_alike() {
        let rels = vec![
            Rel::new("rId1", "t/styles", "styles.xml"),
            Rel {
                mode: Some("External".into()),
                ..Rel::new("rId2", "t/link", "https://example.org/?a=1&b=2")
            },
        ];
        assert_eq!(parse_rels(&rels_xml(&rels)), Ok(rels.clone()));
        assert_eq!(fresh_id(&rels), "rIdCc1");
        let mut t = Types::default();
        t.defaults.push(("xml".into(), "application/xml".into()));
        t.set("word/document.xml", "a");
        t.set("word/document.xml", "b");
        let back = Types::parse(&t.xml()).expect("parses");
        assert_eq!(back.of("word/document.xml"), Some("b"));
        assert_eq!(back.defaults, t.defaults);
    }
}
