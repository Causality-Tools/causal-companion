//! Every model call within the model's context: past the limit, the oldest tool results are set aside,
//! the prompt says so, and so does what was read.

use serde_json::{Value, json};

use super::drive_with;
use crate::*;

fn input(rounds: u32) -> RunInput {
    let mut i = RunInput::new(TaskKind::Answer, "What led to the delay?");
    // Lookups chosen round by round: the parked way (S238).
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
    i.limits.tool_rounds = rounds;
    i.limits.plan = false;
    i
}

/// Each call's result is long and names what was asked, so a test can see which results a prompt kept.
fn long(_name: &str, args: &Value) -> ToolOutput {
    let asked = args["name"].as_str().unwrap_or_default();
    ToolOutput {
        text: format!("RESULT FOR {asked}: {}", "the record runs on. ".repeat(150)),
        shown: Vec::new(),
        meter: Meter::default(),
    }
}

fn call(name: &str) -> String {
    format!(
        r#"{{"step":"call_tools","calls":[{{"name":"resolve","args":{{"name":"{name}"}},"why":"to see"}}]}}"#
    )
}

const ANSWER: &str =
    r#"{"step":"final_answer","claims":[],"caveats":["Nothing backs an answer."],"gaps":[]}"#;

/// What each step call sent: its instructions, prompt and schema, in characters together, and its prompt.
fn sent(log: &RunLog) -> Vec<(usize, String)> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model {
                role: Role::Planner,
                system,
                prompt,
                schema,
                ..
            } => Some((
                system.chars().count()
                    + prompt.chars().count()
                    + schema.as_ref().map_or(0, |s| s.to_string().chars().count()),
                prompt.clone(),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn the_prompt_chars_for_a_context_keep_an_eighth_for_the_reply() {
    assert_eq!(Limits::prompt_chars_for(32_768), (32_768 - 4_096) * 3);
    assert_eq!(Limits::prompt_chars_for(8_192), (8_192 - 1_024) * 3);
    assert_eq!(Limits::prompt_chars_for(4_096), (4_096 - 1_024) * 3);
    assert_eq!(Limits::prompt_chars_for(512), 0);
}

#[test]
fn past_the_limit_the_oldest_tool_results_are_set_aside_and_the_run_says_so() {
    let replies = [
        &call("first")[..],
        &call("second")[..],
        &call("third")[..],
        ANSWER,
    ];
    let free = drive_with(input(4), &replies, long);
    let unbounded = sent(&free);
    assert_eq!(unbounded.len(), 4);
    assert!(unbounded[3].1.contains("RESULT FOR first"));

    // Room for the last step with two of its three results, not three.
    let mut tight = input(4);
    tight.limits.prompt_chars = u32::try_from(unbounded[3].0 - 2_000).expect("fits");
    let log = drive_with(tight.clone(), &replies, long);
    let fitted = sent(&log);
    assert_eq!(fitted.len(), 4);
    let (total, last) = &fitted[3];
    assert!(*total <= tight.limits.prompt_chars as usize, "{total}");
    // Every prompt the host is sent is within the limit, and the step says what it set aside (S122).
    assert!(
        fitted
            .iter()
            .all(|(t, _)| *t <= tight.limits.prompt_chars as usize)
    );
    let noted: Vec<&str> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Emit(Frame::Noted { words }) => Some(words.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        noted,
        [
            "To fit the model's context, the first tool result was set aside; the model can ask for it again."
        ]
    );
    assert!(
        !last.contains("RESULT FOR first"),
        "the oldest result was set aside"
    );
    assert!(last.contains("RESULT FOR second") && last.contains("RESULT FOR third"));
    assert!(last.contains(
        "(The first result was set aside to fit your context; ask for it again if you still need it.)"
    ));
    match &log.outcome {
        Some(Outcome::Delivered { reading, .. }) => {
            assert_eq!(reading.set_aside, 1);
            assert!(
                reading.words().ends_with(
                    " To fit the model's context, the first tool result was set aside before the answer was written."
                ),
                "{}",
                reading.words()
            );
        }
        other => panic!("expected a delivery, got {other:?}"),
    }
}

#[test]
fn the_latest_result_is_kept_even_when_it_alone_is_past_the_limit() {
    let replies = [&call("first")[..], &call("second")[..], ANSWER];
    let mut tiny = input(3);
    tiny.limits.prompt_chars = 100;
    let log = drive_with(tiny, &replies, long);
    let fitted = sent(&log);
    let last = &fitted[fitted.len() - 1].1;
    assert!(last.contains("RESULT FOR second"));
    assert!(!last.contains("RESULT FOR first"));
    // The step names the result that alone is past the limit, with its size (S122).
    let noted: Vec<&str> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Emit(Frame::Noted { words }) => Some(words.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        noted.iter().any(|w| w
            .starts_with("The latest tool result, resolve({\"name\":\"second\"}), is about ")
            && w.ends_with(
                " tokens on its own: past what the model reads with the rest of the prompt."
            )),
        "{noted:?}"
    );
}
