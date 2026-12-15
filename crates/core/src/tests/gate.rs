//! S415 (ADR 0125, the directive's "enough evidence judged before writing"): after System One's pick
//! looked things up, System One judges whether what was found is enough for the task before any
//! writing.

use serde_json::Value;

use super::GOOD;
use super::pick::{allowed, asks_the_way, choice, drive_with, picking};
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

/// Whether a question is the gate's.
fn is_gate(question: &Question) -> bool {
    let Question::Choice { criteria, .. } = question;
    criteria.contains_key(GATE_SHORT)
}

/// System One sure to look things up, taking the search, and answering the gate with `gate`.
fn deciding(gate: Decision) -> impl Fn(&str, &Question) -> Decision {
    move |state, question| {
        if is_gate(question) {
            return gate.clone();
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

fn effects(log: &RunLog) -> Vec<&Effect> {
    log.turns.iter().flat_map(|t| t.effects.iter()).collect()
}

/// The gate's questions asked, with the state each was shown.
fn gates(log: &RunLog) -> Vec<String> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Decide {
                state, question, ..
            } if is_gate(question) => Some(state.clone()),
            _ => None,
        })
        .collect()
}

fn gate_reasons(log: &RunLog) -> Vec<String> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Record(r)
                if r.decision.as_ref().is_some_and(|d| {
                    matches!(d, Decision::Choice { choice, .. } if choice == GATE_ENOUGH || choice == GATE_SHORT)
                }) =>
            {
                Some(r.reason.clone())
            }
            _ => None,
        })
        .collect()
}

/// After the pick's look-ups are back and before the first writing call, the gate is asked once, shown
/// the task, its kind and what was found; sure it is enough, the run writes.
#[test]
fn the_gate_is_asked_after_the_look_ups_and_before_any_writing() {
    let log = drive_with(
        gated(),
        &[GOOD],
        deciding(choice(GATE_ENOUGH, 900, GATE_SHORT)),
        allowed,
        found,
    );
    assert!(
        matches!(log.outcome, Some(Outcome::Delivered { .. })),
        "{:?}",
        log.outcome
    );
    let all = effects(&log);
    let gate_at = all
        .iter()
        .position(|e| matches!(e, Effect::Decide { question, .. } if is_gate(question)))
        .expect("the gate is asked");
    let first_tool = all
        .iter()
        .position(|e| matches!(e, Effect::Tool { .. }))
        .expect("a look-up");
    let first_model = all
        .iter()
        .position(|e| matches!(e, Effect::Model { .. }))
        .expect("a writing");
    assert!(first_tool < gate_at && gate_at < first_model);
    let states = gates(&log);
    assert_eq!(states.len(), 1);
    assert!(
        states[0].starts_with("Task: What led to the delay?\nKind: answer\n"),
        "{}",
        states[0]
    );
    assert!(
        states[0].contains("what search_project found"),
        "{}",
        states[0]
    );
    assert_eq!(decision_purpose(&gate_question()), "gate");
    assert!(
        gate_reasons(&log)[0].ends_with(", so the run writes from what was found"),
        "{:?}",
        gate_reasons(&log)
    );
}

/// Off, the gate is not asked; failing or unsure, the run writes as before.
#[test]
fn off_failing_or_unsure_the_run_writes_as_before() {
    let mut off = gated();
    off.limits.gate = GateMode::Off;
    let log = drive_with(
        off,
        &[GOOD],
        deciding(choice(GATE_SHORT, 900, GATE_ENOUGH)),
        allowed,
        found,
    );
    assert!(gates(&log).is_empty());
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    for gate in [
        Decision::Failed {
            words: "the host did not answer".into(),
        },
        choice(GATE_SHORT, 400, GATE_ENOUGH),
        choice(PICK_TAKE, 900, PICK_LEAVE),
    ] {
        let log = drive_with(gated(), &[GOOD], deciding(gate.clone()), allowed, found);
        assert_eq!(gates(&log).len(), 1, "{gate:?}");
        assert!(
            matches!(log.outcome, Some(Outcome::Delivered { .. })),
            "{gate:?}: {:?}",
            log.outcome
        );
    }
}
