//! Story S099: at most one cited lesson a run (the Backlog's E15). The review's answer is checked with no
//! model, and a project's lessons live in its own file. Story S100: a lesson learned beside untrusted
//! text is quarantined, and no run reads it until the person keeps it.

use super::*;
use cc_store::testing::temp_project;
use serde_json::{Value, json};

/// A run of four steps: a plan, a lookup that found the person, one that found nothing, and the check.
fn trail() -> Trail {
    let step = |id: &str, words: &str, why: &str, lookup: Option<Lookup>| Step {
        id: id.into(),
        words: words.into(),
        why: why.into(),
        lookup,
    };
    let lookup = |args: &str, showed: usize, cited: usize| {
        Some(Lookup {
            tool: "resolve".into(),
            args: args.into(),
            ran: true,
            showed,
            cited,
        })
    };
    Trail {
        run: "ask-1".into(),
        outcome: "w5".into(),
        question: "Who decided the opening date?".into(),
        went: "delivered and verified, with 2 claims that stood".into(),
        steps: vec![
            step(
                "w1",
                "Planning (step 2)",
                "Find who decided the opening date.",
                None,
            ),
            step(
                "w2",
                "Looking into it (step 3)",
                "find her",
                lookup(r#"{"name":"Helen Okafor"}"#, 2, 1),
            ),
            step(
                "w3",
                "Looking into it (step 3)",
                "find him",
                lookup(r#"{"name":"Tomas Brandt"}"#, 0, 0),
            ),
            step(
                "w4",
                "Checking every source (step 5)",
                "no reason given",
                None,
            ),
        ],
        beside: Vec::new(),
    }
}

fn lesson(cue: &str, rule: &str, evidence: &[&str]) -> Value {
    json!({"entry": "lesson", "cue": cue, "lesson": rule, "evidence": evidence, "confidence": "medium"})
}

fn why(v: Verdict) -> String {
    match v {
        Verdict::Refused(why) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

const CUE: &str = "a question about who decided something";
const RULE: &str =
    "look the person up in the map before reading, because the link carries the decision";

#[test]
fn none_is_the_default_and_keeps_nothing() {
    let t = trail();
    assert_eq!(
        judge(&json!({"entry": "none"}), &t, &[], &[]),
        Verdict::None
    );
    // A lesson's fields beside `none` are not a lesson.
    assert_eq!(
        judge(
            &json!({"entry": "none", "cue": CUE, "lesson": RULE, "evidence": ["w2"]}),
            &t,
            &[],
            &[]
        ),
        Verdict::None
    );
    for reply in [
        json!({}),
        json!({"entry": "maybe"}),
        json!("none"),
        json!(null),
    ] {
        assert_eq!(
            why(judge(&reply, &t, &[], &[])),
            "the review did not answer in its form",
            "{reply}"
        );
    }
    assert_eq!(
        schema()["properties"]["entry"]["enum"],
        json!(["none", "lesson"])
    );
    assert!(REVIEW.contains("answer `none`, the default"), "{REVIEW}");
}

#[test]
fn a_lesson_citing_no_step_is_refused() {
    let t = trail();
    for evidence in [json!([]), json!(["", "  "]), Value::Null] {
        let mut reply = lesson(CUE, RULE, &[]);
        reply["evidence"] = evidence;
        assert_eq!(
            why(judge(&reply, &t, &[], &[])),
            "it cites no step; a lesson that cites no step is not kept"
        );
    }
}

#[test]
fn a_lesson_citing_a_step_the_run_did_not_take_is_refused() {
    let t = trail();
    assert_eq!(
        why(judge(
            &lesson(CUE, RULE, &["w2", "w99", "S3"]),
            &t,
            &[],
            &[]
        )),
        "it cites w99, S3, which this run did not take"
    );
    // A step of another run is not one this run took, whatever its number.
    let mut other = trail();
    other.steps.retain(|s| s.id != "w2");
    assert_eq!(
        why(judge(&lesson(CUE, RULE, &["w2"]), &other, &[], &[])),
        "it cites w2, which this run did not take"
    );
}

#[test]
fn a_name_no_cited_step_shows_is_refused() {
    let t = trail();
    // A name no step shows at all.
    assert_eq!(
        why(judge(
            &lesson(
                CUE,
                "start from Northwind Holdings, which moved the date",
                &["w2"]
            ),
            &t,
            &[],
            &[]
        )),
        r#"it uses "Northwind Holdings", "Northwind", "Holdings", which no cited step shows"#
    );
    // A single name, and a quoted phrase.
    assert_eq!(
        why(judge(
            &lesson(CUE, "ask about Brandt first, then \"the lens\"", &["w2"]),
            &t,
            &[],
            &[]
        )),
        r#"it uses "the lens", "Brandt", which no cited step shows"#
    );
    // A name another step shows, which the lesson does not cite, is not shown to it.
    let named = "look up Tomas Brandt before reading, because the map may not hold him";
    assert_eq!(
        why(judge(&lesson(CUE, named, &["w2"]), &t, &[], &[])),
        r#"it uses "Tomas Brandt", "Tomas", "Brandt", which no cited step shows"#
    );
    // Cited, the step shows it, and the lesson is kept with the steps behind it.
    match judge(&lesson(CUE, named, &["w3", "W1", "w3"]), &t, &[], &[]) {
        Verdict::Kept(l) => {
            assert_eq!(l.evidence, vec!["w3".to_string(), "w1".to_string()]);
            assert_eq!(l.run, "ask-1");
            assert_eq!(l.confidence, Confidence::Medium);
            assert_eq!(l.id, lesson_id(CUE, named));
        }
        other => panic!("{other:?}"),
    }
    // The cue is checked as the rule is.
    assert_eq!(
        why(judge(
            &lesson("a question about Helen Okafor", RULE, &["w3"]),
            &t,
            &[],
            &[]
        )),
        r#"it uses "Helen Okafor", "Helen", "Okafor", which no cited step shows"#
    );
    // The product's own words are no one's name.
    assert!(matches!(
        judge(
            &lesson(
                CUE,
                "read what System One chose before the Wiki, because I plan from it",
                &["w1"]
            ),
            &t,
            &[],
            &[]
        ),
        Verdict::Kept(_)
    ));
}

#[test]
fn a_name_that_opens_a_sentence_is_refused_as_any_other() {
    let t = trail();
    // The plan's step shows no one's name. A rule that opens with its subject, as a model's does.
    for (rule, name) in [
        (
            "Brandt signs off every date, so resolve him first",
            "Brandt",
        ),
        // A name the run nowhere shows, in lower case or with a capital.
        (
            "Northwind moved the date, so start from the dates",
            "Northwind",
        ),
        // Past a break inside the rule.
        (
            "start from the plan; Northwind holds the dates",
            "Northwind",
        ),
        ("start from the plan: Okafor holds the dates", "Okafor"),
        // Initials, and a capital past the word's first letter, are no sentence's doing.
        ("NDA questions come first, so find the date", "NDA"),
        ("McAllister signs, so find the date first", "McAllister"),
    ] {
        assert_eq!(
            why(judge(&lesson(CUE, rule, &["w1"]), &t, &[], &[])),
            format!(r#"it uses "{name}", which no cited step shows"#),
            "{rule}"
        );
    }
    // The cue is checked as the rule is.
    assert_eq!(
        why(judge(
            &lesson("Okafor questions", RULE, &["w1"]),
            &t,
            &[],
            &[]
        )),
        r#"it uses "Okafor", which no cited step shows"#
    );
    // A run of names that opens the rule is named whole.
    assert_eq!(
        why(judge(
            &lesson(CUE, "Tomas Brandt signs, so find him first", &["w1"]),
            &t,
            &[],
            &[]
        )),
        r#"it uses "Tomas Brandt", "Tomas", "Brandt", which no cited step shows"#
    );
    // Cited, the step shows the name, wherever in the sentence it stands.
    assert!(matches!(
        judge(
            &lesson(
                "Brandt questions",
                "Brandt was not in the map, so read before looking him up",
                &["w3"]
            ),
            &t,
            &[],
            &[]
        ),
        Verdict::Kept(_)
    ));
}

#[test]
fn a_word_that_opens_a_sentence_is_no_name_when_it_is_written_in_lower_case() {
    let t = trail();
    // The run writes "find" in lower case (w2's reason), and with a capital only where it opens the
    // plan's reason; the rule writes "the". Neither is shown by the step cited, and neither needs to be.
    match judge(
        &lesson(
            "The kind of question that asks who decided",
            "Find the person in the map first, because the link carries the decision",
            &["w4"],
        ),
        &t,
        &[],
        &[],
    ) {
        Verdict::Kept(l) => assert_eq!(l.cue, "The kind of question that asks who decided"),
        other => panic!("{other:?}"),
    }
    // The lesson's own lower case is enough.
    assert!(matches!(
        judge(
            &lesson(
                CUE,
                "Start from the map, then start reading, because the link carries the decision",
                &["w4"]
            ),
            &t,
            &[],
            &[]
        ),
        Verdict::Kept(_)
    ));
    // A word nothing writes in lower case cannot be told from a name, and is refused as one: a cue
    // and a rule open in lower case, as the reviewer is told.
    assert_eq!(
        why(judge(
            &lesson(
                CUE,
                "Prefer the map, because the link carries the decision",
                &["w4"]
            ),
            &t,
            &[],
            &[]
        )),
        r#"it uses "Prefer", which no cited step shows"#
    );
    assert!(REVIEW.contains("opening in lower case"), "{REVIEW}");
    // Written in lower case by one step's reason and with a capital by another's lookup, it is a name.
    let mut both = trail();
    both.steps[3].why = "check what brandt signed".into();
    assert_eq!(
        why(judge(
            &lesson(
                CUE,
                "Brandt signs off every date, so resolve him first",
                &["w1"]
            ),
            &both,
            &[],
            &[]
        )),
        r#"it uses "Brandt", which no cited step shows"#
    );
    // A person, or a search, may write a name without its capital: the question and a lookup's
    // arguments make no word an ordinary one.
    let mut searched = trail();
    searched.question = "what did northwind decide?".into();
    searched.steps[2].lookup.as_mut().expect("lookup").args =
        r#"{"query":"northwind dates"}"#.into();
    assert_eq!(
        why(judge(
            &lesson(
                CUE,
                "Northwind moved the date, so start from the dates",
                &["w1"]
            ),
            &searched,
            &[],
            &[]
        )),
        r#"it uses "Northwind", which no cited step shows"#
    );
    // So is a word the question or a step's reason writes with a capital past its sentence's first,
    // though a step writes it in lower case.
    for (question, reason) in [
        ("What did Rose decide?", "no reason given"),
        ("Who decided the opening date?", "Check what Rose signed"),
    ] {
        let mut named = trail();
        named.question = question.into();
        named.steps[2].why = reason.into();
        named.steps[3].why = "what rose from the minutes".into();
        assert_eq!(
            why(judge(
                &lesson(CUE, "Rose decides, so find her first", &["w1"]),
                &named,
                &[],
                &[]
            )),
            r#"it uses "Rose", which no cited step shows"#,
            "{question} {reason}"
        );
    }
    // The names of the steps are the product's own: "Planning" is no one's name.
    assert!(matches!(
        judge(
            &lesson(
                CUE,
                "Planning the lookups first saves a round; planning comes before reading",
                &["w2"]
            ),
            &t,
            &[],
            &[]
        ),
        Verdict::Kept(_)
    ));
}

#[test]
fn a_name_is_shown_only_whole() {
    let t = trail();
    // "Planning" holds "ann", and every lookup's line holds "ed": neither shows a name.
    assert_eq!(
        why(judge(
            &lesson(CUE, "ask Ann first, because she plans the dates", &["w1"]),
            &t,
            &[],
            &[]
        )),
        r#"it uses "Ann", which no cited step shows"#
    );
    assert_eq!(
        why(judge(
            &lesson(CUE, "ask Ed first, because he signs", &["w2"]),
            &t,
            &[],
            &[]
        )),
        r#"it uses "Ed", which no cited step shows"#
    );
    // Part of a name is not the name, and two names' words are not a third's.
    assert_eq!(
        why(judge(
            &lesson(CUE, "ask Oka first, then \"ind hi\"", &["w2", "w3"]),
            &t,
            &[],
            &[]
        )),
        r#"it uses "ind hi", "Oka", which no cited step shows"#
    );
    assert_eq!(
        why(judge(
            &lesson(CUE, "look up Helen Brandt before reading", &["w2", "w3"]),
            &t,
            &[],
            &[]
        )),
        r#"it uses "Helen Brandt", which no cited step shows"#
    );
    // Whole, it is shown: whatever its case, with its possessive, or as a quoted phrase.
    assert!(matches!(
        judge(
            &lesson(
                CUE,
                "follow Okafor's link after \"find her\", as HELEN OKAFOR was found by name",
                &["w2"]
            ),
            &t,
            &[],
            &[]
        ),
        Verdict::Kept(_)
    ));
}

#[test]
fn a_number_no_cited_step_shows_is_refused() {
    let t = trail();
    assert_eq!(
        why(judge(
            &lesson(
                CUE,
                "there were 14 changes of date, so walk the dates first",
                &["w2"]
            ),
            &t,
            &[],
            &[]
        )),
        r#"it uses "14", which no cited step shows"#
    );
    // Part of a number a step shows is not that number.
    assert_eq!(
        why(judge(
            &lesson(
                CUE,
                "expect 1,200 passages, so search before reading",
                &["w2"]
            ),
            &t,
            &[],
            &[]
        )),
        r#"it uses "1,200", which no cited step shows"#
    );
    // What the cited step counted is shown.
    assert!(matches!(
        judge(
            &lesson(
                CUE,
                "a lookup of the person shows 2 things, so look the person up first",
                &["w2"]
            ),
            &t,
            &[],
            &[]
        ),
        Verdict::Kept(_)
    ));
    // A step's id is its row's, and no number the step shows; a lesson may write the ids it cites.
    let mut numbered = trail();
    numbered.steps[1].id = "w14".into();
    assert_eq!(
        why(judge(
            &lesson(
                CUE,
                "there were 14 changes of date, so walk the dates first",
                &["w14"]
            ),
            &numbered,
            &[],
            &[]
        )),
        r#"it uses "14", which no cited step shows"#
    );
    assert!(matches!(
        judge(
            &lesson(
                CUE,
                "look the person up first, as W14 did (w14), because the link carries the decision",
                &["w14"]
            ),
            &numbered,
            &[],
            &[]
        ),
        Verdict::Kept(_)
    ));
    assert_eq!(
        why(judge(
            &lesson(CUE, "look the person up first, as w77 did", &["w14"]),
            &numbered,
            &[],
            &[]
        )),
        r#"it uses "77", which no cited step shows"#
    );
    assert_eq!(
        numbers_in("In 2026, 1,200 of 3.5m and 7."),
        ["2026", "1,200", "3.5", "7"]
    );
}

#[test]
fn a_lesson_needs_a_cue_and_a_rule_and_stays_short() {
    let t = trail();
    for reply in [
        lesson("", RULE, &["w2"]),
        lesson(CUE, "  ", &["w2"]),
        json!({"entry": "lesson", "evidence": ["w2"]}),
    ] {
        assert_eq!(
            why(judge(&reply, &t, &[], &[])),
            "a lesson needs a cue and a rule"
        );
    }
    let long = "look it up first ".repeat(30);
    assert_eq!(
        why(judge(&lesson(CUE, &long, &["w2"]), &t, &[], &[])),
        "a lesson is a rule and one clause of why; this one is longer"
    );
    // With no confidence given, it is low.
    let mut reply = lesson(CUE, RULE, &["w2"]);
    reply.as_object_mut().expect("object").remove("confidence");
    match judge(&reply, &t, &[], &[]) {
        Verdict::Kept(l) => assert_eq!(l.confidence, Confidence::Low),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_same_lesson_twice_and_a_second_for_its_run_are_refused() {
    let t = trail();
    let Verdict::Kept(first) = judge(&lesson(CUE, RULE, &["w2"]), &t, &[], &[]) else {
        panic!("kept");
    };
    // Another lesson from the same run: a run writes at most one, kept or waiting.
    let another = lesson(
        CUE,
        "plan the lookups before reading, because it saves a round",
        &["w1"],
    );
    for (kept, waiting) in [(vec![first.clone()], vec![]), (vec![], vec![first.clone()])] {
        assert_eq!(
            why(judge(&another, &t, &kept, &waiting)),
            "this run already has its lesson; a run writes at most one"
        );
    }
    // A run is known by the row it ended in: a run's id is the second it started, and another run
    // recorded under the same id has a lesson of its own.
    let mut same_second = trail();
    same_second.outcome = "w9".into();
    match judge(&another, &same_second, std::slice::from_ref(&first), &[]) {
        Verdict::Kept(l) => assert_eq!((l.run.as_str(), l.outcome.as_str()), ("ask-1", "w9")),
        other => panic!("{other:?}"),
    }
    // The same cue and rule from a later run.
    let mut later = trail();
    later.run = "ask-2".into();
    later.outcome = "w12".into();
    assert_eq!(
        why(judge(
            &lesson(CUE, RULE, &["w2"]),
            &later,
            std::slice::from_ref(&first),
            &[]
        )),
        "that lesson is already kept"
    );
    assert!(matches!(
        judge(&another, &later, &[first], &[]),
        Verdict::Kept(_)
    ));
}

#[test]
fn past_the_cap_a_lesson_waits_and_nothing_is_cut() {
    let t = trail();
    let filler = |i: usize| Lesson {
        id: format!("{i:012}"),
        cue: "a kind of question".into(),
        lesson: "y".repeat(180),
        evidence: vec!["w1".into()],
        confidence: Confidence::Low,
        run: format!("ask-old-{i}"),
        outcome: format!("w{}", 100 + i),
        beside: Vec::new(),
        quarantined: false,
        unrecorded: false,
    };
    let full: Vec<Lesson> = (0..10).map(filler).collect();
    let before = used(&full);
    assert!(before <= LESSONS_CAP, "{before}");
    match judge(&lesson(CUE, RULE, &["w2"]), &t, &full, &[]) {
        Verdict::Waiting { lesson, wanted } => {
            assert!(wanted > LESSONS_CAP, "{wanted}");
            assert_eq!(wanted, before + 1 + lesson.line().chars().count());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(used(&full), before, "the kept lessons are untouched");
    // With room, the same lesson is kept.
    assert!(matches!(
        judge(&lesson(CUE, RULE, &["w2"]), &t, &full[..2], &[]),
        Verdict::Kept(_)
    ));
    assert_eq!(usage_words(1_474), "67 %: 1,474 of 2,200 characters");
    assert_eq!(usage_words(0), "0 %: 0 of 2,200 characters");
}

#[test]
fn the_review_is_asked_with_the_steps_by_id_and_the_lessons_kept() {
    let t = trail();
    let asked = prompt(&t, &[]);
    for words in [
        "The question: \"Who decided the opening date?\"\n",
        "How it went: delivered and verified, with 2 claims that stood\n",
        "\nw1 Planning (step 2). Why: Find who decided the opening date\n",
        "\nw2 Looking into it (step 3): resolve {\"name\":\"Helen Okafor\"} showed 2 things, 1 of them cited by a claim that stood. Why: find her\n",
        "\nw3 Looking into it (step 3): resolve {\"name\":\"Tomas Brandt\"} ran and showed nothing. Why: find him\n",
        "Lessons already kept for this project (0 %: 0 of 2,200 characters):\n(none yet)\n",
    ] {
        assert!(asked.contains(words), "missing {words:?} in:\n{asked}");
    }
    assert!(
        asked.ends_with("Answer none unless these steps show a rule worth keeping for the next question asked of this project."),
        "{asked}"
    );
    let Verdict::Kept(kept) = judge(&lesson(CUE, RULE, &["w2"]), &t, &[], &[]) else {
        panic!("kept");
    };
    let again = prompt(&t, std::slice::from_ref(&kept));
    assert!(
        again.contains(&format!("characters):\n- When {CUE}: {RULE}\n")),
        "{again}"
    );
    // A lookup that did not run says so.
    let mut failed = t.steps[1].clone();
    failed.lookup.as_mut().expect("lookup").ran = false;
    assert_eq!(
        failed.line(),
        "w2 Looking into it (step 3): resolve {\"name\":\"Helen Okafor\"} did not run. Why: find her"
    );
    // The form a lesson is said in.
    assert_eq!(
        kept.words(),
        format!("{CUE} · {RULE} · w2 of ask-1 · medium")
    );
}

#[test]
fn a_projects_lessons_are_kept_in_its_own_file_one_a_run() {
    let (_t, store) = temp_project("learning").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    assert_eq!(lessons.kept().expect("kept"), vec![]);
    let t = trail();
    let Verdict::Kept(first) = judge(&lesson(CUE, RULE, &["w2", "w1"]), &t, &[], &[]) else {
        panic!("kept");
    };
    lessons.add(&first, false).expect("added");
    assert_eq!(lessons.kept().expect("kept"), vec![first.clone()]);
    assert_eq!(
        lessons.of_run("ask-1").expect("of run"),
        vec![first.clone()]
    );
    assert_eq!(lessons.of_run("ask-2").expect("of run"), vec![]);
    assert!(lessons.holds(&first.id).expect("holds"));

    // The table holds at most one lesson for a run, known by the row it ended in, and never the same
    // lesson twice.
    let mut second = first.clone();
    second.id = lesson_id(CUE, "another rule");
    second.lesson = "another rule".into();
    assert!(matches!(
        lessons.add(&second, false),
        Err(LearningError::Store(cc_store::StoreError::Refused(_)))
    ));
    let mut same = first.clone();
    same.run = "ask-2".into();
    same.outcome = "w12".into();
    assert!(matches!(
        lessons.add(&same, false),
        Err(LearningError::Store(cc_store::StoreError::Refused(_)))
    ));
    // Nor one that cites no step.
    let mut uncited = second.clone();
    uncited.run = "ask-3".into();
    uncited.outcome = "w20".into();
    uncited.evidence.clear();
    assert!(matches!(
        lessons.add(&uncited, false),
        Err(LearningError::Store(cc_store::StoreError::Refused(_)))
    ));

    // One past the cap waits apart from the kept.
    second.run = "ask-4".into();
    second.outcome = "w30".into();
    lessons.add(&second, true).expect("waiting");
    assert_eq!(lessons.kept().expect("kept"), vec![first.clone()]);
    assert_eq!(lessons.waiting().expect("waiting"), vec![second]);

    // Two runs that started in the same second share an id, and each has its lesson.
    let mut shared = first.clone();
    shared.id = lesson_id(CUE, "a third rule");
    shared.lesson = "a third rule".into();
    shared.outcome = "w40".into();
    lessons
        .add(&shared, false)
        .expect("the second run's lesson");
    assert_eq!(
        lessons.of_run("ask-1").expect("of run"),
        vec![first, shared]
    );

    // Another connection's `Lessons` over the same file runs no step twice.
    Lessons::new(&store).expect("again");
}

/// A run that read only the person's own words, and the same run with untrusted text in its context.
fn beside(kinds: &[Untrusted]) -> Trail {
    let mut t = trail();
    t.beside = beside_of(kinds.iter().copied());
    t
}

/// S100: a lesson whose run had a project document, a web page or a tool's output in its context is
/// quarantined, whichever it was; one whose run read only the person's own words is not.
#[test]
fn a_lesson_learned_beside_untrusted_text_is_quarantined_and_one_from_the_persons_words_is_not() {
    let reply = lesson(CUE, RULE, &["w2"]);
    let Verdict::Kept(own) = judge(&reply, &beside(&[]), &[], &[]) else {
        panic!("kept");
    };
    assert!(!own.quarantined);
    assert_eq!(own.beside, vec![]);
    assert_eq!(own.source_words(), "drawn only from your own words");

    for kind in Untrusted::ALL {
        let Verdict::Kept(l) = judge(&reply, &beside(&[kind]), &[], &[]) else {
            panic!("kept");
        };
        assert!(l.quarantined, "{kind:?}");
        assert_eq!(l.beside, vec![kind]);
        assert_eq!(
            l.source_words(),
            format!("learned with {} in view", kind.words())
        );
    }
    // Each kind once, in a fixed order, however the run met them.
    let Verdict::Kept(all) = judge(
        &reply,
        &beside(&[
            Untrusted::Tool,
            Untrusted::Document,
            Untrusted::Web,
            Untrusted::Tool,
        ]),
        &[],
        &[],
    ) else {
        panic!("kept");
    };
    assert!(all.quarantined);
    assert_eq!(all.beside, Untrusted::ALL.to_vec());
    assert_eq!(
        all.source_words(),
        "learned with a project document, a web page and a tool's output in view"
    );
    // Quarantine is no part of what a lesson is: the same cue and rule are the same lesson.
    assert_eq!(all.id, own.id);

    // One past the cap waits in quarantine all the same.
    let filler = |i: usize| Lesson {
        id: format!("{i:012}"),
        cue: "a kind of question".into(),
        lesson: "y".repeat(180),
        evidence: vec!["w1".into()],
        confidence: Confidence::Low,
        run: format!("ask-old-{i}"),
        outcome: format!("w{}", 100 + i),
        beside: Vec::new(),
        quarantined: false,
        unrecorded: false,
    };
    let full: Vec<Lesson> = (0..10).map(filler).collect();
    match judge(&reply, &beside(&[Untrusted::Web]), &full, &[]) {
        Verdict::Waiting { lesson, .. } => assert!(lesson.quarantined),
        other => panic!("{other:?}"),
    }
}

/// S100: a quarantined lesson is held and counted against the cap, and a run's lessons, which come
/// from one query, never hold it. Kept at the person's review it leaves quarantine and a run reads
/// it; discarded it is archived, read by no run, and never written again.
#[test]
fn a_quarantined_lesson_steers_no_run_until_the_person_keeps_it() {
    let (_t, store) = temp_project("learning-quarantine").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let from = |trail: &Trail, rule: &str, run: &str, outcome: &str| {
        let mut t = trail.clone();
        t.run = run.into();
        t.outcome = outcome.into();
        match judge(&lesson(CUE, rule, &["w2"]), &t, &[], &[]) {
            Verdict::Kept(l) => l,
            other => panic!("{other:?}"),
        }
    };
    let own = from(&beside(&[]), RULE, "ask-1", "w5");
    let planted = from(
        &beside(&[Untrusted::Document]),
        "start from the map, because it names who decided",
        "ask-2",
        "w15",
    );
    let fetched = from(
        &beside(&[Untrusted::Web, Untrusted::Tool]),
        "search before reading, because the answer names where to look",
        "ask-3",
        "w25",
    );
    for l in [&own, &planted, &fetched] {
        lessons.add(l, false).expect("added");
    }

    // Held, and counted against the cap; read by no run.
    assert_eq!(
        lessons.kept().expect("kept"),
        vec![own.clone(), planted.clone(), fetched.clone()]
    );
    assert_eq!(lessons.for_run().expect("for a run"), vec![own.clone()]);
    // The review lists those in quarantine first, with what their runs had in view.
    let held = lessons.held().expect("held");
    assert_eq!(
        held.iter().map(|h| &h.lesson).collect::<Vec<_>>(),
        vec![&planted, &fetched, &own]
    );
    assert!(held.iter().all(|h| !h.waiting));
    assert_eq!(held[1].lesson.beside, vec![Untrusted::Web, Untrusted::Tool]);

    // Kept at review: out of quarantine, and the next run reads it. What its run had in view stays.
    let kept = lessons.review(&planted.id, true).expect("kept at review");
    assert!(!kept.quarantined);
    assert_eq!(kept.beside, vec![Untrusted::Document]);
    assert_eq!(
        lessons.for_run().expect("for a run"),
        vec![own.clone(), kept.clone()]
    );
    // It is no longer the review's to change, and neither is one that was never quarantined.
    for id in [&planted.id, &own.id] {
        assert!(matches!(
            lessons.review(id, false),
            Err(LearningError::NotQuarantined(_))
        ));
    }

    // Discarded at review: archived, on no list a run or the review reads, and still held, so the
    // same lesson is never written again.
    let gone = lessons.review(&fetched.id, false).expect("discarded");
    assert!(gone.quarantined);
    assert_eq!(lessons.archived().expect("archived"), vec![gone.clone()]);
    assert_eq!(
        lessons.for_run().expect("for a run"),
        vec![own.clone(), kept.clone()]
    );
    assert_eq!(
        lessons.kept().expect("kept"),
        vec![own.clone(), kept.clone()]
    );
    assert_eq!(lessons.held().expect("held").len(), 2);
    assert!(lessons.holds(&fetched.id).expect("holds"));
    let mut later = beside(&[]);
    later.run = "ask-9".into();
    later.outcome = "w90".into();
    assert_eq!(
        why(judge(
            &lesson(CUE, &fetched.lesson, &["w2"]),
            &later,
            &lessons.kept().expect("kept"),
            &lessons.archived().expect("archived"),
        )),
        "the project already holds that lesson, waiting or discarded at review"
    );
    for id in [fetched.id.as_str(), "000000000000"] {
        assert!(matches!(
            lessons.review(id, true),
            Err(LearningError::NoSuchLesson(_))
        ));
    }

    // One waiting past the cap is no run's either, in quarantine or out of it.
    let waiting = from(
        &beside(&[]),
        "read the summary first, because it names the files",
        "ask-4",
        "w35",
    );
    lessons.add(&waiting, true).expect("waiting");
    assert_eq!(lessons.for_run().expect("for a run"), vec![own, kept]);
    assert!(lessons.held().expect("held").iter().any(|h| h.waiting));
}

/// S100: a lesson's row written with nothing said of its run's context, as one written before
/// quarantine was kept, is held in quarantine: nothing shows it was drawn from the person's words.
#[test]
fn a_lesson_with_no_record_of_its_runs_context_is_quarantined() {
    let (_t, store) = temp_project("learning-unrecorded").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    store
        .db()
        .exec(
            "INSERT INTO lesson (id, cue, lesson, evidence, confidence, run, outcome)
             VALUES ('0123456789ab', 'a kind of question', 'a rule, because of why', '[\"w1\"]',
                     'low', 'ask-0', 'w3')",
            &[],
        )
        .expect("written");
    assert_eq!(lessons.for_run().expect("for a run"), vec![]);
    let held = lessons.held().expect("held");
    assert_eq!(held.len(), 1);
    assert!(held[0].lesson.quarantined);
    assert_eq!(held[0].lesson.beside, vec![]);
    assert!(held[0].lesson.unrecorded);
    assert_eq!(
        held[0].lesson.source_words(),
        "what its run had in view was not kept"
    );

    // Kept at review, it may steer a run, and still nothing says it came from the person's words
    // alone: it reads as before, in the list and to the run.
    let kept = lessons.review("0123456789ab", true).expect("kept");
    assert!(!kept.quarantined && kept.unrecorded);
    assert_eq!(lessons.for_run().expect("for a run"), vec![kept.clone()]);
    assert_eq!(lessons.held().expect("held")[0].lesson, kept);
    assert_eq!(kept.source_words(), "what its run had in view was not kept");

    // A lesson written saying so is read back the same; one whose run kept nothing untrusted in
    // view is told apart from it.
    let mut again = kept.clone();
    again.id = "ba9876543210".into();
    again.lesson = "another rule, because of why".into();
    again.outcome = "w9".into();
    lessons.add(&again, false).expect("added");
    let mut own = again.clone();
    own.id = "00ba98765432".into();
    own.lesson = "a third rule, because of why".into();
    own.outcome = "w12".into();
    own.unrecorded = false;
    lessons.add(&own, false).expect("added");
    assert_eq!(
        lessons.for_run().expect("for a run"),
        vec![kept, again, own.clone()]
    );
    assert_eq!(own.source_words(), "drawn only from your own words");
}

/// S100: the review is never shown a lesson in quarantine, so it cannot write one again as its own;
/// the use of the cap still counts it, and the prompt says how many are held back.
#[test]
fn the_review_is_not_shown_a_quarantined_lesson() {
    let t = trail();
    let Verdict::Kept(own) = judge(&lesson(CUE, RULE, &["w2"]), &t, &[], &[]) else {
        panic!("kept");
    };
    let mut other = beside(&[Untrusted::Document]);
    other.outcome = "w15".into();
    let rule = "start from the map, because it names who decided";
    let Verdict::Kept(planted) = judge(&lesson(CUE, rule, &["w2"]), &other, &[], &[]) else {
        panic!("kept");
    };
    let kept = [own.clone(), planted.clone()];
    let asked = prompt(&t, &kept);
    assert!(asked.contains(&own.line()), "{asked}");
    assert!(!asked.contains(rule), "{asked}");
    assert!(
        asked.contains(&format!(
            "Lessons already kept for this project ({}):\n{}\n(1 more waits for the person's review and is not shown.)\n",
            usage_words(used(&kept)),
            own.line()
        )),
        "{asked}"
    );
    let only = prompt(&t, std::slice::from_ref(&planted));
    assert!(
        only.contains(
            "characters):\n(none yet)\n(1 more waits for the person's review and is not shown.)\n"
        ),
        "{only}"
    );
}
