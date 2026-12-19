//! Routing the task kind with a System One choice (S031): confident routing, a fallback short of the
//! line, the 1 in 20 sample, shadow mode, no decision model, and no acting without a calibrated line
//! (S021).

use std::collections::BTreeMap;

use crate::*;

const DRAFTED: &str = r#"{"title":"The delay","sections":[{"heading":"Cause","paragraphs":[]}],"missing":[],"caveats":[]}"#;
const ANSWERED: &str = r#"{"claims":[],"caveats":[]}"#;

fn input(route: RouteMode) -> RunInput {
    let mut i = RunInput::new(TaskKind::Answer, &task(false));
    i.route = route;
    i
}

/// An invented task that is, or is not, in routing's 1 in 20 sample (S021).
fn task(sampled: bool) -> String {
    (0..)
        .map(|n| format!("Write up what led to delay {n} as a short report."))
        .find(|t| crate::sampled(&route_item(t)) == sampled)
        .expect("a task")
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
        matches!(&first[1], Effect::Decide { question: Question::Choice { criteria, .. }, .. } if criteria.len() == 9)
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
    assert!(
        r.routed,
        "the choice set the run's kind, and its step says so"
    );
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

#[test]
fn short_of_the_line_the_kind_given_stands_and_with_a_plan_the_planner_chooses() {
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
            .ends_with(": not sure enough for its line, so the kind given stands (answer)")
    );
    assert!(
        !route_record(&log).routed,
        "a choice not taken is not kept as one"
    );
    assert!(
        !route_record(&log).sampled,
        "short of the line is not the sample"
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
    // Unsure again when asked again (S421), so the planner chooses.
    let log = drive_by(
        i,
        |q| match q {
            Question::Choice { instructions, .. } if instructions == ROUTE_AGAIN => {
                gave("draft", 0.6)
            }
            _ => chose("draft", 0.82),
        },
        &[plan, DRAFTED],
    );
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

/// S073: a change is made only by the kind given. A System One sure it is one, and a planner that
/// writes it as the kind, each leave the kind given.
#[test]
fn neither_routing_nor_the_planner_makes_a_change() {
    let log = drive(
        input(RouteMode::Act {
            line: acting_above(900),
        }),
        chose("change", 0.99),
        &[ANSWERED],
    );
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Answer { .. },
            ..
        })
    ));
    assert!(!route_record(&log).routed);

    let mut i = input(RouteMode::Act {
        line: acting_above(900),
    });
    i.tools = vec![ToolOffer {
        name: "resolve".into(),
        description: "Finds a name.".into(),
        schema: serde_json::json!({"type": "object", "properties": {"name": {"type": "string"}}}),
        class: ToolClass::A,
    }];
    let plan =
        r#"{"approach":"Change it.","look_for":["the delay"],"tools":["resolve"],"kind":"change"}"#;
    let log = drive(i, chose("change", 0.82), &[plan, ANSWERED]);
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Answer { .. },
            ..
        })
    ));
    // The plan's kind is held to those a planner may choose.
    assert_eq!(
        plan_schema(&[], true, None)["properties"]["kind"]["enum"],
        serde_json::json!([
            "answer",
            "research",
            "draft",
            "edit",
            "transform",
            "organise",
            "chat"
        ])
    );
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
        route_record(&log).reason.starts_with(
            "learning from your decisions: System One chose draft with confidence 0.990"
        )
    );
    assert!(
        !route_record(&log).routed,
        "in shadow it only records what it would have picked"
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
fn below_the_line_one_task_in_twenty_still_goes_the_slow_way() {
    let sampled = task(true);
    let mut i = input(RouteMode::Act {
        line: acting_above(700),
    });
    i.task.text = sampled.clone();
    let log = drive(i.clone(), chose("draft", 0.82), &[ANSWERED]);
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Answer { .. },
            ..
        })
    ));
    let reason = route_record(&log).reason;
    assert!(
        reason.ends_with(
            ": sure enough to route as draft, but this task is in the 1 in 20 sample, so the kind given stands (answer)"
        ),
        "{reason}"
    );
    assert!(!route_record(&log).routed);
    // S385: the step says it was sampled, so the answer's words never call it unsure.
    assert!(route_record(&log).sampled);
    // The same task is always the sample, and with a plan step the planner chooses.
    assert_eq!(
        route_record(&drive(i.clone(), chose("draft", 0.82), &[ANSWERED])).reason,
        reason
    );
    i.tools = vec![ToolOffer {
        name: "resolve".into(),
        description: "Finds a name.".into(),
        schema: serde_json::json!({"type": "object", "properties": {"name": {"type": "string"}}}),
        class: ToolClass::A,
    }];
    let plan = r#"{"approach":"Draft it from the graph.","look_for":["the delay"],"tools":["resolve"],"kind":"draft"}"#;
    let log = drive(i, chose("draft", 0.82), &[plan, DRAFTED]);
    assert!(
        route_record(&log)
            .reason
            .ends_with("1 in 20 sample, so the planner chooses")
    );
    // A task not in the sample routes on the same choice.
    assert!(
        route_record(&drive(
            input(RouteMode::Act {
                line: acting_above(700),
            }),
            chose("draft", 0.82),
            &[DRAFTED],
        ))
        .reason
        .ends_with(": routed as draft")
    );
    // About 1 in 20 tasks is the sample.
    let n = (0..2000)
        .filter(|k| crate::sampled(&route_item(&format!("Task {k}."))))
        .count();
    assert!((70..=130).contains(&n), "{n} of 2000 sampled");
}

#[test]
fn routing_reads_back_only_a_line_that_holds_together_as_calibration_draws_one() {
    let mut i = input(RouteMode::Act {
        line: acting_above(700),
    });
    let json = serde_json::to_value(&i).expect("written");
    assert_eq!(
        serde_json::from_value::<RunInput>(json.clone()).ok(),
        Some(i.clone())
    );
    // Too few kept, the line not 0.050 below the lowest kept, or a lowest kept at 0.050 or less.
    for line in [
        serde_json::json!({"line": 300, "lowest_kept": 350, "kept": 1}),
        serde_json::json!({"line": 300, "lowest_kept": 350, "kept": 39}),
        serde_json::json!({"line": 300, "lowest_kept": 400, "kept": 40}),
        serde_json::json!({"line": 0, "lowest_kept": 50, "kept": 40}),
    ] {
        let mut forged = json.clone();
        forged["route"]["line"] = line.clone();
        assert!(
            serde_json::from_value::<RunInput>(forged).is_err(),
            "{line}"
        );
    }
    i.route = RouteMode::Shadow;
    assert!(
        route_record(&drive(i, chose("draft", 0.99), &[ANSWERED]))
            .reason
            .starts_with("learning from your decisions: ")
    );
}

/// S184: a task typed into the composer with no kind chosen goes to the planner while System One is in
/// shadow; System One's choice is recorded and acts on nothing. A kind given stands.
#[test]
fn in_shadow_an_open_kind_is_the_planners_to_choose_and_a_given_one_stands() {
    let tools = vec![ToolOffer {
        name: "resolve".into(),
        description: "Finds a name.".into(),
        schema: serde_json::json!({"type": "object", "properties": {"name": {"type": "string"}}}),
        class: ToolClass::A,
    }];
    let plan =
        r#"{"approach":"Talk it through.","look_for":[],"tools":[],"parts":[],"kind":"chat"}"#;
    let replied = r#"{"step":"final_result","done":"List each risk with its owner.","files":[],"caveats":[]}"#;
    let mut open = input(RouteMode::Shadow);
    open.tools = tools.clone();
    open.kind_open = true;
    let log = drive(open, chose("draft", 0.9), &[plan, replied]);
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Result { .. },
            ..
        })
    ));
    let r = route_record(&log);
    assert!(!r.routed, "System One's choice acts on nothing in shadow");
    assert!(r.reason.ends_with("the planner chooses"), "{}", r.reason);

    let mut given = input(RouteMode::Shadow);
    given.tools = tools;
    let plan = r#"{"approach":"Answer it.","look_for":["the delay"],"tools":["resolve"]}"#;
    let log = drive(given, chose("draft", 0.9), &[plan, ANSWERED]);
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Answer { .. },
            ..
        })
    ));
}

/// S248: a response is filled only when a skill or the person starts one. Neither the planner nor
/// System One chooses it, and the plan's prompt says that words added to the open file are a draft.
#[test]
fn a_response_is_filled_only_when_started_as_one_and_adding_to_the_open_file_is_a_draft() {
    let tools = vec![ToolOffer {
        name: "resolve".into(),
        description: "Finds a name.".into(),
        schema: serde_json::json!({"type": "object", "properties": {"name": {"type": "string"}}}),
        class: ToolClass::A,
    }];
    // The planner, asked for the kind of "add a section", says draft: the run delivers a document.
    let plan =
        r#"{"approach":"Write the section.","look_for":[],"tools":[],"parts":[],"kind":"draft"}"#;
    let mut open = input(RouteMode::Shadow);
    open.tools = tools.clone();
    open.kind_open = true;
    let log = drive(open, chose("edit", 0.43), &[plan, DRAFTED]);
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Document { .. },
            ..
        })
    ));
    let chose_draft = log
        .turns
        .iter()
        .flat_map(|t| &t.effects)
        .any(|e| matches!(e, Effect::Record(r) if r.reason == "the planner chose draft"));
    assert!(chose_draft, "the planner's choice is a step of its own");

    // A planner that still says fill is not followed: the kind the run started as stands.
    let plan = r#"{"approach":"Fill it in.","look_for":[],"tools":[],"parts":[],"kind":"fill"}"#;
    let mut open = input(RouteMode::Shadow);
    open.tools = tools;
    open.kind_open = true;
    let log = drive(open, chose("fill", 0.9), &[plan, ANSWERED]);
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Answer { .. },
            ..
        })
    ));

    // System One, however sure, never routes to it either.
    let log = drive(
        input(RouteMode::Act {
            line: acting_above(700),
        }),
        chose("fill", 0.99),
        &[ANSWERED],
    );
    assert!(!route_record(&log).routed);
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Answer { .. },
            ..
        })
    ));

    // The plan's prompt: new words for the open file are a draft, a change to its words an edit.
    let plan = crate::harness::PLAN;
    assert!(
        plan.contains("adding a section, a paragraph or a summary to the file open in front of")
    );
    assert!(plan.contains("is a draft"));
    assert!(plan.contains("changing words the open file already holds is an edit"));
    assert!(!plan.contains("answer, research, fill"));
}

/// A decision with `p` for `kind` and the rest for answering, at a confidence that says little.
fn gave(kind: &str, p: f64) -> Decision {
    let probabilities: BTreeMap<String, f64> =
        [(kind.to_string(), p), ("answer".to_string(), 1.0 - p)]
            .into_iter()
            .collect();
    Decision::choice(kind, &probabilities, 0.2)
}

/// S361: at a provisional line, fixed in code, a sure choice routes with no calibration at all. The
/// line is drawn over the probability of the kind chosen, never the reply's own confidence.
#[test]
fn at_a_provisional_line_a_sure_choice_routes_with_nothing_calibrated() {
    let log = drive(
        input(RouteMode::Provisional { line: ROUTE_LINE }),
        gave("draft", 0.85),
        &[DRAFTED],
    );
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Document { .. },
            ..
        })
    ));
    let r = route_record(&log);
    assert!(r.routed);
    assert!(r.reason.ends_with(": routed as draft"), "{}", r.reason);
    assert!(!r.reason.contains(LEARNING), "nothing waits in shadow");
}

/// S361: short of the provisional line, or answered "unknown", the slower path decides and the step
/// says so.
#[test]
fn unsure_or_unknown_at_a_provisional_line_the_slower_path_decides_and_says_so() {
    for (decision, ends) in [
        (
            gave("draft", 0.6),
            ": not sure enough for its line, so the kind given stands (answer)",
        ),
        (gave(UNKNOWN, 0.9), ", so the kind given stands (answer)"),
        (Decision::Absent, ", so the kind given stands (answer)"),
    ] {
        let log = drive(
            input(RouteMode::Provisional { line: ROUTE_LINE }),
            decision,
            &[ANSWERED],
        );
        let r = route_record(&log);
        assert!(!r.routed);
        assert!(r.reason.ends_with(ends), "{}", r.reason);
    }
}

/// S361: the question offers "unknown" beside the kinds.
#[test]
fn the_route_question_offers_unknown() {
    let Question::Choice { criteria, .. } = route_question();
    assert!(criteria.contains_key(UNKNOWN));
}

/// S389: a choice says who gave it; one recorded before it said so reads as it did.
#[test]
fn a_choice_says_who_gave_it_and_an_older_record_still_reads() {
    let p = BTreeMap::from([("answer".to_string(), 0.9), ("chat".to_string(), 0.1)]);
    let d = Decision::choice("answer", &p, 0.6).by("decider on spark (ollama 0.40)");
    assert_eq!(
        d.words(),
        "chose answer with confidence 0.600 (answer 0.900, chat 0.100), by decider on spark (ollama 0.40)"
    );
    let old: Decision = serde_json::from_str(
        r#"{"decision":"choice","choice":"answer","probabilities":{"answer":900},"confidence":600}"#,
    )
    .expect("an older record");
    assert_eq!(
        old.words(),
        "chose answer with confidence 0.600 (answer 0.900)"
    );
    assert!(
        !serde_json::to_string(&old).unwrap().contains("\"by\""),
        "nothing said, nothing written"
    );
    assert_eq!(
        Decision::Untrusted {
            level: "Private".into()
        }
        .words(),
        "no decision model is on a host trusted with Private material"
    );
}

/// Drives a run as [`drive`] does, each decision answered by its question.
fn drive_by(input: RunInput, decide: impl Fn(&Question) -> Decision, replies: &[&str]) -> RunLog {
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
                        Effect::Decide { id, question, .. } => Some(EffectResult::Decided {
                            id: *id,
                            decision: decide(question),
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

/// A run that would plan: it has a tool to offer, so short of the line the planner would choose.
fn planning(route: RouteMode) -> RunInput {
    let mut i = input(route);
    i.tools = vec![ToolOffer {
        name: "resolve".into(),
        description: "Finds a name.".into(),
        schema: serde_json::json!({"type": "object", "properties": {"name": {"type": "string"}}}),
        class: ToolClass::A,
    }];
    i
}

fn route_records(log: &RunLog) -> Vec<StepRecord> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Record(r) if r.operation == Operation::Route => Some(r.clone()),
            _ => None,
        })
        .collect()
}

fn decisions_asked(log: &RunLog) -> Vec<Question> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Decide { question, .. } => Some(question.clone()),
            _ => None,
        })
        .collect()
}

/// Whether the plan asked for the kind: only when the planner chooses it.
fn planner_chose_the_kind(log: &RunLog) -> bool {
    log.turns.iter().flat_map(|t| t.effects.iter()).any(|e| {
        matches!(e, Effect::Model { schema: Some(s), .. }
            if s["required"].as_array().is_some_and(|r| r.iter().any(|k| k == "kind")))
    })
}

const PLAN: &str = r#"{"approach":"Draft it from the graph.","look_for":["the delay"],"tools":["resolve"],"kind":"draft"}"#;

/// S421, ADR 0135: short of the line, where the planner would choose, System One is asked once more,
/// between the kind given and its own leading kind, and a sure answer routes the run.
#[test]
fn an_unsure_route_asks_system_one_again_and_a_sure_answer_routes() {
    let log = drive_by(
        planning(RouteMode::Provisional { line: ROUTE_LINE }),
        |q| match q {
            Question::Choice { instructions, .. } if instructions == ROUTE_AGAIN => {
                gave("draft", 0.9)
            }
            _ => gave("draft", 0.6),
        },
        &[PLAN, DRAFTED],
    );
    let asked = decisions_asked(&log);
    let Question::Choice { criteria, .. } = &asked[1];
    assert_eq!(
        criteria.keys().map(String::as_str).collect::<Vec<_>>(),
        ["answer", "draft", UNKNOWN]
    );
    assert_eq!(decision_purpose(&asked[0]), "route");
    assert_eq!(decision_purpose(&asked[1]), "route-again");
    let records = route_records(&log);
    assert!(
        records[0].reason.ends_with(
            ": not sure enough for its line, so System One is asked again, between answer and draft"
        ),
        "{}",
        records[0].reason
    );
    assert!(!records[0].routed);
    assert!(records[1].routed, "{}", records[1].reason);
    assert!(
        records[1]
            .reason
            .starts_with("Asked again, between answer and draft, System One chose draft")
            && records[1].reason.ends_with(": routed as draft"),
        "{}",
        records[1].reason
    );
    assert!(
        !planner_chose_the_kind(&log),
        "routed, so the plan does not choose the kind"
    );

    // At a calibrated line, the narrower question is judged at the provisional line: no line is
    // calibrated on it.
    let log = drive_by(
        planning(RouteMode::Act {
            line: acting_above(900),
        }),
        |q| match q {
            Question::Choice { instructions, .. } if instructions == ROUTE_AGAIN => {
                gave("draft", 0.9)
            }
            _ => chose("draft", 0.82),
        },
        &[PLAN, DRAFTED],
    );
    assert!(route_records(&log)[1].routed, "{:?}", route_records(&log));
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Document { .. },
            ..
        })
    ));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S421: still unsure the second time, the planner chooses and the step says System One was asked
/// twice; a failed decision, or a run with no planner to choose, is not asked again; "unknown" is asked
/// again against the most probable other kind.
#[test]
fn unsure_twice_the_planner_chooses_and_a_failure_or_no_planner_is_not_asked_again() {
    let log = drive(
        planning(RouteMode::Provisional { line: ROUTE_LINE }),
        gave("draft", 0.6),
        &[PLAN, DRAFTED],
    );
    let records = route_records(&log);
    assert_eq!(decisions_asked(&log).len(), 2);
    assert!(
        records[1]
            .reason
            .ends_with(": still not sure, so the planner chooses"),
        "{}",
        records[1].reason
    );
    assert!(planner_chose_the_kind(&log));

    let failed = Decision::Failed {
        words: "the host did not answer".into(),
    };
    let log = drive(
        planning(RouteMode::Provisional { line: ROUTE_LINE }),
        failed,
        &[PLAN, DRAFTED],
    );
    assert_eq!(
        decisions_asked(&log).len(),
        1,
        "a failure is not asked again"
    );
    assert!(planner_chose_the_kind(&log));

    let log = drive(
        input(RouteMode::Provisional { line: ROUTE_LINE }),
        gave("draft", 0.6),
        &[ANSWERED],
    );
    assert_eq!(
        decisions_asked(&log).len(),
        1,
        "no planner, so the kind given stands"
    );

    let unknown: BTreeMap<String, f64> = [("unknown", 0.5), ("research", 0.3), ("answer", 0.2)]
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
    let sure: BTreeMap<String, f64> = [("answer", 0.95), ("research", 0.05)]
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
    let log = drive_by(
        planning(RouteMode::Provisional { line: ROUTE_LINE }),
        |q| match q {
            Question::Choice { instructions, .. } if instructions == ROUTE_AGAIN => {
                Decision::choice("answer", &sure, 0.9)
            }
            _ => Decision::choice(UNKNOWN, &unknown, 0.3),
        },
        &[ANSWERED],
    );
    let records = route_records(&log);
    assert!(
        records[0]
            .reason
            .ends_with(", so System One is asked again, between answer and research"),
        "{}",
        records[0].reason
    );
    assert!(records[1].routed && records[1].reason.ends_with(": routed as answer"));

    // A task in the 1 in 20 sample goes the slow way however the narrower question is answered:
    // it is not asked again, and the step says why.
    let mut sampled = planning(RouteMode::Provisional { line: ROUTE_LINE });
    sampled.task.text = task(true);
    let log = drive(sampled, gave("draft", 0.6), &[PLAN, DRAFTED]);
    assert_eq!(
        decisions_asked(&log).len(),
        1,
        "the sample is not asked again"
    );
    let records = route_records(&log);
    assert!(
        records[0].reason.ends_with(
            ": not sure enough for its line, so the planner chooses: the task is in the 1 in 20 sample, so it is not asked again"
        ),
        "{}",
        records[0].reason
    );
    assert!(planner_chose_the_kind(&log));
}

/// S413: the kind of a follow-up bound to the turn before is read with the question before it.
/// "And who carried it out?" alone has no kind System One can tell, and a kind left open would then
/// be the planner's to choose. A follow-up that stands alone, and a first question, are read by
/// their own words, unchanged.
#[test]
fn a_bound_follow_ups_kind_is_read_with_the_question_before_it() {
    let before = "What did the fire safety inspection find?";
    let routed_on = |follow_up: FollowUp| {
        let mut i = input(RouteMode::Provisional { line: ROUTE_LINE });
        i.task.text = "And who carried it out?".into();
        i.kind_open = true;
        i.follow_up = follow_up;
        let mut run = Run::start(i);
        let Next::Effects(effects) = run.next() else {
            panic!("the run starts with a step");
        };
        assert!(
            effects.iter().any(|e| matches!(
                e,
                Effect::Emit(Frame::StepStarted {
                    operation: Operation::Route,
                    ..
                })
            )),
            "the first step routes"
        );
        effects
            .iter()
            .find_map(|e| match e {
                Effect::Decide { state, .. } => Some(state.clone()),
                _ => None,
            })
            .expect("the route's decision")
    };
    assert_eq!(
        routed_on(FollowUp::Bound { to: before.into() }),
        format!("And who carried it out?\nAsked just before it: {before}")
    );
    assert_eq!(routed_on(FollowUp::Alone), "And who carried it out?");
    assert_eq!(routed_on(FollowUp::Unread), "And who carried it out?");
}
