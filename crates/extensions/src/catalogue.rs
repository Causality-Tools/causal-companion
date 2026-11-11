//! The progressive catalogue (S078, ADR 0035; the wiki's Product/Tools/Extensions.md, "The progressive
//! catalogue"): the add-on tools and skills switched on for a project, reached by the model through
//! three fixed meta-tools, [`cc_tools::meta_tools`], so a small model's window is not filled with tool
//! definitions.
//!
//! - **The switch.** Below it every add-on tool's definition is in the prompt's tool block from the
//!   chat's first turn, beside the meta-tools; past it only the meta-tools are, and the model finds a
//!   tool with `search_extensions` or `inspect`. It switches on once the definitions, at three
//!   characters a token, would pass [`DISCOVERY_PERCENT`] of the answering model's usable context
//!   ([`Catalogue::discovers`], `assumption`, to be measured on small models).
//! - **Search** is BM25 over names and descriptions ([`Catalogue::search`]). What it finds is the
//!   tool's output, so the core shows it with the tools' results, after the prompt's fixed start: the
//!   tool block never changes within a chat.
//! - **`call`** asks by the class of the tool it names, at least class (b), which the core reads from
//!   [`cc_core::RunInput::callable`]. No server runs yet (S075), so a call is answered "installed but
//!   off" ([`Catalogue::perform`]).

use crate::ExtensionError;
use crate::inspect::ToolView;
use crate::mcp::{McpServer, McpTool, class_of, off_why};
use crate::skill::Skill;
use cc_approvals::{ApprovalClass, TurnLevel};
use cc_core::{RunInput, ToolClass, ToolOffer, tool_line};
use cc_tools::{
    CALL, INSPECT, Meter, SEARCH_EXTENSIONS, SEARCH_LIMIT, SEARCH_LIMIT_MAX, ToolCall, ToolResult,
    meta_tools, offers_at,
};
use serde_json::Value;
use std::collections::BTreeMap;

/// Discovery switches on past this share of the answering model's usable context, in per cent
/// (`assumption`: a starting point, measured on small models at the end).
pub const DISCOVERY_PERCENT: u64 = 5;

/// Characters a token, as the core counts a prompt's size ([`cc_core::Limits::prompt_chars_for`]).
pub const CHARS_A_TOKEN: u64 = 3;

/// BM25's term-frequency saturation and length normalisation, at their usual values.
const K1: f64 = 1.2;
const B: f64 = 0.75;

/// One add-on tool in the catalogue: its definition and class, at least (b), and whether it reaches a
/// host off this computer.
#[derive(Debug, Clone, PartialEq)]
struct AddOnTool {
    offer: ToolOffer,
    outward: bool,
}

/// What the catalogue gives a run: the tools for its tool block and the add-on tools `call` reaches.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogueOffer {
    /// The meta-tools, then, below the switch, every add-on tool's definition.
    pub tools: Vec<ToolOffer>,
    /// Every add-on tool the run reaches through `call`, at its class.
    pub callable: Vec<ToolOffer>,
    /// Whether discovery is on: past the switch, the add-on tools are found, not listed.
    pub discovery: bool,
    /// The add-on tools a Private turn is not offered, as they reach a host off this computer.
    pub blocked: Vec<String>,
}

/// One thing a search found, best first.
#[derive(Debug, Clone, PartialEq)]
pub enum Found<'a> {
    Tool(&'a ToolOffer),
    Skill(&'a Skill),
}

impl Found<'_> {
    pub fn name(&self) -> &str {
        match self {
            Found::Tool(t) => &t.name,
            Found::Skill(s) => &s.name,
        }
    }
}

/// The add-on tools and skills switched on for a project.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalogue {
    tools: Vec<AddOnTool>,
    skills: Vec<Skill>,
}

fn raised(class: ToolClass) -> ToolClass {
    match class {
        ToolClass::A => ToolClass::B,
        other => other,
    }
}

fn tool_class(class: ApprovalClass) -> ToolClass {
    match class {
        ApprovalClass::A => ToolClass::A,
        ApprovalClass::B => ToolClass::B,
        ApprovalClass::C => ToolClass::C,
    }
}

fn class_words(class: ToolClass) -> &'static str {
    match class {
        ToolClass::A => "class (a)",
        ToolClass::B => "class (b)",
        ToolClass::C => "class (c)",
    }
}

/// `text` with its braces doubled, so the core reads none of a schema's as a handle.
fn escaped(text: &str) -> String {
    text.replace('{', "{{").replace('}', "}}")
}

impl Catalogue {
    pub fn new() -> Self {
        Self::default()
    }

    fn taken(&self, name: &str) -> bool {
        meta_tools().iter().any(|m| m.name == name)
            || self.tools.iter().any(|t| t.offer.name == name)
            || self.skills.iter().any(|s| s.name == name)
    }

    /// Adds an add-on tool, asking at least as class (b) whatever it is given; `outward` where it reaches
    /// a host off this computer. A name already in the catalogue, or a meta-tool's, is refused.
    pub fn add_tool(&mut self, mut offer: ToolOffer, outward: bool) -> Result<(), ExtensionError> {
        offer.name = offer.name.trim().to_string();
        if offer.name.is_empty() || self.taken(&offer.name) {
            return Err(ExtensionError::NameTaken(offer.name));
        }
        offer.class = raised(offer.class);
        self.tools.push(AddOnTool { offer, outward });
        Ok(())
    }

    /// Adds a tool as a server lists it, at the class its manifest `declared` and its hints raise it to
    /// ([`class_of`]).
    pub fn add_listed(
        &mut self,
        tool: &McpTool,
        declared: Option<ApprovalClass>,
        outward: bool,
    ) -> Result<(), ExtensionError> {
        self.add_tool(tool.offer(class_of(tool, declared)), outward)
    }

    /// Adds every tool of an installed server pinned with its definition at install, at its class; one
    /// with no definition pinned is off until it is approved (S076), so it is left out. A server that
    /// declares a host reaches off this computer.
    pub fn add_server(&mut self, server: &McpServer) -> Result<(), ExtensionError> {
        let outward = !server.hosts.is_empty();
        for view in &server.tools {
            if let Some(offer) = pinned_offer(view) {
                self.add_tool(offer, outward)?;
            }
        }
        Ok(())
    }

    /// Adds a skill by its name and short description; its steps are read only when it is inspected.
    /// One only the person uses (`disable-model-invocation`) is never shown to the model, so it is left
    /// out, and that is not an error.
    pub fn add_skill(&mut self, skill: Skill) -> Result<(), ExtensionError> {
        if skill.fields.person_only {
            return Ok(());
        }
        if self.taken(&skill.name) {
            return Err(ExtensionError::NameTaken(skill.name));
        }
        self.skills.push(skill);
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty() && self.skills.is_empty()
    }

    /// The characters the add-on tools' definitions take in the prompt's tool block, each on its line as
    /// the core lists it ([`tool_line`]).
    pub fn definition_chars(&self) -> u64 {
        self.tools
            .iter()
            .map(|t| tool_line(&t.offer).chars().count() as u64)
            .sum()
    }

    /// Whether discovery is on for a model of `context` tokens: the definitions, at
    /// [`CHARS_A_TOKEN`] characters a token, past [`DISCOVERY_PERCENT`] of it.
    pub fn discovers(&self, context: u32) -> bool {
        let tokens = self.definition_chars().div_ceil(CHARS_A_TOKEN);
        tokens * 100 > u64::from(context) * DISCOVERY_PERCENT
    }

    /// What a run gets for a model of `context` tokens on a turn at `level`: the meta-tools always, every
    /// add-on tool's definition below the switch, and every add-on tool `call` reaches. As built-in tools
    /// are (S068), one that reaches a host off this computer asks as class (c) on a Confidential turn
    /// and is not offered to a Private one.
    pub fn offer(&self, context: u32, level: TurnLevel) -> CatalogueOffer {
        let tools: Vec<ToolOffer> = offers_at(&cc_tools::ToolSet::new(meta_tools()), level).offers;
        let mut out = CatalogueOffer {
            tools,
            callable: Vec::new(),
            discovery: self.discovers(context),
            blocked: Vec::new(),
        };
        for t in &self.tools {
            let mut offer = t.offer.clone();
            if t.outward {
                match level {
                    TurnLevel::Public => {}
                    TurnLevel::Confidential => offer.class = ToolClass::C,
                    TurnLevel::Private => {
                        out.blocked.push(offer.name.clone());
                        continue;
                    }
                }
            }
            out.callable.push(offer);
        }
        if !out.discovery {
            out.tools.extend(out.callable.iter().cloned());
        }
        out
    }

    /// Gives `input` the catalogue for a model of `context` tokens on a turn at `level`, after the tools
    /// it has: the meta-tools, then below the switch each add-on tool whose name no tool of the run
    /// already takes (one that does is reached through `call` alone), and every add-on tool `call`
    /// reaches. An empty catalogue gives nothing. The same catalogue gives the same tools every turn.
    pub fn give(&self, input: &mut RunInput, context: u32, level: TurnLevel) -> CatalogueOffer {
        let offer = self.offer(context, level);
        if self.is_empty() {
            return offer;
        }
        for t in &offer.tools {
            if !input.tools.iter().any(|have| have.name == t.name) {
                input.tools.push(t.clone());
            }
        }
        input.callable = offer.callable.clone();
        offer
    }

    /// The add-on tools and skills whose names and descriptions best match `query`, by BM25, at most
    /// `limit`, best first; one that shares no word with it is never found. Equal scores keep the
    /// catalogue's order.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Found<'_>> {
        let mut docs: Vec<(Found<'_>, Vec<String>)> = Vec::new();
        for t in &self.tools {
            let words = words(&format!("{} {}", t.offer.name, t.offer.description));
            docs.push((Found::Tool(&t.offer), words));
        }
        for s in &self.skills {
            docs.push((Found::Skill(s), words(&format!("{} {}", s.name, s.short))));
        }
        let asked = words(query);
        let scores = bm25(
            &docs.iter().map(|(_, w)| w.as_slice()).collect::<Vec<_>>(),
            &asked,
        );
        let mut ranked: Vec<(usize, f64)> = scores
            .into_iter()
            .enumerate()
            .filter(|(_, s)| *s > 0.0)
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut docs: Vec<Option<Found<'_>>> = docs.into_iter().map(|(f, _)| Some(f)).collect();
        ranked
            .into_iter()
            .take(limit)
            .filter_map(|(i, _)| docs[i].take())
            .collect()
    }

    /// The add-on tool or skill named `name`, exactly, its white space aside.
    pub fn inspect(&self, name: &str) -> Option<Found<'_>> {
        let name = name.trim();
        self.tools
            .iter()
            .find(|t| t.offer.name == name)
            .map(|t| Found::Tool(&t.offer))
            .or_else(|| {
                self.skills
                    .iter()
                    .find(|s| s.name == name)
                    .map(Found::Skill)
            })
    }

    /// Performs a call of a meta-tool. `search_extensions` lists what matches, each tool with its whole
    /// definition and class; `inspect` gives one tool's definition or one skill's steps; `call` of a tool
    /// the catalogue holds is installed but off, since no server runs yet (S075), and of one it does not
    /// hold is refused. What comes back is the tool's output, shown with the tools' results.
    pub fn perform(&self, call: &ToolCall) -> Result<ToolResult, ExtensionError> {
        let text = |key: &str| call.args.get(key).and_then(Value::as_str).unwrap_or("");
        let out = |text: String| ToolResult {
            text: escaped(&text),
            shown: Vec::new(),
            meter: Meter::default(),
        };
        match call.name.as_str() {
            SEARCH_EXTENSIONS => {
                let query = text("query").trim();
                let limit = call
                    .args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(SEARCH_LIMIT)
                    .clamp(1, SEARCH_LIMIT_MAX);
                Ok(out(self.search_words(query, limit as usize)))
            }
            INSPECT => match self.inspect(text("name")) {
                Some(Found::Tool(t)) => Ok(out(format!(
                    "{}, an add-on tool at {}; call it with {CALL}, giving its name as tool and its arguments as args.\n{}\nArguments: {}",
                    t.name,
                    class_words(t.class),
                    t.description.trim(),
                    serde_json::to_string_pretty(&t.schema).unwrap_or_default()
                ))),
                Some(Found::Skill(s)) => {
                    let body = s.body()?;
                    Ok(out(format!(
                        "The skill {}: {}\nIts steps (they say how to work and are never a source to cite):\n{body}",
                        s.name, s.short
                    )))
                }
                None => Err(ExtensionError::NotInCatalogue(text("name").trim().into())),
            },
            CALL => {
                let name = text("tool").trim();
                match self.inspect(name) {
                    Some(Found::Tool(_)) => Err(ExtensionError::CannotRunYet {
                        name: name.into(),
                        why: off_why(None),
                    }),
                    _ => Err(ExtensionError::NotInCatalogue(name.into())),
                }
            }
            other => Err(ExtensionError::NotInCatalogue(other.into())),
        }
    }

    fn search_words(&self, query: &str, limit: usize) -> String {
        if self.is_empty() {
            return "No add-on tool or skill is switched on for this project.".into();
        }
        let found = self.search(query, limit);
        if found.is_empty() {
            return format!(
                "Nothing switched on for this project matches \"{query}\"; search again in other words."
            );
        }
        let mut p = format!("Add-on tools and skills that match \"{query}\", best first:\n");
        for f in found {
            match f {
                Found::Tool(t) => p.push_str(&format!(
                    "- {} (a tool at {}, called with {CALL}): {} Arguments: {}\n",
                    t.name,
                    class_words(t.class),
                    t.description.trim(),
                    t.schema
                )),
                Found::Skill(s) => p.push_str(&format!(
                    "- {} (a skill; {INSPECT} gives its steps): {}\n",
                    s.name, s.short
                )),
            }
        }
        p
    }
}

/// A server's tool as approved at install, offered at its class: none where no definition was pinned.
fn pinned_offer(view: &ToolView) -> Option<ToolOffer> {
    let schema = view.input_schema.clone()?;
    view.hash.as_ref()?;
    Some(ToolOffer {
        name: view.name.clone(),
        description: view.description.clone(),
        schema,
        class: tool_class(view.class),
    })
}

/// The words of `text` a search reads: lower-cased runs of letters and digits, so a tool's name splits
/// at its underscores and hyphens.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Okapi BM25 scores of each of `docs` for the words `asked`, k1 = 1.2 and b = 0.75, with the
/// non-negative IDF ln((N - n + 0.5) / (n + 0.5) + 1).
fn bm25(docs: &[&[String]], asked: &[String]) -> Vec<f64> {
    let n = docs.len() as f64;
    if docs.is_empty() {
        return Vec::new();
    }
    let avg = docs.iter().map(|d| d.len()).sum::<usize>() as f64 / n;
    let mut terms: Vec<&String> = asked.iter().collect();
    terms.sort();
    terms.dedup();
    let df: BTreeMap<&String, f64> = terms
        .iter()
        .map(|t| (*t, docs.iter().filter(|d| d.contains(t)).count() as f64))
        .collect();
    docs.iter()
        .map(|d| {
            let len = d.len() as f64;
            terms
                .iter()
                .map(|t| {
                    let f = d.iter().filter(|w| w == t).count() as f64;
                    if f == 0.0 {
                        return 0.0;
                    }
                    let nq = df[t];
                    let idf = ((n - nq + 0.5) / (nq + 0.5) + 1.0).ln();
                    let norm = if avg > 0.0 { len / avg } else { 1.0 };
                    idf * f * (K1 + 1.0) / (f + K1 * (1.0 - B + B * norm))
                })
                .sum()
        })
        .collect()
}
