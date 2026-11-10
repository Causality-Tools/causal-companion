//! Reading in parts: material too big for one reading is read by part readers side by side, each
//! part's notes keep only that part's handles, and the delivery reads the notes, not the parts.

use super::drive;
use crate::*;

fn input() -> RunInput {
    let mut i = RunInput::new(
        TaskKind::Answer,
        "What led to the delay, and who decided it?",
    );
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
