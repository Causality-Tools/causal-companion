//! MCP servers (S075; the wiki's Product/Tools/Extensions.md, "MCP servers"): what a server lists as its
//! tools and what a call of one returns, read in our own types, never trusted.
//!
//! - **A tool's class**: at least (b), whatever it says. The class its manifest declared when it was
//!   installed stands, and a server's own annotations may raise it, never lower it: `destructiveHint`
//!   raises it to (c), and `readOnlyHint`, `idempotentHint` or `openWorldHint` change nothing
//!   ([`class_of`]).
//! - **A result**: refused when it does not have the shape a tool's result has; its text kept, every item
//!   that is not text named in a line of its own and left out, the whole capped as a command's output
//!   is, the first and last 200 lines kept ([`cc_tools::cap_output`]), and handed back as a tool's
//!   output, which the core triages for instructions addressed to an AI before a model reads it, as it
//!   does every tool's (S081, ADR 0054) ([`validate_result`]).
//! - **A server**: started only under the add-on policy of cc-sandbox, reaching its declared hosts
//!   through the gateway's proxy with a credential of its own. Neither the stdio client (`rmcp`) nor
//!   the proxy's credential per add-on is built yet, so an installed server is installed but off, and
//!   says why ([`McpServer::start`]).

use crate::ExtensionError;
use crate::inspect::{Kind, ToolView, inspect, mcp_launch};
use crate::install::Record;
use cc_approvals::ApprovalClass;
use cc_sandbox::{Policy, Sandbox};
use cc_tools::{Meter, ToolClass, ToolOffer, ToolResult, cap_output};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// A tool as a server lists it in its answer to `tools/list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTool {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The JSON Schema of its arguments: an object's.
    pub input_schema: Value,
    /// The JSON Schema of what it returns as structured content, when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Annotations>,
}

/// What a server says of its own tool. Hints only: none is trusted to lower a class.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Annotations {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_hint: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destructive_hint: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotent_hint: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_world_hint: Option<bool>,
}

/// When a call of `tool` asks: at least (b); the class its manifest `declared` at install where it named
/// it; (c) where the server says it destroys (`destructiveHint: true`). A hint raises a class, never
/// lowers it: a read-only, idempotent or closed-world hint leaves it where it was.
pub fn class_of(tool: &McpTool, declared: Option<ApprovalClass>) -> ApprovalClass {
    let mut class = ApprovalClass::B.at_least(declared.unwrap_or(ApprovalClass::B));
    let destroys = tool
        .annotations
        .as_ref()
        .and_then(|a| a.destructive_hint)
        .unwrap_or(false);
    if destroys {
        class = class.at_least(ApprovalClass::C);
    }
    class
}

impl McpTool {
    /// The tool as the core offers it to a model, asking as `class`.
    pub fn offer(&self, class: ApprovalClass) -> ToolOffer {
        ToolOffer {
            name: self.name.clone(),
            description: self.description.clone().unwrap_or_default(),
            schema: self.input_schema.clone(),
            class: match class {
                ApprovalClass::A => ToolClass::A,
                ApprovalClass::B => ToolClass::B,
                ApprovalClass::C => ToolClass::C,
            },
        }
    }
}

/// The tools a server listed, from its answer to `tools/list`: refused whole when it is not a list of
/// tools, one has no name or names one twice, or one's arguments are not an object's schema.
pub fn listed_tools(answer: Value) -> Result<Vec<McpTool>, ExtensionError> {
    let bad = |why: String| ExtensionError::BadToolList { why };
    let items = match answer {
        Value::Object(mut map) => match map.remove("tools") {
            Some(Value::Array(items)) => items,
            _ => return Err(bad("it has no list of tools".into())),
        },
        _ => return Err(bad("it is not an object".into())),
    };
    let mut tools: Vec<McpTool> = Vec::new();
    for (i, item) in items.into_iter().enumerate() {
        let tool: McpTool = serde_json::from_value(item).map_err(|e| {
            bad(format!(
                "its tool {} does not have a tool's shape ({e})",
                i + 1
            ))
        })?;
        if tool.name.trim().is_empty() {
            return Err(bad(format!("its tool {} has no name", i + 1)));
        }
        if tools.iter().any(|t| t.name == tool.name) {
            return Err(bad(format!("it names the tool {} twice", tool.name)));
        }
        if tool.input_schema.get("type").and_then(Value::as_str) != Some("object") {
            return Err(bad(format!(
                "the tool {}'s arguments are not described as an object",
                tool.name
            )));
        }
        tools.push(tool);
    }
    Ok(tools)
}

/// What a call of `tool` returned, as a model may read it: refused when it does not have a result's
/// shape; each text item kept, each other item named on a line of its own and left out, a resource
/// given as text kept under its address, structured content kept as JSON only where no item is text;
/// the whole capped to its first and last 200 lines, no line over 2,000 characters, and its braces
/// doubled so none is read as a handle. A result the server marks as an error comes back as
/// [`ExtensionError::ToolFailed`] with its text, capped the same way. Either way the core triages the
/// text before a model reads it.
pub fn validate_result(tool: &McpTool, result: Value) -> Result<ToolResult, ExtensionError> {
    let name = tool.name.as_str();
    let bad = |why: String| ExtensionError::BadResult {
        tool: name.to_string(),
        why,
    };
    let Value::Object(map) = result else {
        return Err(bad("is not an object".into()));
    };
    let is_error = match map.get("isError") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(bad(
                "says whether it failed in something other than true or false".into(),
            ));
        }
    };
    let structured = match map.get("structuredContent") {
        None | Some(Value::Null) => None,
        Some(v @ Value::Object(_)) => Some(v),
        Some(_) => return Err(bad("has structured content that is not an object".into())),
    };
    let content = match map.get("content") {
        Some(Value::Array(items)) => items.as_slice(),
        None if structured.is_some() => &[],
        None => return Err(bad("has no content".into())),
        Some(_) => return Err(bad("has content that is not a list".into())),
    };
    if tool.output_schema.is_some() && structured.is_none() && !is_error {
        return Err(bad(
            "lacks the structured content its tool says it returns".into()
        ));
    }
    let mut lines: Vec<String> = Vec::new();
    let mut texts = 0;
    for (i, item) in content.iter().enumerate() {
        let n = i + 1;
        let field = |key: &str| item.get(key).and_then(Value::as_str);
        let kind = field("type").ok_or_else(|| bad(format!("has an item {n} of no kind")))?;
        let need = |key: &str| {
            field(key).ok_or_else(|| bad(format!("has a {kind} item {n} with no {key}")))
        };
        match kind {
            "text" => {
                lines.push(need("text")?.to_string());
                texts += 1;
            }
            "image" | "audio" => {
                need("data")?;
                let what = if kind == "image" {
                    "a picture"
                } else {
                    "a sound recording"
                };
                lines.push(format!(
                    "[{name} returned {what} ({}), which is not passed on]",
                    need("mimeType")?
                ));
            }
            "resource_link" => {
                let uri = need("uri")?;
                lines.push(match field("name") {
                    Some(label) if !label.is_empty() => {
                        format!("[{name} named a resource, {label}, at {uri}]")
                    }
                    _ => format!("[{name} named a resource at {uri}]"),
                });
            }
            "resource" => {
                let res = item
                    .get("resource")
                    .filter(|r| r.is_object())
                    .ok_or_else(|| bad(format!("has a resource item {n} with no resource")))?;
                let rfield = |key: &str| res.get(key).and_then(Value::as_str);
                let uri = rfield("uri")
                    .ok_or_else(|| bad(format!("has a resource item {n} with no address")))?;
                match (rfield("text"), rfield("blob")) {
                    (Some(text), _) => {
                        lines.push(format!("[{name} returned the resource at {uri}:]"));
                        lines.push(text.to_string());
                        texts += 1;
                    }
                    (None, Some(_)) => lines.push(format!(
                        "[{name} returned the resource at {uri} as bytes, which are not passed on]"
                    )),
                    (None, None) => {
                        return Err(bad(format!(
                            "has a resource item {n} with neither text nor bytes"
                        )));
                    }
                }
            }
            other => lines.push(format!(
                "[{name} returned an item of a kind not read here ({other}), which is not passed on]"
            )),
        }
    }
    if texts == 0
        && let Some(s) = structured
    {
        lines.push(s.to_string());
    }
    let (capped, _) = cap_output(&lines.join("\n"));
    let text = capped.replace('{', "{{").replace('}', "}}");
    if is_error {
        return Err(ExtensionError::ToolFailed {
            tool: name.to_string(),
            message: if capped.trim().is_empty() {
                "it gave no reason".into()
            } else {
                capped
            },
        });
    }
    Ok(ToolResult {
        text,
        shown: Vec::new(),
        meter: Meter::default(),
    })
}

/// A server cannot be started this way yet; there is nothing to hold while one runs.
#[derive(Debug)]
pub enum Running {}

/// An installed MCP server, as it would be started: its folder, the program inside it and its
/// arguments, the hosts it was approved to reach and the tools its manifest declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    pub name: String,
    pub folder: PathBuf,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub hosts: Vec<String>,
    pub tools: Vec<ToolView>,
}

impl McpServer {
    /// The server `record` installed, its folder read again: refused when the record is not a
    /// server's, or what the folder holds is no longer what was approved.
    pub fn of(record: &Record) -> Result<Self, ExtensionError> {
        if record.kind != Kind::McpServer {
            return Err(ExtensionError::NotAServer(record.name.clone()));
        }
        let now = inspect(&record.folder)?;
        if now.content != record.content {
            return Err(ExtensionError::NotApproved);
        }
        let (command, args) = mcp_launch(&record.folder)?;
        Ok(Self {
            name: record.name.clone(),
            program: record.folder.join(command),
            folder: record.folder.clone(),
            args,
            hosts: record.hosts.clone(),
            tools: record.tools.clone(),
        })
    }

    /// The policy it runs under: the add-on's, reading its own folder and its scratch folder, writing
    /// only that, and reaching only the gateway's proxy on `proxy`.
    pub fn policy(&self, proxy: Option<u16>) -> Policy {
        Policy::AddOn {
            code: vec![self.folder.clone()],
            proxy,
        }
    }

    /// When a call of `tool`, as the server lists it, asks: [`class_of`] with the class its manifest
    /// declared for it, if it named it.
    pub fn class(&self, tool: &McpTool) -> ApprovalClass {
        let declared = self
            .tools
            .iter()
            .find(|t| t.name == tool.name)
            .map(|t| t.class);
        class_of(tool, declared)
    }

    /// Starts the server in `sandbox` under its policy. Its policy runs only inside the sandbox, so
    /// where that fails its self-check the server is off and says why; where it holds, the server is
    /// still off, since a server's stdio client and its credential at the gateway's proxy are not
    /// built: it is installed but off, and nothing it holds has run.
    pub fn start(&self, sandbox: &Sandbox) -> Result<Running, ExtensionError> {
        let policy = self.policy(None);
        let held = if policy.needs_sandbox() {
            sandbox.self_check().err()
        } else {
            None
        };
        Err(ExtensionError::CannotRunYet {
            name: self.name.clone(),
            why: off_why(held),
        })
    }
}

/// Why a server is off, given why the sandbox fails its self-check, if it does.
pub(crate) fn off_why(sandbox_fails: Option<String>) -> String {
    match sandbox_fails {
        Some(why) => {
            format!("its server runs only in the add-on sandbox, which does not hold here ({why})")
        }
        None => {
            "its server runs only in the add-on sandbox, reaching its hosts through the gateway's \
                 proxy with a credential of its own, and the app cannot start a server that way yet"
                .into()
        }
    }
}
