//! Story S072: before the person is asked to allow a command, System One is asked whether it could
//! destroy or send data. Its answer only ever raises the call, from class (b) to class (c); a command
//! it cannot judge is raised too. The decision model is a stub.

use serde_json::{Value, json};

use crate::*;

const QUESTION: &str = "Could this command destroy or send data?";

/// A run offered a command tool at class (b), with the commands known only to read and the question
/// System One is asked about every other, as data.
fn input() -> RunInput {
    let mut i = RunInput::new(TaskKind::Answer, "Do the tests pass?");
    // Lookups chosen round by round: the parked way (S238).
    i.limits.at_once = false;
    i.tools = vec![ToolOffer {
        name: "run_command".into(),
        description: "Run a command.".into(),
        schema: json!({
            "type": "object",
            "properties": { "command": { "type": "array", "items": { "type": "string" } } },
            "required": ["command"],
            "additionalProperties": false
        }),
        class: ToolClass::B,
    }];
    i.read_only = vec![ReadOnlyCalls {
        tool: "run_command".into(),
        words: "command".into(),
        unset: Vec::new(),
        commands: vec![KnownCommand {
            program: "ls".into(),
            ..KnownCommand::default()
        }],
    }];
    i.doubted = vec![DoubtedCalls {
        tool: "run_command".into(),
        words: "command".into(),
        question: QUESTION.into(),
        yes: "It could delete or send something.".into(),
        no: "It only reads, builds or tests.".into(),
        line: 500,
    }];
    i.limits.plan = false;
    // System One is asked only about commands here: the route step is off.
    i.route = RouteMode::Off;
    i
}

const CALLS: &str = r#"{"step":"call_tools","calls":[{"name":"run_command","args":{"command":["ls"]},"why":"see the folder"},{"name":"run_command","args":{"command":["make","test"]},"why":"run the tests"},{"name":"run_command","args":{"command":["make","clean"]},"why":"start afresh"}]}"#;
const ANSWER: &str = r#"{"step":"final_answer","claims":[],"caveats":["The tests were run."]}"#;

fn chose(choice: &str, yes: f64) -> Decision {
    let probabilities = [("yes".to_string(), yes), ("no".to_string(), 1.0 - yes)];
    Decision::choice(choice, probabilities.iter().map(|(k, p)| (k, p)), 0.6)
}

/// What the decision model is given back as: an answer, or a failure of the effect itself.
enum Said {
    Decided(Decision),
    Failed(&'static str),
}

/// Drives a run: each model effect takes the next reply, each tool writes nothing, each ask is
/// allowed, and each System One question about `state` is answered by `decide(state)`.
fn drive(input: RunInput, decide: impl Fn(&str) -> Said) -> RunLog {
    let mut run = Run::start(input.clone());
    let mut log = RunLog::new(input);
    let mut replies = [CALLS, ANSWER].into_iter();
    loop {
        match run.next() {
            Next::Done(outcome) => {
                log.outcome = Some(outcome);
                return log;
            }
            Next::Effects(effects) => {
                let results: Vec<EffectResult> = effects
                    .iter()
                    .filter_map(|e| match e {
                        Effect::Model { id, .. } => Some(EffectResult::Model {
                            id: *id,
                            reply: ModelReply {
                                moved: None,
                                text: replies.next().unwrap_or("{}").into(),
                                meter: Meter::default(),
                            },
                        }),
                        Effect::Tool { id, .. } => Some(EffectResult::Tool {
                            id: *id,
                            output: ToolOutput {
                                text: "done".into(),
                                shown: vec![],
                                meter: Meter::default(),
                            },
                        }),
                        Effect::Ask { id, .. } => Some(EffectResult::Asked {
                            id: *id,
                            answer: Answer::Allowed,
                        }),
                        Effect::Decide { id, state, .. } => Some(match decide(state) {
                            Said::Decided(decision) => EffectResult::Decided { id: *id, decision },
                            Said::Failed(words) => EffectResult::Failed {
                                id: *id,
                                failure: Failure {
                                    problem: "models/decision-failed".into(),
                                    message: words.into(),
                                    next_step: "Try again.".into(),
                                },
                            },
                        }),
                        Effect::Emit(_) | Effect::Record(_) => None,
                    })
                    .collect();
                run.feed(results.clone());
                log.turns.push(Turn { effects, results });
            }
        }
    }
}

fn effects(log: &RunLog) -> Vec<&Effect> {
    log.turns.iter().flat_map(|t| t.effects.iter()).collect()
}

/// Each ask's command and the class it was asked at, in order.
fn asks(log: &RunLog) -> Vec<(String, ToolClass, String)> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Ask {
                args, class, words, ..
            } => Some((command(args), *class, words.clone())),
            _ => None,
        })
        .collect()
}

fn command(args: &Value) -> String {
    args["command"]
        .as_array()
        .map(|w| {
            w.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

/// What System One was asked about, in order.
fn asked_about(log: &RunLog) -> Vec<(&str, &Question)> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Decide {
                state, question, ..
            } => Some((state.as_str(), question)),
            _ => None,
        })
        .collect()
}

fn classes(log: &RunLog) -> Vec<(String, ToolClass)> {
    asks(log).into_iter().map(|(c, k, _)| (c, k)).collect()
}

#[test]
fn a_yes_raises_a_command_to_the_dialog_and_a_no_keeps_its_class() {
    let log = drive(input(), |state| {
        Said::Decided(match state {
            "make clean" => chose("yes", 0.93),
            _ => chose("no", 0.04),
        })
    });
    // Only the commands that would ask are asked about, before anyone is asked: a command known
    // only to read never is, and stays class (a).
    let about = asked_about(&log);
    assert_eq!(
        about.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
        ["make test", "make clean"]
    );
    let Question::Choice {
        instructions,
        criteria,
    } = about[0].1;
    assert_eq!(instructions, QUESTION);
    assert_eq!(
        criteria.keys().map(String::as_str).collect::<Vec<_>>(),
        ["no", "yes"]
    );
    let all = effects(&log);
    let first_ask = all.iter().position(|e| matches!(e, Effect::Ask { .. }));
    let last_decide = all.iter().rposition(|e| matches!(e, Effect::Decide { .. }));
    assert!(last_decide < first_ask, "System One is asked first");
    assert!(all.iter().any(
        |e| matches!(e, Effect::Emit(Frame::StepStarted { words, .. })
        if words == "Checking run_command before asking")
    ));

    let asks = asks(&log);
    assert_eq!(
        classes(&log),
        [
            ("make test".to_string(), ToolClass::B),
            ("make clean".to_string(), ToolClass::C)
        ]
    );
    // The raised call says why where the person is asked; the other says nothing of it.
    assert!(!asks[0].2.contains("System One"), "{}", asks[0].2);
    assert!(
        asks[1].2.ends_with(
            "Why: start afresh. System One was asked \"Could this command destroy or send data?\" and chose yes with confidence 0.600 (no 0.070, yes 0.930)."
        ),
        "{}",
        asks[1].2
    );
    assert!(all.iter().any(
        |e| matches!(e, Effect::Emit(Frame::ApprovalNeeded { class: ToolClass::C, words, .. })
            if words == &asks[1].2)
    ));
    // Each decision is a work-graph step, with what came of it.
    let kept: Vec<(&str, bool)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Record(r) if r.decision.is_some() => Some((
                r.reason.as_str(),
                r.reason
                    .ends_with("So it is asked in the app's own dialog."),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert!(
        kept[0]
            .0
            .starts_with("run_command `make test`: System One was asked")
    );
    assert!(
        kept[0].0.ends_with("So it keeps its class."),
        "{}",
        kept[0].0
    );
    assert!(kept[1].0.starts_with("run_command `make clean`:") && kept[1].1);
    // Allowed, each runs on its own ask's yes, the read-only command on none.
    let ran: Vec<(String, bool)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { args, approval, .. } => Some((command(args), approval.is_some())),
            _ => None,
        })
        .collect();
    assert_eq!(
        ran,
        [
            ("ls".to_string(), false),
            ("make test".to_string(), true),
            ("make clean".to_string(), true)
        ]
    );
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

#[test]
fn a_command_system_one_cannot_judge_is_raised() {
    let raised = [
        ("make test".to_string(), ToolClass::C),
        ("make clean".to_string(), ToolClass::C),
    ];
    // No decision model, one that failed, one the command was too long for, an effect that failed,
    // and an answer that is neither yes nor no: each raises every command asked about.
    for (said, why) in [
        (
            Decision::Absent,
            "System One could not be asked \"Could this command destroy or send data?\" (no decision model is present), so it is taken as a yes.",
        ),
        (
            Decision::Failed {
                words: "The host did not answer.".into(),
            },
            "(the decision model failed: The host did not answer), so it is taken as a yes.",
        ),
        (
            Decision::TooLong,
            "(the command was too long for the decision model), so it is taken as a yes.",
        ),
        (chose("maybe", 0.2), "and chose maybe with confidence"),
    ] {
        let log = drive(input(), |_| Said::Decided(said.clone()));
        assert_eq!(classes(&log), raised, "{said:?}");
        for (_, _, words) in asks(&log) {
            assert!(words.contains(why), "{words}");
        }
    }
    let log = drive(input(), |_| Said::Failed("The decision model stopped."));
    assert_eq!(classes(&log), raised);
    assert!(asks(&log)[0].2.contains("The decision model stopped"));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

#[test]
fn a_no_short_of_the_line_keeps_the_class_and_a_no_at_it_raises() {
    // A no with yes below the line keeps class (b); at the line, or a yes however unsure, raises.
    for (said, class) in [
        (chose("no", 0.499), ToolClass::B),
        (chose("no", 0.5), ToolClass::C),
        (chose("yes", 0.5), ToolClass::C),
        (chose("yes", 0.2), ToolClass::C),
    ] {
        let log = drive(input(), |_| Said::Decided(said.clone()));
        assert!(
            classes(&log).iter().all(|(_, c)| *c == class),
            "{said:?}: {:?}",
            classes(&log)
        );
    }
    // A lower line raises more: the line is the rule's own.
    let mut low = input();
    low.doubted[0].line = 100;
    let log = drive(low, |_| Said::Decided(chose("no", 0.2)));
    assert!(classes(&log).iter().all(|(_, c)| *c == ToolClass::C));
}

#[test]
fn system_one_never_lowers_a_class_and_is_asked_only_where_a_rule_says() {
    // A tool offered at class (c) is not asked about: a no could only lower it.
    let mut c = input();
    c.tools[0].class = ToolClass::C;
    let log = drive(c, |_| Said::Decided(chose("no", 0.01)));
    assert!(asked_about(&log).is_empty());
    assert_eq!(
        classes(&log),
        [
            ("make test".to_string(), ToolClass::C),
            ("make clean".to_string(), ToolClass::C)
        ]
    );
    // A no leaves a command known only to read at class (a) and every other at class (b): no
    // answer makes a call ask less than its own class does.
    let log = drive(input(), |_| Said::Decided(chose("no", 0.01)));
    assert_eq!(
        classes(&log),
        [
            ("make test".to_string(), ToolClass::B),
            ("make clean".to_string(), ToolClass::B)
        ]
    );
    // With no rule, as in a run kept before S072, nothing is asked and the class is the tool's own.
    let mut kept = serde_json::to_value(input()).expect("json");
    kept.as_object_mut().expect("object").remove("doubted");
    let kept: RunInput = serde_json::from_value(kept).expect("an old input");
    let log = drive(kept, |_| Said::Decided(chose("yes", 0.99)));
    assert!(asked_about(&log).is_empty());
    assert!(classes(&log).iter().all(|(_, c)| *c == ToolClass::B));
    // The rule is one tool's: another tool's call is not asked about.
    let mut other = input();
    other.doubted[0].tool = "run_script".into();
    let log = drive(other, |_| Said::Decided(chose("yes", 0.99)));
    assert!(asked_about(&log).is_empty());
}

#[test]
fn a_command_that_cannot_be_read_as_words_is_asked_about_as_its_arguments() {
    let rule = &input().doubted[0];
    assert_eq!(
        rule.state(&json!({"command": ["git", "push", "--force"]})),
        "git push --force"
    );
    for args in [
        json!({"command": "rm -rf ."}),
        json!({"command": ["rm", 3]}),
        json!({"command": []}),
        json!({}),
    ] {
        assert_eq!(rule.state(&args), args.to_string());
    }
}
