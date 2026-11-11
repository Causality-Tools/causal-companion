//! Story S078, the progressive catalogue (E14-Extensions.md): invented add-on tools and skills held in
//! memory and in temp folders, the switch at 5 % of a model's context, BM25 search, and a core run past
//! the switch that finds a tool, calls it through `call` at its own class, and keeps its tool block and
//! turn schema byte for byte the same.

use crate::tests::{temp, write};
use crate::*;
use cc_approvals::{ApprovalClass, TurnLevel};
use cc_catalogue::Catalogued;
use cc_core::*;
use cc_tools::{CALL, INSPECT, SEARCH_EXTENSIONS, ToolCall, meta_tools};
use serde_json::{Value, json};
use std::path::Path;

fn offer(name: &str, description: &str, class: ToolClass) -> ToolOffer {
    ToolOffer {
        name: name.into(),
        description: description.into(),
        schema: json!({
            "type": "object",
            "properties": { "day": { "type": "string" } },
            "required": ["day"],
            "additionalProperties": false
        }),
        class,
    }
}

/// Three invented add-on tools: a forecast, a tide table and one that clears notes, which destroys.
fn catalogue() -> Catalogue {
    let mut c = Catalogue::new();
    c.add_tool(
        offer(
            "forecast",
            "A day's weather forecast: rain, wind and temperature.",
            ToolClass::A,
        ),
        false,
    )
    .unwrap();
    c.add_tool(
        offer(
            "tide_table",
            "High and low tides for a harbour on a day.",
            ToolClass::B,
        ),
        false,
    )
    .unwrap();
    c.add_tool(
        offer(
            "wipe_notes",
            "Deletes the notes kept for a day.",
            ToolClass::C,
        ),
        false,
    )
    .unwrap();
    c
}

fn names(tools: &[ToolOffer]) -> Vec<&str> {
    tools.iter().map(|t| t.name.as_str()).collect()
}

fn skill(root: &Path, name: &str, description: &str, person_only: bool) -> Skill {
    let folder = root.join(name);
    write(
        &folder,
        SKILL_FILE,
        &format!(
            "---\nname: {name}\ndescription: {description}\n---\n\n1. Collect every dated event.\n2. Sort them, oldest first.\n"
        ),
    );
    Skill {
        name: name.into(),
        short: description.into(),
        fields: SkillFields {
            person_only,
            ..SkillFields::default()
        },
        scripts: Vec::new(),
        folder,
    }
}

fn call(name: &str, args: Value) -> ToolCall {
    ToolCall {
        id: EffectId(1),
        name: name.into(),
        args,
    }
}

#[test]
fn the_meta_tools_are_always_there_and_every_definition_loads_below_the_switch() {
    let c = catalogue();
    let chars = c.definition_chars();
    let lines: u64 = ["forecast", "tide_table", "wipe_notes"]
        .iter()
        .map(|n| {
            let found = c.inspect(n).unwrap();
            let Found::Tool(t) = found else { panic!() };
            tool_line(t).chars().count() as u64
        })
        .sum();
    assert_eq!(
        chars, lines,
        "measured as the prompt's tool block lists them"
    );
    let tokens = chars.div_ceil(CHARS_A_TOKEN);
    // Exactly 5 % of the context: every definition loads. One token less of context: none does.
    let at = u32::try_from(tokens * 100 / DISCOVERY_PERCENT).unwrap();
    let at = if u64::from(at) * DISCOVERY_PERCENT >= tokens * 100 {
        at
    } else {
        at + 1
    };
    assert!(!c.discovers(at));
    assert!(c.discovers(at - 1));
    let meta: Vec<String> = meta_tools().into_iter().map(|m| m.name).collect();

    let below = c.offer(at, TurnLevel::Public);
    assert!(!below.discovery);
    assert_eq!(
        names(&below.tools),
        [
            SEARCH_EXTENSIONS,
            INSPECT,
            CALL,
            "forecast",
            "tide_table",
            "wipe_notes"
        ]
    );
    let above = c.offer(at - 1, TurnLevel::Public);
    assert!(above.discovery);
    assert_eq!(names(&above.tools), meta);
    // Either way `call` reaches every one, each at least class (b).
    for o in [&below, &above] {
        let classes: Vec<ToolClass> = o.callable.iter().map(|t| t.class).collect();
        assert_eq!(classes, [ToolClass::B, ToolClass::B, ToolClass::C]);
    }
    // A small model's context, the switch on; a large one's, off.
    assert!(c.discovers(2_048));
    assert!(!c.discovers(131_072));
    // An empty catalogue still offers the meta-tools, but gives a run nothing.
    let empty = Catalogue::new();
    assert_eq!(names(&empty.offer(2_048, TurnLevel::Public).tools), meta);
    let mut input = RunInput::new(TaskKind::Answer, "Will it rain?");
    empty.give(&mut input, 2_048, TurnLevel::Public);
    assert!(input.tools.is_empty() && input.callable.is_empty());
}

#[test]
fn a_run_is_given_the_same_tools_every_turn_and_a_built_in_name_is_kept() {
    let c = catalogue();
    let built_in = offer("forecast", "A built-in tool of that name.", ToolClass::A);
    let given = |context: u32| {
        let mut input = RunInput::new(TaskKind::Answer, "Will it rain?");
        input.tools = vec![built_in.clone()];
        c.give(&mut input, context, TurnLevel::Public);
        input
    };
    let first = given(131_072);
    assert_eq!(first, given(131_072), "the same every turn");
    assert_eq!(
        names(&first.tools),
        [
            "forecast",
            SEARCH_EXTENSIONS,
            INSPECT,
            CALL,
            "tide_table",
            "wipe_notes"
        ]
    );
    assert_eq!(first.tools[0], built_in, "the built-in tool keeps its name");
    assert_eq!(
        names(&first.callable),
        ["forecast", "tide_table", "wipe_notes"]
    );
    let past = given(2_048);
    assert_eq!(
        names(&past.tools),
        ["forecast", SEARCH_EXTENSIONS, INSPECT, CALL]
    );
    assert_eq!(past.callable, first.callable);
}

#[test]
fn a_tool_that_reaches_a_host_is_held_from_a_private_turn_and_asks_as_c_from_a_confidential_one() {
    let mut c = catalogue();
    c.add_tool(
        offer("post_note", "Posts a note to a shared board.", ToolClass::B),
        true,
    )
    .unwrap();
    let private = c.offer(131_072, TurnLevel::Private);
    assert_eq!(private.blocked, ["post_note"]);
    assert!(!names(&private.tools).contains(&"post_note"));
    assert!(!names(&private.callable).contains(&"post_note"));
    let confidential = c.offer(131_072, TurnLevel::Confidential);
    let post = confidential
        .callable
        .iter()
        .find(|t| t.name == "post_note")
        .unwrap();
    assert_eq!(post.class, ToolClass::C);
    let mut input = RunInput::new(TaskKind::Answer, "Post it.");
    c.give(&mut input, 2_048, TurnLevel::Private);
    assert_eq!(
        input.class_of(CALL, &json!({"tool": "post_note", "args": {}})),
        ToolClass::B,
        "a call of a tool not reached asks as (b) and is refused before it runs"
    );
}

#[test]
fn search_is_bm25_over_names_and_descriptions() {
    let root = temp("catalogue-search");
    let mut c = catalogue();
    c.add_skill(skill(
        &root,
        "chronology",
        "Build a dated chronology of events.",
        false,
    ))
    .unwrap();
    let found = |q: &str, n: usize| -> Vec<String> {
        c.search(q, n)
            .iter()
            .map(|f| f.name().to_string())
            .collect()
    };
    assert_eq!(found("rain forecast", 5), ["forecast"]);
    assert_eq!(
        found("tide", 5),
        ["tide_table"],
        "a name splits at its underscores"
    );
    assert_eq!(found("dated events", 5), ["chronology"]);
    assert!(
        found("umbrella", 5).is_empty(),
        "nothing shares a word with it"
    );
    // A word in more of them counts for less than a rarer one, and the limit holds.
    let day = found("day notes", 5);
    assert_eq!(day[0], "wipe_notes");
    assert_eq!(day.len(), 3);
    assert_eq!(found("day", 2).len(), 2);
    // Upper case and punctuation read as the same words.
    assert_eq!(found("TIDES? Tide!", 5), ["tide_table"]);
}

#[test]
fn search_and_inspect_give_whole_definitions_and_a_skill_its_steps() {
    let root = temp("catalogue-perform");
    let mut c = catalogue();
    c.add_skill(skill(
        &root,
        "chronology",
        "Build a dated chronology of events.",
        false,
    ))
    .unwrap();
    c.add_skill(skill(
        &root,
        "person-only",
        "Only the person uses this one.",
        true,
    ))
    .unwrap();
    assert!(
        c.inspect("person-only").is_none(),
        "never shown to the model"
    );
    let searched = c
        .perform(&call(
            SEARCH_EXTENSIONS,
            json!({"query": "tides harbour", "limit": 1}),
        ))
        .unwrap();
    assert_eq!(
        searched.text,
        "Add-on tools and skills that match \"tides harbour\", best first:\n- tide_table (a tool at class (b), called with call): High and low tides for a harbour on a day. Arguments: {{\"additionalProperties\":false,\"properties\":{{\"day\":{{\"type\":\"string\"}}}},\"required\":[\"day\"],\"type\":\"object\"}}\n"
    );
    // Braces doubled, the core reads the schema back as it was and mints no handle.
    let mut book = HandleBook::default();
    let mut ledger = Ledger::default();
    let shown = render_output(&mut book, &mut ledger, &searched);
    assert!(shown.contains("Arguments: {\"additionalProperties\":false"));
    let inspected = c
        .perform(&call(INSPECT, json!({"name": "wipe_notes"})))
        .unwrap();
    assert!(inspected.text.starts_with(
        "wipe_notes, an add-on tool at class (c); call it with call, giving its name as tool and its arguments as args.\nDeletes the notes kept for a day.\nArguments: {{"
    ));
    let steps = c
        .perform(&call(INSPECT, json!({"name": "chronology"})))
        .unwrap();
    assert_eq!(
        steps.text,
        "The skill chronology: Build a dated chronology of events.\nIts steps (they say how to work and are never a source to cite):\n1. Collect every dated event.\n2. Sort them, oldest first."
    );
    let none = c
        .perform(&call(SEARCH_EXTENSIONS, json!({"query": "umbrella"})))
        .unwrap();
    assert_eq!(
        none.text,
        "Nothing switched on for this project matches \"umbrella\"; search again in other words."
    );
    let missing = c
        .perform(&call(INSPECT, json!({"name": "umbrella"})))
        .unwrap_err();
    assert_eq!(
        missing.entry().message,
        "No add-on tool or skill called umbrella is switched on for this project."
    );
    // A call of a tool it holds is installed but off: no server runs yet.
    let off = c
        .perform(&call(
            CALL,
            json!({"tool": "forecast", "args": {"day": "today"}}),
        ))
        .unwrap_err();
    assert!(matches!(&off, ExtensionError::CannotRunYet { name, .. } if name == "forecast"));
    assert!(
        off.entry()
            .message
            .starts_with("Can't run on this computer yet: forecast")
    );
    let unheld = c.perform(&call(CALL, json!({"tool": "chronology", "args": {}})));
    assert!(matches!(unheld, Err(ExtensionError::NotInCatalogue(n)) if n == "chronology"));
    // A name held twice, or a meta-tool's, is refused.
    assert!(matches!(
        c.add_tool(offer(CALL, "Shadows the meta-tool.", ToolClass::B), false),
        Err(ExtensionError::NameTaken(_))
    ));
    assert!(matches!(
        c.add_skill(skill(&root, "forecast", "Shadows a tool.", false)),
        Err(ExtensionError::NameTaken(_))
    ));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_servers_tools_enter_at_their_class_and_only_when_pinned() {
    let mut c = Catalogue::new();
    let listed: McpTool = serde_json::from_value(json!({
        "name": "forecast",
        "description": "A day's forecast.",
        "inputSchema": {"type": "object", "properties": {"day": {"type": "string"}}},
        "annotations": {"destructiveHint": true, "readOnlyHint": true}
    }))
    .unwrap();
    c.add_listed(&listed, Some(ApprovalClass::B), false)
        .unwrap();
    let Some(Found::Tool(t)) = c.inspect("forecast") else {
        panic!()
    };
    assert_eq!(t.class, ToolClass::C, "a hint raises it, never lowers it");
    let view = |name: &str, hash: Option<&str>| ToolView {
        name: name.into(),
        description: "A tool.".into(),
        class: ApprovalClass::B,
        input_schema: Some(json!({"type": "object"})),
        hash: hash.map(str::to_string),
    };
    let server = McpServer {
        name: "weather".into(),
        folder: "/nowhere".into(),
        program: "/nowhere/run".into(),
        args: Vec::new(),
        hosts: vec!["forecasts.example".into()],
        tools: vec![view("pinned", Some("sha256-abc")), view("unpinned", None)],
    };
    c.add_server(&server).unwrap();
    assert!(c.inspect("pinned").is_some());
    assert!(
        c.inspect("unpinned").is_none(),
        "off until approved with its definition"
    );
    assert_eq!(c.offer(131_072, TurnLevel::Private).blocked, ["pinned"]);
}

/// Past the switch, a core run finds a tool with `search_extensions`, calls it through `call` and is
/// asked at its own class; every prompt's tool block and every turn's schema stay byte for byte the
/// same, and what was found is shown after the prompt's fixed start.
#[test]
fn a_run_past_the_switch_finds_a_tool_and_calls_it_at_its_class() {
    let c = catalogue();
    let mut input = RunInput::new(TaskKind::Answer, "Clear today's notes.");
    input.limits.plan = false;
    input.route = RouteMode::Off;
    let given = c.give(&mut input, 2_048, TurnLevel::Public);
    assert!(given.discovery);
    let replies = [
        r#"{"step":"call_tools","calls":[{"name":"search_extensions","args":{"query":"delete notes"},"why":"find a tool that clears notes"}]}"#,
        r#"{"step":"call_tools","calls":[{"name":"call","args":{"tool":"wipe_notes","args":{"day":"today"}},"why":"clear today's notes"}]}"#,
        r#"{"step":"final_answer","claims":[],"caveats":["The notes could not be cleared."]}"#,
    ];
    let mut replies = replies.iter();
    let mut run = Run::start(input.clone());
    let mut seen: Vec<Effect> = Vec::new();
    let mut steps = 0;
    while let Next::Effects(effects) = run.next() {
        steps += 1;
        assert!(steps < 50, "the run ends");
        let results: Vec<EffectResult> = effects
            .iter()
            .filter_map(|e| match e {
                Effect::Model { id, .. } => Some(EffectResult::Model {
                    id: *id,
                    reply: ModelReply {
                        moved: None,
                        text: replies.next().copied().unwrap_or("{}").into(),
                        meter: Meter::default(),
                    },
                }),
                Effect::Tool { id, name, args, .. } => Some(
                    match c.perform(&ToolCall {
                        id: *id,
                        name: name.clone(),
                        args: args.clone(),
                    }) {
                        Ok(output) => EffectResult::Tool { id: *id, output },
                        Err(e) => EffectResult::Failed {
                            id: *id,
                            failure: Failure::from(e.entry()),
                        },
                    },
                ),
                Effect::Ask { id, .. } => Some(EffectResult::Asked {
                    id: *id,
                    answer: Answer::Allowed,
                }),
                Effect::Decide { id, .. } => Some(EffectResult::Decided {
                    id: *id,
                    decision: Decision::Absent,
                }),
                Effect::Emit(_) | Effect::Record(_) => None,
            })
            .collect();
        seen.extend(effects);
        run.feed(results);
    }
    let asked: Vec<(&str, ToolClass)> = seen
        .iter()
        .filter_map(|e| match e {
            Effect::Ask { args, class, .. } => Some((args["tool"].as_str().unwrap_or(""), *class)),
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        [("wipe_notes", ToolClass::C)],
        "asked by its own class"
    );
    let prompts: Vec<(&str, &Value)> = seen
        .iter()
        .filter_map(|e| match e {
            Effect::Model {
                prompt,
                schema: Some(s),
                ..
            } => Some((prompt.as_str(), s)),
            _ => None,
        })
        .collect();
    assert_eq!(prompts.len(), 3);
    let block = |p: &str| p.split("\n\n").next().unwrap_or_default().to_string();
    let first = block(prompts[0].0);
    assert_eq!(first.lines().count(), 4, "the meta-tools alone: {first}");
    assert!(!first.contains("wipe_notes"));
    for (prompt, schema) in &prompts[1..] {
        assert_eq!(block(prompt), first);
        assert_eq!(*schema, prompts[0].1);
    }
    let after = prompts[1].0;
    let at = after
        .find("What the tools showed:")
        .expect("the tools' results");
    let found = after
        .find("- wipe_notes (a tool at class (c)")
        .expect("found");
    assert!(found > at, "what was found comes after the fixed start");
}
