//! S373 (ADR 0125): code offers the run's next actions, System One picks among their ids, code checks
//! every pick before anything runs, and the chat model plans only where the pick is handed up.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{GOOD, input, reply};
use crate::offer::{Known, offer};
use crate::*;

pub(super) fn tool(name: &str, properties: Value, required: &[&str]) -> ToolOffer {
    ToolOffer {
        name: name.into(),
        description: format!("The {name} tool."),
        schema: json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false
        }),
        class: ToolClass::A,
    }
}

/// The read tools a run in a project is offered, with the arguments each takes.
pub(super) fn read_tools() -> Vec<ToolOffer> {
    let text = || json!({ "type": "string" });
    vec![
        tool("search_project", json!({ "query": text() }), &["query"]),
        tool("codex", json!({ "op": text(), "query": text() }), &[]),
        tool("neighbourhood", json!({ "node": text() }), &["node"]),
        tool("timeline", json!({ "around": text() }), &[]),
        tool(
            "causal_paths",
            json!({ "from": text(), "to": text() }),
            &["from", "to"],
        ),
        tool(
            "read_document",
            json!({ "path": text(), "page": { "type": "integer", "minimum": 1 } }),
            &["path"],
        ),
        tool(
            "evidence",
            json!({ "of": { "type": "array", "items": text() } }),
            &["of"],
        ),
    ]
}

/// An answer over the core tests' material, its look-ups System One's to pick.
pub(super) fn picking() -> RunInput {
    let mut i = input(TaskKind::Answer);
    i.tools = read_tools();
    i.limits.pick = PickMode::Provisional { line: PICK_LINE };
    i
}

pub(super) fn choice(key: &str, thousandths: u16, other: &str) -> Decision {
    Decision::Choice {
        choice: key.to_string(),
        probabilities: BTreeMap::from([
            (key.to_string(), thousandths),
            (other.to_string(), 1000 - thousandths),
        ]),
        confidence: thousandths,
        by: String::new(),
    }
}

/// System One in a test: what it answers to a question about a state.
type Decides = Box<dyn Fn(&str, &Question) -> Decision>;

/// Whether a decision asks which way to work, and not whether one look-up is taken.
pub(super) fn asks_the_way(question: &Question) -> bool {
    let Question::Choice { criteria, .. } = question;
    !criteria.contains_key(PICK_TAKE)
}

/// System One sure to look things up, taking each look-up whose words hold one of `taken`.
fn looking(taken: &'static [&'static str]) -> impl Fn(&str, &Question) -> Decision {
    move |state, question| {
        if asks_the_way(question) {
            return choice(PICK_LOOK_UP, 900, PICK_HAND_UP);
        }
        match taken.iter().any(|t| state.contains(t)) {
            true => choice(PICK_TAKE, 900, PICK_LEAVE),
            false => choice(PICK_LEAVE, 900, PICK_TAKE),
        }
    }
}

/// Every tool answers with one quoted passage; a walk of the map also shows a link.
fn found(name: &str, _args: &Value) -> Result<ToolOutput, String> {
    let mut shown = vec![Shown {
        kind: HandleKind::Evidence,
        key: format!("doc-9:{}-{}", name.len(), name.len() + 10),
    }];
    if name == "neighbourhood" {
        shown.push(Shown {
            kind: HandleKind::Edge,
            key: "n-b|DELAYED|n-c".into(),
        });
    }
    Ok(ToolOutput {
        text: format!("{{0}} what {name} found"),
        shown,
        meter: Meter::default(),
    })
}

/// A reply that stands for a chat model that did not answer: the call fails with [`host_lost`].
pub(super) const AWAY: &str = "<the chat model is away>";

pub(super) fn host_lost() -> Failure {
    Failure {
        problem: "models/host-lost".into(),
        message: "The model host stopped answering.".into(),
        next_step: "Check the host is on.".into(),
    }
}

/// Drives a run: each model effect gets the next reply, each tool `tool`'s answer, each ask `ask`'s,
/// and each decision `decide`'s, told the state and the question.
fn drive(
    input: RunInput,
    replies: &[&str],
    decide: impl Fn(&str, &Question) -> Decision,
    ask: impl Fn(&str) -> Answer,
) -> RunLog {
    drive_with(input, replies, decide, ask, found)
}

/// As [`drive`], each tool answered by `tool`.
pub(super) fn drive_with(
    input: RunInput,
    replies: &[&str],
    decide: impl Fn(&str, &Question) -> Decision,
    ask: impl Fn(&str) -> Answer,
    tool: impl Fn(&str, &Value) -> Result<ToolOutput, String>,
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
                            Some(match replies.next().copied().unwrap_or("{}") {
                                AWAY => EffectResult::Failed {
                                    id: *id,
                                    failure: host_lost(),
                                },
                                words => reply(*id, words),
                            })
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
                        Effect::Ask { id, tool, .. } => Some(EffectResult::Asked {
                            id: *id,
                            answer: ask(tool),
                        }),
                        Effect::Decide {
                            id,
                            state,
                            question,
                        } => Some(EffectResult::Decided {
                            id: *id,
                            decision: decide(state, question),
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

pub(super) fn allowed(_: &str) -> Answer {
    Answer::Allowed
}

pub(super) fn effects(log: &RunLog) -> Vec<&Effect> {
    log.turns.iter().flat_map(|t| t.effects.iter()).collect()
}

pub(super) fn calls(log: &RunLog) -> Vec<(String, Value)> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Tool { name, args, .. } => Some((name.clone(), args.clone())),
            _ => None,
        })
        .collect()
}

pub(super) fn model_calls(log: &RunLog) -> Vec<Role> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Model { role, .. } => Some(*role),
            _ => None,
        })
        .collect()
}

pub(super) fn picks(log: &RunLog) -> Vec<(PickRecord, String)> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Record(r) => r.pick.clone().map(|p| (*p, r.reason.clone())),
            _ => None,
        })
        .collect()
}

pub(super) fn noted(log: &RunLog) -> Vec<String> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Emit(Frame::Noted { words }) => Some(words.clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn delivered(log: &RunLog) -> bool {
    matches!(log.outcome, Some(Outcome::Delivered { .. }))
}

/// Criterion 1: each action code offers has an id, its call with every argument bound from the task's
/// words or from what the project resolved, what must be true first, the permission it needs and
/// its cost. A look-up whose bound call does not fit its tool is not offered.
#[test]
fn code_offers_each_action_with_its_id_its_bound_call_its_needs_its_permission_and_its_cost() {
    let mut tools = read_tools();
    // The search asks before it runs here, and the Wiki's tool takes no query.
    tools[0].class = ToolClass::B;
    tools[1] = tool("codex", json!({ "op": { "type": "string" } }), &[]);
    let candidates = [
        Candidate::Thing {
            name: "Lamp Room".into(),
            links: Vec::new(),
            found: false,
        },
        Candidate::Thing {
            name: "Harbour Works".into(),
            links: Vec::new(),
            found: false,
        },
        Candidate::Document {
            path: "notes/delay.md".into(),
        },
    ];
    let o = offer(&Known {
        query: Some("What led to the delay?".into()),
        candidates: &candidates,
        places: &[],
        lookups: &tools,
        may_answer_a_fact: false,
        may_write: true,
        may_hand_up: true,
    });
    let bound: Vec<(String, String, Value)> = o
        .actions
        .iter()
        .filter_map(|a| match &a.act {
            Act::Lookup { call } => Some((a.id.clone(), call.name.clone(), call.args.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        bound,
        [
            (
                "a1".to_string(),
                "search_project".to_string(),
                json!({ "query": "What led to the delay?" })
            ),
            (
                "a2".to_string(),
                "neighbourhood".to_string(),
                json!({ "node": "Lamp Room" })
            ),
            (
                "a3".to_string(),
                "timeline".to_string(),
                json!({ "around": "Lamp Room" })
            ),
            (
                "a4".to_string(),
                "neighbourhood".to_string(),
                json!({ "node": "Harbour Works" })
            ),
            (
                "a5".to_string(),
                "timeline".to_string(),
                json!({ "around": "Harbour Works" })
            ),
            (
                "a6".to_string(),
                "causal_paths".to_string(),
                json!({ "from": "Lamp Room", "to": "Harbour Works" })
            ),
            (
                "a7".to_string(),
                "causal_paths".to_string(),
                json!({ "from": "Harbour Works", "to": "Lamp Room" })
            ),
            (
                "a8".to_string(),
                "read_document".to_string(),
                json!({ "path": "notes/delay.md" })
            ),
        ]
    );
    assert_eq!(
        o.ids(),
        [
            "a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "evidence", "write", "hand_up"
        ]
    );
    let search = o.pick("a1").expect("offered");
    assert_eq!(search.permission, ToolClass::B, "its tool's own class");
    assert_eq!(
        search.needs,
        [Need::Lookup {
            tool: "search_project".into()
        }]
    );
    assert_eq!(
        search.cost,
        Cost {
            tool_calls: 1,
            model_calls: 0
        }
    );
    let evidence = o.pick(PICK_EVIDENCE).expect("offered beside a walk");
    assert_eq!(evidence.act, Act::Evidence);
    assert!(evidence.needs.contains(&Need::LinksShown));
    let write = o.pick(PICK_WRITE).expect("offered");
    assert_eq!(write.needs, [Need::SomethingToWriteFrom]);
    assert_eq!(write.cost.model_calls, 1);
    // Only what is offered can be picked.
    assert_eq!(
        o.pick("a9").unwrap_err(),
        "a9 is not an action code offered"
    );
    // With no thing resolved there is no walk, so no passages behind links either.
    let bare = offer(&Known {
        query: Some("What led to the delay?".into()),
        candidates: &[],
        places: &[],
        lookups: &read_tools(),
        may_answer_a_fact: false,
        may_write: false,
        may_hand_up: true,
    });
    assert_eq!(bare.ids(), ["a1", "a2", "hand_up"]);
    assert_eq!(bare.ways(), [PICK_LOOK_UP, PICK_HAND_UP]);
}

/// Criterion 2: System One is shown the ids offered and what each does, and nothing else of the
/// run; what it takes runs at once, with no plan asked of the chat model, and the writer writes once.
#[test]
fn system_one_picks_among_the_ids_offered_and_its_picks_run_at_once_with_no_plan() {
    let log = drive(
        picking(),
        &[GOOD],
        looking(&["search the documents"]),
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    // The way question lists the look-ups by id; each look-up is asked about on its own.
    let asked: Vec<(&str, &Question)> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Decide {
                state, question, ..
            } => Some((state.as_str(), question)),
            _ => None,
        })
        .collect();
    assert_eq!(asked.len(), 3, "the way, and two look-ups");
    let (state, question) = asked[0];
    assert_eq!(
        state,
        "Task: What led to the delay?\nKind of work: answer\n\nThe look-ups code offers:\n\
         a1 search the documents for: What led to the delay?\n\
         a2 search the Wiki for: What led to the delay?"
    );
    let Question::Choice { criteria, .. } = question;
    assert_eq!(
        criteria.keys().map(String::as_str).collect::<Vec<_>>(),
        [PICK_HAND_UP, PICK_LOOK_UP, PICK_WRITE]
    );
    assert_eq!(
        asked[1].0,
        "Task: What led to the delay?\n\nA look-up code offers: search the documents for: What led to the delay?"
    );
    // All three are asked in one turn, before anything runs.
    let turn = log
        .turns
        .iter()
        .find(|t| t.effects.iter().any(|e| matches!(e, Effect::Decide { .. })))
        .expect("the pick");
    assert_eq!(
        turn.effects
            .iter()
            .filter(|e| matches!(e, Effect::Decide { .. }))
            .count(),
        3
    );
    // The one look-up taken runs; the one left does not; no plan is asked of the chat model.
    assert_eq!(
        calls(&log),
        [(
            "search_project".to_string(),
            json!({ "query": "What led to the delay?" })
        )]
    );
    assert_eq!(model_calls(&log), [Role::Planner], "the writing alone");
    let (pick, reason) = picks(&log).remove(0);
    assert_eq!(pick.tier, Tier::SystemOne);
    assert_eq!(pick.offered, ["a1", "a2", "write", "hand_up"]);
    assert_eq!(
        pick.took,
        ["a1 search the documents for: What led to the delay?"]
    );
    assert_eq!(pick.handed_up, None);
    assert!(
        reason.ends_with("1 of the 2 look-ups code offered are taken and run at once"),
        "{reason}"
    );
}

/// Criterion 2: a pick outside the list is refused and never run. The chat model plans in its place,
/// and the step says what was refused.
#[test]
fn a_pick_outside_the_list_is_refused_and_never_run() {
    let plan = r#"{"approach":"Answer from the material.","look_for":[],"lookups":[],"parts":[]}"#;
    let log = drive(
        picking(),
        &[plan, GOOD],
        |_, question| match asks_the_way(question) {
            true => choice("delete_the_folder", 990, PICK_LOOK_UP),
            false => choice(PICK_TAKE, 990, PICK_LEAVE),
        },
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(calls(&log).is_empty(), "nothing ran on a refused pick");
    let (pick, reason) = picks(&log).remove(0);
    assert_eq!(
        pick.refused,
        ["delete_the_folder: not a way of working code offered"]
    );
    assert!(pick.took.is_empty());
    assert_eq!(
        reason,
        "System One picked delete_the_folder, which code did not offer: refused, so the chat model plans"
    );
    assert_eq!(model_calls(&log).len(), 2, "the plan, then the writing");
}

/// Criterion 2: what must be true first is checked on the pick. The passages behind links are bound
/// only to the links the picked walks showed, and are fetched once those walks are back.
#[test]
fn the_passages_behind_links_wait_for_the_walks_and_are_bound_to_the_links_they_showed() {
    let mut i = picking();
    i.candidates = vec![Candidate::Thing {
        name: "Lamp Room".into(),
        links: Vec::new(),
        found: false,
    }];
    let log = drive(
        i.clone(),
        &[GOOD],
        looking(&["what touches Lamp Room", "the quoted passages"]),
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    // The material's own link is E1; the walk showed a second, and only that one is fetched.
    assert_eq!(
        calls(&log),
        [
            ("neighbourhood".to_string(), json!({ "node": "Lamp Room" })),
            ("evidence".to_string(), json!({ "of": ["E2"] })),
        ]
    );
    let tool_turns: Vec<usize> = log
        .turns
        .iter()
        .map(|t| {
            t.effects
                .iter()
                .filter(|e| matches!(e, Effect::Tool { .. }))
                .count()
        })
        .filter(|n| *n > 0)
        .collect();
    assert_eq!(
        tool_turns,
        [1, 1],
        "the walk first, then what depends on it"
    );
    assert_eq!(model_calls(&log).len(), 1, "no model call between them");
    // A walk that shows no link leaves nothing to fetch, and the step list says so.
    let log = drive(
        i,
        &[GOOD],
        looking(&["what happened around Lamp Room", "the quoted passages"]),
        allowed,
    );
    assert_eq!(
        calls(&log),
        [("timeline".to_string(), json!({ "around": "Lamp Room" }))]
    );
    assert!(
        noted(&log).iter().any(|w| w
            == "The walks of the map showed no link, so there were no passages behind links to fetch."),
        "{:?}",
        noted(&log)
    );
}

/// Criterion 3, the budget: only as many look-ups as a run makes at once run, whatever was taken, and
/// the step list says which were left out; a run at its ceiling ends before the pick is asked.
#[test]
fn the_budget_overrules_a_pick() {
    let mut i = picking();
    i.candidates = vec![Candidate::Thing {
        name: "Lamp Room".into(),
        links: Vec::new(),
        found: false,
    }];
    i.limits.lookups = 2;
    let log = drive(
        i,
        &[GOOD],
        |_, question| match asks_the_way(question) {
            true => choice(PICK_LOOK_UP, 900, PICK_HAND_UP),
            false => choice(PICK_TAKE, 900, PICK_LEAVE),
        },
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(calls(&log).len(), 2, "{:?}", calls(&log));
    let (pick, _) = picks(&log).remove(0);
    assert_eq!(pick.took.len(), 2);
    assert_eq!(
        pick.refused,
        [
            "a3: past the 2 look-ups a run makes at once",
            "a4: past the 2 look-ups a run makes at once",
            "evidence: past the 2 look-ups a run makes at once"
        ]
    );
    assert!(
        noted(&log)
            .iter()
            .any(|w| w.starts_with("Left out of what System One picked: a3: past the 2 look-ups")),
        "{:?}",
        noted(&log)
    );
    // At its ceiling the run ends: nothing is asked, picked or run.
    let mut spent = picking();
    spent.budget.calls = 0;
    let log = drive(spent, &[GOOD], looking(&["search"]), allowed);
    assert!(matches!(
        log.outcome,
        Some(Outcome::OverBudget {
            ceiling: Ceiling::Calls,
            ..
        })
    ));
    assert!(effects(&log).is_empty());
}

/// Criterion 3, safety: a tool that changes something is never offered as a look-up, so no pick can
/// run it; and a checked answer with nothing to read is not offered writing unlooked.
#[test]
fn safety_overrules_a_pick() {
    let mut i = picking();
    // The search changes something in this run: it is the writer's to call, never a look-up.
    i.acts = vec!["search_project".into()];
    let log = drive(
        i,
        &[GOOD],
        |_, question| match asks_the_way(question) {
            true => choice(PICK_LOOK_UP, 900, PICK_HAND_UP),
            false => choice(PICK_TAKE, 900, PICK_LEAVE),
        },
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(
        calls(&log),
        [(
            "codex".to_string(),
            json!({ "op": "search", "query": "What led to the delay?" })
        )]
    );
    let (pick, _) = picks(&log).remove(0);
    assert_eq!(pick.offered, ["a1", "write", "hand_up"]);
    // With nothing to read, a checked answer looks first: writing is not among the ways offered,
    // and an answer naming it anyway is refused.
    let mut bare = picking();
    bare.material.clear();
    let plan = r#"{"approach":"Look.","look_for":[],"lookups":[],"parts":[]}"#;
    let log = drive(
        bare,
        &[plan, GOOD],
        |_, question| match asks_the_way(question) {
            true => {
                let Question::Choice { criteria, .. } = question;
                assert!(!criteria.contains_key(PICK_WRITE), "{criteria:?}");
                choice(PICK_WRITE, 990, PICK_LOOK_UP)
            }
            false => choice(PICK_TAKE, 990, PICK_LEAVE),
        },
        allowed,
    );
    assert!(calls(&log).is_empty());
    let (pick, _) = picks(&log).remove(0);
    assert_eq!(pick.refused, ["write: not a way of working code offered"]);
}

/// Criterion 3, approval: a look-up whose tool asks is put to the person before it runs, as before,
/// and one that is not allowed does not run.
#[test]
fn a_tools_approval_overrules_a_pick() {
    let mut i = picking();
    i.tools[0].class = ToolClass::B;
    let log = drive(
        i.clone(),
        &[GOOD],
        looking(&["search the documents"]),
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    let all = effects(&log);
    let ask = all
        .iter()
        .position(|e| matches!(e, Effect::Ask { tool, class, .. } if tool == "search_project" && *class == ToolClass::B))
        .expect("the look-up asks first");
    let ran = all
        .iter()
        .position(|e| matches!(e, Effect::Tool { name, approval, .. } if name == "search_project" && approval.is_some()))
        .expect("it runs under the person's yes");
    assert!(ask < ran);
    assert!(
        noted(&log).iter().any(|w| w.contains("search_project")),
        "the pick says its tool asks first: {:?}",
        noted(&log)
    );
    // Not allowed: nothing runs.
    let log = drive(i, &[GOOD], looking(&["search the documents"]), |_| {
        Answer::Refused {
            words: "Not now.".into(),
        }
    });
    assert!(calls(&log).is_empty(), "{:?}", calls(&log));
}

/// Criterion 4: the chat model plans where System One picks the hand-up, where it is not sure which
/// way to work, and where it took none of the look-ups offered; each time the step says why.
#[test]
fn the_chat_model_plans_where_no_action_fits_or_the_pick_is_unsure() {
    let plan = r#"{"approach":"Answer from the material.","look_for":[],"lookups":[],"parts":[]}"#;
    let cases: [(&str, Decides, &str); 3] = [
        (
            "the hand-up picked",
            Box::new(|_, q| match asks_the_way(q) {
                true => choice(PICK_HAND_UP, 550, PICK_LOOK_UP),
                false => choice(PICK_TAKE, 900, PICK_LEAVE),
            }),
            "none of the actions offered fits, so the chat model plans",
        ),
        (
            "unsure of the way",
            Box::new(|_, q| match asks_the_way(q) {
                true => choice(PICK_LOOK_UP, 550, PICK_WRITE),
                false => choice(PICK_TAKE, 900, PICK_LEAVE),
            }),
            "not sure enough which way to work, so the chat model plans",
        ),
        (
            "sure to look, every look-up left",
            Box::new(|_, q| match asks_the_way(q) {
                true => choice(PICK_LOOK_UP, 900, PICK_WRITE),
                false => choice(PICK_LEAVE, 900, PICK_TAKE),
            }),
            "took none of the look-ups offered, so the chat model plans",
        ),
    ];
    for (name, decide, why) in cases {
        let log = drive(picking(), &[plan, GOOD], decide, allowed);
        assert!(delivered(&log), "{name}: {:?}", log.outcome);
        assert_eq!(
            model_calls(&log).len(),
            2,
            "{name}: the plan, then the writing"
        );
        let recorded = picks(&log);
        let (pick, reason) = &recorded[0];
        assert_eq!(pick.tier, Tier::SystemOne, "{name}");
        assert!(pick.took.is_empty(), "{name}");
        assert!(reason.ends_with(why), "{name}: {reason}");
        assert_eq!(pick.handed_up.as_deref(), Some(reason.as_str()), "{name}");
        // The plan that follows is recorded as the chat model's pick, with the same reason.
        let (plan_pick, _) = &recorded[1];
        assert_eq!(plan_pick.tier, Tier::ChatModel, "{name}");
        assert_eq!(plan_pick.handed_up, pick.handed_up, "{name}");
    }
}

/// S413: a follow-up read before the run needs no plan. One System One read as standing on its own
/// is taken in its own words; one that refers back is bound by code to the question before it,
/// searched with that question's words and shown to System One with it. Either way the look-ups are
/// System One's pick, the chat model only writes, and the step says how the follow-up was read.
#[test]
fn a_follow_up_read_before_the_run_is_picked_for_and_never_planned() {
    let before = "What led to the delay at the Lamp Room?";
    for (read, bound) in [
        (FollowUp::Alone, false),
        (FollowUp::Bound { to: before.into() }, true),
    ] {
        let mut i = picking();
        i.task.text = "And why did that happen?".into();
        i.history.turns.push(PastTurn {
            task: before.into(),
            claims: Vec::new(),
            caveats: Vec::new(),
            bound_to: None,
        });
        i.follow_up = read.clone();
        let shown = std::cell::RefCell::new(Vec::new());
        let log = drive(
            i,
            &[GOOD],
            |state, question| {
                shown.borrow_mut().push(state.to_string());
                looking(&["search the documents"])(state, question)
            },
            allowed,
        );
        assert!(delivered(&log), "{read:?}: {:?}", log.outcome);
        assert_eq!(model_calls(&log).len(), 1, "{read:?}: only the writing");
        let (pick, _) = &picks(&log)[0];
        assert_eq!(pick.tier, Tier::SystemOne, "{read:?}");
        assert_eq!(pick.handed_up, None, "{read:?}: no plan is asked for");
        let searched: Vec<String> = calls(&log)
            .into_iter()
            .filter(|(name, _)| name == "search_project")
            .filter_map(|(_, args)| args["query"].as_str().map(str::to_string))
            .collect();
        assert_eq!(searched.len(), 1, "{read:?}: {searched:?}");
        assert_eq!(
            searched[0].contains("Lamp Room"),
            bound,
            "{read:?}: the search carries the question before it only when bound: {searched:?}"
        );
        assert_eq!(
            shown
                .borrow()
                .iter()
                .any(|s| s.contains(&format!("Asked just before it: {before}"))),
            bound,
            "{read:?}: System One is shown the question before it only when bound"
        );
        let said = noted(&log).join(" | ");
        match bound {
            true => assert!(said.contains("read with the question before it"), "{said}"),
            false => assert!(said.contains("standing on its own"), "{said}"),
        }
        // The follow-up's own words open the search.
        assert!(
            searched[0].starts_with("And why did that happen?"),
            "{searched:?}"
        );
    }
    // After a question longer than a search takes, the search still asks what the follow-up asked:
    // the earlier question is what is cut.
    let long = format!(
        "What led to the delay at the Lamp Room, {}?",
        "and the works beside it ".repeat(12)
    );
    let mut i = picking();
    i.task.text = "And what did it cost?".into();
    i.history.turns.push(PastTurn {
        task: long.clone(),
        claims: Vec::new(),
        caveats: Vec::new(),
        bound_to: None,
    });
    i.follow_up = FollowUp::Bound { to: long };
    let log = drive(i, &[GOOD], looking(&["search the documents"]), allowed);
    let searched: Vec<String> = calls(&log)
        .into_iter()
        .filter(|(name, _)| name == "search_project")
        .filter_map(|(_, args)| args["query"].as_str().map(str::to_string))
        .collect();
    assert!(
        searched[0].starts_with("And what did it cost? What led to the delay at the Lamp Room"),
        "{searched:?}"
    );
}

/// Criterion 4: where code cannot list an action's arguments the plan is the chat model's and
/// System One is asked nothing: an inquiry's seed queries, the files an edit changes, a kind still
/// open, a perspective to pick.
#[test]
fn the_chat_model_plans_where_code_cannot_list_the_arguments() {
    let plan = r#"{"approach":"Find what is reported.","look_for":[],"lookups":[],"parts":[],"queries":["the delay"],"sources":["the notes"]}"#;
    let mut research = picking();
    research.task.kind = TaskKind::Research;
    let mut organise = picking();
    organise.task.kind = TaskKind::Organise;
    // A follow-up's own words are no search: "and why did that happen?" means what the turn
    // before it makes it mean.
    let mut follow_up = picking();
    follow_up.task.text = "And why did that happen?".into();
    follow_up.history.turns.push(PastTurn {
        task: "What led to the delay?".into(),
        claims: Vec::new(),
        caveats: Vec::new(),
        bound_to: None,
    });
    let mut skilled = picking();
    skilled.skills.push(SkillCard {
        name: "site-report".into(),
        description: "Writes a site report.".into(),
        hint: None,
        body: Some("1. Read the log. 2. Write the report.".into()),
    });
    for (i, why) in [
        (
            follow_up,
            "a follow-up in a chat is planned with the turns before it",
        ),
        (
            skilled,
            "a skill in use says how to work, and its steps are the planner's to read",
        ),
        (
            research,
            "an inquiry's seed queries and its sources are the planner's to write",
        ),
        (
            organise,
            "which files to read and change is the planner's to say",
        ),
    ] {
        let log = drive(
            i,
            &[plan, GOOD],
            |_, _| panic!("nothing is asked of System One"),
            allowed,
        );
        let recorded = picks(&log);
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        assert_eq!(recorded[0].0.tier, Tier::ChatModel);
        assert_eq!(recorded[0].0.handed_up.as_deref(), Some(why));
        assert!(matches!(
            effects(&log).iter().find(|e| matches!(e, Effect::Model { .. })),
            Some(Effect::Model { role: Role::Planner, system, .. }) if system.contains("plan")
        ));
    }
}

/// Criterion 4: with no decision model the chat model plans, and when the decision model fails to
/// answer the step list says so: a plan written in its place is never unseen.
#[test]
fn a_decision_model_that_does_not_answer_hands_up_and_it_is_said() {
    let plan = r#"{"approach":"Answer from the material.","look_for":[],"lookups":[],"parts":[]}"#;
    let log = drive(
        picking(),
        &[plan, GOOD],
        |_, _| Decision::Failed {
            words: "The decision model has stopped answering, so it was not asked.".into(),
        },
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(
        noted(&log)
            .iter()
            .filter(|w| w.starts_with("The decision model did not answer"))
            .collect::<Vec<_>>(),
        [
            "The decision model did not answer (The decision model has stopped answering, so it was not asked), so the chat model plans this run."
        ]
    );
    assert_eq!(model_calls(&log).len(), 2);
    // None set up: handed up and recorded, with nothing said of a failure.
    let log = drive(picking(), &[plan, GOOD], |_, _| Decision::Absent, allowed);
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(!noted(&log).iter().any(|w| w.contains("did not answer")));
    let (pick, _) = picks(&log).remove(0);
    assert!(pick.handed_up.is_some());
}

/// Criterion 4: what the chat model proposes after a hand-up is checked like any pick, by the same
/// check: a tool that changes something is no look-up, and a call that does not fit is not run.
#[test]
fn what_the_chat_model_proposes_is_checked_like_any_pick() {
    let mut i = picking();
    i.tools.push(tool(
        "write_file",
        json!({ "path": { "type": "string" } }),
        &["path"],
    ));
    i.acts = vec!["write_file".into()];
    let proposes = r#"{"approach":"Look.","look_for":[],"lookups":[
        {"name":"write_file","args":{"path":"notes.md"},"why":"to note it"},
        {"name":"neighbourhood","args":{"thing":"the delay"},"why":"its place"},
        {"name":"search_project","args":{"query":"delay"},"why":"what the documents say"}],"parts":[]}"#;
    let log = drive(
        i,
        &[proposes, proposes, GOOD],
        |_, question| match asks_the_way(question) {
            true => choice(PICK_HAND_UP, 900, PICK_LOOK_UP),
            false => choice(PICK_TAKE, 900, PICK_LEAVE),
        },
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(
        calls(&log),
        [("search_project".to_string(), json!({ "query": "delay" }))]
    );
    assert!(
        noted(&log).iter().any(|w| w
            .starts_with("Left out 2 lookups the plan named that cannot run")
            && w.contains("write_file changes something, so it is no lookup")),
        "{:?}",
        noted(&log)
    );
}

/// Criterion 5: the run records each pick, the tier that made it and why it stopped. Sure to write
/// with nothing looked up, the run writes at once; the way rules over the look-ups' own answers.
#[test]
fn sure_to_write_the_run_looks_nothing_up_and_records_why_it_stopped() {
    let log = drive(
        picking(),
        &[GOOD],
        |_, question| match asks_the_way(question) {
            true => choice(PICK_WRITE, 800, PICK_LOOK_UP),
            // Each look-up alone would be taken: the way chosen rules.
            false => choice(PICK_TAKE, 900, PICK_LEAVE),
        },
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(calls(&log).is_empty());
    assert_eq!(model_calls(&log).len(), 1, "the writing alone");
    let (pick, reason) = picks(&log).remove(0);
    assert_eq!(pick.tier, Tier::SystemOne);
    assert!(pick.took.is_empty());
    assert_eq!(
        pick.stopped.as_deref(),
        Some("System One chose to write with nothing looked up")
    );
    assert!(
        reason.ends_with("sure enough to write with nothing looked up"),
        "{reason}"
    );
    // The pick's decision is kept with its probabilities.
    let decision = effects(&log)
        .into_iter()
        .find_map(|e| match e {
            Effect::Record(r) if r.pick.is_some() => r.decision.clone(),
            _ => None,
        })
        .expect("the decision recorded");
    assert_eq!(decision, choice(PICK_WRITE, 800, PICK_LOOK_UP));
}

/// Criterion 5: doubt on one look-up takes it; only a look-up System One is sure to leave is left.
#[test]
fn a_look_up_is_left_only_when_system_one_is_sure_to_leave_it() {
    let log = drive(
        picking(),
        &[GOOD],
        |state, question| {
            if asks_the_way(question) {
                choice(PICK_LOOK_UP, 900, PICK_HAND_UP)
            } else if state.contains("search the Wiki") {
                // Not sure either way: taken.
                choice(PICK_LEAVE, 550, PICK_TAKE)
            } else {
                Decision::TooLong
            }
        },
        allowed,
    );
    assert_eq!(calls(&log).len(), 2, "{:?}", calls(&log));
}

/// With the lever off, nothing is offered and nothing is asked: the chat model plans, as before.
#[test]
fn with_the_lever_off_the_chat_model_plans_and_nothing_is_recorded_of_a_pick() {
    let mut i = picking();
    i.limits.pick = PickMode::Off;
    let plan = r#"{"approach":"Answer from the material.","look_for":[],"lookups":[],"parts":[]}"#;
    let log = drive(
        i,
        &[plan, GOOD],
        |_, _| panic!("nothing is asked of System One"),
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(picks(&log).is_empty());
    let json = serde_json::to_string(&log).expect("a log");
    assert!(!json.contains("\"tier\""), "no step carries a pick");
}

/// S411, from the reviews of arc I3: with no chat model set up, a pick that leaves every look-up, or a
/// decision model that does not answer, looks up what was offered and the answer is quoted. Nothing
/// is handed to a planner that is not there, and the step says what happened.
#[test]
fn with_no_chat_model_a_pick_that_takes_nothing_or_fails_still_looks_up() {
    let mut i = picking();
    i.limits.no_chat_model = true;
    let log = drive(i.clone(), &[], looking(&[]), allowed);
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(model_calls(&log).is_empty(), "{:?}", model_calls(&log));
    assert!(!calls(&log).is_empty(), "every look-up taken");
    let (pick, _) = picks(&log).remove(0);
    assert!(pick.handed_up.is_none(), "{pick:?}");
    let log = drive(
        i,
        &[],
        |_, _| Decision::Failed {
            words: "The decision model has stopped answering.".into(),
        },
        allowed,
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(model_calls(&log).is_empty(), "{:?}", model_calls(&log));
    assert!(
        noted(&log).iter().any(|w| w
            == "The decision model did not answer (The decision model has stopped answering), and no chat model is set up to plan, so the run looks up what was offered."),
        "{:?}",
        noted(&log)
    );
}

/// S411, from the reviews of arc I3: the quoted answer gives a source's own words only, as the app
/// gives them beside the material, never a summary a model wrote at mapping nor the label the app
/// adds; what shares no word with the task is left out, and a quote another holds whole is given once.
#[test]
fn with_no_chat_model_the_quoted_answer_gives_only_a_sources_own_words() {
    let mut i = picking();
    i.limits.no_chat_model = true;
    i.task.text = "Who postponed the opening?".into();
    let given = |key: &str, text: &str| Material {
        kind: HandleKind::Evidence,
        key: key.into(),
        text: text.into(),
    };
    i.material = vec![
        given(
            "doc-1:0-40",
            "The board moved the date. (summary of notes.md) Its passage: \"The opening was postponed by the board.\"",
        ),
        given(
            "doc-1:0-25",
            "The opening was postponed (notes.md, under Budget (2026))",
        ),
        given("doc-2:0-15", "Tea was served. (tea.md)"),
        // An item the app gave no source's words for is never quoted, however well it bears.
        given(
            "doc-3:0-30",
            "Who postponed the opening? The board postponed the opening.",
        ),
    ];
    i.material_words = [
        ("doc-1:0-40", "The opening was postponed by the board."),
        ("doc-1:0-25", "The opening was postponed"),
        ("doc-2:0-15", "Tea was served."),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let log = drive(i, &[], looking(&[]), allowed);
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome)
    };
    let Delivery::Answer { claims, caveats } = delivery else {
        panic!("{delivery:?}")
    };
    let texts: Vec<&str> = claims.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["\"The opening was postponed by the board.\""]);
    assert!(caveats.iter().any(|c| c == NOT_WRITTEN), "{caveats:?}");
}

/// S411, from the review of arc I3: a found line is cut to its quote only after the place it was read
/// at; a page read in the document's own words keeps what comes before its own colon.
#[test]
fn a_found_line_is_cut_to_its_quote_only_after_a_place() {
    use crate::run::quote_after_place;
    assert_eq!(
        quote_after_place("kiln.md, read_document page 1, chars 0–14: \"The kiln failed.\""),
        Some("The kiln failed.\"")
    );
    assert_eq!(
        quote_after_place("notes.md, chars 120–188: \"Postponed.\""),
        Some("Postponed.\"")
    );
    assert_eq!(
        quote_after_place("Critics alleged: \"the board knew in March.\""),
        None
    );
    assert_eq!(
        quote_after_place("The note on the chars of the kiln: \"cracked\""),
        None
    );
    assert_eq!(quote_after_place("The kiln failed in March."), None);
}

/// S411, from the fourth review of arc I3: a passage is left out of the quoted answer only for one that
/// is given and holds it whole, never for one past the cap; the same words given twice, one cut with
/// "…", are given once.
#[test]
fn a_quoted_passage_is_left_out_only_for_one_that_is_given() {
    let mut i = picking();
    i.limits.no_chat_model = true;
    i.task.text = "Who postponed the opening?".into();
    let mut words: Vec<(String, String)> = (1..=7)
        .map(|n| {
            (
                format!("doc-{n}:0-30"),
                format!("Opening postponed: note {n}."),
            )
        })
        .collect();
    words.push(("doc-s:0-25".into(), "Opening was postponed.".into()));
    words.push(("doc-8:0-30".into(), "Opening postponed: note 8.".into()));
    words.push((
        "doc-l:0-40".into(),
        "Staff said: Opening was postponed.".into(),
    ));
    i.material = words
        .iter()
        .map(|(k, w)| Material {
            kind: HandleKind::Evidence,
            key: k.clone(),
            text: format!("{w} (notes.md)"),
        })
        .collect();
    i.material_words = words.into_iter().collect();
    let log = drive(i.clone(), &[], looking(&[]), allowed);
    let Some(Outcome::Delivered {
        delivery: Delivery::Answer { claims, .. },
        ..
    }) = &log.outcome
    else {
        panic!("{:?}", log.outcome)
    };
    let texts: Vec<&str> = claims.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts.len(), 8, "{texts:?}");
    assert!(
        texts.contains(&"\"Opening was postponed.\""),
        "the passage stays though the one holding it is past the cap: {texts:?}"
    );

    let mut twice = i;
    twice.material.truncate(1);
    twice.material.push(Material {
        kind: HandleKind::Evidence,
        key: "doc-c:0-30".into(),
        text: "Opening postponed: note 1 (cut)".into(),
    });
    twice.material_words = [
        ("doc-1:0-30", "Opening postponed: note 1."),
        ("doc-c:0-30", "Opening postponed: note 1.…"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let log = drive(twice, &[], looking(&[]), allowed);
    let Some(Outcome::Delivered {
        delivery: Delivery::Answer { claims, .. },
        ..
    }) = &log.outcome
    else {
        panic!("{:?}", log.outcome)
    };
    assert_eq!(claims.len(), 1, "{claims:?}");
}

/// S448's failure case: search found no passage for the task, so the offer holds what it names
/// alone, and the pick's step says so. Where search found passages, nothing is said of it.
#[test]
fn a_search_that_found_nothing_is_said_on_the_picks_step() {
    const SAID: &str =
        "Search found no passage for this, so only what the question names is offered to look up.";
    let mut i = picking();
    i.search_found_nothing = true;
    let log = drive(i, &[GOOD], looking(&["search"]), allowed);
    assert!(noted(&log).iter().any(|w| w == SAID), "{:?}", noted(&log));
    let log = drive(picking(), &[GOOD], looking(&["search"]), allowed);
    assert!(!noted(&log).iter().any(|w| w == SAID), "{:?}", noted(&log));
}

/// S414, from the review of arc I3: the things found for a task and not offered are named, five at
/// most, and the rest counted.
#[test]
fn the_things_found_and_not_offered_are_named_five_at_most_and_the_rest_counted() {
    let mut i = picking();
    i.candidates_left = (1..=7).map(|n| format!("thing {n}")).collect();
    let log = drive(i, &[GOOD], looking(&["search"]), allowed);
    assert!(
        noted(&log).iter().any(|w| w
            == "Also found for this, and not yet looked at: thing 1; thing 2; thing 3; thing 4; thing 5, and 2 more. Each is offered if what is found falls short."),
        "{:?}",
        noted(&log)
    );
}

/// S411, from the second review of arc I3: with no chat model, an unsure pick looks up; however long
/// the material, nothing is read in parts; and a long chat is not summarised, its follow-up taken in
/// its own words.
#[test]
fn with_no_chat_model_an_unsure_pick_looks_up_and_nothing_is_read_in_parts_or_summarised() {
    let mut i = picking();
    i.limits.no_chat_model = true;
    let unsure = |_: &str, q: &Question| match asks_the_way(q) {
        true => choice(PICK_LOOK_UP, 300, PICK_HAND_UP),
        false => choice(PICK_TAKE, 900, PICK_LEAVE),
    };
    let log = drive(i.clone(), &[], unsure, allowed);
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(model_calls(&log).is_empty(), "{:?}", model_calls(&log));
    assert!(!calls(&log).is_empty(), "looked up");

    let mut long = i;
    long.limits.read_chars = 10;
    long.limits.history_chars = 1;
    long.history.summary = Some("The board met in March and spoke of the delay.".into());
    let log = drive(long, &[], looking(&["search"]), allowed);
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(model_calls(&log).is_empty(), "{:?}", model_calls(&log));
    assert!(!effects(&log).iter().any(|e| matches!(
        e,
        Effect::Emit(Frame::StepStarted { words, .. }) if words.contains("Summarising")
    )));
    assert!(
        noted(&log)
            .iter()
            .any(|w| w.contains("taken in its own words")),
        "{:?}",
        noted(&log)
    );
}

/// S445 (F11): a chat model that is set up and does not answer when asked to write is no reason to
/// lose what the look-ups found. The passages are quoted by code, as with no chat model set up, the
/// answer says why, and the chat model is not asked a second time.
#[test]
fn a_chat_model_away_when_asked_to_write_gets_the_passages_found_quoted() {
    let log = drive(
        picking(),
        &[AWAY, GOOD],
        looking(&["search the documents"]),
        allowed,
    );
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome)
    };
    let Delivery::Answer { claims, caveats } = delivery else {
        panic!("{delivery:?}")
    };
    assert!(!claims.is_empty());
    assert!(claims.iter().all(|c| !c.cites.is_empty()), "{claims:?}");
    assert_eq!(
        caveats,
        &[format!(
            "{CHAT_DID_NOT_WRITE} (The model host stopped answering), {QUOTED_INSTEAD} Check the host is on."
        )]
    );
    // Typed too, for whoever compares answers: no model wrote this one.
    assert_eq!(
        log.outcome.as_ref().and_then(Outcome::chat_failed),
        Some(&host_lost())
    );
    assert_eq!(model_calls(&log), [Role::Planner], "asked to write once");
    let json = serde_json::to_string(&log).expect("a log");
    assert!(
        json.contains(
            "the chat model did not write (The model host stopped answering), so code quoted"
        ),
        "the step says what it did"
    );
}

/// S445: with nothing found to quote, the run ends with the chat model's own failure, never an
/// invented answer and never a claim that no chat model is set up.
#[test]
fn a_chat_model_away_with_nothing_found_ends_the_run_with_its_own_words() {
    let log = drive(
        picking(),
        &[AWAY],
        |_, question| match asks_the_way(question) {
            true => choice(PICK_WRITE, 900, PICK_HAND_UP),
            false => choice(PICK_LEAVE, 900, PICK_TAKE),
        },
        allowed,
    );
    assert_eq!(
        log.outcome,
        Some(Outcome::Failed {
            failure: host_lost()
        })
    );
}

/// S445 (F11): the decision model does not answer the pick, so the plan is handed to the chat
/// model, and that does not answer either. The run goes on as it would with no chat model set up:
/// it looks up what code offered and quotes what it found, and each step says what it did.
#[test]
fn a_plan_nobody_answers_falls_back_to_looking_up_what_was_offered() {
    let log = drive(
        picking(),
        &[AWAY, GOOD],
        |_, _| Decision::Failed {
            words: "The decision model has stopped answering.".into(),
        },
        allowed,
    );
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome)
    };
    let Delivery::Answer { claims, caveats } = delivery else {
        panic!("{delivery:?}")
    };
    assert!(!claims.is_empty());
    assert!(caveats[0].starts_with(CHAT_DID_NOT_WRITE), "{caveats:?}");
    assert_eq!(model_calls(&log), [Role::Planner], "asked to plan, once");
    assert!(!calls(&log).is_empty(), "every look-up offered is taken");
    let noted = noted(&log);
    for words in [
        "The decision model did not answer (The decision model has stopped answering), so the chat model plans this run.",
        "The chat model did not answer when asked to plan (The model host stopped answering), so the run goes on without it: it looks up what code offers and quotes what it finds.",
        "The decision model did not answer (The decision model has stopped answering), and the chat model that would plan did not answer, so the run looks up what was offered.",
    ] {
        assert!(noted.iter().any(|w| w == words), "{words}\n{noted:#?}");
    }
}

/// S445: where only a planner can say what the work reads and changes, a plan the chat model does
/// not answer ends the run in the chat model's own words, as before.
#[test]
fn a_plan_only_the_chat_model_can_write_still_fails_in_its_own_words() {
    let mut i = picking();
    i.task.kind = TaskKind::Research;
    let log = drive(
        i,
        &[AWAY],
        |_, _| panic!("nothing is asked of System One"),
        allowed,
    );
    assert_eq!(
        log.outcome,
        Some(Outcome::Failed {
            failure: host_lost()
        })
    );
}
