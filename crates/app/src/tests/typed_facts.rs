//! Story S441: an answer's plain facts are checked by code and System One. A claim code wrote from
//! the map, and a claim of one short sentence, is the one fact it is and is never sent to be split;
//! its figures, dates and names are compared in code, character by character (F12); System One clears
//! or rules out what it is sure of (F18); only what it is not sure of goes to the chat model, and
//! with none answering it reads "not checked", never stated. The chat model and System One are
//! stubs, and the passages are invented.

use super::*;
use crate::support::{
    CONTRADICTION_QUESTION, Checkers, FACT_QUESTION, NO_CHECKER, check_answer, claim_passages,
};
use serde_json::json;

const S1: &str = "pplx-decider-flash:4b";

/// A chat model and a decision model, each a stub.
pub(super) async fn hosts(t: &TempDir) -> (App, StubServer, StubServer) {
    let (app, stub) = super::checker_app(t).await;
    let s1 = system_one_host(S1, json!({})).await;
    app.add_host(&s1.url(), false, |_| {})
        .await
        .expect("System One host");
    (app, stub, s1)
}

pub(super) fn yes(noul: f64) -> serde_json::Value {
    json!({"type": "noul", "noul": noul})
}

/// System One's yes to whether the passages state `claim`.
pub(super) fn states(s1: &StubServer, claim: &str, noul: f64) {
    s1.answer_stating(FACT_QUESTION, &format!("Claim: {claim}"), &yes(noul));
}

/// An answer of `claims`, each citing the sentence of `text` it names by its place among the
/// sentences, with `caveats`.
pub(super) fn answer(text: &str, claims: &[(&str, usize)], caveats: &[&str]) -> AnswerReport {
    // Each sentence's span, in characters, as a citation holds it.
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut start = 0;
    for (i, c) in chars.iter().enumerate() {
        if *c == '.' && chars.get(i + 1).is_none_or(|n| *n == ' ') {
            spans.push((start, i + 1));
            start = i + 2;
        }
    }
    let mut report = super::two_claims();
    report.claims = claims
        .iter()
        .map(|(words, sentence)| crate::CitedClaim {
            text: (*words).to_string(),
            citations: vec![crate::Citation {
                number: sentence + 1,
                handle: String::new(),
                doc_id: "d".into(),
                document: "d.md".into(),
                start: spans[*sentence].0,
                end: spans[*sentence].1,
                snippet: String::new(),
                place: None,
            }],
            support: None,
            open: None,
            references: Vec::new(),
        })
        .collect();
    report.caveats = caveats.iter().map(|c| (*c).to_string()).collect();
    report
}

/// The chat calls the trace holds since `from`, by purpose.
fn chat_calls(app: &App, from: usize) -> Vec<String> {
    app.cache()
        .trace()
        .split_off(from)
        .into_iter()
        .filter(|c| c.tier == cc_models::Tier::Chat)
        .map(|c| c.purpose)
        .collect()
}

pub(super) async fn check(
    app: &App,
    report: &mut AnswerReport,
    text: &str,
    checkers: Option<Checkers<'_>>,
) -> Vec<String> {
    let from = app.cache().trace().len();
    let text_of = |_: &str| Some(text.chars().collect::<Vec<char>>());
    check_answer(report, checkers, &text_of, &|_| Vec::new())
        .await
        .expect("checked");
    chat_calls(app, from)
}

pub(super) const NOTICE: &str = "The opening moved to 16 May 2026. The board met on 3 March 2026.";

/// F18: with a chat model that refuses every call, a claim its passage states and a claim its
/// passage contradicts are both settled by code and System One. Neither is sent to be split or to
/// be judged; the one chat call is the correction of the contradicted claim, which is refused, so
/// the claim stays marked.
#[tokio::test(flavor = "current_thread")]
async fn a_stated_and_a_contradicted_plain_fact_are_settled_with_the_chat_model_refusing() {
    let _ships = crate::tests::ships();
    let t = TempDir::new("app-s441-f18").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    states(&s1, "The opening moved to 16 May 2026.", 0.98);
    states(&s1, "The board met in June.", 0.05);
    s1.answer_stating(
        CONTRADICTION_QUESTION,
        "Claim: The board met in June.",
        &yes(0.9),
    );
    stub.refuse_chat();
    let mut report = answer(
        NOTICE,
        &[
            ("The opening moved to 16 May 2026.", 0),
            ("The board met in June.", 1),
        ],
        &[],
    );
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p"),
    )
    .await;
    assert_eq!(chat, ["correct-claim"], "no split and no judging");
    assert_eq!(
        report.claims[0].support, None,
        "stated: cleared by System One"
    );
    assert_eq!(
        report.claims[1].support.as_deref(),
        Some("Not stated by its sources: \"The board met in June.\": its sources say otherwise.")
    );
    let s = report.support.expect("the check ran");
    assert_eq!((s.claims, s.stated, s.marked, s.facts), (2, 1, 1, 2));
    assert!(
        s.note
            .as_deref()
            .is_some_and(|n| n.starts_with("The failing claims were not corrected (")),
        "{:?}",
        s.note
    );
}

/// A claim code wrote from the map is the one fact it was written as, however long: no split is
/// asked for. The same words written by a model are split, as before.
#[tokio::test(flavor = "current_thread")]
async fn a_claim_code_wrote_from_the_map_is_never_sent_to_be_split() {
    let t = TempDir::new("app-s441-map").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let long = "The opening of the spring exhibition, which the museum had planned for the start of \
                the season, moved to 16 May 2026. The director said so to the board and to the \
                volunteers who had asked.";
    assert!(!crate::support::one_short_sentence(long));
    assert!(crate::support::one_short_sentence(
        "The opening moved to 16 May 2026 [1]."
    ));
    assert!(crate::support::one_short_sentence(
        "Brackwater Cases Ltd. sent approx. 40 cases."
    ));
    s1.answer_instructed(FACT_QUESTION, &yes(0.98));
    stub.refuse_chat();
    let mut report = answer(NOTICE, &[(long, 0)], &[cc_core::FROM_THE_MAP]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p"),
    )
    .await;
    assert_eq!(chat, Vec::<String>::new(), "no chat model is asked");
    assert_eq!(report.claims[0].support, None);
    assert_eq!(report.support.map(|s| (s.stated, s.facts)), Some((1, 1)));

    // Written by a model, a claim of two sentences is split: here refused, so the check did not run.
    let mut report = answer(NOTICE, &[(long, 0)], &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p"),
    )
    .await;
    assert_eq!(chat, ["split-claims"]);
    let s = report.support.expect("a report");
    assert!(!s.ran() && s.stated == 0, "{s:?}");
}

/// A fact System One is not sure of goes to the chat model. With it refusing, the claim reads "not
/// checked" beside one System One cleared, and with no chat model at all the same, saying why:
/// never stated.
#[tokio::test(flavor = "current_thread")]
async fn a_fact_system_one_is_not_sure_of_is_judged_by_the_chat_model_or_reads_not_checked() {
    let t = TempDir::new("app-s441-unsure").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes")
        .uncached();
    states(&s1, "The opening moved to 16 May 2026.", 0.98);
    states(&s1, "The board met in early March.", 0.6);
    let claims = [
        ("The opening moved to 16 May 2026.", 0),
        ("The board met in early March.", 1),
    ];
    // Judged by the chat model: one call, for the fact System One was not sure of.
    stub.script_chat(ChatScript::answer(
        r#"{"stated":true,"why":"The passage says so."}"#,
    ));
    let mut report = answer(NOTICE, &claims, &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p"),
    )
    .await;
    assert_eq!(chat, ["judge-fact"]);
    assert_eq!(report.support.map(|s| s.stated), Some(2));

    // The chat model refuses: the fact is not checked, and its claim says so.
    stub.refuse_chat();
    let mut report = answer(NOTICE, &claims, &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p"),
    )
    .await;
    assert_eq!(chat, ["judge-fact"]);
    assert_eq!(report.claims[0].support, None);
    assert_eq!(
        report.claims[1].open.as_deref(),
        Some(
            "Not checked against its sources: the check of \"The board met in early March.\" could not be made."
        )
    );
    let s = report.support.expect("the check ran");
    assert_eq!((s.stated, s.unchecked, s.marked), (1, 1, 0));
    assert_eq!(
        s.words(),
        "Checked fact by fact against their sources: 1 of 2 claims stated, 1 with a fact that could not be checked."
    );

    // No chat model at all: code and System One still check, and the rest reads not checked.
    let alone = || Checkers {
        checker: None,
        answerer: None,
        system_one: routes
            .decision_model(Some("p"))
            .map(|s| s.for_task("support")),
        project: "p".into(),
        repair_thinks: true,
        question: None,
        ending: None,
        silent: Default::default(),
        spans: None,
        quick: false,
        shown: Vec::new(),
    };
    let mut report = answer(NOTICE, &claims, &[]);
    let chat = check(&app, &mut report, NOTICE, Some(alone())).await;
    assert_eq!(chat, Vec::<String>::new());
    assert_eq!(report.claims[0].support, None);
    assert!(
        report.claims[1].open.is_some() && report.claims[1].support.is_none(),
        "open, and no failed check: {report:?}"
    );
    assert_eq!(
        report.support.map(|s| (s.stated, s.unchecked)),
        Some((1, 1))
    );
    // And when that is every fact, the check says it did not run, and why.
    let mut report = answer(NOTICE, &claims[1..], &[]);
    check(&app, &mut report, NOTICE, Some(alone())).await;
    let s = report.support.expect("a report");
    assert_eq!(s.stated, 0);
    assert_eq!(
        s.words(),
        format!("Not checked fact by fact: the check failed ({NO_CHECKER}).")
    );
}

/// Failure: System One away. Nothing is cleared and nothing ruled out by it: the chat model judges
/// as before, and where that fails too the answer says which claim was not checked.
#[tokio::test(flavor = "current_thread")]
async fn with_system_one_away_nothing_is_cleared_or_ruled_out_by_it() {
    let t = TempDir::new("app-s441-away").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes")
        .uncached();
    s1.respond_json("/v1/systemone", 500, &json!({"error": "away"}));
    let claims = [
        ("The opening moved to 16 May 2026.", 0),
        ("The board met on 3 April 2026.", 1),
    ];
    // The second claim's date is ruled out in code; the first, System One away, goes to the chat
    // model, which states it.
    stub.script_chat(ChatScript::answer(
        r#"{"stated":true,"why":"The passage says so."}"#,
    ));
    let mut report = answer(NOTICE, &claims, &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p"),
    )
    .await;
    assert_eq!(chat[0], "judge-fact", "{chat:?}");
    assert_eq!(report.claims[0].support, None);
    assert_eq!(
        report.claims[1].support.as_deref(),
        Some(
            "Not stated by its sources: \"The board met on 3 April 2026.\": 3 April 2026 is not in its sources."
        )
    );
    // The chat model refusing too: the first claim is not checked, and says so; never stated.
    stub.drop_chat_scripts();
    stub.refuse_chat();
    let mut report = answer(NOTICE, &claims, &[]);
    check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p"),
    )
    .await;
    assert_eq!(
        report.claims[0].open.as_deref(),
        Some(
            "Not checked against its sources: the check of \"The opening moved to 16 May 2026.\" could not be made."
        )
    );
    let s = report.support.expect("the check ran");
    assert_eq!((s.stated, s.unchecked, s.marked), (0, 1, 1));
}

/// F12: a figure, a date and a name are compared in code with the passage a claim cites, by
/// character: the passage is cut where its citation says, counted in characters with an emoji and
/// accents before it; a name written without its accent, another date and another figure are each
/// found with no model asked.
#[tokio::test(flavor = "current_thread")]
async fn figures_dates_and_names_are_compared_in_code_character_by_character() {
    let _ships = crate::tests::ships();
    let t = TempDir::new("app-s441-f12").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let text = "🌟 Café Lumière opened in spring. Zoë Brandt signed on 16 March 2026 for £975k.";
    let claims = [
        ("Zoë Brandt signed on 16 March 2026 for £975,000.", 1),
        ("Zoe Brandt signed the lease.", 1),
        ("Zoë Brandt signed on 16 May 2026.", 1),
        ("Zoë Brandt signed for £957k.", 1),
    ];
    let mut report = answer(text, &claims, &[]);
    let text_of = |_: &str| Some(text.chars().collect::<Vec<char>>());
    assert_eq!(
        claim_passages(&report.claims, &text_of)[&0],
        "[2] Zoë Brandt signed on 16 March 2026 for £975k.",
        "cut by characters, whatever stands before"
    );
    s1.answer_instructed(FACT_QUESTION, &yes(0.98));
    stub.refuse_chat();
    check(&app, &mut report, text, Checkers::from_routes(&routes, "p")).await;
    let marks: Vec<Option<&str>> = report.claims.iter().map(|c| c.support.as_deref()).collect();
    assert_eq!(
        marks,
        [
            None,
            Some(
                "Not stated by its sources: \"Zoe Brandt signed the lease.\": its sources write Zoe Brandt as Zoë Brandt."
            ),
            Some(
                "Not stated by its sources: \"Zoë Brandt signed on 16 May 2026.\": 16 May 2026 is not in its sources."
            ),
            Some(
                "Not stated by its sources: \"Zoë Brandt signed for £957k.\": £957k is not in its sources."
            ),
        ]
    );
    let asked = s1
        .requests()
        .iter()
        .filter(|r| r.path == "/v1/systemone" && r.json()["questions"]["states"].is_object())
        .count();
    assert_eq!(asked, 1, "System One is asked of the one claim code passed");
}
