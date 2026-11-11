//! The progressive catalogue's three meta-tools (S078, ADR 0035; the wiki's Product/Tools/Extensions.md,
//! "The progressive catalogue"): `search_extensions` and `inspect` read the catalogue of add-on tools
//! and skills, and `call` calls an add-on tool by name. They sit beside the built-in tools in every run
//! that has a catalogue, whatever it holds, so the prompt's tool block never changes within a chat. A
//! call of `call` asks by the class of the tool it names, at least class (b)
//! ([`cc_core::RunInput::class_of`]). cc-extensions holds the catalogue and performs them; this crate
//! holds only what the tools are.

use crate::{ApprovalClass, ToolSpec};
use serde_json::json;

/// The search tool's name.
pub const SEARCH_EXTENSIONS: &str = "search_extensions";

/// The tool that shows one add-on tool's or skill's whole definition.
pub const INSPECT: &str = "inspect";

/// The tool that calls an add-on tool by name.
pub const CALL: &str = cc_core::CALL_TOOL;

/// The most a search finds, and what it finds when the call does not say.
pub const SEARCH_LIMIT_MAX: u64 = 10;
pub const SEARCH_LIMIT: u64 = 5;

/// `search_extensions`: the add-on tools and skills whose names and descriptions best match a query,
/// each with its whole definition. Class (a): it reads the catalogue and nothing else.
pub fn search_extensions_tool() -> ToolSpec {
    ToolSpec {
        name: SEARCH_EXTENSIONS.into(),
        schema: json!({
            "type": "object",
            "description": "Search the add-on tools and skills installed for this project by what they \
                            do: the best matches first, each tool with its arguments and class. Call a \
                            tool found with call.",
            "properties": {
                "query": {
                    "type": "string", "minLength": 1, "maxLength": 200,
                    "description": "What the tool or skill should do, in a few words."
                },
                "limit": {
                    "type": "integer", "minimum": 1, "maximum": SEARCH_LIMIT_MAX,
                    "description": "How many to find; 5 when not given."
                }
            },
            "required": ["query"],
            "additionalProperties": false
        }),
        class: ApprovalClass::A,
        outward: false,
    }
}

/// `inspect`: one add-on tool's whole definition, or one skill's steps. Class (a).
pub fn inspect_tool() -> ToolSpec {
    ToolSpec {
        name: INSPECT.into(),
        schema: json!({
            "type": "object",
            "description": "Show one add-on tool's whole definition, its arguments and class, or one \
                            skill's steps, by its exact name.",
            "properties": {
                "name": {
                    "type": "string", "minLength": 1, "maxLength": 200,
                    "description": "The tool's or skill's name, as search_extensions gave it."
                }
            },
            "required": ["name"],
            "additionalProperties": false
        }),
        class: ApprovalClass::A,
        outward: false,
    }
}

/// `call`: an add-on tool called by name with its own arguments. It is offered at class (b), and each
/// call asks at the class of the tool it names, at least (b).
pub fn call_tool() -> ToolSpec {
    ToolSpec {
        name: CALL.into(),
        schema: json!({
            "type": "object",
            "description": "Call an add-on tool by its name, with the arguments its definition asks for. \
                            Each call asks the person first, as that tool's class says.",
            "properties": {
                "tool": {
                    "type": "string", "minLength": 1, "maxLength": 200,
                    "description": "The add-on tool's exact name."
                },
                "args": {
                    "type": "object",
                    "description": "The tool's own arguments, as its definition describes them."
                }
            },
            "required": ["tool", "args"],
            "additionalProperties": false
        }),
        class: ApprovalClass::B,
        outward: false,
    }
}

/// The three meta-tools, in the order the prompt lists them.
pub fn meta_tools() -> Vec<ToolSpec> {
    vec![search_extensions_tool(), inspect_tool(), call_tool()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EffectId, ToolCall, ToolError, ToolSet};

    fn call(name: &str, args: serde_json::Value) -> ToolCall {
        ToolCall {
            id: EffectId(1),
            name: name.into(),
            args,
        }
    }

    #[test]
    fn the_meta_tools_are_fixed_and_closed() {
        let set = ToolSet::new(meta_tools());
        let names: Vec<&str> = set.specs().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, [SEARCH_EXTENSIONS, INSPECT, CALL]);
        assert_eq!(meta_tools(), meta_tools(), "the same every time");
        let classes: Vec<ApprovalClass> = set.specs().iter().map(|s| s.class).collect();
        assert_eq!(
            classes,
            [ApprovalClass::A, ApprovalClass::A, ApprovalClass::B]
        );
        assert!(set.specs().iter().all(|s| !s.outward));
        assert!(
            set.check(&call(
                SEARCH_EXTENSIONS,
                serde_json::json!({"query": "rain"})
            ))
            .is_ok()
        );
        assert!(
            set.check(&call(
                CALL,
                serde_json::json!({"tool": "forecast", "args": {"day": "today"}})
            ))
            .is_ok()
        );
        assert!(matches!(
            set.check(&call(CALL, serde_json::json!({"tool": "forecast"}))),
            Err(ToolError::BadArguments { .. })
        ));
        assert!(matches!(
            set.check(&call(INSPECT, serde_json::json!({"name": "x", "more": 1}))),
            Err(ToolError::BadArguments { .. })
        ));
        assert!(matches!(
            set.check(&call(
                SEARCH_EXTENSIONS,
                serde_json::json!({"query": "rain", "limit": 11})
            )),
            Err(ToolError::BadArguments { .. })
        ));
    }
}
