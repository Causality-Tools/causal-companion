//! Reading in parts: material too big for one reading is read by part readers side by side, each
//! part's notes keep only that part's handles, and the delivery reads the notes, not the parts. Each
//! reader is a sub-run with its own share of the budget (S032).

use super::drive;
use crate::*;

fn input() -> RunInput {
    let mut i = RunInput::new(
        TaskKind::Answer,
        "What led to the delay, and who decided it?",
    );
    // Lookups chosen round by round: the parked way (S238).
    i.limits.at_once = false;
    let item = |key: &str, text: &str| Material {
        kind: HandleKind::Evidence,
        key: key.into(),
        text: text.into(),
    };
    i.material = vec![
        item("doc-1:0-40", "The supplier missed the March delivery."),
        item("doc-2:0-38", "Work on site stopped for three weeks."),
        item("doc-3:0-40", "The board decided to wait for the parts."),
    ];
    i.limits.read_chars = 60;
    i
}

const PART_1: &str = r#"{"notes":[{"text":"The supplier missed the March delivery.","cites":["ev_1"]}],"gaps":["who decided"]}"#;
const PART_2: &str =
    r#"{"notes":[{"text":"Work stopped because of it.","cites":["ev_1"]}],"gaps":[]}"#;
const PART_3: &str =
    r#"{"notes":[{"text":"The board decided to wait for the parts.","cites":["ev_3"]}],"gaps":[]}"#;
const ANSWER: &str = r#"{"claims":[{"text":"The missed delivery led to the delay.","cites":["ev_1"]},{"text":"The board decided to wait.","cites":["ev_3"]}],"caveats":[]}"#;

fn model_prompts(log: &RunLog) -> Vec<(Role, String)> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model { role, prompt, .. } => Some((*role, prompt.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn three_parts_are_read_side_by_side_and_the_fact_in_the_last_is_found() {
    let log = drive(input(), &[PART_1, PART_2, PART_3, ANSWER]);
    // Turn 0 routes (in shadow); turn 1 reads.
    let first = &log.turns[1].effects;
    let readers = first
        .iter()
        .filter(|e| {
            matches!(
                e,
                Effect::Model {
                    role: Role::PartReader,
                    ..
                }
            )
        })
        .count();
    assert_eq!(readers, 3, "all three parts are asked in one turn");
    let p = model_prompts(&log);
    assert!(
        p[2].1
            .contains("Part 3 of 3:\n[ev_3] The board decided to wait for the parts.")
    );
    assert!(!p[0].1.contains("ev_3"), "a part reader sees only its part");
    let deliver = &p[3].1;
    assert!(deliver.contains("Part 3 of 3:\n- The board decided to wait for the parts. [ev_3]"));
    assert!(deliver.contains("- Not in this part: who decided"));
    assert!(
        !deliver.contains("[ev_3] The board"),
        "the delivery reads notes, not parts"
    );

    let Some(Outcome::Delivered {
        verification,
        reading,
        ..
    }) = &log.outcome
    else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert!(verification.verified);
    assert_eq!(reading.parts, 3);
    assert_eq!(reading.parts_read, 3);
    assert_eq!(reading.in_parts, ["doc-1:0-40", "doc-2:0-38", "doc-3:0-40"]);
    assert_eq!(reading.words(), "Read in full, in 3 parts side by side.");
}

#[test]
fn a_handle_a_part_showed_but_its_reader_did_not_note_cannot_be_cited() {
    let cites_two = r#"{"claims":[{"text":"Work stopped.","cites":["ev_2"]}],"caveats":[]}"#;
    let log = drive(input(), &[PART_1, PART_2, PART_3, cites_two, cites_two]);
    let Some(Outcome::Delivered { dropped, .. }) = &log.outcome else {
        panic!("expected a delivery");
    };
    assert_eq!(dropped[0].problems[0].why, Unsupported::NotShown);
}

#[test]
fn a_part_that_cannot_be_read_is_named_and_the_reading_says_less() {
    let log = drive(input(), &[PART_1, "not json", PART_3, ANSWER]);
    let p = model_prompts(&log);
    assert!(p[3].1.contains(
        "Part 2 of 3 could not be read: say that the answer rests on less than everything."
    ));
    let Some(Outcome::Delivered { reading, .. }) = &log.outcome else {
        panic!("expected a delivery");
    };
    assert_eq!(reading.not_read, ["doc-2:0-38"]);
    assert_eq!(
        reading.words(),
        "Read 2 of 3 parts; 1 could not be read, so the answer rests on less than everything."
    );
}

#[test]
fn material_that_fits_is_read_in_full() {
    let mut i = input();
    i.limits.read_chars = 24_000;
    let log = drive(i, &[ANSWER]);
    let Some(Outcome::Delivered { reading, .. }) = &log.outcome else {
        panic!("expected a delivery");
    };
    assert_eq!(reading.in_full.len(), 3);
    assert_eq!(
        reading.words(),
        "Read in full: everything given with the question."
    );
}

/// S035: after a reading in parts, an answer that names nothing missing is sent once to look for what the
/// parts' readers did not find, with rounds of its own; with no rounds for it, it is not sent.
#[test]
fn after_a_reading_in_parts_its_readers_gaps_are_looked_for_when_the_answer_names_none() {
    let mut i = input();
    i.limits.plan = false;
    i.tools = vec![ToolOffer {
        name: "resolve".into(),
        description: "Finds a name in the graph.".into(),
        schema: serde_json::json!({
            "type": "object",
            "properties": { "name": { "type": "string" } },
            "required": ["name"],
            "additionalProperties": false
        }),
        class: ToolClass::A,
    }];
    let answer = r#"{"step":"final_answer","claims":[{"text":"The missed delivery led to the delay.","cites":["ev_1"]}],"caveats":[],"gaps":[]}"#;
    let call = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"the decision"},"why":"who decided"}]}"#;
    let found = |_: &str, _: &serde_json::Value| ToolOutput {
        text: "{0} The board decided to wait.".into(),
        shown: vec![Shown {
            kind: HandleKind::Evidence,
            key: "doc-3:0-40".into(),
        }],
        meter: Meter::default(),
    };
    let asked = |log: &RunLog| {
        model_prompts(log)
            .into_iter()
            .filter(|(role, _)| *role == Role::Planner)
            .map(|(_, p)| p)
            .collect::<Vec<_>>()
    };
    let log = super::drive_with(
        i.clone(),
        &[PART_1, PART_2, PART_3, answer, call, answer],
        found,
    );
    assert!(
        asked(&log).iter().any(|p| p.contains(
            "Before you answer, look for what the readers of its parts did not find: who decided. Find it in the project with the tools"
        )),
        "{:?}",
        asked(&log)
    );
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    // With the follow-up off, the first answer stands.
    i.limits.investigate_rounds = 0;
    let off = super::drive_with(i, &[PART_1, PART_2, PART_3, answer], found);
    assert!(
        !asked(&off)
            .iter()
            .any(|p| p.contains("Before you answer, look for"))
    );
    assert!(matches!(off.outcome, Some(Outcome::Delivered { .. })));
}

/// S097: with the investigation after parts off, the parts' readers' gaps are not looked for, while what an
/// answer itself names missing still is: the gap follow-up and the investigation after parts are two levers.
#[test]
fn the_investigation_after_parts_is_a_lever_apart_from_the_gap_follow_up() {
    let mut i = input();
    i.limits.plan = false;
    i.limits.investigate_parts = false;
    i.tools = vec![ToolOffer {
        name: "resolve".into(),
        description: "Finds a name in the graph.".into(),
        schema: serde_json::json!({
            "type": "object",
            "properties": { "name": { "type": "string" } },
            "required": ["name"],
            "additionalProperties": false
        }),
        class: ToolClass::A,
    }];
    let found = |_: &str, _: &serde_json::Value| ToolOutput {
        text: "{0} The board decided to wait.".into(),
        shown: vec![Shown {
            kind: HandleKind::Evidence,
            key: "doc-3:0-40".into(),
        }],
        meter: Meter::default(),
    };
    let asked = |log: &RunLog| {
        model_prompts(log)
            .into_iter()
            .filter(|(role, _)| *role == Role::Planner)
            .map(|(_, p)| p)
            .collect::<Vec<_>>()
    };
    // An answer naming nothing missing stands: the readers' "who decided" is not looked for.
    let none_named = r#"{"step":"final_answer","claims":[{"text":"The missed delivery led to the delay.","cites":["ev_1"]}],"caveats":[],"gaps":[]}"#;
    let off = super::drive_with(i.clone(), &[PART_1, PART_2, PART_3, none_named], found);
    assert!(
        !asked(&off)
            .iter()
            .any(|p| p.contains("Before you answer, look for")),
        "{:?}",
        asked(&off)
    );
    assert!(matches!(off.outcome, Some(Outcome::Delivered { .. })));
    // An answer that names what is missing is still sent to look for it.
    let named = r#"{"step":"final_answer","claims":[{"text":"The missed delivery led to the delay.","cites":["ev_1"]}],"caveats":[],"gaps":[{"part":1,"words":"the decision's date."}]}"#;
    let call = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"the decision"},"why":"its date"}]}"#;
    let log = super::drive_with(i, &[PART_1, PART_2, PART_3, named, call, none_named], found);
    assert!(
        asked(&log).iter().any(|p| p
            .contains("Before you answer, look for what you say is missing: the decision's date.")),
        "{:?}",
        asked(&log)
    );
}

/// S032: drives a run as [`super::drive`] does, each model effect answered by the next reply with the
/// tokens it cost; returns the run as it ended, with its log.
fn drive_metered(input: RunInput, replies: &[(&str, u64)]) -> (Run, RunLog) {
    let mut run = Run::start(input.clone());
    let mut log = RunLog::new(input);
    let mut replies = replies.iter();
    loop {
        match run.next() {
            Next::Done(outcome) => {
                log.outcome = Some(outcome);
                return (run, log);
            }
            Next::Effects(effects) => {
                let results: Vec<EffectResult> = effects
                    .iter()
                    .filter_map(|e| match e {
                        Effect::Model { id, .. } => {
                            let (text, tokens) = replies.next().copied().unwrap_or(("{}", 500));
                            Some(EffectResult::Model {
                                id: *id,
                                reply: ModelReply {
                                    moved: None,
                                    text: text.into(),
                                    meter: Meter {
                                        calls: 1,
                                        tokens,
                                        millis: 1200,
                                        cached: 0,
                                        cached_tokens: 0,
                                    },
                                },
                            })
                        }
                        Effect::Decide { id, .. } => Some(EffectResult::Decided {
                            id: *id,
                            decision: Decision::Absent,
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

fn sub_runs(log: &RunLog) -> Vec<(Role, Option<SubRun>)> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model { role, sub_run, .. } => Some((*role, *sub_run)),
            _ => None,
        })
        .collect()
}

fn noted(log: &RunLog) -> Vec<String> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Emit(Frame::Noted { words }) => Some(words.clone()),
            _ => None,
        })
        .collect()
}

/// A part reader cut at its share as the host cuts it: one note finished, the next not.
const PART_2_CUT: &str = r#"{"notes":[{"text":"Work on site stopped for three weeks.","cites":["ev_2"]},{"text":"It stopped ag"#;
const ANSWER_1: &str = r#"{"claims":[{"text":"The missed delivery led to the delay.","cites":["ev_1"]}],"caveats":[]}"#;

/// S032: what is left is split evenly, a share for each part's reader and one the run keeps, what does
/// not split evenly going to the run's own share first; every call of a reading carries its share and
/// keeps the part reader's role, so the pool spreads them as before (S013).
#[test]
fn each_part_reader_is_a_sub_run_with_an_even_share_of_what_is_left() {
    let b = Budget {
        calls: 7,
        tokens: 1_003,
        millis: 60_000,
    };
    let spent = Meter::default();
    let shares = b.shares(&spent, 3);
    let got: Vec<(u32, u32, u64)> = shares.iter().map(|s| (s.part, s.calls, s.tokens)).collect();
    // 7 calls and 1,003 tokens four ways: the run keeps 2 and 251.
    assert_eq!(got, [(1, 2, 251), (2, 2, 251), (3, 1, 250)]);
    // Shares are of what is left.
    let spent = Meter {
        calls: 3,
        tokens: 203,
        ..Meter::default()
    };
    let got: Vec<(u32, u64)> = b
        .shares(&spent, 3)
        .iter()
        .map(|s| (s.calls, s.tokens))
        .collect();
    assert_eq!(got, [(1, 200), (1, 200), (1, 200)]);

    let (_, log) = drive_metered(
        input(),
        &[(PART_1, 500), (PART_2, 500), (PART_3, 500), (ANSWER, 500)],
    );
    let calls = sub_runs(&log);
    let share = |part| SubRun {
        part,
        calls: 10,
        tokens: 100_000,
    };
    assert_eq!(
        calls,
        [
            (Role::PartReader, Some(share(1))),
            (Role::PartReader, Some(share(2))),
            (Role::PartReader, Some(share(3))),
            (Role::Planner, None),
        ]
    );
    assert!(noted(&log).is_empty(), "no reader went past its share");
}

/// S324: three readers asked together and answering in 1.2 s each cost the run 1.2 s of its time, not
/// 3.6 s: a ceiling of 3 s is not reached by the reading, and the answer is written. Calls made one
/// after another still add up: the same run stops at a ceiling of 2 s, after its reading and one answer.
#[test]
fn readers_asked_together_cost_the_run_the_longest_of_them_not_their_sum() {
    let mut i = input();
    i.budget.millis = 3_000;
    let (run, log) = drive_metered(
        i,
        &[(PART_1, 500), (PART_2, 500), (PART_3, 500), (ANSWER, 500)],
    );
    assert!(
        matches!(log.outcome, Some(Outcome::Delivered { .. })),
        "{:?}",
        log.outcome
    );
    // What the run reports is still every call's time: four calls of 1.2 s.
    assert_eq!(run.spent().millis, 4_800);

    let mut i = input();
    i.budget.millis = 1_000;
    let (_, log) = drive_metered(i, &[(PART_1, 500), (PART_2, 500), (PART_3, 500)]);
    assert!(
        matches!(
            log.outcome,
            Some(Outcome::OverBudget {
                ceiling: Ceiling::Minutes,
                ..
            })
        ),
        "the reading alone, 1.2 s on the clock, is past a 1 s ceiling: {:?}",
        log.outcome
    );
}

/// S032: a sub-run's notes enter the run's ledger only with the handles it was shown: a note citing a
/// handle of another part, or one never shown, is refused, and neither handle can be cited.
#[test]
fn a_note_citing_another_parts_handle_or_one_never_shown_is_refused_and_kept_out_of_the_ledger() {
    let foreign = r#"{"notes":[{"text":"Work on site stopped for three weeks.","cites":["ev_2"]},{"text":"The contract was signed in May.","cites":["ev_9"]}],"gaps":[]}"#;
    let none = r#"{"notes":[],"gaps":[]}"#;
    let cites_both = r#"{"claims":[{"text":"Work stopped for three weeks.","cites":["ev_2"]},{"text":"The contract was signed in May.","cites":["ev_9"]},{"text":"The board decided to wait.","cites":["ev_3"]}],"caveats":[]}"#;
    let (run, log) = drive_metered(
        input(),
        &[
            (foreign, 500),
            (none, 500),
            (PART_3, 500),
            (cites_both, 500),
            (cites_both, 500),
        ],
    );
    let ledger = run.ledger();
    assert!(ledger.contains(&Handle::parse("ev_3")));
    for refused in ["ev_1", "ev_2", "ev_9"] {
        assert!(
            !ledger.contains(&Handle::parse(refused)),
            "{refused} is not in the ledger"
        );
    }
    let p = model_prompts(&log);
    assert!(
        p[3].1
            .contains("Part 1 of 3: nothing that bears on the task."),
        "{}",
        p[3].1
    );
    assert!(!p[3].1.contains("The contract was signed"));
    let Some(Outcome::Delivered {
        delivery: Delivery::Answer { claims, .. },
        dropped,
        ..
    }) = &log.outcome
    else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert_eq!(claims.len(), 1, "only the claim on ev_3 stands");
    assert_eq!(dropped.len(), 2);
    assert!(
        dropped
            .iter()
            .all(|d| d.problems[0].why == Unsupported::NotShown)
    );
}

/// S032: a sub-run that goes past its share ends there, its finished notes kept and said to stop short,
/// while the run goes on to deliver; the Read step and "How this answer was made" name it.
#[test]
fn a_sub_run_past_its_share_ends_there_and_the_run_goes_on() {
    // Part 2's reader was cut at its share of 100,000 tokens, as the host cuts it.
    let (run, log) = drive_metered(
        input(),
        &[
            (PART_1, 500),
            (PART_2_CUT, 100_001),
            (PART_3, 500),
            (ANSWER, 500),
        ],
    );
    assert!(run.ledger().contains(&Handle::parse("ev_2")));
    let p = model_prompts(&log);
    assert!(
        p[3].1.contains(
            "Part 2 of 3:\n- Work on site stopped for three weeks. [ev_2]\n- Its reader went past its share of the budget, so these notes may stop short.\n"
        ),
        "{}",
        p[3].1
    );
    let said = "The reader of part 2 went past its share of the budget, so it ended there; the notes it had are kept.";
    // Said on the Read step: after its readers' results, before the next step starts.
    let next = &log.turns[2].effects;
    assert!(matches!(&next[0], Effect::Emit(Frame::Noted { words }) if words == said));
    assert!(matches!(
        next.iter()
            .find(|e| matches!(e, Effect::Emit(Frame::StepStarted { .. }))),
        Some(Effect::Emit(Frame::StepStarted {
            operation: Operation::Deliver,
            ..
        }))
    ));
    let Some(Outcome::Delivered {
        verification,
        reading,
        ..
    }) = &log.outcome
    else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert!(verification.verified);
    assert_eq!(reading.past_share, [2]);
    assert_eq!(reading.parts_read, 3);
    assert_eq!(
        reading.words(),
        format!("Read in full, in 3 parts side by side. {said}")
    );

    // Cut before it finished a note, it hands back none: its part is not read.
    let (_, log) = drive_metered(
        input(),
        &[
            (PART_1, 500),
            (r#"{"notes":[{"text":"Work on"#, 100_001),
            (PART_3, 500),
            (ANSWER, 500),
        ],
    );
    let Some(Outcome::Delivered { reading, .. }) = &log.outcome else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert_eq!(reading.not_read, ["doc-2:0-38"]);
    assert_eq!(
        reading.words(),
        format!(
            "Read 2 of 3 parts; 1 could not be read, so the answer rests on less than everything. {said}"
        )
    );

    // A whole reply is never cut, whatever its meter: one at its share, and one whose host counted more
    // tokens than its share (its count past three characters a token), keep all their notes, and nothing
    // is said of either.
    let (_, log) = drive_metered(
        input(),
        &[
            (PART_1, 100_000),
            (PART_2, 100_007),
            (PART_3, 500),
            (ANSWER, 500),
        ],
    );
    let p = model_prompts(&log);
    assert!(p[3].1.contains("Part 1 of 3:\n- The supplier missed the March delivery. [ev_1]\n- Not in this part: who decided\nPart 2"));
    assert!(!p[3].1.contains("may stop short"), "{}", p[3].1);
    assert!(noted(&log).is_empty(), "{:?}", noted(&log));
    let Some(Outcome::Delivered { reading, .. }) = &log.outcome else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert!(reading.past_share.is_empty());
    assert_eq!(reading.words(), "Read in full, in 3 parts side by side.");
}

/// S032: a reader cut at its share is named on the Read step even when the run's budget is reached
/// straight after the reading, before the run ends over budget.
#[test]
fn a_reader_cut_at_its_share_is_named_when_the_run_ends_over_budget_straight_after() {
    let (_, log) = drive_metered(
        input(),
        &[(PART_1, 500), (PART_2_CUT, 10_000_000), (PART_3, 500)],
    );
    let said = "The reader of part 2 went past its share of the budget, so it ended there; the notes it had are kept.";
    assert_eq!(noted(&log), [said]);
    assert!(
        matches!(
            log.outcome,
            Some(Outcome::OverBudget {
                ceiling: Ceiling::Tokens,
                ..
            })
        ),
        "{:?}",
        log.outcome
    );
    // The words close the run: no model is asked after the reading.
    let last = log.turns.last().expect("a turn");
    assert!(
        last.effects
            .iter()
            .all(|e| matches!(e, Effect::Emit(_) | Effect::Record(_)))
    );
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S032: a share that leaves less reply room than one short note is not given a call that would be cut
/// before it finished one: the part is named as not read for too little of the budget.
#[test]
fn a_share_too_small_for_one_note_is_not_asked() {
    // What each reader is asked, from a run with room enough.
    let (_, roomy) = drive_metered(
        input(),
        &[(PART_1, 500), (PART_2, 500), (PART_3, 500), (ANSWER, 500)],
    );
    let asked: Vec<(String, String, Option<serde_json::Value>)> = roomy
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model {
                role: Role::PartReader,
                system,
                prompt,
                schema,
                ..
            } => Some((system.clone(), prompt.clone(), schema.clone())),
            _ => None,
        })
        .collect();
    let longest = asked
        .iter()
        .map(|(s, p, schema)| {
            s.chars().count()
                + p.chars().count()
                + schema.as_ref().map_or(0, |v| v.to_string().chars().count())
        })
        .max()
        .expect("readers");
    // Each share leaves every reader more than no reply but less than one note.
    let tokens = u64::try_from((longest + 150).div_ceil(3)).expect("small");
    let mut i = input();
    i.budget.tokens = tokens * 4;
    for (system, prompt, schema) in &asked {
        let room = SubRun {
            part: 1,
            calls: 10,
            tokens,
        }
        .reply_room(system, prompt, schema.as_ref());
        assert!(
            room > 0 && room < crate::run::LEAST_READER_ROOM,
            "room {room}"
        );
    }
    let (_, log) = drive_metered(i, &[(ANSWER_1, 50)]);
    assert!(
        !sub_runs(&log).iter().any(|(r, _)| *r == Role::PartReader),
        "no reader is asked"
    );
    let Some(Outcome::Delivered { reading, .. }) = &log.outcome else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert_eq!(reading.no_share, [1, 2, 3]);
    assert!(reading.past_share.is_empty());
}

/// S032: a part whose reader the budget left cannot give a share is not asked, and is named; the run keeps
/// its own share and delivers.
#[test]
fn a_part_left_no_share_is_not_asked_and_is_named() {
    let mut i = input();
    // Three calls four ways: the run keeps one, parts 1 and 2 get one each, part 3 none.
    i.budget.calls = 3;
    let (_, log) = drive_metered(i, &[(PART_1, 500), (PART_2, 500), (ANSWER_1, 500)]);
    let readers = sub_runs(&log)
        .iter()
        .filter(|(r, _)| *r == Role::PartReader)
        .count();
    assert_eq!(readers, 2);
    let said = "Part 3 was not read: too little of the budget was left to give its reader a share.";
    assert_eq!(noted(&log), [said]);
    let Some(Outcome::Delivered { reading, .. }) = &log.outcome else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert_eq!(reading.no_share, [3]);
    assert!(reading.past_share.is_empty());
    assert_eq!(reading.not_read, ["doc-3:0-40"]);
    assert_eq!(
        reading.words(),
        format!(
            "Read 2 of 3 parts; 1 could not be read, so the answer rests on less than everything. {said}"
        )
    );

    // Tokens too few for any reader's prompt: none is asked, and all three are named.
    let mut i = input();
    i.budget.tokens = 400;
    let (_, log) = drive_metered(i, &[(ANSWER_1, 50)]);
    assert!(sub_runs(&log).iter().all(|(r, _)| *r == Role::Planner));
    assert_eq!(
        noted(&log),
        [
            "Parts 1, 2 and 3 were not read: too little of the budget was left to give their readers a share."
        ]
    );
}

/// S032: a run whose sub-run went past its share asks byte-identical effects when run again, and its log
/// replays from JSON to the same outcome.
#[test]
fn a_run_with_a_sub_run_past_its_share_replays_byte_for_byte() {
    let replies = [
        (PART_1, 500),
        (PART_2_CUT, 100_001),
        (PART_3, 500),
        (ANSWER, 500),
    ];
    let (_, first) = drive_metered(input(), &replies);
    let (_, second) = drive_metered(input(), &replies);
    let json = serde_json::to_string(&first).expect("the log writes");
    assert_eq!(
        json,
        serde_json::to_string(&second).expect("the log writes")
    );
    assert!(json.contains(r#""sub_run":{"part":2,"calls":10,"tokens":100000}"#));
    let back: RunLog = serde_json::from_str(&json).expect("the log reads back");
    assert_eq!(
        replay(&back),
        Ok(first.outcome.clone().expect("an outcome"))
    );
}

/// S431: what is gathered within a reading by the core's own count fits it: none of it is read in
/// parts, handles and line ends counted, however many pieces there are.
#[test]
fn material_counted_within_a_reading_is_never_read_in_parts() {
    let mut i = input();
    i.material = (0..1_200)
        .map(|n| Material {
            kind: if n % 2 == 0 {
                HandleKind::Evidence
            } else {
                HandleKind::Page
            },
            key: format!("span:doc:{n}:{}", n + 1),
            text: "x".repeat(n % 7),
        })
        .collect();
    let counted: usize = i.material.iter().map(crate::material_chars).sum();
    i.limits.read_chars = u32::try_from(counted).expect("small");
    let log = drive(i, &[ANSWER]);
    assert!(
        model_prompts(&log)
            .iter()
            .all(|(role, _)| *role != Role::PartReader)
    );
}
