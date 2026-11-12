//! Covering every part of the question: the plan splits it, rounds steer to the parts with nothing yet,
//! and the delivery answers each part or names the one it could not.

use serde_json::{Value, json};

use super::drive_with;
use crate::*;

fn input(rounds: u32) -> RunInput {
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
    i.limits.tool_rounds = rounds;
    i
}

const PLAN: &str = r#"{"approach":"Find the causes, then the decision.","look_for":[],"tools":["resolve"],
  "parts":[{"part":"what led to the delay","look_for":["causes"]},{"part":"who decided it","look_for":["decision","decided"]}]}"#;

fn shown(kind: HandleKind, key: &str) -> Shown {
    Shown {
        kind,
        key: key.into(),
    }
}

/// The graph: the delay and its cause are there; the decision is there only when `decided` is true.
fn graph(decided: bool) -> impl Fn(&str, &Value) -> ToolOutput {
    move |_name, args| {
        let name = args["name"].as_str().unwrap_or_default();
        let (text, shown) = if name == "delay" {
            (
                "{0} missed delivery --CAUSED--> {1} the delay, quoted in {2}",
                vec![
                    shown(HandleKind::Node, "n-miss"),
                    shown(HandleKind::Edge, "n-miss|CAUSED|n-delay"),
                    shown(HandleKind::Evidence, "doc-10:1071-1129"),
                ],
            )
        } else if decided {
            (
                "{0} Helen Okafor: \"The decision to postpone was mine.\"",
                vec![shown(HandleKind::Evidence, "doc-12:352-385")],
            )
        } else {
            ("nothing found", vec![])
        };
        ToolOutput {
            text: text.into(),
            shown,
            meter: Meter::default(),
        }
    }
}

fn models(log: &RunLog) -> Vec<(String, Value)> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model { prompt, schema, .. } => {
                Some((prompt.clone(), schema.clone().unwrap_or_default()))
            }
            _ => None,
        })
        .collect()
}

fn caveats(log: &RunLog) -> Vec<String> {
    match &log.outcome {
        Some(Outcome::Delivered { delivery, .. }) => delivery.caveats().to_vec(),
        other => panic!("expected a delivery, got {other:?}"),
    }
}

#[test]
fn a_run_chasing_part_one_is_steered_to_part_two_and_answers_both() {
    let round_1 = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"delay"},"why":"the delay","part":1}]}"#;
    let round_2 = r#"{"step":"call_tools","calls":[
      {"name":"resolve","args":{"name":"supplier"},"why":"more causes","part":1},
      {"name":"resolve","args":{"name":"the decision"},"why":"who decided","part":2}]}"#;
    let answer = r#"{"step":"final_answer","claims":[
      {"text":"The missed delivery led to the delay.","cites":["E1","ev_1"],"part":1},
      {"text":"Helen Okafor decided to postpone.","cites":["ev_2"],"part":2}],"caveats":[],"gaps":[]}"#;
    let chase = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"delay"},"why":"more on the delay","part":1}]}"#;
    let log = drive_with(
        input(3),
        &[PLAN, round_1, chase, round_2, answer],
        graph(true),
    );
    let m = models(&log);
    assert!(m[1].0.contains("Parts of the question:\n1. what led to the delay: nothing found yet. Look for: causes\n2. who decided it: nothing found yet. Look for: decision; decided\nLabel each call with the part it is for."));
    assert!(m[2].0.contains("1. what led to the delay: 3 found so far"));
    assert_eq!(
        m[2].1["anyOf"][0]["properties"]["calls"]["items"]["properties"]["part"]["enum"],
        json!([1, 2])
    );
    assert!(m[3].0.contains("Rounds are running low: spend this round on part 2 (who decided it), which has nothing yet."));
    assert_eq!(
        m[3].1["anyOf"][0]["properties"]["calls"]["items"]["properties"]["part"]["enum"],
        json!([2])
    );
    assert!(m[4].0.contains("resolve did not run: with few rounds left, every call must be for part 2 (who decided it), which has nothing yet."));
    assert!(
        m[4].0
            .contains("Answer every part: label each claim with its part")
    );
    let ran = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter(|e| matches!(e, Effect::Tool { .. }))
        .count();
    assert_eq!(ran, 3, "the part-1 call in the steered round did not run");
    assert!(
        matches!(&log.outcome, Some(Outcome::Delivered { verification, delivery, .. })
        if verification.verified && delivery.claims().len() == 2)
    );
    assert!(caveats(&log).is_empty());
    let Some(Outcome::Delivered { reading, .. }) = &log.outcome else {
        panic!("expected a delivery");
    };
    assert_eq!(
        reading.searched_only,
        ["doc-10:1071-1129", "doc-12:352-385"]
    );
    assert_eq!(
        reading.words(),
        "Worked from the project's map: 2 places in the map and 2 passages; nothing was given with the question."
    );
}

#[test]
fn a_part_with_no_material_is_sent_back_once_then_named_in_a_caveat() {
    let round_1 = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"delay"},"why":"the delay","part":1}]}"#;
    let early = r#"{"step":"final_answer","claims":[{"text":"The missed delivery led to the delay.","cites":["E1"],"part":1}],"caveats":[],"gaps":[]}"#;
    let round_2 = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"the decision"},"why":"who decided","part":2}]}"#;
    let log = drive_with(
        input(3),
        &[PLAN, round_1, early, round_2, early],
        graph(false),
    );
    let m = models(&log);
    assert!(m[3].0.contains("Not yet: nothing has been found for part 2 (who decided it). Look into it with the tools first"));
    assert_eq!(
        caveats(&log),
        [
            "This answer does not cover part 2 of the question, who decided it: nothing the run read answers it."
        ]
    );

    let named = r#"{"step":"final_answer","claims":[{"text":"The missed delivery led to the delay.","cites":["E1"],"part":1}],"caveats":[],
      "gaps":[{"part":2,"words":"the project does not say who decided."}]}"#;
    let log = drive_with(
        input(3),
        &[PLAN, round_1, early, round_2, named],
        graph(false),
    );
    assert_eq!(
        caveats(&log),
        [
            "Part 2 of the question, who decided it, is not answered: the project does not say who decided."
        ]
    );
}

#[test]
fn a_part_named_as_a_gap_that_a_standing_claim_answers_is_answered_in_part() {
    let round_1 = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"delay"},"why":"the delay","part":1}]}"#;
    let round_2 = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"the decision"},"why":"who decided","part":2}]}"#;
    let both = r#"{"step":"final_answer","claims":[{"text":"The missed delivery led to the delay.","cites":["E1"],"part":1}],"caveats":[],
      "gaps":[{"part":1,"words":"the project does not say why the delivery was missed."},{"part":2,"words":"the project does not say who decided."}]}"#;
    let log = drive_with(
        input(3),
        &[PLAN, round_1, round_2, both, both],
        graph(false),
    );
    assert_eq!(
        caveats(&log),
        [
            "Part 1 of the question, what led to the delay, is answered only in part: the project does not say why the delivery was missed.",
            "Part 2 of the question, who decided it, is not answered: the project does not say who decided."
        ]
    );
}

#[test]
fn a_part_answered_only_by_a_dropped_claim_is_named_as_not_covered() {
    let round_1 = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"delay"},"why":"the delay","part":1}]}"#;
    let round_2 = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"the decision"},"why":"who decided","part":2}]}"#;
    let made_up = r#"{"step":"final_answer","claims":[
      {"text":"The missed delivery led to the delay.","cites":["E1"],"part":1},
      {"text":"The board decided.","cites":["ev_9"],"part":2}],"caveats":[],"gaps":[]}"#;
    let log = drive_with(
        input(2),
        &[PLAN, round_1, round_2, made_up, made_up],
        graph(true),
    );
    let c = caveats(&log);
    assert!(
        c.iter()
            .any(|w| w.starts_with("Left out because nothing read backs it"))
    );
    assert!(c.iter().any(|w| w == "This answer does not cover part 2 of the question, who decided it: nothing the run read answers it."));
}

#[test]
fn a_claim_naming_someone_its_cited_text_does_not_mention_is_warned_beside_verified() {
    let mut i = input(2);
    i.limits.plan = false;
    let unnamed = |_: &str, _: &Value| ToolOutput {
        text: "{0} 12-director-correction.md: \"The decision to postpone was mine.\"".into(),
        shown: vec![shown(HandleKind::Evidence, "doc-12:352-385")],
        meter: Meter::default(),
    };
    let call = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"decision"},"why":"who decided"}]}"#;
    let answer = r#"{"step":"final_answer","claims":[{"text":"Helen Okafor made the decision to postpone.","cites":["ev_1"]}],"caveats":[]}"#;
    let log = drive_with(i, &[call, answer], unnamed);
    let Some(Outcome::Delivered {
        verification,
        delivery,
        ..
    }) = &log.outcome
    else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert!(verification.verified, "a warning never changes verified");
    assert_eq!(delivery.claims().len(), 1, "and never drops the claim");
    assert_eq!(
        verification.warnings,
        [Warning {
            claim: 0,
            words:
                "Claim 1 names Helen Okafor, but none of the sources it cites mentions that name."
                    .into(),
            name: Some("Helen Okafor".into()),
        }]
    );
}

#[test]
fn a_walk_of_the_map_counts_places_and_passages_in_their_documents() {
    let places: Vec<String> = (1..=12).map(|n| format!("n-{n}")).collect();
    let passages: Vec<String> = (0..20)
        .map(|n| format!("span:doc-{}:{}:{}", n % 3, n * 10, n * 10 + 9))
        .collect();
    let r = Reading {
        places: places.clone(),
        searched_only: passages,
        ..Reading::default()
    };
    assert_eq!(
        r.words(),
        "Worked from the project's map: 12 places in the map and 20 passages in 3 documents; nothing was given with the question."
    );
    let walk_only = Reading {
        places: places[..3].to_vec(),
        ..Reading::default()
    };
    assert_eq!(
        walk_only.words(),
        "Worked from the project's map: 3 places in the map; nothing was given with the question."
    );
    assert_eq!(
        Reading::default().words(),
        "Nothing was read: nothing was given with the question, and the tools reached nothing."
    );
}

#[test]
fn handles_written_into_a_claims_text_are_taken_out_and_said() {
    let mut i = input(2);
    i.limits.plan = false;
    let call = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"delay"},"why":"the delay"}]}"#;
    let answer = r#"{"step":"final_answer","claims":[{"text":"The causal map records the missed delivery (N1) behind the delay.","cites":["E1","ev_1"]}],"caveats":[]}"#;
    let log = drive_with(i, &[call, answer], graph(true));
    let Some(Outcome::Delivered {
        delivery,
        verification,
        ..
    }) = &log.outcome
    else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert_eq!(
        delivery.claims()[0].text,
        "The causal map records the missed delivery behind the delay."
    );
    assert!(verification.verified);
    assert_eq!(
        verification.warnings,
        [Warning {
            claim: 0,
            words: "Claim 1 had N1 written into its text; taken out, since handles belong only in its sources.".into(),
            name: None,
        }]
    );
}

#[test]
fn handles_written_into_a_caveat_are_taken_out() {
    let mut i = input(2);
    i.limits.plan = false;
    let call = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"delay"},"why":"the delay"}]}"#;
    let answer = r#"{"step":"final_answer","claims":[{"text":"The missed delivery was behind the delay.","cites":["E1","ev_1"]}],"caveats":["Who decided is not spelled out (ev_1, N1)."]}"#;
    let log = drive_with(i, &[call, answer], graph(true));
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert_eq!(delivery.caveats(), ["Who decided is not spelled out."]);
}
