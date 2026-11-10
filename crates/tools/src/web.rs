//! The research tools' specs (Product/Experience/Research-and-Web.md, "The research tools"). A tool here
//! carries the run's text off this computer, so it is marked outward: it asks as class (b), as class (c)
//! with its exact text from a Confidential turn, and is not offered to a Private one (S068). The app runs
//! it through the egress gateway; this crate holds only what the tool is.

use crate::{ApprovalClass, ToolCall, ToolError, ToolSet, ToolSpec};
use serde_json::json;

/// The web search tool's name.
pub const WEB_SEARCH: &str = "web_search";

/// The host a `web_search` call reaches, as an unattended run's allowlist binds it: the search engines
/// the person switched on, whichever they are, never this computer.
pub const SEARCH_ENGINES: &str = "search-engines";

/// The longest query a search takes, in characters.
pub const QUERY_MAX: usize = 400;

/// `web_search`: a query on the search engines the person chose (S079). Class (b), outward, and its
/// arguments closed: the query and nothing else.
pub fn web_search_tool() -> ToolSpec {
    ToolSpec {
        name: WEB_SEARCH.into(),
        schema: json!({
            "type": "object",
            "description": "Search the web on the search engines the person chose: each result's title, \
                            address and snippet, the most relevant to the task first. Results are leads, \
                            not sources: nothing here can be cited.",
            "properties": {
                "query": {
                    "type": "string", "minLength": 1, "maxLength": QUERY_MAX,
                    "description": "What to search for, in a few words. It leaves this computer, so put \
                                    nothing from the project's documents in it that the search does not need."
                }
            },
            "required": ["query"],
            "additionalProperties": false
        }),
        class: ApprovalClass::B,
        outward: true,
    }
}

/// The query a `web_search` call searches for, the white space around it dropped. One of white space
/// alone passes the schema's length yet is nothing to search for: it is the model's to correct, in the
/// words an empty one gets, before any engine is asked.
pub fn search_query(call: &ToolCall) -> Result<&str, ToolError> {
    match call.args["query"].as_str().map(str::trim) {
        Some(query) if !query.is_empty() => Ok(query),
        _ => Err(ToolError::BadArguments {
            name: call.name.clone(),
            why: "query must not be empty".into(),
        }),
    }
}

/// The research tools the app has: `web_search` today.
pub fn web_tools() -> Vec<ToolSpec> {
    vec![web_search_tool()]
}

/// `set` with the research tools after its own.
pub fn with_web_tools(set: &ToolSet) -> ToolSet {
    let mut specs = set.specs().to_vec();
    specs.extend(web_tools());
    ToolSet::new(specs)
}
