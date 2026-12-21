//! Story S443: the person's Stop and the run's budget reach the support check. Stopped, it ends
//! between facts, gives up the call it is waiting on, and says how many claims it checked; the
//! rest read "not checked", never stated. Its calls to the chat model count in the run's budget,
//! and past a ceiling it ends the same way, naming the ceiling. In a map, a Stop reaches a request
//! for spans too. The chat model and System One are stubs, and the passages are invented.

use super::typed_facts::{NOTICE, answer, check, hosts, states};
use super::*;
use crate::support::{CHECK_STOPPED, Checkers, Ending};

const OPENING: &str = "The opening moved to 16 May 2026.";
const BOARD: &str = "The board met on 3 March 2026.";
const STATED: &str = r#"{"stated":true,"why":""}"#;

fn budget(calls: u32) -> cc_core::Budget {
    cc_core::Budget {
        calls,
        ..cc_core::Budget::default()
    }
}

fn now() -> std::time::Instant {
    std::time::Instant::now()
}

fn spent(calls: u32) -> cc_core::Meter {
    cc_core::Meter {
        calls,
        ..cc_core::Meter::default()
    }
}

/// Stopped before it starts, the check asks no model anything and says so. Stopped while it waits
/// on the chat model's judgement of one fact, it gives that call up at once: the claim System One
/// had cleared stays stated, the other reads not checked, and the check says how far it came.
#[tokio::test(flavor = "current_thread")]
async fn a_stop_ends_the_check_between_facts_and_the_rest_read_not_checked() {
    let t = TempDir::new("app-s443-stop").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    states(&s1, OPENING, 0.98);
    states(&s1, BOARD, 0.5);

    let cancel = cc_host::Cancel::new();
    cancel.cancel();
    let decisions = s1.requests().len();
    let mut report = answer(NOTICE, &[(OPENING, 0), (BOARD, 1)], &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p")
            .map(|c| c.until(Ending::new(&cancel, budget(40), spent(3), now()))),
    )
    .await;
    assert_eq!(chat, Vec::<String>::new());
    assert_eq!(
        s1.requests().len(),
        decisions,
        "System One is asked nothing"
    );
    // No claim was checked, so none is taken as checked: each is open, and none goes into a
    // document as a supported claim (arc F2's review).
    for c in &report.claims {
        assert_eq!(
            c.open.as_deref(),
            Some("Not checked against its sources: the check was stopped."),
            "{c:?}"
        );
    }
    assert!(crate::work::supported_claims(&report).0.is_empty());
    let s = report.support.expect("the check's report");
    assert!(!s.ran());
    assert_eq!(
        s.words(),
        "Not checked fact by fact: the check was stopped."
    );

    // Stopped a moment into the chat model's judgement of the second claim, which it would have
    // taken five seconds over.
    stub.script_chat(ChatScript::answer(STATED).delayed(5_000));
    let cancel = cc_host::Cancel::new();
    let mut report = answer(NOTICE, &[(OPENING, 0), (BOARD, 1)], &[]);
    let chats = super::pick::chats(&stub);
    let began = std::time::Instant::now();
    let checking = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p")
            .map(|c| c.until(Ending::new(&cancel, budget(40), spent(3), now()))),
    );
    // Stopped once the chat model has the judgement, and no sooner: never at a fixed time, which a
    // busy machine may reach before the first claim is cleared.
    let stopping = async {
        for _ in 0..500 {
            if super::pick::chats(&stub) > chats {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        cancel.cancel();
    };
    let (chat, ()) = tokio::join!(checking, stopping);
    assert!(
        began.elapsed() < std::time::Duration::from_secs(3),
        "the call was given up: {:?}",
        began.elapsed()
    );
    assert_eq!(
        super::pick::chats(&stub) - chats,
        1,
        "the one judgement it was waiting on"
    );
    assert_eq!(chat, Vec::<String>::new(), "given up, so none was answered");
    assert_eq!(report.claims[0].support, None, "cleared before the stop");
    assert_eq!(
        report.claims[1].open.as_deref(),
        Some("Not checked against its sources: the check was stopped.")
    );
    let s = report.support.expect("the check ran in part");
    assert_eq!((s.stated, s.unchecked, s.marked), (1, 1, 0), "{s:?}");
    assert_eq!(
        s.words(),
        "Checked fact by fact against their sources: 1 of 2 claims stated, 1 with a fact that could not be checked. The check was stopped: 1 of 2 claims checked."
    );
    assert_eq!(CHECK_STOPPED, "the check was stopped");
}

/// The check's calls to the chat model count in the run's budget: with room for one more call,
/// one fact is judged, and the others read not checked, the ceiling named.
#[tokio::test(flavor = "current_thread")]
async fn past_the_runs_ceiling_the_check_ends_the_same_way_and_names_the_ceiling() {
    let t = TempDir::new("app-s443-budget").expect("temp");
    let (app, stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    const THIRD: &str = "The board met in spring.";
    for claim in [OPENING, BOARD, THIRD] {
        states(&s1, claim, 0.5);
    }
    for _ in 0..3 {
        stub.script_chat(ChatScript::answer(STATED));
    }
    let cancel = cc_host::Cancel::new();
    let mut report = answer(NOTICE, &[(OPENING, 0), (BOARD, 1), (THIRD, 1)], &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p")
            .map(|c| c.until(Ending::new(&cancel, budget(5), spent(4), now()))),
    )
    .await;
    assert_eq!(chat, ["judge-fact"], "one call, the run's last");
    let s = report.support.expect("the check ran in part");
    assert_eq!((s.stated, s.unchecked), (1, 2), "{s:?}");
    assert_eq!(
        s.note.as_deref(),
        Some("The run reached its ceiling of model calls: 1 of 3 claims checked.")
    );
    let not_checked = report
        .claims
        .iter()
        .filter(|c| {
            c.open.as_deref()
                == Some(
                    "Not checked against its sources: the run reached its ceiling of model calls.",
                )
        })
        .count();
    assert_eq!(not_checked, 2);

    // A run that ended at its ceiling leaves the check nothing to ask.
    let mut report = answer(NOTICE, &[(OPENING, 0)], &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p")
            .map(|c| c.until(Ending::new(&cancel, budget(5), spent(5), now()))),
    )
    .await;
    assert_eq!(chat, Vec::<String>::new());
    assert_eq!(
        report.support.expect("the check's report").words(),
        "Not checked fact by fact: the run reached its ceiling of model calls."
    );

    // Time is the clock's since the run began, never the times of calls that ran side by side
    // added up: a run whose eight readers each took minutes of a half hour it waited five of has
    // not reached its ceiling, and its facts are checked.
    let added_up = cc_core::Meter {
        millis: 40 * 60 * 1000,
        ..cc_core::Meter::default()
    };
    stub.drop_chat_scripts();
    stub.script_chat(ChatScript::answer(STATED).delayed(40));
    let mut report = answer(NOTICE, &[(BOARD, 1)], &[]);
    // The run's spans count the check's call to the chat model as time in the models (S449).
    let spans = std::sync::Arc::new(crate::spans::Spans::default());
    let none = cc_models::DecisionSpent::default();
    spans.start(std::time::Duration::ZERO, &none);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p").map(|c| {
            c.until(Ending::new(
                &cancel,
                cc_core::Budget::default(),
                added_up,
                now(),
            ))
            .spanned(spans.clone())
        }),
    )
    .await;
    let made = spans.made(std::time::Duration::ZERO, &none);
    assert!(made[0].model_ms >= 40, "{made:?}");
    assert_eq!(chat, ["judge-fact"], "the fact is checked");
    // A run that began longer ago than its time allows leaves the check nothing to ask.
    let long_ago = now()
        .checked_sub(std::time::Duration::from_secs(31 * 60))
        .expect("a time before now");
    let mut report = answer(NOTICE, &[(OPENING, 0)], &[]);
    let chat = check(
        &app,
        &mut report,
        NOTICE,
        Checkers::from_routes(&routes, "p").map(|c| {
            c.until(Ending::new(
                &cancel,
                cc_core::Budget::default(),
                cc_core::Meter::default(),
                long_ago,
            ))
        }),
    )
    .await;
    assert_eq!(chat, Vec::<String>::new());
    assert_eq!(
        report.support.expect("the check's report").words(),
        "Not checked fact by fact: the run reached its ceiling of time."
    );
}

/// In a map, a Stop reaches a request for spans: one already stopped is never sent, and one the
/// host is holding is given up within the map's look, not waited out.
#[tokio::test(flavor = "current_thread")]
async fn a_stop_reaches_a_maps_request_for_spans() {
    let t = TempDir::new("app-s443-locate").expect("temp");
    let (app, _stub, s1) = hosts(&t).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let model = routes
        .decision_model(Some("p"))
        .expect("a decision model")
        .for_task("locate");
    let sent = || {
        s1.requests()
            .iter()
            .filter(|q| q.path == "/v1/systemone")
            .count()
    };

    let before = sent();
    let stopped = crate::work::locate_watched(&model, NOTICE, "when the board met", || true).await;
    assert_eq!(stopped.err(), Some(crate::work::stopped_entry()));
    assert_eq!(sent(), before, "never sent");

    // Held by its host for five seconds, and stopped a moment in: sent, then given up as stopped.
    s1.hold("/v1/systemone", 5_000);
    let began = std::time::Instant::now();
    let stop = || began.elapsed() >= std::time::Duration::from_millis(200);
    let stopped = crate::work::locate_watched(&model, NOTICE, "when the board met", stop).await;
    assert_eq!(stopped.err(), Some(crate::work::stopped_entry()));
    assert_eq!(sent(), before + 1, "sent once, then given up");
    assert!(
        began.elapsed() < std::time::Duration::from_secs(3),
        "given up, not waited out: {:?}",
        began.elapsed()
    );
}
