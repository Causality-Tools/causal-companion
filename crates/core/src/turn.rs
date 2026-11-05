//! One model step's structured output: either tool calls or the final delivery. Its schema, the parse
//! of a reply, and the check of each call against the offered tools, which answers a bad call with a
//! one-line correction instead of an effect.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::delivery::{Claim, Delivery, DraftSection, claim_schema};
use crate::effect::ToolClass;
use crate::handle::Handle;
use crate::run::TaskKind;

/// A tool offered to the run: its name, a short description and the JSON Schema of its arguments.
/// The core keeps its own copy of the tool's surface, since it cannot depend on `cc-tools`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOffer {
    pub name: String,
    pub description: String,
    pub schema: Value,
    /// Whether the tool asks before it runs. Read tools are class A and never ask.
    #[serde(default)]
    pub class: ToolClass,
}

/// A call the model asked for, before it is checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedCall {
    pub name: String,
    pub args: Value,
    /// The model's stated purpose: the work-graph step's reason.
    pub why: String,
}

/// What a model step answered.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Reply {
    Calls(Vec<AskedCall>),
    Deliver(Delivery),
}

pub(crate) const CALL_TOOLS: &str = "call_tools";

/// The name of a kind's delivery step.
pub fn delivery_step(kind: TaskKind) -> &'static str {
    match kind {
        TaskKind::Draft => "final_document",
        TaskKind::Answer | TaskKind::Research | TaskKind::General => "final_answer",
    }
}

/// The schema of one model step. With `may_call`, the step is either `call_tools` with its calls or
/// the delivery; without, only the delivery.
pub fn turn_schema(kind: TaskKind, tools: &[ToolOffer], may_call: bool) -> Value {
    let deliver = delivery_step(kind);
    let mut props = Map::new();
    let steps: Vec<&str> = if may_call {
        vec![CALL_TOOLS, deliver]
    } else {
        vec![deliver]
    };
    props.insert("step".into(), json!({ "type": "string", "enum": steps }));
    if may_call {
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        props.insert(
            "calls".into(),
            json!({
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "enum": names },
                        "args": { "type": "object" },
                        "why": { "type": "string" }
                    },
                    "required": ["name", "args", "why"],
                    "additionalProperties": false
                }
            }),
        );
    }
    let caveats = json!({ "type": "array", "items": { "type": "string" } });
    let mut required = vec!["step"];
    match kind {
        TaskKind::Draft => {
            props.insert("title".into(), json!({ "type": "string" }));
            props.insert(
                "sections".into(),
                json!({
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "heading": { "type": "string" },
                            "claims": { "type": "array", "items": claim_schema() }
                        },
                        "required": ["heading", "claims"],
                        "additionalProperties": false
                    }
                }),
            );
            if !may_call {
                required.extend(["title", "sections", "caveats"]);
            }
        }
        TaskKind::Answer | TaskKind::Research | TaskKind::General => {
            props.insert(
                "claims".into(),
                json!({ "type": "array", "items": claim_schema() }),
            );
            if !may_call {
                required.extend(["claims", "caveats"]);
            }
        }
    }
    props.insert("caveats".into(), caveats);
    json!({
        "type": "object",
        "properties": props,
        "required": required,
        "additionalProperties": false
    })
}

#[derive(Deserialize)]
struct Raw {
    step: Option<String>,
    #[serde(default)]
    calls: Vec<RawCall>,
    claims: Option<Vec<Claim>>,
    caveats: Option<Vec<String>>,
    title: Option<String>,
    sections: Option<Vec<DraftSection>>,
}

#[derive(Deserialize)]
struct RawCall {
    name: String,
    #[serde(default)]
    args: Value,
    #[serde(default)]
    why: String,
}

/// Reads a model step's reply. The error is the words that go back to the model.
pub(crate) fn parse_reply(text: &str, kind: TaskKind, may_call: bool) -> Result<Reply, String> {
    let raw: Raw = serde_json::from_str(text.trim()).map_err(|e| e.to_string())?;
    let deliver = delivery_step(kind);
    let wants_tools = match raw.step.as_deref() {
        Some(CALL_TOOLS) => true,
        Some(s) if s == deliver => false,
        Some(other) => {
            return Err(if may_call {
                format!("step must be {CALL_TOOLS} or {deliver}, not {other}")
            } else {
                format!("step must be {deliver}, not {other}")
            });
        }
        None => !raw.calls.is_empty(),
    };
    if wants_tools {
        if !may_call {
            return Err(format!(
                "no more tool calls are allowed; write {deliver} now from what you have"
            ));
        }
        if raw.calls.is_empty() {
            return Err(format!("{CALL_TOOLS} needs at least one call"));
        }
        let calls = raw
            .calls
            .into_iter()
            .map(|c| AskedCall {
                name: c.name,
                args: c.args,
                why: c.why,
            })
            .collect();
        return Ok(Reply::Calls(calls));
    }
    let caveats = raw.caveats.unwrap_or_default();
    match kind {
        TaskKind::Draft => match (raw.title, raw.sections) {
            (Some(title), Some(sections)) => Ok(Reply::Deliver(Delivery::Document {
                title,
                sections,
                caveats,
            })),
            _ => Err(format!("{deliver} needs a title and its sections")),
        },
        TaskKind::Answer | TaskKind::Research | TaskKind::General => match raw.claims {
            Some(claims) => Ok(Reply::Deliver(Delivery::Answer { claims, caveats })),
            None => Err(format!("{deliver} needs its claims")),
        },
    }
}

/// Checks a call against the offered tools. The error is the one-line correction for the model.
pub(crate) fn check_call(tools: &[ToolOffer], call: &AskedCall) -> Result<(), String> {
    let name = &call.name;
    let Some(offer) = tools.iter().find(|t| &t.name == name) else {
        return Err(format!(
            "There is no tool called {name}; use one from the list you were given."
        ));
    };
    let Some(args) = call.args.as_object() else {
        return Err(format!("{name}: the arguments must be an object."));
    };
    let schema = &offer.schema;
    let props = schema.get("properties").and_then(Value::as_object);
    let required = schema.get("required").and_then(Value::as_array);
    for key in required.into_iter().flatten().filter_map(Value::as_str) {
        if !args.contains_key(key) {
            return Err(format!("{name}: {key} is missing."));
        }
    }
    let closed = schema.get("additionalProperties") == Some(&Value::Bool(false));
    for (key, value) in args {
        let Some(prop) = props.and_then(|p| p.get(key)) else {
            if closed {
                return Err(format!("{name}: {key} is not an argument."));
            }
            continue;
        };
        if let Some(want) = prop.get("type").and_then(Value::as_str)
            && !fits(value, want)
        {
            return Err(format!(
                "{name}: {key} should be a{} {want}.",
                article(want)
            ));
        }
    }
    Ok(())
}

fn fits(v: &Value, want: &str) -> bool {
    match want {
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "null" => v.is_null(),
        _ => true,
    }
}

fn article(word: &str) -> &'static str {
    if word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "n"
    } else {
        ""
    }
}

/// The run's plan, a typed step before the tool rounds. Its words are the reason the steps after it
/// carry in the work graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// How the run will go about the task, in a sentence or two.
    pub approach: String,
    /// The names, facts and questions to look for.
    pub look_for: Vec<String>,
    /// The tools it means to use.
    pub tools: Vec<String>,
    /// The task kind, when routing left the choice to the planner.
    #[serde(default)]
    pub kind: Option<TaskKind>,
}

/// The schema of the plan step; with `choose_kind`, the plan also picks the task kind.
pub fn plan_schema(tools: &[ToolOffer], choose_kind: bool) -> Value {
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    let mut schema = json!({
        "type": "object",
        "properties": {
            "approach": { "type": "string" },
            "look_for": { "type": "array", "items": { "type": "string" } },
            "tools": { "type": "array", "items": { "type": "string", "enum": names } }
        },
        "required": ["approach", "look_for", "tools"],
        "additionalProperties": false
    });
    if choose_kind {
        schema["properties"]["kind"] =
            json!({ "type": "string", "enum": ["answer", "research", "draft", "general"] });
        schema["required"] = json!(["approach", "look_for", "tools", "kind"]);
    }
    schema
}

pub(crate) fn parse_plan(text: &str) -> Result<Plan, String> {
    serde_json::from_str(text.trim()).map_err(|e| e.to_string())
}

/// One note a part reader made: a statement and the handles in its part that back it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub text: String,
    pub cites: Vec<Handle>,
}

/// What a part reader hands back: its notes and the gaps it saw.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartNotes {
    pub notes: Vec<Note>,
    #[serde(default)]
    pub gaps: Vec<String>,
}

/// The schema of a part reader's notes.
pub fn notes_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "notes": { "type": "array", "items": claim_schema() },
            "gaps": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["notes", "gaps"],
        "additionalProperties": false
    })
}

pub(crate) fn parse_notes(text: &str) -> Result<PartNotes, String> {
    serde_json::from_str(text.trim()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> Vec<ToolOffer> {
        vec![ToolOffer {
            name: "neighbourhood".into(),
            description: "What a node connects to.".into(),
            schema: json!({
                "type": "object",
                "properties": { "node": { "type": "string" }, "page": { "type": "integer" } },
                "required": ["node"],
                "additionalProperties": false
            }),
            class: ToolClass::A,
        }]
    }

    fn call(name: &str, args: Value) -> AskedCall {
        AskedCall {
            name: name.into(),
            args,
            why: String::new(),
        }
    }

    #[test]
    fn a_bad_call_earns_a_one_line_correction() {
        let t = tools();
        assert_eq!(
            check_call(&t, &call("neighbourhood", json!({"node": "N3"}))),
            Ok(())
        );
        let cases = [
            (
                call("nope", json!({})),
                "There is no tool called nope; use one from the list you were given.",
            ),
            (
                call("neighbourhood", json!([])),
                "neighbourhood: the arguments must be an object.",
            ),
            (
                call("neighbourhood", json!({})),
                "neighbourhood: node is missing.",
            ),
            (
                call("neighbourhood", json!({"node": "N3", "project": "p"})),
                "neighbourhood: project is not an argument.",
            ),
            (
                call("neighbourhood", json!({"node": "N3", "page": "2"})),
                "neighbourhood: page should be an integer.",
            ),
        ];
        for (c, words) in cases {
            assert_eq!(check_call(&t, &c), Err(words.to_string()));
        }
    }

    #[test]
    fn a_reply_is_either_calls_or_the_delivery() {
        let calls = parse_reply(
            r#"{"step":"call_tools","calls":[{"name":"neighbourhood","args":{"node":"N1"},"why":"see what it touches"}]}"#,
            TaskKind::Answer,
            true,
        );
        assert!(matches!(calls, Ok(Reply::Calls(ref c)) if c[0].why == "see what it touches"));
        let deliver = parse_reply(
            r#"{"step":"final_answer","claims":[],"caveats":[]}"#,
            TaskKind::Answer,
            true,
        );
        assert!(matches!(
            deliver,
            Ok(Reply::Deliver(Delivery::Answer { .. }))
        ));
        let late = parse_reply(
            r#"{"step":"call_tools","calls":[{"name":"x","args":{},"why":""}]}"#,
            TaskKind::Answer,
            false,
        );
        assert_eq!(
            late,
            Err("no more tool calls are allowed; write final_answer now from what you have".into())
        );
        let draft = parse_reply(
            r#"{"step":"final_document","claims":[]}"#,
            TaskKind::Draft,
            false,
        );
        assert_eq!(
            draft,
            Err("final_document needs a title and its sections".into())
        );
    }

    #[test]
    fn the_schema_offers_tools_only_while_calls_are_allowed() {
        let open = turn_schema(TaskKind::Answer, &tools(), true);
        assert_eq!(
            open["properties"]["step"]["enum"],
            json!(["call_tools", "final_answer"])
        );
        assert_eq!(
            open["properties"]["calls"]["items"]["properties"]["name"]["enum"],
            json!(["neighbourhood"])
        );
        let closed = turn_schema(TaskKind::Answer, &tools(), false);
        assert_eq!(
            closed["properties"]["step"]["enum"],
            json!(["final_answer"])
        );
        assert!(closed["properties"].get("calls").is_none());
        assert_eq!(closed["required"], json!(["step", "claims", "caveats"]));
    }
}
