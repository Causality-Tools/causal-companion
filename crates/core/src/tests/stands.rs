//! S442: claims the verifier left unsupported are kept as caveats, with no repair, where the claims
//! that stand still answer the question. Code says they cannot where none stands or a part of the
//! question is left with none; otherwise System One says, and anything short of its sure yes asks
//! for the repair, with why on the step.

use serde_json::Value;

use super::pick::{allowed, asks_the_way, choice, drive_with, effects, picking};
use crate::*;

/// Every tool answers with one quoted passage, named by the tool.
fn found(name: &str, _args: &Value) -> Result<ToolOutput, String> {
    Ok(ToolOutput {
        text: format!("{{0}} what {name} found"),
        shown: vec![Shown {
            kind: HandleKind::Evidence,
            key: format!("doc-9:{}-{}", name.len(), name.len() + 10),
        }],
        meter: Meter::default(),
    })
}

fn is_stands(question: &Question) -> bool {
    let Question::Choice { criteria, .. } = question;
    criteria.contains_key(STANDS_ANSWERS)
}

fn is_gate(question: &Question) -> bool {
    let Question::Choice { criteria, .. } = question;
    criteria.contains_key(GATE_SHORT)
}

/// System One sure to look things up, taking the search, sure what was found is enough, and
/// answering whether the claims that stand answer the question with `stands`.
fn deciding(stands: Decision) -> impl Fn(&str, &Question) -> Decision {
    move |state, question| {
        if is_stands(question) {
            return stands.clone();
        }
        if is_gate(question) {
            return choice(GATE_ENOUGH, 900, GATE_SHORT);
        }
        if asks_the_way(question) {
            return choice(PICK_LOOK_UP, 900, PICK_HAND_UP);
        }
        match state.contains("search the documents") {
            true => choice(PICK_TAKE, 900, PICK_LEAVE),
            false => choice(PICK_LEAVE, 900, PICK_TAKE),
        }
    }
}

fn gated() -> RunInput {
    let mut i = picking();
    i.limits.gate = GateMode::Provisional { line: GATE_LINE };
    i
}

/// One claim the run was shown the source of, and one citing a handle it never was.
const ONE_OF_TWO: &str = r#"{"claims":[
  {"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1"]},
  {"text":"It was raining that week.","cites":["ev_9"]}],"caveats":[]}"#;
/// Both claims citing handles the run was never shown.
const NONE_OF_TWO: &str = r#"{"claims":[
  {"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_8"]},
  {"text":"It was raining that week.","cites":["ev_9"]}],"caveats":[]}"#;
const REPAIRED: &str = r#"{"claims":[
  {"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1"]}],"caveats":[]}"#;

/// What System One was shown each time it was asked whether the claims that stand answer.
fn asked(log: &RunLog) -> Vec<String> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Decide {
                state, question, ..
            } if is_stands(question) => Some(state.clone()),
            _ => None,
        })
        .collect()
}

/// The purposes of the model calls made, in order.
fn purposes(log: &RunLog) -> Vec<ModelPurpose> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Model { purpose, .. } => Some(*purpose),
            _ => None,
        })
        .collect()
}

/// The reason on the repair's step, where one was asked for.
fn repair_reason(log: &RunLog) -> Option<String> {
    effects(log).into_iter().find_map(|e| match e {
        Effect::Record(r) if r.reason.starts_with("the verifier left claims unsupported") => {
            Some(r.reason.clone())
        }
        _ => None,
    })
}

/// Sure the claim that stands answers the question, the run delivers at once: no repair is asked
/// of the chat model, and the claim nothing backs is a caveat.
#[test]
fn a_claim_nothing_backs_is_kept_as_a_caveat_with_no_repair_where_what_stands_answers() {
    let log = drive_with(
        gated(),
        &[ONE_OF_TWO, REPAIRED],
        deciding(choice(STANDS_ANSWERS, 900, STANDS_SHORT)),
        allowed,
        found,
    );
    let Some(Outcome::Delivered {
        delivery,
        verification,
        dropped,
        ..
    }) = &log.outcome
    else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert!(
        !purposes(&log).contains(&ModelPurpose::Repair),
        "{:?}",
        purposes(&log)
    );
    assert_eq!(
        asked(&log),
        [
            "Question: What led to the delay?\n\nStatements:\n- The supplier missed the March delivery, which caused the delay.\n"
        ],
        "asked once, of the claim that stands alone"
    );
    assert_eq!(decision_purpose(&stands_question()), "stands");
    assert_eq!(delivery.claims().len(), 1);
    assert!(verification.verified);
    assert_eq!(dropped.len(), 1);
    assert!(
        delivery
            .caveats()
            .iter()
            .any(|c| c.contains("It was raining that week.")),
        "{:?}",
        delivery.caveats()
    );
    assert_eq!(repair_reason(&log), None);
}

/// Not sure, short, failed or absent: the repair is asked for, and its step says why.
#[test]
fn anything_short_of_a_sure_yes_asks_for_the_repair_and_the_step_says_why() {
    for (decision, why) in [
        (
            choice(STANDS_SHORT, 900, STANDS_ANSWERS),
            "System One did not say the claims that stand answer the question",
        ),
        (
            choice(STANDS_ANSWERS, 400, STANDS_SHORT),
            "System One did not say the claims that stand answer the question",
        ),
        (
            Decision::Failed {
                words: "the host did not answer".into(),
            },
            "System One could not say whether the claims that stand answer the question",
        ),
        (
            Decision::Absent,
            "no decision model says whether the claims that stand answer the question",
        ),
    ] {
        let log = drive_with(
            gated(),
            &[ONE_OF_TWO, REPAIRED],
            deciding(decision),
            allowed,
            found,
        );
        assert!(
            purposes(&log).contains(&ModelPurpose::Repair),
            "{why}: {:?}",
            purposes(&log)
        );
        assert_eq!(asked(&log).len(), 1, "{why}");
        assert_eq!(
            repair_reason(&log),
            Some(format!("the verifier left claims unsupported, and {why}")),
        );
        assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    }
}

/// Nothing stands: code asks for the repair, and System One is not asked whether nothing answers.
/// With the gate off, nothing says what stands answers, and the repair is asked for as before.
#[test]
fn with_nothing_standing_or_the_gate_off_the_repair_is_asked_for_as_before() {
    let log = drive_with(
        gated(),
        &[NONE_OF_TWO, REPAIRED],
        deciding(choice(STANDS_ANSWERS, 900, STANDS_SHORT)),
        allowed,
        found,
    );
    assert!(purposes(&log).contains(&ModelPurpose::Repair));
    assert!(asked(&log).is_empty());
    assert_eq!(
        repair_reason(&log).as_deref(),
        Some("the verifier left claims unsupported, and no claim stands")
    );

    let mut off = gated();
    off.limits.gate = GateMode::Off;
    let log = drive_with(
        off,
        &[ONE_OF_TWO, REPAIRED],
        deciding(choice(STANDS_ANSWERS, 900, STANDS_SHORT)),
        allowed,
        found,
    );
    assert!(purposes(&log).contains(&ModelPurpose::Repair));
    assert!(asked(&log).is_empty());
    assert_eq!(
        repair_reason(&log).as_deref(),
        Some("the verifier left claims unsupported")
    );
}
