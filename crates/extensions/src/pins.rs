//! Tool definitions pinned by hash (S076; the wiki's Product/Tools/Extensions.md, "MCP servers"): a
//! tool's description and arguments are text a model reads, so a tool that changes after the person
//! approved it is treated as changed code and stops until they look.
//!
//! - **The pin**: SHA-256 over the canonical JSON ([`cc_tools::canonical_json`], keys sorted at every
//!   depth) of a tool's name, description and input schema, which holds the descriptions nested in it
//!   ([`definition_hash`]). It is taken at install from the side file's definition of each tool, and
//!   kept, with that definition, in the install record.
//! - **The comparison**: what a server lists, on every connect and every `tools/list_changed`, is
//!   compared with the pins ([`compare`], [`McpServer::listed`]). A tool listed as approved is on; a
//!   changed one, or one never approved, is off, with the change as a diff of the fields that differ,
//!   each named by its JSON pointer, what was approved before what is listed now.
//! - **Approving a change** records the new definition and its hash in the install record, and only for
//!   the hash the person was shown ([`approve_change`]).

use crate::ExtensionError;
use crate::inspect::{Kind, ToolView};
use crate::install::{Record, write_record};
use crate::mcp::{McpServer, McpTool, listed_tools};
use cc_approvals::ApprovalClass;
use cc_tools::{ToolOffer, canonical_json};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The hash a tool's definition is pinned by: SHA-256, in hex, over the canonical JSON of its name, its
/// description (none is the empty one) and its input schema, nested descriptions and all. Its title,
/// output schema and hints are not in it: a hint can only raise a class, never lower it.
pub fn definition_hash(tool: &McpTool) -> String {
    hash_of(
        &tool.name,
        tool.description.as_deref().unwrap_or_default(),
        &tool.input_schema,
    )
}

pub(crate) fn hash_of(name: &str, description: &str, schema: &Value) -> String {
    hex::encode(Sha256::digest(
        canonical_json(&definition(name, description, schema)).as_bytes(),
    ))
}

fn definition(name: &str, description: &str, schema: &Value) -> Value {
    json!({ "name": name, "description": description, "inputSchema": schema })
}

/// Where a tool a server lists stands against what the person approved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolState {
    /// Listed as approved: on.
    Same,
    /// Listed otherwise than approved: off until the person approves the change.
    Changed,
    /// Listed, and never approved with its definition: off until the person approves it.
    New,
    /// Approved, and no longer listed: nothing to offer.
    Gone,
}

impl ToolState {
    pub fn words(self) -> &'static str {
        match self {
            ToolState::Same => "as you approved it, so it is on",
            ToolState::Changed => {
                "changed since you approved it, so it is off until you approve the change"
            }
            ToolState::New => {
                "not yet approved as the server lists it, so it is off until you approve it"
            }
            ToolState::Gone => "approved, and no longer listed by the server",
        }
    }
}

/// One tool, compared: its state, the hash of what the server lists now (for a tool no longer listed,
/// of what was approved, where it was pinned) and the change as diff lines, each `- <pointer>: <JSON>`
/// for what was approved or `+ <pointer>: <JSON>` for what is listed now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolReview {
    pub name: String,
    pub state: ToolState,
    pub hash: Option<String>,
    pub diff: Vec<String>,
}

impl ToolReview {
    /// Whether the tool may be offered: only one listed as approved.
    pub fn on(&self) -> bool {
        self.state == ToolState::Same
    }
}

/// Compares the tools a server lists with those `approved`: each listed tool in the order listed, then
/// each approved tool no longer listed.
pub fn compare(approved: &[ToolView], listed: &[McpTool]) -> Vec<ToolReview> {
    let mut out: Vec<ToolReview> = listed
        .iter()
        .map(|tool| {
            let hash = definition_hash(tool);
            let now = definition(
                &tool.name,
                tool.description.as_deref().unwrap_or_default(),
                &tool.input_schema,
            );
            let pinned = approved
                .iter()
                .find(|v| v.name == tool.name)
                .and_then(|v| Some((v.hash.as_ref()?, approved_definition(v)?)));
            let (state, diff) = match pinned {
                Some((h, _)) if *h == hash => (ToolState::Same, Vec::new()),
                Some((_, before)) => (ToolState::Changed, diff(Some(&before), Some(&now))),
                None => (ToolState::New, diff(Some(&json!({})), Some(&now))),
            };
            ToolReview {
                name: tool.name.clone(),
                state,
                hash: Some(hash),
                diff,
            }
        })
        .collect();
    for gone in approved
        .iter()
        .filter(|v| !listed.iter().any(|t| t.name == v.name))
    {
        out.push(ToolReview {
            name: gone.name.clone(),
            state: ToolState::Gone,
            hash: gone.hash.clone(),
            diff: Vec::new(),
        });
    }
    out
}

fn approved_definition(v: &ToolView) -> Option<Value> {
    Some(definition(
        &v.name,
        &v.description,
        v.input_schema.as_ref()?,
    ))
}

/// The fields that differ between `before` and `after`, each named by its JSON pointer (RFC 6901), what
/// was before first: objects compared key by key, lists item by item, anything else, and anything added
/// or removed, as a whole.
pub fn diff(before: Option<&Value>, after: Option<&Value>) -> Vec<String> {
    let mut lines = Vec::new();
    walk("", before, after, &mut lines);
    lines
}

fn walk(at: &str, before: Option<&Value>, after: Option<&Value>, lines: &mut Vec<String>) {
    let shown = |sign: char, v: &Value| {
        let at = if at.is_empty() { "/" } else { at };
        format!("{sign} {at}: {}", canonical_json(v))
    };
    match (before, after) {
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                let path = format!("{at}/{}", k.replace('~', "~0").replace('/', "~1"));
                walk(&path, a.get(k), b.get(k), lines);
            }
        }
        (Some(Value::Array(a)), Some(Value::Array(b))) => {
            for i in 0..a.len().max(b.len()) {
                walk(&format!("{at}/{i}"), a.get(i), b.get(i), lines);
            }
        }
        (Some(a), Some(b)) if a == b => {}
        (a, b) => {
            if let Some(a) = a {
                lines.push(shown('-', a));
            }
            if let Some(b) = b {
                lines.push(shown('+', b));
            }
        }
    }
}

/// What a server's list of tools comes to: each tool compared with its pin, and those that may be
/// offered, each at its class.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    pub tools: Vec<McpTool>,
    pub reviews: Vec<ToolReview>,
    /// Only the tools listed as approved.
    pub offered: Vec<ToolOffer>,
}

impl Listing {
    /// The tools that are off and wait for the person: changed, or never approved.
    pub fn waiting(&self) -> impl Iterator<Item = &ToolReview> {
        self.reviews
            .iter()
            .filter(|r| matches!(r.state, ToolState::Changed | ToolState::New))
    }
}

impl McpServer {
    /// What the core does with the server's answer to `tools/list`, on every connect and every
    /// `tools/list_changed`: the list read ([`listed_tools`], refused whole where it is not one), each
    /// tool compared with its pin, and only those listed as approved offered, each at [`Self::class`].
    pub fn listed(&self, answer: Value) -> Result<Listing, ExtensionError> {
        let tools = listed_tools(answer)?;
        let reviews = compare(&self.tools, &tools);
        let offered = tools
            .iter()
            .filter(|t| reviews.iter().any(|r| r.name == t.name && r.on()))
            .map(|t| t.offer(self.class(t)))
            .collect();
        Ok(Listing {
            tools,
            reviews,
            offered,
        })
    }
}

/// Approves the change to `tool`, as a server lists it now, for the server `record` installed: its
/// definition and its hash are recorded in the install record, where the tool keeps the class it had
/// (a tool never approved before starts at (b)). Refused unless `shown` is the hash of that definition,
/// so only what the person was shown is approved.
pub fn approve_change(
    record: &Record,
    tool: &McpTool,
    shown: &str,
) -> Result<Record, ExtensionError> {
    if record.kind != Kind::McpServer {
        return Err(ExtensionError::NotAServer(record.name.clone()));
    }
    let hash = definition_hash(tool);
    if hash != shown.trim().to_ascii_lowercase() {
        return Err(ExtensionError::ChangeNotShown {
            tool: tool.name.clone(),
            hash: shown.trim().to_string(),
        });
    }
    let mut updated = record.clone();
    let view = ToolView {
        name: tool.name.clone(),
        description: tool.description.clone().unwrap_or_default(),
        class: ApprovalClass::B,
        input_schema: Some(tool.input_schema.clone()),
        hash: Some(hash),
    };
    match updated.tools.iter_mut().find(|v| v.name == tool.name) {
        Some(v) => {
            *v = ToolView {
                class: v.class,
                ..view
            }
        }
        None => updated.tools.push(view),
    }
    write_record(&updated)?;
    Ok(updated)
}

/// Approves the change shown by the hash `shown`, to whichever tool the server lists now has that
/// definition ([`approve_change`]). Refused when no tool listed has it, so a change the person did not
/// see is never approved.
pub fn approve_listed(
    record: &Record,
    listed: &[McpTool],
    shown: &str,
) -> Result<Record, ExtensionError> {
    let want = shown.trim().to_ascii_lowercase();
    let tool = listed
        .iter()
        .find(|t| definition_hash(t) == want)
        .ok_or_else(|| ExtensionError::NoToolWithHash(shown.trim().to_string()))?;
    approve_change(record, tool, &want)
}
