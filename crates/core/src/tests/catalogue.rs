//! The progressive catalogue in the loop (S078): a call through `call` asks by the class of the add-on
//! tool it names, one naming no such tool is corrected in a line, and what a search finds is shown with
//! the tools' results, so the prompt's tool block and the turn's schema never change within a run.

use serde_json::{Value, json};

use super::drive_full;
use crate::*;

fn offer(name: &str, class: ToolClass, schema: Value) -> ToolOffer {
    ToolOffer {
        name: name.into(),
        description: format!("The tool {name}."),
        schema,
        class,
    }
}

fn day_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "day": { "type": "string" } },
        "required": ["day"],
        "additionalProperties": false
    })
}

/// A run with the two meta-tools it needs here and two add-on tools reachable through `call` only, as
/// past the catalogue's switch: one at class (b), one that destroys at class (c).
fn input() -> RunInput {
    let mut i = RunInput::new(TaskKind::Answer, "Will it rain today?");
    // Lookups chosen round by round: the parked way (S238).
    i.limits.at_once = false;
    i.tools = vec![
        offer(
            "search_extensions",
            ToolClass::A,
            json!({
                "type": "object",
                "properties": { "query": { "type": "string" } },
                "required": ["query"],
                "additionalProperties": false
            }),
        ),
        offer(
            CALL_TOOL,
            ToolClass::B,
            json!({
                "type": "object",
                "properties": { "tool": { "type": "string" }, "args": { "type": "object" } },
                "required": ["tool", "args"],
                "additionalProperties": false
            }),
        ),
    ];
    i.callable = vec![
        offer("forecast", ToolClass::B, day_schema()),
        offer("wipe_notes", ToolClass::C, day_schema()),
    ];
    i.limits.plan = false;
    i
}

const ANSWER: &str = r#"{"step":"final_answer","claims":[],"caveats":["Nothing was cited."]}"#;

fn quiet(_name: &str, _args: &Value) -> ToolOutput {
    ToolOutput {
        text: "Done.".into(),
        shown: vec![],
        meter: Meter::default(),
    }
}

fn effects(log: &RunLog) -> Vec<&Effect> {
    log.turns.iter().flat_map(|t| t.effects.iter()).collect()
}

fn prompts(log: &RunLog) -> Vec<(&str, &Value)> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Model {
                prompt,
                schema: Some(schema),
                ..
            } => Some((prompt.as_str(), schema)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_call_through_call_is_classed_by_the_tool_it_names() {
    let i = input();
    let class = |tool: &str| i.class_of(CALL_TOOL, &json!({"tool": tool, "args": {}}));
    assert_eq!(class("forecast"), ToolClass::B);
    assert_eq!(class("wipe_notes"), ToolClass::C);
    assert_eq!(class(" wipe_notes "), ToolClass::C, "its name read trimmed");
    // One naming no add-on tool is refused before it runs, and asks at class (b) meanwhile.
    assert_eq!(class("nothing_here"), ToolClass::B);
    assert_eq!(i.class_of(CALL_TOOL, &json!({})), ToolClass::B);
    // An add-on tool the catalogue lists at class (a) still asks at class (b) through `call`.
    let mut low = input();
    low.callable[0].class = ToolClass::A;
    assert_eq!(
        low.class_of(CALL_TOOL, &json!({"tool": "forecast", "args": {}})),
        ToolClass::B
    );
    // `call` not offered: the call is refused as any unoffered tool's is.
    let mut none = input();
    none.tools.retain(|t| t.name != CALL_TOOL);
    assert_eq!(
        none.class_of(CALL_TOOL, &json!({"tool": "wipe_notes"})),
        ToolClass::A
    );
}

#[test]
fn calls_through_call_ask_as_class_c_and_class_b_by_their_tools() {
    let both = r#"{"step":"call_tools","calls":[{"name":"call","args":{"tool":"wipe_notes","args":{"day":"today"}},"why":"clear the old notes"},{"name":"call","args":{"tool":"forecast","args":{"day":"today"}},"why":"the forecast"}]}"#;
    let log = drive_full(input(), &[both, ANSWER], quiet, |_| Answer::Allowed);
    let mut asked: Vec<(String, ToolClass)> = effects(&log)
        .iter()
        .filter_map(|e| match e {
            Effect::Ask {
                tool, class, args, ..
            } => Some((
                format!("{tool}:{}", args["tool"].as_str().unwrap_or("")),
                *class,
            )),
            _ => None,
        })
        .collect();
    asked.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        asked,
        [
            ("call:forecast".to_string(), ToolClass::B),
            ("call:wipe_notes".to_string(), ToolClass::C)
        ]
    );
    let ran = effects(&log)
        .iter()
        .filter(|e| matches!(e, Effect::Tool { name, .. } if name == CALL_TOOL))
        .count();
    assert_eq!(ran, 2);
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

#[test]
fn a_call_of_no_add_on_tool_or_with_bad_arguments_is_corrected_in_a_line() {
    let unknown = r#"{"step":"call_tools","calls":[{"name":"call","args":{"tool":"umbrella","args":{}},"why":"look"}]}"#;
    let bad = r#"{"step":"call_tools","calls":[{"name":"call","args":{"tool":"forecast","args":{"when":"today"}},"why":"look"}]}"#;
    let log = drive_full(input(), &[unknown, bad, ANSWER], quiet, |_| Answer::Allowed);
    assert!(
        !effects(&log)
            .iter()
            .any(|e| matches!(e, Effect::Tool { .. } | Effect::Ask { .. })),
        "nothing ran or asked"
    );
    let all = prompts(&log);
    assert!(all[1].0.contains(
        "call: there is no add-on tool called umbrella; search_extensions finds the ones there are."
    ));
    assert!(all[2].0.contains("call: forecast: day is missing."));
}

#[test]
fn what_a_search_finds_comes_after_the_tool_block_which_never_changes() {
    let search = r#"{"step":"call_tools","calls":[{"name":"search_extensions","args":{"query":"rain"},"why":"find a forecast tool"}]}"#;
    let call = r#"{"step":"call_tools","calls":[{"name":"call","args":{"tool":"forecast","args":{"day":"today"}},"why":"the forecast"}]}"#;
    const FOUND: &str = "Add-on tools that match: - forecast (class (b)): The tool forecast.";
    let tool = |name: &str, _args: &Value| ToolOutput {
        text: if name == "search_extensions" {
            FOUND.into()
        } else {
            "Rain by noon.".into()
        },
        shown: vec![],
        meter: Meter::default(),
    };
    let log = drive_full(input(), &[search, call, ANSWER], tool, |_| Answer::Allowed);
    let all = prompts(&log);
    assert!(all.len() >= 3);
    let block = |p: &str| p.split("\n\n").next().unwrap_or_default().to_string();
    let first = block(all[0].0);
    assert!(first.starts_with("Tools you may call:\n"));
    assert_eq!(first.lines().count(), 3, "the meta-tools alone: {first}");
    for (prompt, schema) in &all[1..] {
        assert_eq!(
            block(prompt),
            first,
            "the tool block is byte for byte the same"
        );
        assert!(!block(prompt).contains("forecast"));
        let fixed: &str = prompt.split("What the tools showed:").next().unwrap_or("");
        assert!(
            !fixed.contains(FOUND),
            "what was found is after the fixed start"
        );
        assert!(prompt.contains(FOUND));
        if prompt.contains("Tool rounds left") {
            assert_eq!(*schema, all[0].1, "the turn's schema is the same");
        }
    }
    assert!(
        effects(&log)
            .iter()
            .any(|e| matches!(e, Effect::Tool { name, args, .. } if name == CALL_TOOL && args["tool"] == "forecast"))
    );
}
