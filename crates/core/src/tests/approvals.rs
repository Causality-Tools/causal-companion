//! Approvals in the loop: a tool whose class asks waits for the person's answer; read tools never ask.

use serde_json::{Value, json};

use super::drive_full;
use crate::*;

fn input() -> RunInput {
    let mut i = RunInput::new(TaskKind::Answer, "What changed on the supplier's site?");
    let offer = |name: &str, class: ToolClass| ToolOffer {
        name: name.into(),
        description: "A tool.".into(),
        schema: json!({
            "type": "object",
            "properties": { "query": { "type": "string" } },
            "required": ["query"],
            "additionalProperties": false
        }),
        class,
    };
    i.tools = vec![
        offer("web_search", ToolClass::B),
        offer("search_project", ToolClass::A),
    ];
    i.limits.plan = false;
    i
}

const BOTH: &str = r#"{"step":"call_tools","calls":[{"name":"web_search","args":{"query":"supplier news"},"why":"see what was reported"},{"name":"search_project","args":{"query":"supplier"},"why":"find the supplier"}]}"#;
const ANSWER: &str = r#"{"step":"final_answer","claims":[{"text":"The supplier was named.","cites":["ev_1"]}],"caveats":[]}"#;

fn found(_name: &str, _args: &Value) -> ToolOutput {
    ToolOutput {
        text: "{0} the supplier".into(),
        shown: vec![Shown {
            kind: HandleKind::Evidence,
            key: "doc-1:0-12".into(),
        }],
        meter: Meter::default(),
    }
}

fn effects(log: &RunLog) -> Vec<&Effect> {
    log.turns.iter().flat_map(|t| t.effects.iter()).collect()
}

#[test]
fn an_asking_tool_waits_for_the_yes_and_carries_it_and_a_read_tool_never_asks() {
    let log = drive_full(input(), &[BOTH, ANSWER], found, |_| Answer::Allowed);
    let all = effects(&log);
    let asks: Vec<(EffectId, &str)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Ask {
                id, tool, class, ..
            } => {
                assert_eq!(*class, ToolClass::B);
                Some((*id, tool.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].1, "web_search");
    assert!(all.iter().any(|e| matches!(e, Effect::Emit(Frame::ApprovalNeeded { tool, words, .. })
        if tool == "web_search" && words == "Use web_search with {\"query\":\"supplier news\"}. Why: see what was reported.")));
    let tools: Vec<(&str, Option<EffectId>)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { name, approval, .. } => Some((name.as_str(), *approval)),
            _ => None,
        })
        .collect();
    assert_eq!(
        tools,
        [("search_project", None), ("web_search", Some(asks[0].0))]
    );
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

#[test]
fn a_refusal_is_told_to_the_model_and_kept_as_a_step() {
    let log = drive_full(input(), &[BOTH, ANSWER], found, |_| Answer::Refused {
        words: "Not today.".into(),
    });
    let all = effects(&log);
    let ran: Vec<&str> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ran, ["search_project"]);
    assert!(
        all.iter().any(
            |e| matches!(e, Effect::Record(r) if r.reason == "web_search refused: Not today.")
        )
    );
    let told = all.iter().any(|e| matches!(e, Effect::Model { prompt, .. } if prompt.contains(
        "You were not allowed to run web_search({\"query\":\"supplier news\"}). The person said: Not today. Take another way if there is one."
    )));
    assert!(told);
}

#[test]
fn with_nobody_to_ask_the_run_ends_needing_approval() {
    let log = drive_full(input(), &[BOTH, ANSWER], found, |_| Answer::Unattended);
    let Some(outcome @ Outcome::NeedsApproval { tool, .. }) = &log.outcome else {
        panic!("expected needs approval, got {:?}", log.outcome);
    };
    assert_eq!(tool, "web_search");
    assert_eq!(outcome.ending(), Ending::NeedsApproval);
    assert_eq!(
        outcome.words(),
        "Stopped: web_search needs your approval, and nobody was there to give it. Run the task where you can approve it."
    );
}
