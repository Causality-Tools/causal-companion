//! S367 (ADR 0125): a plain fact the map holds is answered by a walk and a fixed form, cited, with
//! no model writing; an explanation is never replaced by a list of links.

use serde_json::{Value, json};

use super::GOOD;
use super::pick::{
    AWAY, allowed, asks_the_way, calls, choice, delivered, drive_with, effects, model_calls, noted,
    picking, picks,
};
use crate::offer::{asks_to_explain, asks_why, reads_as_a_cause};
use crate::*;

const RANKS: &str = "answers";

/// A plan of the chat model's that looks nothing up.
const PLAN: &str =
    r#"{"approach":"Answer from the material.","look_for":[],"lookups":[],"parts":[]}"#;

/// A plain fact asked of a thing the project resolved, with the links the map holds of it.
fn asking(task: &str) -> RunInput {
    let mut i = picking();
    // The fixed form, which code writes with no chat model or with the lever off (S457).
    i.limits.links_to_writer = false;
    i.task.text = task.into();
    i.candidates = vec![Candidate::Thing {
        name: "Lamp Room".into(),
        links: vec![SHOWN.into()],
        found: false,
    }];
    i
}

/// A link of the Lamp Room as System One is shown it (S378).
const SHOWN: &str = "Keeper lit Lamp Room: \"The keeper lit the lamp at dusk.\"";

/// System One sure the task is a plain fact, and sure a link bears where its line holds `bearing`.
fn sure_of_the_fact(bearing: &'static str) -> impl Fn(&str, &Question) -> Decision {
    move |state, question| {
        let Question::Choice { criteria, .. } = question;
        if criteria.contains_key(RANKS) {
            return match state.contains(bearing) {
                true => choice(RANKS, 900, "does_not"),
                false => choice("does_not", 900, RANKS),
            };
        }
        if criteria.contains_key("agree") {
            return choice("agree", 900, "conflict");
        }
        if asks_the_way(question) {
            return choice(PICK_FACT, 900, PICK_HAND_UP);
        }
        choice(PICK_LEAVE, 900, PICK_TAKE)
    }
}

fn link(key: &str) -> Shown {
    Shown {
        kind: HandleKind::Edge,
        key: key.into(),
    }
}

fn quote(key: &str) -> Shown {
    Shown {
        kind: HandleKind::Evidence,
        key: key.into(),
    }
}

/// The map's tools as they answer: the walk shows two links, and the passages behind a link come
/// as the link's own line, with the handles of the link and of its two things, and then its quotes.
/// The second link has a quote kept for it where `quoted`.
fn map(quoted: bool) -> impl Fn(&str, &Value) -> Result<ToolOutput, String> {
    map_of(true, quoted)
}

/// As [`map`], the first link quoted only where `first`.
fn map_of(first: bool, quoted: bool) -> impl Fn(&str, &Value) -> Result<ToolOutput, String> {
    let thing = |key: &str| Shown {
        kind: HandleKind::Node,
        key: key.into(),
    };
    move |name, args| {
        let (text, shown) = match (name, args["of"][0].as_str()) {
            ("neighbourhood", _) => (
                "  {0} \"Storm\" -DELAYED-> \"Relief boat\": the storm held the boat [1 quote]\n  {1} \"Keeper\" -LIT-> \"Lamp Room\": the keeper lit the lamp [1 quote]"
                    .to_string(),
                vec![
                    link("n-storm|DELAYED|n-boat"),
                    link("n-keeper|LIT|n-lamp"),
                ],
            ),
            ("evidence", Some("E2")) if first => (
                "  {0} \"Storm\" -DELAYED-> \"Relief boat\": the storm held the boat [1 quote]:\n  {1} log.md, chars 0–30: \"The storm held the relief boat.\""
                    .to_string(),
                vec![link("n-storm|DELAYED|n-boat"), quote("span:log.md:0:30")],
            ),
            ("evidence", Some("E2")) => (
                "  {0} \"Storm\" -DELAYED-> \"Relief boat\": the storm held the boat [derived]:\n  No quotes: this link was derived, not quoted."
                    .to_string(),
                vec![link("n-storm|DELAYED|n-boat")],
            ),
            // As the tool writes it: the link, then each thing's handle before its name.
            ("evidence", Some("E3")) if quoted => (
                "  {0} {1} \"Keeper\" -LIT-> {2} \"Lamp Room\": the keeper lit the lamp [1 quote]:\n  {3} log.md, chars 40–70: \"The keeper lit the lamp at dusk.\""
                    .to_string(),
                vec![
                    link("n-keeper|LIT|n-lamp"),
                    thing("n-keeper"),
                    thing("n-lamp"),
                    quote("span:log.md:40:70"),
                ],
            ),
            ("evidence", Some("E3")) => (
                "  {0} \"Keeper\" -LIT-> \"Lamp Room\": the keeper lit the lamp:\n  No quotes: this link was derived, not quoted."
                    .to_string(),
                vec![link("n-keeper|LIT|n-lamp")],
            ),
            _ => return Err(format!("{name} was not expected with {args}")),
        };
        Ok(ToolOutput {
            text,
            shown,
            meter: Meter::default(),
        })
    }
}

fn ways_asked(log: &RunLog) -> Vec<String> {
    effects(log)
        .into_iter()
        .find_map(|e| match e {
            Effect::Decide { question, .. } if asks_the_way(question) => {
                let Question::Choice { criteria, .. } = question;
                Some(criteria.keys().cloned().collect())
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// Criterion 1: a plain fact the map holds is answered by a walk and a fixed form. Each link's
/// quotes are fetched by a call of their own, System One says which links bear, and code writes
/// them down with the link and its quotes cited. No model is called, and the answer is checked
/// against the sources like any other.
#[test]
fn a_plain_fact_the_map_holds_is_answered_by_a_walk_and_a_fixed_form_with_no_model_writing() {
    let i = asking("Who lit the lamp in the Lamp Room?");
    let log = drive_with(i, &[], sure_of_the_fact("-LIT->"), allowed, map(true));
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(model_calls(&log).is_empty(), "{:?}", model_calls(&log));
    assert_eq!(
        calls(&log),
        [
            ("neighbourhood".to_string(), json!({ "node": "Lamp Room" })),
            // The link sharing the task's words is fetched first (S378).
            ("evidence".to_string(), json!({ "of": ["E3"] })),
            ("evidence".to_string(), json!({ "of": ["E2"] })),
        ]
    );
    let Some(Outcome::Delivered {
        delivery,
        verification,
        dropped,
        ..
    }) = &log.outcome
    else {
        panic!("{:?}", log.outcome)
    };
    let Delivery::Answer { claims, caveats } = delivery else {
        panic!("{delivery:?}")
    };
    assert!(verification.verified && verification.checked && dropped.is_empty());
    assert_eq!(claims.len(), 1, "only the link that bears: {claims:?}");
    assert_eq!(claims[0].text, "Keeper lit Lamp Room.");
    // The link, and the quote the link's own call showed for it: never the other link's quote.
    let cites: Vec<&str> = claims[0].cites.iter().map(Handle::as_str).collect();
    assert_eq!(cites.len(), 2, "{cites:?}");
    assert_eq!(cites[0], "E3");
    assert!(cites[1].starts_with("ev_"), "{cites:?}");
    assert!(caveats.iter().any(|c| c == FROM_THE_MAP), "{caveats:?}");
    // The step says code wrote it, and from which links.
    let recorded = picks(&log);
    let (written, reason) = recorded
        .iter()
        .find(|(p, _)| p.tier == Tier::Code)
        .expect("the step code wrote");
    assert_eq!(written.took, ["E3", "E2"]);
    assert!(reason.contains("no model writing"), "{reason}");
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S386: System One judges whether a link answers with what its quote says, never on its line alone,
/// and the agreement question sees the quotes too.
#[test]
fn a_link_is_judged_with_its_quote() {
    let i = asking("Who lit the lamp in the Lamp Room?");
    let log = drive_with(i, &[], sure_of_the_fact("-LIT->"), allowed, map(true));
    assert!(delivered(&log), "{:?}", log.outcome);
    let judged: Vec<&str> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Decide {
                state, question, ..
            } if {
                let Question::Choice { criteria, .. } = question;
                criteria.contains_key(RANKS)
            } =>
            {
                Some(state.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(
        judged.iter().any(|s| s.contains("-LIT->")
            && s.contains("Its source says: \"The keeper lit the lamp at dusk.\"")),
        "{judged:?}"
    );
}

/// S386: the links System One was shown when it chose the quick way are fetched first, before those
/// sharing more words with the task, and the look-up cap holds on the quick way.
#[test]
fn the_links_fetched_are_those_system_one_was_shown_within_the_look_up_cap() {
    // The task shares more words with the storm's link; System One was shown the keeper's.
    let mut i = asking("Did the storm delay the relief boat, and who lit the lamp?");
    i.limits.lookups = 1;
    let log = drive_with(i, &[], sure_of_the_fact("-LIT->"), allowed, map(true));
    assert_eq!(
        calls(&log),
        [
            ("neighbourhood".to_string(), json!({ "node": "Lamp Room" })),
            ("evidence".to_string(), json!({ "of": ["E3"] })),
        ],
        "only the shown link, one look-up"
    );
}

/// Criterion 1: an explanation is never replaced by a list of links. Code's rule comes before
/// System One is asked: a task whose words ask why, how, or for a summary is never offered the
/// quick way, so no answer of System One's can pick it.
#[test]
fn an_explanation_is_never_offered_the_quick_way() {
    for task in [
        "Why was the relief boat late to the Lamp Room?",
        "Explain what happened in the Lamp Room.",
        "How did the storm affect the Lamp Room?",
        "Summarise the Lamp Room's week.",
        // A cause asked for in other words (S378).
        "What led to the delay, and who decided it?",
        "What caused the Lamp Room to close?",
        "What was the reason for the delay?",
    ] {
        assert!(asks_to_explain(task), "{task}");
        let log = drive_with(
            asking(task),
            &[PLAN, GOOD],
            sure_of_the_fact("-LIT->"),
            allowed,
            map(true),
        );
        let ways = ways_asked(&log);
        assert!(!ways.is_empty(), "{task}: the way is asked");
        assert!(!ways.iter().any(|w| w == PICK_FACT), "{task}: {ways:?}");
        assert_eq!(
            model_calls(&log).len(),
            2,
            "{task}: the chat model plans and writes"
        );
    }
    for task in [
        "Who lit the lamp in the Lamp Room?",
        "How many keepers served the Lamp Room?",
        "When was the Lamp Room relit?",
        "Who decided to postpone the opening?",
    ] {
        assert!(!asks_to_explain(task), "{task}");
    }
    // What the map is searched by when the task names no thing whole: its words, by their first five
    // letters, the common ones left out (S378).
    assert_eq!(
        crate::asked_words("Who decided to postpone the opening?"),
        ["decid", "openi", "postp"]
    );
    // A plain fact is offered the quick way only for an answer, and only where a thing is named.
    let log = drive_with(
        asking("Who lit the lamp in the Lamp Room?"),
        &[],
        sure_of_the_fact("-LIT->"),
        allowed,
        map(true),
    );
    assert!(ways_asked(&log).iter().any(|w| w == PICK_FACT));
    let mut unnamed = asking("Who lit the lamp?");
    unnamed.candidates.clear();
    let log = drive_with(
        unnamed,
        &[PLAN, GOOD],
        sure_of_the_fact("-LIT->"),
        allowed,
        map(true),
    );
    assert!(!ways_asked(&log).iter().any(|w| w == PICK_FACT));
}

/// Criterion 1 and 5: where System One is sure of no link, the writer writes from what the walk
/// found, once, and the step list says the map did not answer as it stands.
#[test]
fn where_no_link_bears_the_writer_writes_once_from_what_the_walk_found() {
    let i = asking("Who lit the lamp in the Lamp Room?");
    let log = drive_with(
        i,
        &[GOOD],
        sure_of_the_fact("nothing bears"),
        allowed,
        map(true),
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(
        model_calls(&log),
        [Role::Planner],
        "written once, with no plan"
    );
    let said = noted(&log);
    assert!(
        said.iter().any(|w| w == "None of the map's links answers this as it stands, so the answer is written from what was found, not taken from the map as it stands."),
        "{said:?}"
    );
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome)
    };
    assert!(!delivery.caveats().iter().any(|c| c == FROM_THE_MAP));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// Criterion 1: a link with no quote kept is no source, so it is never an answer on its own: System
/// One is not asked about it. With no quoted link at all nothing is asked, the writer writes, and
/// the step list says why.
#[test]
fn a_link_with_no_quote_is_never_the_answer() {
    let i = asking("Who lit the lamp in the Lamp Room?");
    let log = drive_with(i, &[GOOD], sure_of_the_fact("-LIT->"), allowed, map(false));
    assert!(delivered(&log), "{:?}", log.outcome);
    // Only the quoted link was put to System One, it does not bear, and the writer writes.
    let asked: Vec<&String> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Decide {
                state, question, ..
            } => {
                let Question::Choice { criteria, .. } = question;
                criteria.contains_key(RANKS).then_some(state)
            }
            _ => None,
        })
        .collect();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("-DELAYED->"), "{asked:?}");
    assert_eq!(model_calls(&log), [Role::Planner]);
}

/// Criterion 1: unsure that the task is a plain fact, System One's pick is handed up and the chat
/// model plans, as for any other way.
#[test]
fn unsure_that_it_is_a_plain_fact_the_chat_model_plans() {
    let i = asking("Who lit the lamp in the Lamp Room?");
    let unsure = |_: &str, question: &Question| match asks_the_way(question) {
        true => choice(PICK_FACT, 500, PICK_HAND_UP),
        false => choice(PICK_LEAVE, 900, PICK_TAKE),
    };
    let log = drive_with(i, &[PLAN, GOOD], unsure, allowed, map(true));
    assert!(calls(&log).is_empty(), "{:?}", calls(&log));
    assert_eq!(model_calls(&log).len(), 2, "the plan, then the writing");
    let recorded = picks(&log);
    assert!(
        recorded.iter().any(|(p, _)| p.handed_up.is_some()),
        "{recorded:?}"
    );
}

/// Criterion 1 and 5: with no quoted link at all, or a walk that shows no link, System One is asked
/// about no link, the writer writes once, and the step list says the map did not answer.
/// Unsure only whether the map answers as it stands, between the quick way and looking up, the run
/// looks things up as it would were the quick way not offered: it is never handed to the chat
/// model's plan for it (S378), which on a research task cost four writing calls where one did.
#[test]
fn unsure_between_the_map_and_looking_up_the_run_looks_up_and_the_chat_model_does_not_plan() {
    for (way, other) in [(PICK_FACT, PICK_LOOK_UP), (PICK_LOOK_UP, PICK_FACT)] {
        let i = asking("What did the inspection of the Lamp Room find?");
        let unsure = move |_: &str, question: &Question| match asks_the_way(question) {
            true => choice(way, 550, other),
            false => choice(PICK_TAKE, 900, PICK_LEAVE),
        };
        let log = drive_with(i, &[GOOD], unsure, allowed, map(true));
        assert_eq!(
            model_calls(&log).len(),
            1,
            "only the writing, no plan, when unsure of {way}"
        );
        assert!(
            !calls(&log).is_empty(),
            "the look-ups ran: {:?}",
            calls(&log)
        );
        let recorded = picks(&log);
        assert!(
            recorded.iter().all(|(p, _)| p.handed_up.is_none()),
            "{recorded:?}"
        );
        assert!(delivered(&log), "{:?}", log.outcome);
        assert!(
            recorded.iter().all(|(p, _)| p.tier != Tier::Code),
            "not the quick answer: {recorded:?}"
        );
    }
}

#[test]
fn with_no_quoted_link_or_no_link_at_all_the_writer_writes_and_it_is_said() {
    let ranked = |log: &RunLog| {
        effects(log)
            .into_iter()
            .filter(|e| match e {
                Effect::Decide { question, .. } => {
                    let Question::Choice { criteria, .. } = question;
                    criteria.contains_key(RANKS)
                }
                _ => false,
            })
            .count()
    };
    let i = asking("Who lit the lamp in the Lamp Room?");
    let log = drive_with(
        i.clone(),
        &[GOOD],
        sure_of_the_fact("-LIT->"),
        allowed,
        map_of(false, false),
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(ranked(&log), 0);
    assert_eq!(model_calls(&log), [Role::Planner]);
    let said = noted(&log);
    assert!(
        said.iter().any(|w| w == "The map holds no link with a quote for this, so the answer is written from what was found, not taken from the map as it stands."),
        "{said:?}"
    );
    // A walk that shows no link: nothing behind links to fetch, and the same is said.
    let bare = |name: &str, _: &Value| match name {
        "neighbourhood" => Ok(ToolOutput {
            text: "Nothing touches it.".into(),
            shown: Vec::new(),
            meter: Meter::default(),
        }),
        other => Err(format!("{other} was not expected")),
    };
    let log = drive_with(i, &[GOOD], sure_of_the_fact("-LIT->"), allowed, bare);
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(ranked(&log), 0);
    assert_eq!(calls(&log).len(), 1, "{:?}", calls(&log));
    assert_eq!(model_calls(&log), [Role::Planner]);
    let said = noted(&log);
    assert!(
        said.iter()
            .any(|w| w.starts_with("The map holds no link with a quote for this")),
        "{said:?}"
    );
}

/// The caveat owns up to the mapping's wording: a link's reason is the extraction model's, and
/// only the answer to this question is no model's.
#[test]
fn a_link_is_written_as_what_its_quotes_say_never_as_a_statement_about_the_map() {
    use crate::run::link_in_plain_words as plain;
    // The reason is not the claim's: a decided link's is how it was classified.
    assert_eq!(
        plain(
            "\"Helen Okafor\" -DECIDED-> \"postponement of the opening\": Stated in the passage quoted, as the source's own assertion [2 quotes]"
        ),
        "Helen Okafor decided postponement of the opening."
    );
    assert_eq!(
        plain("\"storm of 9 February\" -CONTRIBUTED_TO-> \"the delay\": [1 quote]"),
        "Storm of 9 February contributed to the delay."
    );
    // A kind that says what the first thing is gets its "is".
    assert_eq!(
        plain("\"Lamp Room\" -PART_OF-> \"Saltmere Maritime Museum\": a gallery [1 quote]"),
        "Lamp Room is part of Saltmere Maritime Museum."
    );
    assert_eq!(
        plain("\"the lens\" -HOUSED_AT-> \"Lamp Room\": [1 quote]"),
        "The lens is housed at Lamp Room."
    );
    // S386: every kind of link reads as a sentence: a date, the same thing, a name holding quotation
    // marks of its own.
    assert_eq!(
        plain("\"postponement\" -ON_DATE-> \"24 February 2026\": [1 quote]"),
        "Postponement was on 24 February 2026."
    );
    assert_eq!(
        plain("\"exhibition opening\" -SAME_AS-> \"opening of the spring exhibition\": [1 quote]"),
        "Exhibition opening is the same as opening of the spring exhibition."
    );
    assert_eq!(
        plain(
            "\"Helen Okafor\" -DECIDED-> \"postponement of \"Lanterns of the Estuary\"\": [1 quote]"
        ),
        "Helen Okafor decided postponement of \"Lanterns of the Estuary\"."
    );
    // A line code cannot place is given as it stands.
    assert_eq!(plain("not a link"), "In the map: not a link");
}

#[test]
fn the_caveat_says_the_links_were_worded_at_mapping() {
    assert!(FROM_THE_MAP.contains("The links were worded when the folder was mapped"));
    assert!(FROM_THE_MAP.ends_with("no model wrote this answer for your question."));
}

/// Story S378: System One is shown the links the map holds of the thing the task names, each with
/// its quote, when it is asked whether the map answers the task; with no link to show, the quick way
/// is not offered at all.
#[test]
fn the_way_is_asked_beside_the_links_the_map_holds_and_with_none_the_quick_way_is_not_offered() {
    let log = drive_with(
        asking("Who lit the lamp in the Lamp Room?"),
        &[],
        sure_of_the_fact("-LIT->"),
        allowed,
        map(true),
    );
    let state = effects(&log)
        .into_iter()
        .find_map(|e| match e {
            Effect::Decide {
                state, question, ..
            } if asks_the_way(question) => Some(state.clone()),
            _ => None,
        })
        .expect("the way is asked");
    assert!(
        state.contains(
            "What the map holds of the things the task names, each link with a quote it was written from:"
        ),
        "{state}"
    );
    assert!(state.contains(&format!("- {SHOWN}")), "{state}");

    let mut bare = asking("Who lit the lamp in the Lamp Room?");
    bare.candidates = vec![Candidate::Thing {
        name: "Lamp Room".into(),
        links: Vec::new(),
        found: false,
    }];
    let log = drive_with(
        bare,
        &[PLAN, GOOD],
        sure_of_the_fact("-LIT->"),
        allowed,
        map(true),
    );
    let ways = ways_asked(&log);
    assert!(!ways.is_empty(), "the way is asked");
    assert!(!ways.iter().any(|w| w == PICK_FACT), "{ways:?}");
}

/// S448: a thing found beside those the task names is offered to look up and is no subject of a
/// plain fact. Its walks and a path to it are on the offer; the fact walks only the thing named;
/// a link shown for it does not make the quick way offered; and it is not said to be named.
#[test]
fn a_thing_found_beside_those_named_is_offered_and_is_never_what_a_plain_fact_is_answered_from() {
    let beside = |links: Vec<String>| Candidate::Thing {
        name: "Harbour Works".into(),
        links,
        found: true,
    };
    let mut i = asking("Who lit the lamp in the Lamp Room?");
    i.candidates.push(beside(Vec::new()));
    let log = drive_with(i, &[], sure_of_the_fact("-LIT->"), allowed, map(true));
    assert!(delivered(&log), "{:?}", log.outcome);
    // The offer holds the found thing's walk and the paths between the two.
    let offered: Vec<String> = picks(&log)
        .into_iter()
        .flat_map(|(p, _)| p.offered)
        .collect();
    assert!(!offered.is_empty());
    let asked: Vec<String> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Decide {
                state, question, ..
            } if !asks_the_way(question) => Some(state.clone()),
            _ => None,
        })
        .collect();
    for words in [
        "what touches Harbour Works in the map",
        "how Lamp Room led to Harbour Works",
        "how Harbour Works led to Lamp Room",
    ] {
        assert!(
            asked.iter().any(|a| a.contains(words)),
            "{words}: {asked:?}"
        );
    }
    // The fact walks the thing named and nothing else.
    let walked: Vec<Value> = calls(&log)
        .into_iter()
        .filter(|(name, _)| name == "neighbourhood")
        .map(|(_, args)| args)
        .collect();
    assert_eq!(walked, [json!({ "node": "Lamp Room" })]);

    // Found alone beside a thing with no link shown, its own links offer no quick way.
    let mut bare = asking("Who lit the lamp in the Lamp Room?");
    bare.candidates = vec![
        Candidate::Thing {
            name: "Lamp Room".into(),
            links: Vec::new(),
            found: false,
        },
        beside(vec![SHOWN.into()]),
    ];
    let log = drive_with(
        bare,
        &[PLAN, GOOD],
        sure_of_the_fact("-LIT->"),
        allowed,
        map(true),
    );
    let ways = ways_asked(&log);
    assert!(!ways.is_empty(), "the way is asked");
    assert!(!ways.iter().any(|w| w == PICK_FACT), "{ways:?}");
}

/// Story S378: a link's line is ranked by the words it shares with the task, each by its first five
/// letters; common words, and words under four letters, count for nothing.
#[test]
fn a_link_bears_on_a_task_by_the_words_they_share() {
    let task = "Who decided to postpone the opening?";
    assert_eq!(
        bears_on(task, "Helen Okafor decided postponement of the opening"),
        3
    );
    assert_eq!(bears_on(task, "storm concerns opening"), 1);
    assert_eq!(
        bears_on(task, "Helen Okafor participated in the meeting"),
        0
    );
    assert_eq!(
        bears_on("What did the 2026 audit find?", "audit dated 2026"),
        2
    );
}

/// S378: two links that answer are put to System One together. Where they can all be true, code
/// writes both; where they give different answers to the same thing, the writer weighs them, as a
/// newsletter since corrected names another decider than the minutes do.
#[test]
fn links_that_answer_differently_go_to_the_writer_and_those_that_agree_are_written() {
    let both = |agree: bool| {
        move |state: &str, question: &Question| {
            let Question::Choice { criteria, .. } = question;
            if criteria.contains_key(RANKS) {
                return choice(RANKS, 900, "does_not");
            }
            if criteria.contains_key("agree") {
                assert!(
                    state.contains("-LIT->") && state.contains("-DELAYED->"),
                    "both links are shown together: {state}"
                );
                return match agree {
                    true => choice("agree", 900, "conflict"),
                    false => choice("conflict", 800, "agree"),
                };
            }
            if asks_the_way(question) {
                return choice(PICK_FACT, 900, PICK_HAND_UP);
            }
            choice(PICK_LEAVE, 900, PICK_TAKE)
        }
    };
    let i = asking("Who lit the lamp in the Lamp Room?");
    let log = drive_with(i.clone(), &[], both(true), allowed, map(true));
    assert!(model_calls(&log).is_empty(), "{:?}", model_calls(&log));
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome)
    };
    assert_eq!(delivery.claims().len(), 2, "{delivery:?}");

    let log = drive_with(i, &[GOOD], both(false), allowed, map(true));
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(model_calls(&log), [Role::Planner], "the writer weighs them");
    assert!(
        noted(&log)
            .iter()
            .any(|n| n.contains("may not all be true")),
        "{:?}",
        noted(&log)
    );
}

/// At the epic's review: a fact decision System One does not answer is never read as a "no" (S359).
/// The map's links are not taken as the answer, the writer answers, and the step list says System
/// One did not answer, not that it was sure of none.
#[test]
fn a_fact_decision_that_fails_goes_to_the_writer_and_it_is_said() {
    let i = asking("Who lit the lamp in the Lamp Room?");
    let sure = sure_of_the_fact("Keeper");
    let log = drive_with(
        i,
        &[GOOD],
        move |state, question| {
            let Question::Choice { criteria, .. } = question;
            if criteria.contains_key(RANKS) {
                return Decision::Failed {
                    words: "the decision model took too long".into(),
                };
            }
            sure(state, question)
        },
        allowed,
        map(true),
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    let said = noted(&log);
    assert!(
        said.iter().any(|w| w.starts_with(
            "System One did not say which of the map's links answer this, so the answer is written"
        )),
        "{said:?}"
    );
    let reasons: Vec<String> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Record(r) => Some(r.reason.clone()),
            _ => None,
        })
        .collect();
    assert!(
        reasons
            .iter()
            .any(|r| r.starts_with("System One did not answer for 2 of the 2 links")),
        "{reasons:?}"
    );
    assert!(
        !reasons.iter().any(|r| r.contains("was sure of none")),
        "{reasons:?}"
    );
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome)
    };
    assert!(!delivery.caveats().iter().any(|c| c == FROM_THE_MAP));
}

/// S412: a task that asks only why may be answered from the causes the map states; one that also asks
/// to weigh, describe or sum up never is, nor a plain fact.
#[test]
fn a_task_that_asks_only_why_is_told_from_one_that_asks_to_explain() {
    for task in [
        "Why was the opening postponed?",
        "What caused the postponement?",
        "What led to the delay?",
        "What was the reason for the delay?",
    ] {
        assert!(asks_why(task), "{task}");
    }
    for task in [
        "Why was it postponed, and how did the board assess it?",
        "Summarise why the opening was postponed.",
        "Who decided the postponement?",
        "How did the delay happen?",
    ] {
        assert!(!asks_why(task), "{task}");
    }
    assert!(reads_as_a_cause(
        "the failed inspection caused the postponement"
    ));
    assert!(reads_as_a_cause("the strike contributed to the delay"));
    assert!(!reads_as_a_cause("Helen Okafor decided the postponement"));
    assert!(!reads_as_a_cause(
        "the inspection preceded the postponement"
    ));
    // Only the link's reading counts, never the quote shown after it; "led" asks why only as "led
    // to", so "who led" is a plain fact (the review of arc I3).
    assert!(!reads_as_a_cause(
        "Helen Okafor decided the postponement: \"the strike caused it, so she decided\""
    ));
    assert!(reads_as_a_cause(
        "the strike caused the postponement: \"the strike caused it\""
    ));
    for task in [
        "Who led the restoration?",
        "Who led the board when it decided?",
        "Who led the team to the final?",
        "Which general led the army to Paris?",
        "Who first led the team to the final?",
        // A "who" or "which" counts in the sentence of "led", past commas and abbreviations (the
        // fifth review of arc I3).
        "Which general, in 1814, led the army to Paris?",
        "Which Gen. led the army to Paris?",
        "After the fire, who led the team to the final?",
        "In 1814, which general led the army to Paris?",
        // The question word nearest "led" decides, whatever was asked before it (the sixth review).
        "What year was it, and who led the army to Paris?",
        "What did the general who led the army to Paris decide?",
    ] {
        assert!(!asks_why(task), "{task}");
        assert!(!asks_to_explain(task), "{task}");
    }
    for task in [
        "What led up to the delay?",
        "What led the board to postpone?",
        "What were the reasons that led to the delay?",
        // A "which" or "who" asks who only in the clause that holds "led" (the fourth review of arc I3).
        "Which decisions led to the delay?",
        "Which events led up to the delay?",
        "The report, which Helen wrote, is late. What led the board to postpone?",
        // One after a comma opens a clause about something else (the fifth review of arc I3).
        "The report, which Helen wrote, says what led the board to postpone.",
        "The report, which Helen wrote, led the board to postpone: is that so?",
        // The question word nearest "led" decides, whatever was asked before it (the sixth review).
        "Who wrote the memo, and what led the board to postpone?",
        "Which report is the latest and what led the board to postpone?",
        "Who can say what led the board to postpone?",
    ] {
        assert!(asks_why(task), "{task}");
    }
}

/// S412, from the review of arc I3: a "why" fetches the links that state a cause before any other,
/// whatever the order they were shown in or the words they share, so the look-up cap never leaves
/// the cause unfetched; and System One is asked whether each gives a reason, not a plain fact.
#[test]
fn for_a_why_the_links_that_state_a_cause_are_fetched_first() {
    let mut i = asking("Why was the relief boat held by the storm?");
    i.candidates = vec![Candidate::Thing {
        name: "Relief boat".into(),
        links: vec![
            "Storm delayed Relief boat: \"The storm held the relief boat.\"".into(),
            "Gale caused Relief boat: \"The gale kept the boat in port.\"".into(),
        ],
        found: false,
    }];
    i.limits.lookups = 1;
    let map = |name: &str, args: &Value| {
        let (text, shown) = match (name, args["of"][0].as_str()) {
            ("neighbourhood", _) => (
                "  {0} \"Storm\" -DELAYED-> \"Relief boat\": the storm held the boat [1 quote]\n  {1} \"Gale\" -CAUSED-> \"Relief boat\": the gale kept it in port [1 quote]"
                    .to_string(),
                vec![link("n-storm|DELAYED|n-boat"), link("n-gale|CAUSED|n-boat")],
            ),
            ("evidence", Some("E3")) => (
                "  {0} \"Gale\" -CAUSED-> \"Relief boat\": the gale kept it in port [1 quote]:\n  {1} log.md, chars 40–70: \"The gale kept the boat in port.\""
                    .to_string(),
                vec![link("n-gale|CAUSED|n-boat"), quote("span:log.md:40:70")],
            ),
            _ => return Err(format!("{name} was not expected with {args}")),
        };
        Ok(ToolOutput {
            text,
            shown,
            meter: Meter::default(),
        })
    };
    let log = drive_with(i, &[], sure_of_the_fact("-CAUSED->"), allowed, map);
    assert_eq!(
        calls(&log),
        [
            (
                "neighbourhood".to_string(),
                json!({ "node": "Relief boat" })
            ),
            ("evidence".to_string(), json!({ "of": ["E3"] })),
        ],
        "the cause, within the cap of one"
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(model_calls(&log).is_empty(), "{:?}", model_calls(&log));
    let asked_a_reason = effects(&log).into_iter().any(|e| {
        matches!(e, Effect::Decide { question: Question::Choice { instructions, .. }, .. }
            if instructions.contains("give a reason"))
    });
    assert!(asked_a_reason, "System One is asked for a reason");
}

/// S418: each decision a run asks is named by its step, so a trace shows the route, the take and
/// the further look apart, never all as "run".
#[test]
fn a_runs_decisions_are_named_by_their_step() {
    use crate::{
        decision_purpose, further_question, route_question, take_question, triage_question,
    };
    assert_eq!(decision_purpose(&route_question()), "route");
    assert_eq!(decision_purpose(&take_question()), "take");
    assert_eq!(decision_purpose(&further_question()), "further");
    assert_eq!(decision_purpose(&triage_question()), "triage");
}

/// S415: where the map holds no quoted link and the writer writes instead, the gate is asked before
/// that writing, as on every other way from the quick answer to the writer, and never after it.
#[test]
fn with_no_quoted_link_the_gate_comes_before_the_writing() {
    let mut i = asking("Who lit the lamp in the Lamp Room?");
    i.limits.gate = GateMode::Provisional { line: GATE_LINE };
    let log = drive_with(
        i,
        &[GOOD],
        sure_of_the_fact("-LIT->"),
        allowed,
        map_of(false, false),
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    let all = effects(&log);
    let gates: Vec<usize> = all
        .iter()
        .enumerate()
        .filter(|(_, e)| match e {
            Effect::Decide { question, .. } => {
                let Question::Choice { criteria, .. } = question;
                criteria.contains_key(GATE_SHORT)
            }
            _ => false,
        })
        .map(|(at, _)| at)
        .collect();
    let first_writing = all
        .iter()
        .position(|e| matches!(e, Effect::Model { .. }))
        .expect("a writing");
    assert_eq!(gates.len(), 1, "{gates:?}");
    assert!(gates[0] < first_writing);
    assert_eq!(model_calls(&log), [Role::Planner]);
}

/// As [`asking`], the way a run is by default (S457): the chat model writes where there is one.
fn asking_a_writer(task: &str) -> RunInput {
    let mut i = asking(task);
    assert!(Limits::default().links_to_writer, "the default");
    i.limits.links_to_writer = true;
    i
}

/// What the chat model writes from the link that answers.
const LIT: &str =
    r#"{"claims":[{"text":"The keeper lit the lamp, at dusk.","cites":["ev_1"]}],"caveats":[]}"#;

/// S457: with a chat model set up, a plain fact the map answers is written by it, once and with
/// no thinking, from the link System One judged to answer and the passage quoted for it. It is
/// shown nothing else: not the other link, not the material the run started from, no orientation.
#[test]
fn with_a_chat_model_the_links_that_answer_are_all_the_writer_is_shown() {
    let i = asking_a_writer("Who lit the lamp in the Lamp Room?");
    let log = drive_with(i, &[LIT], sure_of_the_fact("-LIT->"), allowed, map(true));
    assert!(delivered(&log), "{:?}", log.outcome);
    let written: Vec<(&ModelPurpose, &String)> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Model {
                purpose, prompt, ..
            } => Some((purpose, prompt)),
            _ => None,
        })
        .collect();
    assert_eq!(written.len(), 1, "the chat model is asked once");
    let (purpose, prompt) = written[0];
    assert_eq!(*purpose, ModelPurpose::WriteShort, "with no thinking");
    assert!(
        prompt.contains(
            "The links of the map that answer the task, each followed by the passages quoted for it"
        ) && prompt.contains("\"Keeper\" -LIT-> ")
            && prompt.contains("log.md, chars 40–70: \"The keeper lit the lamp at dusk.\""),
        "{prompt}"
    );
    assert!(
        !prompt.contains("Storm")
            && !prompt.contains("What the tools showed")
            && !prompt.contains("Lookups you may name")
            && !prompt.contains("Material, each with its handle"),
        "nothing else of the folder: {prompt}"
    );
    assert!(prompt.contains("Your plan: The links of the map below answer the task"));
    let Some(Outcome::Delivered {
        delivery,
        verification,
        ..
    }) = &log.outcome
    else {
        panic!("{:?}", log.outcome)
    };
    let Delivery::Answer { claims, caveats } = delivery else {
        panic!("{delivery:?}")
    };
    assert!(verification.verified, "{verification:?}");
    assert_eq!(claims[0].text, "The keeper lit the lamp, at dusk.");
    assert!(!caveats.iter().any(|c| c == FROM_THE_MAP), "{caveats:?}");
    assert!(
        noted(&log).iter().any(|w| w.starts_with(
            "Written from the 1 link of the map that System One judged to answer this"
        )),
        "{:?}",
        noted(&log)
    );
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// S457: with no chat model, code writes the fact from the links as before; and a chat model that
/// does not answer when asked to write leaves code to write it, and the answer says so.
#[test]
fn with_no_chat_model_or_one_that_does_not_write_code_writes_the_links() {
    let mut none = asking_a_writer("Who lit the lamp in the Lamp Room?");
    none.limits.no_chat_model = true;
    let log = drive_with(none, &[], sure_of_the_fact("-LIT->"), allowed, map(true));
    assert!(delivered(&log), "{:?}", log.outcome);
    assert!(model_calls(&log).is_empty());
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome)
    };
    assert_eq!(delivery.claims()[0].text, "Keeper lit Lamp Room.");

    let away = asking_a_writer("Who lit the lamp in the Lamp Room?");
    let log = drive_with(
        away,
        &[AWAY],
        sure_of_the_fact("-LIT->"),
        allowed,
        map(true),
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    assert_eq!(model_calls(&log), [Role::Planner], "asked once, to write");
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome)
    };
    let Delivery::Answer { claims, caveats } = delivery else {
        panic!("{delivery:?}")
    };
    assert_eq!(claims[0].text, "Keeper lit Lamp Room.");
    assert!(
        caveats.iter().any(|c| c
            == "The chat model did not write an answer (The model host stopped answering), so code wrote it from the map's links."),
        "{caveats:?}"
    );
    assert!(caveats.iter().any(|c| c == FROM_THE_MAP));
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

/// Arc N2's review: what was written from the map's links and cites nothing it was shown is
/// repaired from those links alone, with no tool offered, since nothing a tool found would reach
/// it; and a repair the chat model does not answer leaves code to write the links, as a first
/// writing it does not answer does.
#[test]
fn a_repair_of_what_was_written_from_the_links_calls_no_tool_and_falls_back_to_code() {
    const ASTRAY: &str = r#"{"claims":[{"text":"The keeper lit the lamp, at dusk.","cites":["ev_9"]}],"caveats":[]}"#;
    let i = asking_a_writer("Who lit the lamp in the Lamp Room?");
    let log = drive_with(
        i,
        &[ASTRAY, AWAY],
        sure_of_the_fact("-LIT->"),
        allowed,
        map(true),
    );
    assert!(delivered(&log), "{:?}", log.outcome);
    let written: Vec<(&ModelPurpose, &String)> = effects(&log)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Model {
                purpose, prompt, ..
            } => Some((purpose, prompt)),
            _ => None,
        })
        .collect();
    assert_eq!(written.len(), 2, "the writing, then its repair");
    assert_eq!(*written[1].0, ModelPurpose::Repair);
    assert!(
        !written[1].1.contains("Tools you may call")
            && written[1]
                .1
                .contains("The links of the map that answer the task"),
        "{}",
        written[1].1
    );
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome)
    };
    let Delivery::Answer { claims, caveats } = delivery else {
        panic!("{delivery:?}")
    };
    assert_eq!(claims[0].text, "Keeper lit Lamp Room.");
    assert!(
        caveats
            .iter()
            .any(|c| c.starts_with("The chat model did not write an answer (")),
        "{caveats:?}"
    );
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}
