//! What the deck tests share: a package's parts read and written again, its XML's elements, and the
//! check that a package is consistent.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

pub fn parts(file: &[u8]) -> BTreeMap<String, String> {
    let mut zip = ZipArchive::new(Cursor::new(file)).expect("a zip");
    let mut out = BTreeMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("an entry");
        let mut s = String::new();
        f.read_to_string(&mut s).expect("text");
        out.insert(f.name().expect("a name").into_owned(), s);
    }
    out
}

pub fn rezip(parts: &BTreeMap<String, String>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut names: Vec<&String> = parts.keys().collect();
    names.sort_by_key(|n| *n != "[Content_Types].xml");
    for name in names {
        zip.start_file(name.as_str(), SimpleFileOptions::default())
            .expect("starts");
        zip.write_all(parts[name].as_bytes()).expect("writes");
    }
    zip.finish().expect("finishes").into_inner()
}

pub fn edited(file: &[u8], part: &str, f: impl FnOnce(&str) -> String) -> Vec<u8> {
    let mut p = parts(file);
    let body = f(&p[part]);
    p.insert(part.to_string(), body);
    rezip(&p)
}

/// Every element of a part, by qualified name, with its attributes; panics if the XML does not parse.
pub fn elements(xml: &str) -> Vec<(String, BTreeMap<String, String>)> {
    let mut r = Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match r.read_event().expect("the XML parses") {
            Event::Start(e) | Event::Empty(e) => {
                let attrs = e
                    .attributes()
                    .map(|a| {
                        let a = a.expect("an attribute");
                        (
                            a.key.into_inner().to_string(),
                            a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                .expect("a value")
                                .into_owned(),
                        )
                    })
                    .collect();
                out.push((e.name().into_inner().to_string(), attrs));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

/// Every part parses, every internal relationship lands on a part, every part has a content type,
/// and every content-type override names a part.
pub fn consistent(p: &BTreeMap<String, String>) {
    for body in p.values() {
        elements(body);
    }
    let types = elements(&p["[Content_Types].xml"]);
    let defaults: BTreeSet<&str> = types
        .iter()
        .filter(|(n, _)| n == "Default")
        .map(|(_, a)| a["Extension"].as_str())
        .collect();
    let overrides: BTreeSet<&str> = types
        .iter()
        .filter(|(n, _)| n == "Override")
        .map(|(_, a)| a["PartName"].trim_start_matches('/'))
        .collect();
    for name in p.keys() {
        let ext = name.rsplit('.').next().unwrap_or("");
        assert!(
            overrides.contains(name.as_str()) || defaults.contains(ext),
            "{name} has no content type"
        );
    }
    for o in &overrides {
        assert!(p.contains_key(*o), "a content type for a missing part {o}");
    }
    for (rels, body) in p.iter().filter(|(n, _)| n.ends_with(".rels")) {
        let base = rels.split("_rels/").next().unwrap_or("");
        for (_, a) in elements(body).iter().filter(|(n, _)| n == "Relationship") {
            if a.get("TargetMode").is_some() {
                continue;
            }
            let mut path: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
            for seg in a["Target"].split('/') {
                match seg {
                    ".." => {
                        path.pop();
                    }
                    s => path.push(s),
                }
            }
            let target = path.join("/");
            assert!(p.contains_key(&target), "{rels} points at missing {target}");
        }
    }
}

/// The text of every `a:t` in a part, joined with spaces.
pub fn texts(xml: &str) -> String {
    let mut r = Reader::from_str(xml);
    let (mut out, mut in_t) = (Vec::new(), false);
    loop {
        match r.read_event().expect("parses") {
            Event::Start(e) if e.name().into_inner() == "a:t" => in_t = true,
            Event::End(e) if e.name().into_inner() == "a:t" => in_t = false,
            Event::Text(t) if in_t => out.push(t.xml10_content().into_owned()),
            Event::GeneralRef(g) if in_t => out.push(
                quick_xml::escape::resolve_predefined_entity(&g.into_inner())
                    .unwrap_or("")
                    .to_string(),
            ),
            Event::Eof => break,
            _ => {}
        }
    }
    out.join("")
}
