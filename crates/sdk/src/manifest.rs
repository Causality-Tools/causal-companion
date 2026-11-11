//! The manifest's types: what `module.json` may hold, and nothing else (unknown fields are refused).

use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeMap;

/// The manifest's file in a module's folder.
pub const MANIFEST_FILE: &str = "module.json";

/// One module's manifest. Every part but the header is optional, and an empty part brings nothing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// The JSON Schema an editor checks the manifest against as its author types. Never read by the app.
    #[serde(rename = "$schema", default)]
    pub schema: Option<String>,
    /// Lowercase kebab. It names the module wherever it is switched on, and namespaces every overlay.
    pub id: String,
    /// The module's own version, as `1.2.3`.
    pub version: String,
    pub tier: Tier,
    /// Who made it.
    pub publisher: String,
    /// Its name on screen.
    pub title: String,
    /// One line on what it is for.
    pub about: String,
    /// What the module cannot work without.
    #[serde(default)]
    pub requires: Vec<Capability>,
    /// What it uses where it is there.
    #[serde(default)]
    pub optional: Vec<Capability>,
    /// Its kinds of thing and link over the base ontology, each named `id.TYPE`.
    #[serde(default)]
    pub overlays: Vec<Overlay>,
    #[serde(default)]
    pub reference: Reference,
    #[serde(default)]
    pub document_types: Vec<DocumentType>,
    #[serde(default)]
    pub extraction: Extraction,
    /// Its harness base, H0: each path in the harness tree, and the file in its folder holding its text.
    #[serde(default)]
    pub harness: BTreeMap<String, String>,
    /// Report layouts by name: ordered sections, each saying what it needs.
    #[serde(default)]
    pub arcs: BTreeMap<String, Vec<Section>>,
    #[serde(default)]
    pub angles: Vec<Angle>,
    /// Search sources, by host, used only through the app's own web tools.
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub checks: Vec<Check>,
    /// The least a project with this module defaults to. A module may tighten a default, never loosen it.
    #[serde(default)]
    pub sensitivity_floor: Floor,
    /// Tier X only: the server the module runs.
    #[serde(default)]
    pub server: Option<Server>,
}

/// Where a module runs: D is data, B first-party code compiled in, X third-party code in the sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
pub enum Tier {
    D,
    B,
    X,
}

impl Tier {
    pub fn letter(self) -> &'static str {
        match self {
            Tier::D => "D",
            Tier::B => "B",
            Tier::X => "X",
        }
    }
}

/// A capability of the app a module may need or use: a closed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    /// Web research, which a module's sources are used through.
    Web,
    /// The add-on sandbox, which a tier X server runs in.
    Sandbox,
}

/// A kind of thing or of link the module adds. A kind of thing names the base type it refines and
/// inherits its apex; a kind of link carries `link`, with what it may join.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Overlay {
    /// `id.TYPE`: the module's id, a dot, and the type in SCREAMING_SNAKE.
    pub name: String,
    /// The base type a kind of thing refines. A kind of link may name the base link it refines.
    #[serde(default)]
    pub refines: Option<String>,
    /// The apex a kind of thing is filed under. It may be left out; given, it must be its base type's.
    #[serde(default)]
    pub apex: Option<String>,
    /// Present on a kind of link: the kinds or apexes it may join at each end.
    #[serde(default)]
    pub link: Option<Ends>,
    /// What it is, in a line.
    #[serde(default)]
    pub about: Option<String>,
}

/// What a kind of link may join: a base type, an apex or one of the module's kinds at each end. An
/// empty end is open.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Ends {
    #[serde(default)]
    pub from: Vec<String>,
    #[serde(default)]
    pub to: Vec<String>,
}

/// The module's Reference: prose files and the codes its checks raise or its extraction files under.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Reference {
    /// A file of the module's words and what each means.
    #[serde(default)]
    pub glossary: Option<String>,
    /// A file on the module's method.
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub codes: Vec<Code>,
}

/// A code and what it means.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Code {
    pub code: String,
    pub means: String,
}

/// A default document type under the base document type.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocumentType {
    pub name: String,
    /// How a file of this type is recognised, in a sentence.
    pub recognise: String,
    #[serde(default)]
    pub fields: Vec<Field>,
    /// How it is summarised: a prompt file, or a short line.
    #[serde(default)]
    pub summary: Option<String>,
    /// The Word or PowerPoint template it is written in: a `.dotx` or `.potx` in the folder.
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub sources_show_as: Option<SourcesShowAs>,
}

/// Where a written document shows each claim's sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum SourcesShowAs {
    Comments,
    Footnotes,
    Notes,
}

/// A named field a document type is read into.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub kind: FieldKind,
    #[serde(default)]
    pub required: bool,
}

/// What a field or an attribute holds: `"text"`, `"number"`, `"date"`, `"flag"`, `{"oneOf": [..]}` or
/// `{"entity": "TYPE"}`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FieldKind {
    Text,
    Number,
    Date,
    Flag,
    OneOf(Vec<String>),
    Entity(String),
}

/// How extraction is framed with this module on. Each prompt is a file in the folder, or a short line.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Extraction {
    #[serde(default)]
    pub framing: Option<String>,
    #[serde(default)]
    pub guidance: Option<String>,
    #[serde(default)]
    pub link_guidance: Option<String>,
    #[serde(default)]
    pub edge_examples: Vec<EdgeExample>,
    /// Typed attributes a kind of thing carries.
    #[serde(default)]
    pub attributes: Vec<Attribute>,
    /// The kinds of thing extraction may write with this module; empty is every kind it knows.
    #[serde(default)]
    pub allowed_types: Vec<String>,
    /// As `allowedTypes`, for kinds of link.
    #[serde(default)]
    pub allowed_relations: Vec<String>,
}

/// A reason for a link written well, beside the vague one it replaces.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EdgeExample {
    pub good: String,
    pub bad: String,
}

/// A typed attribute of one kind of thing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attribute {
    /// The kind of thing that carries it.
    #[serde(rename = "type")]
    pub of: String,
    pub name: String,
    pub kind: FieldKind,
}

/// One section of a report layout.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Section {
    pub id: String,
    pub title: String,
    pub brief: String,
    #[serde(default)]
    pub needs: Vec<String>,
}

/// A point of view the module brings to a project.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Angle {
    pub id: String,
    pub name: String,
    /// The angle added first when the module joins a project. At most one.
    #[serde(default)]
    pub default: bool,
    /// What a person addresses it by, as `@review`.
    pub handle: String,
    /// A prompt file, or a short line.
    #[serde(default)]
    pub chat_framing: Option<String>,
    /// One of the module's `arcs`.
    #[serde(default)]
    pub arc: Option<String>,
    #[serde(default)]
    pub focus_types: Vec<String>,
    /// Seed skills of the module's harness, each a folder under `skills/`.
    #[serde(default)]
    pub skills: Vec<String>,
    /// The angle's own words for the screen, by key.
    #[serde(default)]
    pub strings: BTreeMap<String, String>,
}

/// A search source: a plain host name, approved when the module is installed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Source {
    pub id: String,
    pub host: String,
}

/// A check the module brings. Exactly one of `template`, `builtIn` and `tool` says what runs it: a
/// template in any tier, first-party code in tier B, a tool of the server in tier X.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Check {
    /// The code it raises, as `PAPER-NO-DOI`.
    pub code: String,
    #[serde(default)]
    pub template: Option<CheckTemplate>,
    /// Tier B: the name the module's crate registers the check under.
    #[serde(default)]
    pub built_in: Option<String>,
    /// Tier X: the tool of the module's server that runs it.
    #[serde(default)]
    pub tool: Option<String>,
    /// The document type a template looks at.
    #[serde(default)]
    pub document_type: Option<String>,
    /// The field of that document type a template looks at.
    #[serde(default)]
    pub field: Option<String>,
}

/// The check templates: a closed set, configured and never coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CheckTemplate {
    /// A document of `documentType` whose `field` was not found.
    MissingAttribute,
}

/// The least a project's documents default to: a project is Shared or Private, and nowhere finer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Floor {
    /// Tightens nothing.
    #[default]
    Shared,
    Private,
}

/// A tier X module's server: a stdio command, the hosts it may reach once approved, and its tools.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Server {
    /// The command and its arguments.
    pub command: Vec<String>,
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default)]
    pub tools: Vec<Tool>,
}

/// One tool of a server, as it is shown and pinned at install.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub description: String,
    /// The JSON Schema of its arguments.
    #[serde(default)]
    pub input_schema: serde_json::Value,
}

/// Whether a prompt's value names a file in the folder (a path ending `.md`, with no space in it)
/// rather than being the short line itself.
pub fn is_file(value: &str) -> bool {
    value.ends_with(".md") && !value.chars().any(char::is_whitespace)
}
