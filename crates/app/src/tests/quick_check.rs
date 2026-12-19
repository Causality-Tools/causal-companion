//! Story S451 (ADR 0147): the quick check, behind a lever (the full check stays the default until
//! a claim left open has a state of its own). Code compares figures, dates and
//! names, System One judges each sentence with its claim shown, and the chat model is asked nothing
//! that System One answered: no split, no judgement and no correction. A fact System One is not sure of reads as not
//! confirmed, never as stated and never as a failed check. The full check, asked for, calls the
//! chat model as before; and with no System One the chat model still checks. The models are stubs
//! and the passages are invented.

use super::typed_facts::{NOTICE, answer, check, hosts, states, yes};
use super::*;
use crate::support::{CONTRADICTION_QUESTION, Checkers, UNSURE_QUICK, sentences};

const TWO: &str = "The opening moved to 16 May 2026. The board approved the move.";

/// The levers with the quick check asked for.
fn quick() -> crate::Levers {
    crate::Levers {
        full_check: false,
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

/// The quick check: a chat model that refuses every call is never called. The claim of two sentences
/// is split by code; the sentence System One is not sure of leaves its claim not confirmed; the
/// claim its passage contradicts is kept, marked, and no correction is asked for.
#[tokio::test(flavor = "current_thread")]
async fn the_quick_check_asks_the_chat_model_nothing() {
    let t = TempDir::new("app-s451-quick").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    script(&s1);
    stub.refuse_chat();
    let mut report = three_claims();
    assert!(
        crate::Levers::default().full_check,
        "the full check is the default until a claim left open has its own state"
    );
    let levers = quick();
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::with_levers(&routes, "p", &levers),
    )
    .await;
    assert_eq!(chat, Vec::<String>::new(), "the chat model is not asked");
    assert_eq!(report.claims.len(), 3, "nothing withdrawn or rewritten");
    assert_eq!(report.claims[0].support, None, "stated");
    assert_eq!(
        report.claims[1].support.as_deref(),
        Some(
            "Not confirmed by the quick check: System One was not sure its sources state \"The board approved the move.\". The full check asks the chat model."
        )
    );
    assert_eq!(
        report.claims[2].support.as_deref(),
        Some("Not stated by its sources: \"The board met in June.\": its sources say otherwise.")
    );
    let s = report.support.expect("the check ran");
    assert!(s.quick && s.ran());
    assert_eq!(
        (
            s.claims,
            s.stated,
            s.marked,
            s.unconfirmed,
            s.unchecked,
            s.facts
        ),
        (3, 1, 1, 1, 0, 4)
    );
    assert_eq!(s.note, None, "an open fact is no failure of the check");
    assert_eq!(
        s.words(),
        "Checked against their sources by code and System One: 1 of 3 claims stated, 1 marked as not stated by their sources, 1 not confirmed: System One was not sure, and the full check was not asked for."
    );
}

/// An answer whose one fact System One is not sure of is still a check that ran: not confirmed,
/// with no note that the check failed.
#[tokio::test(flavor = "current_thread")]
async fn one_open_fact_alone_is_a_check_that_ran() {
    let t = TempDir::new("app-s451-open").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    states(&s1, "The board approved the move.", 0.5);
    stub.refuse_chat();
    let mut report = answer(NOTICE, &[("The board approved the move.", 1)], &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::with_levers(&routes, "p", &quick()),
    )
    .await;
    assert!(chat.is_empty());
    let s = report.support.expect("the check ran");
    assert_eq!((s.stated, s.unconfirmed, s.note.clone()), (0, 1, None));
    assert!(
        report.claims[0]
            .support
            .as_deref()
            .is_some_and(|w| w.starts_with("Not confirmed by the quick check")),
        "{:?}",
        report.claims[0].support
    );
    assert!(UNSURE_QUICK.starts_with("System One was not sure"));
}

/// The full check, asked for, goes to the chat model as before: the fact System One is not sure
/// of is sent to be judged, and the claim not stated to be corrected. Both are refused here, so
/// the first reads not checked, which is not the quick check's "not confirmed".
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
