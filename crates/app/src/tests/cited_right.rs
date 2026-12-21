//! Story S483: a claim cited to the passage that states it. Where the check finds a claim's fact not
//! stated by the passages it cites, nor by others of the documents it cites, it looks in the passages
//! of other documents the run was shown, and cites the one that states it, by its own handle; a fact
//! no shown passage states is marked as before, and nothing the run was not shown is cited. The chat
//! model refuses every call and System One is a stub; the passages are invented.

use super::typed_facts::{answer, hosts, yes};
use super::*;
use crate::support::{
    CONTRADICTION_QUESTION, Checkers, FACT_QUESTION, FOUND_BY_CHECK, check_answer,
};

const MINUTES: &str = "The steering group agreed to move the archive to the new server. The group met again in April.";
const LOG: &str = "The archive was moved to the new server on 3 March.";
const CLAIM: &str = "The archive was moved to the new server.";

/// The sentences of the minutes, each a passage of the document the claim cites.
fn minutes() -> Vec<cc_ingest::Chunk> {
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

/// The log's one passage, as the run was shown it.
fn log_shown() -> crate::Citation {
    crate::Citation {
        number: 7,
        handle: "ev_7".into(),
        doc_id: "log".into(),
        document: "project-log.md".into(),
        start: 0,
        end: LOG.chars().count(),
        snippet: LOG.into(),
        place: None,
    }
}

/// System One's yes to a question of the check where its state holds `words`.
fn says(s1: &StubServer, question: &str, words: &str, noul: f64) {
    s1.answer_stating(question, words, &yes(noul));
}

/// Checks `report` against the minutes, the run having been shown the log; the chat calls made.
async fn check(
    app: &App,
    report: &mut AnswerReport,
    checkers: Option<Checkers<'_>>,
) -> Vec<String> {
    let from = app.cache().trace().len();
    let text_of = |_: &str| Some(MINUTES.chars().collect::<Vec<char>>());
    let chunks_of = |d: &str| match d {
        "d" => minutes(),
        _ => Vec::new(),
    };
    check_answer(
        report,
        checkers.map(|c| c.shown(vec![log_shown()])),
        &text_of,
        &chunks_of,
    )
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

/// The minutes say the move was agreed, and the log that it was done: a claim that it was done,
/// cited only to the minutes, ends stated and cited to both, the log by the handle the run was shown
/// it as. The chat model is asked nothing.
#[tokio::test(flavor = "current_thread")]
async fn an_action_agreed_in_minutes_and_done_in_a_log_ends_cited_to_both_and_stated() {
    let t = TempDir::new("app-s483-both").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    // The minutes' passage: not stated, and nothing to the contrary.
    says(&s1, FACT_QUESTION, "agreed to move the archive", 0.05);
    says(
        &s1,
        CONTRADICTION_QUESTION,
        "agreed to move the archive",
        0.1,
    );
    // The log, which the run was shown: stated.
    says(&s1, FACT_QUESTION, "[found] The archive was moved", 0.95);
    stub.refuse_chat();
    let mut report = answer(MINUTES, &[(CLAIM, 0)], &[]);
    let chat = check(&app, &mut report, Checkers::from_routes(&routes, "p")).await;
    assert_eq!(chat, Vec::<String>::new(), "the chat model asked nothing");
    let claim = &report.claims[0];
    assert_eq!(claim.text, CLAIM, "not corrected");
    assert_eq!(claim.support, None, "stated");
    let cited: Vec<(&str, &str, usize)> = claim
        .citations
        .iter()
        .map(|c| (c.doc_id.as_str(), c.handle.as_str(), c.number))
        .collect();
    assert_eq!(cited, [("d", "", 1), ("log", "ev_7", 2)]);
    let log = &claim.citations[1];
    assert_eq!(
        (log.document.as_str(), log.snippet.as_str()),
        ("project-log.md", LOG)
    );
    let s = report.support.expect("the check ran");
    assert_eq!(
        (s.stated, s.recited, s.recited_shown, s.marked),
        (1, 1, 1, 0),
        "{s:?}"
    );
    assert_eq!(
        s.words(),
        "Checked fact by fact against their sources: 1 of 1 claims stated (1 with a passage of another document the run read)."
    );
}

/// The log the run was shown does not state it either: nothing is cited beside the minutes, and the
/// claim is marked as before. Another document's passage counts only where it states the fact, so
/// whether it says otherwise is never asked, and it is never cited as saying so.
#[tokio::test(flavor = "current_thread")]
async fn a_fact_no_shown_passage_states_is_marked_as_before_and_nothing_more_cited() {
    let t = TempDir::new("app-s483-none").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    says(&s1, FACT_QUESTION, "agreed to move the archive", 0.05);
    says(
        &s1,
        CONTRADICTION_QUESTION,
        "agreed to move the archive",
        0.1,
    );
    says(&s1, FACT_QUESTION, "[found] The archive was moved", 0.05);
    says(
        &s1,
        CONTRADICTION_QUESTION,
        "[found] The archive was moved",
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
    assert!(
        claim
            .support
            .as_deref()
            .is_some_and(|s| s.starts_with("Not stated by its sources")),
        "{:?}",
        claim.support
    );
    assert!(
        claim
            .citations
            .iter()
            .all(|c| c.doc_id == "d" && c.handle != FOUND_BY_CHECK),
        "{:?}",
        claim.citations
    );
    let s = report.support.expect("the check ran");
    assert_eq!(
        (s.stated, s.recited, s.recited_shown, s.marked),
        (0, 0, 0, 1),
        "{s:?}"
    );
    let of_the_log = s1
        .requests()
        .iter()
        .filter(|r| String::from_utf8_lossy(&r.body).contains("[found] The archive was moved"))
        .count();
    assert_eq!(of_the_log, 1, "asked only whether the log states it");
}
