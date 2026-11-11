//! An add-on read without running it: what it is, every host it can reach, its tools with their classes,
//! its scripts and its files, all shown before it is installed. Risky front matter is refused with why.

use crate::ExtensionError;
use crate::frontmatter::{self, Value};
use crate::skill::{self as skills, SkillView};
use crate::tree::{self, Tree};
use cc_approvals::ApprovalClass;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// An MCP server's manifest, at the add-on's top.
pub const MCP_MANIFEST: &str = "mcp-server.json";
/// A skill's file, at the add-on's top.
pub const SKILL_FILE: &str = "SKILL.md";

/// What an add-on is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    McpServer,
    Skill,
}

impl Kind {
    pub fn words(self) -> &'static str {
        match self {
            Kind::McpServer => "an MCP server",
            Kind::Skill => "a skill",
        }
    }
}

/// A tool an add-on offers, with when it asks: never below (b), and (c) where the add-on says it
/// destroys or cannot be undone. Where its side file gives the tool's input schema, its definition is
/// pinned by [`hash`](Self::hash) at install, and a server that later lists it otherwise has it off
/// until the person approves the change (S076).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolView {
    pub name: String,
    pub description: String,
    pub class: ApprovalClass,
    /// The JSON Schema of its arguments, as approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<serde_json::Value>,
    /// The SHA-256 of its definition as approved ([`crate::definition_hash`]): none where no input
    /// schema was given, so the tool is not yet pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

/// Everything an add-on holds, read without running any of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inspection {
    pub kind: Kind,
    pub name: String,
    pub version: Option<String>,
    pub description: String,
    /// Every host it can reach, by exact name, each to be approved.
    pub hosts: Vec<String>,
    pub tools: Vec<ToolView>,
    /// The files that can be run: the program it starts, anything executable, anything under
    /// `scripts/` or `bin/`, anything starting `#!` or named as a script.
    pub scripts: Vec<String>,
    /// Every file, by its path inside the add-on.
    pub files: Vec<String>,
    pub bytes: u64,
    /// The SHA-256 of all its files: what the person approves.
    pub content: String,
    /// Front matter keys it gives that nothing here acts on, such as tools it would be allowed without
    /// asking: every script call still asks.
    pub not_used: Vec<String>,
    /// What a skill shows beyond that: its honoured fields, its description for the catalogue or the
    /// short one offered, and what is never honoured here (S077). None for an MCP server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<SkillView>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct McpManifest {
    name: String,
    version: String,
    #[serde(default)]
    description: String,
    /// The program it starts, a file inside the add-on.
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    tools: Vec<ToolDecl>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolDecl {
    name: String,
    #[serde(default)]
    description: String,
    /// It destroys or cannot be undone: class (c). A hint may raise a class, never lower it.
    #[serde(default)]
    destructive: bool,
    /// The JSON Schema of its arguments, as the server lists it: an object's. Where it is given, the
    /// tool's definition is pinned by its hash at install (S076).
    #[serde(default, rename = "inputSchema")]
    input_schema: Option<serde_json::Value>,
}

/// The front matter keys a skill gives that are shown, beside those the loader honours.
pub(crate) const SKILL_KEYS: [&str; 5] = [
    "name",
    "description",
    "license",
    "compatibility",
    "metadata",
];

const SCRIPT_EXTENSIONS: [&str; 14] = [
    "sh", "bash", "zsh", "py", "js", "mjs", "cjs", "ts", "rb", "pl", "php", "ps1", "bat", "cmd",
];

/// Reads the add-on whose top is `root`, running nothing.
pub fn inspect(root: &Path) -> Result<Inspection, ExtensionError> {
    let tree = tree::walk(root)?;
    match (tree.has(MCP_MANIFEST), tree.has(SKILL_FILE)) {
        (true, true) => Err(ExtensionError::TwoManifests),
        (true, false) => mcp_server(root, tree),
        (false, true) => skill(root, tree),
        (false, false) => Err(ExtensionError::NoManifest),
    }
}

fn read_text(root: &Path, rel: &str) -> Result<String, ExtensionError> {
    std::fs::read_to_string(root.join(rel)).map_err(|e| ExtensionError::BadManifest {
        file: rel.into(),
        why: format!("cannot be read as text ({e})"),
    })
}

fn mcp_server(root: &Path, tree: Tree) -> Result<Inspection, ExtensionError> {
    let text = read_text(root, MCP_MANIFEST)?;
    let bad = |why: String| ExtensionError::BadManifest {
        file: MCP_MANIFEST.into(),
        why,
    };
    let raw: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| bad(format!("is not JSON ({e})")))?;
    // A risky key is named as such before the shape is checked, so the refusal says why.
    let mut keys = Vec::new();
    collect_json_keys(&raw, &mut keys);
    for (key, value) in &keys {
        if let Some(why) = risky(key, value) {
            return Err(ExtensionError::Risky {
                file: MCP_MANIFEST.into(),
                key: key.clone(),
                why,
            });
        }
    }
    let m: McpManifest = serde_json::from_value(raw)
        .map_err(|e| bad(format!("does not have the shape it needs ({e})")))?;
    check_name(&m.name, MCP_MANIFEST)?;
    let version = check_version(&m.version)?;
    let command = m.command.trim();
    if !inside(command) || !tree.has(command) {
        return Err(ExtensionError::CommandOutside(m.command.clone()));
    }
    let mut hosts = Vec::new();
    for h in &m.hosts {
        let h = check_host(h)?;
        if !hosts.contains(&h) {
            hosts.push(h);
        }
    }
    let mut tools: Vec<ToolView> = Vec::new();
    for t in m.tools {
        if t.name.trim().is_empty() {
            return Err(bad("names a tool with no name".into()));
        }
        if tools.iter().any(|x| x.name == t.name) {
            return Err(bad(format!("names the tool {} twice", t.name)));
        }
        if let Some(schema) = &t.input_schema
            && schema.get("type").and_then(serde_json::Value::as_str) != Some("object")
        {
            return Err(bad(format!(
                "describes the tool {}'s arguments as something other than an object",
                t.name
            )));
        }
        let hash = t
            .input_schema
            .as_ref()
            .map(|schema| crate::pins::hash_of(&t.name, &t.description, schema));
        tools.push(ToolView {
            class: if t.destructive {
                ApprovalClass::C
            } else {
                ApprovalClass::B
            },
            name: t.name,
            description: t.description,
            input_schema: t.input_schema,
            hash,
        });
    }
    Ok(Inspection {
        kind: Kind::McpServer,
        name: m.name,
        version: Some(version),
        description: m.description,
        hosts,
        tools,
        scripts: scripts_of(&tree, Some(command)),
        files: tree.files.iter().map(|f| f.rel.clone()).collect(),
        bytes: tree.bytes,
        content: tree.content,
        not_used: Vec::new(),
        skill: None,
    })
}

/// The program an MCP server starts, a file inside it, and its arguments, read from the manifest of the
/// server whose top is `root` once [`inspect`] has read the whole of it (S075).
pub(crate) fn mcp_launch(root: &Path) -> Result<(String, Vec<String>), ExtensionError> {
    let text = read_text(root, MCP_MANIFEST)?;
    let m: McpManifest = serde_json::from_str(&text).map_err(|e| ExtensionError::BadManifest {
        file: MCP_MANIFEST.into(),
        why: format!("does not have the shape it needs ({e})"),
    })?;
    Ok((m.command.trim().to_string(), m.args))
}

fn collect_json_keys(v: &serde_json::Value, out: &mut Vec<(String, String)>) {
    match v {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let words = match v {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                out.push((k.clone(), words));
                collect_json_keys(v, out);
            }
        }
        serde_json::Value::Array(items) => items.iter().for_each(|i| collect_json_keys(i, out)),
        _ => {}
    }
}

fn skill(root: &Path, tree: Tree) -> Result<Inspection, ExtensionError> {
    let text = read_text(root, SKILL_FILE)?;
    let bad = |why: String| ExtensionError::BadManifest {
        file: SKILL_FILE.into(),
        why,
    };
    // Every key is checked before any value is read, so a risky one is refused as such even where the
    // reader could not read its value.
    let (keys, _) = frontmatter::keys_and_lines(&text).map_err(bad)?;
    for (key, value) in &keys {
        if let Some(why) = risky(key, value) {
            return Err(ExtensionError::Risky {
                file: SKILL_FILE.into(),
                key: key.clone(),
                why,
            });
        }
    }
    let fm = frontmatter::read(&text).map_err(bad)?;
    let name = fm
        .get("name")
        .and_then(Value::text)
        .ok_or_else(|| bad("has no name in its front matter".into()))?
        .to_string();
    check_name(&name, SKILL_FILE)?;
    let description = fm
        .get("description")
        .and_then(Value::text)
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .ok_or_else(|| bad("has no description in its front matter".into()))?
        .to_string();
    if description.chars().count() > skills::DESCRIPTION_CHARS {
        return Err(bad(format!(
            "has a description longer than {} characters",
            skills::DESCRIPTION_CHARS
        )));
    }
    let version = match fm.get("metadata") {
        Some(Value::Map(m)) => m
            .iter()
            .find(|(k, _)| k == "version")
            .map(|(_, v)| check_version(v))
            .transpose()?,
        _ => None,
    };
    let not_used = fm
        .fields
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !SKILL_KEYS.contains(&k.as_str()) && !skills::HONOURED.contains(&k.as_str()))
        .collect();
    let files: Vec<String> = tree.files.iter().map(|f| f.rel.clone()).collect();
    let view = skills::view(&fm, &text, &description, &files).map_err(bad)?;
    let scripts = scripts_of(&tree, None);
    Ok(Inspection {
        kind: Kind::Skill,
        name,
        version,
        description,
        hosts: Vec::new(),
        // Each script is a tool at class (b), off until it can run in the add-on sandbox (S077).
        tools: skills::script_tools(&scripts),
        scripts,
        files,
        bytes: tree.bytes,
        content: tree.content,
        not_used,
        skill: Some(view),
    })
}

/// Why a key asks for something no add-on is given, or nothing.
pub(crate) fn risky(key: &str, value: &str) -> Option<String> {
    let k = key.to_ascii_lowercase().replace('_', "-");
    let v = value.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
    if k == "hooks" || k.ends_with("-hooks") {
        return Some(
            "hooks run commands on their own, outside the steps you approve, so no add-on has them"
                .into(),
        );
    }
    if k.contains("sandbox") || k.starts_with("dangerously") || k == "unsandboxed" {
        return Some(
            "add-ons always run in the sandbox, and nothing an add-on says turns it off".into(),
        );
    }
    if k.contains("permission") || k == "auto-approve" || k == "always-allow" {
        return Some(
            "every call an add-on makes asks as its class says, and nothing an add-on says changes that".into(),
        );
    }
    if v.contains("bypasspermissions")
        || v.contains("danger-full-access")
        || v.contains("dangerously-skip-permissions")
        || v.contains("no-sandbox")
    {
        return Some("it asks to run with no sandbox or with approvals switched off".into());
    }
    None
}

/// A name is the folder it installs into: lower case letters, digits and single hyphens, at most 64.
pub(crate) fn check_name(name: &str, file: &str) -> Result<(), ExtensionError> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--");
    if ok {
        Ok(())
    } else {
        Err(ExtensionError::BadManifest {
            file: file.into(),
            why: format!(
                "names it {name:?}; a name is lower-case letters, digits and single hyphens, at most 64"
            ),
        })
    }
}

pub(crate) fn check_version(version: &str) -> Result<String, ExtensionError> {
    let v = version.trim();
    if v.is_empty() || v.len() > 64 || v.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(ExtensionError::BadManifest {
            file: "its manifest".into(),
            why: format!("gives a version {version:?} that cannot be shown"),
        });
    }
    Ok(v.to_string())
}

/// A host is named exactly: a name, with a port if it is not the usual one. No wildcard, no scheme, no
/// path.
fn check_host(host: &str) -> Result<String, ExtensionError> {
    let given = host.trim().to_ascii_lowercase();
    let refuse = |why: &str| ExtensionError::BadHost {
        host: host.to_string(),
        why: why.to_string(),
    };
    if given.contains('*') {
        return Err(refuse("is a wildcard, and each host is approved by name"));
    }
    if given.contains("://") || given.contains('/') {
        return Err(refuse("is an address, not a host's name"));
    }
    let (name, port) = match given.rsplit_once(':') {
        Some((n, p)) => {
            if p.parse::<u16>().ok().filter(|p| *p > 0).is_none() {
                return Err(refuse("has a port that is not a number from 1 to 65535"));
            }
            (n, Some(p))
        }
        None => (given.as_str(), None),
    };
    let label_ok = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    if name.is_empty() || name.len() > 253 || !name.split('.').all(label_ok) {
        return Err(refuse("is not a host's name"));
    }
    Ok(match port {
        Some(p) => format!("{name}:{p}"),
        None => name.to_string(),
    })
}

/// A path inside the add-on: relative, with no `..`, and not a drive.
fn inside(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with(['/', '\\'])
        && !rel.contains(':')
        && !rel.contains('\\')
        && rel
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

pub(crate) fn scripts_of(tree: &Tree, command: Option<&str>) -> Vec<String> {
    tree.files
        .iter()
        .filter(|f| {
            let ext = f.rel.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
            Some(f.rel.as_str()) == command
                || f.executable
                || f.shebang
                || f.rel.starts_with("scripts/")
                || f.rel.starts_with("bin/")
                || ext.is_some_and(|e| SCRIPT_EXTENSIONS.contains(&e.as_str()))
        })
        .map(|f| f.rel.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_named_exactly() {
        assert_eq!(check_host("API.Example.org").unwrap(), "api.example.org");
        assert_eq!(check_host("example.org:8443").unwrap(), "example.org:8443");
        for (h, says) in [
            ("*.example.org", "wildcard"),
            ("https://example.org", "address"),
            ("example.org/path", "address"),
            ("example.org:0", "port"),
            ("exa mple.org", "not a host"),
            ("-bad.org", "not a host"),
            ("", "not a host"),
        ] {
            match check_host(h) {
                Err(ExtensionError::BadHost { why, .. }) => {
                    assert!(why.contains(says), "{h}: {why}")
                }
                other => panic!("{h} was taken: {other:?}"),
            }
        }
    }

    #[test]
    fn a_path_inside_the_add_on_has_no_way_out() {
        assert!(inside("bin/server"));
        for p in [
            "/bin/sh",
            "../server",
            "bin/../../x",
            "C:\\x",
            "bin\\x",
            "./x",
            "",
        ] {
            assert!(!inside(p), "{p}");
        }
    }

    #[test]
    fn risky_keys_and_values_are_named() {
        for (k, v) in [
            ("hooks", ""),
            ("sandbox", "off"),
            ("no-sandbox", "true"),
            ("dangerously_skip_sandbox", "true"),
            ("permission-mode", "bypassPermissions"),
            ("mode", "danger-full-access"),
        ] {
            assert!(risky(k, v).is_some(), "{k}: {v}");
        }
        for (k, v) in [
            ("name", "tidy"),
            ("license", "MIT"),
            ("allowed-tools", "Read"),
        ] {
            assert!(risky(k, v).is_none(), "{k}: {v}");
        }
    }
}
