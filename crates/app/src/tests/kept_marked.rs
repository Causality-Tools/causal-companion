//! Story S442: a claim its sources do not state is kept, marked, and no other call rewrites it,
//! where System One says the claims that stand still answer the question. A correction is asked of
//! the chat model only when they do not, when none stands, or when nothing can say; the step says
//! why. The chat model and System One are stubs, and the passages are invented.

use super::typed_facts::{NOTICE, answer, check, hosts, states, yes};
use super::*;
use crate::support::{CONTRADICTION_QUESTION, Checkers, STANDS_QUESTION};

const QUESTION: &str = "When did the opening move to?";
const STATED: &str = "The opening moved to 16 May 2026.";
const NOT_STATED: &str = "The board met in June.";

/// One claim its passage states and one its passage contradicts, by code and System One.
fn one_of_two(s1: &StubServer) -> AnswerReport {
    states(s1, STATED, 0.98);
    states(s1, NOT_STATED, 0.05);
    s1.answer_stating(
        CONTRADICTION_QUESTION,
        &format!("Claim: {NOT_STATED}"),
        &yes(0.9),
    );
    answer(NOTICE, &[(STATED, 0), (NOT_STATED, 1)], &[])
}

/// What System One was asked of the claims that stand, each request's state.
fn stands_asked(s1: &StubServer) -> Vec<String> {
    s1.requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .map(|q| q.json())
        .filter(|v| v["questions"].get("stands").is_some())
        .map(|v| v["state"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// The claim that stands answers the question: the other is kept, marked, and the chat model,
/// which refuses every call, is asked nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_claim_not_stated_is_kept_marked_with_no_correction_where_what_stands_answers() {
    let t = TempDir::new("app-s442-kept").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let mut report = one_of_two(&s1);
    s1.answer_instructed(STANDS_QUESTION, &yes(0.9));
    stub.refuse_chat();
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p").map(|c| c.asked(QUESTION)),
    )
    .await;
    assert_eq!(chat, Vec::<String>::new(), "no correction is asked for");
    assert_eq!(
        stands_asked(&s1),
        [format!("Question: {QUESTION}\n\nStatements:\n- {STATED}")],
        "asked once, of the claim that stands alone"
    );
    assert_eq!(report.claims.len(), 2, "both claims are kept");
    assert_eq!(report.claims[0].support, None);
    assert_eq!(report.claims[1].text, NOT_STATED, "as it was written");
    let mark = report.claims[1].support.clone().expect("marked");
    assert!(mark.contains("its sources say otherwise"), "{mark}");
    let s = report.support.expect("the check ran");
    assert_eq!(
        (s.stated, s.marked, s.repaired, s.withdrawn),
        (1, 1, 0, 0),
        "{s:?}"
    );
    assert_eq!(s.corrected_because, None);
    assert_eq!(
        s.words(),
        "Checked fact by fact against their sources: 1 of 2 claims stated, 1 marked as not stated by their sources."
    );
}

/// What stands does not answer the question: the claim not stated is sent to be corrected, once,
/// and the step says why.
#[tokio::test(flavor = "current_thread")]
async fn a_correction_is_asked_only_when_what_stands_does_not_answer_and_the_step_says_why() {
    let t = TempDir::new("app-s442-corrected").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let mut report = one_of_two(&s1);
    s1.answer_instructed(STANDS_QUESTION, &yes(0.1));
    states(&s1, "The board met on 3 March 2026.", 0.98);
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"text":"The board met on 3 March 2026.","withdraw":false}]}"#,
    ));
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p").map(|c| c.asked("When did the board meet?")),
    )
    .await;
    assert_eq!(chat, ["correct-claim"]);
    assert_eq!(report.claims[1].text, "The board met on 3 March 2026.");
    assert_eq!(report.claims[1].support, None);
    let s = report.support.expect("the check ran");
    assert_eq!(
        s.corrected_because.as_deref(),
        Some("the claims that stand do not answer the question")
    );
    assert_eq!(
        s.words(),
        "Checked fact by fact against their sources: 2 of 2 claims stated (1 after a correction). A correction was asked for: the claims that stand do not answer the question."
    );
}

/// Nothing stands, or System One does not say: a correction is asked for as before, with why, and
/// a claim still not stated after it says its sources do not state it.
#[tokio::test(flavor = "current_thread")]
async fn with_nothing_standing_or_system_one_silent_the_claim_is_corrected_as_before() {
    let t = TempDir::new("app-s442-none").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    // Nothing stands: System One is not asked whether nothing answers the question.
    states(&s1, NOT_STATED, 0.05);
    s1.answer_stating(
        CONTRADICTION_QUESTION,
        &format!("Claim: {NOT_STATED}"),
        &yes(0.9),
    );
    stub.refuse_chat();
    let mut report = answer(NOTICE, &[(NOT_STATED, 1)], &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p").map(|c| c.asked(QUESTION)),
    )
    .await;
    assert_eq!(chat, ["correct-claim"]);
    assert!(stands_asked(&s1).is_empty());
    let mark = report.claims[0].support.clone().expect("marked");
    assert!(mark.starts_with("Not stated by its sources"), "{mark}");
    let s = report.support.expect("the check ran");
    assert_eq!(
        s.corrected_because.as_deref(),
        Some("no claim stands without them")
    );

    // One stands, and System One gives no answer to whether it answers the question: silence is
    // no yes, so the correction is asked for.
    let mut report = one_of_two(&s1);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p").map(|c| c.asked(QUESTION)),
    )
    .await;
    assert_eq!(chat, ["correct-claim"]);
    assert_eq!(stands_asked(&s1).len(), 1);
    let s = report.support.expect("the check ran");
    assert_eq!(
        s.corrected_because.as_deref(),
        Some("System One could not say whether the claims that stand answer the question")
    );
}
