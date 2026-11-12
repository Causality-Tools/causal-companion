//! S073: a change cites the command outputs that show it worked, and says so when none does.

use serde_json::{Value, json};

use super::drive_with;
use crate::*;

/// A change run offered a stand-in command tool, with routing on as the app leaves it.
fn input() -> RunInput {
    let mut i = RunInput::new(TaskKind::Change, "Sort the list by date and check it.");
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
        class: ToolClass::A,
    }];
    i.limits.plan = false;
    i
}

/// What a stand-in command wrote: its output's handle first, as `run_command` gives it.
fn ran(_: &str, args: &Value) -> ToolOutput {
    let words: Vec<&str> = args["command"]
        .as_array()
        .map(|w| w.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    ToolOutput {
        text: format!(
            "{{0}}: `{}` ended with exit code 0.\nOutput (1 line):\n3 passed",
            words.join(" ")
        ),
        shown: vec![Shown {
            kind: HandleKind::Output,
            key: format!("{} #1", words.join(" ")),
        }],
        meter: Meter::default(),
    }
}

const RUN_TESTS: &str = r#"{"step":"call_tools","calls":[{"name":"run_command","args":{"command":["make","test"]},"why":"check the sort"}]}"#;

fn delivered(log: &RunLog) -> (&Delivery, &Verification) {
    match &log.outcome {
        Some(Outcome::Delivered {
            delivery,
            verification,
            ..
        }) => (delivery, verification),
        other => panic!("expected a delivery, not {other:?}"),
    }
}

/// The prompts the run's model calls were given, in order.
fn prompts(log: &RunLog) -> Vec<String> {
    log.turns
        .iter()
        .flat_map(|t| &t.effects)
        .filter_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_change_cites_the_command_output_that_shows_it_worked_and_its_handle_is_in_the_ledger() {
    let change = r#"{"step":"final_change","summary":"The list is sorted by date.","claims":[{"text":"The tests pass with the new sort.","cites":["out_1"]}],"caveats":[]}"#;
    let log = drive_with(input(), &[RUN_TESTS, change], ran);
    let (delivery, verification) = delivered(&log);
    assert!(verification.verified, "{verification:?}");
    let Delivery::Change {
        summary,
        claims,
        caveats,
    } = delivery
    else {
        panic!("a change delivers final_change, not {delivery:?}");
    };
    assert_eq!(summary, "The list is sorted by date.");
    assert_eq!(claims[0].cites, [Handle::parse("out_1")]);
    assert!(
        caveats.is_empty(),
        "a change with its proof has no caveat: {caveats:?}"
    );
    // The output was shown to the model by its handle, never its key, and is in the ledger.
    let after = &prompts(&log)[1];
    assert!(
        after.contains("out_1: `make test` ended with exit code 0."),
        "{after}"
    );
    assert!(!after.contains("make test #1"));
    let mut book = HandleBook::new();
    let mut ledger = Ledger::new();
    render_output(
        &mut book,
        &mut ledger,
        &ran("run_command", &json!({"command": ["make", "test"]})),
    );
    assert!(ledger.contains(&Handle::parse("out_1")));
    // A change is never routed: only the kind given makes one, though routing is on.
    assert_eq!(input().route, RouteMode::Shadow);
    assert!(
        log.turns
            .iter()
            .flat_map(|t| &t.effects)
            .all(|e| !matches!(e, Effect::Decide { .. }))
    );
    // The change's own prompt and schema ask for final_change.
    let first = log.turns[0].effects.iter().find_map(|e| match e {
        Effect::Model { system, schema, .. } => Some((system.clone(), schema.clone())),
        _ => None,
    });
    let (system, schema) = first.expect("a model call");
    assert!(system.contains("`final_change`"), "{system}");
    let schema = schema.expect("a schema");
    assert_eq!(
        schema["anyOf"][1]["required"],
        json!(["step", "summary", "claims", "caveats"])
    );
}

#[test]
fn a_change_with_no_command_output_cited_says_so_in_a_caveat() {
    let unproven = r#"{"step":"final_change","summary":"The list is sorted by date.","claims":[{"text":"The sort now reads the date.","cites":["ev_1"]}],"caveats":[]}"#;
    let mut i = input();
    i.material = vec![Material {
        kind: HandleKind::Evidence,
        key: "doc-1:0-40".into(),
        text: "The list is sorted by name.".into(),
    }];
    let log = drive_with(i, &[unproven], ran);
    let (delivery, verification) = delivered(&log);
    assert!(verification.verified);
    assert_eq!(delivery.claims().len(), 1);
    assert_eq!(delivery.caveats(), [NO_PROOF]);

    // A change that ran nothing at all says so too.
    let nothing =
        r#"{"step":"final_change","summary":"Nothing changed.","claims":[],"caveats":[]}"#;
    let log = drive_with(input(), &[nothing], ran);
    assert_eq!(delivered(&log).0.caveats(), [NO_PROOF]);
}

#[test]
fn a_forged_command_output_is_refused_and_the_change_says_it_has_no_proof() {
    let forged = r#"{"step":"final_change","summary":"The list is sorted by date.","claims":[{"text":"The tests pass.","cites":["out_4"]}],"caveats":[]}"#;
    let log = drive_with(input(), &[RUN_TESTS, forged, forged], ran);
    let Some(Outcome::Delivered {
        delivery, dropped, ..
    }) = &log.outcome
    else {
        panic!("expected a delivery");
    };
    assert!(delivery.claims().is_empty());
    assert_eq!(dropped[0].problems[0].why, Unsupported::NotShown);
    assert_eq!(dropped[0].problems[0].cite, Some(Handle::parse("out_4")));
    assert!(
        delivery.caveats().iter().any(|c| c == NO_PROOF),
        "{:?}",
        delivery.caveats()
    );
}

#[test]
fn an_answer_citing_a_command_output_is_refused_as_no_source() {
    let mut i = input();
    i.task.kind = TaskKind::Answer;
    i.route = RouteMode::Off;
    let answer = r#"{"step":"final_answer","claims":[{"text":"The tests pass.","cites":["out_1"]}],"caveats":[]}"#;
    let log = drive_with(i, &[RUN_TESTS, answer, answer], ran);
    let Some(Outcome::Delivered {
        delivery, dropped, ..
    }) = &log.outcome
    else {
        panic!("expected a delivery");
    };
    assert!(delivery.claims().is_empty());
    assert_eq!(dropped[0].problems[0].why, Unsupported::CommandOutput);
    // An answer is never a change, so it gets no word about proof.
    assert!(delivery.caveats().iter().all(|c| c != NO_PROOF));
}
