//! One model step's structured output: either tool calls or the final delivery. Its schema, the parse
//! of a reply, and the check of each call against the offered tools, which answers a bad call with a
//! one-line correction instead of an effect.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::delivery::{Claim, Delivery, DraftSection, claim_schema};
use crate::effect::{Decision, Question, ToolClass};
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

/// The calls of one tool that never ask although the tool's class does (S071): a command known only to
/// read. It is data on the run's input, since the core cannot run a tool's code, and the core, the host
/// and whoever performs the call each read the same answer from it ([`crate::RunInput::class_of`]).
/// Whoever runs such a call holds it to reading, whatever its words turn out to do.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReadOnlyCalls {
    /// The tool the rule is for.
    pub tool: String,
    /// The argument that holds the command: a list of words, the program first.
    pub words: String,
    /// The arguments that make a call more than a read: each is absent, null or false in a call the
    /// rule covers.
    #[serde(default)]
    pub unset: Vec<String>,
    /// The commands known only to read.
    pub commands: Vec<KnownCommand>,
}

/// One command known only to read: its program by name, the words that may follow it and those that
/// never may.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct KnownCommand {
    /// The program's name, exactly: never a path.
    pub program: String,
    /// When not empty, the word after the program is one of these (`git` then `status`).
    #[serde(default)]
    pub then: Vec<String>,
    /// No word after the program is one of these, alone or before an `=` (`find` with `-delete`).
    #[serde(default)]
    pub never: Vec<String>,
}

impl ReadOnlyCalls {
    /// Whether `args` are a call the rule covers: its command is a list of words, the first a known
    /// program's name, with the words the program needs and none it may not have, and no argument set
    /// that makes it more than a read. Anything it cannot read as such is not covered.
    pub fn covers(&self, args: &Value) -> bool {
        let set = |name: &String| {
            !matches!(
                args.get(name),
                None | Some(Value::Null | Value::Bool(false))
            )
        };
        if self.unset.iter().any(set) {
            return false;
        }
        let Some(words) = args.get(&self.words).and_then(Value::as_array) else {
            return false;
        };
        let Some(words) = words
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<&str>>>()
        else {
            return false;
        };
        let Some((program, rest)) = words.split_first() else {
            return false;
        };
        self.commands.iter().any(|known| {
            known.program == *program
                && (known.then.is_empty()
                    || rest
                        .first()
                        .is_some_and(|w| known.then.iter().any(|t| t == w)))
                && !rest.iter().any(|w| {
                    known.never.iter().any(|n| {
                        w == n
                            || w.strip_prefix(n.as_str())
                                .is_some_and(|r| r.starts_with('='))
                    })
                })
        })
    }
}

/// The calls of one tool that System One is asked a yes-or-no question about before the person is
/// asked (S072): could this command destroy or send data? It is data on the run's input, as
/// [`ReadOnlyCalls`] is. Only a call at class (b) is asked about, and the answer only ever raises it,
/// to class (c): a yes at or above the line does, and so does a call System One cannot judge, because
/// it is absent, failed, found the command too long or answered neither yes nor no.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DoubtedCalls {
    /// The tool the question is for.
    pub tool: String,
    /// The argument that holds the command: a list of words, the program first.
    pub words: String,
    /// The question, as System One reads it.
    pub question: String,
    /// What a yes means, and what a no means, as System One reads them.
    pub yes: String,
    pub no: String,
    /// The line, in thousandths: a yes at or above it raises the call.
    pub line: u16,
}

/// The doubt question's answer for a call that could do harm.
pub const DOUBT_YES: &str = "yes";

/// The doubt question's answer for any other call.
pub const DOUBT_NO: &str = "no";

impl DoubtedCalls {
    /// What System One is asked about: the command's words in a line, as the model gave them. A
    /// call whose command cannot be read as words is asked about as its arguments.
    pub fn state(&self, args: &Value) -> String {
        args.get(&self.words)
            .and_then(Value::as_array)
            .and_then(|w| w.iter().map(Value::as_str).collect::<Option<Vec<&str>>>())
            .filter(|w| !w.is_empty())
            .map(|w| w.join(" "))
            .unwrap_or_else(|| args.to_string())
    }

    /// The question System One is asked.
    pub fn question(&self) -> Question {
        Question::Choice {
            instructions: self.question.clone(),
            criteria: [(DOUBT_YES, &self.yes), (DOUBT_NO, &self.no)]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        }
    }

    /// Whether `decision` raises the call to class (c): every decision does but a no whose share
    /// for yes is below the line.
    pub fn raises(&self, decision: &Decision) -> bool {
        match decision {
            Decision::Choice {
                choice,
                probabilities,
                ..
            } if choice == DOUBT_NO => probabilities
                .get(DOUBT_YES)
                .is_some_and(|yes| *yes >= self.line),
            _ => true,
        }
    }
}

/// A call the model asked for, before it is checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedCall {
    pub name: String,
    pub args: Value,
    /// The model's stated purpose: the work-graph step's reason.
    pub why: String,
    /// Which part of the question the call is for (1-based), when the plan split it.
    #[serde(default)]
    pub part: Option<u32>,
}

/// What a model step answered.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Reply {
    Calls(Vec<AskedCall>),
    Deliver {
        /// The lookups it names for what it lacks (S240), run once at once before it writes again.
        lookups: Vec<AskedCall>,
        delivery: Delivery,
        /// Each claim's part, in the order of `Delivery::claims`.
        parts: Vec<Option<u32>>,
        /// The parts the model says it could not answer, and why.
        gaps: Vec<(u32, String)>,
    },
}

pub(crate) const CALL_TOOLS: &str = "call_tools";

/// The name of a kind's delivery step.
pub fn delivery_step(kind: TaskKind) -> &'static str {
    match kind {
        TaskKind::Fill | TaskKind::Draft | TaskKind::Edit | TaskKind::Transform => "final_document",
        TaskKind::Organise | TaskKind::Chat => "final_result",
        TaskKind::Change => "final_change",
        TaskKind::Answer | TaskKind::Research | TaskKind::General => "final_answer",
    }
}

/// The schema of one model step. With `may_call`, the step is either `call_tools` with at least one
/// call or the delivery with all it carries (`anyOf` the two); without, only the delivery.
pub fn turn_schema(kind: TaskKind, tools: &[ToolOffer], may_call: bool) -> Value {
    turn_schema_with_parts(kind, tools, may_call, 0, &[])
}

/// As [`turn_schema`] for a question the plan split into `parts`: each call names the part it is for,
/// from `call_parts` (narrowed to the parts still without material when rounds run low); each claim
/// names its part; and `gaps` names a part the delivery could not answer.
pub fn turn_schema_with_parts(
    kind: TaskKind,
    tools: &[ToolOffer],
    may_call: bool,
    parts: u32,
    call_parts: &[u32],
) -> Value {
    let deliver = delivery_step(kind);
    let all_parts: Vec<u32> = (1..=parts).collect();
    let claim = if parts > 0 {
        json!({
            "type": "object",
            "properties": {
                "text": { "type": "string" },
                "cites": { "type": "array", "items": { "type": "string" } },
                "part": { "type": "integer", "enum": all_parts }
            },
            "required": ["text", "cites", "part"],
            "additionalProperties": false
        })
    } else {
        claim_schema()
    };
    // The delivery: its step, and everything it carries, required, so a model cannot close the
    // object after the step and send an empty delivery.
    let mut props = Map::new();
    props.insert(
        "step".into(),
        json!({ "type": "string", "enum": [deliver] }),
    );
    let mut required = vec!["step"];
    match kind {
        TaskKind::Draft | TaskKind::Edit | TaskKind::Transform => {
            // Not source-checked (S182): paragraphs of plain text, no claim and no source, and what
            // the text needs that nothing shown holds, each marked where it goes (S196).
            props.insert("title".into(), json!({ "type": "string" }));
            props.insert(
                "sections".into(),
                json!({
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "heading": { "type": "string" },
                            "paragraphs": { "type": "array", "items": { "type": "string" } }
                        },
                        "required": ["heading", "paragraphs"],
                        "additionalProperties": false
                    }
                }),
            );
            props.insert(
                "missing".into(),
                json!({ "type": "array", "items": { "type": "string" } }),
            );
            required.extend(["title", "sections", "missing", "caveats"]);
            // An Edit may instead suggest changes to the document as it stands: a review (S223).
            if kind == TaskKind::Edit {
                props.insert(
                    "changes".into(),
                    json!({
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "find": { "type": "string" },
                                "replace": { "type": "string" },
                                "why": { "type": "string" }
                            },
                            "required": ["find", "replace", "why"],
                            "additionalProperties": false
                        }
                    }),
                );
                required.push("changes");
            }
        }
        TaskKind::Organise | TaskKind::Chat => {
            props.insert("done".into(), json!({ "type": "string" }));
            props.insert(
                "files".into(),
                json!({ "type": "array", "items": { "type": "string" } }),
            );
            required.extend(["done", "files", "caveats"]);
        }
        TaskKind::Fill => {
            props.insert("title".into(), json!({ "type": "string" }));
            props.insert(
                "sections".into(),
                json!({
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "heading": { "type": "string" },
                            "claims": { "type": "array", "items": claim }
                        },
                        "required": ["heading", "claims"],
                        "additionalProperties": false
                    }
                }),
            );
            required.extend(["title", "sections", "caveats"]);
        }
        TaskKind::Change => {
            props.insert("summary".into(), json!({ "type": "string" }));
            props.insert("claims".into(), json!({ "type": "array", "items": claim }));
            required.extend(["summary", "claims", "caveats"]);
        }
        TaskKind::Answer | TaskKind::Research | TaskKind::General => {
            props.insert("claims".into(), json!({ "type": "array", "items": claim }));
            required.extend(["claims", "caveats"]);
        }
    }
    props.insert(
        "caveats".into(),
        json!({ "type": "array", "items": { "type": "string" } }),
    );
    if parts > 0 {
        props.insert(
            "gaps".into(),
            json!({
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "part": { "type": "integer", "enum": all_parts },
                        "words": { "type": "string" }
                    },
                    "required": ["part", "words"],
                    "additionalProperties": false
                }
            }),
        );
    }
    let delivery = json!({
        "type": "object",
        "properties": props,
        "required": required,
        "additionalProperties": false
    });
    if !may_call {
        return delivery;
    }
    // Or the calls: at least one, so `call_tools` is never sent empty. Either form is one branch of
    // `anyOf`, so a constrained decoder holds the model to the form of the step it chose.
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    let mut item = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string", "enum": names },
            "args": { "type": "object" },
            "why": { "type": "string" }
        },
        "required": ["name", "args", "why"],
        "additionalProperties": false
    });
    if parts > 0 {
        item["properties"]["part"] = json!({ "type": "integer", "enum": call_parts });
        item["required"] = json!(["name", "args", "why", "part"]);
    }
    let calls = json!({
        "type": "object",
        "properties": {
            "step": { "type": "string", "enum": [CALL_TOOLS] },
            "calls": { "type": "array", "items": item, "minItems": 1 }
        },
        "required": ["step", "calls"],
        "additionalProperties": false
    });
    json!({ "anyOf": [calls, delivery] })
}

#[derive(Deserialize)]
struct Raw {
    step: Option<String>,
    #[serde(default)]
    calls: Vec<RawCall>,
    claims: Option<Vec<RawClaim>>,
    caveats: Option<Vec<String>>,
    title: Option<String>,
    sections: Option<Vec<RawSection>>,
    summary: Option<String>,
    #[serde(default)]
    gaps: Vec<RawGap>,
    done: Option<String>,
    files: Option<Vec<String>>,
    #[serde(default)]
    missing: Vec<String>,
    #[serde(default)]
    changes: Vec<RawSuggested>,
    /// What a delivery names to look up for what it lacks (S240).
    #[serde(default)]
    lookups: Vec<RawCall>,
}

#[derive(Deserialize)]
struct RawSuggested {
    find: String,
    replace: String,
    #[serde(default)]
    why: String,
}

#[derive(Deserialize)]
struct RawCall {
    name: String,
    #[serde(default)]
    args: Value,
    #[serde(default)]
    why: String,
    #[serde(default)]
    part: Option<u32>,
}

#[derive(Deserialize)]
struct RawClaim {
    text: String,
    cites: Vec<crate::handle::Handle>,
    #[serde(default)]
    part: Option<u32>,
}

#[derive(Deserialize)]
struct RawSection {
    heading: String,
    #[serde(default)]
    claims: Vec<RawClaim>,
    paragraphs: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct RawGap {
    part: u32,
    #[serde(default)]
    words: String,
}

fn split(raw: Vec<RawClaim>, parts: &mut Vec<Option<u32>>) -> Vec<Claim> {
    raw.into_iter()
        .map(|c| {
            parts.push(c.part);
            Claim {
                text: c.text,
                cites: c.cites,
            }
        })
        .collect()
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
                part: c.part,
            })
            .collect();
        return Ok(Reply::Calls(calls));
    }
    let caveats = raw.caveats.unwrap_or_default();
    let gaps = raw.gaps.into_iter().map(|g| (g.part, g.words)).collect();
    let lookups = raw
        .lookups
        .into_iter()
        .map(|c| AskedCall {
            name: c.name,
            args: c.args,
            why: c.why,
            part: c.part,
        })
        .collect();
    let mut parts = Vec::new();
    // An unchecked kind carries no sources (S182): a handle written into its text is corrected once.
    let no_handles = |text: &str| -> Result<(), String> {
        let (_, found) = crate::delivery::strip_handles(text);
        if found.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "this work is not source-checked, so it carries no sources: take {} out of its text",
                found.join(", ")
            ))
        }
    };
    let delivery = match kind {
        TaskKind::Draft | TaskKind::Edit | TaskKind::Transform => match (raw.title, raw.sections) {
            (Some(title), Some(sections)) => {
                let mut out = Vec::new();
                for s in sections {
                    let Some(paragraphs) = s.paragraphs else {
                        return Err(format!("{deliver} needs each section's paragraphs"));
                    };
                    no_handles(&s.heading)?;
                    let mut claims = Vec::new();
                    for text in paragraphs {
                        no_handles(&text)?;
                        claims.push(Claim {
                            text,
                            cites: Vec::new(),
                        });
                    }
                    out.push(DraftSection {
                        heading: s.heading,
                        claims,
                    });
                }
                let mut caveats = caveats;
                // Each gap the text marks is listed on the turn (S196).
                caveats.extend(
                    raw.missing
                        .iter()
                        .map(|m| m.trim())
                        .filter(|m| !m.is_empty())
                        .map(|m| format!("Missing: {}", m.trim_end_matches('.'))),
                );
                let mut changes = Vec::new();
                for c in raw.changes {
                    no_handles(&c.replace)?;
                    no_handles(&c.why)?;
                    if c.find.trim().is_empty() {
                        return Err(
                            "each change needs the document's words it replaces, in `find`".into(),
                        );
                    }
                    changes.push(crate::delivery::Suggested {
                        find: c.find,
                        replace: c.replace,
                        why: c.why,
                    });
                }
                Delivery::Document {
                    title,
                    sections: out,
                    caveats,
                    changes,
                }
            }
            _ => return Err(format!("{deliver} needs a title and its sections")),
        },
        TaskKind::Organise | TaskKind::Chat => match raw.done {
            Some(done) => {
                no_handles(&done)?;
                Delivery::Result {
                    done,
                    files: raw.files.unwrap_or_default(),
                    caveats,
                }
            }
            None => return Err(format!("{deliver} needs what was done, in `done`")),
        },
        TaskKind::Fill => match (raw.title, raw.sections) {
            (Some(title), Some(sections)) => Delivery::Document {
                changes: Vec::new(),
                title,
                sections: sections
                    .into_iter()
                    .map(|s| DraftSection {
                        heading: s.heading,
                        claims: split(s.claims, &mut parts),
                    })
                    .collect(),
                caveats,
            },
            _ => return Err(format!("{deliver} needs a title and its sections")),
        },
        TaskKind::Change => match (raw.summary, raw.claims) {
            (Some(summary), Some(claims)) => Delivery::Change {
                summary,
                claims: split(claims, &mut parts),
                caveats,
            },
            _ => return Err(format!("{deliver} needs its summary and its claims")),
        },
        TaskKind::Answer | TaskKind::Research | TaskKind::General => match raw.claims {
            Some(claims) => Delivery::Answer {
                claims: split(claims, &mut parts),
                caveats,
            },
            None => return Err(format!("{deliver} needs its claims")),
        },
    };
    Ok(Reply::Deliver {
        lookups,
        delivery,
        parts,
        gaps,
    })
}

/// A call read as it was plainly meant, before it is checked (S343): its own `why` or `part` repeated
/// among its arguments is dropped, and one item given where its tool takes a list of them is a list of
/// that one:
/// `{"path": …, "does": …}` for a tool whose only required argument is `changes`, a list of such
/// objects. Only when every argument given is one of the item's and every one the item requires is
/// there; anything else is left for [`check_call`] to correct. A model that means one change says it
/// this way about as often as it says it right, and the correction costs it a step.
pub(crate) fn one_as_a_list(tools: &[ToolOffer], mut call: AskedCall) -> AskedCall {
    let Some(schema) = tools
        .iter()
        .find(|t| t.name == call.name)
        .map(|t| &t.schema)
    else {
        return call;
    };
    // A call's own `why` and `part`, written among its arguments as well, are not arguments: they are
    // dropped there unless the tool takes one of that name.
    let named = |own: &str| schema["properties"].get(own).is_some();
    let stray: Vec<&str> = ["why", "part"]
        .into_iter()
        .filter(|own| !named(own))
        .collect();
    if let Some(given) = call.args.as_object_mut() {
        for own in stray {
            given.remove(own);
        }
    }
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let [list] = required.as_slice() else {
        return call;
    };
    let item = &schema["properties"][*list]["items"];
    let takes_objects = schema["properties"][*list]["type"] == "array" && item["type"] == "object";
    let (Some(given), Some(of_item)) = (call.args.as_object(), item["properties"].as_object())
    else {
        return call;
    };
    let fits = !given.is_empty()
        && given.keys().all(|k| of_item.contains_key(k))
        && item["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .all(|k| given.contains_key(k));
    if takes_objects && fits {
        call.args = serde_json::json!({ *list: [call.args] });
    }
    call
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
    /// The tools it means to use. A plan that names its lookups (ADR 0110) is given them by code, from
    /// the lookups' tools.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Every lookup the task needs, each a call with its arguments (S238, ADR 0110): code runs them
    /// side by side before anything is written, with no model call between them. None, when nothing
    /// needs looking up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lookups: Vec<AskedCall>,
    /// The question's parts, each with what to look for: every part must be answered or named as
    /// unanswered.
    #[serde(default)]
    pub parts: Vec<PlanPart>,
    /// The task kind, when routing left the choice to the planner.
    #[serde(default)]
    pub kind: Option<TaskKind>,
    /// A research task's seed queries: the first searches worth making (S082).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queries: Vec<String>,
    /// A research task's sources that bear: which of the project's files, and which kinds of page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    /// The angles the plan picked to answer from, when it was offered some and none was addressed
    /// (S119): one answers unasked; several are past the line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub angles: Vec<String>,
}

impl Plan {
    /// The tools the plan names that ask before they run, in the plan's order, each once: what a plan
    /// card marks as asking first. Naming one approves nothing: each call asks when it is made.
    pub fn asking(&self, tools: &[ToolOffer]) -> Vec<String> {
        let mut asking: Vec<String> = Vec::new();
        for name in &self.tools {
            if !asking.contains(name) && tools.iter().any(|t| t.name == *name && t.class.asks()) {
                asking.push(name.clone());
            }
        }
        asking
    }
}

/// One part of the question, as the plan split it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanPart {
    pub part: String,
    #[serde(default)]
    pub look_for: Vec<String>,
}

/// The most parts a plan may split a question into.
pub const MAX_PARTS: usize = 4;

/// The schema of the plan step; with `choose_kind`, the plan also picks the task kind. With `lookups`,
/// the plan names every lookup the task needs, at most that many, each a call with its arguments (S238,
/// ADR 0110), in place of the tools it means to use.
pub fn plan_schema(tools: &[ToolOffer], choose_kind: bool, lookups: Option<u32>) -> Value {
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    let (field, list) = match lookups {
        Some(most) => ("lookups", lookups_schema(tools, most)),
        None => (
            "tools",
            json!({ "type": "array", "items": { "type": "string", "enum": names } }),
        ),
    };
    let mut schema = json!({
        "type": "object",
        "properties": {
            "approach": { "type": "string" },
            "look_for": { "type": "array", "items": { "type": "string" } },
            field: list,
            "parts": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_PARTS,
                "items": {
                    "type": "object",
                    "properties": {
                        "part": { "type": "string" },
                        "look_for": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["part", "look_for"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["approach", "look_for", field, "parts"],
        "additionalProperties": false
    });
    if choose_kind {
        // One of the kinds (S181); a change is never the plan's to choose (S073), nor is filling a
        // response, which only a skill or the person starts (S248).
        let kinds: Vec<&str> = TaskKind::ALL
            .iter()
            .filter(|k| **k != TaskKind::Fill)
            .map(|k| crate::run::kind_key(*k))
            .collect();
        schema["properties"]["kind"] = json!({ "type": "string", "enum": kinds });
        schema["required"] = json!(["approach", "look_for", field, "parts", "kind"]);
    }
    schema
}

/// The schema of a list of at most `most` lookups, each a call to one of `tools` with its arguments, why,
/// and the part of the question it serves (S238).
pub fn lookups_schema(tools: &[ToolOffer], most: u32) -> Value {
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    json!({
        "type": "array",
        "maxItems": most,
        "items": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "enum": names },
                "args": { "type": "object" },
                "why": { "type": "string" },
                "part": { "type": "integer", "minimum": 1, "maximum": MAX_PARTS }
            },
            "required": ["name", "args", "why"],
            "additionalProperties": false
        }
    })
}

/// A step's schema with `lookups` added to its delivery (S240): what would find what the writing still
/// lacks, run at once before it writes again. With a tool round beside the delivery, the delivery is the
/// second branch of `anyOf`.
pub fn with_pass_lookups(schema: &mut Value, tools: &[ToolOffer], most: u32) {
    let delivery = match schema.get_mut("anyOf").and_then(Value::as_array_mut) {
        Some(branches) => branches.last_mut(),
        None => Some(schema),
    };
    if let Some(d) = delivery {
        d["properties"]["lookups"] = lookups_schema(tools, most);
        if let Some(required) = d["required"].as_array_mut() {
            required.push(json!("lookups"));
        }
    }
}

/// The schema of a research task's plan step (S082): the plan's own fields, the seed queries and the
/// sources that bear. The kind is settled before an inquiry is planned, so it never chooses one.
pub fn research_plan_schema(tools: &[ToolOffer], lookups: Option<u32>) -> Value {
    let mut schema = plan_schema(tools, false, lookups);
    let list = json!({ "type": "array", "items": { "type": "string" } });
    schema["properties"]["queries"] = list.clone();
    schema["properties"]["sources"] = list;
    let field = if lookups.is_some() {
        "lookups"
    } else {
        "tools"
    };
    schema["required"] = json!(["approach", "look_for", field, "parts", "queries", "sources"]);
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

/// The notes a reply cut short had finished (S032): the longest beginning of it that ends a whole note
/// and reads as notes once its list is closed. None when not one note was finished.
pub(crate) fn notes_so_far(text: &str) -> Option<PartNotes> {
    let text = text.trim_start();
    text.rmatch_indices('}').find_map(|(at, _)| {
        let head = text.get(..=at)?;
        serde_json::from_str::<PartNotes>(&format!("{head}]}}"))
            .ok()
            .filter(|n| !n.notes.is_empty())
    })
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
            part: None,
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
            Ok(Reply::Deliver {
                delivery: Delivery::Answer { .. },
                ..
            })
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
        let (calls, delivery) = (&open["anyOf"][0], &open["anyOf"][1]);
        assert_eq!(calls["properties"]["step"]["enum"], json!(["call_tools"]));
        assert_eq!(
            calls["properties"]["calls"]["items"]["properties"]["name"]["enum"],
            json!(["neighbourhood"])
        );
        // Each step must carry what it is for: a call at least, or the claims and caveats.
        assert_eq!(calls["required"], json!(["step", "calls"]));
        assert_eq!(calls["properties"]["calls"]["minItems"], json!(1));
        assert_eq!(
            delivery["properties"]["step"]["enum"],
            json!(["final_answer"])
        );
        assert_eq!(delivery["required"], json!(["step", "claims", "caveats"]));
        assert!(delivery["properties"].get("calls").is_none());
        let closed = turn_schema(TaskKind::Answer, &tools(), false);
        assert_eq!(
            closed["properties"]["step"]["enum"],
            json!(["final_answer"])
        );
        assert!(closed["properties"].get("calls").is_none());
        assert_eq!(closed["required"], json!(["step", "claims", "caveats"]));
    }
}
