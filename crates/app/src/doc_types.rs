//! Document types (S120, ADR 0012): each kind of document the person works with, as a row in their
//! library in `person.db`, copied into each project that uses it. A type holds its name, how to
//! recognise it, the fields documents of that kind carry, its summary instructions, a sensitivity that
//! can only raise the project's level, the Word or PowerPoint template it is written in, how its sources
//! show and an optional marking. Every type sits under the base `DOCUMENT`; none is a new base type.
//!
//! The library holds the person's own types and lists each loading module's types under "From packs".
//! A project's copy keeps the hash of the library entry it was copied from, so a library change shows
//! as an update to review and never reaches the project by itself; its template is copied in with it,
//! never linked. A module switched on in a project copies its types in.
//!
//! During mapping, System One is asked one choice question per document over the project's types, from
//! its name and opening text, each type's "how to recognise it" its option's description. What it
//! detected is kept beside the person's choice, which outranks it. The suggestion acts on its own only
//! behind a line calibrated on the person's corrections (S021): until then it is shadow, a suggestion
//! the person sees and nothing more.

use crate::modules::Modules;
use crate::{AppError, Result};
use cc_catalogue::{Catalogued, Entry};
use cc_core::{Calibration, Label, Way};
use cc_models::{Answer, DecisionModel, Question, Sensitivity};
use cc_store::{Migrations, PersonStore, ProjectStore, Val};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The person's document type library, in `person.db`: each type they made, its parts as JSON beside
/// its template's file name and bytes.
pub const LIBRARY_MIGRATIONS: Migrations = (
    "document_types",
    &["CREATE TABLE document_type_library (
        id TEXT PRIMARY KEY CHECK (length(trim(id)) > 0),
        name TEXT NOT NULL UNIQUE CHECK (length(trim(name)) > 0),
        module TEXT,
        body TEXT NOT NULL CHECK (json_valid(body)),
        template_name TEXT,
        template BLOB,
        changed_at INTEGER NOT NULL
    );"],
);

/// A project's copies of document types and each document's type, by the step S120 adds to its
/// migrations: the copy with the hash of the library entry it came from, and for each document what
/// System One detected, from what, and what the person chose.
pub(crate) const STEP: &str = "CREATE TABLE project_document_type (
        id TEXT PRIMARY KEY CHECK (length(trim(id)) > 0),
        name TEXT NOT NULL UNIQUE CHECK (length(trim(name)) > 0),
        module TEXT,
        body TEXT NOT NULL CHECK (json_valid(body)),
        template_name TEXT,
        template BLOB,
        library_hash TEXT NOT NULL,
        copied_at INTEGER NOT NULL
    );
    CREATE TABLE document_type_of (
        document TEXT PRIMARY KEY CHECK (length(trim(document)) > 0),
        asked TEXT,
        detected TEXT,
        fit REAL,
        too_long INTEGER NOT NULL DEFAULT 0 CHECK (too_long IN (0, 1)),
        chosen TEXT,
        chosen_at INTEGER
    );";

/// The option of the choice question no type fits: never a type's id, which has a dot in it.
const NONE_KEY: &str = "(none)";

/// The characters of a document's opening text System One is shown.
const OPENING_CHARS: usize = 600;

/// The question's name in each request.
pub(crate) const QUESTION: &str = "document_type";

/// What a field holds, as causality-tools' `ExtractionAttribute` kinds, or `entity`, naming a base type
/// of thing such as `PERSON`. In JSON: `"text"`, `"number"`, `"date"`, `"flag"`, `{"oneOf": [..]}` or
/// `{"entity": "PERSON"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldKind {
    Text,
    Number,
    Date,
    Flag,
    OneOf(Vec<String>),
    Entity(String),
}

impl FieldKind {
    /// The kind in a word, as the harness command takes it: `text`, `oneOf:a|b`, `entity:PERSON`.
    pub fn word(&self) -> String {
        match self {
            FieldKind::Text => "text".into(),
            FieldKind::Number => "number".into(),
            FieldKind::Date => "date".into(),
            FieldKind::Flag => "flag".into(),
            FieldKind::OneOf(o) => format!("oneOf:{}", o.join("|")),
            FieldKind::Entity(t) => format!("entity:{t}"),
        }
    }

    /// Reads a kind from its word ([`FieldKind::word`]).
    pub fn from_word(w: &str) -> Option<Self> {
        Some(match w.split_once(':') {
            None => match w {
                "text" => FieldKind::Text,
                "number" => FieldKind::Number,
                "date" => FieldKind::Date,
                "flag" => FieldKind::Flag,
                _ => return None,
            },
            Some(("oneOf", o)) => FieldKind::OneOf(o.split('|').map(str::to_string).collect()),
            Some(("entity", t)) => FieldKind::Entity(t.to_string()),
            Some(_) => return None,
        })
    }
}

/// A field documents of a type carry: its name, its kind, and whether a document of the type must have
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeField {
    pub name: String,
    pub kind: FieldKind,
    #[serde(default)]
    pub required: bool,
}

impl TypeField {
    pub(crate) fn from_manifest(f: &cc_sdk::Field) -> Self {
        Self {
            name: f.name.clone(),
            kind: match &f.kind {
                cc_sdk::FieldKind::Text => FieldKind::Text,
                cc_sdk::FieldKind::Number => FieldKind::Number,
                cc_sdk::FieldKind::Date => FieldKind::Date,
                cc_sdk::FieldKind::Flag => FieldKind::Flag,
                cc_sdk::FieldKind::OneOf(o) => FieldKind::OneOf(o.clone()),
                cc_sdk::FieldKind::Entity(t) => FieldKind::Entity(t.clone()),
            },
            required: f.required,
        }
    }
}

/// Where a document written in the type shows each claim's sources: Word comments or footnotes, or the
/// slide's notes in PowerPoint. The citation anchors are always there, whichever is chosen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourcesAs {
    #[default]
    Comments,
    Footnotes,
    Notes,
}

impl SourcesAs {
    pub fn key(self) -> &'static str {
        match self {
            SourcesAs::Comments => "comments",
            SourcesAs::Footnotes => "footnotes",
            SourcesAs::Notes => "notes",
        }
    }

    pub fn from_key(k: &str) -> Option<Self> {
        [SourcesAs::Comments, SourcesAs::Footnotes, SourcesAs::Notes]
            .into_iter()
            .find(|s| s.key() == k)
    }
}

impl From<cc_sdk::SourcesShowAs> for SourcesAs {
    fn from(s: cc_sdk::SourcesShowAs) -> Self {
        match s {
            cc_sdk::SourcesShowAs::Comments => SourcesAs::Comments,
            cc_sdk::SourcesShowAs::Footnotes => SourcesAs::Footnotes,
            cc_sdk::SourcesShowAs::Notes => SourcesAs::Notes,
        }
    }
}

/// Where a document written in the type says its level: nowhere, the header or the footer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Marking {
    #[default]
    None,
    Header,
    Footer,
}

impl Marking {
    pub fn key(self) -> &'static str {
        match self {
            Marking::None => "none",
            Marking::Header => "header",
            Marking::Footer => "footer",
        }
    }

    pub fn from_key(k: &str) -> Option<Self> {
        [Marking::None, Marking::Header, Marking::Footer]
            .into_iter()
            .find(|m| m.key() == k)
    }
}

/// Whether a template writes Word or PowerPoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateKind {
    Word,
    PowerPoint,
}

/// A type's template: its file's name and its bytes, copied in, never linked to where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    pub name: String,
    pub bytes: Vec<u8>,
}

impl Template {
    /// Word for a `.dotx` or `.docx`, PowerPoint for a `.potx` or `.pptx`; none for another file.
    pub fn kind(&self) -> Option<TemplateKind> {
        kind_of(&self.name)
    }
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn kind_of(name: &str) -> Option<TemplateKind> {
    match extension(name).as_str() {
        "dotx" | "docx" => Some(TemplateKind::Word),
        "potx" | "pptx" => Some(TemplateKind::PowerPoint),
        _ => None,
    }
}

/// A document type, as the library or a project holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentType {
    /// `own.<name>` for the person's own, `<module>.<name>` for a module's.
    pub id: String,
    pub name: String,
    /// The module that declares it; none for the person's own.
    pub module: Option<String>,
    /// How to recognise it: a plain description the suggestion question reads.
    pub recognise: String,
    pub fields: Vec<TypeField>,
    /// The summary instructions used when the map is built.
    pub summary: String,
    /// The level it raises the project's to; none keeps the project's level. It never lowers it.
    pub sensitivity: Option<Sensitivity>,
    pub sources: SourcesAs,
    pub marking: Marking,
    pub template: Option<Template>,
}

impl DocumentType {
    /// The level a document of this type is held at in a project at `project`: the higher of the two.
    pub fn level_in(&self, project: Sensitivity) -> Sensitivity {
        self.sensitivity.map_or(project, |s| s.max(project))
    }

    /// The hash of every part, its template's bytes too: a copy whose library entry's hash differs has
    /// an update to review.
    pub fn hash(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.id.as_bytes());
        h.update([0]);
        h.update(self.name.as_bytes());
        h.update([0]);
        h.update(self.module.as_deref().unwrap_or("").as_bytes());
        h.update([0]);
        h.update(body_of(self).as_bytes());
        h.update([0]);
        if let Some(t) = &self.template {
            h.update(t.name.as_bytes());
            h.update([0]);
            h.update(&t.bytes);
        }
        hex::encode(h.finalize())
    }
}

/// A type's parts kept as JSON beside its id, name, module and template.
#[derive(Serialize, Deserialize)]
struct Body {
    recognise: String,
    #[serde(default)]
    fields: Vec<TypeField>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    sensitivity: Option<Sensitivity>,
    #[serde(default)]
    sources: SourcesAs,
    #[serde(default)]
    marking: Marking,
}

fn body_of(t: &DocumentType) -> String {
    serde_json::to_string(&Body {
        recognise: t.recognise.clone(),
        fields: t.fields.clone(),
        summary: t.summary.clone(),
        sensitivity: t.sensitivity,
        sources: t.sources,
        marking: t.marking,
    })
    .unwrap_or_else(|_| "{}".into())
}

/// A type read back from a row of `id, name, module, body, template_name, template`.
fn from_row(r: &cc_store::Row) -> Result<DocumentType> {
    let body: Body = serde_json::from_str(r.text(3)?).map_err(|e| {
        AppError::Work(Entry::new(
            "app/document-type-unreadable",
            format!("A document type could not be read back ({e})."),
            "This is a fault in the app; report it.",
        ))
    })?;
    let template = match (r.opt_text(4)?, r.get(5)) {
        (Some(name), Some(Val::Blob(b))) => Some(Template {
            name: name.to_string(),
            bytes: b.clone(),
        }),
        _ => None,
    };
    Ok(DocumentType {
        id: r.text(0)?.to_string(),
        name: r.text(1)?.to_string(),
        module: r.opt_text(2)?.map(str::to_string),
        recognise: body.recognise,
        fields: body.fields,
        summary: body.summary,
        sensitivity: body.sensitivity,
        sources: body.sources,
        marking: body.marking,
        template,
    })
}

/// A name as an id's last part: lower case letters and digits, a dash between words.
pub fn slug(name: &str) -> String {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn work(problem: &'static str, message: impl Into<String>, fix: impl Into<String>) -> AppError {
    AppError::Work(Entry::new(problem, message, fix))
}

/// What a template that can't be used says: "This template can't be used", with why.
fn cannot_use(why: impl std::fmt::Display) -> String {
    format!("This template can't be used: {why}")
}

/// Whether `bytes`, a file called `name`, can be a type's template (S120): a `.dotx` or `.docx` that
/// the office crate writes a document in, or a `.potx` or `.pptx` it writes a deck in. A macro-enabled
/// one (`.dotm`, `.potm`, `.docm`, `.pptm`) is refused by its name, and one whose content holds macros,
/// controls or programs, or cannot be opened, as the office crate refuses it. The refusal is in words,
/// "This template can't be used", with why.
pub fn check_template(name: &str, bytes: &[u8]) -> std::result::Result<TemplateKind, String> {
    let ext = extension(name);
    if matches!(ext.as_str(), "dotm" | "potm" | "docm" | "pptm") {
        return Err(cannot_use(
            "it is macro-enabled, and the app never writes a file that can run code. Save it as a Word Template (.dotx) or a PowerPoint Template (.potx) without macros.",
        ));
    }
    let Some(kind) = kind_of(name) else {
        return Err(cannot_use(format!(
            "{name} is not a Word or PowerPoint template (.dotx or .potx)."
        )));
    };
    let probe = cc_office::Paragraph::plain("A document type's template is checked.");
    let written = match kind {
        TemplateKind::Word => cc_office::write_docx(
            &cc_office::DocumentDraft {
                title: "Template check".into(),
                sections: vec![cc_office::Section {
                    heading: "Check".into(),
                    paragraphs: vec![probe],
                }],
                run: None,
                harness: None,
            },
            Some(bytes),
        )
        .map(|_| ()),
        TemplateKind::PowerPoint => cc_office::write_pptx(
            &cc_office::DeckDraft {
                title: "Template check".into(),
                slides: vec![cc_office::SlideDraft {
                    title: "Check".into(),
                    bullets: vec![probe],
                    notes: None,
                }],
                run: None,
                harness: None,
            },
            Some(bytes),
        )
        .map(|_| ()),
    };
    written.map(|()| kind).map_err(|e| {
        let entry = e.entry();
        cannot_use(entry.message)
    })
}

/// A type as the person makes it, before it is checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewType {
    pub name: String,
    pub recognise: String,
    pub fields: Vec<TypeField>,
    pub summary: String,
    pub sensitivity: Option<Sensitivity>,
    pub sources: SourcesAs,
    pub marking: Marking,
}

/// A type the library kept, and why its template was not, when it was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    pub doc_type: DocumentType,
    pub template_refused: Option<String>,
}

fn check_new(t: &NewType) -> Result<()> {
    if t.name.trim().is_empty() || slug(&t.name).is_empty() {
        return Err(work(
            "app/document-type-unnamed",
            "A document type needs a name.",
            "Give it a name, such as \"Meeting note\".",
        ));
    }
    if t.recognise.trim().is_empty() {
        return Err(work(
            "app/document-type-unrecognisable",
            format!("{} needs a line on how to recognise it.", t.name.trim()),
            "Say in a sentence what a file of this kind looks like: the suggestion reads it.",
        ));
    }
    if t.sensitivity.is_some_and(|s| s < Sensitivity::Confidential) {
        return Err(work(
            "app/document-type-lowers-level",
            "A document type can only raise a project's level, never lower it.",
            "Leave it at the project's level, or raise it to Private.",
        ));
    }
    let mut seen = Vec::new();
    for f in &t.fields {
        let name = f.name.trim();
        if name.is_empty() {
            return Err(work(
                "app/document-type-field",
                format!("A field of {} has no name.", t.name.trim()),
                "Name every field.",
            ));
        }
        if seen.contains(&name.to_lowercase()) {
            return Err(work(
                "app/document-type-field",
                format!("{} has the field {name} twice.", t.name.trim()),
                "Give each field its own name.",
            ));
        }
        seen.push(name.to_lowercase());
        match &f.kind {
            FieldKind::OneOf(o) if o.iter().all(|v| v.trim().is_empty()) => {
                return Err(work(
                    "app/document-type-field",
                    format!("The field {name} is one of a list, but the list is empty."),
                    "List the values it may take.",
                ));
            }
            FieldKind::Entity(e) if !cc_graph::BASE_TYPES.iter().any(|(b, _)| b == e) => {
                let bases: Vec<&str> = cc_graph::BASE_TYPES.iter().map(|(b, _)| *b).collect();
                return Err(work(
                    "app/document-type-field",
                    format!("The field {name} names {e}, which is not a base kind of thing."),
                    format!("Name one of: {}.", bases.join(", ")),
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// A document type's folder the validator passes (S121): its file as read, the type it makes, and its
/// template's name and kind, opened as the office crate opens it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub entry: cc_sdk::DocumentTypeEntry,
    pub new_type: NewType,
    pub template: Option<(String, TemplateKind)>,
}

/// Checks a document type's folder, `document-type.json` and the template it names (S121): the `sdk`
/// crate's validator over the base kinds of thing, then its template opened as the library opens every
/// template ([`check_template`]), then the library's own check on the type it makes ([`add`]'s). Every
/// problem at once, each naming its field or file. The library takes no folder yet; when it does, this
/// is its check.
pub fn check_folder(dir: &std::path::Path) -> std::result::Result<Checked, Vec<cc_sdk::Problem>> {
    let entry = cc_sdk::check_document_type_dir(dir, &crate::modules::base())?;
    let mut found = Vec::new();
    let template = entry.template.as_ref().and_then(|name| {
        let opened = std::fs::read(dir.join(name))
            .map_err(|e| cannot_use(format!("{name} could not be read ({e}).")))
            .and_then(|bytes| check_template(name, &bytes));
        match opened {
            Ok(kind) => Some((name.clone(), kind)),
            Err(why) => {
                found.push(cc_sdk::Problem {
                    field: "template".into(),
                    words: why,
                });
                None
            }
        }
    });
    let deck = template
        .as_ref()
        .is_some_and(|(_, k)| *k == TemplateKind::PowerPoint);
    let new_type = NewType {
        name: entry.name.clone(),
        recognise: entry.recognise.clone(),
        fields: entry.fields.iter().map(TypeField::from_manifest).collect(),
        summary: entry.summary.clone().unwrap_or_default(),
        sensitivity: match entry.sensitivity {
            cc_sdk::TypeLevel::Project => None,
            cc_sdk::TypeLevel::Restricted => Some(Sensitivity::Confidential),
            cc_sdk::TypeLevel::Secret => Some(Sensitivity::Private),
        },
        sources: entry.sources_show_as.map_or(
            if deck {
                SourcesAs::Notes
            } else {
                SourcesAs::Comments
            },
            SourcesAs::from,
        ),
        marking: match entry.marking {
            cc_sdk::Marking::None => Marking::None,
            cc_sdk::Marking::Header => Marking::Header,
            cc_sdk::Marking::Footer => Marking::Footer,
        },
    };
    if let Err(AppError::Work(e)) = check_new(&new_type) {
        found.push(cc_sdk::Problem {
            field: cc_sdk::DOCUMENT_TYPE_FILE.into(),
            words: e.message,
        });
    }
    if found.is_empty() {
        Ok(Checked {
            entry,
            new_type,
            template,
        })
    } else {
        Err(found)
    }
}

/// Makes or changes one of the person's own types in their library (S120), with its template when
/// given. A template that can't be used is not kept, and the type is kept without it, saying why. A
/// type of the same name is changed, and each project's copy of it then has an update to review.
pub fn add(person: &PersonStore, new: &NewType, template: Option<(&str, &[u8])>) -> Result<Added> {
    check_new(new)?;
    person.migrate(LIBRARY_MIGRATIONS)?;
    let (template, template_refused) = match template {
        None => (None, None),
        Some((name, bytes)) => match check_template(name, bytes) {
            Ok(_) => (
                Some(Template {
                    name: name.to_string(),
                    bytes: bytes.to_vec(),
                }),
                None,
            ),
            Err(why) => (None, Some(why)),
        },
    };
    let doc_type = DocumentType {
        id: format!("own.{}", slug(&new.name)),
        name: new.name.trim().to_string(),
        module: None,
        recognise: new.recognise.trim().to_string(),
        fields: new.fields.clone(),
        summary: new.summary.trim().to_string(),
        sensitivity: new.sensitivity,
        sources: new.sources,
        marking: new.marking,
        template,
    };
    put(person.db(), "document_type_library", &doc_type, None)?;
    Ok(Added {
        doc_type,
        template_refused,
    })
}

/// Writes a type into `table`, the library's or a project's, replacing one of its id.
fn put(
    db: cc_store::Db<'_>,
    table: &str,
    t: &DocumentType,
    library_hash: Option<&str>,
) -> Result<()> {
    let (tname, tbytes) = match &t.template {
        Some(tp) => (Val::from(tp.name.clone()), Val::Blob(tp.bytes.clone())),
        None => (Val::Null, Val::Null),
    };
    let mut params = vec![
        t.id.clone().into(),
        t.name.clone().into(),
        t.module.clone().into(),
        body_of(t).into(),
        tname,
        tbytes,
        crate::work::now_i64().into(),
    ];
    let sql = match library_hash {
        None => format!(
            "INSERT INTO {table} (id, name, module, body, template_name, template, changed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, module = excluded.module,
               body = excluded.body, template_name = excluded.template_name,
               template = excluded.template, changed_at = excluded.changed_at"
        ),
        Some(h) => {
            params.push(h.to_string().into());
            format!(
                "INSERT INTO {table} (id, name, module, body, template_name, template, copied_at, library_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, module = excluded.module,
                   body = excluded.body, template_name = excluded.template_name,
                   template = excluded.template, copied_at = excluded.copied_at,
                   library_hash = excluded.library_hash"
            )
        }
    };
    db.exec(&sql, &params).map_err(|e| match e {
        cc_store::StoreError::Refused(ref s) if s.contains("UNIQUE") => work(
            "app/document-type-name-taken",
            format!("Another document type is already called {}.", t.name),
            "Give this one another name.",
        ),
        other => other.into(),
    })?;
    Ok(())
}

/// The person's library (S120) as it is shown: their own types first, by name, then each loading
/// module's under "From packs", one the person has made their own under the same id being theirs. A
/// module's template that changed since the module was read leaves its type shown without it, so
/// nothing written into a project is taken from this listing: [`take_in`] and [`project_types`] read
/// the modules' types as they are copied in.
pub fn library(modules: &Modules, person: &PersonStore) -> Result<Vec<DocumentType>> {
    listing(modules, person, |l| Ok(l.listed_types()))
}

/// The person's library as [`library`] orders it, each loading module's types as `types` reads them.
fn listing(
    modules: &Modules,
    person: &PersonStore,
    types: impl Fn(&crate::modules::Loaded) -> Result<Vec<DocumentType>>,
) -> Result<Vec<DocumentType>> {
    person.migrate(LIBRARY_MIGRATIONS)?;
    let mut list: Vec<DocumentType> = person
        .db()
        .rows(
            "SELECT id, name, module, body, template_name, template FROM document_type_library ORDER BY name",
            &[],
        )?
        .iter()
        .map(from_row)
        .collect::<Result<_>>()?;
    for l in modules.loaded_modules() {
        for t in types(&l)? {
            if !list.iter().any(|o| o.id == t.id) {
                list.push(t);
            }
        }
    }
    Ok(list)
}

/// One of a project's types: its copy, and whether its library entry has changed since it was
/// copied ("1 update available", reviewed with "Review the changes").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectType {
    pub doc_type: DocumentType,
    pub update: bool,
}

fn copies(store: &ProjectStore) -> Result<Vec<(DocumentType, String)>> {
    store.migrate(crate::MIGRATIONS)?;
    store
        .db()
        .rows(
            "SELECT id, name, module, body, template_name, template, library_hash
             FROM project_document_type ORDER BY name",
            &[],
        )?
        .iter()
        .map(|r| Ok((from_row(r)?, r.text(6)?.to_string())))
        .collect()
}

/// The project's copies, each type's own, never its library entry's: a library change shows as
/// `update` and never reaches the copy until the person takes it in again.
pub fn held(store: &ProjectStore) -> Result<Vec<DocumentType>> {
    Ok(copies(store)?.into_iter().map(|(t, _)| t).collect())
}

/// The project's types (S120), each with whether its library entry has an update to review. A module's
/// type is compared as it would be copied in, so one whose template changed since the module was read
/// shows no update until the next load reads the template again.
pub fn project_types(
    modules: &Modules,
    person: &PersonStore,
    store: &ProjectStore,
) -> Result<Vec<ProjectType>> {
    let lib = listing(modules, person, |l| {
        Ok(l.document_types().unwrap_or_default())
    })?;
    Ok(copies(store)?
        .into_iter()
        .map(|(t, h)| ProjectType {
            update: lib.iter().any(|l| l.id == t.id && l.hash() != h),
            doc_type: t,
        })
        .collect())
}

/// Copies the library's type `id` into the project (S120), its template with it; one the project
/// holds takes its library entry's changes, which is how the person takes an update in. A module's
/// template that changed since the module was read refuses it, leaving the project as it was (S317).
pub fn take_in(
    modules: &Modules,
    person: &PersonStore,
    store: &ProjectStore,
    id: &str,
) -> Result<Vec<ProjectType>> {
    let lib = listing(modules, person, crate::modules::Loaded::document_types)?;
    let Some(t) = lib.into_iter().find(|t| t.id == id) else {
        return Err(work(
            "app/no-such-document-type",
            format!("There is no document type {id} in your library."),
            "Choose one the library lists.",
        ));
    };
    store.migrate(crate::MIGRATIONS)?;
    put(store.db(), "project_document_type", &t, Some(&t.hash()))?;
    project_types(modules, person, store)
}

/// A module's types joining a project as it is switched on (S120): each the project does not hold, by
/// id or by name, is copied in.
pub(crate) fn fill(store: &ProjectStore, types: &[DocumentType]) -> Result<()> {
    let held = held(store)?;
    for t in types {
        if held
            .iter()
            .any(|h| h.id == t.id || h.name.eq_ignore_ascii_case(&t.name))
        {
            continue;
        }
        put(store.db(), "project_document_type", t, Some(&t.hash()))?;
    }
    Ok(())
}

/// One document's type in a project: what System One detected, with its fit, whether the document was
/// too long for it, what the person chose, and the type it has: the person's choice, else what was
/// detected once the suggestion acts behind its line, else none ([`TypeOf::type_id`]).
#[derive(Debug, Clone, PartialEq)]
pub struct TypeOf {
    pub document: String,
    pub detected: Option<String>,
    pub fit: Option<f64>,
    pub too_long: bool,
    pub chosen: Option<String>,
    /// How the detected type goes: in shadow (a suggestion only) until a line is drawn.
    pub way: Way,
}

impl TypeOf {
    /// The document's type: the person's choice outranks System One's; what System One detected
    /// counts only below the line calibrated on the person's corrections, and otherwise is a
    /// suggestion the person sees.
    pub fn type_id(&self) -> Option<&str> {
        match (&self.chosen, &self.detected) {
            (Some(c), _) => Some(c),
            (None, Some(d)) if self.way == Way::SetAside => Some(d),
            _ => None,
        }
    }
}

/// The doubt System One's pick carries, in thousandths: how much it needs the person.
fn doubt(fit: f64) -> u16 {
    let sure = (fit.clamp(0.0, 1.0) * 1000.0).round() as u16;
    1000 - sure
}

/// The suggestion's calibration on the person's corrections (S021): each document whose type they
/// chose after System One detected one is a label, kept (it needed the person) when they chose
/// another, set aside when they chose the one detected.
pub fn calibration(store: &ProjectStore) -> Result<Calibration> {
    store.migrate(crate::MIGRATIONS)?;
    let labels: Vec<(u16, Label)> = store
        .db()
        .rows(
            "SELECT detected, fit, chosen FROM document_type_of
             WHERE detected IS NOT NULL AND chosen IS NOT NULL AND fit IS NOT NULL",
            &[],
        )?
        .iter()
        .map(|r| {
            let label = if r.text(0)? == r.text(2)? {
                Label::SetAside
            } else {
                Label::Kept
            };
            Ok((doubt(r.real(1)?), label))
        })
        .collect::<Result<_>>()?;
    Ok(cc_core::calibrate(labels))
}

/// Each document's type in the project, by its path.
pub fn types_of(store: &ProjectStore) -> Result<Vec<TypeOf>> {
    let line = calibration(store)?.line.ok();
    store
        .db()
        .rows(
            "SELECT document, detected, fit, too_long, chosen FROM document_type_of ORDER BY document",
            &[],
        )?
        .iter()
        .map(|r| {
            let document = r.text(0)?.to_string();
            let fit = match r.get(2) {
                Some(Val::Real(f)) => Some(*f),
                Some(Val::Int(i)) => Some(*i as f64),
                _ => None,
            };
            let way = cc_core::way(line.as_ref(), &document, fit.map_or(1000, doubt));
            Ok(TypeOf {
                detected: r.opt_text(1)?.map(str::to_string),
                fit,
                too_long: r.int(3)? == 1,
                chosen: r.opt_text(4)?.map(str::to_string),
                way,
                document,
            })
        })
        .collect()
}

/// The type of one document, by its path ([`TypeOf::type_id`]).
pub fn type_of(store: &ProjectStore, document: &str) -> Result<Option<String>> {
    Ok(types_of(store)?
        .into_iter()
        .find(|t| t.document == document)
        .and_then(|t| t.type_id().map(str::to_string)))
}

/// The person's choice of a document's type (S120), which outranks System One's: a type the project
/// holds, or none to take the choice back. A correction is a label the suggestion's line is drawn
/// from.
pub fn choose(store: &ProjectStore, document: &str, type_id: Option<&str>) -> Result<()> {
    let held = held(store)?;
    if let Some(id) = type_id
        && !held.iter().any(|t| t.id == id)
    {
        let names: Vec<String> = held
            .iter()
            .map(|t| format!("{} ({})", t.name, t.id))
            .collect();
        return Err(work(
            "app/no-such-document-type",
            format!("This project holds no document type {id}."),
            if names.is_empty() {
                "Take a type into the project from your library first.".to_string()
            } else {
                format!("Choose one it holds: {}.", names.join(", "))
            },
        ));
    }
    let known = cc_ingest::folder_documents(store)?
        .iter()
        .any(|d| d.path == document);
    if !known {
        return Err(work(
            "app/no-such-document",
            format!("This project has no document {document}."),
            "Name a document by its path in the project, as the map lists it.",
        ));
    }
    store.db().exec(
        "INSERT INTO document_type_of (document, chosen, chosen_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(document) DO UPDATE SET chosen = excluded.chosen, chosen_at = excluded.chosen_at",
        &[
            document.to_string().into(),
            type_id.map(str::to_string).into(),
            crate::work::now_i64().into(),
        ],
    )?;
    Ok(())
}

/// What one round of the suggestion did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Suggested {
    /// Documents asked about.
    pub asked: usize,
    /// Of those, the ones longer than the decision model reads: no suggestion, nothing cut.
    pub too_long: usize,
    /// Why no suggestion could be made: "Choose a type", and what the suggestion needs.
    pub cannot: Option<String>,
}

/// What the suggestion says with no System One model on a host the project may use.
pub fn no_system_one() -> String {
    "Choose a type: the suggestion needs a System One decision model on this computer or on a host this project may use.".to_string()
}

/// The suggestion over `routes` (S120): System One on an Ollama host the project's level allows, or,
/// with none, no suggestion and why. A failure to ask is said, never a failure of what called it.
pub(crate) async fn suggest_in(
    store: &ProjectStore,
    routes: &crate::Routes,
    project: &str,
    stop: &dyn Fn() -> bool,
) -> Result<Suggested> {
    if held(store)?.is_empty() {
        return Ok(Suggested::default());
    }
    let Some(s1) = routes
        .decision_model(Some(project))
        .map(|s| s.for_task("document-type"))
    else {
        return Ok(Suggested {
            cannot: Some(no_system_one()),
            ..Suggested::default()
        });
    };
    match suggest_with(store, &s1, stop).await {
        Ok(done) => Ok(done),
        Err(e) => Ok(Suggested {
            cannot: Some(format!(
                "Choose a type: the decision model could not be asked ({}).",
                e.entry().message.trim_end_matches('.')
            )),
            ..Suggested::default()
        }),
    }
}

impl crate::App {
    /// Asks System One for the type of each of the project's documents not yet asked about (S120), as
    /// a map does, only on a host the project's level allows; a project holding no type asks nothing.
    pub async fn suggest_document_types(&self, project: &str) -> Result<Suggested> {
        let entry = self
            .person()
            .projects()?
            .into_iter()
            .find(|p| p.id == project)
            .ok_or_else(|| cc_store::StoreError::NoSuchProject(project.to_string()))?;
        let store = self.open_project(project)?;
        let routes = self.routes(self.level(&entry)).await?;
        suggest_in(&store, &routes, project, &|| false).await
    }
}

/// The choice question over the project's types, each option a type's "how to recognise it".
fn question(types: &[DocumentType]) -> Question {
    let mut criteria: BTreeMap<String, String> = types
        .iter()
        .map(|t| (t.id.clone(), format!("{}: {}", t.name, t.recognise)))
        .collect();
    criteria.insert(
        NONE_KEY.to_string(),
        "None of these: the file is of another kind.".into(),
    );
    Question::Choice {
        instructions: "Which kind of document is this file? Choose none when no kind here fits."
            .into(),
        criteria,
    }
}

/// What a set of types is asked from: their ids and descriptions, so a changed type asks again.
fn types_key(types: &[DocumentType]) -> String {
    let mut h = Sha256::new();
    for t in types {
        h.update(t.id.as_bytes());
        h.update([0]);
        h.update(t.recognise.as_bytes());
        h.update([0]);
    }
    hex::encode(h.finalize())
}

fn opening(text: &str) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match one.char_indices().nth(OPENING_CHARS) {
        Some((i, _)) => format!("{}…", &one[..i]),
        None => one,
    }
}

/// Asks `s1` one choice question per document over the project's types (S120), from its name and
/// opening text, for each document not yet asked about as it is now and with these types; what it
/// detected is kept beside the person's choice. A project holding no type asks nothing. One too long
/// for the decision model is kept as too long, never cut. `stop` is asked before each document.
pub(crate) async fn suggest_with(
    store: &ProjectStore,
    s1: &impl DecisionModel,
    stop: &dyn Fn() -> bool,
) -> Result<Suggested> {
    let types = held(store)?;
    let mut done = Suggested::default();
    if types.is_empty() {
        return Ok(done);
    }
    let tkey = types_key(&types);
    let asked: BTreeMap<String, Option<String>> = store
        .db()
        .rows("SELECT document, asked FROM document_type_of", &[])?
        .iter()
        .map(|r| Ok((r.text(0)?.to_string(), r.opt_text(1)?.map(str::to_string))))
        .collect::<Result<_>>()?;
    let questions: BTreeMap<String, Question> = [(QUESTION.to_string(), question(&types))].into();
    for d in cc_ingest::folder_documents(store)? {
        if stop() {
            break;
        }
        let key = format!("{} {tkey}", d.sha256);
        if asked
            .get(&d.path)
            .is_some_and(|a| a.as_deref() == Some(&key))
        {
            continue;
        }
        let text = cc_ingest::chunks(store, &d.id)?
            .first()
            .map(|c| opening(&c.text))
            .unwrap_or_default();
        let state = format!("The file {}, which opens:\n{text}", d.path);
        // Stop reaches a request that waits its turn on the host's queue: it is given up at once.
        let answers = match crate::work::watched(
            s1.decide(&state, &questions),
            stop,
            crate::work::MAP_CALL_LIMIT,
        )
        .await
        {
            crate::work::Watched::Done(said) => said.map_err(|e| AppError::Work(e.entry()))?,
            crate::work::Watched::Stopped | crate::work::Watched::StillWriting => break,
        };
        done.asked += 1;
        let (detected, fit, too_long) = match answers.get(QUESTION) {
            Some(Answer::Choice { probabilities, .. }) => {
                let best = types
                    .iter()
                    .map(|t| (t, probabilities.get(&t.id).copied().unwrap_or(0.0)))
                    .max_by(|a, b| a.1.total_cmp(&b.1));
                let none = probabilities.get(NONE_KEY).copied().unwrap_or(0.0);
                match best {
                    Some((t, p)) if p > none => (Some(t.id.clone()), Some(p), false),
                    _ => (None, None, false),
                }
            }
            Some(Answer::TooLong) => {
                done.too_long += 1;
                (None, None, true)
            }
            _ => (None, None, false),
        };
        store.db().exec(
            "INSERT INTO document_type_of (document, asked, detected, fit, too_long) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(document) DO UPDATE SET asked = excluded.asked, detected = excluded.detected,
               fit = excluded.fit, too_long = excluded.too_long",
            &[
                d.path.clone().into(),
                key.into(),
                detected.into(),
                fit.into(),
                too_long.into(),
            ],
        )?;
    }
    Ok(done)
}

/// What a document written in a project's type is built from (S120): the type's Word template, or
/// none for the office crate's default when the type has none. A type the project does not hold, or
/// one written in PowerPoint, is refused in words.
pub(crate) fn word_template(store: &ProjectStore, id: &str) -> Result<Option<Vec<u8>>> {
    let held = held(store)?;
    let Some(t) = held.into_iter().find(|t| t.id == id) else {
        return Err(work(
            "app/no-such-document-type",
            format!("This project holds no document type {id}."),
            "Choose a type the project holds, or write the document without one.",
        ));
    };
    match t.template {
        None => Ok(None),
        Some(tp) if tp.kind() == Some(TemplateKind::Word) => Ok(Some(tp.bytes)),
        Some(tp) => Err(work(
            "app/document-type-not-word",
            format!(
                "{} is written in PowerPoint ({}), so it can't make a Word document.",
                t.name, tp.name
            ),
            "Choose a type with a Word template, or write the document without one.",
        )),
    }
}
