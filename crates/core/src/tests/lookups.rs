//! S238 (ADR 0110): the analysis names every lookup the task needs, code runs them side by side with no
//! model call between them, and the writer writes once from what they found.

use serde_json::{Value, json};

use super::{GOOD, input, reply};
use crate::*;

fn offer(name: &str, arg: &str) -> ToolOffer {
    ToolOffer {
        name: name.into(),
        description: format!("Looks up by {arg}."),
        schema: json!({
            "type": "object",
            "properties": { arg: { "type": "string" } },
            "required": [arg],
            "additionalProperties": false
        }),
        class: ToolClass::A,
    }
}

/// An answer over the core tests' material, with tools over the documents, the Wiki and the map, and the
/// Wiki's index to orient the analysis.
fn answer() -> RunInput {
    let mut i = input(TaskKind::Answer);
    i.tools = vec![
        offer("search_project", "query"),
        offer("read_document", "document"),
        offer("read_page", "page"),
        offer("resolve", "name"),
    ];
    i.orientation = Some("Casebook: the delay\nReference: the supplier".into());
    i
}

const PLAN: &str = r#"{"approach":"Find what the documents and the map say of the delay.","look_for":["the delay"],
  "lookups":[
    {"name":"search_project","args":{"query":"delay"},"why":"what the documents say","part":1},
    {"name":"search_project","args":{"query":"late delivery"},"why":"another wording","part":1},
    {"name":"read_page","args":{"page":"casebook/delay"},"why":"the Wiki's chapter"},
    {"name":"resolve","args":{"name":"the delay"},"why":"its place in the map"}],
  "parts":[{"part":"what led to the delay","look_for":["cause"]}]}"#;

/// Each tool's scripted answer: `read_page` fails when `failing` holds it.
fn tools(failing: &'static [&'static str]) -> impl Fn(&str, &Value) -> Result<ToolOutput, String> {
    move |name, _| {
        if failing.contains(&name) {
            return Err(format!("{name} could not be read"));
        }
        Ok(ToolOutput {
            text: format!("{{0}} what {name} found"),
            shown: vec![Shown {
                kind: HandleKind::Evidence,
                key: format!("doc-9:{}-{}", name.len(), name.len() + 10),
            }],
            meter: Meter::default(),
        })
    }
}

/// Drives a run, answering each model effect with the next reply and each tool with `tool`, which may
/// fail; System One is absent.
fn drive(
    input: RunInput,
    replies: &[&str],
    tool: impl Fn(&str, &Value) -> Result<ToolOutput, String>,
) -> RunLog {
    drive_deciding(input, replies, tool, |_| Decision::Absent)
}

/// As [`drive`], System One answering each question on its state with `decide`.
fn drive_deciding(
    input: RunInput,
    replies: &[&str],
    tool: impl Fn(&str, &Value) -> Result<ToolOutput, String>,
    decide: impl Fn(&str) -> Decision,
) -> RunLog {
    let mut run = Run::start(input.clone());
    let mut log = RunLog::new(input);
    let mut replies = replies.iter();
    loop {
        match run.next() {
            Next::Done(outcome) => {
                log.outcome = Some(outcome);
                return log;
            }
            Next::Effects(effects) => {
                let results: Vec<EffectResult> = effects
                    .iter()
                    .filter_map(|e| match e {
                        Effect::Model { id, .. } => {
                            Some(reply(*id, replies.next().copied().unwrap_or("{}")))
                        }
                        Effect::Tool { id, name, args, .. } => Some(match tool(name, args) {
                            Ok(output) => EffectResult::Tool { id: *id, output },
                            Err(message) => EffectResult::Failed {
                                id: *id,
                                failure: Failure {
                                    problem: "tool".into(),
                                    message,
                                    next_step: String::new(),
                                },
                            },
                        }),
                        Effect::Ask { id, .. } => Some(EffectResult::Asked {
                            id: *id,
                            answer: Answer::Allowed,
                        }),
                        Effect::Decide { id, state, .. } => Some(EffectResult::Decided {
                            id: *id,
                            decision: decide(state),
                        }),
                        Effect::Emit(_) | Effect::Record(_) => None,
                    })
                    .collect();
                run.feed(results.clone());
                log.turns.push(Turn { effects, results });
            }
        }
    }
}

/// Each model call's system prompt's first words, prompt and schema, in order.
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

fn delivered(log: &RunLog) -> bool {
    matches!(log.outcome, Some(Outcome::Delivered { .. }))
}

/// Criterion 1: the analysis, shown the Wiki's index, is asked for every lookup, each a call with its
/// arguments, in place of the tools it means to use.
#[test]
fn the_analysis_is_shown_the_index_and_names_each_lookup_with_its_arguments() {
    let log = drive(answer(), &[PLAN, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    let (prompt, schema) = &m[0];
    assert!(prompt.contains("Casebook: the delay"), "{prompt}");
    let lookups = &schema["properties"]["lookups"];
    assert_eq!(lookups["maxItems"], 16);
    assert_eq!(
        lookups["items"]["properties"]["name"]["enum"],
        json!(["search_project", "read_document", "read_page", "resolve"])
    );
    assert_eq!(lookups["items"]["required"], json!(["name", "args", "why"]));
    assert!(schema["properties"].get("tools").is_none());
    assert_eq!(
        schema["required"],
        json!(["approach", "look_for", "lookups", "parts"])
    );
}

/// Criteria 2 and 3: the lookups run side by side in one step, "Looking up 4 things", with no model
/// call among them, and the writer then writes once, offered no tools: two model calls in all.
#[test]
fn code_runs_every_lookup_at_once_and_the_writer_writes_once() {
    let log = drive(answer(), &[PLAN, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let looked = log
        .turns
        .iter()
        .find(|t| t.effects.iter().any(|e| matches!(e, Effect::Tool { .. })))
        .expect("a turn of lookups");
    let tools_run: Vec<&str> = looked
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        tools_run,
        ["search_project", "search_project", "read_page", "resolve"]
    );
    assert!(
        !looked
            .effects
            .iter()
            .any(|e| matches!(e, Effect::Model { .. })),
        "no model call among the lookups"
    );
    assert!(looked.effects.iter().any(|e| matches!(e,
        Effect::Emit(Frame::StepStarted { words, .. }) if words == "Looking up 4 things")));
    // One turn of tools in all, and two model calls: the analysis and the writing.
    let tool_turns = log
        .turns
        .iter()
        .filter(|t| t.effects.iter().any(|e| matches!(e, Effect::Tool { .. })))
        .count();
    assert_eq!(tool_turns, 1);
    let m = models(&log);
    assert_eq!(m.len(), 2, "the analysis, then the writing");
    let (writing, schema) = &m[1];
    assert!(writing.contains("What the tools showed:"), "{writing}");
    assert!(writing.contains("what read_page found"), "{writing}");
    assert!(!writing.contains("Tools you may call:"), "{writing}");
    assert!(
        schema.get("anyOf").is_none(),
        "the writer is offered no tool round"
    );
    assert_eq!(
        schema["properties"]["step"]["enum"],
        json!(["final_answer"])
    );
    // Each lookup's step carries the plan's reason for it.
    assert!(
        log.turns
            .iter()
            .flat_map(|t| t.effects.iter())
            .any(|e| matches!(e,
        Effect::Record(r) if r.reason == "the Wiki's chapter"))
    );
}

/// A plan naming no lookup makes none, at once as round by round (S239 holds).
#[test]
fn a_plan_naming_no_lookup_goes_straight_to_the_writer() {
    let none = r#"{"approach":"Answer from the material.","look_for":[],"lookups":[],"parts":[{"part":"the delay","look_for":[]}]}"#;
    let log = drive(answer(), &[none, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(
        !log.turns
            .iter()
            .flat_map(|t| t.effects.iter())
            .any(|e| matches!(e, Effect::Tool { .. }))
    );
    assert_eq!(models(&log).len(), 2);
}

/// Criterion 5: a lookup that fails is said on its line and the rest go on.
#[test]
fn a_lookup_that_fails_is_said_and_the_rest_go_on() {
    let log = drive(answer(), &[PLAN, GOOD], tools(&["read_page"]));
    assert!(delivered(&log), "{:?}", log.outcome);
    // Said on the call's own line (S251): a frame naming the call by its effect, with why in the
    // person's words, and no note that repeats it with the tool's name and arguments.
    let failed: Vec<(EffectId, String, String)> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Emit(Frame::ToolFailed {
                effect, name, why, ..
            }) => Some((*effect, name.clone(), why.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0].1, "read_page");
    assert_eq!(failed[0].2, "read_page could not be read");
    let asked = log.turns.iter().flat_map(|t| t.effects.iter()).any(
        |e| matches!(e, Effect::Tool { id, name, .. } if *id == failed[0].0 && name == "read_page"),
    );
    assert!(asked, "the frame names the call that failed");
    let said = noted(&log);
    assert!(
        !said.iter().any(|w| w.contains("Couldn't look up")),
        "{said:?}"
    );
    assert!(!said.iter().any(|w| w.contains("lookups failed")));
    let (writing, _) = &models(&log)[1];
    assert!(writing.contains("what resolve found"));
    assert!(writing.contains("read_page({\"page\":\"casebook/delay\"}) failed"));
}

/// Criterion 5: every lookup failing says so, and the writer writes from what it was shown, saying what
/// it could not read.
#[test]
fn every_lookup_failing_is_said_and_the_writer_says_what_it_could_not_read() {
    let all: &'static [&'static str] = &["search_project", "read_page", "resolve"];
    let log = drive(answer(), &[PLAN, GOOD], tools(all));
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(
        noted(&log)
            .iter()
            .any(|w| w
                == "All 4 lookups failed: the writing goes on from what the run already held.")
    );
    let (writing, _) = &models(&log)[1];
    assert!(
        writing.contains("Every lookup failed: search_project("),
        "{writing}"
    );
    assert!(writing.contains("say in caveats what could not be read"));
}

/// Criterion 5: a lookup naming a tool there is not, or with arguments that do not fit, is told to the
/// analysis in a line, once; named wrong again, it is left out, and the step says so.
#[test]
fn a_lookup_that_cannot_run_is_corrected_once_then_left_out() {
    let wrong = r#"{"approach":"Look.","look_for":[],"lookups":[
        {"name":"search_project","args":{"query":"delay"},"why":"the documents"},
        {"name":"read_document","args":{"page":"memo"},"why":"the memo"}],
      "parts":[{"part":"the delay","look_for":[]}]}"#;
    // Corrected the second time: both run.
    let right = r#"{"approach":"Look.","look_for":[],"lookups":[
        {"name":"search_project","args":{"query":"delay"},"why":"the documents"},
        {"name":"read_document","args":{"document":"memo"},"why":"the memo"}],
      "parts":[{"part":"the delay","look_for":[]}]}"#;
    let log = drive(answer(), &[wrong, right, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    assert_eq!(
        m.len(),
        3,
        "the analysis, asked again once, then the writing"
    );
    assert!(
        m[1].0.contains(
            "Some lookups you named cannot run. read_document: document is missing. Name each again"
        ),
        "{}",
        m[1].0
    );
    let ran = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter(|e| matches!(e, Effect::Tool { .. }))
        .count();
    assert_eq!(ran, 2);

    // Wrong twice: the plan is not asked a third time; the good lookup runs and the step says what was
    // left out.
    let log = drive(answer(), &[wrong, wrong, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(models(&log).len(), 3);
    let ran: Vec<String> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Tool { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ran, ["search_project"]);
    assert!(noted(&log).iter().any(|w| w
        == "Left out a lookup the plan named that cannot run: read_document: document is missing."));
}

/// The same lookup named twice runs once, and past the most a plan may name the rest are left out,
/// saying so.
#[test]
fn a_lookup_named_twice_runs_once_and_past_the_most_the_rest_are_said() {
    let mut i = answer();
    i.limits.lookups = 2;
    let log = drive(i, &[PLAN, GOOD], tools(&[]));
    // PLAN names four distinct lookups; two run.
    let ran = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter(|e| matches!(e, Effect::Tool { .. }))
        .count();
    assert_eq!(ran, 2);
    assert!(
        noted(&log)
            .iter()
            .any(|w| w == "Only the first 2 lookups the plan named run; 2 more were left out.")
    );

    let twice = r#"{"approach":"Look.","look_for":[],"lookups":[
        {"name":"search_project","args":{"query":"delay"},"why":"the documents"},
        {"name":"search_project","args":{"query":"delay"},"why":"the documents again"}],
      "parts":[{"part":"the delay","look_for":[]}]}"#;
    let log = drive(answer(), &[twice, GOOD], tools(&[]));
    let ran = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter(|e| matches!(e, Effect::Tool { .. }))
        .count();
    assert_eq!(ran, 1);
}

/// Material read in parts is read first; the lookups then run at once, and the writer writes from both.
#[test]
fn after_a_reading_in_parts_the_lookups_run_at_once_then_the_writer_writes() {
    let mut i = answer();
    i.limits.read_chars = 60;
    let notes = r#"{"notes":[],"gaps":[]}"#;
    let log = drive(i, &[PLAN, notes, notes, notes, GOOD], tools(&[]));
    let order: Vec<&str> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model {
                role: Role::PartReader,
                ..
            } => Some("part"),
            Effect::Model { .. } => Some("model"),
            Effect::Tool { .. } => Some("tool"),
            _ => None,
        })
        .collect();
    // The analysis, its parts' readers, the four lookups, then the writer (whose answer, citing what
    // the parts did not show, then goes to the repair).
    assert_eq!(
        order[..9],
        [
            "model", "part", "part", "part", "tool", "tool", "tool", "tool", "model"
        ],
        "{order:?}"
    );
}

/// The parked way: with the lever off, the plan names its tools and the model chooses its lookups
/// round by round, as before.
#[test]
fn with_the_lever_off_the_plan_names_tools_and_the_rounds_choose_lookups() {
    let mut i = answer();
    i.limits.at_once = false;
    let plan = r#"{"approach":"Look.","look_for":[],"tools":["search_project"],"parts":[{"part":"the delay","look_for":[]}]}"#;
    let round = r#"{"step":"call_tools","calls":[{"name":"search_project","args":{"query":"delay"},"why":"the documents","part":1}]}"#;
    let log = drive(i, &[plan, round, GOOD], tools(&[]));
    let m = models(&log);
    assert!(m[0].1["properties"].get("tools").is_some());
    assert!(m[0].1["properties"].get("lookups").is_none());
    assert!(m[1].1.get("anyOf").is_some(), "a round may call tools");
    assert_eq!(m.len(), 3);
}

/// A tool that changes something is no lookup: the plan's schema never offers it, a plan naming it is
/// told so, and the writer alone may call it, after the lookups; a lookup the writer asks for does not
/// run.
#[test]
fn a_tool_that_changes_something_is_the_writers_and_never_a_lookup() {
    let mut i = answer();
    let mut write = offer("write_file", "path");
    write.class = ToolClass::B;
    i.tools.push(write);
    i.acts = vec!["write_file".into()];
    let named = r#"{"approach":"Look, then write.","look_for":[],"lookups":[
        {"name":"search_project","args":{"query":"delay"},"why":"the documents"},
        {"name":"write_file","args":{"path":"note.md"},"why":"keep a note"}],
      "parts":[{"part":"the delay","look_for":[]}]}"#;
    let right = r#"{"approach":"Look, then write.","look_for":[],"lookups":[
        {"name":"search_project","args":{"query":"delay"},"why":"the documents"}],
      "parts":[{"part":"the delay","look_for":[]}]}"#;
    let writes = r#"{"step":"call_tools","calls":[
        {"name":"write_file","args":{"path":"note.md"},"why":"keep a note","part":1},
        {"name":"resolve","args":{"name":"the delay"},"why":"one more look","part":1}]}"#;
    let log = drive(i, &[named, right, writes, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    assert_eq!(
        m[0].1["properties"]["lookups"]["items"]["properties"]["name"]["enum"],
        json!(["search_project", "read_document", "read_page", "resolve"])
    );
    assert!(m[1].0.contains(
        "write_file changes something, so it is no lookup: it is called when the task is written."
    ));
    // The writer is offered the changing tool alone.
    assert_eq!(
        m[2].1["anyOf"][0]["properties"]["calls"]["items"]["properties"]["name"]["enum"],
        json!(["write_file"])
    );
    assert!(
        m[2].0.contains("Tools you may call:\n- write_file:"),
        "{}",
        m[2].0
    );
    let callable = m[2]
        .0
        .split("Tools you may call:\n")
        .nth(1)
        .and_then(|b| b.split("\n\n").next());
    assert!(
        callable.is_some_and(|b| !b.contains("- search_project:")),
        "{callable:?}"
    );
    let ran: Vec<String> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Tool { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ran, ["search_project", "write_file"]);
    assert!(
        m[3].0
            .contains("resolve did not run: the lookups are done; write from what they found.")
    );
}

/// S240: a first writing that names lookups for what it lacks gets one further pass, run at once, and
/// writes again, offered no further lookups.
#[test]
fn a_writing_that_names_lookups_gets_one_pass_at_once_and_writes_again() {
    let first = r#"{"step":"final_answer","claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"],"part":1}],"caveats":[],"gaps":[{"part":1,"words":"who decided"}],
      "lookups":[{"name":"resolve","args":{"name":"the board"},"why":"who decided","part":1},{"name":"search_project","args":{"query":"board decided"},"why":"who decided"}]}"#;
    let again = r#"{"step":"final_answer","claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"],"part":1}],"caveats":[],"gaps":[]}"#;
    let log = drive(answer(), &[PLAN, first, again], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    assert_eq!(m.len(), 3, "the analysis, the first writing, the second");
    let lookups = &m[1].1["properties"]["lookups"];
    assert_eq!(
        lookups["items"]["properties"]["name"]["enum"],
        json!(["search_project", "read_document", "read_page", "resolve"])
    );
    assert!(
        m[1].1["required"]
            .as_array()
            .is_some_and(|r| r.contains(&json!("lookups")))
    );
    assert!(
        m[1].0
            .contains("Lookups you may name for what you were not shown")
    );
    assert!(m[1].1.get("anyOf").is_none(), "no tool round");
    // The second writing: shown what the pass found, offered no further lookups.
    assert!(m[2].1["properties"].get("lookups").is_none());
    assert!(!m[2].0.contains("Lookups you may name"));
    assert!(m[2].0.contains("What you named missing was looked for once more: resolve {\"name\":\"the board\"}; search_project {\"query\":\"board decided\"}."), "{}", m[2].0);
    let tool_turns = log
        .turns
        .iter()
        .filter(|t| t.effects.iter().any(|e| matches!(e, Effect::Tool { .. })))
        .count();
    assert_eq!(
        tool_turns, 2,
        "the lookups at once, then the pass's, at once"
    );
    assert!(
        noted(&log)
            .iter()
            .any(|w| w == "The first writing named what it lacked: looking once more, at once.")
    );
    // The pass is a step of its own, saying it is a second look, its count the calls under it (S251).
    let steps: Vec<(String, usize)> = log
        .turns
        .iter()
        .filter_map(|t| {
            let words = t.effects.iter().find_map(|e| match e {
                Effect::Emit(Frame::StepStarted { words, .. }) if words.starts_with("Looking") => {
                    Some(words.clone())
                }
                _ => None,
            })?;
            let calls = t
                .effects
                .iter()
                .filter(|e| matches!(e, Effect::Tool { .. }))
                .count();
            Some((words, calls))
        })
        .collect();
    assert_eq!(
        steps,
        [
            ("Looking up 4 things".to_string(), 4),
            ("Looking once more for 2 things".to_string(), 2)
        ]
    );
}

/// S251: why a lookup failed is said as a person reads it: the tool's name, the argument's name and
/// the advice meant for a model are taken off the tool's one-line correction.
#[test]
fn why_a_lookup_failed_is_said_without_the_tools_name_or_advice_for_a_model() {
    let call = |name: &str, args: serde_json::Value| AskedCall {
        name: name.into(),
        args,
        why: String::new(),
        part: None,
    };
    let paths = call(
        "causal_paths",
        json!({"from": "furnace failure", "to": "opening date change"}),
    );
    assert_eq!(
        crate::run::why_for_a_person(
            &paths,
            r#"causal_paths: to: nothing in the map is called "opening date change"; try resolve with a shorter name, or search_project for the words."#
        ),
        r#"nothing in the map is called "opening date change""#
    );
    let read = call("read_document", json!({"path": "minutes.docx"}));
    assert_eq!(
        crate::run::why_for_a_person(
            &read,
            "read_document could not run: The document could not be read."
        ),
        "The document could not be read"
    );
    assert_eq!(
        crate::run::why_for_a_person(&read, "Not in this project."),
        "Not in this project"
    );
    assert_eq!(
        crate::run::why_for_a_person(&read, "read_document: "),
        "it could not be done"
    );
}

/// S240: an answer that names a gap and no lookup is still looked for, a search of the documents for each,
/// so an absence is stated only after looking (ADR 0089); named again, the gap stands as a caveat, and a
/// pass that found nothing says what it looked for.
#[test]
fn a_gap_named_with_no_lookup_is_searched_for_and_a_pass_finding_nothing_says_so() {
    let gap = r#"{"step":"final_answer","claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"],"part":1}],"caveats":[],"gaps":[{"part":1,"words":"who decided"}],"lookups":[]}"#;
    let still = r#"{"step":"final_answer","claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"],"part":1}],"caveats":[],"gaps":[{"part":1,"words":"who decided"}]}"#;
    let nothing = |_: &str, _: &Value| -> Result<ToolOutput, String> {
        Ok(ToolOutput {
            text: "Nothing matches.".into(),
            shown: vec![],
            meter: Meter::default(),
        })
    };
    let log = drive(answer(), &[PLAN, gap, still], nothing);
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome);
    };
    let searched: Vec<Value> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Tool { name, args, .. } if name == "search_project" => Some(args.clone()),
            _ => None,
        })
        .collect();
    assert!(
        searched.contains(&json!({"query": "who decided"})),
        "{searched:?}"
    );
    assert!(
        delivery.caveats().iter().any(|c| c
            == r#"Looked once more for what was missing, with search_project {"query":"who decided"}, and found nothing more."#),
        "{:?}",
        delivery.caveats()
    );
    assert_eq!(models(&log).len(), 3);
}

/// S355: a gap is a sentence, and the search takes so many characters: each gap is searched for in its
/// own words, as many whole ones as the search's own limit holds, counted as the tools count them, so
/// none is refused for its length. The step's reason and the caveat still name the gap whole, and a gap
/// with no word in it is not searched for.
#[test]
fn a_gap_is_searched_for_in_as_many_of_its_words_as_the_search_takes() {
    let long = "whether the café’s owner, Zoë Brontë, agreed to the résumé of works that the supplier \
                sent in March (the naïve reading of the minutes says she did, the façade contractor’s \
                letter says she did not), and on what date the première of the reopened dining room was \
                finally set once the kitchen passed its inspection";
    assert!(long.chars().count() > 200 && long.len() > long.chars().count());
    let writing = |gaps: &[&str]| {
        json!({"step":"final_answer","claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"],"part":1}],
               "caveats":[],"gaps": gaps.iter().map(|w| json!({"part":1,"words":w})).collect::<Vec<_>>(),"lookups":[]})
        .to_string()
    };
    let (first, again) = (writing(&[long, "—", "who decided"]), writing(&[long]));
    // The search as the tools offer it: its query holds 200 characters at most, and says so.
    let mut i = answer();
    i.tools[0].schema["properties"]["query"] =
        json!({"type":"string","minLength":1,"maxLength":200});
    let searched = std::cell::RefCell::new(Vec::new());
    let search = |name: &str, args: &Value| -> Result<ToolOutput, String> {
        if name == "search_project" {
            let query = args["query"].as_str().unwrap_or_default().to_string();
            // As the tool's own check reads it (cc-tools' schema): characters, never bytes.
            if query.chars().count() > 200 {
                return Err("search_project: query must be at most 200 characters".into());
            }
            searched.borrow_mut().push(query);
        }
        Ok(ToolOutput {
            text: "Nothing matches.".into(),
            shown: vec![],
            meter: Meter::default(),
        })
    };
    let log = drive(i, &[PLAN, &first, &again], search);
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome);
    };
    // The plan's own two searches, then the pass's: the long gap cut at a whole word, and the short one whole.
    let searched = searched.into_inner();
    let cut = searched
        .iter()
        .find(|q| q.starts_with("whether the café’s owner"))
        .unwrap_or_else(|| panic!("{searched:?}"));
    assert!(cut.chars().count() <= 200, "{cut}");
    assert!(cut.chars().count() > 150, "as many words as fit: {cut}");
    let flat = long.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.starts_with(cut.as_str()), "the gap's own words: {cut}");
    assert!(
        flat[cut.len()..].starts_with([' ', ',', ')']),
        "cut at a whole word: {cut}"
    );
    assert!(cut.ends_with(char::is_alphanumeric), "{cut}");
    assert!(
        searched.contains(&"who decided".to_string()),
        "{searched:?}"
    );
    // No search was refused, and the gap with no word in it was never searched for.
    assert!(
        !searched.iter().any(|q| q.contains('—')) && searched.len() == 4,
        "{searched:?}"
    );
    let failed = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter(|e| matches!(e, Effect::Emit(Frame::ToolFailed { .. })))
        .count();
    assert_eq!(failed, 0);
    // The step that searched gives the whole gap as its reason, and the caveat names it whole.
    let reasons: Vec<&str> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Record(r) => Some(r.reason.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        reasons
            .iter()
            .any(|r| r.contains(&flat) || r.contains(long)),
        "{reasons:?}"
    );
    assert!(
        delivery.caveats().iter().any(|c| c.contains(long)),
        "{:?}",
        delivery.caveats()
    );
}

/// S240: one pass, never more; the follow-up switched off, none; and the rounds are gone from the run.
#[test]
fn there_is_one_pass_at_most_and_none_with_the_follow_up_off() {
    let first = r#"{"step":"final_answer","claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"],"part":1}],"caveats":[],"gaps":[{"part":1,"words":"who decided"}],"lookups":[{"name":"resolve","args":{"name":"the board"},"why":"who decided"}]}"#;
    // Named again in the second writing, the lookups do not run: it is delivered.
    let log = drive(answer(), &[PLAN, first, first], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(models(&log).len(), 3);

    let mut off = answer();
    off.limits.investigate_rounds = 0;
    let log = drive(off, &[PLAN, first], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    assert_eq!(m.len(), 2, "no pass with the follow-up off");
    assert!(m[1].1["properties"].get("lookups").is_none());
}

/// S240: an unchecked kind's writing may name lookups for what it marked missing, and writes again.
#[test]
fn a_draft_may_name_lookups_for_what_it_marked_missing() {
    let mut i = answer();
    i.task = Task {
        kind: TaskKind::Draft,
        text: "Add a section on the delay.".into(),
    };
    let plan = r#"{"approach":"Draft it.","look_for":[],"lookups":[{"name":"search_project","args":{"query":"delay"},"why":"the delay"}],"parts":[{"part":"the section","look_for":[]}]}"#;
    let first = r#"{"step":"final_document","title":"","sections":[{"heading":"The delay","paragraphs":["Parts came late [missing: the date]."]}],"missing":["the date"],"caveats":[],"lookups":[{"name":"search_project","args":{"query":"delivery date"},"why":"the date"}]}"#;
    let again = r#"{"step":"final_document","title":"","sections":[{"heading":"The delay","paragraphs":["Parts came late in March."]}],"missing":[],"caveats":[]}"#;
    let log = drive(i, &[plan, first, again], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    assert_eq!(m.len(), 3);
    assert!(
        m[2].0.contains("Write the whole final_document again"),
        "{}",
        m[2].0
    );
}

/// S264: what an unchecked kind writes names no part of the plan. The writer is told the parts are for
/// it alone, and a label that comes back all the same is taken off its heading or paragraph; a sentence
/// that only speaks of a part is the writer's own and is kept.
#[test]
fn a_draft_names_no_part_of_the_plan() {
    let mut i = answer();
    i.task = Task {
        kind: TaskKind::Draft,
        text: "Add a section on the delay.".into(),
    };
    let plan = r#"{"approach":"Draft it.","look_for":[],"lookups":[],"parts":[{"part":"the causes","look_for":[]},{"part":"what happens next","look_for":[]}]}"#;
    let drafted = r###"{"step":"final_document","title":"The delay","sections":[
      {"heading":"Part 1 – the causes","paragraphs":["Part 1: the furnace failed.","Part 2 of the works slipped a week.","**Part 1**"]},
      {"heading":"## Part 2 - what happens next","paragraphs":["Part 2 – what is still open.","Part 7 – a part the plan never had."]}],
      "missing":[],"caveats":[]}"###;
    let log = drive(i, &[plan, drafted], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    assert!(
        m[1].0.contains("The parts are for you alone: never write a part's number or the word Part in the text or its headings."),
        "{}",
        m[1].0
    );
    assert!(!m[1].0.contains("label each claim with its part"));
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("a delivery, not {:?}", log.outcome);
    };
    let Delivery::Document { sections, .. } = delivery else {
        panic!("a document, not {delivery:?}");
    };
    assert_eq!(sections[0].heading, "The causes");
    let first: Vec<&str> = sections[0].claims.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(
        first,
        ["The furnace failed.", "Part 2 of the works slipped a week."]
    );
    assert_eq!(sections[1].heading, "## What happens next");
    let second: Vec<&str> = sections[1].claims.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(
        second,
        ["What is still open.", "Part 7 – a part the plan never had."]
    );
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// The found lines System One was asked about, by their text.
fn ranked_lines(log: &RunLog) -> Vec<String> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Decide { state, .. } => state.split("Found: ").nth(1).map(str::to_string),
            _ => None,
        })
        .collect()
}

/// S241: by ranking, System One scores each line found against the task and the writer is shown the
/// best within a size, each under what was called, in the order found.
#[test]
fn by_ranking_the_writer_is_shown_the_lines_system_one_scores_highest_within_a_size() {
    let mut i = answer();
    i.limits.material = WriterMaterial::Rank;
    // Room for one line of about 30 characters.
    i.limits.writer_chars = 40;
    let p = |yes: f64| {
        let yes_s = "bears".to_string();
        let no_s = "does_not".to_string();
        Decision::choice("bears", [(&yes_s, &yes), (&no_s, &(1.0 - yes))], 0.5)
    };
    let log = drive_deciding(i, &[PLAN, GOOD], tools(&[]), |state| {
        if state.contains("what resolve found") {
            p(0.9)
        } else {
            p(0.1)
        }
    });
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(
        ranked_lines(&log).len(),
        4,
        "each line found, not what was called"
    );
    let (writing, _) = &models(&log)[1];
    assert!(
        writing.contains(
            "What the lookups found, chosen for the task:\nresolve({\"name\":\"the delay\"}):\nev_"
        ),
        "{writing}"
    );
    assert!(!writing.contains("what read_page found"), "{writing}");
    assert!(!writing.contains("What the tools showed:"));
    assert!(noted(&log).iter().any(|w| w == "Kept 1 of the 4 lines found for the writer, those System One ranks highest for the task."));
}

/// S385: a line System One could not rank counts as a half, so it is kept before lines it ranked low
/// and never cut first.
#[test]
fn a_line_system_one_could_not_rank_is_kept_before_lines_it_ranked_low() {
    let mut i = answer();
    i.limits.material = WriterMaterial::Rank;
    // Room for one line of about 30 characters.
    i.limits.writer_chars = 40;
    let p = |yes: f64| {
        let yes_s = "bears".to_string();
        let no_s = "does_not".to_string();
        Decision::choice("bears", [(&yes_s, &yes), (&no_s, &(1.0 - yes))], 0.5)
    };
    let log = drive_deciding(i, &[PLAN, GOOD], tools(&[]), |state| {
        if state.contains("what resolve found") {
            Decision::Failed {
                words: "The host did not answer.".into(),
            }
        } else {
            p(0.1)
        }
    });
    assert!(delivered(&log), "{:?}", log.outcome);
    let (writing, _) = &models(&log)[1];
    assert!(
        writing.contains(
            "What the lookups found, chosen for the task:\nresolve({\"name\":\"the delay\"}):\nev_"
        ),
        "{writing}"
    );
}

/// S241: System One not answering, the writer is shown the lines in the lookups' own order, and the
/// step says so.
#[test]
fn with_no_system_one_the_lines_keep_the_lookups_own_order_and_it_is_said() {
    let mut i = answer();
    i.limits.material = WriterMaterial::Rank;
    let log = drive(i, &[PLAN, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let (writing, _) = &models(&log)[1];
    let at = |w: &str| {
        writing
            .find(w)
            .unwrap_or_else(|| panic!("{w} not in {writing}"))
    };
    assert!(at("what search_project found") < at("what read_page found"));
    assert!(at("what read_page found") < at("what resolve found"));
    assert!(noted(&log).iter().any(|w| w == "System One could not rank what was found: the writer is shown 4 of the 4 lines in the lookups' own order."));
}

/// S241: by a brief, the chat model writes what bears, each line keeping its handles, and the writer is
/// shown it in place of what was found.
#[test]
fn by_a_brief_the_writer_is_shown_its_lines_with_their_handles() {
    let mut i = answer();
    i.limits.material = WriterMaterial::Brief;
    let brief = r#"{"lines":[{"text":"The map says what led to the delay.","cites":["ev_4"]},{"text":"An invented line.","cites":["ev_99"]}]}"#;
    let log = drive(i, &[PLAN, brief, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    assert_eq!(m.len(), 3, "the analysis, the brief, the writing");
    assert!(
        m[1].0.contains("What the lookups found:\nsearch_project("),
        "{}",
        m[1].0
    );
    assert!(m[2].0.contains("What the lookups found, chosen for the task:\n[ev_4] The map says what led to the delay."), "{}", m[2].0);
    assert!(!m[2].0.contains("An invented line."));
    assert!(!m[2].0.contains("what read_page found"));
}

/// S241: a brief that keeps no handle is refused, and the ranking chooses instead.
#[test]
fn a_brief_that_keeps_no_handle_is_refused_and_the_ranking_is_used() {
    let mut i = answer();
    i.limits.material = WriterMaterial::Brief;
    let bare = r#"{"lines":[{"text":"Something was late.","cites":[]}]}"#;
    let log = drive(i, &[PLAN, bare, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(ranked_lines(&log).len(), 4, "ranked instead");
    assert!(
        noted(&log)
            .iter()
            .any(|w| w.starts_with("The writer's brief kept no source of what was found: refused"))
    );
    assert!(!models(&log)[2].0.contains("Something was late."));
}

/// S241: by default the writer is shown everything found, as before: nothing chooses.
#[test]
fn by_default_the_writer_is_shown_everything_found() {
    let log = drive(answer(), &[PLAN, GOOD], tools(&[]));
    assert!(ranked_lines(&log).is_empty());
    assert_eq!(models(&log).len(), 2);
    assert!(models(&log)[1].0.contains("What the tools showed:"));
}

/// S244: a plan that names a place in the map by a handle it was never shown is caught before the
/// lookups run and told so in its one correction, in words that fit looking up at once: name the
/// thing by its name. Named by its name, the lookup runs; still a handle, it is left out, the step
/// says so, and the writer is told what was not read.
#[test]
fn a_plan_naming_a_handle_it_was_never_shown_is_told_to_name_the_thing() {
    let invented = r#"{"approach":"Look.","look_for":[],"lookups":[
        {"name":"search_project","args":{"query":"delay"},"why":"the documents"},
        {"name":"resolve","args":{"name":"N73"},"why":"the furnace"}],
      "parts":[{"part":"the delay","look_for":[]}]}"#;
    let by_name = r#"{"approach":"Look.","look_for":[],"lookups":[
        {"name":"search_project","args":{"query":"delay"},"why":"the documents"},
        {"name":"resolve","args":{"name":"the furnace failure"},"why":"the furnace"}],
      "parts":[{"part":"the delay","look_for":[]}]}"#;
    let tools_run = |log: &RunLog| -> Vec<(String, Value)> {
        log.turns
            .iter()
            .flat_map(|t| t.effects.iter())
            .filter_map(|e| match e {
                Effect::Tool { name, args, .. } => Some((name.clone(), args.clone())),
                _ => None,
            })
            .collect()
    };
    let log = drive(answer(), &[invented, by_name, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    assert_eq!(
        m.len(),
        3,
        "the analysis, asked again once, then the writing"
    );
    assert!(
        m[1].0.contains(
            "Some lookups you named cannot run. resolve: N73 is not a handle you have been shown; name the thing by its name, in words."
        ),
        "{}",
        m[1].0
    );
    assert!(!m[1].0.contains("call resolve with its name first"));
    // Nothing ran on the invented handle; named by its name, the lookup runs.
    assert_eq!(
        tools_run(&log),
        [
            ("search_project".to_string(), json!({"query": "delay"})),
            (
                "resolve".to_string(),
                json!({"name": "the furnace failure"})
            ),
        ]
    );
    // A handle the run was shown is no fault: the material's own stands.
    let shown = r#"{"approach":"Look.","look_for":[],"lookups":[
        {"name":"resolve","args":{"name":"ev_1"},"why":"the passage"}],
      "parts":[{"part":"the delay","look_for":[]}]}"#;
    let log = drive(answer(), &[shown, GOOD], tools(&[]));
    assert_eq!(models(&log).len(), 2, "no correction");
    assert_eq!(tools_run(&log).len(), 1);

    // Still a handle after the correction: left out, said on the step, and the writer is told.
    let log = drive(answer(), &[invented, invented, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let m = models(&log);
    assert_eq!(m.len(), 3, "never asked a third time");
    assert_eq!(tools_run(&log).len(), 1, "the good lookup runs");
    assert!(
        noted(&log).iter().any(|w| w.starts_with(
            "Left out a lookup the plan named that cannot run: resolve: N73 is not a handle"
        )),
        "{:?}",
        noted(&log)
    );
    assert!(
        m[2].0
            .contains("These lookups were left out, so nothing was read for them: resolve: N73"),
        "{}",
        m[2].0
    );
    assert!(m[2].0.contains("Say in caveats what could not be read."));

    // The plan's prompt asks for names.
    let plan = crate::harness::PLAN.replace('\n', " ");
    assert!(plan.contains("Name each thing in the map by its name, in words"));
    assert!(
        plan.contains(
            "give a handle   such as N3 only when that very handle is in what you are shown"
        ) || plan.contains(
            "give a handle such as N3 only when that very handle is in what you are shown"
        )
    );
}

/// S256: a lookup whose name meant several things, each looked at, says so on the step in its own
/// first line; any other output's first line is no such note.
#[test]
fn a_lookup_that_read_every_match_of_a_name_says_so_on_the_step() {
    assert_eq!(
        crate::run::several_line(
            "\"ada\" means 2 things; looked at both.\n\nFor Ada Byron (PERSON):\n{0} has 1 link"
        ),
        Some("\"ada\" means 2 things; looked at both.".to_string())
    );
    assert_eq!(
        crate::run::several_line(
            "\"ada\" means 5 things; looked at the 3 closest, 2 passed over.\n"
        ),
        Some("\"ada\" means 5 things; looked at the 3 closest, 2 passed over.".to_string())
    );
    assert_eq!(
        crate::run::several_line("{0} \"Ada Byron\" (PERSON) has 1 link:"),
        None
    );
    assert_eq!(crate::run::several_line(""), None);

    // In a run: the note is on the lookups' step, and the writer is shown each thing's result.
    let several = |name: &str, _: &Value| {
        Ok(ToolOutput {
            text: format!(
                "\"the delay\" means 2 things; looked at both.\n\nFor Launch delay (EVENT):\n{{0}} what {name} found"
            ),
            shown: vec![Shown {
                kind: HandleKind::Evidence,
                key: "doc-9:1-9".into(),
            }],
            meter: Meter::default(),
        })
    };
    let log = drive(answer(), &[PLAN, GOOD], several);
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(
        noted(&log)
            .iter()
            .any(|w| w == "\"the delay\" means 2 things; looked at both."),
        "{:?}",
        noted(&log)
    );
    let (writing, _) = &models(&log)[1];
    assert!(writing.contains("For Launch delay (EVENT):"), "{writing}");
}

/// S343: a writer that calls a tool that changes something with a lookup's arguments is told which
/// tool those are for, and that the lookups are done or how to name one, instead of the bare check.
#[test]
fn a_changing_tool_called_with_a_lookups_arguments_is_told_which_tool_reads() {
    let mut i = answer();
    let mut write = offer("write_file", "path");
    write.class = ToolClass::B;
    i.tools.push(write);
    i.acts = vec!["write_file".into()];
    let plan = r#"{"approach":"Look, then write.","look_for":[],"lookups":[
        {"name":"search_project","args":{"query":"delay"},"why":"the documents"}],
      "parts":[{"part":"the delay","look_for":[]}]}"#;
    let writes = r#"{"step":"call_tools","calls":[
        {"name":"write_file","args":{"path":"note.md"},"why":"keep a note","part":1},
        {"name":"write_file","args":{"query":"the delay"},"why":"read it first","part":1}]}"#;
    let log = drive(i, &[plan, writes, GOOD], tools(&[]));
    assert!(delivered(&log), "{:?}", log.outcome);
    let told = models(&log).iter().any(|(prompt, _)| {
        prompt.contains(
            "write_file: path is missing. write_file changes something and looks nothing up: those are the arguments of search_project",
        )
    });
    assert!(told);
    let ran: Vec<String> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Tool { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ran, ["search_project", "write_file"]);
}

/// Each lookup returns one long line, so what was found can be made not to fit.
fn long_tools(name: &str, _args: &Value) -> Result<ToolOutput, String> {
    Ok(ToolOutput {
        text: format!("{{0}} what {name} found {}", "x".repeat(300)),
        shown: vec![Shown {
            kind: HandleKind::Evidence,
            key: format!("doc-9:{}-{}", name.len(), name.len() + 10),
        }],
        meter: Meter::default(),
    })
}

/// The size of each model call as its host counts it: instructions, schema and prompt.
fn call_sizes(log: &RunLog) -> Vec<usize> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model {
                system,
                prompt,
                schema,
                ..
            } => Some(
                system.chars().count()
                    + prompt.chars().count()
                    + schema.as_ref().map_or(0, |s| s.to_string().chars().count()),
            ),
            _ => None,
        })
        .collect()
}

/// S361: chosen to fit, everything found is shown while it fits the writing call, and no model is
/// asked anything.
#[test]
fn while_it_fits_the_writer_is_shown_everything_and_system_one_is_asked_nothing() {
    let mut i = answer();
    i.limits.material = WriterMaterial::Fit;
    let log = drive_deciding(i, &[PLAN, GOOD], long_tools, |_| {
        panic!("nothing is asked while it fits")
    });
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(ranked_lines(&log).is_empty());
    let (writing, _) = &models(&log)[1];
    assert!(writing.contains("What the tools showed:"), "{writing}");
    for name in ["search_project", "read_page", "resolve"] {
        assert!(writing.contains(&format!("what {name} found")), "{writing}");
    }
}

/// S361: past the writing call's room, System One ranks the lines and code keeps the best within
/// that room, so the call fits and no result is set aside by its age.
#[test]
fn past_the_writing_calls_room_system_one_ranks_and_code_keeps_the_best_within_it() {
    let mut i = answer();
    i.limits.material = WriterMaterial::Fit;
    let whole = call_sizes(&drive(i.clone(), &[PLAN, GOOD], long_tools))[1];
    // Room for all but some 250 characters of the four lines found.
    let room = whole - 250;
    i.limits.prompt_chars = u32::try_from(room).expect("a size");
    i.limits.write_chars = 0;
    let p = |yes: f64| {
        let yes_s = "bears".to_string();
        let no_s = "does_not".to_string();
        Decision::choice("bears", [(&yes_s, &yes), (&no_s, &(1.0 - yes))], 0.5)
    };
    let log = drive_deciding(i, &[PLAN, GOOD], long_tools, |state| {
        if state.contains("what resolve found") || state.contains("what read_page found") {
            p(0.9)
        } else {
            p(0.1)
        }
    });
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(ranked_lines(&log).len(), 4, "each line found is ranked");
    let (writing, _) = &models(&log)[1];
    assert!(writing.contains("What the lookups found, chosen for the task:"));
    assert!(writing.contains("what resolve found"), "{writing}");
    assert!(writing.contains("what read_page found"), "{writing}");
    assert!(!writing.contains("what search_project found"), "{writing}");
    assert!(
        call_sizes(&log)[1] <= room,
        "the writing call fits its room"
    );
    let said = noted(&log);
    assert!(said.iter().any(|w| w == "What was found is past what the writer reads at once: kept 2 of the 4 lines, those System One ranks highest for the task."), "{said:?}");
    assert!(!said.iter().any(|w| w.contains("set aside")), "{said:?}");
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S361: past the room with no System One, nothing is chosen by rank: the oldest results are set
/// aside to fit, as before, and the step says so.
#[test]
fn past_its_room_with_no_system_one_the_oldest_results_are_set_aside_and_it_is_said() {
    let mut i = answer();
    i.limits.material = WriterMaterial::Fit;
    let whole = call_sizes(&drive(i.clone(), &[PLAN, GOOD], long_tools))[1];
    i.limits.prompt_chars = u32::try_from(whole - 250).expect("a size");
    i.limits.write_chars = 0;
    let log = drive(i, &[PLAN, GOOD], long_tools);
    assert!(delivered(&log), "{:?}", log.outcome);
    let said = noted(&log);
    assert!(said.iter().any(|w| w == "What was found is past what the writer reads at once, and System One could not rank it: the oldest results are set aside to fit."), "{said:?}");
    let (writing, _) = &models(&log)[1];
    assert!(writing.contains("What the tools showed:"), "{writing}");
    assert!(
        writing.contains("set aside to fit your context"),
        "{writing}"
    );
}

/// S361: with no room left for any line found, nothing is chosen by rank: the oldest results are set
/// aside, which keeps the latest, and the step says so. The writer is never left with none of them.
#[test]
fn with_room_for_no_line_the_latest_result_is_kept_and_it_is_said() {
    let mut i = answer();
    i.limits.material = WriterMaterial::Fit;
    let whole = call_sizes(&drive(i.clone(), &[PLAN, GOOD], long_tools))[1];
    // Too little room for even one of the four lines found, each over 300 characters.
    i.limits.prompt_chars = u32::try_from(whole - 1100).expect("a size");
    i.limits.write_chars = 0;
    let p = |yes: f64| {
        let yes_s = "bears".to_string();
        let no_s = "does_not".to_string();
        Decision::choice("bears", [(&yes_s, &yes), (&no_s, &(1.0 - yes))], 0.5)
    };
    let log = drive_deciding(i, &[PLAN, GOOD], long_tools, |_| p(0.9));
    assert!(delivered(&log), "{:?}", log.outcome);
    let said = noted(&log);
    assert!(said.iter().any(|w| w == "What was found is past what the writer reads at once, and no line of it fits the room left: the oldest results are set aside to fit."), "{said:?}");
    let (writing, _) = &models(&log)[1];
    assert!(writing.contains("What the tools showed:"), "{writing}");
    assert!(
        writing.contains("what resolve found"),
        "the latest is kept: {writing}"
    );
}

/// A draft whose first writing names a lookup for what it marked missing, System One choosing
/// between the further look and stopping at its provisional line.
fn choosing_draft() -> (RunInput, [&'static str; 3]) {
    let mut i = answer();
    i.task = Task {
        kind: TaskKind::Draft,
        text: "Add a section on the delay.".into(),
    };
    i.limits.further = FurtherMode::Provisional { line: FURTHER_LINE };
    let plan = r#"{"approach":"Draft it.","look_for":[],"lookups":[{"name":"search_project","args":{"query":"delay"},"why":"the delay"}],"parts":[{"part":"the section","look_for":[]}]}"#;
    let first = r#"{"step":"final_document","title":"","sections":[{"heading":"The delay","paragraphs":["Parts came late [missing: the date]."]}],"missing":["the date"],"caveats":[],"lookups":[{"name":"search_project","args":{"query":"delivery date"},"why":"the date"}]}"#;
    let again = r#"{"step":"final_document","title":"","sections":[{"heading":"The delay","paragraphs":["Parts came late in March."]}],"missing":[],"caveats":[]}"#;
    (i, [plan, first, again])
}

/// A look-further decision giving `p` to `choice`, and the rest to looking further.
fn further(choice: &str, p: f64) -> Decision {
    let probabilities: std::collections::BTreeMap<String, f64> = if choice == FURTHER_LOOK {
        [
            (FURTHER_LOOK.to_string(), p),
            (FURTHER_STOP.to_string(), 1.0 - p),
        ]
        .into_iter()
        .collect()
    } else {
        [(choice.to_string(), p), (FURTHER_LOOK.to_string(), 1.0 - p)]
            .into_iter()
            .collect()
    };
    Decision::choice(choice, &probabilities, 0.5)
}

/// What System One was asked about a further look, and the step that records its answer.
fn further_asked(log: &RunLog) -> (Vec<String>, Vec<StepRecord>) {
    let effects = || log.turns.iter().flat_map(|t| t.effects.iter());
    let asked = effects()
        .filter_map(|e| match e {
            Effect::Decide {
                state, question, ..
            } if *question == further_question() => Some(state.clone()),
            _ => None,
        })
        .collect();
    let records = effects()
        .filter_map(|e| match e {
            Effect::Record(r) if r.decision.is_some() && r.operation == Operation::Investigate => {
                Some(r.clone())
            }
            _ => None,
        })
        .collect();
    (asked, records)
}

fn tools_ran(log: &RunLog) -> Vec<String> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Tool { name, args, .. } => Some(format!("{name} {args}")),
            _ => None,
        })
        .collect()
}

/// S413: a follow-up bound to the turn before is judged for a further look with the question before
/// it, as its kind is read: its own words alone say too little to judge a writing against.
#[test]
fn a_bound_follow_ups_further_look_is_judged_with_the_question_before_it() {
    let (mut i, replies) = choosing_draft();
    let task = i.task.text.clone();
    i.follow_up = FollowUp::Bound {
        to: "What delayed the cases?".into(),
    };
    let log = drive_deciding(i, &replies, tools(&[]), |_| further(FURTHER_STOP, 0.9));
    assert!(delivered(&log), "{:?}", log.outcome);
    let (asked, _) = further_asked(&log);
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].starts_with(&format!(
            "Task: {task}\nAsked just before it: What delayed the cases?\n\nA first writing is done."
        )),
        "{}",
        asked[0]
    );
}

/// S361: of the two actions code offers, System One sure that the writing stands stops the run: no
/// further look runs, the first writing is delivered, and the step says so.
#[test]
fn system_one_sure_the_writing_stands_stops_the_run_and_the_step_says_so() {
    let (i, replies) = choosing_draft();
    let log = drive_deciding(i, &replies, tools(&[]), |_| further(FURTHER_STOP, 0.9));
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(models(&log).len(), 2, "the analysis and one writing");
    assert_eq!(tools_ran(&log).len(), 1, "the plan's lookup alone");
    let (asked, records) = further_asked(&log);
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].contains("It says it lacks:\n- the date\n\nA further look would run:\nsearch_project {\"query\":\"delivery date\"} (the date)"),
        "{}",
        asked[0]
    );
    assert!(
        records[0]
            .reason
            .ends_with(": sure enough to stop, so the writing stands"),
        "{}",
        records[0].reason
    );
    let delivered = serde_json::to_string(&log.outcome).expect("json");
    assert!(delivered.contains("[missing: the date]"), "{delivered}");
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S361: short of its line, or answered "look further" or "unknown", or with no answer at all, the
/// further look runs, the slower path, and the step says why.
#[test]
fn unsure_unknown_or_unanswered_the_further_look_runs_and_the_step_says_why() {
    for (decision, ends) in [
        (
            further(FURTHER_STOP, 0.6),
            ": not sure enough to stop, so the run looks once more",
        ),
        (
            further(FURTHER_LOOK, 0.9),
            ": not sure enough to stop, so the run looks once more",
        ),
        (
            further(UNKNOWN, 0.9),
            ": not sure enough to stop, so the run looks once more",
        ),
        (Decision::Absent, ", so the run looks once more"),
        (Decision::TooLong, ", so the run looks once more"),
    ] {
        let (i, replies) = choosing_draft();
        let log = drive_deciding(i, &replies, tools(&[]), |_| decision.clone());
        assert!(delivered(&log), "{:?}", log.outcome);
        assert_eq!(models(&log).len(), 3, "it writes again");
        assert_eq!(tools_ran(&log).len(), 2);
        let (_, records) = further_asked(&log);
        assert!(records[0].reason.ends_with(ends), "{}", records[0].reason);
    }
}

/// S361, code's evidence rule overrules: an answer that names a gap looks before it states an
/// absence (ADR 0089), so System One, though it would say stop, is not asked.
#[test]
fn an_answer_naming_a_gap_looks_further_whatever_system_one_would_say() {
    let mut i = answer();
    i.limits.further = FurtherMode::Provisional { line: FURTHER_LINE };
    let first = r#"{"step":"final_answer","claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"],"part":1}],"caveats":[],"gaps":[{"part":1,"words":"who decided"}],"lookups":[{"name":"resolve","args":{"name":"the board"},"why":"who decided"}]}"#;
    let again = r#"{"step":"final_answer","claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"],"part":1}],"caveats":[],"gaps":[]}"#;
    let log = drive_deciding(i, &[PLAN, first, again], tools(&[]), |_| {
        further(FURTHER_STOP, 0.99)
    });
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(further_asked(&log).0.is_empty(), "nothing is asked");
    assert_eq!(models(&log).len(), 3, "the look ran and it wrote again");
    assert!(
        tools_ran(&log)
            .iter()
            .any(|t| t.starts_with("resolve {\"name\":\"the board\"}"))
    );
}

/// S361, at the epic's review: a writing of a plan with no parts, as a pick's is, marks what it lacks
/// only as a caveat that begins "Missing:". That is a gap all the same: it looks before it states an
/// absence (ADR 0089), and System One, though it would say stop, is not asked.
#[test]
fn an_answer_marking_something_missing_looks_further_though_its_plan_has_no_parts() {
    let mut i = answer();
    i.limits.further = FurtherMode::Provisional { line: FURTHER_LINE };
    let plan = r#"{"approach":"Look it up.","look_for":[],"lookups":[{"name":"search_project","args":{"query":"delay"},"why":"the delay"}],"parts":[]}"#;
    let first = r#"{"step":"final_answer","claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"]}],"caveats":["Missing: who decided"],"lookups":[{"name":"resolve","args":{"name":"the board"},"why":"who decided"}]}"#;
    let again = r#"{"step":"final_answer","claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"]}],"caveats":[]}"#;
    let log = drive_deciding(i, &[plan, first, again], tools(&[]), |_| {
        further(FURTHER_STOP, 0.99)
    });
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(further_asked(&log).0.is_empty(), "nothing is asked");
    assert_eq!(models(&log).len(), 3, "the look ran and it wrote again");
    assert!(
        tools_ran(&log)
            .iter()
            .any(|t| t.starts_with("resolve {\"name\":\"the board\"}"))
    );
}

/// S361, code's budget rule overrules: with under a fifth of the budget left the run delivers what
/// it has, though System One would say look further, and says so.
#[test]
fn near_the_budgets_end_the_run_does_not_look_further_whatever_system_one_would_say() {
    let (mut i, replies) = choosing_draft();
    // Each model call spends 500 tokens: after the analysis and the first writing, 200 are left.
    i.budget.tokens = 1200;
    let log = drive_deciding(i, &replies, tools(&[]), |_| further(FURTHER_LOOK, 0.99));
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(further_asked(&log).0.is_empty(), "nothing is asked");
    assert_eq!(models(&log).len(), 2);
    assert_eq!(tools_ran(&log).len(), 1, "no further look");
    assert!(noted(&log).iter().any(|w| w == "The budget is nearly spent: the run does not look further, and delivers what it has."), "{:?}", noted(&log));
}

/// S361, code's safety rule overrules: a tool that changes something is never part of the look
/// System One is offered, and "look further" cannot make it run.
#[test]
fn a_tool_that_changes_something_is_never_in_the_look_system_one_is_offered() {
    let (mut i, [plan, _, again]) = choosing_draft();
    let mut write = offer("write_file", "path");
    write.class = ToolClass::B;
    i.tools.push(write);
    i.acts = vec!["write_file".into()];
    let first = r#"{"step":"final_document","title":"","sections":[{"heading":"The delay","paragraphs":["Parts came late [missing: the date]."]}],"missing":["the date"],"caveats":[],"lookups":[{"name":"write_file","args":{"path":"note.md"},"why":"keep a note"},{"name":"search_project","args":{"query":"delivery date"},"why":"the date"}]}"#;
    let log = drive_deciding(i.clone(), &[plan, first, again], tools(&[]), |_| {
        further(FURTHER_LOOK, 0.99)
    });
    assert!(delivered(&log), "{:?}", log.outcome);
    let (asked, _) = further_asked(&log);
    assert_eq!(asked.len(), 1);
    assert!(!asked[0].contains("write_file"), "{}", asked[0]);
    assert!(!tools_ran(&log).iter().any(|t| t.starts_with("write_file")));
    assert!(
        noted(&log).iter().any(|w| w
            == "Left out of the further look: write_file changes something, so it is no lookup."),
        "{:?}",
        noted(&log)
    );

    // Naming only the changing tool, there is no look to offer: nothing is asked and nothing runs.
    let only = r#"{"step":"final_document","title":"","sections":[{"heading":"The delay","paragraphs":["Parts came late [missing: the date]."]}],"missing":["the date"],"caveats":[],"lookups":[{"name":"write_file","args":{"path":"note.md"},"why":"keep a note"}]}"#;
    let log = drive_deciding(i, &[plan, only], tools(&[]), |_| {
        further(FURTHER_LOOK, 0.99)
    });
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(further_asked(&log).0.is_empty());
    assert!(!tools_ran(&log).iter().any(|t| t.starts_with("write_file")));
}

/// S361: with the choice off, as the core's own default has it, the further look runs unasked.
#[test]
fn with_the_choice_off_the_further_look_runs_unasked() {
    let (mut i, replies) = choosing_draft();
    i.limits.further = FurtherMode::Off;
    let log = drive_deciding(i, &replies, tools(&[]), |_| further(FURTHER_STOP, 0.99));
    assert!(further_asked(&log).0.is_empty());
    assert_eq!(models(&log).len(), 3);
}

/// What four look-ups find of one sentence: the same span twice, the same words again further on in
/// the same document, the same words in another document, and words that say the opposite.
fn telling_tools(name: &str, args: &Value) -> Result<ToolOutput, String> {
    let quote = |key: &str| Shown {
        kind: HandleKind::Evidence,
        key: key.into(),
    };
    let (text, shown) = match (name, args["query"].as_str()) {
        ("search_project", Some("delay")) => (
            "  {0} log.md, chars 0–25: \"The storm held the boat.\"".to_string(),
            vec![quote("span:log.md:0:25")],
        ),
        ("search_project", _) => (
            "  {0} log.md, chars 0–25: \"The storm held the boat.\"\n  {1} log.md, chars 100–125: \"The storm held the boat.\""
                .to_string(),
            vec![quote("span:log.md:0:25"), quote("span:log.md:100:125")],
        ),
        ("read_page", _) => (
            "  {0} diary.md, chars 5–30: \"The storm held the boat.\"".to_string(),
            vec![quote("span:diary.md:5:30")],
        ),
        _ => (
            "  {0} log.md, chars 200–232: \"The storm did not hold the boat.\"".to_string(),
            vec![quote("span:log.md:200:232")],
        ),
    };
    Ok(ToolOutput {
        text,
        shown,
        meter: Meter::default(),
    })
}

/// The quote handles a prompt names, in order, each once.
fn quote_handles(prompt: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in prompt.split(|c: char| !c.is_alphanumeric() && c != '_') {
        if word.starts_with("ev_") && !out.iter().any(|h| h == word) {
            out.push(word.to_string());
        }
    }
    out
}

/// S367: as an evidence packet, the writer is called once with what the look-ups found laid out by
/// what is said. A span found twice is shown once; the same words further on in the same document
/// are folded with their handle kept; the same words in another document stay, as a source that
/// agrees on its own; words that say the opposite stay apart. No handle the look-ups showed is lost.
#[test]
fn as_a_packet_the_writer_is_called_once_with_what_was_found_by_what_it_says() {
    let mut i = answer();
    i.limits.material = WriterMaterial::Fit;
    let fit = drive(i.clone(), &[PLAN, GOOD], telling_tools);
    let (as_found, _) = &models(&fit)[1];
    assert!(as_found.contains("What the tools showed:"), "{as_found}");
    assert!(!as_found.contains("as an evidence packet"), "{as_found}");

    i.limits.material = WriterMaterial::Packet;
    let log = drive_deciding(i, &[PLAN, GOOD], telling_tools, |_| {
        panic!("nothing is asked while it fits")
    });
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(models(&log).len(), 2, "the plan, then the writer once");
    let (writing, _) = &models(&log)[1];
    assert!(!writing.contains("What the tools showed:"), "{writing}");
    let packet = writing
        .split_once("as an evidence packet")
        .map(|(_, rest)| rest)
        .expect("the packet opens");
    assert!(packet.contains("\nEvidence:\n"), "{writing}");
    // Every quote the look-ups showed is still there to cite: none was dropped by folding.
    let found = quote_handles(as_found);
    assert_eq!(
        found.len(),
        5,
        "the material's quote and the four found: {found:?}"
    );
    for handle in &found {
        assert!(writing.contains(handle.as_str()), "{handle} in {writing}");
    }
    // The sentence is shown once for the log and once for the diary, each on its own.
    assert!(
        packet.contains("Said in the same words by 2 sources, each on its own:"),
        "{writing}"
    );
    assert_eq!(
        packet.matches("\"The storm held the boat.\"").count(),
        2,
        "{writing}"
    );
    assert!(packet.contains("log.md, chars 0–25"), "{writing}");
    assert!(packet.contains("diary.md, chars 5–30"), "{writing}");
    assert!(!packet.contains("log.md, chars 100–125"), "{writing}");
    assert!(packet.contains("(the same words again at ev_"), "{writing}");
    // The source that disagrees is a statement of its own.
    assert_eq!(
        packet
            .matches("\"The storm did not hold the boat.\"")
            .count(),
        1,
        "{writing}"
    );
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S460: with the evidence packet, a material line the packet repeats, by its handle or by the
/// passage it quotes, is left out of the writing call, so what was found is sent once; a line it
/// does not repeat stays, and every handle is still there to cite. Off, the material is sent whole.
#[test]
fn what_the_packet_repeats_is_left_out_of_the_material() {
    let material = |once: bool| {
        let mut i = answer();
        i.limits.material = WriterMaterial::Packet;
        i.limits.material_once = once;
        i.material.push(Material {
            kind: HandleKind::Evidence,
            key: "span:log.md:0:25".into(),
            text: "The log, on the boat.".into(),
        });
        i.material.push(Material {
            kind: HandleKind::Evidence,
            key: "span:letter.md:0:25".into(),
            text: "A letter, on the boat. Its passage: \"The storm did not hold the boat.\"".into(),
        });
        let log = drive_deciding(i, &[PLAN, GOOD], telling_tools, |_| {
            panic!("nothing is asked while it fits")
        });
        assert!(delivered(&log), "{:?}", log.outcome);
        let (writing, _) = models(&log)[1].clone();
        let (before, packet) = writing
            .split_once("as an evidence packet")
            .expect("the packet opens");
        let shown = before
            .split_once("\nMaterial, each with its handle in square brackets:\n")
            .map(|(_, m)| m.to_string())
            .expect("the material");
        (shown, packet.to_string(), writing.clone())
    };
    let (whole, _, _) = material(false);
    assert!(whole.contains("The log, on the boat.") && whole.contains("A letter, on the boat."));
    let (once, packet, writing) = material(true);
    assert!(
        once.contains("The supplier missed the March delivery."),
        "{once}"
    );
    assert!(
        !once.contains("The log, on the boat."),
        "named by its handle: {once}"
    );
    assert!(
        !once.contains("A letter, on the boat."),
        "its passage quoted: {once}"
    );
    // What the left-out lines said is still there to cite, under the packet's own handles.
    assert!(
        packet.contains("\"The storm did not hold the boat.\""),
        "{packet}"
    );
    assert!(packet.contains("\"The storm held the boat.\""), "{writing}");
}

#[test]
fn a_list_and_the_state_of_each_is_written_item_by_item_on_the_usual_path() {
    let mut i = answer();
    i.task.text = "Which actions were agreed, and which of them are done?".into();
    i.limits.list_by_item = true;
    let log = drive_deciding(i, &[PLAN, GOOD], telling_tools, |_| {
        panic!("nothing is asked while it fits")
    });
    assert!(delivered(&log), "{:?}", log.outcome);
    let (writing, _) = models(&log)[1].clone();
    assert!(
        writing.contains("The task asks after several things and the state of each"),
        "{writing}"
    );
}
