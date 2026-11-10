//! Story S099: at most one cited lesson a run (E15-Learning.md). The review's answer is checked with no
//! model, and a project's lessons live in its own file.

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
                "read what System One chose before the Codex, because I plan from it",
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
    // The same cue and rule from a later run.
    let mut later = trail();
    later.run = "ask-2".into();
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
        Some(first.clone())
    );
    assert_eq!(lessons.of_run("ask-2").expect("of run"), None);
    assert!(lessons.holds(&first.id).expect("holds"));

    // The table holds at most one lesson for a run, and never the same lesson twice.
    let mut second = first.clone();
    second.id = lesson_id(CUE, "another rule");
    second.lesson = "another rule".into();
    assert!(matches!(
        lessons.add(&second, false),
        Err(LearningError::Store(cc_store::StoreError::Refused(_)))
    ));
    let mut same = first.clone();
    same.run = "ask-2".into();
    assert!(matches!(
        lessons.add(&same, false),
        Err(LearningError::Store(cc_store::StoreError::Refused(_)))
    ));
    // Nor one that cites no step.
    let mut uncited = second.clone();
    uncited.run = "ask-3".into();
    uncited.evidence.clear();
    assert!(matches!(
        lessons.add(&uncited, false),
        Err(LearningError::Store(cc_store::StoreError::Refused(_)))
    ));

    // One past the cap waits apart from the kept.
    second.run = "ask-4".into();
    lessons.add(&second, true).expect("waiting");
    assert_eq!(lessons.kept().expect("kept"), vec![first]);
    assert_eq!(lessons.waiting().expect("waiting"), vec![second]);

    // Another connection's `Lessons` over the same file runs no step twice.
    Lessons::new(&store).expect("again");
}
