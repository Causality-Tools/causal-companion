//! Story S444: what the support check's own search of a claim's documents finds is kept. A fact the
//! claim's passages say nothing of, and a passage found in a document it cites denies, is marked as
//! its sources saying otherwise, that passage cited beside the claim. Where the check of a passage
//! found could not be made, the fact reads "not checked": never stated, and never corrected on what
//! is not known. The chat model and System One are stubs, and the passages are invented.

use super::typed_facts::{answer, hosts, yes};
use super::*;
use crate::support::{
    CONTRADICTION_QUESTION, Checkers, FACT_QUESTION, FOUND_BY_CHECK, FOUND_SAYS_OTHERWISE,
    check_answer,
};

const MINUTES: &str = "The board met to plan the opening. The board refused the loan in March.";
const CLAIM: &str = "The board approved the loan.";

/// The sentences of the minutes, each a passage of the document the claim cites.
fn passages() -> Vec<cc_ingest::Chunk> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, sentence) in MINUTES.split_inclusive(". ").enumerate() {
        let text = sentence.trim_end();
        out.push(cc_ingest::Chunk {
            id: format!("c{i}"),
            doc_id: "d".into(),
            start,
            end: start + text.chars().count(),
            text: text.to_string(),
            heading: None,
        });
        start += sentence.chars().count();
    }
    out
}

/// Checks `report` against the minutes, the check's own search reading [`passages`]; the chat
/// calls made, by purpose.
async fn check(
    app: &App,
    report: &mut AnswerReport,
    checkers: Option<Checkers<'_>>,
) -> Vec<String> {
    let from = app.cache().trace().len();
    let text_of = |_: &str| Some(MINUTES.chars().collect::<Vec<char>>());
    check_answer(report, checkers, &text_of, &|_| passages())
        .await
        .expect("checked");
    app.cache()
        .trace()
        .split_off(from)
        .into_iter()
        .filter(|c| c.tier == cc_models::Tier::Chat)
        .map(|c| c.purpose)
        .collect()
}

/// System One's yes to a question of the check where its state holds `words`.
fn says(s1: &StubServer, question: &str, words: &str, noul: f64) {
    s1.answer_stating(question, words, &yes(noul));
}

/// The claim's own passage says nothing of the loan, and the passage the check finds in the same
/// document denies the claim: it is marked as its sources saying otherwise, and that passage is
/// cited beside it, as found by the check.
#[tokio::test(flavor = "current_thread")]
async fn a_passage_the_check_finds_that_denies_a_fact_is_kept_and_cited() {
    let t = TempDir::new("app-s444-denied").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    // Its own passage: not stated, and nothing to the contrary.
    says(
        &s1,
        FACT_QUESTION,
        "The board met to plan the opening.\n",
        0.05,
    );
    says(
        &s1,
        CONTRADICTION_QUESTION,
        "The board met to plan the opening.\n",
        0.1,
    );
    // The passage found: not stated, and it says otherwise.
    says(
        &s1,
        FACT_QUESTION,
        "[found] The board refused the loan",
        0.05,
    );
    says(
        &s1,
        CONTRADICTION_QUESTION,
        "[found] The board refused the loan",
        0.9,
    );
    stub.refuse_chat();
    let mut report = answer(MINUTES, &[(CLAIM, 0)], &[]);
    let chat = check(&app, &mut report, Checkers::from_routes(&routes, "p")).await;
    assert_eq!(
        chat,
        ["correct-claim"],
        "refused, so the claim stays marked"
    );
    let claim = &report.claims[0];
    assert_eq!(
        claim.support.as_deref(),
        Some(format!("Not stated by its sources: \"{CLAIM}\": {FOUND_SAYS_OTHERWISE}.").as_str())
    );
    let found: Vec<&crate::Citation> = claim
        .citations
        .iter()
        .filter(|c| c.handle == FOUND_BY_CHECK)
        .collect();
    assert_eq!(found.len(), 1, "{:?}", claim.citations);
    assert_eq!(found[0].snippet, "The board refused the loan in March.");
    assert_eq!(
        (found[0].start, found[0].end),
        (passages()[1].start, passages()[1].end)
    );
    let s = report.support.expect("the check ran");
    assert_eq!((s.stated, s.marked, s.recited), (0, 1, 0), "{s:?}");
}

/// The check of the passage found cannot be made: System One is not sure of it and the chat
/// model refuses. The fact reads not checked, never stated, and no correction is asked for on
/// what is not known.
#[tokio::test(flavor = "current_thread")]
async fn a_second_search_that_cannot_be_checked_leaves_the_fact_not_checked() {
    let t = TempDir::new("app-s444-unchecked").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    says(
        &s1,
        FACT_QUESTION,
        "The board met to plan the opening.\n",
        0.05,
    );
    says(
        &s1,
        CONTRADICTION_QUESTION,
        "The board met to plan the opening.\n",
        0.1,
    );
    says(
        &s1,
        FACT_QUESTION,
        "[found] The board refused the loan",
        0.5,
    );
    stub.refuse_chat();
    let mut report = answer(MINUTES, &[(CLAIM, 0)], &[]);
    let chat = check(&app, &mut report, Checkers::from_routes(&routes, "p")).await;
    assert_eq!(chat, ["judge-fact"], "no correction on what is not known");
    let claim = &report.claims[0];
    assert_eq!(
        claim.support.as_deref(),
        Some(
            format!("Not checked against its sources: the check of \"{CLAIM}\" could not be made.")
                .as_str()
        )
    );
    assert!(claim.citations.iter().all(|c| c.handle != FOUND_BY_CHECK));
    let s = report.support.expect("the check ran");
    assert_eq!((s.stated, s.marked, s.unchecked), (0, 0, 1), "{s:?}");
}
