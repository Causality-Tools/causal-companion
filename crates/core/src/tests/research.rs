//! Research as a task (S082): a research task is planned as an inquiry, with its seed queries and the
//! sources that bear; it works by the answer's contract and how an inquiry goes; it reads the
//! project's files under the reading floor, as any question does; each search and each page read asks
//! on its own, the plan approving none; and its answer cites a span of a file and of a page. The tools
//! are offers by the web tools' names, answered here: no test reaches a host.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::*;

const PLAN_TEXT: &str = include_str!("../../prompts/core/plan.md");
const RESEARCH_PLAN_TEXT: &str = include_str!("../../prompts/core/research_plan.md");
const ANSWER_TEXT: &str = include_str!("../../prompts/core/answer.md");
const RESEARCH_TEXT: &str = include_str!("../../prompts/core/research.md");

const LIGHTS: &str = "https://pilot.example/lights";
const MEMBERS: &str = "https://pilot.example/members";
const GONE: &str = "https://pilot.example/gone";

fn offer(name: &str, argument: &str, class: ToolClass) -> ToolOffer {
    ToolOffer {
        name: name.into(),
        description: "A tool.".into(),
        schema: json!({
            "type": "object",
            "properties": { argument: { "type": "string" } },
            "required": [argument],
            "additionalProperties": false
        }),
        class,
    }
}

/// A research task over one memo of the project, offered the project's search and, as class (b), the
/// two web tools by their names.
fn input(kind: TaskKind) -> RunInput {
    let mut i = RunInput::new(
        kind,
        "What marks the channel, and when did the quay lights fail?",
    );
    // Lookups chosen round by round: the parked way (S238).
    i.limits.at_once = false;
    i.material = vec![Material {
        kind: HandleKind::Evidence,
        key: "memo:0-32".into(),
        text: "The quay lights failed in March.".into(),
    }];
    i.tools = vec![
        offer("search_project", "query", ToolClass::A),
        offer("web_search", "query", ToolClass::B),
        offer("read_page", "url", ToolClass::B),
    ];
    i.route = RouteMode::Off;
    i
}

const PLAN: &str = r#"{"approach":"Read the memo for the failure, then search the web for what marks a channel.",
  "look_for":["leading lights"],"tools":["search_project","web_search","read_page"],
  "parts":[{"part":"what marks the channel","look_for":["beacons"]},{"part":"when the quay lights failed","look_for":["a month"]}],
  "queries":["leading lights channel"],"sources":["the memo in the project","a pilotage guide on the web"]}"#;
const SEARCHES: &str = r#"{"step":"call_tools","calls":[
  {"name":"web_search","args":{"query":"leading lights channel"},"why":"find a guide","part":1},
  {"name":"search_project","args":{"query":"quay lights"},"why":"find the failure","part":2}]}"#;
const READS: &str = r#"{"step":"call_tools","calls":[
  {"name":"read_page","args":{"url":"https://pilot.example/lights"},"why":"read the guide","part":1},
  {"name":"read_page","args":{"url":"https://pilot.example/members"},"why":"read the members' list","part":1},
  {"name":"read_page","args":{"url":"https://pilot.example/gone"},"why":"read the older guide","part":1}]}"#;
const ANSWER: &str = r#"{"step":"final_answer","claims":[
  {"text":"Leading lights are a pair of beacons that mark a channel.","cites":["ev_2"],"part":1},
  {"text":"The quay lights failed in March.","cites":["ev_1"],"part":2}],
  "caveats":["Two pages could not be read."],"gaps":[]}"#;

/// What each tool gives: the search's leads with no handle, the memo's passage, and one page's text
/// after its handle; the page that is gone fails.
fn tool(name: &str, args: &Value) -> Result<ToolOutput, Failure> {
    let shown = |key: &str| {
        vec![Shown {
            kind: HandleKind::Evidence,
            key: key.into(),
        }]
    };
    let (text, shown) = match (name, args["url"].as_str()) {
        ("web_search", _) => (
            format!("1. Leading lights\n   {LIGHTS}\n   A pair of beacons."),
            vec![],
        ),
        ("search_project", _) => (
            "{0} The quay lights failed in March.".to_string(),
            shown("memo:0-32"),
        ),
        ("read_page", Some(LIGHTS)) => (
            format!(
                "Fetched {LIGHTS} and kept it as a document of this project.\n{{0}} Leading lights are a pair of beacons that mark a channel."
            ),
            shown("page-1:0-56"),
        ),
        _ => {
            return Err(Failure {
                problem: "research/not-read".into(),
                message: format!("Not read: {GONE}, because its host answered 404."),
                next_step: "Read another page that covers the same.".into(),
            });
        }
    };
    Ok(ToolOutput {
        text,
        shown,
        meter: Meter::default(),
    })
}

/// The person allows every call but the read of the members' page.
fn person(_tool: &str, args: &Value) -> Answer {
    if args["url"] == MEMBERS {
        Answer::Refused {
            words: "Not that one.".into(),
        }
    } else {
        Answer::Allowed
    }
}

/// Drives a run: each model effect gets the next reply, each tool effect what `tool` gives, each ask
/// the person's answer to exactly that call, and a routing question `decision`.
fn drive(input: RunInput, replies: &[&str], decision: Decision) -> RunLog {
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
                        Effect::Model { id, .. } => Some(EffectResult::Model {
                            id: *id,
                            reply: ModelReply {
                                moved: None,
                                text: replies.next().copied().unwrap_or("{}").into(),
                                meter: Meter::default(),
                            },
                        }),
                        Effect::Tool { id, name, args, .. } => Some(match tool(name, args) {
                            Ok(output) => EffectResult::Tool { id: *id, output },
                            Err(failure) => EffectResult::Failed { id: *id, failure },
                        }),
                        Effect::Ask { id, tool, args, .. } => Some(EffectResult::Asked {
                            id: *id,
                            answer: person(tool, args),
                        }),
                        Effect::Decide { id, .. } => Some(EffectResult::Decided {
                            id: *id,
                            decision: decision.clone(),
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

fn effects(log: &RunLog) -> Vec<&Effect> {
    log.turns.iter().flat_map(|t| t.effects.iter()).collect()
}

/// Each model call of the run: its role, instructions, prompt and schema.
fn models(log: &RunLog) -> Vec<(Role, &str, &str, &Value)> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Model {
                role,
                system,
                prompt,
                schema: Some(schema),
                ..
            } => Some((*role, system.as_str(), prompt.as_str(), schema)),
            _ => None,
        })
        .collect()
}

fn researched() -> RunLog {
    drive(
        input(TaskKind::Research),
        &[PLAN, SEARCHES, READS, ANSWER],
        Decision::Absent,
    )
}

#[test]
fn a_research_task_is_planned_as_an_inquiry_with_its_queries_and_sources() {
    let log = researched();
    let m = models(&log);
    let (_, system, _, schema) = m[0];
    assert_eq!(system, format!("{PLAN_TEXT}{RESEARCH_PLAN_TEXT}"));
    assert_eq!(*schema, research_plan_schema(&log.input.tools, None));
    assert_eq!(
        schema["required"],
        json!([
            "approach", "look_for", "tools", "parts", "queries", "sources"
        ])
    );
    assert_eq!(schema["properties"]["queries"]["type"], "array");
    assert!(
        schema["properties"].get("kind").is_none(),
        "an inquiry's kind is settled before it is planned"
    );
    // The steps after it are shown the plan's queries and sources, with its parts as the questions.
    let (_, _, prompt, _) = m[1];
    assert!(prompt.contains(
        "Your plan: Read the memo for the failure, then search the web for what marks a channel.\nLook for: leading lights\nSeed queries: leading lights channel\nSources that bear: the memo in the project; a pilotage guide on the web\n"
    ));
    assert!(prompt.contains("1. what marks the channel: nothing found yet. Look for: beacons"));

    // Any other kind is planned as before: the plan's own words and schema, no queries asked for.
    let answered = drive(
        input(TaskKind::Answer),
        &[PLAN, ANSWER, ANSWER],
        Decision::Absent,
    );
    let (_, system, _, schema) = models(&answered)[0];
    assert_eq!(system, PLAN_TEXT);
    assert_eq!(*schema, plan_schema(&answered.input.tools, false, None));
    assert!(schema["properties"].get("queries").is_none());
}

#[test]
fn a_research_task_works_by_the_answers_contract_and_how_an_inquiry_goes() {
    let log = researched();
    let m = models(&log);
    assert_eq!(m.len(), 4);
    for (role, system, _, schema) in &m[1..] {
        assert_eq!(*role, Role::Planner);
        assert_eq!(*system, format!("{ANSWER_TEXT}{RESEARCH_TEXT}"));
        // It still delivers an answer: the delivery step's shape is the answer's.
        let shapes = schema["anyOf"].as_array().cloned().unwrap_or_default();
        let last = shapes.last().unwrap_or(schema);
        assert_eq!(last["properties"]["step"]["enum"], json!(["final_answer"]));
    }
    assert_eq!(delivery_step(TaskKind::Research), "final_answer");
    let answered = drive(
        input(TaskKind::Answer),
        &[PLAN, ANSWER, ANSWER],
        Decision::Absent,
    );
    assert!(
        models(&answered)[1..]
            .iter()
            .all(|(_, system, _, _)| *system == ANSWER_TEXT),
        "an answer is not told how an inquiry goes"
    );
}

#[test]
fn each_search_and_page_read_asks_on_its_own_and_the_plan_approves_none() {
    let log = researched();
    let all = effects(&log);
    // The plan named both web tools; saying so approves nothing, and the step list says that.
    assert!(all.iter().any(|e| matches!(e, Effect::Emit(Frame::Noted { words })
        if words == "The plan names web_search and read_page, which ask before they run: each call asks on its own, and the plan approves none.")));
    let plan = Plan {
        approach: String::new(),
        look_for: vec![],
        tools: vec![
            "read_page".into(),
            "search_project".into(),
            "read_page".into(),
        ],
        parts: vec![],
        kind: None,
        queries: vec![],
        sources: vec![],
        angles: vec![],
        lookups: vec![],
    };
    assert_eq!(plan.asking(&log.input.tools), ["read_page"]);

    // Every call of a web tool has an ask of its own, of its class, with its exact arguments.
    let asks: Vec<(EffectId, &str, &Value)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Ask {
                id,
                tool,
                args,
                class,
                ..
            } => {
                assert_eq!(*class, ToolClass::B);
                Some((*id, tool.as_str(), args))
            }
            _ => None,
        })
        .collect();
    let asked: Vec<(&str, Value)> = asks.iter().map(|(_, t, a)| (*t, (*a).clone())).collect();
    assert_eq!(
        asked,
        [
            ("web_search", json!({"query": "leading lights channel"})),
            ("read_page", json!({"url": LIGHTS})),
            ("read_page", json!({"url": MEMBERS})),
            ("read_page", json!({"url": GONE})),
        ]
    );
    // A web tool runs only on the yes to its own ask; the project's search never asks.
    let ran: Vec<(&str, &Value, Option<EffectId>)> = all
        .iter()
        .filter_map(|e| match e {
            Effect::Tool {
                name,
                args,
                approval,
                ..
            } => Some((name.as_str(), args, *approval)),
            _ => None,
        })
        .collect();
    let yes_to = |tool: &str, args: &Value| {
        asks.iter()
            .find(|(_, t, a)| *t == tool && *a == args)
            .map(|(id, _, _)| *id)
    };
    assert_eq!(ran.len(), 4);
    for (name, args, approval) in &ran {
        match *name {
            "search_project" => assert_eq!(*approval, None),
            _ => {
                assert!(approval.is_some(), "{name} ran without a yes");
                assert_eq!(
                    *approval,
                    yes_to(name, args),
                    "{name} ran on another call's yes"
                );
            }
        }
    }
    let approvals: Vec<EffectId> = ran.iter().filter_map(|(_, _, a)| *a).collect();
    let once: std::collections::BTreeSet<EffectId> = approvals.iter().copied().collect();
    assert_eq!(approvals.len(), once.len(), "no yes is used twice");
    // The read the person refused did not run, and the model was told.
    assert!(!ran.iter().any(|(_, args, _)| args["url"] == MEMBERS));
    assert!(all.iter().any(|e| matches!(e, Effect::Model { prompt, .. } if prompt.contains(
        "You were not allowed to run read_page({\"url\":\"https://pilot.example/members\"}). The person said: Not that one."
    ))));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

#[test]
fn a_research_answer_cites_a_span_of_a_file_and_of_a_page() {
    let log = researched();
    let Some(Outcome::Delivered {
        delivery,
        verification,
        dropped,
        reading,
        ..
    }) = &log.outcome
    else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert!(verification.verified && dropped.is_empty());
    assert_eq!(verification.supported(), 2);
    // Each claim's handle is a span: the memo's, given with the question, and the page's, read.
    let mut run = Run::start(log.input.clone());
    for turn in &log.turns {
        let _ = run.next();
        run.feed(turn.results.clone());
    }
    assert_eq!(run.kind(), TaskKind::Research);
    let keys: Vec<String> = delivery
        .claims()
        .iter()
        .flat_map(|c| c.cites.iter())
        .filter_map(|h| run.book().resolve(h).map(|(_, key)| key.to_string()))
        .collect();
    assert_eq!(keys, ["page-1:0-56", "memo:0-32"]);
    assert_eq!(reading.in_full, ["memo:0-32"]);
    assert_eq!(reading.searched_only, ["page-1:0-56"]);

    // A search's results are leads with no handle: a claim resting on one is dropped, not delivered.
    let on_a_lead = r#"{"step":"final_answer","claims":[
      {"text":"A pair of beacons.","cites":["https://pilot.example/lights"],"part":1},
      {"text":"The quay lights failed in March.","cites":["ev_1"],"part":2}],"caveats":[],"gaps":[]}"#;
    let log = drive(
        input(TaskKind::Research),
        &[PLAN, SEARCHES, on_a_lead, on_a_lead],
        Decision::Absent,
    );
    let Some(Outcome::Delivered {
        delivery, dropped, ..
    }) = &log.outcome
    else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert_eq!(dropped.len(), 1);
    assert_eq!(delivery.claims().len(), 1);
}

/// The reading floor is the run's, whatever its kind: a research task whose material is too big for
/// one reading reads all of it in parts before it searches anything.
#[test]
fn a_research_task_reads_the_projects_files_in_parts_when_they_do_not_fit_one_reading() {
    let mut i = input(TaskKind::Research);
    let item = |key: &str, text: &str| Material {
        kind: HandleKind::Evidence,
        key: key.into(),
        text: text.into(),
    };
    i.material = vec![
        item("memo:0-32", "The quay lights failed in March."),
        item("log:0-38", "The harbour office logged it at dawn."),
        item("note:0-36", "A new lamp was ordered that week."),
    ];
    i.limits.read_chars = 60;
    let note = |n: u32, text: &str| {
        format!(r#"{{"notes":[{{"text":"{text}","cites":["ev_{n}"]}}],"gaps":[]}}"#)
    };
    let (one, two, three) = (
        note(1, "The quay lights failed in March."),
        note(2, "The harbour office logged it."),
        note(3, "A lamp was ordered."),
    );
    let answer = r#"{"step":"final_answer","claims":[
      {"text":"The quay lights failed in March.","cites":["ev_1"],"part":2}],"caveats":[],"gaps":[]}"#;
    let log = drive(
        i,
        // The answer is asked for again once: its first part had nothing found for it.
        &[PLAN, &one, &two, &three, SEARCHES, answer, answer],
        Decision::Absent,
    );
    let m = models(&log);
    let readers: Vec<usize> = m
        .iter()
        .enumerate()
        .filter(|(_, (role, ..))| *role == Role::PartReader)
        .map(|(at, _)| at)
        .collect();
    assert_eq!(readers, [1, 2, 3], "every part is read, after the plan");
    assert_eq!(m.len(), 7);
    let first_search = effects(&log)
        .iter()
        .position(|e| matches!(e, Effect::Ask { .. }))
        .expect("a search asked");
    let last_reader = effects(&log)
        .iter()
        .rposition(|e| {
            matches!(
                e,
                Effect::Model {
                    role: Role::PartReader,
                    ..
                }
            )
        })
        .expect("a part reader");
    assert!(last_reader < first_search, "the files are read first");
    let Some(Outcome::Delivered { reading, .. }) = &log.outcome else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert_eq!(reading.parts, 3);
    assert_eq!(reading.parts_read, 3);
    assert_eq!(reading.in_parts, ["memo:0-32", "log:0-38", "note:0-36"]);
}

/// A line calibrated on invented labels that routes only above a confidence of 0.9 (S021).
fn short_of_its_line() -> RouteMode {
    let line = calibrate((0..MIN_KEPT).map(|_| (100 + MARGIN, Label::Kept)))
        .line
        .expect("calibrated");
    RouteMode::Act { line }
}

/// Routing that left the kind to the planner: once the plan chooses research, the inquiry is planned
/// as one, so its queries and sources are never skipped.
#[test]
fn a_task_the_planner_calls_research_is_planned_again_as_an_inquiry() {
    let mut i = input(TaskKind::Answer);
    i.route = short_of_its_line();
    let p: BTreeMap<String, f64> = [("answer", 0.4), ("research", 0.6)]
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
    let chooses = r#"{"approach":"Research it.","look_for":[],"tools":["web_search"],
      "parts":[{"part":"what marks the channel","look_for":[]}],"kind":"research"}"#;
    let log = drive(
        i,
        &[chooses, PLAN, SEARCHES, READS, ANSWER],
        Decision::choice("research", &p, 0.6),
    );
    let m = models(&log);
    assert_eq!(m[0].1, PLAN_TEXT);
    assert_eq!(m[0].3["required"][4], "kind");
    assert_eq!(m[1].1, format!("{PLAN_TEXT}{RESEARCH_PLAN_TEXT}"));
    assert_eq!(*m[1].3, research_plan_schema(&log.input.tools, None));
    assert!(m[2].2.contains("Seed queries: leading lights channel"));
    assert_eq!(m[2].1, format!("{ANSWER_TEXT}{RESEARCH_TEXT}"));
    assert!(effects(&log).iter().any(
        |e| matches!(e, Effect::Record(r) if r.operation == Operation::Route && r.reason == "the planner chose research")
    ));
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}
