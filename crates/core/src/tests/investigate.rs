//! Investigating what a first answer says is missing (S035): sent once to look, with rounds of its
//! own, and what was read says so.

use serde_json::{Value, json};

use super::drive_with;
use crate::*;

const PLAN: &str = r#"{"approach":"Find the causes, then the decision.","look_for":[],"tools":["resolve"],
  "parts":[{"part":"what led to the delay","look_for":["causes"]},{"part":"who decided it","look_for":["decision"]}]}"#;

fn input(material: bool) -> RunInput {
    let mut i = RunInput::new(
        TaskKind::Answer,
        "What led to the delay, and who decided it?",
    );
    // Lookups chosen round by round: the parked way (S238).
    i.limits.at_once = false;
    i.tools = vec![ToolOffer {
        name: "resolve".into(),
        description: "Finds a name in the graph.".into(),
        schema: json!({
            "type": "object",
            "properties": { "name": { "type": "string" } },
            "required": ["name"],
            "additionalProperties": false
        }),
        class: ToolClass::A,
    }];
    if material {
        i.material = vec![Material {
            kind: HandleKind::Evidence,
            key: "span:doc-1:0:40".into(),
            text: "The supplier missed the March delivery.".into(),
        }];
    }
    i
}

fn found(_name: &str, _args: &Value) -> ToolOutput {
    ToolOutput {
        text: "{0} Helen Okafor decided.".into(),
        shown: vec![Shown {
            kind: HandleKind::Evidence,
            key: "span:doc-2:0:20".into(),
        }],
        meter: Meter::default(),
    }
}

const WITH_GAP: &str = r#"{"step":"final_answer","claims":[{"text":"The supplier was late.","cites":["ev_1"],"part":1}],"caveats":[],
  "gaps":[{"part":2,"words":"who took the decision."}]}"#;
const CALL: &str = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"the decision"},"why":"who decided","part":2}]}"#;
const DONE: &str = r#"{"step":"final_answer","claims":[{"text":"The supplier was late.","cites":["ev_1"],"part":1},{"text":"Helen Okafor decided.","cites":["ev_2"],"part":2}],"caveats":[],"gaps":[]}"#;

fn prompts(log: &RunLog) -> Vec<String> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model {
                role: Role::Planner,
                prompt,
                ..
            } => Some(prompt.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_first_answer_naming_a_gap_is_sent_once_to_look_and_then_answers() {
    // The first answer meets the push-back for parts with nothing found; the second, naming a gap,
    // is sent to look for it.
    let log = drive_with(input(true), &[PLAN, WITH_GAP, WITH_GAP, CALL, DONE], found);
    let p = prompts(&log);
    assert!(
        p.iter().any(|x| x.contains("Before you answer, look for what you say is missing: who took the decision. Find it in the project with the tools")),
        "{p:?}"
    );
    assert!(
        p.iter()
            .any(|x| x.contains("You have 3 tool rounds for it"))
    );
    match &log.outcome {
        Some(Outcome::Delivered {
            delivery, reading, ..
        }) => {
            assert_eq!(delivery.claims().len(), 2);
            assert!(reading.investigated);
            assert!(
                reading
                    .words()
                    .contains(" Then it looked into what its first answer said was missing."),
                "{}",
                reading.words()
            );
        }
        other => panic!("expected a delivery, got {other:?}"),
    }
}

#[test]
fn the_follow_up_has_its_own_rounds_then_must_answer() {
    let replies = [PLAN, WITH_GAP, WITH_GAP, CALL, CALL, CALL, CALL, DONE];
    let log = drive_with(input(true), &replies, found);
    let tool_calls = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter(|e| matches!(e, Effect::Tool { .. }))
        .count();
    // Three rounds at most (the last one's call may be refused by the steering to the part with
    // nothing found yet), then it must answer.
    assert!((1..=3).contains(&tool_calls), "{tool_calls}");
    let p = prompts(&log);
    assert!(
        p.last().unwrap().contains("No more tool calls"),
        "{}",
        p.last().unwrap()
    );
}

#[test]
fn a_run_with_no_material_is_not_sent_to_look() {
    let log = drive_with(input(false), &[PLAN, WITH_GAP, WITH_GAP, WITH_GAP], found);
    let p = prompts(&log);
    assert!(
        !p.iter()
            .any(|x| x.contains("Before you answer, look for what you say is missing"))
    );
}
