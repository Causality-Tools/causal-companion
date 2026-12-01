//! The built-in tools, each with its schema and approval class.
//!
//! This is the contract the tools are written against: a tool's [`ToolSpec`], the [`ToolCall`] the core
//! asks for, and the [`ToolResult`] it hands back, which is the core's [`cc_core::ToolOutput`]: compact
//! text naming each thing it showed as `{n}`, and the keys of what it showed, which the core turns into
//! handles and enters in the ledger. A [`ToolSet`] is a run's closed set: an unknown tool or a bad
//! argument earns a one-line correction, never an effect.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Harness/Agent-Loop.md
//! ("Tools").

mod command;
mod files;
mod meta;
mod read;
mod schema;
mod web;

pub use read::{
    EVERY_MATCH_MOST, Meaning, READ_TOOLS, dispatch, dispatch_across, dispatch_every,
    dispatch_ordered, dispatch_with, document_shown, name_asked, ordered, read_tool_set,
    read_tools,
};

pub use command::{
    COMMAND_OUTPUT_BYTES, COMMAND_SECONDS, COMMAND_WORD_MAX, COMMAND_WORDS_MAX, CommandRan,
    DEVELOPER_TOOLS, DOUBT_LINE, Destructive, Harm, OUTPUT_LINE_MAX, OUTPUT_LINES, PROGRAM_FOLDERS,
    PlannedCommand, READ_ONLY_SECONDS, RUN_COMMAND, TAIL_LINES, cap_output, command_class,
    command_tools, destructive, destructive_command, doubted_commands, plan_command,
    read_only_command, read_only_commands, run_command_tool,
};

pub use files::{
    CHANGE_FILE, Confined, DIFF_LINES_MAX, Does, FILE_BYTES_MAX, FILE_CONTENT_MAX, FILE_PATH_MAX,
    NEITHER_TEXT_NOR_DELETION, NOT_A_TEXT_FILE, PlannedWrite, READ_FILE, STATE_CHANGES,
    STATED_CHANGES_MAX, StatedChange, WRITE_FILE, change_file_tool, confined, content_hash,
    file_mode, file_tools, plan_change, plan_file_write, plan_write, put_file, read_file,
    read_file_tool, state_changes_tool, stated_changes, stated_result, unified_diff,
    write_file_tool, writes_a_file,
};

pub use meta::{
    CALL, INSPECT, SEARCH_EXTENSIONS, SEARCH_LIMIT, SEARCH_LIMIT_MAX, call_tool, inspect_tool,
    meta_tools, search_extensions_tool,
};

pub use web::{
    ADDRESS_MAX, QUERY_MAX, READ_PAGE, SEARCH_ENGINES, WEB_SEARCH, page_address, page_asked,
    read_page_tool, search_query, web_search_tool, web_tools, with_tools, with_web_tools,
};

use cc_catalogue::{Catalogued, Entry};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub use cc_approvals::{ApprovalClass, CallHash, TurnLevel};
pub use cc_core::{
    EffectId, HandleKind, Meter, Shown, ToolClass, ToolOffer, ToolOutput as ToolResult,
};

/// Outputs are laid out compactly, this many lines a page.
pub const PAGE_LINES: usize = 20;

/// A tool: its name, the JSON Schema of its arguments and its approval class, fixed in code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub schema: Value,
    pub class: ApprovalClass,
    /// It carries the run's text off this computer (a web search, a fetch, a message sent): the turn's
    /// level decides whether it asks or is offered at all (S068).
    #[serde(default)]
    pub outward: bool,
}

/// The tools a turn at `level` is offered, and those held back: an outward tool keeps its class from a
/// Public turn, asks as class (c), with its exact text in the native dialog, from a Confidential one, and
/// from a Private one is not offered at all (S068).
#[derive(Debug, Clone, PartialEq)]
pub struct Offered {
    pub offers: Vec<ToolOffer>,
    /// The outward tools a Private turn is not offered, by name.
    pub blocked: Vec<String>,
}

impl Offered {
    /// The block, in the person's words, when tools were held back.
    pub fn blocked_words(&self) -> Option<String> {
        match self.blocked.as_slice() {
            [] => None,
            [one] => Some(format!(
                "Nothing left this computer: {one} was not offered, because this question reads Private material."
            )),
            many => Some(format!(
                "Nothing left this computer: {} were not offered, because this question reads Private material.",
                many.join(", ")
            )),
        }
    }
}

/// The tools of `set` that change something rather than look it up (S238): those that ask and carry
/// nothing off this computer, such as a file written, a command run or an add-on called. A web search
/// or a page read asks too, but only looks. The core runs every other tool as a lookup.
pub fn acting(set: &ToolSet) -> Vec<String> {
    set.specs()
        .iter()
        .filter(|s| s.class != ApprovalClass::A && !s.outward)
        .map(|s| s.name.clone())
        .collect()
}

/// The tools of `set` as a turn at `level` is offered them ([`Offered`]).
pub fn offers_at(set: &ToolSet, level: TurnLevel) -> Offered {
    let mut out = Offered {
        offers: Vec::new(),
        blocked: Vec::new(),
    };
    for spec in set.specs() {
        let mut offer = ToolOffer::from(spec);
        if spec.outward {
            match level {
                TurnLevel::Public => {}
                TurnLevel::Confidential => offer.class = ToolClass::C,
                TurnLevel::Private => {
                    out.blocked.push(spec.name.clone());
                    continue;
                }
            }
        }
        out.offers.push(offer);
    }
    out
}

impl From<&ToolSpec> for ToolOffer {
    /// The tool as the core offers it to a model: its description lifted from the schema's top-level
    /// `description`, the schema without it, and its class.
    fn from(spec: &ToolSpec) -> Self {
        let mut schema = spec.schema.clone();
        let description = schema
            .as_object_mut()
            .and_then(|o| o.remove("description"))
            .and_then(|d| d.as_str().map(str::to_string))
            .unwrap_or_default();
        ToolOffer {
            name: spec.name.clone(),
            description,
            schema,
            class: match spec.class {
                ApprovalClass::A => ToolClass::A,
                ApprovalClass::B => ToolClass::B,
                ApprovalClass::C => ToolClass::C,
            },
        }
    }
}

/// The tools of a run's set as the core offers them, in the set's order.
pub fn offers(set: &ToolSet) -> Vec<ToolOffer> {
    set.specs().iter().map(ToolOffer::from).collect()
}

/// One call the core asked for, with arguments that use handles, never keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: EffectId,
    pub name: String,
    pub args: Value,
}

impl ToolCall {
    /// The hash an approval binds to: SHA-256 over the name and the arguments in canonical JSON (keys
    /// sorted at every depth), so the same call always hashes the same and any change does not.
    pub fn hash(&self) -> CallHash {
        let text = canonical_json(&self.args);
        let mut h = Sha256::new();
        h.update(self.name.as_bytes());
        h.update([0]);
        h.update(text.as_bytes());
        CallHash::from_digest(h.finalize().into())
    }

    /// Who or what receives this call, as the native dialog names it (S067): the first argument of
    /// [`RECEIVER_ARGS`] it carries, as given (a list joined), or, when it names none, whatever the tool
    /// reaches, said as such. Never guessed beyond what the call says.
    pub fn receiver(&self) -> String {
        RECEIVER_ARGS
            .iter()
            .find_map(|a| named(self.args.get(*a)?))
            .unwrap_or_else(|| {
                format!(
                    "whatever {} reaches (the call names no receiver)",
                    self.name
                )
            })
    }
}

impl ToolCall {
    /// The host the call reaches, as an unattended run's allowlist binds it (S069): the host of its `url`
    /// argument as the request reads it, or its `host` argument, lower-cased; otherwise
    /// [`cc_approvals::LOCAL_HOST`], this computer. A call whose `url` names no host that can be read is
    /// said to reach [`cc_approvals::UNREAD_HOST`], which no entry names, never this computer or its `host`.
    /// A web search reaches the engines the person switched on, [`SEARCH_ENGINES`], whatever it is given
    /// (S079).
    pub fn host(&self) -> String {
        if self.name == WEB_SEARCH {
            return SEARCH_ENGINES.to_string();
        }
        if let Some(url) = self.args.get("url") {
            return url
                .as_str()
                .and_then(url_host)
                .unwrap_or_else(|| cc_approvals::UNREAD_HOST.to_string());
        }
        self.args
            .get("host")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .unwrap_or_else(|| cc_approvals::LOCAL_HOST.to_string())
    }
}

/// The host a web address reaches, lower-cased, with its port when it is not the scheme's own: read by
/// the URL standard's parser, as the egress crate's request reads it, so an address the request would
/// send elsewhere (a `\` taken as the path's start, say) is never read as the host it seems to name.
fn url_host(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str().filter(|h| !h.is_empty())?.to_lowercase();
    Some(match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

/// The arguments that name who or what receives a call, in the order looked for: who it is sent to, the
/// place it reaches, then the file it changes (S067).
pub const RECEIVER_ARGS: &[&str] = &[
    "to",
    "recipient",
    "recipients",
    "url",
    "host",
    "address",
    "path",
    "file",
    "document",
];

/// An argument's receiver as given: a string, or a list of them joined; nothing for a blank or another kind.
fn named(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Array(items) => {
            let names: Vec<&str> = items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            (!names.is_empty()).then(|| names.join(", "))
        }
        _ => None,
    }
}

/// `v` as canonical JSON: no spaces, and an object's keys sorted at every depth, so two values that
/// differ only in the order of their keys give the same text. A number is written as serde_json writes
/// it; RFC 8785's form for numbers is not applied (`assumption`: a tool's schema holds few numbers).
/// What a call's hash is taken over, and a pinned tool's definition (S076).
pub fn canonical_json(v: &Value) -> String {
    let mut out = String::new();
    canonical(v, &mut out);
    out
}

fn canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                if let Some(inner) = map.get(k) {
                    canonical(inner, out);
                }
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolError {
    #[error("no tool called {name} in this run")]
    UnknownTool { name: String },
    #[error("bad arguments for {name}: {why}")]
    BadArguments { name: String, why: String },
    #[error("not in this project")]
    NotInProject,
    #[error("{name} could not run: {}", entry.message)]
    Failed { name: String, entry: Entry },
}

impl ToolError {
    /// A failure of the store or a crate under a tool, kept in that crate's catalogue words.
    pub(crate) fn failed(name: &str, e: &impl Catalogued) -> Self {
        ToolError::Failed {
            name: name.to_string(),
            entry: e.entry(),
        }
    }
}

impl ToolError {
    /// The one-line correction the model is given in place of an effect.
    pub fn correction(&self) -> String {
        match self {
            ToolError::UnknownTool { name } => {
                format!("There is no tool called {name}; use one from the list you were given.")
            }
            ToolError::BadArguments { name, why } => format!("{name}: {why}."),
            ToolError::NotInProject => "Not in this project.".to_string(),
            ToolError::Failed { name, entry } => format!("{name} could not run: {}", entry.message),
        }
    }
}

impl Catalogued for ToolError {
    fn entry(&self) -> Entry {
        match self {
            ToolError::UnknownTool { name } => Entry::new(
                "tools/unknown-tool",
                format!("The agent asked for a tool that this task does not have ({name})."),
                "Nothing to do: the agent was told, and can pick another tool.",
            ),
            ToolError::BadArguments { name, why } => Entry::new(
                "tools/bad-arguments",
                format!("The agent called {name} the wrong way: {why}."),
                "Nothing to do: the agent was told, and can try again.",
            ),
            ToolError::NotInProject => Entry::new(
                "tools/not-in-project",
                "The agent asked for something that is not in this project.",
                "Nothing to do: the agent was told it is not here.",
            ),
            ToolError::Failed { entry, .. } => entry.clone(),
        }
    }
}

/// A run's closed set of tools, bound when the run starts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolSet {
    specs: Vec<ToolSpec>,
}

impl ToolSet {
    pub fn new(specs: Vec<ToolSpec>) -> Self {
        ToolSet { specs }
    }

    pub fn specs(&self) -> &[ToolSpec] {
        &self.specs
    }

    pub fn get(&self, name: &str) -> Option<&ToolSpec> {
        self.specs.iter().find(|s| s.name == name)
    }

    /// Checks a call against its tool's schema: the tool exists, the arguments are an object, every
    /// required argument is present, where the schema closes its properties nothing else is, and each
    /// argument given fits its own schema (type, length, range, choices and list items; a `null` counts
    /// as not given). This is the subset of JSON Schema the built-in tools use.
    pub fn check(&self, call: &ToolCall) -> Result<&ToolSpec, ToolError> {
        let spec = self.get(&call.name).ok_or_else(|| ToolError::UnknownTool {
            name: call.name.clone(),
        })?;
        let bad = |why: String| ToolError::BadArguments {
            name: call.name.clone(),
            why,
        };
        let args = call
            .args
            .as_object()
            .ok_or_else(|| bad("the arguments must be an object".into()))?;
        let required = spec.schema.get("required").and_then(Value::as_array);
        for name in required.into_iter().flatten().filter_map(Value::as_str) {
            if args.get(name).is_none_or(Value::is_null) {
                return Err(bad(format!("{name} is missing")));
            }
        }
        let closed = spec.schema.get("additionalProperties") == Some(&Value::Bool(false));
        let props = spec.schema.get("properties").and_then(Value::as_object);
        if closed
            && let Some(unknown) = args
                .keys()
                .find(|k| props.is_none_or(|p| !p.contains_key(*k)))
        {
            return Err(bad(format!("{unknown} is not an argument")));
        }
        if let Some(props) = props {
            for (key, value) in args {
                if let Some(sub) = props.get(key) {
                    schema::fits(key, value, sub).map_err(bad)?;
                }
            }
        }
        Ok(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn set() -> ToolSet {
        ToolSet::new(vec![ToolSpec {
            name: "neighbourhood".into(),
            schema: json!({
                "type": "object",
                "properties": { "node": { "type": "string" }, "page": { "type": "integer" } },
                "required": ["node"],
                "additionalProperties": false
            }),
            class: ApprovalClass::A,
            outward: false,
        }])
    }

    /// S068: an outward tool keeps its class from a Public turn, asks as class (c) from a Confidential one,
    /// and is not offered to a Private one, the block said; a tool that stays on this computer is offered
    /// as it is at every level.
    /// S238: the tools that change something are the files', the command's and an add-on's call; the
    /// read tools and the web's are lookups.
    #[test]
    fn the_tools_that_change_something_are_those_that_ask_and_stay_here() {
        assert!(acting(&read_tool_set()).is_empty());
        let mut more = file_tools();
        more.extend(command_tools());
        more.extend(web_tools());
        let all = with_tools(&read_tool_set(), more);
        let acts = acting(&all);
        assert!(acts.iter().any(|a| a == "run_command"), "{acts:?}");
        assert!(acts.iter().any(|a| a == "write_file"), "{acts:?}");
        assert!(
            !acts
                .iter()
                .any(|a| a == WEB_SEARCH || a == READ_PAGE || a == "resolve")
        );
    }

    #[test]
    fn an_outward_tool_asks_from_a_confidential_turn_and_is_blocked_from_a_private_one() {
        let mut specs = set().specs().to_vec();
        specs.push(ToolSpec {
            name: "web_search".into(),
            schema: json!({"type": "object", "properties": {"q": {"type": "string"}}, "required": ["q"]}),
            class: ApprovalClass::B,
            outward: true,
        });
        let both = ToolSet::new(specs);
        let class_of =
            |o: &Offered, name: &str| o.offers.iter().find(|t| t.name == name).map(|t| t.class);
        let public = offers_at(&both, TurnLevel::Public);
        assert_eq!(class_of(&public, "web_search"), Some(ToolClass::B));
        assert_eq!(public.blocked_words(), None);
        let confidential = offers_at(&both, TurnLevel::Confidential);
        assert_eq!(class_of(&confidential, "web_search"), Some(ToolClass::C));
        assert_eq!(class_of(&confidential, "neighbourhood"), Some(ToolClass::A));
        let private = offers_at(&both, TurnLevel::Private);
        assert_eq!(class_of(&private, "web_search"), None);
        assert_eq!(class_of(&private, "neighbourhood"), Some(ToolClass::A));
        assert_eq!(
            private.blocked_words().as_deref(),
            Some(
                "Nothing left this computer: web_search was not offered, because this question reads Private material."
            )
        );
    }

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall {
            id: EffectId(1),
            name: name.into(),
            args,
        }
    }

    /// S069: the host a call reaches, as an allowlist binds it: its address's host, or its `host`, or this
    /// computer.
    #[test]
    fn a_calls_host_is_the_one_its_arguments_name_or_this_computer() {
        assert_eq!(
            call(
                "fetch_page",
                json!({"url": "https://User:pw@Docs.Example.org:8443/a?b#c"})
            )
            .host(),
            "docs.example.org:8443"
        );
        assert_eq!(
            call("ping", json!({"host": "Search.Example.org"})).host(),
            "search.example.org"
        );
        assert_eq!(
            call("write_note", json!({"file": "notes.md"})).host(),
            "local"
        );
        assert_eq!(
            call("fetch_page", json!({"url": "https://docs.example.org/x"})).host(),
            "docs.example.org",
            "the scheme's own port is not named"
        );
    }

    /// S069: the host is read as the request reads the address, so one that seems to name a listed host
    /// but goes elsewhere is never taken for it; an address with no host that can be read reaches no
    /// entry's host, never this computer or the call's `host`.
    #[test]
    fn an_address_that_goes_elsewhere_is_read_as_where_it_goes() {
        let host = |url: &str| call("fetch_page", json!({"url": url})).host();
        // A backslash starts the path of a web address, so the request goes to evil.example.
        assert_eq!(
            host("https://evil.example\\@docs.example.org/x"),
            "evil.example"
        );
        assert_eq!(host("https:///evil.example/x"), "evil.example");
        assert_eq!(
            host("https://docs.example.org@evil.example/"),
            "evil.example"
        );
        assert_eq!(host("HTTPS://[::1]:8080/"), "[::1]:8080");
        for unread in [
            " ",
            "docs.example.org/x",
            "mailto:someone@example.org",
            "file:///etc/hosts",
        ] {
            assert_eq!(host(unread), cc_approvals::UNREAD_HOST, "{unread:?}");
        }
        assert_eq!(
            call(
                "fetch_page",
                json!({"url": "not an address", "host": "docs.example.org"})
            )
            .host(),
            cc_approvals::UNREAD_HOST
        );
        assert_eq!(
            call("fetch_page", json!({"url": 7})).host(),
            cc_approvals::UNREAD_HOST
        );
    }

    /// S079: `web_search` is a class (b) outward tool whose arguments are the query and nothing else; it
    /// reaches the person's search engines, never this computer, whatever host or address a call names.
    #[test]
    fn web_search_is_class_b_outward_and_takes_the_query_alone() {
        let spec = web_search_tool();
        assert_eq!(spec.name, WEB_SEARCH);
        assert_eq!(spec.class, ApprovalClass::B);
        assert!(spec.outward);
        assert_eq!(web_tools(), vec![spec.clone(), read_page_tool()]);

        let set = with_web_tools(&read_tool_set());
        assert_eq!(set.specs().len(), 10);
        assert_eq!(set.specs()[8], spec, "after the read tools");
        assert!(
            set.check(&call(
                WEB_SEARCH,
                json!({"query": "harbour lighting standards"})
            ))
            .is_ok()
        );
        let correction = |args: Value| {
            set.check(&call(WEB_SEARCH, args))
                .expect_err("refused")
                .correction()
        };
        assert_eq!(correction(json!({})), "web_search: query is missing.");
        assert_eq!(
            correction(json!({"query": ""})),
            "web_search: query must not be empty."
        );
        assert_eq!(
            correction(json!({"query": "x".repeat(QUERY_MAX + 1)})),
            "web_search: query must be at most 400 characters."
        );
        assert_eq!(
            correction(json!({"query": "tides", "engine": "any"})),
            "web_search: engine is not an argument."
        );
        // A query of white space alone passes the schema's length and is still nothing to search for.
        assert_eq!(
            search_query(&call(WEB_SEARCH, json!({"query": "  tide tables \n"}))).ok(),
            Some("tide tables")
        );
        for blank in [json!({"query": " \t\n "}), json!({"query": ""}), json!({})] {
            assert_eq!(
                search_query(&call(WEB_SEARCH, blank))
                    .expect_err("refused")
                    .correction(),
                "web_search: query must not be empty."
            );
        }

        // It asks as class (b) from a Public turn, as class (c) from a Confidential one, and is not
        // offered to a Private one (S068).
        let class_at = |level| {
            offers_at(&set, level)
                .offers
                .iter()
                .find(|o| o.name == WEB_SEARCH)
                .map(|o| o.class)
        };
        assert_eq!(class_at(TurnLevel::Public), Some(ToolClass::B));
        assert_eq!(class_at(TurnLevel::Confidential), Some(ToolClass::C));
        assert_eq!(class_at(TurnLevel::Private), None);

        assert_eq!(
            call(WEB_SEARCH, json!({"query": "tides"})).host(),
            SEARCH_ENGINES
        );
        assert_eq!(
            call(
                WEB_SEARCH,
                json!({"query": "tides", "host": "docs.example.org"})
            )
            .host(),
            SEARCH_ENGINES,
            "never the host a call names"
        );
    }

    /// S080: `read_page` is a class (b) outward tool whose arguments are the page's address and which
    /// page of its text; it reaches the host its address names, and that address is who receives it.
    #[test]
    fn read_page_is_class_b_outward_and_takes_an_address_and_a_page() {
        let spec = read_page_tool();
        assert_eq!(spec.name, READ_PAGE);
        assert_eq!(spec.class, ApprovalClass::B);
        assert!(spec.outward);
        let set = with_tools(&read_tool_set(), vec![spec.clone()]);
        assert_eq!(set.specs().len(), 9);
        assert_eq!(set.specs()[8], spec, "after the read tools");
        assert!(set.get(WEB_SEARCH).is_none(), "offered without the search");
        let address = "https://ports.example.org/lighting?part=2";
        assert!(
            set.check(&call(READ_PAGE, json!({"url": address, "page": 2})))
                .is_ok()
        );
        let correction = |args: Value| {
            set.check(&call(READ_PAGE, args))
                .expect_err("refused")
                .correction()
        };
        assert_eq!(correction(json!({})), "read_page: url is missing.");
        assert_eq!(
            correction(json!({"url": "x".repeat(ADDRESS_MAX + 1)})),
            "read_page: url must be at most 2000 characters."
        );
        assert_eq!(
            correction(json!({"url": address, "page": 0})),
            "read_page: page must be at least 1."
        );
        assert_eq!(
            correction(json!({"url": address, "query": "lighting"})),
            "read_page: query is not an argument."
        );
        assert_eq!(
            page_address(&call(READ_PAGE, json!({"url": format!("  {address}\n")}))).ok(),
            Some(address)
        );
        assert_eq!(
            page_address(&call(READ_PAGE, json!({"url": " \t "})))
                .expect_err("refused")
                .correction(),
            "read_page: url must not be empty."
        );
        assert_eq!(page_asked(&call(READ_PAGE, json!({"url": address}))), 1);
        assert_eq!(
            page_asked(&call(READ_PAGE, json!({"url": address, "page": 3}))),
            3
        );

        // It asks as class (b) from a Public turn, as class (c) from a Confidential one, and is not
        // offered to a Private one (S068).
        let class_at = |level| {
            offers_at(&set, level)
                .offers
                .iter()
                .find(|o| o.name == READ_PAGE)
                .map(|o| o.class)
        };
        assert_eq!(class_at(TurnLevel::Public), Some(ToolClass::B));
        assert_eq!(class_at(TurnLevel::Confidential), Some(ToolClass::C));
        assert_eq!(class_at(TurnLevel::Private), None);
        assert_eq!(
            offers_at(&with_web_tools(&read_tool_set()), TurnLevel::Private).blocked_words(),
            Some(
                "Nothing left this computer: web_search, read_page were not offered, because this \
                 question reads Private material."
                    .to_string()
            )
        );

        // The host an unattended run's allowlist binds it to, and who the dialog names as receiving it.
        let read = call(READ_PAGE, json!({"url": address}));
        assert_eq!(read.host(), "ports.example.org");
        assert_eq!(read.receiver(), address);
        assert_eq!(
            call(READ_PAGE, json!({"url": "http://Ports.Example.org:8080/a"})).host(),
            "ports.example.org:8080"
        );
    }

    #[test]
    fn a_good_call_passes_and_bad_ones_get_one_line_corrections() {
        let s = set();
        assert!(
            s.check(&call("neighbourhood", json!({"node": "N3"})))
                .is_ok()
        );
        let unknown = s
            .check(&call("delete_all", json!({})))
            .expect_err("unknown");
        assert_eq!(
            unknown.correction(),
            "There is no tool called delete_all; use one from the list you were given."
        );
        let missing = s
            .check(&call("neighbourhood", json!({})))
            .expect_err("missing");
        assert_eq!(missing.correction(), "neighbourhood: node is missing.");
        let extra = s
            .check(&call(
                "neighbourhood",
                json!({"node": "N3", "project": "x"}),
            ))
            .expect_err("extra");
        assert_eq!(
            extra.correction(),
            "neighbourhood: project is not an argument."
        );
    }

    #[test]
    fn the_call_hash_ignores_key_order_and_sees_every_change() {
        let a = call("t", json!({"a": 1, "b": {"x": [1, 2], "y": "z"}}));
        let b = call("t", json!({"b": {"y": "z", "x": [1, 2]}, "a": 1}));
        let c = call("t", json!({"a": 2, "b": {"x": [1, 2], "y": "z"}}));
        let d = call("u", json!({"a": 1, "b": {"x": [1, 2], "y": "z"}}));
        assert_eq!(a.hash(), b.hash());
        assert_ne!(a.hash(), c.hash());
        assert_ne!(a.hash(), d.hash());
    }

    /// S076: canonical JSON, as a pinned tool's definition is hashed: keys sorted at every depth, inside
    /// lists too, with no spaces; a list keeps its order.
    #[test]
    fn canonical_json_sorts_keys_at_every_depth_and_keeps_list_order() {
        let v = json!({"b": [{"z": 1, "y": "a \"q\""}, 2], "a": {"d": null, "c": true}});
        assert_eq!(
            canonical_json(&v),
            r#"{"a":{"c":true,"d":null},"b":[{"y":"a \"q\"","z":1},2]}"#
        );
        assert_ne!(
            canonical_json(&json!([1, 2])),
            canonical_json(&json!([2, 1]))
        );
    }

    /// S067: the dialog names who or what receives a call as the call gives it: who it is sent to before
    /// the place it reaches, a list joined; with none named, it says so rather than guess.
    #[test]
    fn a_calls_receiver_is_what_its_arguments_name() {
        let sent = call(
            "send_message",
            json!({"body": "The draft", "to": ["a@example.org", " b@example.org "], "url": "https://example.org"}),
        );
        assert_eq!(sent.receiver(), "a@example.org, b@example.org");
        let fetched = call("read_page", json!({"url": "https://example.org/notice"}));
        assert_eq!(fetched.receiver(), "https://example.org/notice");
        let removed = call("delete_file", json!({"path": "notes/old.md", "to": " "}));
        assert_eq!(removed.receiver(), "notes/old.md");
        let searched = call("web_search", json!({"q": "the lenders' notice"}));
        assert_eq!(
            searched.receiver(),
            "whatever web_search reaches (the call names no receiver)"
        );
    }

    #[test]
    fn a_spec_becomes_the_offer_the_core_shows_a_model() {
        let set = read_tool_set();
        let offers = offers(&set);
        assert_eq!(offers.len(), 8);
        let resolve = &offers[0];
        assert_eq!(resolve.name, "resolve");
        assert_eq!(
            resolve.description,
            "Which nodes of the project's map a name means: every best match, each with its handle."
        );
        assert!(resolve.schema.get("description").is_none());
        assert_eq!(resolve.schema["required"], json!(["name"]));
        assert!(
            offers
                .iter()
                .all(|o| o.class == ToolClass::A && !o.class.asks())
        );
        let mut spec = set.specs()[0].clone();
        spec.class = ApprovalClass::C;
        assert_eq!(ToolOffer::from(&spec).class, ToolClass::C);
    }

    #[test]
    fn a_tool_failure_reads_in_plain_words() {
        let e = ToolError::NotInProject.entry();
        assert_eq!(e.problem, "tools/not-in-project");
        assert_eq!(
            e.message,
            "The agent asked for something that is not in this project."
        );
    }
}
