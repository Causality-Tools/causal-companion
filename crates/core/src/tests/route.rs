//! Routing the task kind with a System One choice (S031): confident routing, a fallback below the
//! line, shadow mode, no decision model, and no acting without a calibrated line (S021).

use std::collections::BTreeMap;

use crate::*;

const DRAFTED: &str =
    r#"{"title":"The delay","sections":[{"heading":"Cause","claims":[]}],"caveats":[]}"#;
const ANSWERED: &str = r#"{"claims":[],"caveats":[]}"#;

fn input(route: RouteMode) -> RunInput {
    let mut i = RunInput::new(
        TaskKind::Answer,
        "Write up what led to the delay as a short report.",
    );
    i.route = route;
    i
}

/// A line calibrated on invented labels that routes once the confidence passes `confidence`: forty
/// tasks whose kind the person corrected, each with a doubt just over the line (S021).
fn acting_above(confidence: u16) -> Calibrated {
    let doubt = 1000 - confidence + MARGIN;
    calibrate((0..MIN_KEPT).map(|_| (doubt, Label::Kept)))
        .line
        .expect("calibrated")
}

fn chose(kind: &str, confidence: f64) -> Decision {
    let p: BTreeMap<String, f64> = [
        ("answer", 0.1),
        ("draft", 0.8),
        ("general", 0.05),
        ("research", 0.05),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), *v))
    .collect();
    Decision::choice(kind, &p, confidence)
}

/// Drives a run: the decision answers the route, then each model reply in turn.
fn drive(input: RunInput, decision: Decision, replies: &[&str]) -> RunLog {
    let mut run = Run::start(input.clone());
    let mut log = RunLog::new(input);
    let mut replies = replies.iter();
    loop {
        match run.next() {
            Next::Done(o) => {
                log.outcome = Some(o);
                return log;
            }
            Next::Effects(effects) => {
                let results: Vec<EffectResult> = effects
                    .iter()
                    .filter_map(|e| match e {
                        Effect::Decide { id, .. } => Some(EffectResult::Decided {
                            id: *id,
                            decision: decision.clone(),
                        }),
                        Effect::Model { id, .. } => Some(EffectResult::Model {
                            id: *id,
                            reply: ModelReply {
                                moved: None,
                                text: replies.next().copied().unwrap_or("{}").into(),
                                meter: Meter::default(),
                            },
                        }),
                        _ => None,
                    })
                    .collect();
                run.feed(results.clone());
                log.turns.push(Turn { effects, results });
            }
        }
    }
}

fn route_record(log: &RunLog) -> StepRecord {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .find_map(|e| match e {
            Effect::Record(r) if r.operation == Operation::Route => Some(r.clone()),
            _ => None,
        })
        .expect("a route step")
}

#[test]
fn a_confident_choice_routes_the_run_and_is_kept_with_its_probabilities() {
    let log = drive(
        input(RouteMode::Act {
            line: acting_above(700),
        }),
        chose("draft", 0.82),
        &[DRAFTED],
    );
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Document { .. },
            ..
        })
    ));
    let first = &log.turns[0].effects;
    assert!(
        matches!(&first[1], Effect::Decide { question: Question::Choice { criteria, .. }, .. } if criteria.len() == 4)
    );
    let r = route_record(&log);
    assert_eq!(
        r.reason,
        "System One chose draft with confidence 0.820 (answer 0.100, draft 0.800, general 0.050, research 0.050): routed as draft"
    );
    assert!(matches!(
        r.decision,
        Some(Decision::Choice {
            confidence: 820,
            ..
        })
    ));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

#[test]
fn below_the_line_the_kind_given_stands_and_with_a_plan_the_planner_chooses() {
    let log = drive(
        input(RouteMode::Act {
            line: acting_above(900),
        }),
        chose("draft", 0.82),
        &[ANSWERED],
    );
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Answer { .. },
            ..
        })
    ));
    assert!(
        route_record(&log)
            .reason
            .ends_with("below the line, so the kind given stands (answer)")
    );

    let mut i = input(RouteMode::Act {
        line: acting_above(900),
    });
    i.tools = vec![ToolOffer {
        name: "resolve".into(),
        description: "Finds a name.".into(),
        schema: serde_json::json!({"type": "object", "properties": {"name": {"type": "string"}}}),
        class: ToolClass::A,
    }];
    let plan = r#"{"approach":"Draft it from the graph.","look_for":["the delay"],"tools":["resolve"],"kind":"draft"}"#;
    let log = drive(i, chose("draft", 0.82), &[plan, DRAFTED]);
    let schemas: Vec<&serde_json::Value> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model {
                schema: Some(s), ..
            } => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(schemas[0]["required"][4], "kind");
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Document { .. },
            ..
        })
    ));
}

#[test]
fn in_shadow_or_with_no_model_the_decision_is_recorded_and_the_kind_given_stands() {
    let log = drive(input(RouteMode::Shadow), chose("draft", 0.99), &[ANSWERED]);
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Answer { .. },
            ..
        })
    ));
    assert!(
        route_record(&log)
            .reason
            .starts_with("shadow: System One chose draft with confidence 0.990")
    );

    let log = drive(
        input(RouteMode::Act {
            line: acting_above(700),
        }),
        Decision::Absent,
        &[ANSWERED],
    );
    assert_eq!(
        route_record(&log).reason,
        "no decision model is present, so the kind given stands (answer)"
    );
}

#[test]
fn routing_off_asks_no_decision() {
    let log = drive(input(RouteMode::Off), chose("draft", 0.99), &[ANSWERED]);
    let decided = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .any(|e| matches!(e, Effect::Decide { .. }));
    assert!(!decided);
}

#[test]
fn probabilities_become_exact_thousandths() {
    assert_eq!(permille(0.8204), 820);
    assert_eq!(permille(1.7), 1000);
    assert_eq!(permille(-0.2), 0);
    assert_eq!(permille(f64::NAN), 0);
}

#[test]
fn routing_cannot_act_on_a_line_no_labels_drew() {
    let mut i = input(RouteMode::Act {
        line: acting_above(700),
    });
    let json = serde_json::to_value(&i).expect("written");
    assert_eq!(
        serde_json::from_value::<RunInput>(json.clone()).ok(),
        Some(i.clone())
    );
    let mut forged = json;
    forged["route"]["line"] = serde_json::json!({"line": 300, "lowest_kept": 350, "kept": 1});
    assert!(serde_json::from_value::<RunInput>(forged).is_err());
    i.route = RouteMode::Shadow;
    assert!(
        route_record(&drive(i, chose("draft", 0.99), &[ANSWERED]))
            .reason
            .starts_with("shadow: ")
    );
}
