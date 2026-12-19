//! Angles (S119): an addressed angle always wins and is the person's yes, so it raises nothing; with none
//! addressed, the plan may pick one, which answers unasked; with none picked, the default answers; the
//! answering angles' chat framing sits in the prompt's module-and-angle slot, one section each when
//! several answer. Every angle here is invented.

use serde_json::{Value, json};

use super::{GOOD, drive_with};
use crate::*;

const PLAN: &str = r#"{"approach":"Find the cause.","look_for":["cause"],"tools":["resolve"],
  "parts":[{"part":"what led to the delay","look_for":["cause"]}]}"#;

fn plan_picking(ids: &[&str]) -> String {
    format!(
        r#"{{"approach":"Find the cause.","look_for":["cause"],"tools":["resolve"],"parts":[{{"part":"what led to the delay","look_for":["cause"]}}],"angles":{}}}"#,
        json!(ids)
    )
}

fn angle(id: &str, name: &str, framing: &str) -> Angle {
    Angle {
        id: id.into(),
        handle: format!("@{}", id.rsplit('.').next().unwrap_or(id)),
        name: name.into(),
        framing: framing.into(),
    }
}

fn critic() -> Angle {
    angle(
        "jots.critic",
        "Critic",
        "Look for the weakest step in the argument.",
    )
}
fn auditor() -> Angle {
    angle(
        "jots.auditor",
        "Auditor",
        "Check every figure against its source.",
    )
}
fn general() -> Angle {
    angle("general", "General", "Answer as a careful general reader.")
}

/// A run with one tool, the material of the core's own tests, a profile line, and these angles.
fn input(addressed: &[&str]) -> RunInput {
    let mut i = super::input(TaskKind::Answer);
    // Lookups chosen round by round, so the answering step lists its tools: the parked way (S238).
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
    i.profile = vec!["Short answers.".into()];
    i.angles = Angles {
        offered: vec![critic(), auditor(), general()],
        addressed: addressed.iter().map(|a| a.to_string()).collect(),
        default: Some(general()),
        picked: None,
    };
    i
}

fn nothing(_: &str, _: &Value) -> ToolOutput {
    ToolOutput {
        text: String::new(),
        shown: vec![],
        meter: Meter::default(),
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

fn reasons(log: &RunLog) -> Vec<String> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Record(r) => Some(r.reason.clone()),
            _ => None,
        })
        .collect()
}

fn delivered(log: &RunLog) -> bool {
    matches!(log.outcome, Some(Outcome::Delivered { .. }))
}

/// Where `needle` sits in `hay`, for the prompt's order.
fn at(hay: &str, needle: &str) -> usize {
    hay.find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not in {hay}"))
}

/// S119, criterion 1: an addressed angle always wins. Its framing is in the module-and-angle slot of
/// the answering step, after the tools and before the profile; the plan is offered no pick, and nothing
/// is raised or said about perspectives.
#[test]
fn an_addressed_angle_answers_in_the_module_and_angle_slot_and_raises_nothing() {
    let log = drive_with(input(&["jots.critic"]), &[PLAN, GOOD, GOOD], nothing);
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    // The plan reads that the person addressed it, and picks nothing.
    assert!(
        m[0].0
            .contains("Answer from the perspective Critic (@critic)")
    );
    assert!(m[0].1["properties"].get("angles").is_none(), "{}", m[0].1);
    // The answering step's slot: after the tools, before the profile.
    let answer = &m[1].0;
    let slot = at(
        answer,
        "Answer from the perspective Critic (@critic). Its standing instructions for this turn:\nLook for the weakest step in the argument.",
    );
    assert!(at(answer, "Tools you may call:") < slot);
    assert!(slot < at(answer, "How the person asking likes work done"));
    assert!(!answer.contains("Auditor") && !answer.contains("careful general reader"));
    assert!(noted(&log).iter().all(|w| !w.contains("perspective")));
    // Addressed even when the plan would pick another: the plan is not asked to, and one it sends
    // anyway is not read.
    let log = drive_with(
        input(&["jots.critic"]),
        &[&plan_picking(&["jots.auditor"]), GOOD, GOOD],
        nothing,
    );
    assert!(
        models(&log)[1]
            .0
            .contains("Answer from the perspective Critic")
    );
    assert!(!models(&log)[1].0.contains("Auditor"));
}

/// S119, criterion 1: up to four addressed angles each answer, as a section each, in the order
/// addressed; an id not among the project's angles is not one of them.
#[test]
fn several_addressed_angles_answer_one_section_each_in_their_order() {
    let log = drive_with(
        input(&["jots.auditor", "jots.critic", "nowhere.else"]),
        &[PLAN, GOOD, GOOD],
        nothing,
    );
    assert!(delivered(&log));
    let answer = &models(&log)[1].0;
    assert!(answer.contains("Answer from each of these 2 perspectives in turn, as one section each, in this order: Auditor, Critic."));
    assert!(
        at(answer, "## Auditor (@auditor)\nCheck every figure")
            < at(answer, "## Critic (@critic)\nLook for the weakest")
    );
    assert!(!answer.contains("nowhere"));
    assert!(noted(&log).iter().all(|w| !w.contains("perspective")));
}

/// S119, criterion 2: with none addressed, the plan is offered the project's angles to pick from, in
/// `angles`, required; picking none leaves the default to answer.
#[test]
fn with_none_addressed_and_none_picked_the_default_answers() {
    let log = drive_with(input(&[]), &[&plan_picking(&[]), GOOD, GOOD], nothing);
    assert!(delivered(&log));
    let m = models(&log);
    assert_eq!(
        m[0].1["properties"]["angles"]["items"]["enum"],
        json!(["jots.critic", "jots.auditor", "general"])
    );
    assert_eq!(m[0].1["properties"]["angles"]["maxItems"], json!(4));
    assert!(
        m[0].1["required"]
            .as_array()
            .expect("required")
            .contains(&json!("angles"))
    );
    assert!(
        m[0].0.contains(
            "- jots.critic (Critic, @critic): Look for the weakest step in the argument.\n"
        )
    );
    assert!(
        m[0].0
            .contains("The default perspective is general (General).")
    );
    assert!(
        m[1].0
            .contains("Answer from the perspective General (@general)")
    );
    // A plan that leaves `angles` out, or could not be read, leaves the default too.
    let log = drive_with(input(&[]), &[PLAN, GOOD, GOOD], nothing);
    assert!(
        models(&log)[1]
            .0
            .contains("Answer from the perspective General")
    );
}

/// S119, criterion 2: one angle the plan picked answers without asking, and its step says so.
#[test]
fn one_angle_the_plan_picked_answers_unasked() {
    let log = drive_with(
        input(&[]),
        &[&plan_picking(&["jots.auditor"]), GOOD, GOOD],
        nothing,
    );
    assert!(delivered(&log));
    let answer = &models(&log)[1].0;
    assert!(answer.contains("Answer from the perspective Auditor (@auditor)"));
    assert!(!answer.contains("careful general reader"));
    assert!(
        reasons(&log)
            .iter()
            .any(|r| r == "the planner picked the perspective Auditor")
    );
    assert!(noted(&log).is_empty(), "{:?}", noted(&log));
}

/// S119: several angles the plan picked are past the line. The plan card that would ask is not built,
/// so the default answers and the step says why, in words.
#[test]
fn several_angles_the_plan_picked_leave_the_default_and_say_so() {
    let log = drive_with(
        input(&[]),
        &[&plan_picking(&["jots.critic", "jots.auditor"]), GOOD, GOOD],
        nothing,
    );
    assert!(delivered(&log));
    let answer = &models(&log)[1].0;
    assert!(answer.contains("Answer from the perspective General (@general)"));
    assert!(!answer.contains("## Critic"));
    let words = "The plan picked several perspectives (Critic, Auditor); answering from several needs your yes, and it is not asked here, so the default perspective, General, answers. Address them with @ to have each answer.";
    assert!(noted(&log).iter().any(|w| w == words), "{:?}", noted(&log));
    assert!(reasons(&log).iter().any(|r| r == words));
}

/// S119: a project with the default alone gives the plan no pick; a run given no angle is prompted
/// and logged as before, with no `angles` in its input, and its log replays.
#[test]
fn no_choice_offers_no_pick_and_no_angle_leaves_the_run_as_before() {
    let mut only = input(&[]);
    only.angles.offered = vec![general()];
    let log = drive_with(only, &[PLAN, GOOD, GOOD], nothing);
    let m = models(&log);
    assert!(m[0].1["properties"].get("angles").is_none());
    assert!(m[1].0.contains("Answer from the perspective General"));

    let mut none = input(&[]);
    none.angles = Angles::default();
    let log = drive_with(none, &[PLAN, GOOD, GOOD], nothing);
    let json = serde_json::to_value(&log).expect("json");
    assert!(json["input"].get("angles").is_none());
    assert!(models(&log).iter().all(|(p, _)| !p.contains("perspective")));
    assert!(replay(&log).is_ok());

    let log = drive_with(input(&["jots.critic"]), &[PLAN, GOOD, GOOD], nothing);
    let back: RunLog =
        serde_json::from_value(serde_json::to_value(&log).expect("json")).expect("log");
    assert!(replay(&back).is_ok());
}
