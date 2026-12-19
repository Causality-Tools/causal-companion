//! S432 (ADR 0141): what a run starts from, the Wiki's and the map's lines, is judged by System One
//! before anything is planned or looked up. Sure that it answers the task, the run writes from it at
//! once; short, unsure or unanswered, what search found is read beside it and the run goes on as before.

use super::GOOD;
use super::pick::{allowed, asks_the_way, choice, drive_with, picking};
use crate::*;

const HELD: &str = "The board met twice in April.";

/// An answer whose material is the Wiki's, search's passage held back beside it.
fn starting() -> RunInput {
    let mut i = picking();
    i.limits.start = GateMode::Provisional { line: START_LINE };
    i.held = vec![Material {
        kind: HandleKind::Evidence,
        key: "doc-5:0-29".into(),
        text: HELD.into(),
    }];
    i
}

fn is_start(question: &Question) -> bool {
    let Question::Choice { instructions, .. } = question;
    instructions == START_FIRST
}

/// System One answering the start with `start`, the way with `way`, and taking the search.
fn deciding(start: Decision, way: &'static str) -> impl Fn(&str, &Question) -> Decision {
    move |state, question| {
        if is_start(question) {
            return start.clone();
        }
        if asks_the_way(question) {
            return choice(way, 900, PICK_HAND_UP);
        }
        match state.contains("search the documents") {
            true => choice(PICK_TAKE, 900, PICK_LEAVE),
            false => choice(PICK_LEAVE, 900, PICK_TAKE),
        }
    }
}

fn found(name: &str, _args: &serde_json::Value) -> Result<ToolOutput, String> {
    Ok(ToolOutput {
        text: format!("{{0}} what {name} found"),
        shown: vec![Shown {
            kind: HandleKind::Evidence,
            key: format!("doc-9:{}-{}", name.len(), name.len() + 10),
        }],
        meter: Meter::default(),
    })
}

fn effects(log: &RunLog) -> Vec<&Effect> {
    log.turns.iter().flat_map(|t| t.effects.iter()).collect()
}

/// The states the start was judged on.
fn starts(log: &RunLog) -> Vec<String> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Decide {
                state, question, ..
            } if is_start(question) => Some(state.clone()),
            _ => None,
        })
        .collect()
}

fn prompts(log: &RunLog) -> Vec<(ModelPurpose, String)> {
    effects(log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Model {
                purpose, prompt, ..
            } => Some((*purpose, prompt.clone())),
            _ => None,
        })
        .collect()
}

fn tools(log: &RunLog) -> usize {
    effects(log)
        .into_iter()
        .filter(|e| matches!(e, Effect::Tool { .. }))
        .count()
}

fn delivered(log: &RunLog) {
    assert!(
        matches!(log.outcome, Some(Outcome::Delivered { .. })),
        "{:?}",
        log.outcome
    );
}

fn enough() -> Decision {
    choice(GATE_ENOUGH, 900, GATE_SHORT)
}

/// S434: System One judges a page's table whole, not by its first words: a long line is shown to it as
/// the writer will read it, up to the room one line has.
#[test]
fn the_start_is_judged_on_a_pages_whole_table() {
    let table = format!("{} THE LAST ROW", "| a row of the table ".repeat(50));
    let input = || {
        let mut i = starting();
        i.material[0].text = table.clone();
        i
    };
    let log = drive_with(
        input(),
        &[GOOD],
        deciding(enough(), PICK_LOOK_UP),
        allowed,
        found,
    );
    delivered(&log);
    assert!(
        starts(&log)[0].contains("THE LAST ROW"),
        "{:?}",
        starts(&log)
    );
}

/// Sure that the Wiki answers it: one question to System One, then one writing, from the Wiki's lines
/// alone, with nothing planned, picked or looked up, and the step says why.
#[test]
fn sure_that_the_wiki_answers_it_the_run_writes_at_once_from_it() {
    let log = drive_with(
        starting(),
        &[GOOD],
        deciding(enough(), PICK_LOOK_UP),
        allowed,
        found,
    );
    delivered(&log);
    let states = starts(&log);
    assert_eq!(states.len(), 1);
    assert!(
        states[0].starts_with("Task: What led to the delay?\nWhat the Wiki and the map hold ("),
        "{}",
        states[0]
    );
    assert!(!states[0].contains(HELD), "{}", states[0]);
    let decided = effects(&log)
        .iter()
        .filter(|e| matches!(e, Effect::Decide { .. }))
        .count();
    assert_eq!((decided, tools(&log)), (1, 0), "no pick and no look-up");
    let written = prompts(&log);
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].0, ModelPurpose::WriteShort);
    assert!(!written[0].1.contains(HELD), "{}", written[0].1);
    assert!(effects(&log).iter().any(|e| matches!(
        e,
        Effect::Record(r) if r.reason.ends_with("so the run writes from them with nothing looked up")
    )));
    assert_eq!(decision_purpose(&start_question()), "start");
    // Nothing was looked for yet, so the writer may still name what it lacks (ADR 0089).
    assert!(
        written[0].1.contains("Lookups you may name"),
        "{}",
        written[0].1
    );
}

/// S458: with its lever on, System One's judgement at the start closes the further look too: the
/// writer is offered no look-ups to name, and its prompt is the shorter by their list.
#[test]
fn with_its_lever_on_the_start_judgement_closes_the_further_look() {
    let mut input = starting();
    input.limits.start_closes_look = true;
    let log = drive_with(
        input,
        &[GOOD],
        deciding(enough(), PICK_LOOK_UP),
        allowed,
        found,
    );
    delivered(&log);
    let closed = prompts(&log);
    assert_eq!(closed.len(), 1);
    assert!(
        !closed[0].1.contains("Lookups you may name"),
        "{}",
        closed[0].1
    );
    let open = prompts(&drive_with(
        starting(),
        &[GOOD],
        deciding(enough(), PICK_LOOK_UP),
        allowed,
        found,
    ));
    assert!(open[0].1.contains("Lookups you may name"), "{}", open[0].1);
    assert!(closed[0].1.chars().count() < open[0].1.chars().count());
    // Off by default, as before (ADR 0089).
    assert!(!crate::Limits::default().start_closes_look);
}

/// What the writer then says it lacks is looked up, and search's passages are read with it.
#[test]
fn what_the_writer_lacks_is_looked_up_with_searchs_passages_beside_it() {
    const LACKS: &str = r#"{"claims":[],"caveats":["Who decided is not stated."],"lookups":[{"name":"search_project","args":{"query":"who decided the delay"},"why":"who decided"}]}"#;
    let log = drive_with(
        starting(),
        &[LACKS, GOOD],
        deciding(enough(), PICK_LOOK_UP),
        allowed,
        found,
    );
    delivered(&log);
    let written = prompts(&log);
    assert_eq!((written.len(), tools(&log)), (2, 1));
    assert!(!written[0].1.contains(HELD) && written[1].1.contains(HELD));
}

/// Short, unsure, unknown, an answer not offered or none at all: the run goes on as it would have,
/// with what was held back read too. Only a sure yes stops the looking. It is judged once more with
/// search's passages, unless System One gave no answer at all.
#[test]
fn short_unsure_or_unanswered_the_run_goes_on_with_searchs_passages() {
    for start in [
        choice(GATE_SHORT, 900, GATE_ENOUGH),
        choice(GATE_ENOUGH, 599, GATE_SHORT),
        choice(UNKNOWN, 900, GATE_ENOUGH),
        choice(PICK_TAKE, 900, PICK_LEAVE),
        Decision::Failed {
            words: "the host did not answer".into(),
        },
    ] {
        let log = drive_with(
            starting(),
            &[GOOD],
            deciding(start.clone(), PICK_LOOK_UP),
            allowed,
            found,
        );
        delivered(&log);
        let judged = match start {
            Decision::Failed { .. } => 1,
            _ => 2,
        };
        assert_eq!((starts(&log).len(), tools(&log)), (judged, 1), "{start:?}");
        let written = prompts(&log);
        assert_eq!(written.len(), 1, "{start:?}: no plan");
        assert!(written[0].1.contains(HELD), "{start:?}: {}", written[0].1);
        assert!(
            effects(&log).iter().any(|e| matches!(
                e,
                Effect::Record(r) if r.reason.ends_with("so the run looks further")
            )),
            "{start:?}"
        );
    }
}

/// S433: short with the Wiki alone and sure once search's passages are read beside it, the run writes
/// once from both, with no plan, no pick and no look-up. The second judgement is shown both, each
/// under its own heading, and the step says what it was judged on.
#[test]
fn search_s_passages_answer_what_the_wiki_does_not() {
    let sure_once_read = |state: &str, question: &Question| match is_start(question) {
        true if state.contains(HELD) => enough(),
        true => choice(GATE_SHORT, 900, GATE_ENOUGH),
        false => panic!("nothing else is asked"),
    };
    let log = drive_with(starting(), &[GOOD], sure_once_read, allowed, found);
    delivered(&log);
    let states = starts(&log);
    assert_eq!(states.len(), 2);
    assert!(
        !states[0].contains("Passages search found"),
        "{}",
        states[0]
    );
    assert!(
        states[1].contains("\nWhat the Wiki and the map hold (")
            && states[1].contains(&format!("\nPassages search found (1 lines):\n- {HELD}\n")),
        "{}",
        states[1]
    );
    let written = prompts(&log);
    assert_eq!((written.len(), tools(&log)), (1, 0));
    assert!(written[0].1.contains(HELD), "{}", written[0].1);
    let reasons: Vec<&str> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Record(r) if r.gate => Some(r.reason.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reasons.len(), 2, "{reasons:?}");
    assert!(reasons[0].ends_with("so the passages search found are read too"));
    assert!(
        reasons[1].ends_with(
            "the Wiki, the map and the passages search found answer the task, so the run writes from them with nothing looked up"
        ),
        "{reasons:?}"
    );
}

/// S433: with nothing in the Wiki or the map for it, search's passages are judged by themselves, once.
#[test]
fn with_nothing_in_the_wiki_search_s_passages_are_judged_alone() {
    let mut i = starting();
    i.material.clear();
    let log = drive_with(i, &[GOOD], deciding(enough(), PICK_LOOK_UP), allowed, found);
    let states = starts(&log);
    assert_eq!(states.len(), 1);
    assert!(
        states[0].contains("Passages search found (1 lines):") && !states[0].contains("the Wiki"),
        "{}",
        states[0]
    );
    assert!(prompts(&log)[0].1.contains(HELD));
    assert_eq!(tools(&log), 0);
}

/// S433: the passages share the judgement's room with the Wiki's lines, so a long Wiki never hides
/// them from it, and the question stays within what System One is shown.
#[test]
fn a_long_wiki_never_hides_the_passages_from_the_second_judgement() {
    let mut i = starting();
    i.material = (0..60)
        .map(|n| Material {
            kind: HandleKind::Evidence,
            key: format!("doc-7:{n}-{}", n + 1),
            text: format!("Line {n} of the Wiki. {}", "word ".repeat(70)),
        })
        .collect();
    i.limits.read_chars = 60_000;
    let log = drive_with(
        i,
        &[GOOD],
        deciding(choice(GATE_SHORT, 900, GATE_ENOUGH), PICK_LOOK_UP),
        allowed,
        found,
    );
    let states = starts(&log);
    assert_eq!(states.len(), 2);
    assert!(states[1].contains(HELD), "{}", states[1]);
    assert!(states.iter().all(|s| s.chars().count() < 13_000));
}

/// A follow-up in a chat, planned by the chat model until now, is judged too, beside what was asked
/// before it: sure, nothing is planned; not sure, the planner plans it as before.
#[test]
fn a_follow_up_the_wiki_answers_is_not_planned() {
    let follow = || {
        let mut i = starting();
        i.history.turns = vec![PastTurn {
            task: "Who is on the board?".into(),
            claims: Vec::new(),
            caveats: Vec::new(),
            bound_to: None,
        }];
        i
    };
    let log = drive_with(
        follow(),
        &[GOOD],
        deciding(enough(), PICK_LOOK_UP),
        allowed,
        found,
    );
    delivered(&log);
    assert!(
        starts(&log)[0].contains("\nAsked just before it: Who is on the board?\n"),
        "{:?}",
        starts(&log)
    );
    let written = prompts(&log);
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].0, ModelPurpose::WriteShort);

    const PLAN: &str = r#"{"approach":"Look.","look_for":[],"lookups":[]}"#;
    let log = drive_with(
        follow(),
        &[PLAN, GOOD],
        deciding(choice(GATE_SHORT, 900, GATE_ENOUGH), PICK_LOOK_UP),
        allowed,
        found,
    );
    delivered(&log);
    assert_eq!(prompts(&log)[0].0, ModelPurpose::Plan);
}

/// Where the map may answer a plain fact by itself, the pick comes first. A fact it picks is never
/// put to the Wiki; look-ups it picks are, and a sure yes leaves them unrun.
#[test]
fn a_fact_the_map_may_answer_is_picked_before_the_wiki_is_judged() {
    let naming = || {
        let mut i = starting();
        i.task.text = "Who decided the delay?".into();
        i.candidates = vec![Candidate::Thing {
            name: "the delay".into(),
            links: vec!["DECIDED".into()],
            found: false,
        }];
        i
    };
    let log = drive_with(
        naming(),
        &[GOOD],
        deciding(enough(), PICK_LOOK_UP),
        allowed,
        found,
    );
    delivered(&log);
    let order: Vec<&str> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Decide { question, .. } => Some(decision_purpose(question)),
            _ => None,
        })
        .collect();
    assert_eq!(order.first(), Some(&"pick"), "{order:?}");
    assert_eq!(order.last(), Some(&"start"), "{order:?}");
    assert_eq!((prompts(&log).len(), tools(&log)), (1, 0));

    let log = drive_with(
        naming(),
        &[GOOD],
        deciding(enough(), PICK_FACT),
        allowed,
        found,
    );
    assert!(starts(&log).is_empty(), "the map's own path");
}

/// Off, or as another kind, nobody is asked, and what was
/// held back is read with the material from the start.
#[test]
fn where_nobody_judges_the_start_what_was_held_back_is_read_at_once() {
    let mut off = starting();
    off.limits.start = GateMode::Off;
    let mut draft = starting();
    draft.task.kind = TaskKind::Draft;
    for (what, i) in [("off", off), ("a draft", draft)] {
        let log = drive_with(i, &[GOOD], deciding(enough(), PICK_LOOK_UP), allowed, found);
        assert!(starts(&log).is_empty(), "{what}");
        assert!(
            prompts(&log).last().is_some_and(|(_, p)| p.contains(HELD)),
            "{what}: {:?}",
            prompts(&log)
        );
    }
}

/// A run logged before this reads back with nothing held and nobody asked.
#[test]
fn an_input_written_before_it_reads_back_the_same() {
    let mut i = picking();
    i.held = Vec::new();
    let mut json = serde_json::to_value(&i).expect("json");
    assert!(json.get("held").is_none(), "nothing held is not written");
    json["limits"]
        .as_object_mut()
        .expect("limits")
        .remove("start");
    let back: RunInput = serde_json::from_value(json).expect("read back");
    assert_eq!(back, i);
}

/// S436: with its kind not settled, a task that reads most like a question is judged on the Wiki before
/// the planner is asked which kind it is: sure, it is answered and nothing is planned; not sure, the
/// planner chooses as before. One that reads most like a draft goes to the planner, never judged.
#[test]
fn a_question_whose_kind_is_unsure_is_judged_on_the_wiki_before_the_planner() {
    const PLAN: &str = r#"{"approach":"Look.","look_for":[],"lookups":[],"kind":"answer"}"#;
    let run = |leaning: &'static str, start: Decision, replies: &[&str]| {
        let mut i = starting();
        i.route = RouteMode::Provisional { line: ROUTE_LINE };
        let rest = deciding(start, PICK_LOOK_UP);
        drive_with(
            i,
            replies,
            move |state, question| {
                let Question::Choice { criteria, .. } = question;
                match criteria.contains_key("answer") && criteria.contains_key("draft") {
                    true => choice(leaning, 550, "chat"),
                    false if criteria.contains_key("answer") => choice(UNKNOWN, 900, "answer"),
                    false => rest(state, question),
                }
            },
            allowed,
            found,
        )
    };
    for leaning in ["answer", "research"] {
        let log = run(leaning, enough(), &[GOOD]);
        delivered(&log);
        assert_eq!(starts(&log).len(), 1, "{leaning}");
        let asked: Vec<ModelPurpose> = prompts(&log).into_iter().map(|(p, _)| p).collect();
        assert_eq!(asked, [ModelPurpose::WriteShort], "{leaning}");
    }
    let log = run(
        "research",
        choice(GATE_SHORT, 900, GATE_ENOUGH),
        &[PLAN, GOOD],
    );
    delivered(&log);
    assert_eq!(starts(&log).len(), 2);
    assert_eq!(prompts(&log)[0].0, ModelPurpose::Plan);
    let log = run("draft", enough(), &[PLAN, GOOD]);
    assert!(starts(&log).is_empty(), "{:?}", starts(&log));
    assert_eq!(prompts(&log)[0].0, ModelPurpose::Plan);
}
