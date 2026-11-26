//! The validator: the manifest's shape, then everything across its fields, every problem at once and
//! each naming its field. The app runs it as it loads a module; the author runs it as `harness
//! check-module <dir>`.

use crate::manifest::{
    Angle, Attribute, Capability, Check, CheckTemplate, Code, DocumentType, EdgeExample,
    Extraction, Field, FieldKind, MANIFEST_FILE, Manifest, Overlay, Reference, Section, Server,
    Source, Tier, is_file,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The JSON Schema generated from the manifest's types, checked in beside the modules.
pub const SCHEMA_FILE: &str = "module.schema.json";
/// The most a prompt may hold, in bytes: a prompt file, a harness file or a short line. `assumption`:
/// a first cap, a few times the largest prompt the core carries.
pub const PROMPT_CAP: u64 = 32 * 1024;
/// The most a Reference prose file may hold, in bytes. `assumption`, as [`PROMPT_CAP`].
pub const REFERENCE_CAP: u64 = 512 * 1024;
/// The most a document type's Word or PowerPoint template may hold, in bytes.
pub(crate) const TEMPLATE_CAP: u64 = 20 * 1024 * 1024;
/// The most files a module's folder is read for, and how deep.
const MAX_FILES: usize = 2000;
const MAX_DEPTH: usize = 8;

/// The base ontology an overlay is checked against, handed in by whoever runs the validator: each base
/// kind of thing with its apex, the base kinds of link, and the rule for what a refining link's ends
/// may meet.
#[derive(Debug, Clone, Copy)]
pub struct Base<'a> {
    pub types: &'a [(&'a str, &'a str)],
    pub edges: &'a [&'a str],
    /// Whether a kind of link refining a base link could join anything at each end, its base's ends
    /// applying as well as its own. None checks no link's ends against its base's.
    pub ends_meet: Option<EndsMeet>,
}

/// Given the base link refined, the link's own kinds at its `from` and `to` ends, and the module's
/// kinds of thing each with the base kind it refines: whether each end could join anything, (from,
/// to). The ontology's owner hands it in, so the rule is not written twice.
pub type EndsMeet = fn(&str, &[&str], &[&str], &[(&str, &str)]) -> (bool, bool);

/// One thing wrong with a module: the field it is in, as `overlays[1].refines`, and what is wrong, in
/// words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub field: String,
    pub words: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.words)
    }
}

pub(crate) fn problem(field: impl Into<String>, words: impl Into<String>) -> Problem {
    Problem {
        field: field.into(),
        words: words.into(),
    }
}

/// What a module's folder holds: each file by its path inside it (with `/`), and its size in bytes.
/// A link is never followed, as the app reads only plain files of the folder (S317): one that leads out
/// of the folder is recorded as such, and one that stays inside as a link.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    files: BTreeMap<String, u64>,
    pub(crate) outside: BTreeSet<String>,
    pub(crate) links: BTreeSet<String>,
}

impl Folder {
    /// A folder of these files, by path and size: as the app carries a module in its binary.
    pub fn of(files: impl IntoIterator<Item = (String, u64)>) -> Self {
        Self {
            files: files.into_iter().collect(),
            outside: BTreeSet::new(),
            links: BTreeSet::new(),
        }
    }

    /// Reads a module's folder on disk, to a few levels deep.
    pub fn read(dir: &Path) -> std::io::Result<Self> {
        let root = dir.canonicalize()?;
        let mut folder = Self::default();
        walk(&root, &root, 0, &mut folder)?;
        Ok(folder)
    }

    /// A file's size, when the folder holds it.
    pub fn size(&self, path: &str) -> Option<u64> {
        self.files.get(path).copied()
    }

    /// Whether `path`, or a folder on the way to it, is one of `links`.
    fn through(links: &BTreeSet<String>, path: &str) -> bool {
        links.contains(path)
            || path
                .match_indices('/')
                .any(|(i, _)| links.contains(&path[..i]))
    }
}

fn walk(root: &Path, dir: &Path, depth: usize, folder: &mut Folder) -> std::io::Result<()> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for path in entries {
        if folder.files.len() >= MAX_FILES {
            break;
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        // A link is never followed: it is recorded as leading out of the folder or staying in it.
        if meta.file_type().is_symlink() {
            let real = path.canonicalize().ok();
            if real.is_none_or(|r| r.starts_with(root)) {
                folder.links.insert(rel);
            } else {
                folder.outside.insert(rel);
            }
            continue;
        }
        if meta.is_dir() {
            walk(root, &path, depth + 1, folder)?;
        } else if meta.is_file() {
            folder.files.insert(rel, meta.len());
        }
    }
    Ok(())
}

/// The manifest's JSON Schema, generated from the types serde reads.
pub fn schema() -> schemars::schema::RootSchema {
    schemars::schema_for!(Manifest)
}

/// The schema as the text checked in as [`SCHEMA_FILE`].
pub fn schema_text() -> String {
    let mut text = serde_json::to_string_pretty(&schema()).unwrap_or_default();
    text.push('\n');
    text
}

/// Checks the module in `dir`: its `module.json` and the files it names.
pub fn check_dir(dir: &Path, base: &Base) -> Result<Manifest, Vec<Problem>> {
    let json = std::fs::read_to_string(dir.join(MANIFEST_FILE)).map_err(|e| {
        vec![problem(
            MANIFEST_FILE,
            format!("could not be read in {} ({e})", dir.display()),
        )]
    })?;
    let folder = Folder::read(dir).map_err(|e| {
        vec![problem(
            MANIFEST_FILE,
            format!("its folder {} could not be read ({e})", dir.display()),
        )]
    })?;
    validate(&json, &folder, base)
}

/// Checks a manifest's text against its folder and the base ontology: the shape first, by serde with
/// unknown fields refused; then, once it reads, everything across its fields. Every problem is
/// reported at once.
pub fn validate(json: &str, folder: &Folder, base: &Base) -> Result<Manifest, Vec<Problem>> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| vec![problem(MANIFEST_FILE, format!("is not JSON ({e})"))])?;
    let manifest: Manifest = match serde_json::from_value(value.clone()) {
        Ok(m) => m,
        Err(e) => {
            let mut found = shape(&value);
            if found.is_empty() {
                found.push(problem(MANIFEST_FILE, words_of(&e)));
            }
            return Err(found);
        }
    };
    let found = Checker::new(&manifest, folder, base).run();
    if found.is_empty() {
        Ok(manifest)
    } else {
        Err(found)
    }
}

/// serde's words, without the position `from_value` cannot know.
pub(crate) fn words_of(e: &serde_json::Error) -> String {
    let text = e.to_string();
    match text.find(" at line ") {
        Some(i) => text[..i].to_string(),
        None => text,
    }
}

/// The manifest's fields, by their JSON names, each with how its value is read. Kept beside the schema
/// by a test, so a field added to [`Manifest`] is added here too.
pub(crate) const FIELDS: &[&str] = &[
    "$schema",
    "id",
    "version",
    "tier",
    "publisher",
    "title",
    "about",
    "requires",
    "optional",
    "overlays",
    "reference",
    "documentTypes",
    "extraction",
    "harness",
    "arcs",
    "angles",
    "sources",
    "checks",
    "server",
];

/// S235 (ADR 0090): a project has one level, set by the person, so a module sets none. A manifest
/// still carrying `sensitivityFloor` is refused with these words rather than read and ignored.
const NO_LEVEL: &str = "a module sets no sensitivity level; the person sets one level for each project. Remove the field from the manifest";

const REQUIRED: &[&str] = &["id", "version", "tier", "publisher", "title", "about"];

/// Every shape problem, field by field and item by item, where serde alone stops at the first.
fn shape(value: &Value) -> Vec<Problem> {
    let mut out = Vec::new();
    let Some(object) = value.as_object() else {
        out.push(problem(MANIFEST_FILE, "is not a JSON object"));
        return out;
    };
    for key in REQUIRED {
        if !object.contains_key(*key) {
            out.push(problem(*key, "is missing"));
        }
    }
    for (key, v) in object {
        let f = key.as_str();
        match f {
            "$schema" | "id" | "version" | "publisher" | "title" | "about" => {
                one::<String>(f, v, &mut out)
            }
            "tier" => one::<Tier>(f, v, &mut out),
            "requires" | "optional" => each::<Capability>(f, v, &mut out),
            "overlays" => each::<Overlay>(f, v, &mut out),
            "reference" => one::<Reference>(f, v, &mut out),
            "documentTypes" => each::<DocumentType>(f, v, &mut out),
            "extraction" => one::<Extraction>(f, v, &mut out),
            "harness" => one::<BTreeMap<String, String>>(f, v, &mut out),
            "arcs" => one::<BTreeMap<String, Vec<Section>>>(f, v, &mut out),
            "angles" => each::<Angle>(f, v, &mut out),
            "sources" => each::<Source>(f, v, &mut out),
            "checks" => each::<Check>(f, v, &mut out),
            "sensitivityFloor" => out.push(problem(f, NO_LEVEL)),
            "server" => one::<Option<Server>>(f, v, &mut out),
            _ => out.push(problem(
                f,
                format!(
                    "is not a manifest field; the fields are {}",
                    FIELDS.join(", ")
                ),
            )),
        }
    }
    out
}

pub(crate) fn one<T: DeserializeOwned>(field: &str, v: &Value, out: &mut Vec<Problem>) {
    if let Err(e) = serde_json::from_value::<T>(v.clone()) {
        out.push(problem(field, words_of(&e)));
    }
}

pub(crate) fn each<T: DeserializeOwned>(field: &str, v: &Value, out: &mut Vec<Problem>) {
    match v.as_array() {
        Some(items) => {
            for (i, item) in items.iter().enumerate() {
                one::<T>(&format!("{field}[{i}]"), item, out);
            }
        }
        None => one::<Vec<T>>(field, v, out),
    }
}

/// Lowercase kebab, as `own-knowledge`.
pub(crate) fn is_kebab(s: &str) -> bool {
    !s.is_empty()
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && !s.ends_with('-')
        && !s.contains("--")
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// SCREAMING_SNAKE, as `PART_OF`.
fn is_screaming_snake(s: &str) -> bool {
    !s.is_empty()
        && s.starts_with(|c: char| c.is_ascii_uppercase())
        && !s.ends_with('_')
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// A code, as `PAPER-NO-DOI`.
fn is_code(s: &str) -> bool {
    !s.is_empty()
        && s.starts_with(|c: char| c.is_ascii_uppercase())
        && !s.ends_with('-')
        && !s.contains("--")
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
}

/// A version, as `1.2.3`.
fn is_version(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// A plain host name, as `example.org`: no scheme, path, port or address.
fn is_plain_host(s: &str) -> bool {
    let labels: Vec<&str> = s.split('.').collect();
    s.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
        && labels
            .last()
            .is_some_and(|l| !l.chars().all(|c| c.is_ascii_digit()))
}

/// Whether a path a manifest names stays, as written, inside the module's folder.
pub(crate) fn stays_inside(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && path.split('/').all(|part| part != ".." && !part.is_empty())
}

struct Checker<'a> {
    m: &'a Manifest,
    folder: &'a Folder,
    base: &'a Base<'a>,
    /// The module's kinds of thing, each with the apex its base type is under.
    things: BTreeMap<String, String>,
    /// The module's kinds of link.
    links: BTreeSet<String>,
    out: Vec<Problem>,
}

impl<'a> Checker<'a> {
    fn new(m: &'a Manifest, folder: &'a Folder, base: &'a Base<'a>) -> Self {
        let mut things = BTreeMap::new();
        let mut links = BTreeSet::new();
        for o in &m.overlays {
            if o.link.is_some() {
                links.insert(o.name.clone());
            } else if let Some(apex) = o.refines.as_deref().and_then(|r| base.apex_of(r)) {
                things.insert(o.name.clone(), apex.to_string());
            }
        }
        Self {
            m,
            folder,
            base,
            things,
            links,
            out: Vec::new(),
        }
    }

    fn add(&mut self, field: impl Into<String>, words: impl Into<String>) {
        self.out.push(problem(field, words));
    }

    fn run(mut self) -> Vec<Problem> {
        let m = self.m;
        self.header();
        self.overlays();
        self.reference(&m.reference);
        self.document_types();
        self.extraction(&m.extraction);
        self.harness();
        self.arcs();
        self.angles();
        self.sources();
        self.checks();
        self.server();
        self.out
    }

    fn header(&mut self) {
        let m = self.m;
        if !is_kebab(&m.id) {
            self.add(
                "id",
                format!("{:?} is not lowercase kebab, as own-knowledge", m.id),
            );
        }
        if !is_version(&m.version) {
            self.add(
                "version",
                format!("{:?} is not a version, as 1.2.3", m.version),
            );
        }
        for (field, value) in [
            ("publisher", &m.publisher),
            ("title", &m.title),
            ("about", &m.about),
        ] {
            if value.trim().is_empty() {
                self.add(field, "is empty");
            }
        }
        for (field, list) in [("requires", &m.requires), ("optional", &m.optional)] {
            let mut seen = BTreeSet::new();
            for (i, c) in list.iter().enumerate() {
                if !seen.insert(*c) {
                    self.add(format!("{field}[{i}]"), "names a capability twice");
                }
            }
        }
        for (i, c) in m.optional.iter().enumerate() {
            if m.requires.contains(c) {
                self.add(
                    format!("optional[{i}]"),
                    "is also in requires: a capability is needed or optional, not both",
                );
            }
        }
    }

    /// A kind of thing or link a part names: the base's, an apex, or the module's own.
    fn is_thing(&self, t: &str) -> bool {
        self.base.apex_of(t).is_some() || self.things.contains_key(t)
    }

    fn is_link(&self, t: &str) -> bool {
        self.base.edges.contains(&t) || self.links.contains(t)
    }

    fn is_end(&self, t: &str) -> bool {
        self.is_thing(t) || self.base.types.iter().any(|(_, apex)| *apex == t)
    }

    fn overlays(&mut self) {
        let m = self.m;
        let mut seen = BTreeSet::new();
        for (i, o) in m.overlays.iter().enumerate() {
            let at = format!("overlays[{i}]");
            self.overlay_name(&at, &o.name);
            if !seen.insert(o.name.as_str()) {
                self.add(
                    format!("{at}.name"),
                    format!("{} is declared twice", o.name),
                );
            }
            match &o.link {
                None => self.thing(&at, o),
                Some(ends) => {
                    if o.apex.is_some() {
                        self.add(format!("{at}.apex"), "a kind of link is under no apex");
                    }
                    if let Some(r) = &o.refines
                        && !self.base.edges.contains(&r.as_str())
                    {
                        self.add(
                            format!("{at}.refines"),
                            format!(
                                "{r} is not a base kind of link; they are {}",
                                self.base.edges.join(", ")
                            ),
                        );
                    }
                    for (side, list) in [("from", &ends.from), ("to", &ends.to)] {
                        for (j, t) in list.iter().enumerate() {
                            if !self.is_end(t) {
                                self.add(
                                    format!("{at}.link.{side}[{j}]"),
                                    format!(
                                        "{t} is not a base kind, an apex or one of the module's kinds of thing"
                                    ),
                                );
                            }
                        }
                    }
                    self.ends_meet_base(&at, o, ends);
                }
            }
        }
    }

    /// A link refining a base link is held to its base's ends as well as its own (S310), so an end of
    /// its own that cannot meet its base's could join nothing. Ends not yet known are named above.
    fn ends_meet_base(&mut self, at: &str, o: &Overlay, ends: &crate::manifest::Ends) {
        let (Some(base), Some(meet)) = (
            o.refines.as_deref().filter(|r| self.base.edges.contains(r)),
            self.base.ends_meet,
        ) else {
            return;
        };
        if !ends.from.iter().chain(&ends.to).all(|t| self.is_end(t)) {
            return;
        }
        let m = self.m;
        let kinds: Vec<(&str, &str)> = m
            .overlays
            .iter()
            .filter(|k| k.link.is_none())
            .filter_map(|k| Some((k.name.as_str(), k.refines.as_deref()?)))
            .collect();
        let from: Vec<&str> = ends.from.iter().map(String::as_str).collect();
        let to: Vec<&str> = ends.to.iter().map(String::as_str).collect();
        let met = meet(base, &from, &to, &kinds);
        for (side, list, meets) in [("from", &ends.from, met.0), ("to", &ends.to, met.1)] {
            if !meets {
                self.add(
                    format!("{at}.link.{side}"),
                    format!(
                        "{} can join nothing at its {side} end: none of {} fits the {side} end of {base}, the base link it refines",
                        o.name,
                        list.join(", ")
                    ),
                );
            }
        }
    }

    fn overlay_name(&mut self, at: &str, name: &str) {
        let id = &self.m.id;
        let field = format!("{at}.name");
        let redeclares = |t: &str| {
            self.base.apex_of(t).is_some()
                || self.base.edges.contains(&t)
                || self.base.types.iter().any(|(_, apex)| *apex == t)
        };
        match name.split_once('.') {
            None if redeclares(name) => self.add(
                field,
                format!("{name} redeclares a base type; a module's own are named {id}.TYPE"),
            ),
            None => self.add(
                field,
                format!("{name} is not namespaced: name it {id}.{name}"),
            ),
            Some((ns, t)) => {
                if ns != id {
                    self.add(
                        field.clone(),
                        format!("{name} is namespaced {ns}, not the module's id {id}"),
                    );
                }
                if !is_screaming_snake(t) {
                    self.add(
                        field.clone(),
                        format!("{t} is not SCREAMING_SNAKE, as PART_OF"),
                    );
                }
                if redeclares(t) {
                    self.add(
                        field,
                        format!("{name} redeclares the base type {t}; name it for what it adds"),
                    );
                }
            }
        }
    }

    fn thing(&mut self, at: &str, o: &Overlay) {
        let Some(refines) = &o.refines else {
            self.add(
                format!("{at}.refines"),
                "a kind of thing names the base type it refines",
            );
            return;
        };
        let Some(apex) = self.base.apex_of(refines) else {
            let names: Vec<&str> = self.base.types.iter().map(|(t, _)| *t).collect();
            self.add(
                format!("{at}.refines"),
                format!(
                    "{refines} is not a base type; they are {}",
                    names.join(", ")
                ),
            );
            return;
        };
        if let Some(given) = &o.apex
            && given != apex
        {
            self.add(
                format!("{at}.apex"),
                format!(
                    "files {} under {given}, but its base type {refines} is under {apex}",
                    o.name
                ),
            );
        }
    }

    /// A file the manifest names: inside the folder, there, and within its cap.
    fn file(&mut self, field: &str, path: &str, cap: u64) {
        if !stays_inside(path) || Folder::through(&self.folder.outside, path) {
            self.add(field, format!("{path} points outside the module's folder"));
            return;
        }
        if Folder::through(&self.folder.links, path) {
            self.add(
                field,
                format!("{path} is a link or lies in a folder that is one, and the app reads only plain files of the module's folder"),
            );
            return;
        }
        match self.folder.size(path) {
            None => self.add(
                field,
                format!("names {path}, which the module's folder does not hold"),
            ),
            Some(n) if n > cap => {
                self.add(field, format!("{path} is {n} bytes, over the cap of {cap}"))
            }
            Some(_) => {}
        }
    }

    /// A prompt: a file in the folder, or the short line itself.
    fn prompt(&mut self, field: &str, value: &Option<String>) {
        let Some(v) = value else {
            return;
        };
        if is_file(v) {
            self.file(field, v, PROMPT_CAP);
        } else if v.trim().is_empty() {
            self.add(field, "is empty");
        } else if v.len() as u64 > PROMPT_CAP {
            self.add(
                field,
                format!("is {} bytes, over the cap of {PROMPT_CAP}", v.len()),
            );
        }
    }

    fn kind(&mut self, field: &str, kind: &FieldKind) {
        match kind {
            FieldKind::OneOf(choices) if choices.is_empty() => {
                self.add(field, "lists no choice");
            }
            FieldKind::Entity(t) if !self.is_thing(t) => self.add(
                field,
                format!("{t} is not a base kind of thing or one of the module's"),
            ),
            _ => {}
        }
    }

    fn reference(&mut self, r: &Reference) {
        for (field, value) in [
            ("reference.glossary", &r.glossary),
            ("reference.method", &r.method),
        ] {
            if let Some(path) = value {
                self.file(field, path, REFERENCE_CAP);
            }
        }
        let mut seen = BTreeSet::new();
        for (i, Code { code, means }) in r.codes.iter().enumerate() {
            let at = format!("reference.codes[{i}]");
            if !is_code(code) {
                self.add(
                    format!("{at}.code"),
                    format!("{code:?} is not a code, as SOURCE-NO-DATE"),
                );
            }
            if !seen.insert(code.as_str()) {
                self.add(format!("{at}.code"), format!("{code} is declared twice"));
            }
            if means.trim().is_empty() {
                self.add(format!("{at}.means"), "is empty");
            }
        }
    }

    fn document_types(&mut self) {
        let mut seen = BTreeSet::new();
        for (i, d) in self.m.document_types.iter().enumerate() {
            let at = format!("documentTypes[{i}]");
            if d.name.trim().is_empty() {
                self.add(format!("{at}.name"), "is empty");
            } else if !seen.insert(d.name.as_str()) {
                self.add(
                    format!("{at}.name"),
                    format!("{} is declared twice", d.name),
                );
            }
            if d.recognise.trim().is_empty() {
                self.add(format!("{at}.recognise"), "is empty");
            }
            let mut names = BTreeSet::new();
            for (j, Field { name, kind, .. }) in d.fields.iter().enumerate() {
                if name.trim().is_empty() {
                    self.add(format!("{at}.fields[{j}].name"), "is empty");
                } else if !names.insert(name.as_str()) {
                    self.add(
                        format!("{at}.fields[{j}].name"),
                        format!("{name} is declared twice"),
                    );
                }
                self.kind(&format!("{at}.fields[{j}].kind"), kind);
            }
            self.prompt(&format!("{at}.summary"), &d.summary);
            if let Some(t) = &d.template {
                let field = format!("{at}.template");
                if t.ends_with(".dotx") || t.ends_with(".potx") {
                    self.file(&field, t, TEMPLATE_CAP);
                } else {
                    self.add(field, format!("{t} is not a .dotx or .potx template"));
                }
            }
        }
    }

    fn extraction(&mut self, e: &Extraction) {
        self.prompt("extraction.framing", &e.framing);
        self.prompt("extraction.guidance", &e.guidance);
        self.prompt("extraction.linkGuidance", &e.link_guidance);
        for (i, EdgeExample { good, bad }) in e.edge_examples.iter().enumerate() {
            for (side, text) in [("good", good), ("bad", bad)] {
                if text.trim().is_empty() {
                    self.add(format!("extraction.edgeExamples[{i}].{side}"), "is empty");
                }
            }
        }
        for (i, Attribute { of, name, kind }) in e.attributes.iter().enumerate() {
            let at = format!("extraction.attributes[{i}]");
            if !self.is_thing(of) {
                self.add(
                    format!("{at}.type"),
                    format!("{of} is not a base kind of thing or one of the module's"),
                );
            }
            if name.trim().is_empty() {
                self.add(format!("{at}.name"), "is empty");
            }
            self.kind(&format!("{at}.kind"), kind);
        }
        for (i, t) in e.allowed_types.iter().enumerate() {
            if !self.is_thing(t) {
                self.add(
                    format!("extraction.allowedTypes[{i}]"),
                    format!("{t} is not a base kind of thing or one of the module's"),
                );
            }
        }
        for (i, t) in e.allowed_relations.iter().enumerate() {
            if !self.is_link(t) {
                self.add(
                    format!("extraction.allowedRelations[{i}]"),
                    format!("{t} is not a base kind of link or one of the module's"),
                );
            }
        }
    }

    fn harness(&mut self) {
        for (path, file) in &self.m.harness {
            let field = format!("harness[{path:?}]");
            if !stays_inside(path) {
                self.add(
                    field.clone(),
                    format!("{path} is not a path inside the harness tree"),
                );
            }
            self.file(&field, file, PROMPT_CAP);
        }
    }

    fn arcs(&mut self) {
        for (name, sections) in &self.m.arcs {
            if !is_kebab(name) {
                self.add(
                    format!("arcs.{name}"),
                    format!("{name:?} is not lowercase kebab"),
                );
            }
            let mut seen = BTreeSet::new();
            for (
                j,
                Section {
                    id, title, brief, ..
                },
            ) in sections.iter().enumerate()
            {
                let at = format!("arcs.{name}[{j}]");
                if id.trim().is_empty() {
                    self.add(format!("{at}.id"), "is empty");
                } else if !seen.insert(id.as_str()) {
                    self.add(format!("{at}.id"), format!("{id} is declared twice"));
                }
                for (field, text) in [("title", title), ("brief", brief)] {
                    if text.trim().is_empty() {
                        self.add(format!("{at}.{field}"), "is empty");
                    }
                }
            }
        }
    }

    fn angles(&mut self) {
        let m = self.m;
        let (mut ids, mut handles) = (BTreeSet::new(), BTreeSet::new());
        let defaults = m.angles.iter().filter(|a| a.default).count();
        if defaults > 1 {
            self.add(
                "angles",
                format!("{defaults} angles are the default; at most one is"),
            );
        }
        for (i, a) in m.angles.iter().enumerate() {
            let Angle {
                id,
                name,
                handle,
                chat_framing,
                arc,
                focus_types,
                skills,
                ..
            } = a;
            let at = format!("angles[{i}]");
            if !is_kebab(id) {
                self.add(format!("{at}.id"), format!("{id:?} is not lowercase kebab"));
            } else if !ids.insert(id.as_str()) {
                self.add(format!("{at}.id"), format!("{id} is declared twice"));
            }
            if name.trim().is_empty() {
                self.add(format!("{at}.name"), "is empty");
            }
            match handle.strip_prefix('@') {
                Some(h) if is_kebab(h) => {
                    if !handles.insert(handle.as_str()) {
                        self.add(format!("{at}.handle"), format!("{handle} is used twice"));
                    }
                }
                _ => self.add(
                    format!("{at}.handle"),
                    format!("{handle:?} is not an @ and lowercase kebab, as @review"),
                ),
            }
            self.prompt(&format!("{at}.chatFraming"), chat_framing);
            if let Some(arc) = arc
                && !m.arcs.contains_key(arc)
            {
                self.add(
                    format!("{at}.arc"),
                    format!("{arc} is not one of the module's arcs"),
                );
            }
            for (j, t) in focus_types.iter().enumerate() {
                if !self.is_thing(t) {
                    self.add(
                        format!("{at}.focusTypes[{j}]"),
                        format!("{t} is not a base kind of thing or one of the module's"),
                    );
                }
            }
            for (j, s) in skills.iter().enumerate() {
                let folder = format!("skills/{s}/");
                if !m.harness.keys().any(|p| p.starts_with(&folder)) {
                    self.add(
                        format!("{at}.skills[{j}]"),
                        format!("names the skill {s}, which the module's harness does not hold"),
                    );
                }
            }
        }
    }

    fn sources(&mut self) {
        let m = self.m;
        if !m.sources.is_empty()
            && !m.requires.contains(&Capability::Web)
            && !m.optional.contains(&Capability::Web)
        {
            self.add(
                "sources",
                "a module with sources names web in requires or optional, which its sources are used through",
            );
        }
        let mut seen = BTreeSet::new();
        for (i, Source { id, host }) in m.sources.iter().enumerate() {
            if !is_kebab(id) {
                self.add(
                    format!("sources[{i}].id"),
                    format!("{id:?} is not lowercase kebab"),
                );
            } else if !seen.insert(id.as_str()) {
                self.add(
                    format!("sources[{i}].id"),
                    format!("{id} is declared twice"),
                );
            }
            if !is_plain_host(host) {
                self.add(
                    format!("sources[{i}].host"),
                    format!(
                        "{host:?} is not a plain host name, as example.org: no scheme, path or port"
                    ),
                );
            }
        }
    }

    fn checks(&mut self) {
        let m = self.m;
        let codes: BTreeSet<&str> = m.reference.codes.iter().map(|c| c.code.as_str()).collect();
        let tools: BTreeSet<&str> = m
            .server
            .iter()
            .flat_map(|s| s.tools.iter().map(|t| t.name.as_str()))
            .collect();
        for (i, c) in m.checks.iter().enumerate() {
            let Check {
                code,
                template,
                built_in,
                tool,
                document_type,
                field,
            } = c;
            let at = format!("checks[{i}]");
            if !codes.contains(code.as_str()) {
                self.add(
                    format!("{at}.code"),
                    format!("raises {code}, which reference.codes does not declare"),
                );
            }
            let runs = [template.is_some(), built_in.is_some(), tool.is_some()];
            if runs.iter().filter(|x| **x).count() != 1 {
                self.add(
                    at.clone(),
                    "names exactly one of template, builtIn and tool",
                );
            }
            match m.tier {
                Tier::D if built_in.is_some() || tool.is_some() => {
                    self.add(at.clone(), "tier D carries check templates only, no code")
                }
                Tier::B if tool.is_some() => {
                    self.add(format!("{at}.tool"), "a server's tool runs in tier X only")
                }
                Tier::X if built_in.is_some() => self.add(
                    format!("{at}.builtIn"),
                    "first-party code runs in tier B only",
                ),
                _ => {}
            }
            if let Some(t) = tool
                && m.tier == Tier::X
                && !tools.contains(t.as_str())
            {
                self.add(
                    format!("{at}.tool"),
                    format!("{t} is not a tool of the module's server"),
                );
            }
            if let Some(CheckTemplate::MissingAttribute) = template {
                let doc = document_type
                    .as_deref()
                    .and_then(|d| m.document_types.iter().find(|x| x.name == d));
                match (document_type, doc) {
                    (None, _) => self.add(
                        format!("{at}.documentType"),
                        "the missing-attribute template names the document type it looks at",
                    ),
                    (Some(d), None) => self.add(
                        format!("{at}.documentType"),
                        format!("{d} is not one of the module's document types"),
                    ),
                    (Some(_), Some(doc)) => match field {
                        None => self.add(
                            format!("{at}.field"),
                            "the missing-attribute template names the field it looks for",
                        ),
                        Some(f) if !doc.fields.iter().any(|x| &x.name == f) => self.add(
                            format!("{at}.field"),
                            format!("{f} is not a field of {}", doc.name),
                        ),
                        Some(_) => {}
                    },
                }
            }
        }
    }

    fn server(&mut self) {
        let m = self.m;
        match (&m.server, m.tier) {
            (None, Tier::X) => self.add("server", "tier X carries its server section"),
            (Some(_), tier) if tier != Tier::X => self.add(
                "server",
                format!(
                    "only tier X runs a server; this module is tier {}",
                    tier.letter()
                ),
            ),
            _ => {}
        }
        let Some(Server {
            command,
            hosts,
            tools,
        }) = &m.server
        else {
            return;
        };
        if command.first().is_none_or(|c| c.trim().is_empty()) {
            self.add("server.command", "names no command");
        }
        for (i, h) in hosts.iter().enumerate() {
            if !is_plain_host(h) {
                self.add(
                    format!("server.hosts[{i}]"),
                    format!(
                        "{h:?} is not a plain host name, as example.org: no scheme, path or port"
                    ),
                );
            }
        }
        let mut seen = BTreeSet::new();
        for (i, t) in tools.iter().enumerate() {
            let at = format!("server.tools[{i}]");
            if t.name.trim().is_empty() {
                self.add(format!("{at}.name"), "is empty");
            } else if !seen.insert(t.name.as_str()) {
                self.add(
                    format!("{at}.name"),
                    format!("{} is declared twice", t.name),
                );
            }
            if t.description.trim().is_empty() {
                self.add(format!("{at}.description"), "is empty");
            }
            if !(t.input_schema.is_null() || t.input_schema.is_object()) {
                self.add(format!("{at}.inputSchema"), "is not a JSON Schema object");
            }
        }
    }
}

impl Base<'_> {
    /// The apex a base kind of thing is under.
    pub fn apex_of(&self, t: &str) -> Option<&str> {
        self.types.iter().find(|(x, _)| *x == t).map(|(_, a)| *a)
    }
}
