//! Approvals in the loop: a tool whose class asks waits for the person's answer; read tools never ask.

use serde_json::{Value, json};

use super::drive_full;
use crate::*;

fn input() -> RunInput {
    let mut i = RunInput::new(TaskKind::Answer, "What changed on the supplier's site?");
    // Lookups chosen round by round: the parked way (S238).
    i.limits.at_once = false;
    let offer = |name: &str, class: ToolClass| ToolOffer {
        name: name.into(),
        description: "A tool.".into(),
        schema: json!({
            "type": "object",
            "properties": { "query": { "type": "string" } },
            "required": ["query"],
            "additionalProperties": false
        }),
        class,
    };
    i.tools = vec![
        offer("web_search", ToolClass::B),
        offer("search_project", ToolClass::A),
    ];
    i.limits.plan = false;
    i
}

const BOTH: &str = r#"{"step":"call_tools","calls":[{"name":"web_search","args":{"query":"supplier news"},"why":"see what was reported"},{"name":"search_project","args":{"query":"supplier"},"why":"find the supplier"}]}"#;
const ANSWER: &str = r#"{"step":"final_answer","claims":[{"text":"The supplier was named.","cites":["ev_1"]}],"caveats":[]}"#;

fn found(_name: &str, _args: &Value) -> ToolOutput {
    ToolOutput {
        text: "{0} the supplier".into(),
        shown: vec![Shown {
            kind: HandleKind::Evidence,
            key: "doc-1:0-12".into(),
        }],
        meter: Meter::default(),
    }
}

fn effects(log: &RunLog) -> Vec<&Effect> {
    log.turns.iter().flat_map(|t| t.effects.iter()).collect()
}

#[test]
fn an_asking_tool_waits_for_the_yes_and_carries_it_and_a_read_tool_never_asks() {
    let log = drive_full(input(), &[BOTH, ANSWER], found, |_| Answer::Allowed);
    let all = effects(&log);
    let asks: Vec<(EffectId, &str)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Ask {
                id, tool, class, ..
            } => {
                assert_eq!(*class, ToolClass::B);
                Some((*id, tool.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].1, "web_search");
    assert!(all.iter().any(|e| matches!(e, Effect::Emit(Frame::ApprovalNeeded { tool, words, .. })
        if tool == "web_search" && words == "Use web_search with {\"query\":\"supplier news\"}. Why: see what was reported.")));
    let tools: Vec<(&str, Option<EffectId>)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { name, approval, .. } => Some((name.as_str(), *approval)),
            _ => None,
        })
        .collect();
    assert_eq!(
        tools,
        [("search_project", None), ("web_search", Some(asks[0].0))]
    );
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

#[test]
fn a_refusal_is_told_to_the_model_and_kept_as_a_step() {
    let log = drive_full(input(), &[BOTH, ANSWER], found, |_| Answer::Refused {
        words: "Not today.".into(),
    });
    let all = effects(&log);
    let ran: Vec<&str> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ran, ["search_project"]);
    assert!(
        all.iter().any(
            |e| matches!(e, Effect::Record(r) if r.reason == "web_search refused: Not today.")
        )
    );
    let told = all.iter().any(|e| matches!(e, Effect::Model { prompt, .. } if prompt.contains(
        "You were not allowed to run web_search({\"query\":\"supplier news\"}). The person said: Not today. Take another way if there is one."
    )));
    assert!(told);
    // The refusal is said on the step list, in the words it was given in (S190).
    assert!(
        all.iter()
            .any(|e| matches!(e, Effect::Emit(Frame::Noted { words }) if words == "Not today."))
    );
}

#[test]
fn with_nobody_to_ask_the_run_ends_needing_approval() {
    let log = drive_full(input(), &[BOTH, ANSWER], found, |_| Answer::Unattended);
    let Some(outcome @ Outcome::NeedsApproval { tool, .. }) = &log.outcome else {
        panic!("expected needs approval, got {:?}", log.outcome);
    };
    assert_eq!(tool, "web_search");
    assert_eq!(outcome.ending(), Ending::NeedsApproval);
    assert_eq!(
        outcome.words(),
        "Stopped: web_search needs your approval, and nobody was there to give it. Run the task where you can approve it."
    );
}

/// S069: an unattended run's allowlist allowed the call: it runs on the approval its ask got, and the step
/// says the allowlist allowed it, not the person.
#[test]
fn a_listed_call_runs_and_its_step_names_the_allowlist() {
    let log = drive_full(input(), &[BOTH, ANSWER], found, |_| Answer::Listed);
    let all = effects(&log);
    let ran: Vec<(&str, Option<EffectId>)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { name, approval, .. } => Some((name.as_str(), *approval)),
            _ => None,
        })
        .collect();
    assert_eq!(ran.len(), 2);
    assert!(ran.iter().any(|(n, a)| *n == "web_search" && a.is_some()));
    assert!(all.iter().any(|e| matches!(e, Effect::Record(r)
        if r.reason == "web_search allowed by the run's signed allowlist")));
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S069: a call the allowlist does not cover pauses the run, which ends needing approval and says why.
/// S190: a call that needed no ask runs on the yes the app gave it, and its step says why.
#[test]
fn a_call_that_needed_no_ask_runs_and_its_step_says_why() {
    let log = drive_full(input(), &[BOTH, ANSWER], found, |_| Answer::NoAskNeeded {
        words: "it changes a file the Companion itself made".into(),
    });
    let all = effects(&log);
    assert!(
        all.iter().any(
            |e| matches!(e, Effect::Tool { name, approval: Some(_), .. } if name == "web_search")
        ),
        "the call runs, carrying its ask"
    );
    assert!(all.iter().any(|e| matches!(e, Effect::Record(r)
        if r.reason == "web_search needed no ask: it changes a file the Companion itself made")));
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S190: a stated list of changes to files is asked as a list, each file on its own line with what
/// will be done to it, and never as raw arguments; any other ask keeps its words.
#[test]
fn a_list_of_changes_is_asked_as_a_list() {
    let mut i = input();
    i.tools.push(ToolOffer {
        name: "state_changes".into(),
        description: "State the files a task will change.".into(),
        schema: json!({
            "type": "object",
            "properties": { "changes": { "type": "array", "items": {
                "type": "object",
                "properties": { "path": { "type": "string" }, "does": { "type": "string" } },
                "required": ["path", "does"],
                "additionalProperties": false
            } } },
            "required": ["changes"],
            "additionalProperties": false
        }),
        class: ToolClass::B,
    });
    let stated = r#"{"step":"call_tools","calls":[{"name":"state_changes","args":{"changes":[{"path":"notes/plan.md","does":"create"},{"path":"budget.md","does":"change"}]},"why":"write the plan and bring the budget up to date"}]}"#;
    let log = drive_full(i, &[stated, ANSWER], found, |_| Answer::Allowed);
    let asked: Vec<&str> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Emit(Frame::ApprovalNeeded { tool, words, .. }) if tool == "state_changes" => {
                Some(words.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        [
            "Change these 2 files?\n\u{2022} Create notes/plan.md\n\u{2022} Change budget.md\nWhy: write the plan and bring the budget up to date."
        ]
    );
    // One file reads as one; and an ask that is no list keeps its words.
    assert_eq!(
        crate::run::ask_words_of(
            "state_changes",
            &json!({"changes":[{"path":"a.md","does":"create"}]}),
            ""
        ),
        "Change this file?\n\u{2022} Create a.md"
    );
    assert_eq!(
        crate::run::ask_words_of(
            "web_search",
            &json!({"query":"supplier news"}),
            "see what was reported"
        ),
        "Use web_search with {\"query\":\"supplier news\"}. Why: see what was reported."
    );
    // A list the card cannot say whole, with something that is not create or change, is not reworded.
    assert!(
        crate::run::ask_words_of(
            "state_changes",
            &json!({"changes":[{"path":"a.md","does":"delete"}]}),
            ""
        )
        .starts_with("Use state_changes with")
    );
}

#[test]
fn a_pause_ends_the_run_needing_approval_with_why() {
    let log = drive_full(input(), &[BOTH, ANSWER], found, |_| Answer::Paused {
        words: "web_search is not on this run's allowlist.".into(),
    });
    let Some(outcome @ Outcome::NeedsApproval { tool, paused, .. }) = &log.outcome else {
        panic!("expected needs approval, got {:?}", log.outcome);
    };
    assert_eq!(tool, "web_search");
    assert_eq!(
        paused.as_deref(),
        Some("web_search is not on this run's allowlist.")
    );
    assert_eq!(outcome.ending(), Ending::NeedsApproval);
    assert_eq!(
        outcome.words(),
        "Paused for you: web_search is not on this run's allowlist. Run the task where you can approve it."
    );
    let ran = effects(&log)
        .iter()
        .any(|e| matches!(e, Effect::Tool { name, .. } if name == "web_search"));
    assert!(!ran);
    // An outcome kept before S069 reads without the pause.
    let kept: Outcome = serde_json::from_value(json!({
        "outcome": "needs_approval", "tool": "web_search", "words": "Use web_search."
    }))
    .expect("old outcome");
    assert!(matches!(kept, Outcome::NeedsApproval { paused: None, .. }));
}

/// S069: a call the allowlist blocks does not run; the block is said on the step list, kept on the step,
/// and told to the model, which goes on another way.
#[test]
fn a_block_is_said_kept_on_the_step_and_told_to_the_model() {
    let log = drive_full(input(), &[BOTH, ANSWER], found, |_| Answer::Blocked {
        words: "its arguments would come from Private material.".into(),
    });
    let all = effects(&log);
    let ran: Vec<&str> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ran, ["search_project"]);
    assert!(all.iter().any(|e| matches!(e, Effect::Record(r)
        if r.reason == "web_search blocked: its arguments would come from Private material")));
    assert!(
        all.iter()
            .any(|e| matches!(e, Effect::Emit(Frame::Noted { words })
        if words == "Blocked: its arguments would come from Private material."))
    );
    assert!(all.iter().any(|e| matches!(e, Effect::Model { prompt, .. } if prompt.contains(
        "You may not run web_search({\"query\":\"supplier news\"}): its arguments would come from Private material. Take another way if there is one."
    ))));
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
}

/// S071: a run offered a command tool at class (b), with the commands known only to read as data.
fn command_input() -> RunInput {
    let mut i = RunInput::new(TaskKind::Answer, "Is the working tree clean?");
    // Lookups chosen round by round: the parked way (S238).
    i.limits.at_once = false;
    i.tools = vec![ToolOffer {
        name: "run_command".into(),
        description: "Run a command.".into(),
        schema: json!({
            "type": "object",
            "properties": {
                "command": { "type": "array", "items": { "type": "string" } },
                "write_project": { "type": "boolean" }
            },
            "required": ["command"],
            "additionalProperties": false
        }),
        class: ToolClass::B,
    }];
    i.read_only = vec![ReadOnlyCalls {
        tool: "run_command".into(),
        words: "command".into(),
        unset: vec!["write_project".into()],
        commands: vec![
            KnownCommand {
                program: "ls".into(),
                ..KnownCommand::default()
            },
            KnownCommand {
                program: "git".into(),
                then: vec!["status".into(), "diff".into()],
                never: vec!["--output".into()],
            },
            KnownCommand {
                program: "find".into(),
                then: Vec::new(),
                never: vec!["-delete".into(), "-exec".into()],
            },
        ],
    }];
    i.limits.plan = false;
    i
}

/// S071: only a command known to read is class (a); every other call keeps the tool's own class.
#[test]
fn a_call_is_class_a_only_when_a_read_only_rule_covers_it() {
    let i = command_input();
    let class = |args: Value| i.class_of("run_command", &args);
    for covered in [
        json!({"command": ["ls"]}),
        json!({"command": ["ls", "-la", "notes"]}),
        json!({"command": ["git", "status"]}),
        json!({"command": ["git", "diff", "--stat"], "write_project": false}),
        json!({"command": ["git", "status"], "write_project": null}),
        json!({"command": ["find", ".", "-name", "*.md"]}),
    ] {
        assert_eq!(class(covered.clone()), ToolClass::A, "{covered}");
    }
    for asks in [
        json!({"command": ["rm", "-rf", "notes"]}),
        json!({"command": ["/bin/ls"]}),
        json!({"command": ["./ls"]}),
        json!({"command": ["git"]}),
        json!({"command": ["git", "push"]}),
        json!({"command": ["git", "-C", "elsewhere", "status"]}),
        json!({"command": ["git", "diff", "--output=notes/plan.md"]}),
        json!({"command": ["git", "diff", "--output", "notes/plan.md"]}),
        json!({"command": ["find", ".", "-delete"]}),
        json!({"command": ["find", ".", "-exec", "rm", "{}", ";"]}),
        json!({"command": ["ls"], "write_project": true}),
        json!({"command": ["ls"], "write_project": "no"}),
        json!({"command": "ls"}),
        json!({"command": ["ls", 3]}),
        json!({"command": []}),
        json!({}),
    ] {
        assert_eq!(class(asks.clone()), ToolClass::B, "{asks}");
    }
    // The rule is one tool's: another tool's call with the same words keeps its own class.
    let mut other = command_input();
    other.tools[0].name = "run_script".into();
    assert_eq!(
        other.class_of("run_script", &json!({"command": ["ls"]})),
        ToolClass::B
    );
    // A run kept before S071 reads back with no rule.
    let mut kept = serde_json::to_value(command_input()).expect("json");
    kept.as_object_mut().expect("object").remove("read_only");
    let kept: RunInput = serde_json::from_value(kept).expect("an old input");
    assert_eq!(
        kept.class_of("run_command", &json!({"command": ["ls"]})),
        ToolClass::B
    );
}

/// S071: a known read-only command runs without asking; any other command asks first, and runs on the
/// yes its own ask got.
#[test]
fn a_read_only_command_runs_without_asking_and_another_asks() {
    const CALLS: &str = r#"{"step":"call_tools","calls":[{"name":"run_command","args":{"command":["git","status"]},"why":"see what changed"},{"name":"run_command","args":{"command":["make","test"]},"why":"run the tests"}]}"#;
    let log = drive_full(command_input(), &[CALLS, ANSWER], found, |_| {
        Answer::Allowed
    });
    let all = effects(&log);
    let asks: Vec<(EffectId, &Value)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Ask {
                id, args, class, ..
            } => {
                assert_eq!(*class, ToolClass::B);
                Some((*id, args))
            }
            _ => None,
        })
        .collect();
    assert_eq!(asks.len(), 1, "only the command that is not known to read");
    assert_eq!(asks[0].1, &json!({"command": ["make", "test"]}));
    let ran: Vec<(&Value, Option<EffectId>)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { args, approval, .. } => Some((args, *approval)),
            _ => None,
        })
        .collect();
    assert_eq!(
        ran,
        [
            (&json!({"command": ["git", "status"]}), None),
            (&json!({"command": ["make", "test"]}), Some(asks[0].0)),
        ]
    );
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));

    // Refused, the other command does not run; the read-only one still did.
    let log = drive_full(command_input(), &[CALLS, ANSWER], found, |_| {
        Answer::Refused {
            words: "Not now.".into(),
        }
    });
    let ran: Vec<&Value> = effects(&log)
        .iter()
        .filter_map(|e| match e {
            Effect::Tool { args, .. } => Some(args),
            _ => None,
        })
        .collect();
    assert_eq!(ran, [&json!({"command": ["git", "status"]})]);
}

/// S343: a list of changes named in the same step as a change it covers is put to the person first,
/// alone, and the change is asked only once the list has been answered and kept; and the model is told
/// its calls again with a long text given as its length, never repeated whole.
#[test]
fn a_list_of_changes_is_asked_before_the_change_it_names_and_a_long_text_is_not_told_again() {
    let mut i = RunInput::new(TaskKind::Answer, "Add a line to the plan.");
    i.limits.at_once = false;
    i.limits.plan = false;
    let offer = |name: &str, schema: Value| ToolOffer {
        name: name.into(),
        description: "A tool.".into(),
        schema,
        class: ToolClass::B,
    };
    i.tools = vec![
        offer(
            "write_file",
            json!({"type": "object", "properties": {"path": {"type": "string"}, "content": {"type": "string"}},
                "required": ["path"], "additionalProperties": false}),
        ),
        offer(
            "state_changes",
            json!({"type": "object", "properties": {"changes": {"type": "array", "items": {"type": "object",
                    "properties": {"path": {"type": "string"}, "does": {"type": "string"}},
                    "required": ["path", "does"], "additionalProperties": false}}},
                "required": ["changes"], "additionalProperties": false}),
        ),
    ];
    let text = "A line of the plan. ".repeat(40);
    // The list is given as its one item, which is read as a list of one.
    let step = json!({"step": "call_tools", "calls": [
        {"name": "write_file", "args": {"path": "plan.md", "content": text}, "why": "write the plan"},
        {"name": "state_changes", "args": {"path": "plan.md", "does": "change"}, "why": "say what changes"}
    ]})
    .to_string();
    let done = |_: &str, _: &Value| ToolOutput {
        text: "Done.".into(),
        shown: Vec::new(),
        meter: Meter::default(),
    };
    let log = drive_full(i, &[&step, ANSWER], done, |_| Answer::Allowed);
    // Each ask in a turn of its own, the list's first, and the list's tool run before the change is asked.
    let order: Vec<String> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Ask { tool, .. } => Some(format!("ask {tool}")),
            Effect::Tool { name, .. } => Some(format!("run {name}")),
            _ => None,
        })
        .collect();
    assert_eq!(
        order,
        [
            "ask state_changes",
            "run state_changes",
            "ask write_file",
            "run write_file"
        ]
    );
    assert!(effects(&log).into_iter().any(|e| matches!(e, Effect::Ask { tool, args, .. }
        if tool == "state_changes" && *args == json!({"changes": [{"path": "plan.md", "does": "change"}]}))));
    let prompts: Vec<&String> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect();
    // One model call made both; the next is told the write by its path and its text's length, and no
    // later prompt holds the text.
    assert!(
        prompts[1].contains(
            "write_file({\"content\":\"(800 characters, as you gave them)\",\"path\":\"plan.md\"}):"
        ),
        "{}",
        prompts[1]
    );
    assert!(prompts[1..].iter().all(|p| !p.contains(&text)));
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S343: a run whose call to a tool that changes something was blocked is offered that tool no more,
/// so it delivers what it has; the lookups stay.
#[test]
fn a_changing_tool_blocked_once_is_offered_no_more() {
    let mut i = input();
    i.acts = vec!["web_search".into()];
    let asks = r#"{"step":"call_tools","calls":[{"name":"web_search","args":{"query":"supplier news"},"why":"see what was reported"}]}"#;
    let log = drive_full(i, &[asks, ANSWER], found, |_| Answer::Blocked {
        words: "that is not to be changed in this task.".into(),
    });
    let prompts: Vec<&String> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect();
    let offered = |p: &str| {
        p.split("Tools you may call:\n")
            .nth(1)
            .and_then(|b| b.split("\n\n").next())
            .is_some_and(|b| b.contains("- web_search:"))
    };
    assert!(offered(prompts[0]));
    assert!(prompts[1].contains("You may not run web_search("));
    assert!(!offered(prompts[1]), "blocked: {}", prompts[1]);
    assert!(offered_lookup(prompts[1]));
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S343: after two steps running in which the model asked for calls and none could run, it may call
/// no more, and is told to write from what it has.
#[test]
fn two_steps_in_which_no_call_could_run_end_the_tool_rounds() {
    let wrong = r#"{"step":"call_tools","calls":[{"name":"search_project","args":{"words":"supplier"},"why":"find the supplier"}]}"#;
    let log = drive_full(input(), &[wrong, wrong, ANSWER], found, |_| Answer::Allowed);
    let prompts: Vec<&String> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect();
    assert!(prompts[1].contains("Tool rounds left:"), "{}", prompts[1]);
    assert!(
        prompts[2].contains("No more tool calls: write final_answer now from what you have."),
        "{}",
        prompts[2]
    );
    assert!(
        !effects(&log)
            .into_iter()
            .any(|e| matches!(e, Effect::Tool { .. }))
    );
}

/// Whether a prompt still offers the read tool of [`input`].
fn offered_lookup(prompt: &str) -> bool {
    prompt
        .split("Tools you may call:\n")
        .nth(1)
        .and_then(|b| b.split("\n\n").next())
        .is_some_and(|b| b.contains("- search_project:"))
}

/// S343: one item is read as a list of one only where it is one: an argument that is not the item's,
/// or one the item requires left out, stays for the check to correct.
#[test]
fn only_a_whole_item_is_read_as_a_list_of_one() {
    let tools = [ToolOffer {
        name: "state_changes".into(),
        description: "A tool.".into(),
        schema: json!({"type": "object", "properties": {"changes": {"type": "array", "items": {"type": "object",
                "properties": {"path": {"type": "string"}, "does": {"type": "string"}},
                "required": ["path", "does"], "additionalProperties": false}}},
            "required": ["changes"], "additionalProperties": false}),
        class: ToolClass::B,
    }];
    let call = |args: Value| crate::turn::AskedCall {
        name: "state_changes".into(),
        args,
        why: String::new(),
        part: None,
    };
    let read = |args: Value| crate::turn::one_as_a_list(&tools, call(args)).args;
    assert_eq!(
        read(json!({"path": "a.md", "does": "change"})),
        json!({"changes": [{"path": "a.md", "does": "change"}]})
    );
    let right = json!({"changes": [{"path": "a.md", "does": "change"}]});
    assert_eq!(read(right.clone()), right);
    // The call's own why, repeated among its arguments, is no argument.
    assert_eq!(
        read(json!({"changes": [{"path": "a.md", "does": "change"}], "why": "one row", "part": 2})),
        right
    );
    for left in [
        json!({"path": "a.md"}),
        json!({"path": "a.md", "does": "change", "whole": true}),
        json!({}),
    ] {
        assert_eq!(read(left.clone()), left);
    }
}

/// S343: the very call that already changed something is not asked or run a second time, and the run
/// is then offered the changing tools no more: it gives its reply.
#[test]
fn a_change_already_made_is_not_made_or_asked_again() {
    let mut i = input();
    i.acts = vec!["web_search".into()];
    let asks = r#"{"step":"call_tools","calls":[{"name":"web_search","args":{"query":"supplier news"},"why":"see what was reported"}]}"#;
    let log = drive_full(i, &[asks, asks, ANSWER], found, |_| Answer::Allowed);
    let all = effects(&log);
    let count = |f: &dyn Fn(&Effect) -> bool| all.iter().filter(|e| f(e)).count();
    assert_eq!(count(&|e| matches!(e, Effect::Ask { .. })), 1, "asked once");
    assert_eq!(
        count(&|e| matches!(e, Effect::Tool { name, .. } if name == "web_search")),
        1,
        "run once"
    );
    let prompts: Vec<&String> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect();
    let offered = |p: &str| {
        p.split("Tools you may call:\n")
            .nth(1)
            .and_then(|b| b.split("\n\n").next())
            .is_some_and(|b| b.contains("- web_search:"))
    };
    assert!(prompts[2].contains(
        "web_search did not run again: you already made exactly this call and it is done."
    ));
    assert!(offered(prompts[1]));
    assert!(!offered(prompts[2]), "repeated: {}", prompts[2]);
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S345: a tool withheld from a run because its change goes in through the editor is neither offered
/// nor run when the model names it all the same, and the person is asked nothing.
#[test]
fn a_tool_withheld_from_the_runs_kind_is_not_run_when_the_model_names_it() {
    let mut i = input();
    i.acts = vec!["web_search".into()];
    i.editor_tools = vec!["web_search".into()];
    i.editor_kinds = vec![TaskKind::Answer];
    let asks = r#"{"step":"call_tools","calls":[{"name":"web_search","args":{"query":"supplier news"},"why":"see what was reported"}]}"#;
    let log = drive_full(i, &[asks, ANSWER], found, |_| Answer::Allowed);
    let all = effects(&log);
    assert!(!all.iter().any(|e| matches!(e, Effect::Ask { .. })));
    assert!(!all.iter().any(|e| matches!(e, Effect::Tool { .. })));
    let prompts: Vec<&String> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect();
    let offered = |p: &str| {
        p.split("Tools you may call:\n")
            .nth(1)
            .and_then(|b| b.split("\n\n").next())
            .is_some_and(|b| b.contains("- web_search:"))
    };
    assert!(!offered(prompts[0]) && offered_lookup(prompts[0]));
    assert!(
        prompts[1]
            .contains("web_search is not offered for this task: give your result as your reply."),
        "{}",
        prompts[1]
    );
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
}

/// The run as its log leaves it, rebuilt as the app rebuilds it.
fn rebuilt(log: &RunLog) -> Run {
    let mut run = Run::start(log.input.clone());
    for turn in &log.turns {
        let _ = run.next();
        run.feed(turn.results.clone());
    }
    run
}

/// An Edit that may call one tool that changes something, class (b).
fn editing() -> RunInput {
    let mut i = input();
    i.task.kind = TaskKind::Edit;
    i.acts = vec!["web_search".into()];
    i
}

const ASKS_TO_CHANGE: &str = r#"{"step":"call_tools","calls":[{"name":"web_search","args":{"query":"the row"},"why":"put the row in"}]}"#;
const REVIEWED: &str = r#"{"step":"final_document","title":"","sections":[],"missing":[],"caveats":[],"changes":[{"find":"| old |","replace":"| new |\n| old |","why":"The row."}]}"#;

fn changes_of(log: &RunLog) -> Vec<Suggested> {
    match &log.outcome {
        Some(Outcome::Delivered {
            delivery: Delivery::Document { changes, .. },
            ..
        }) => changes.clone(),
        other => panic!("a document, not {other:?}"),
    }
}

/// S350: an Edit whose run asked to change something with a tool suggests no change to the open
/// document, whether the person allowed the change or not; the run says it acted with a tool.
#[test]
fn an_edit_that_asked_to_change_something_with_a_tool_suggests_nothing_for_the_open_document() {
    let allowed = drive_full(editing(), &[ASKS_TO_CHANGE, REVIEWED], found, |_| {
        Answer::Allowed
    });
    assert!(changes_of(&allowed).is_empty());
    assert!(rebuilt(&allowed).acted_with_a_tool());
    let refused = drive_full(editing(), &[ASKS_TO_CHANGE, REVIEWED], found, |_| {
        Answer::Refused {
            words: "Not allowed".into(),
        }
    });
    assert!(changes_of(&refused).is_empty());
    assert!(rebuilt(&refused).acted_with_a_tool());
    assert_eq!(
        replay(&refused),
        Ok(refused.outcome.clone().expect("an outcome"))
    );
}

/// S350: an Edit that called no tool that changes something keeps its review of the open document, and
/// so does one that only named a tool withheld from it (S345).
#[test]
fn an_edit_that_changed_nothing_with_a_tool_keeps_its_review_of_the_open_document() {
    let plain = drive_full(editing(), &[REVIEWED], found, |_| Answer::Allowed);
    assert_eq!(changes_of(&plain).len(), 1);
    assert!(!rebuilt(&plain).acted_with_a_tool());
    let mut i = editing();
    i.editor_tools = vec!["web_search".into()];
    i.editor_kinds = vec![TaskKind::Edit];
    let withheld = drive_full(i, &[ASKS_TO_CHANGE, REVIEWED], found, |_| Answer::Allowed);
    assert_eq!(changes_of(&withheld).len(), 1);
    assert!(!rebuilt(&withheld).acted_with_a_tool());
}
