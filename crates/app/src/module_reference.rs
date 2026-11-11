//! Reference rendered from modules (S055): each module the app carries is rendered into the person's
//! file as `reference/<module>/`: a front page; a page per code, per check, per kind of thing (a
//! taxonomy node) and per kind of link; a page per document type (a kind of source it reads) and per
//! field a document type is read into (what coverage is judged by); a page per search source; its
//! glossary and method; and its harness base, H0. Every page is stamped with the module's hash, and a
//! module whose hash changed is rendered again whole, so an upgrade leaves no page of the old one.
//! Rendered from the manifest alone, so the same module gives the same pages; module words are the
//! module's own opaque strings.

use crate::modules::Loaded;
use crate::work::codex_error;
use crate::{Result, modules};
use cc_codex::{Reference, ReferencePage, Rendered, reference_dir};
use cc_sdk::{CheckTemplate, FieldKind, Floor, SourcesShowAs, is_file};
use cc_store::PersonStore;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// How Reference renders a module, as part of its hash: raise it when the pages are rendered
/// differently, so every module's Reference is rendered again.
const RENDERER: &str = "reference renderer 1";

/// The hash a module's Reference is rendered from: the renderer, its manifest and its text files.
pub(crate) fn hash_of(json: &str, files: &[(&str, &str)]) -> String {
    let mut h = Sha256::new();
    for part in [RENDERER, json] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    let mut files: Vec<&(&str, &str)> = files.iter().collect();
    files.sort();
    for (name, text) in files {
        h.update(name.as_bytes());
        h.update([0]);
        h.update(text.as_bytes());
        h.update([1]);
    }
    hex::encode(h.finalize())[..16].to_string()
}

/// Renders the Reference of every module the app carries into the person's file, at `written_at`, and
/// removes the Reference of any module it no longer carries. A module rendered from the same hash is
/// left as it was. Returns how many pages it wrote.
pub fn render_reference(person: &PersonStore, written_at: &str) -> Result<usize> {
    render_all(person, &modules::loaded()?, written_at)
}

pub(crate) fn render_all(
    person: &PersonStore,
    modules: &[Loaded],
    written_at: &str,
) -> Result<usize> {
    let reference = Reference::new(person).map_err(codex_error)?;
    let mut written = 0;
    let mut carried = BTreeSet::new();
    for l in modules {
        let m = l.manifest();
        carried.insert(m.id.clone());
        let by = format!("the module {} {}", m.id, m.version);
        match reference
            .render(&m.id, &l.hash, &by, written_at, &pages_of(l))
            .map_err(codex_error)?
        {
            Rendered::Unchanged => {}
            Rendered::Written(n) => written += n,
        }
    }
    for gone in reference.modules().map_err(codex_error)? {
        if !carried.contains(&gone) {
            reference.remove(&gone).map_err(codex_error)?;
        }
    }
    Ok(written)
}

/// A page name from a module's word: its letters, digits, `.`, `_` and `-`, any other run of
/// characters as one `-`.
fn slug(word: &str) -> String {
    let mut out = String::new();
    for c in word.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').trim_start_matches('.').to_string();
    if out.is_empty() { "page".into() } else { out }
}

/// Page names that stay distinct: a second word giving the same name takes `-2`, and so on.
#[derive(Default)]
struct Names(BTreeSet<String>);

impl Names {
    fn name(&mut self, folder: &str, word: &str) -> String {
        let base = format!("{folder}{}", slug(word));
        let mut path = format!("{base}.md");
        let mut n = 1;
        while !self.0.insert(path.clone()) {
            n += 1;
            path = format!("{base}-{n}.md");
        }
        path
    }
}

fn kind_words(k: &FieldKind) -> String {
    match k {
        FieldKind::Text => "text".into(),
        FieldKind::Number => "a number".into(),
        FieldKind::Date => "a date".into(),
        FieldKind::Flag => "yes or no".into(),
        FieldKind::OneOf(choices) => format!("one of {}", choices.join(", ")),
        FieldKind::Entity(t) => format!("a thing of the kind {t}"),
    }
}

fn ends_words(ends: &[String]) -> String {
    if ends.is_empty() {
        "any kind of thing".into()
    } else {
        ends.join(", ")
    }
}

fn line(out: &mut String, text: impl AsRef<str>) {
    out.push_str("- ");
    out.push_str(text.as_ref());
    out.push('\n');
}

/// A listing of pages by their paths, or `none` when there are none.
fn listing(out: &mut String, heading: &str, pages: &[(String, String)], none: &str) {
    out.push_str(&format!("\n## {heading}\n\n"));
    if pages.is_empty() {
        out.push_str(none);
        out.push('\n');
    }
    for (path, words) in pages {
        line(out, format!("`{path}`: {words}"));
    }
}

/// A module's prose given as a file: its text, or why it is not shown.
fn prose(l: &Loaded, file: &str) -> String {
    match l.text(file) {
        Some(text) if is_file(file) => text.to_string(),
        _ => format!("The module keeps this in {file}, which the app does not carry as text.\n"),
    }
}

/// Every Reference page of one module, rendered from its manifest and its text files alone.
pub(crate) fn pages_of(l: &Loaded) -> Vec<ReferencePage> {
    let m = l.manifest();
    let dir = reference_dir(&m.id);
    let mut names = Names::default();
    names.0.insert(format!("{dir}index.md"));
    let mut pages = Vec::new();
    let page = |path: String, title: String, description: String, body_md: String| ReferencePage {
        path,
        title,
        description,
        body_md,
    };
    let means: BTreeMap<&str, &str> = m
        .reference
        .codes
        .iter()
        .map(|c| (c.code.as_str(), c.means.as_str()))
        .collect();

    // Checks first, so each code's page can name the checks that raise it.
    let mut check_paths: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut checks_listed = Vec::new();
    for c in &m.checks {
        let path = names.name(&format!("{dir}checks/"), &c.code);
        check_paths
            .entry(c.code.as_str())
            .or_default()
            .push(path.clone());
        let runs = match (&c.template, &c.built_in, &c.tool) {
            (Some(CheckTemplate::MissingAttribute), _, _) => format!(
                "The missing-attribute template: a document of the type {} whose field {} was not found.",
                c.document_type.as_deref().unwrap_or("not named"),
                c.field.as_deref().unwrap_or("not named"),
            ),
            (None, Some(name), _) => {
                format!("First-party code the module's crate registers as {name}.")
            }
            (None, None, Some(tool)) => {
                format!("The tool {tool} of the module's server, in the add-on sandbox.")
            }
            (None, None, None) => "Nothing the module names.".into(),
        };
        let mut body = format!("# The check raising {}\n\n", c.code);
        line(&mut body, format!("Raises: {}.", c.code));
        line(
            &mut body,
            format!(
                "What it means: {}",
                means.get(c.code.as_str()).copied().unwrap_or("not said.")
            ),
        );
        line(&mut body, format!("What runs it: {runs}"));
        line(
            &mut body,
            format!("The code's page: `{dir}codes/{}.md`.", slug(&c.code)),
        );
        checks_listed.push((path.clone(), format!("raises {}", c.code)));
        pages.push(page(
            path,
            format!("Check: {}", c.code),
            format!(
                "What the check raising {} looks at and what runs it.",
                c.code
            ),
            body,
        ));
    }

    // Every code the module declares; its checks may raise only those.
    let mut codes_listed = Vec::new();
    for c in &m.reference.codes {
        let path = names.name(&format!("{dir}codes/"), &c.code);
        let mut body = format!("# {}\n\n{}\n\n", c.code, c.means);
        match check_paths.get(c.code.as_str()) {
            Some(raised) => {
                body.push_str("## Raised by\n\n");
                for p in raised {
                    line(&mut body, format!("`{p}`"));
                }
            }
            None => body.push_str(
                "No check of this module raises it: facts may be filed under it, as a theme.\n",
            ),
        }
        codes_listed.push((path.clone(), c.means.clone()));
        pages.push(page(
            path,
            c.code.clone(),
            format!("What the code {} means, and what raises it.", c.code),
            body,
        ));
    }

    // Kinds of thing (its taxonomy) and kinds of link.
    let mut kinds_listed = Vec::new();
    let mut links_listed = Vec::new();
    for o in &m.overlays {
        let about = o
            .about
            .clone()
            .unwrap_or_else(|| "No line says what it is.".into());
        let mut body = format!("# {}\n\n{about}\n\n", o.name);
        match &o.link {
            None => {
                let refines = o.refines.as_deref().unwrap_or("nothing named");
                let apex = o.apex.as_deref().or_else(|| {
                    cc_graph::BASE_TYPES
                        .iter()
                        .find(|(t, _)| Some(*t) == o.refines.as_deref())
                        .map(|(_, a)| *a)
                });
                line(
                    &mut body,
                    format!("A kind of thing the module {} adds.", m.id),
                );
                line(&mut body, format!("Refines: {refines}."));
                if let Some(a) = apex {
                    line(&mut body, format!("Filed under: {a}."));
                }
                for a in m.extraction.attributes.iter().filter(|a| a.of == o.name) {
                    line(
                        &mut body,
                        format!("Carries {}: {}.", a.name, kind_words(&a.kind)),
                    );
                }
                let path = names.name(&format!("{dir}kinds/"), &o.name);
                kinds_listed.push((path.clone(), about.clone()));
                pages.push(page(
                    path,
                    o.name.clone(),
                    format!("What the kind of thing {} is and what it refines.", o.name),
                    body,
                ));
            }
            Some(ends) => {
                line(
                    &mut body,
                    format!("A kind of link the module {} adds.", m.id),
                );
                if let Some(r) = &o.refines {
                    line(&mut body, format!("Refines: {r}."));
                }
                line(&mut body, format!("From: {}.", ends_words(&ends.from)));
                line(&mut body, format!("To: {}.", ends_words(&ends.to)));
                let path = names.name(&format!("{dir}links/"), &o.name);
                links_listed.push((
                    path.clone(),
                    format!(
                        "from {} to {}",
                        ends_words(&ends.from),
                        ends_words(&ends.to)
                    ),
                ));
                pages.push(page(
                    path,
                    o.name.clone(),
                    format!("What the kind of link {} joins.", o.name),
                    body,
                ));
            }
        }
    }

    // Document types (the kinds of source it reads) and their fields (what coverage is judged by).
    let mut documents_listed = Vec::new();
    let mut fields_listed = Vec::new();
    for d in &m.document_types {
        let doc_path = names.name(&format!("{dir}documents/"), &d.name);
        let field_dir = format!("{dir}fields/{}/", slug(&d.name));
        let looked_at: Vec<&str> = m
            .checks
            .iter()
            .filter(|c| c.document_type.as_deref() == Some(d.name.as_str()))
            .map(|c| c.code.as_str())
            .collect();
        let mut body = format!("# {}\n\n", d.name);
        line(&mut body, format!("Recognised: {}", d.recognise));
        match &d.summary {
            Some(s) if is_file(s) => line(&mut body, format!("Summarised by the prompt in {s}.")),
            Some(s) => line(&mut body, format!("Summarised: {s}")),
            None => {}
        }
        if let Some(t) = &d.template {
            line(&mut body, format!("Written in the template {t}."));
        }
        if let Some(s) = d.sources_show_as {
            let words = match s {
                SourcesShowAs::Comments => "comments",
                SourcesShowAs::Footnotes => "footnotes",
                SourcesShowAs::Notes => "notes",
            };
            line(
                &mut body,
                format!("A written one shows each claim's sources as {words}."),
            );
        }
        if !looked_at.is_empty() {
            line(
                &mut body,
                format!("Checks looking at it raise: {}.", looked_at.join(", ")),
            );
        }
        body.push_str("\n## Fields\n\n");
        if d.fields.is_empty() {
            body.push_str("It is read into no named field.\n");
        }
        let mut field_names = Names::default();
        for f in &d.fields {
            let path = field_names.name(&field_dir, &f.name);
            let need = if f.required { "required" } else { "optional" };
            line(
                &mut body,
                format!("`{path}`: {}, {need}", kind_words(&f.kind)),
            );
            let mut fb = format!("# {} of {}\n\n", f.name, d.name);
            line(
                &mut fb,
                format!("A field a document of the type {} is read into.", d.name),
            );
            line(&mut fb, format!("Holds: {}.", kind_words(&f.kind)));
            line(
                &mut fb,
                if f.required {
                    "Required: a document of this type without it is not covered.".to_string()
                } else {
                    "Optional.".to_string()
                },
            );
            for c in m.checks.iter().filter(|c| {
                c.document_type.as_deref() == Some(d.name.as_str())
                    && c.field.as_deref() == Some(f.name.as_str())
            }) {
                line(&mut fb, format!("Raises {} when it is not found.", c.code));
            }
            line(&mut fb, format!("Its document type's page: `{doc_path}`."));
            fields_listed.push((path.clone(), format!("{} of {}", f.name, d.name)));
            pages.push(page(
                path,
                format!("{} of {}", f.name, d.name),
                format!("What the field {} of {} holds.", f.name, d.name),
                fb,
            ));
        }
        documents_listed.push((doc_path.clone(), d.recognise.clone()));
        pages.push(page(
            doc_path,
            d.name.clone(),
            format!(
                "How a document of the type {} is recognised and read.",
                d.name
            ),
            body,
        ));
    }

    // Search sources.
    let mut sources_listed = Vec::new();
    for s in &m.sources {
        let path = names.name(&format!("{dir}sources/"), &s.id);
        let mut body = format!("# {}\n\n", s.id);
        line(&mut body, format!("Host: {}.", s.host));
        line(
            &mut body,
            "Searched only through the app's own web tools, once it is approved.",
        );
        sources_listed.push((path.clone(), s.host.clone()));
        pages.push(page(
            path,
            format!("Source: {}", s.id),
            format!("The search source {} and the host it reaches.", s.id),
            body,
        ));
    }

    // Glossary, method and harness base.
    let mut prose_listed = Vec::new();
    for (name, title, value) in [
        ("glossary", "Glossary", &m.reference.glossary),
        ("method", "Method", &m.reference.method),
    ] {
        if let Some(file) = value {
            let path = names.name(&dir, name);
            prose_listed.push((path.clone(), format!("{title}, from {file}")));
            pages.push(page(
                path,
                format!("{title} of {}", m.title),
                format!("The module {}'s {name}, in its own words.", m.id),
                prose(l, file),
            ));
        }
    }
    if !m.harness.is_empty() {
        let path = names.name(&dir, "harness");
        let mut body = format!(
            "# The harness base of {}\n\nWhat a run works by when the module is switched on, over the pinned core (H0).\n",
            m.title
        );
        for (at, text) in l.harness.files() {
            body.push_str(&format!(
                "\n## {at}\n\n~~~~text\n{}\n~~~~\n",
                text.trim_end()
            ));
        }
        prose_listed.push((path.clone(), format!("{} harness files", m.harness.len())));
        pages.push(page(
            path,
            format!("Harness base of {}", m.title),
            format!("The harness files the module {} gives its runs.", m.id),
            body,
        ));
    }

    // The front page.
    let mut body = format!("# {}\n\n{}\n\n", m.title, m.about);
    line(
        &mut body,
        format!(
            "Module {}, version {}, tier {}, by {}.",
            m.id,
            m.version,
            m.tier.letter(),
            m.publisher
        ),
    );
    let caps = |c: &[cc_sdk::Capability]| -> String {
        c.iter()
            .map(|x| format!("{x:?}").to_lowercase())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !m.requires.is_empty() {
        line(&mut body, format!("Needs: {}.", caps(&m.requires)));
    }
    if !m.optional.is_empty() {
        line(
            &mut body,
            format!("Uses where there: {}.", caps(&m.optional)),
        );
    }
    if m.sensitivity_floor == Floor::Private {
        line(&mut body, "A project with it switched on is Private.");
    }
    listing(&mut body, "Codes", &codes_listed, "It declares no code.");
    listing(&mut body, "Checks", &checks_listed, "It brings no check.");
    listing(
        &mut body,
        "Kinds of thing",
        &kinds_listed,
        "It adds no kind of thing.",
    );
    listing(
        &mut body,
        "Kinds of link",
        &links_listed,
        "It adds no kind of link.",
    );
    listing(
        &mut body,
        "Document types",
        &documents_listed,
        "It declares no document type.",
    );
    listing(
        &mut body,
        "Fields",
        &fields_listed,
        "It reads documents into no named field.",
    );
    listing(
        &mut body,
        "Search sources",
        &sources_listed,
        "It names no search source.",
    );
    listing(
        &mut body,
        "Glossary, method and harness base",
        &prose_listed,
        "It gives no glossary, method or harness base.",
    );
    pages.insert(
        0,
        page(
            format!("{dir}index.md"),
            m.title.clone(),
            format!("What the module {} brings: {}", m.id, m.about),
            body,
        ),
    );
    pages
}

/// Every code a module can raise or file under: its declared codes and its checks' codes.
#[cfg(test)]
pub(crate) fn codes_of(m: &cc_sdk::Manifest) -> BTreeSet<String> {
    m.reference
        .codes
        .iter()
        .map(|c| c.code.clone())
        .chain(m.checks.iter().map(|c| c.code.clone()))
        .collect()
}
