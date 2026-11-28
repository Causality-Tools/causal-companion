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

/// S325: the call that writes has its own room, the size its host serves the model at. With room for
/// every result there, nothing is set aside, though the steps before it are held to less.
#[test]
fn the_writing_call_has_its_own_room_and_keeps_what_was_looked_up() {
    let replies = [
        &call("first")[..],
        &call("second")[..],
        &call("third")[..],
        ANSWER,
    ];
    // Three rounds, so the fourth step writes.
    let unbounded = sent(&drive_with(input(3), &replies, long));
    let mut roomy = input(3);
    roomy.limits.prompt_chars = u32::try_from(unbounded[3].0 - 2_000).expect("fits");
    roomy.limits.write_chars = u32::try_from(unbounded[3].0).expect("fits");
    let log = drive_with(roomy.clone(), &replies, long);
    let fitted = sent(&log);
    let (total, last) = &fitted[3];
    assert!(*total > roomy.limits.prompt_chars as usize, "{total}");
    assert!(*total <= roomy.limits.write_chars as usize, "{total}");
    for asked in ["first", "second", "third"] {
        assert!(last.contains(&format!("RESULT FOR {asked}")), "{asked}");
    }
    // The steps that look things up are still held to what the model reads in one go.
    assert!(
        fitted[..3]
            .iter()
            .all(|(t, _)| *t <= roomy.limits.prompt_chars as usize)
    );
    match &log.outcome {
        Some(Outcome::Delivered { reading, .. }) => {
            assert_eq!(reading.set_aside, 0);
            assert!(!reading.notes_cut);
        }
        other => panic!("expected a delivery, got {other:?}"),
    }
}

/// Material read in three parts, each reader noting eight lines, then one lookup, then the answer.
fn in_parts() -> (RunInput, Vec<String>) {
    let mut i = input(1);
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
    let reader = |part: usize| {
        let notes: Vec<String> = (1..=8)
            .map(|n| {
                format!(
                    r#"{{"text":"Part {part} note {n}: the record of the delay runs on for a line.","cites":["ev_{part}"]}}"#
                )
            })
            .collect();
        format!(r#"{{"notes":[{}],"gaps":[]}}"#, notes.join(","))
    };
    let replies = vec![
        reader(1),
        reader(2),
        reader(3),
        call("first"),
        ANSWER.to_string(),
    ];
    (i, replies)
}

fn noted(log: &RunLog) -> Vec<&str> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Emit(Frame::Noted { words }) => Some(words.as_str()),
            _ => None,
        })
        .collect()
}

/// S325: when the writing call does not fit, the part readers' notes are cut first, evenly and at
/// whole lines from the top; what was looked up is kept whole, and the step and the reading say so.
#[test]
fn the_writing_call_cuts_the_part_readers_notes_before_what_was_looked_up() {
    let (i, replies) = in_parts();
    let replies: Vec<&str> = replies.iter().map(String::as_str).collect();
    let unbounded = sent(&drive_with(i.clone(), &replies, long));
    let (whole, last) = unbounded.last().expect("the writing call");
    assert!(last.contains("Part 3 note 8") && last.contains("RESULT FOR first"));

    // Room for the writing call less about half of the readers' notes.
    let mut tight = i.clone();
    tight.limits.write_chars = u32::try_from(whole - 900).expect("fits");
    tight.limits.prompt_chars = tight.limits.write_chars;
    let log = drive_with(tight.clone(), &replies, long);
    let fitted = sent(&log);
    let (total, last) = fitted.last().expect("the writing call");
    assert!(*total <= tight.limits.write_chars as usize, "{total}");
    assert!(
        last.contains("RESULT FOR first"),
        "what was looked up is whole"
    );
    for part in 1..=3 {
        assert!(
            last.contains(&format!(
                "Part {part} of 3 (the rest of its reader's notes were cut to fit your context):"
            )),
            "{last}"
        );
        // Each part keeps its first notes, whole, and loses its last.
        assert!(last.contains(&format!("Part {part} note 1:")));
        assert!(!last.contains(&format!("Part {part} note 8:")));
    }
    let said = noted(&log);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0]
            .starts_with("To fit the model's context, each part reader's notes were cut to about ")
            && said[0].ends_with(" tokens; what was looked up was kept whole."),
        "{}",
        said[0]
    );
    match &log.outcome {
        Some(Outcome::Delivered { reading, .. }) => {
            assert!(reading.notes_cut);
            assert_eq!(reading.set_aside, 0);
            assert!(
                reading.words().ends_with(
                    " To fit the model's context, the part readers' notes were cut before the answer was written."
                ),
                "{}",
                reading.words()
            );
        }
        other => panic!("expected a delivery, got {other:?}"),
    }
}

/// S325's failure state: with no room for any reader's note, the notes are set aside and said to be,
/// and the lookup, the latest result, is still kept.
#[test]
fn with_no_room_for_any_readers_note_the_notes_are_set_aside_and_the_lookup_kept() {
    let (i, replies) = in_parts();
    let replies: Vec<&str> = replies.iter().map(String::as_str).collect();
    let unbounded = sent(&drive_with(i.clone(), &replies, long));
    let (whole, _) = unbounded.last().expect("the writing call");
    let mut tight = i.clone();
    tight.limits.write_chars = u32::try_from(whole - 1_400).expect("fits");
    tight.limits.prompt_chars = tight.limits.write_chars;
    let log = drive_with(tight, &replies, long);
    let fitted = sent(&log);
    let (_, last) = fitted.last().expect("the writing call");
    assert!(last.contains("RESULT FOR first"));
    for part in 1..=3 {
        assert!(
            last.contains(&format!(
                "Part {part} of 3: its reader's notes were set aside to fit your context."
            )),
            "{last}"
        );
    }
    assert_eq!(
        noted(&log),
        [
            "To fit the model's context, the part readers' notes were set aside before what was looked up."
        ]
    );
}
