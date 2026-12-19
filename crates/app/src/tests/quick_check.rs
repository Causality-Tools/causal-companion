//! Stories S451 and S456 (ADR 0148): the quick check, the default. Code compares figures, dates and
//! names, System One judges each sentence with its claim shown, and the chat model judges only a
//! fact System One was not sure of or did not answer on: no split and no correction. A claim with a
//! fact nobody could judge is open, a state of its own: never stated and never a failed check. The
//! full check, asked for, splits and corrects as before; and with no System One the chat model
//! still checks. The models are stubs and the passages are invented.

use super::typed_facts::{NOTICE, answer, check, hosts, states, yes};
use super::*;
use crate::support::{CONTRADICTION_QUESTION, Checkers, sentences};

const TWO: &str = "The opening moved to 16 May 2026. The board approved the move.";

/// The levers of the default check, which this crate's tests do not start from.
fn quick() -> crate::Levers {
    crate::Levers {
        full_check: crate::FULL_CHECK,
        ..crate::Levers::default()
    }
}

fn three_claims() -> AnswerReport {
    answer(
        NOTICE,
        &[
            ("The opening moved to 16 May 2026.", 0),
            (TWO, 0),
            ("The board met in June.", 1),
        ],
        &[],
    )
}

fn script(s1: &StubServer) {
    states(s1, "The opening moved to 16 May 2026.", 0.98);
    states(s1, "The board approved the move.", 0.5);
    states(s1, "The board met in June.", 0.05);
    s1.answer_stating(
        CONTRADICTION_QUESTION,
        "Claim: The board met in June.",
        &yes(0.9),
    );
}

/// The quick check is the default, and the chat model is asked one thing: the sentence System One
/// was not sure of. The claim of two sentences is split by code; the claim its passage contradicts
/// is kept, marked, and no correction is asked for.
#[tokio::test(flavor = "current_thread")]
async fn the_chat_model_judges_only_what_system_one_was_not_sure_of() {
    let t = TempDir::new("app-s456-quick").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    script(&s1);
    stub.script_chat(ChatScript::answer(r#"{"stated":true,"why":""}"#));
    let mut report = three_claims();
    // What an earlier check left open is checked again.
    report.claims[0].open = Some("Not checked against its sources: the check was stopped.".into());
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::with_levers(&routes, "p", &quick()),
    )
    .await;
    assert_eq!(chat, ["judge-fact"], "no split and no correction");
    assert_eq!(report.claims.len(), 3, "nothing withdrawn or rewritten");
    assert_eq!(
        (&report.claims[0].support, &report.claims[0].open),
        (&None, &None)
    );
    assert_eq!(
        (&report.claims[1].support, &report.claims[1].open),
        (&None, &None),
        "the chat model judged it stated"
    );
    assert_eq!(
        report.claims[2].support.as_deref(),
        Some("Not stated by its sources: \"The board met in June.\": its sources say otherwise.")
    );
    let s = report.support.expect("the check ran");
    assert!(s.quick && s.ran());
    assert_eq!(
        (s.claims, s.stated, s.marked, s.open(), s.facts),
        (3, 2, 1, 0, 4)
    );
    assert_eq!(s.note, None);
    assert_eq!(
        s.words(),
        "Checked against their sources by code and System One, and by the chat model where they were not sure: 2 of 3 claims stated, 1 marked as not stated by their sources."
    );
}

/// The default is the quick check; this crate's tests start from the full one.
#[test]
fn the_quick_check_is_the_default() {
    const { assert!(!crate::FULL_CHECK) };
    assert!(crate::Levers::default().full_check, "in this crate's tests");
}

/// A fact the chat model judges not stated is marked, and nothing is corrected: no further call.
#[tokio::test(flavor = "current_thread")]
async fn a_fact_the_chat_model_judges_not_stated_is_marked_and_not_corrected() {
    let t = TempDir::new("app-s456-marked").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    states(&s1, "The opening moved to 16 May 2026.", 0.98);
    states(&s1, "The board approved the move.", 0.5);
    s1.answer_stating(
        CONTRADICTION_QUESTION,
        "Claim: The board approved the move.",
        &yes(0.1),
    );
    stub.script_chat(ChatScript::answer(
        r#"{"stated":false,"why":"The notice does not say who approved it."}"#,
    ));
    let mut report = answer(
        NOTICE,
        &[
            ("The opening moved to 16 May 2026.", 0),
            ("The board approved the move.", 1),
        ],
        &[],
    );
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::with_levers(&routes, "p", &quick()),
    )
    .await;
    assert_eq!(chat, ["judge-fact"], "judged, and not sent to be corrected");
    assert_eq!(report.claims.len(), 2);
    assert_eq!(
        report.claims[1].support.as_deref(),
        Some(
            "Not stated by its sources: \"The board approved the move.\": The notice does not say who approved it."
        )
    );
    assert_eq!(report.claims[1].open, None, "marked, so not open");
    let s = report.support.expect("the check ran");
    assert_eq!((s.stated, s.marked, s.open(), s.repaired), (1, 1, 0, 0));
}

/// A fact nobody could judge leaves its claim open: the chat model's call fails, so the claim is
/// neither stated nor marked as not stated, and why is said.
#[tokio::test(flavor = "current_thread")]
async fn a_fact_nobody_could_judge_leaves_its_claim_open() {
    let t = TempDir::new("app-s456-open").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    states(&s1, "The opening moved to 16 May 2026.", 0.98);
    states(&s1, "The board approved the move.", 0.5);
    stub.refuse_chat();
    let mut report = answer(
        NOTICE,
        &[
            ("The opening moved to 16 May 2026.", 0),
            ("The board approved the move.", 1),
        ],
        &[],
    );
    check(
        &app,
        &mut report,
        NOTICE,
        Checkers::with_levers(&routes, "p", &quick()),
    )
    .await;
    assert_eq!(report.claims[1].support, None, "no failed check");
    assert_eq!(
        report.claims[1].open.as_deref(),
        Some(
            "Not checked against its sources: the check of \"The board approved the move.\" could not be made."
        )
    );
    let s = report.support.clone().expect("the check ran");
    assert_eq!(
        (s.stated, s.marked, s.unchecked, s.unconfirmed, s.open()),
        (1, 0, 1, 0, 1)
    );
    // Left out of a document written from the answer's supported claims, and said why.
    let (kept, left_out) = crate::work::supported_claims(&report);
    assert_eq!(kept.len(), 1);
    assert!(
        left_out
            .iter()
            .any(|w| w.starts_with("its check was not finished (")),
        "{left_out:?}"
    );
}

/// With System One and no chat model, a fact System One is not sure of is still a check that ran:
/// its claim is open, said as not confirmed, with no note that the check failed.
#[tokio::test(flavor = "current_thread")]
async fn with_no_chat_model_what_system_one_was_not_sure_of_is_not_confirmed() {
    let t = TempDir::new("app-s456-unconfirmed").expect("temp");
    let (app, _stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    states(&s1, "The board approved the move.", 0.5);
    let mut report = answer(NOTICE, &[("The board approved the move.", 1)], &[]);
    let mut checkers = Checkers::with_levers(&routes, "p", &quick()).expect("checkers");
    checkers.checker = None;
    let chat = check(&app, &mut report, NOTICE, Some(checkers)).await;
    assert!(chat.is_empty());
    let s = report.support.expect("the check ran");
    assert_eq!((s.stated, s.unconfirmed, s.note.clone()), (0, 1, None));
    assert_eq!(
        report.claims[0].open.as_deref(),
        Some(
            "Not confirmed: System One was not sure its sources state \"The board approved the move.\", and there is no chat model to judge it."
        )
    );
    assert_eq!(report.claims[0].support, None);
    assert_eq!(
        s.words(),
        "Checked against their sources by code and System One, and by the chat model where they were not sure: 0 of 1 claims stated, 1 not confirmed: System One was not sure, and there is no chat model to judge."
    );
}

/// The full check, asked for, goes to the chat model as before: the fact System One is not sure
/// of is sent to be judged, and the claim not stated to be corrected. Both are refused here, so
/// the first is left open, said as not checked.
#[tokio::test(flavor = "current_thread")]
async fn the_full_check_asks_the_chat_model_as_before() {
    let t = TempDir::new("app-s451-full").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    script(&s1);
    stub.refuse_chat();
    let mut report = answer(
        NOTICE,
        &[
            ("The board approved the move.", 1),
            ("The board met in June.", 1),
        ],
        &[],
    );
    let levers = crate::Levers {
        full_check: true,
        ..crate::Levers::default()
    };
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::with_levers(&routes, "p", &levers),
    )
    .await;
    assert_eq!(chat, ["judge-fact", "correct-claim"]);
    let s = report.support.expect("the check ran");
    assert!(!s.quick);
    assert_eq!((s.unconfirmed, s.unchecked), (0, 1));
    assert!(report.claims[0].open.is_some() && report.claims[0].support.is_none());
}

/// With no System One there is nothing quick to check with: the chat model checks, as before.
#[tokio::test(flavor = "current_thread")]
async fn with_no_system_one_the_chat_model_still_checks() {
    let t = TempDir::new("app-s451-none").expect("temp");
    let (app, _stub) = super::checker_app(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let checkers = Checkers::with_levers(&routes, "p", &quick()).expect("a checker");
    assert!(checkers.checker.is_some() && !checkers.quick);
}

/// A fact System One does not answer on is no doubt of its: it goes to the chat model, as in the
/// full check (S445), and the check says so.
#[tokio::test(flavor = "current_thread")]
async fn a_fact_system_one_does_not_answer_on_still_goes_to_the_chat_model() {
    let t = TempDir::new("app-s451-silent").expect("temp");
    let (app, stub, _s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    // Nothing scripted for System One: it does not answer the question.
    stub.script_chat(ChatScript::answer(r#"{"stated":true,"why":""}"#));
    let mut report = answer(NOTICE, &[("The board approved the move.", 1)], &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::with_levers(&routes, "p", &quick()),
    )
    .await;
    assert_eq!(chat, ["judge-fact"]);
    let s = report.support.expect("the check ran");
    assert_eq!((s.stated, s.unconfirmed, s.unchecked), (1, 0, 0));
    assert!(
        s.note
            .as_deref()
            .is_some_and(|n| n.starts_with("System One did not answer 1 question")),
        "{:?}",
        s.note
    );
}

/// A claim's sentences, as code cuts them.
#[test]
fn a_claim_is_cut_into_its_sentences_by_code() {
    assert_eq!(
        sentences(TWO),
        [
            "The opening moved to 16 May 2026.",
            "The board approved the move."
        ]
    );
    assert_eq!(
        sentences("Brackwater Cases Ltd. sent approx. 40 cases."),
        ["Brackwater Cases Ltd. sent approx. 40 cases."]
    );
    // A name is not cut from its title; a serial that ends a sentence still ends it.
    assert_eq!(
        sentences("The decision was taken by Dr. Amara Okafor on 3 March. The board agreed it."),
        [
            "The decision was taken by Dr. Amara Okafor on 3 March.",
            "The board agreed it."
        ]
    );
    // A sentence that ends in so short a word is read with the next: the longer fact, never a cut name.
    assert_eq!(
        sentences("It opened in May. The board agreed it."),
        ["It opened in May. The board agreed it."]
    );
    assert_eq!(
        sentences("The closers were fitted to FD3 and FD4. The lighting was commissioned."),
        [
            "The closers were fitted to FD3 and FD4.",
            "The lighting was commissioned."
        ]
    );
    // A sentence too short to state anything is read with its neighbour.
    assert_eq!(
        sentences("Was it late? Yes. It came on 3 March [2]."),
        ["Was it late? Yes. It came on 3 March [2]."]
    );
    assert_eq!(
        sentences(
            "Yes. The gallery passed its re-inspection on 12 March. It may open to the public."
        ),
        [
            "Yes. The gallery passed its re-inspection on 12 March.",
            "It may open to the public."
        ]
    );
    assert_eq!(
        sentences("The gallery passed its re-inspection. It did."),
        ["The gallery passed its re-inspection. It did."]
    );
    assert_eq!(
        sentences("One line of the list\nand another line of it"),
        ["One line of the list", "and another line of it"]
    );
}
