//! The two library entries an author builds outside a module (S121): an angle file, `angle.json`, which
//! is a module's angle with the module it sits over named in `over`; and a document type's folder,
//! holding `document-type.json` and the Word or PowerPoint template it names. Each is read by serde
//! with unknown fields refused, its JSON Schema is generated from the same types, and one validator
//! checks it, reporting every problem at once, each naming its field: the app runs it as an entry is
//! added from a file, and the author runs it as `harness check-angle` and `harness check-document-type`.
//!
//! An angle adds no kind of thing, check, source or level (ADR 0004); a document type refines the base
//! `DOCUMENT` and nothing else (ADR 0012). Opening a type's template is the office crate's work, so the
//! app does it after this check; here its name, place and size are checked, and that its choices fit it.

use crate::manifest::{Field, FieldKind, Manifest, SourcesShowAs, is_file};
use crate::validate::{
    Base, Folder, PROMPT_CAP, Problem, TEMPLATE_CAP, each, is_kebab, one, problem, stays_inside,
    words_of,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// An angle's file, as it is added to the person's angle library.
pub const ANGLE_FILE: &str = "angle.json";
/// The JSON Schema generated from [`AngleEntry`], beside each angle template.
pub const ANGLE_SCHEMA_FILE: &str = "angle.schema.json";
/// The most characters an angle's chat framing or one of its strings may hold, as causality-tools'
/// persona prompts allow.
pub const ANGLE_TEXT_CAP: usize = 8_000;
/// The most characters a voice string may hold: a string whose key ends `voice`, as `report.voice`.
pub const VOICE_CAP: usize = 2_000;

/// A document type's file in its folder.
pub const DOCUMENT_TYPE_FILE: &str = "document-type.json";
/// The JSON Schema generated from [`DocumentTypeEntry`], beside each document type template.
pub const DOCUMENT_TYPE_SCHEMA_FILE: &str = "document-type.schema.json";

/// The keys every thing in the graph already carries, which a field of a document type may not take:
/// the node's own columns, and the attributes the core keeps on any kind (`assumption`: `magnitude`
/// and `geo`, which the wiki names as the core's).
pub const CORE_FIELDS: &[&str] = &[
    "id",
    "layer",
    "type",
    "apex",
    "name",
    "normName",
    "occurredAt",
    "dateInferred",
    "props",
    "firstSeen",
    "lastSeen",
    "magnitude",
    "geo",
];

/// A person's own angle: a point of view over one module, in a file of its own. The same shape as a
/// manifest's angle, less `default`, with the module it sits over.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AngleEntry {
    /// The JSON Schema an editor checks the file against. Never read by the app.
    #[serde(rename = "$schema", default)]
    pub schema: Option<String>,
    /// Lowercase kebab.
    pub id: String,
    /// Its name on screen, as a Perspective.
    pub name: String,
    /// What a person addresses it by, as `@review`: its Shortcut.
    pub handle: String,
    /// The id of the module it sits over, which a project must have on for it to answer.
    pub over: String,
    /// Its standing instruction for every turn it answers, inline.
    #[serde(default)]
    pub chat_framing: Option<String>,
    /// One of its module's report layouts (`arcs`): an angle chooses a layout, never brings one.
    #[serde(default)]
    pub arc: Option<String>,
    /// Base kinds of thing or its module's own that it attends to. A focus type never adds a kind.
    #[serde(default)]
    pub focus_types: Vec<String>,
    /// Seed skills of its module's harness, each a folder under `skills/`.
    #[serde(default)]
    pub skills: Vec<String>,
    /// Its words over the module's, by key, as `report.voice`: a key left out keeps the module's.
    #[serde(default)]
    pub strings: BTreeMap<String, String>,
}

/// An angle file's fields, by their JSON names. Kept beside the schema by a test.
pub(crate) const ANGLE_FIELDS: &[&str] = &[
    "$schema",
    "id",
    "name",
    "handle",
    "over",
    "chatFraming",
    "arc",
    "focusTypes",
    "skills",
    "strings",
];

const ANGLE_REQUIRED: &[&str] = &["id", "name", "handle", "over"];

/// What only a module carries: kinds, checks, sources, a harness, layouts or code.
const MODULE_ONLY: &[&str] = &[
    "overlays",
    "types",
    "checks",
    "sources",
    "documentTypes",
    "extraction",
    "reference",
    "harness",
    "arcs",
    "angles",
    "server",
    "tier",
    "requires",
    "optional",
];

/// The level a document type holds its documents at: the project's, or a higher one. Levels only rise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum TypeLevel {
    /// The project's own level.
    #[default]
    Project,
    /// Confidential, on screen.
    Restricted,
    /// Private, on screen.
    Secret,
}

/// Where a document written in the type says its level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Marking {
    #[default]
    None,
    Header,
    Footer,
}

/// A person's own document type, in a folder of its own beside its template.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocumentTypeEntry {
    /// The JSON Schema an editor checks the file against. Never read by the app.
    #[serde(rename = "$schema", default)]
    pub schema: Option<String>,
    /// Its name in the library and on each document.
    pub name: String,
    /// How a file of this type is recognised, in a sentence: the suggestion reads it.
    pub recognise: String,
    /// The named fields its documents are read into.
    #[serde(default)]
    pub fields: Vec<Field>,
    /// How it is summarised: a prompt file in the folder, or a short line.
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub sensitivity: TypeLevel,
    /// The Word or PowerPoint template it is written in: a `.dotx` or `.potx` in the folder.
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub sources_show_as: Option<SourcesShowAs>,
    #[serde(default)]
    pub marking: Marking,
}

/// A document type file's fields, by their JSON names. Kept beside the schema by a test.
pub(crate) const DOCUMENT_TYPE_FIELDS: &[&str] = &[
    "$schema",
    "name",
    "recognise",
    "fields",
    "summary",
    "sensitivity",
    "template",
    "sourcesShowAs",
    "marking",
];

const DOCUMENT_TYPE_REQUIRED: &[&str] = &["name", "recognise"];

/// What would make a document type a kind of its own: it refines `DOCUMENT` and nothing else.
const DECLARES_A_KIND: &[&str] = &["overlays", "refines", "apex", "types", "base", "kind"];

/// The angle file's JSON Schema, generated from the types serde reads.
pub fn angle_schema_text() -> String {
    pretty(&schemars::schema_for!(AngleEntry))
}

/// The document type file's JSON Schema, generated from the types serde reads.
pub fn document_type_schema_text() -> String {
    pretty(&schemars::schema_for!(DocumentTypeEntry))
}

fn pretty(schema: &schemars::schema::RootSchema) -> String {
    let mut text = serde_json::to_string_pretty(schema).unwrap_or_default();
    text.push('\n');
    text
}

fn object<'a>(
    value: &'a Value,
    file: &str,
    out: &mut Vec<Problem>,
) -> Option<&'a serde_json::Map<String, Value>> {
    let o = value.as_object();
    if o.is_none() {
        out.push(problem(file, "is not a JSON object"));
    }
    o
}

fn required(object: &serde_json::Map<String, Value>, keys: &[&str], out: &mut Vec<Problem>) {
    for key in keys {
        if !object.contains_key(*key) {
            out.push(problem(*key, "is missing"));
        }
    }
}

/// Reads `json` into `T` with unknown fields refused; failing that, every shape problem `shape` finds,
/// or serde's own words when it finds none.
fn read<T: serde::de::DeserializeOwned>(
    json: &str,
    file: &str,
    shape: impl Fn(&Value) -> Vec<Problem>,
) -> Result<T, Vec<Problem>> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| vec![problem(file, format!("is not JSON ({e})"))])?;
    serde_json::from_value(value.clone()).map_err(|e| {
        let mut found = shape(&value);
        if found.is_empty() {
            found.push(problem(file, words_of(&e)));
        }
        found
    })
}

fn angle_shape(value: &Value) -> Vec<Problem> {
    let mut out = Vec::new();
    let Some(object) = object(value, ANGLE_FILE, &mut out) else {
        return out;
    };
    required(object, ANGLE_REQUIRED, &mut out);
    for (key, v) in object {
        let f = key.as_str();
        match f {
            "$schema" | "id" | "name" | "handle" | "over" | "chatFraming" | "arc" => {
                one::<Option<String>>(f, v, &mut out)
            }
            "focusTypes" | "skills" => each::<String>(f, v, &mut out),
            "strings" => one::<BTreeMap<String, String>>(f, v, &mut out),
            "default" => out.push(problem(
                f,
                "only a module's own angle is its default; an angle file is the person's own",
            )),
            // A level is the person's, set for each project (S235): neither an angle nor a module carries
            // one, so the field gets its own words here, ahead of the module-only fields.
            "sensitivity" | "sensitivityFloor" => out.push(problem(
                f,
                "neither an angle nor a module sets a sensitivity level; the person sets one level for each project. Remove the field",
            )),
            _ if MODULE_ONLY.contains(&f) => out.push(problem(
                f,
                "an angle never carries this: only a module adds kinds, checks, sources or layouts",
            )),
            _ => out.push(problem(
                f,
                format!(
                    "is not an angle field; the fields are {}",
                    ANGLE_FIELDS.join(", ")
                ),
            )),
        }
    }
    out
}

/// Checks an angle file's text against the module named in its `over`, handed in as `module` when it
/// could be read (none when it could not be found): the shape first, then everything across its fields
/// and that module. Every problem is reported at once.
pub fn validate_angle(
    json: &str,
    module: Option<&Manifest>,
    base: &Base,
) -> Result<AngleEntry, Vec<Problem>> {
    let a: AngleEntry = read(json, ANGLE_FILE, angle_shape)?;
    let mut out = Vec::new();
    if !is_kebab(&a.id) {
        out.push(problem(
            "id",
            format!("{:?} is not lowercase kebab, as buyers-view", a.id),
        ));
    }
    if a.name.trim().is_empty() {
        out.push(problem("name", "is empty"));
    }
    if !a.handle.strip_prefix('@').is_some_and(is_kebab) {
        out.push(problem(
            "handle",
            format!("{:?} is not an @ and lowercase kebab, as @review", a.handle),
        ));
    }
    if let Some(f) = &a.chat_framing {
        if is_file(f) {
            out.push(problem(
                "chatFraming",
                format!("{f} names a file; an angle file holds its framing inline"),
            ));
        } else {
            text_within(&mut out, "chatFraming", f, ANGLE_TEXT_CAP);
        }
    }
    for (key, text) in &a.strings {
        let field = format!("strings[{key:?}]");
        if key.trim().is_empty() {
            out.push(problem(field.clone(), "has no key"));
        }
        let cap = if key.ends_with("voice") {
            VOICE_CAP
        } else {
            ANGLE_TEXT_CAP
        };
        text_within(&mut out, &field, text, cap);
    }
    let module = match module {
        _ if !is_kebab(&a.over) => {
            out.push(problem(
                "over",
                format!(
                    "{:?} is not a module's id, which is lowercase kebab",
                    a.over
                ),
            ));
            None
        }
        None => {
            out.push(problem(
                "over",
                format!(
                    "names {}, which is not among the modules that load here; check it against the module's folder",
                    a.over
                ),
            ));
            None
        }
        Some(m) if m.id != a.over => {
            out.push(problem(
                "over",
                format!("names {}, but the module given is {}", a.over, m.id),
            ));
            None
        }
        Some(m) => Some(m),
    };
    if let Some(m) = module {
        over_module(&a, m, base, &mut out);
    }
    if out.is_empty() { Ok(a) } else { Err(out) }
}

/// What an angle names of its module: a layout of its, kinds of thing it knows, and its seed skills.
fn over_module(a: &AngleEntry, m: &Manifest, base: &Base, out: &mut Vec<Problem>) {
    if let Some(arc) = &a.arc
        && !m.arcs.contains_key(arc)
    {
        let names: Vec<&str> = m.arcs.keys().map(String::as_str).collect();
        out.push(problem(
            "arc",
            if names.is_empty() {
                format!("{arc} is not one of {}'s report layouts: it has none", m.id)
            } else {
                format!(
                    "{arc} is not one of {}'s report layouts; they are {}",
                    m.id,
                    names.join(", ")
                )
            },
        ));
    }
    let things: BTreeSet<&str> = m
        .overlays
        .iter()
        .filter(|o| o.link.is_none())
        .map(|o| o.name.as_str())
        .collect();
    let links: BTreeSet<&str> = m
        .overlays
        .iter()
        .filter(|o| o.link.is_some())
        .map(|o| o.name.as_str())
        .collect();
    for (j, t) in a.focus_types.iter().enumerate() {
        let field = format!("focusTypes[{j}]");
        if links.contains(t.as_str()) || base.edges.contains(&t.as_str()) {
            out.push(problem(
                field,
                format!("{t} is a kind of link; a focus type is a kind of thing"),
            ));
        } else if base.apex_of(t).is_none() && !things.contains(t.as_str()) {
            out.push(problem(
                field,
                format!(
                    "{t} is neither a base kind of thing nor one of {}'s: an angle never adds a kind",
                    m.id
                ),
            ));
        }
    }
    for (j, s) in a.skills.iter().enumerate() {
        let folder = format!("skills/{s}/");
        if !m.harness.keys().any(|p| p.starts_with(&folder)) {
            out.push(problem(
                format!("skills[{j}]"),
                format!(
                    "names the skill {s}, which {}'s harness does not hold",
                    m.id
                ),
            ));
        }
    }
}

fn text_within(out: &mut Vec<Problem>, field: &str, text: &str, cap: usize) {
    let n = text.chars().count();
    if text.trim().is_empty() {
        out.push(problem(field, "is empty"));
    } else if n > cap {
        out.push(problem(
            field,
            format!("is {n} characters, over the cap of {cap}"),
        ));
    }
}

fn document_type_shape(value: &Value) -> Vec<Problem> {
    let mut out = Vec::new();
    let Some(object) = object(value, DOCUMENT_TYPE_FILE, &mut out) else {
        return out;
    };
    required(object, DOCUMENT_TYPE_REQUIRED, &mut out);
    for (key, v) in object {
        let f = key.as_str();
        match f {
            "$schema" | "name" | "recognise" | "summary" | "template" => {
                one::<Option<String>>(f, v, &mut out)
            }
            "fields" => each::<Field>(f, v, &mut out),
            "sensitivity" => {
                if serde_json::from_value::<TypeLevel>(v.clone()).is_err() {
                    out.push(problem(
                        f,
                        format!(
                            "{v} is not project or a higher level, restricted (Confidential) or secret (Private): a type's level only rises"
                        ),
                    ));
                }
            }
            "sourcesShowAs" => one::<Option<SourcesShowAs>>(f, v, &mut out),
            "marking" => one::<Marking>(f, v, &mut out),
            _ if DECLARES_A_KIND.contains(&f) => out.push(problem(
                f,
                "a document type refines DOCUMENT and nothing else: it declares no kind of its own",
            )),
            _ => out.push(problem(
                f,
                format!(
                    "is not a document type field; the fields are {}",
                    DOCUMENT_TYPE_FIELDS.join(", ")
                ),
            )),
        }
    }
    out
}

/// camelCase, as `noticePeriod`.
fn is_camel(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Whether a template writes a deck, by its name.
fn is_deck(template: &str) -> bool {
    template.to_ascii_lowercase().ends_with(".potx")
}

/// Checks the document type in `dir`: its `document-type.json` and the files it names.
pub fn check_document_type_dir(dir: &Path, base: &Base) -> Result<DocumentTypeEntry, Vec<Problem>> {
    let json = std::fs::read_to_string(dir.join(DOCUMENT_TYPE_FILE)).map_err(|e| {
        vec![problem(
            DOCUMENT_TYPE_FILE,
            format!("could not be read in {} ({e})", dir.display()),
        )]
    })?;
    let folder = Folder::read(dir).map_err(|e| {
        vec![problem(
            DOCUMENT_TYPE_FILE,
            format!("its folder {} could not be read ({e})", dir.display()),
        )]
    })?;
    validate_document_type(&json, &folder, base)
}

/// Checks a document type file's text against its folder and the base kinds of thing: the shape first,
/// then everything across its fields. Every problem is reported at once.
pub fn validate_document_type(
    json: &str,
    folder: &Folder,
    base: &Base,
) -> Result<DocumentTypeEntry, Vec<Problem>> {
    let d: DocumentTypeEntry = read(json, DOCUMENT_TYPE_FILE, document_type_shape)?;
    let mut out = Vec::new();
    if d.name.trim().is_empty() {
        out.push(problem("name", "is empty"));
    }
    if d.recognise.trim().is_empty() {
        out.push(problem("recognise", "is empty"));
    }
    let mut names = BTreeSet::new();
    for (j, Field { name, kind, .. }) in d.fields.iter().enumerate() {
        let at = format!("fields[{j}]");
        if name.trim().is_empty() {
            out.push(problem(format!("{at}.name"), "is empty"));
        } else if !is_camel(name) {
            out.push(problem(
                format!("{at}.name"),
                format!("{name:?} is not camelCase, as noticePeriod"),
            ));
        } else if CORE_FIELDS.contains(&name.as_str()) {
            out.push(problem(
                format!("{at}.name"),
                format!(
                    "{name} is a key every thing already carries; name the field for what it holds"
                ),
            ));
        } else if !names.insert(name.as_str()) {
            out.push(problem(
                format!("{at}.name"),
                format!("{name} is declared twice"),
            ));
        }
        match kind {
            FieldKind::Entity(t) if base.apex_of(t).is_none() => {
                let all: Vec<&str> = base.types.iter().map(|(t, _)| *t).collect();
                out.push(problem(
                    format!("{at}.kind"),
                    format!(
                        "{t} is not a base kind of thing; they are {}",
                        all.join(", ")
                    ),
                ));
            }
            FieldKind::OneOf(choices) => {
                if choices.is_empty() {
                    out.push(problem(format!("{at}.kind"), "lists no choice"));
                }
                let mut seen = BTreeSet::new();
                for (k, c) in choices.iter().enumerate() {
                    if c.trim().is_empty() {
                        out.push(problem(format!("{at}.kind.oneOf[{k}]"), "is empty"));
                    } else if !seen.insert(c.trim()) {
                        out.push(problem(
                            format!("{at}.kind.oneOf[{k}]"),
                            format!("{c} is listed twice"),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(s) = &d.summary {
        if is_file(s) {
            named_file(&mut out, folder, "summary", s, PROMPT_CAP);
        } else {
            text_within(&mut out, "summary", s, PROMPT_CAP as usize);
        }
    }
    if let Some(t) = &d.template {
        let lower = t.to_ascii_lowercase();
        if [".dotm", ".potm", ".docm", ".pptm"]
            .iter()
            .any(|e| lower.ends_with(e))
        {
            out.push(problem(
                "template",
                format!(
                    "{t} is macro-enabled; templates are data, never code: save it as a .dotx or .potx without macros"
                ),
            ));
        } else if !(lower.ends_with(".dotx") || lower.ends_with(".potx")) {
            out.push(problem(
                "template",
                format!("{t} is not a .dotx or .potx template"),
            ));
        } else {
            named_file(&mut out, folder, "template", t, TEMPLATE_CAP);
            let deck = is_deck(t);
            match d.sources_show_as {
                Some(s @ (SourcesShowAs::Comments | SourcesShowAs::Footnotes)) if deck => {
                    out.push(problem(
                        "sourcesShowAs",
                        format!(
                            "{} fit a Word template, and {t} is a PowerPoint one: choose notes",
                            if s == SourcesShowAs::Comments {
                                "comments"
                            } else {
                                "footnotes"
                            }
                        ),
                    ))
                }
                Some(SourcesShowAs::Notes) if !deck => out.push(problem(
                    "sourcesShowAs",
                    format!(
                        "notes are a slide's, and {t} is a Word template: choose comments or footnotes"
                    ),
                )),
                _ => {}
            }
            if deck && d.marking == Marking::Header {
                out.push(problem(
                    "marking",
                    format!("a deck has no header to mark, and {t} is a PowerPoint template: choose footer or none"),
                ));
            }
        }
    }
    if out.is_empty() { Ok(d) } else { Err(out) }
}

/// A file the entry names: inside its folder, there, and within its cap.
fn named_file(out: &mut Vec<Problem>, folder: &Folder, field: &str, path: &str, cap: u64) {
    if !stays_inside(path) || folder.outside.contains(path) {
        out.push(problem(
            field,
            format!("{path} points outside the type's folder"),
        ));
        return;
    }
    match folder.size(path) {
        None => out.push(problem(
            field,
            format!("names {path}, which the type's folder does not hold"),
        )),
        Some(n) if n > cap => out.push(problem(
            field,
            format!("{path} is {n} bytes, over the cap of {cap}"),
        )),
        Some(_) => {}
    }
}
