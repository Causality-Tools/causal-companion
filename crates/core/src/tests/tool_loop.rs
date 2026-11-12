//! The demo's critical path: read tools over two rounds, a delivery, the verifier, one repair round in
//! which one claim is repaired and one is not, and the outcome with that claim as a caveat.

use serde_json::{Value, json};

use super::{drive, drive_with, input};
use crate::*;

fn offer(name: &str, arg: &str) -> ToolOffer {
    ToolOffer {
        name: name.into(),
        description: format!("Reads the graph by {arg}."),
        schema: json!({
            "type": "object",
            "properties": { arg: { "type": "string" } },
            "required": [arg],
            "additionalProperties": false
        }),
        class: ToolClass::A,
    }
}

fn demo_input() -> RunInput {
    let mut i = RunInput::new(
        TaskKind::Answer,
        "What led to the delay, and who decided it?",
    );
    // Lookups chosen round by round: the parked way (S238).
    i.limits.at_once = false;
    i.material = vec![Material {
        kind: HandleKind::Page,
        key: "reference/overview.md".into(),
        text: "An overview of the project.".into(),
    }];
    i.tools = vec![
        offer("resolve", "name"),
        offer("neighbourhood", "node"),
        offer("evidence", "edge"),
    ];
    i
}

fn shown(kind: HandleKind, key: &str) -> Shown {
    Shown {
        kind,
        key: key.into(),
    }
}

/// The scripted read tools: what each shows, by key, as the graph would.
fn tools(name: &str, _args: &Value) -> ToolOutput {
    let (text, shown) = match name {
        "resolve" => ("{0} the delay", vec![shown(HandleKind::Node, "n-delay")]),
        "neighbourhood" => (
            "{0} missed delivery --CAUSED--> {1} the delay ({2}), quoted in {3}\n{4} the board --DECIDED--> {1} ({5})",
            vec![
                shown(HandleKind::Node, "n-miss"),
                shown(HandleKind::Node, "n-delay"),
                shown(HandleKind::Edge, "n-miss|CAUSED|n-delay"),
                shown(HandleKind::Evidence, "doc-1:10-40"),
                shown(HandleKind::Node, "n-board"),
                shown(HandleKind::Edge, "n-board|DECIDED|n-delay"),
            ],
        ),
        "evidence" => (
            "{0}: \"The board chose to wait for the parts.\"",
            vec![shown(HandleKind::Evidence, "doc-2:5-44")],
        ),
        _ => ("", vec![]),
    };
    ToolOutput {
        text: text.into(),
        shown,
        meter: Meter::default(),
    }
}

pub(super) const PLAN: &str = r#"{"approach":"Find the delay, then what led to it and who decided.","look_for":["the delay","who decided"],"tools":["resolve","neighbourhood"]}"#;
const ROUND_1: &str = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"the delay"},"why":"find the delay"}]}"#;
const ROUND_2: &str = r#"{"step":"call_tools","calls":[{"name":"neighbourhood","args":{"node":"N1"},"why":"what led to it"},{"name":"guess","args":{},"why":"a hunch"}]}"#;
const FIRST: &str = r#"{"step":"final_answer","claims":[
  {"text":"The missed delivery caused the delay.","cites":["E1","ev_1"]},
  {"text":"The board decided to wait.","cites":["ev_9"]},
  {"text":"It was raining.","cites":["P1"]}],"caveats":[]}"#;
const REPAIR_CALL: &str = r#"{"step":"call_tools","calls":[{"name":"evidence","args":{"edge":"E2"},"why":"who decided"}]}"#;
const SECOND: &str = r#"{"step":"final_answer","claims":[
  {"text":"The missed delivery caused the delay.","cites":["E1","ev_1"]},
  {"text":"The board decided to wait.","cites":["E2","ev_2"]},
  {"text":"It was raining.","cites":["P1"]}],"caveats":[]}"#;

fn demo() -> RunLog {
    drive_with(
        demo_input(),
        &[PLAN, ROUND_1, ROUND_2, FIRST, REPAIR_CALL, SECOND],
        tools,
    )
}

fn prompts(log: &RunLog) -> Vec<(String, Value)> {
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

#[test]
fn two_tool_rounds_a_delivery_and_one_repair_end_with_the_unbacked_claim_as_a_caveat() {
    let log = demo();
    let Some(Outcome::Delivered {
        delivery,
        verification,
        dropped,
        cut_short,
        ..
    }) = &log.outcome
    else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    let texts: Vec<&str> = delivery.claims().iter().map(|c| c.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "The missed delivery caused the delay.",
            "The board decided to wait."
        ]
    );
    assert!(verification.verified);
    assert_eq!(*cut_short, None);
    assert_eq!(dropped.len(), 1);
    assert_eq!(
        delivery.caveats(),
        [
            "Left out because nothing read backs it (it cited a Wiki page, which orients but is not evidence): It was raining."
        ]
    );
    assert_eq!(
        log.outcome.as_ref().map(Outcome::words).unwrap_or_default(),
        "Done. One claim was left out because nothing read backs it; it is listed as a caveat."
    );
}

#[test]
fn every_prompt_differs_shows_handles_never_keys_and_carries_its_corrections() {
    let log = demo();
    let all = prompts(&log);
    assert_eq!(all.len(), 6);
    let (plan, p) = (&all[0], &all[1..]);
    assert!(plan.0.starts_with("Tools you may call:"));
    assert_eq!(
        plan.1["required"],
        json!(["approach", "look_for", "tools", "parts"])
    );
    assert!(p[0].0.contains(
        "Your plan: Find the delay, then what led to it and who decided.\nLook for: the delay; who decided"
    ));
    for (i, (a, _)) in all.iter().enumerate() {
        assert!(!a.contains("n-miss|CAUSED"), "prompt {i} shows a raw key");
        for (b, _) in &all[i + 1..] {
            assert_ne!(a, b, "the same prompt was asked twice");
        }
    }
    assert!(
        p[0].0
            .starts_with("Tools you may call:\n- resolve: Reads the graph by name.")
    );
    assert!(
        p[1].0
            .contains("resolve({\"name\":\"the delay\"}):\nN1 the delay")
    );
    assert!(
        p[2].0
            .contains("N2 missed delivery --CAUSED--> N1 the delay (E1), quoted in ev_1")
    );
    assert!(
        p[2].0
            .contains("There is no tool called guess; use one from the list you were given.")
    );
    let repair = &p[3].0;
    assert!(repair.contains(
        "- Claim 2, \"The board decided to wait.\", cited ev_9: it cited a source the run was never shown."
    ));
    assert!(repair.contains(
        "- Claim 3, \"It was raining.\", cited P1: it cited a Wiki page, which orients but is not evidence."
    ));
    assert!(repair.contains("Tool rounds left: 1"));
    // The repair's one tool round is spent: the last step may only deliver.
    assert!(
        p[4].0
            .contains("No more tool calls: write final_answer now from what you have.")
    );
    assert_eq!(
        p[4].1["properties"]["step"]["enum"],
        json!(["final_answer"])
    );
    assert_eq!(
        p[0].1["anyOf"][0]["properties"]["step"]["enum"],
        json!(["call_tools"])
    );
    assert_eq!(
        p[0].1["anyOf"][1]["properties"]["step"]["enum"],
        json!(["final_answer"])
    );
}

#[test]
fn the_loop_streams_its_steps_and_records_each_calls_reason() {
    let log = demo();
    let effects: Vec<&Effect> = log.turns.iter().flat_map(|t| t.effects.iter()).collect();
    let started: Vec<&str> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Emit(Frame::StepStarted { words, .. }) => Some(words.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        started,
        [
            "Choosing how to work",
            "Planning",
            "Looking into it",
            "Looking something up",
            "Looking into it",
            "Looking something up",
            "Looking into it",
            "Checking every source",
            "Repairing the claims nothing backed",
            "Looking something up",
            "Repairing the claims nothing backed",
            "Checking every source",
        ]
    );
    let verified = effects
        .iter()
        .filter(|e| matches!(e, Effect::Emit(Frame::Verified { .. })))
        .count();
    assert_eq!(verified, 2);
    let reasons: Vec<&str> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Record(r) if r.operation == Operation::Read => Some(r.reason.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reasons, ["find the delay", "what led to it", "who decided"]);
    // Each call's record names the tool effect it asked for, so the host ties what the tool did to it
    // (S029).
    let recorded: Vec<Option<EffectId>> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Record(r) if r.operation == Operation::Read => Some(r.call),
            _ => None,
        })
        .collect();
    let tools: Vec<Option<EffectId>> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { id, .. } => Some(Some(*id)),
            _ => None,
        })
        .collect();
    assert_eq!(recorded, tools);
    let asked: Vec<&Value> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { args, .. } => Some(args),
            _ => None,
        })
        .collect();
    assert_eq!(asked[1], &json!({"node": "N1"}));
}

#[test]
fn the_longer_run_is_deterministic_and_its_log_replays_from_json() {
    let (a, b) = (demo(), demo());
    let ja = serde_json::to_string(&a).expect("the log serialises");
    assert_eq!(ja, serde_json::to_string(&b).expect("the log serialises"));
    let back: RunLog = serde_json::from_str(&ja).expect("the log reads back");
    assert_eq!(back, a);
    assert_eq!(replay(&back), Ok(a.outcome.clone().expect("an outcome")));
}

#[test]
fn a_repair_cut_short_by_a_ceiling_returns_the_first_delivery_as_checked() {
    let mut i = input(TaskKind::Answer);
    i.budget.calls = 1;
    let bad = r#"{"claims":[{"text":"Backed.","cites":["ev_1"]},{"text":"Not backed.","cites":["ev_9"]}],"caveats":[]}"#;
    let log = drive(i, &[bad]);
    let Some(Outcome::Delivered {
        delivery,
        dropped,
        cut_short,
        ..
    }) = &log.outcome
    else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert_eq!(*cut_short, Some(Ceiling::Calls));
    assert_eq!(delivery.claims().len(), 1);
    assert_eq!(dropped[0].claim.text, "Not backed.");
    assert!(delivery.caveats().iter().any(|c| c
        == "The run used all its model calls before it could repair this answer, so it is the first answer, as checked."));
    assert!(
        log.outcome
            .as_ref()
            .map(Outcome::words)
            .unwrap_or_default()
            .starts_with(
                "Done, but the run used all its model calls before it could repair its answer."
            )
    );
}

#[test]
fn a_ceiling_before_any_delivery_ends_over_budget_with_none() {
    let mut i = demo_input();
    i.budget.calls = 1;
    let log = drive_with(i, &[ROUND_1], tools);
    assert!(matches!(
        log.outcome,
        Some(Outcome::OverBudget {
            ceiling: Ceiling::Calls,
            ..
        })
    ));
}

#[test]
fn calls_past_the_cap_in_a_round_do_not_run_and_the_model_is_told() {
    let mut i = demo_input();
    i.limits.calls_per_round = 1;
    let two = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"a"},"why":"a"},{"name":"resolve","args":{"name":"b"},"why":"b"}]}"#;
    let log = drive_with(i, &[PLAN, two, SECOND], tools);
    let calls = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter(|e| matches!(e, Effect::Tool { .. }))
        .count();
    assert_eq!(calls, 1);
    assert!(prompts(&log)[2].0.contains(
        "Only the first 1 calls ran; ask for the others in the next step if you still need them."
    ));
}

#[test]
fn the_case_index_orients_the_plan_within_its_budget_and_the_plan_gives_the_reasons() {
    let mut i = demo_input();
    i.orientation = Some(
        "Reference: the project overview\nCasebook: the delay\nCasebook: the board's decisions"
            .into(),
    );
    i.limits.orientation_chars = 52;
    let log = drive_with(
        i,
        &[PLAN, ROUND_1, ROUND_2, FIRST, REPAIR_CALL, SECOND],
        tools,
    );
    let all = prompts(&log);
    let plan = &all[0].0;
    assert!(plan.contains(
        "What this project holds (orientation only: it shows where to look and is never a source to cite):\nReference: the project overview\nCasebook: the delay\n(The index is cut here: 32 more characters are not shown. Use the tools to look further.)"
    ));
    assert!(all[1..].iter().all(|(p, _)| !p.contains("Wiki: the delay")));
    let reasons: Vec<&str> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Record(r) if r.operation == Operation::Investigate => Some(r.reason.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        reasons[0],
        "the plan: Find the delay, then what led to it and who decided."
    );
}

/// The orientation a run's first step and its log record (S054).
fn first_oriented(log: &RunLog) -> Option<Oriented> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .find_map(|e| match e {
            Effect::Record(r) => Some(r.oriented.clone()),
            _ => None,
        })
        .flatten()
}

/// S054: a run records the orientation it had: what it was made of, its characters, how many the
/// first prompt showed and that it was cut, on its first step and in its log, and on no later step.
#[test]
fn a_run_records_the_orientation_it_had_and_whether_it_was_cut() {
    let mut i = demo_input();
    i.orientation = Some(
        "Reference: the project overview\nCasebook: the delay\nCasebook: the board's decisions"
            .into(),
    );
    i.orientation_from = vec![
        "the Wiki's index".into(),
        "the Wiki's index of Other".into(),
    ];
    i.limits.orientation_chars = 52;
    let log = drive_with(
        i,
        &[PLAN, ROUND_1, ROUND_2, FIRST, REPAIR_CALL, SECOND],
        tools,
    );
    let had = Oriented::Given {
        from: vec![
            "the Wiki's index".into(),
            "the Wiki's index of Other".into(),
        ],
        chars: 83,
        shown: 51,
        cut: true,
    };
    assert_eq!(first_oriented(&log), Some(had.clone()));
    assert_eq!(log.oriented(), had);
    assert_eq!(
        had.words(),
        "Oriented by the Wiki's index and the Wiki's index of Other: 83 characters, cut to the first 51."
    );
    let later = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter(|e| matches!(e, Effect::Record(r) if r.oriented.is_some()))
        .count();
    assert_eq!(later, 1, "only the first step carries it");
    // The log reads back with it, and replays.
    let back: RunLog = serde_json::from_str(&serde_json::to_string(&log).unwrap()).unwrap();
    assert_eq!(back.oriented(), had);
    assert!(replay(&back).is_ok());
}

/// S054: a run with no orientation records why: the reason the composition root gave, or that none
/// was given; an orientation of spaces alone is none.
#[test]
fn a_run_without_orientation_records_why() {
    let mut i = demo_input();
    i.orientation_none = Some("switched off for this run".into());
    let log = drive_with(
        i,
        &[PLAN, ROUND_1, ROUND_2, FIRST, REPAIR_CALL, SECOND],
        tools,
    );
    let none = Oriented::Without {
        why: "switched off for this run".into(),
    };
    assert_eq!(first_oriented(&log), Some(none.clone()));
    assert_eq!(none.words(), "No orientation: switched off for this run.");
    assert!(!prompts(&log)[0].0.contains("What this project holds"));

    let mut blank = demo_input();
    blank.orientation = Some("  \n ".into());
    assert_eq!(
        blank.oriented(),
        Oriented::Without {
            why: NO_ORIENTATION.into()
        }
    );
    let mut whole = demo_input();
    whole.orientation = Some("Wiki: the delay".into());
    assert_eq!(
        whole.oriented().words(),
        "Oriented: 15 characters, shown whole."
    );
}

/// S100: the lessons a run is given are read with the orientation, before the plan, and by no step
/// after it; they are told apart from sources. A run given none says nothing of lessons, and its log
/// is written as it was before a run could be given any.
#[test]
fn the_lessons_given_steer_the_plan_and_a_run_with_none_reads_none() {
    const LESSON: &str = "- When a question about who decided something: look the person up in the map before reading, because the link carries the decision";
    let mut i = demo_input();
    i.orientation = Some("Wiki: the delay".into());
    i.lessons = vec![LESSON.into(), "  ".into()];
    let log = drive_with(
        i,
        &[PLAN, ROUND_1, ROUND_2, FIRST, REPAIR_CALL, SECOND],
        tools,
    );
    let all = prompts(&log);
    let plan = &all[0].0;
    assert!(
        plan.contains(&format!(
            "Wiki: the delay\n\nLessons from earlier questions asked of this project (they say how to go about a question; they state nothing about the project and are never a source to cite):\n{LESSON}\n\nTask: "
        )),
        "{plan}"
    );
    assert!(all[1..].iter().all(|(p, _)| !p.contains("Lessons from")));
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    // The log keeps what the run was given, so it replays.
    let json = serde_json::to_string(&log).expect("serialise");
    let back: RunLog = serde_json::from_str(&json).expect("reads back");
    assert_eq!(
        back.input.lessons,
        vec![LESSON.to_string(), "  ".to_string()]
    );
    assert_eq!(replay(&back).ok(), log.outcome);

    // None given: no prompt names lessons, and the log has no such key.
    let none = drive_with(
        demo_input(),
        &[PLAN, ROUND_1, ROUND_2, FIRST, REPAIR_CALL, SECOND],
        tools,
    );
    assert!(prompts(&none).iter().all(|(p, _)| !p.contains("Lessons")));
    let json = serde_json::to_value(&none.input).expect("serialise");
    assert!(json.get("lessons").is_none(), "{json}");
}

/// S104: the profile a run is given is in the plan's prompt and every step's after it, the answer's
/// among them, between the tools and the orientation, and told apart from sources. A run given none
/// says nothing of it, and its log is written as it was before a run could be given one.
#[test]
fn the_profile_given_is_in_every_steps_prompt_and_a_run_with_none_reads_none() {
    const HEAD: &str = "How the person asking likes work done (their standing preferences: follow them wherever the task allows; they state nothing about the project and are never a source to cite):\n- Keep answers short.\n- In their words: \"Always name the page.\"\n\n";
    let mut i = demo_input();
    i.orientation = Some("Wiki: the delay".into());
    i.profile = vec![
        "Keep answers short.".into(),
        " ".into(),
        "In their words: \"Always name the page.\"".into(),
    ];
    let log = drive_with(
        i,
        &[PLAN, ROUND_1, ROUND_2, FIRST, REPAIR_CALL, SECOND],
        tools,
    );
    let all = prompts(&log);
    assert!(
        all[0]
            .0
            .contains(&format!("{HEAD}What this project holds (orientation only")),
        "{}",
        all[0].0
    );
    assert!(all.len() > 3);
    for (p, _) in &all {
        assert!(p.contains(HEAD), "{p}");
    }
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    // The log keeps what the run was given, so it replays.
    let json = serde_json::to_string(&log).expect("serialise");
    let back: RunLog = serde_json::from_str(&json).expect("reads back");
    assert_eq!(back.input.profile.len(), 3);
    assert_eq!(replay(&back).ok(), log.outcome);

    // None given: no prompt names it, and the log has no such key.
    let none = drive_with(
        demo_input(),
        &[PLAN, ROUND_1, ROUND_2, FIRST, REPAIR_CALL, SECOND],
        tools,
    );
    assert!(
        prompts(&none)
            .iter()
            .all(|(p, _)| !p.contains("How the person asking"))
    );
    let json = serde_json::to_value(&none.input).expect("serialise");
    assert!(json.get("profile").is_none(), "{json}");
}

// ---- S170 the model told its budget once, and warned near its end (ADR 0086) ----

#[test]
fn the_first_prompt_states_the_whole_budget_once_and_a_repeated_run_asks_byte_identical_requests() {
    let (a, b) = (demo(), demo());
    let effects = |log: &RunLog| {
        serde_json::to_string(&log.turns.iter().map(|t| &t.effects).collect::<Vec<_>>())
            .expect("serialise")
    };
    assert_eq!(
        effects(&a),
        effects(&b),
        "the same run asks the same requests"
    );
    let all = prompts(&a);
    assert!(
        all[0]
            .0
            .ends_with("Budget for the whole run: 40 model calls and 400000 tokens."),
        "{}",
        all[0].0
    );
    for (i, (p, _)) in all.iter().enumerate() {
        assert!(!p.contains("minutes"), "prompt {i} names the time");
        assert!(!p.contains("Budget left"), "prompt {i} says what is left");
        if i > 0 {
            assert!(
                !p.contains("Budget for the whole run"),
                "prompt {i} states the budget again"
            );
        }
    }
}

#[test]
fn under_a_fifth_of_the_budget_left_the_next_prompt_carries_one_fixed_notice_and_a_replay_meets_it_at_the_same_step()
 {
    let run = || {
        let mut i = demo_input();
        // Each reply spends 500 tokens: after five, 500 of 3,000 are left, under a fifth.
        i.budget.tokens = 3_000;
        drive_with(
            i,
            &[PLAN, ROUND_1, ROUND_2, FIRST, REPAIR_CALL, SECOND],
            tools,
        )
    };
    let (a, b) = (run(), run());
    let warned: Vec<usize> = prompts(&a)
        .iter()
        .enumerate()
        .filter(|(_, (p, _))| p.contains(NEAR_THE_END))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        warned,
        [5],
        "once, in the first prompt after the line was crossed"
    );
    assert_eq!(
        prompts(&a),
        prompts(&b),
        "a replay meets it at the same step"
    );
    assert!(
        matches!(a.outcome, Some(Outcome::Delivered { .. })),
        "{:?}",
        a.outcome
    );
}

#[test]
fn time_is_never_in_a_prompt_and_its_ceiling_still_ends_a_run_saying_which() {
    let mut i = demo_input();
    // Each reply takes 1.2 s: the second reaches a 2 s ceiling.
    i.budget.millis = 2_000;
    let log = drive_with(i, &[PLAN, ROUND_1, ROUND_2], tools);
    assert!(prompts(&log).iter().all(|(p, _)| !p.contains("minute")));
    assert!(
        matches!(
            log.outcome,
            Some(Outcome::OverBudget {
                ceiling: Ceiling::Minutes,
                ..
            })
        ),
        "{:?}",
        log.outcome
    );
}

/// S077: the skills switched on for a project are in the plan's prompt and every step's after it, each
/// as its name and a description of at most 60 characters, and a skill's body only once it is used. A
/// run given none says nothing of skills, and its log is written as before.
#[test]
fn a_skill_is_its_name_and_short_description_until_it_is_used() {
    const BODY: &str = "1. Collect every dated event.\n2. Sort by date, oldest first.";
    let long = "Build a dated chronology of events, each cited, oldest first, and mark where dates differ.";
    let card = |body: Option<&str>| SkillCard {
        name: "chronology".into(),
        description: long.into(),
        hint: Some("[from date] [to date]".into()),
        body: body.map(str::to_string),
    };
    let short: String = long.chars().take(SKILL_DESCRIPTION_CHARS).collect();
    let line = format!("- chronology: {short} Takes: [from date] [to date]\n");
    let replies = [PLAN, ROUND_1, ROUND_2, FIRST, REPAIR_CALL, SECOND];

    // Not used: every prompt has its line, cut to 60 characters, and none its body.
    let mut i = demo_input();
    i.skills = vec![card(None)];
    let log = drive_with(i, &replies, tools);
    let all = prompts(&log);
    assert!(all.len() > 2);
    for (p, _) in &all {
        assert!(p.contains(&line), "{p}");
        assert!(
            !p.contains(long) && !p.contains("Collect every dated event"),
            "{p}"
        );
        assert!(!p.contains("is in use"), "{p}");
    }

    // Used: its body follows the catalogue, told apart from sources.
    let mut i = demo_input();
    i.skills = vec![card(Some(BODY))];
    let log = drive_with(i, &replies, tools);
    for (p, _) in &prompts(&log) {
        assert!(
            p.contains(&format!(
                "{line}\nThe skill chronology is in use: follow its steps (they say how to work and are never a source to cite):\n{BODY}\n"
            )),
            "{p}"
        );
    }
    let back: RunLog =
        serde_json::from_str(&serde_json::to_string(&log).expect("serialise")).expect("reads back");
    assert_eq!(back.input.skills, vec![card(Some(BODY))]);
    assert_eq!(replay(&back).ok(), log.outcome);

    // None given: no prompt names skills, and the log has no such key.
    let none = drive_with(demo_input(), &replies, tools);
    assert!(
        prompts(&none)
            .iter()
            .all(|(p, _)| !p.contains("Skills for"))
    );
    let json = serde_json::to_value(&none.input).expect("serialise");
    assert!(json.get("skills").is_none(), "{json}");
}
