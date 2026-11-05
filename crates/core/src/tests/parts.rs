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
