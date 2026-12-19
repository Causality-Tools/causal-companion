//! Runs driven end to end with scripted results: determinism, replay, retries, budgets and failures.

use cc_catalogue::Catalogued;

use crate::*;

pub(super) fn input(kind: TaskKind) -> RunInput {
    RunInput {
        task: Task {
            kind,
            text: "What led to the delay?".into(),
        },
        kind_open: false,
        open: None,
        named: None,
        budget: Budget::default(),
        material: vec![
            Material {
                kind: HandleKind::Evidence,
                key: "doc-1:120-180".into(),
                text: "The supplier missed the March delivery.".into(),
            },
            Material {
                kind: HandleKind::Edge,
                key: "n-a|CAUSED|n-b".into(),
                text: "The missed delivery caused the delay.".into(),
            },
            Material {
                kind: HandleKind::Page,
                key: "reference/overview.md".into(),
                text: "An overview of the project.".into(),
            },
        ],
        held: Vec::new(),
        tools: vec![],
        read_only: vec![],
        doubted: vec![],
        limits: Limits::default(),
        orientation: None,
        know_how: None,
        orientation_from: Vec::new(),
        orientation_none: None,
        route: RouteMode::Off,
        triage: TriageMode::Off,
        history: History::default(),
        follow_up: FollowUp::default(),
        harness: Assembled::default(),
        lessons: Vec::new(),
        profile: Vec::new(),
        skills: Vec::new(),
        angles: Angles::default(),
        callable: Vec::new(),
        acts: Vec::new(),
        for_file_kinds: Vec::new(),
        editor_tools: Vec::new(),
        editor_kinds: Vec::new(),
        candidates: Vec::new(),
        candidates_left: Vec::new(),
        search_found_nothing: false,
        material_words: std::collections::BTreeMap::new(),
    }
}

pub(super) fn reply(id: EffectId, text: &str) -> EffectResult {
    EffectResult::Model {
        id,
        reply: ModelReply {
            moved: None,
            text: text.into(),
            meter: Meter {
                calls: 1,
                tokens: 500,
                millis: 1200,
                cached: 0,
                cached_tokens: 0,
            },
        },
    }
}

fn model_id(effects: &[Effect]) -> EffectId {
    effects.iter().find_map(Effect::id).expect("a model effect")
}

/// Drives a run, answering each model effect with the next scripted reply; returns the log.
fn drive(input: RunInput, replies: &[&str]) -> RunLog {
    drive_with(input, replies, |_, _| ToolOutput {
        text: String::new(),
        shown: vec![],
        meter: Meter::default(),
    })
}

/// As [`drive`], answering each tool effect with `tool(name, args)`; every ask is allowed.
fn drive_with(
    input: RunInput,
    replies: &[&str],
    tool: impl Fn(&str, &serde_json::Value) -> ToolOutput,
) -> RunLog {
    drive_full(input, replies, tool, |_| Answer::Allowed)
}

/// As [`drive_with`], answering each ask with `ask(tool)`.
fn drive_full(
    input: RunInput,
    replies: &[&str],
    tool: impl Fn(&str, &serde_json::Value) -> ToolOutput,
    ask: impl Fn(&str) -> Answer,
) -> RunLog {
    let mut run = Run::start(input.clone());
    let mut log = RunLog::new(input);
    let mut replies = replies.iter();
    loop {
        match run.next() {
            Next::Done(outcome) => {
                log.outcome = Some(outcome);
                return log;
            }
            Next::Effects(effects) => {
                let results: Vec<EffectResult> = effects
                    .iter()
                    .filter_map(|e| match e {
                        Effect::Model { id, .. } => {
                            Some(reply(*id, replies.next().copied().unwrap_or("{}")))
                        }
                        Effect::Tool { id, name, args, .. } => Some(EffectResult::Tool {
                            id: *id,
                            output: tool(name, args),
                        }),
                        Effect::Ask { id, tool, .. } => Some(EffectResult::Asked {
                            id: *id,
                            answer: ask(tool),
                        }),
                        Effect::Decide { id, .. } => Some(EffectResult::Decided {
                            id: *id,
                            decision: Decision::Absent,
                        }),
                        Effect::Emit(_) | Effect::Record(_) => None,
                    })
                    .collect();
                run.feed(results.clone());
                log.turns.push(Turn { effects, results });
            }
        }
    }
}

pub(super) const GOOD: &str = r#"{"claims":[{"text":"The supplier missed the March delivery, which caused the delay.","cites":["ev_1","E1"]}],"caveats":[]}"#;

#[test]
fn the_same_input_asks_byte_identical_effects() {
    let mut a = Run::start(input(TaskKind::Answer));
    let mut b = Run::start(input(TaskKind::Answer));
    let (ea, eb) = (a.next(), b.next());
    let ja = serde_json::to_string(&ea).expect("effects serialise");
    let jb = serde_json::to_string(&eb).expect("effects serialise");
    assert_eq!(ja, jb);
    assert!(ja.contains("[ev_1] The supplier missed"));
    assert!(ja.contains("[P1] (orientation)"));
    assert!(ja.contains("Budget for the whole run: 40 model calls and 400000 tokens."));
}

/// S246: a count of one is worded as one, and any other count reads as it always did, so a repeated
/// run asks the same requests and replays from the cache.
#[test]
fn a_count_of_one_is_worded_as_one_and_any_other_reads_as_before() {
    let words = |calls: u32, tokens: u64| {
        Budget {
            calls,
            tokens,
            ..Budget::default()
        }
        .stated_in_words()
    };
    assert_eq!(
        words(1, 1),
        "Budget for the whole run: 1 model call and 1 token."
    );
    assert_eq!(
        words(1, 9000),
        "Budget for the whole run: 1 model call and 9000 tokens."
    );
    assert_eq!(
        words(40, 400_000),
        "Budget for the whole run: 40 model calls and 400000 tokens."
    );
    assert_eq!(
        words(0, 2),
        "Budget for the whole run: 0 model calls and 2 tokens."
    );
    assert_eq!(counted(1, "minute", "minutes"), "1 minute");
    assert_eq!(counted(12, "minute", "minutes"), "12 minutes");
}

#[test]
fn an_answer_run_delivers_verified_and_its_log_replays_from_json() {
    let log = drive(input(TaskKind::Answer), &[GOOD]);
    let Some(Outcome::Delivered { verification, .. }) = &log.outcome else {
        panic!("expected a delivery, got {:?}", log.outcome);
    };
    assert!(verification.verified);

    let json = serde_json::to_string(&log).expect("the log serialises");
    let back: RunLog = serde_json::from_str(&json).expect("the log reads back");
    assert_eq!(back, log);
    assert_eq!(replay(&back), Ok(log.outcome.clone().expect("an outcome")));
}

/// What a run spent is read back from its log as the run counted it, the tokens of calls answered from
/// the response cache kept apart (S092).
#[test]
fn a_runs_log_says_what_it_spent_its_cached_tokens_apart() {
    let mut log = drive(input(TaskKind::Answer), &[GOOD]);
    let models = log
        .turns
        .iter()
        .flat_map(|t| &t.results)
        .filter(|r| matches!(r, EffectResult::Model { .. }))
        .count() as u32;
    assert!(models > 0);
    let spent = log.spent();
    assert_eq!(
        (spent.calls, spent.tokens, spent.cached, spent.cached_tokens),
        (models, 500 * u64::from(models), 0, 0)
    );
    let mut run = Run::start(log.input.clone());
    for t in &log.turns {
        let _ = run.next();
        run.feed(t.results.clone());
    }
    assert_eq!(run.spent(), spent, "as the run counted it");
    // One call answered from the cache: its tokens count among the tokens and among the cached tokens.
    if let Some(EffectResult::Model { reply, .. }) = log.turns[0].results.first_mut() {
        reply.meter.cached = 1;
        reply.meter.cached_tokens = reply.meter.tokens;
    }
    let again = log.spent();
    assert_eq!(
        (again.tokens, again.cached, again.cached_tokens),
        (spent.tokens, 1, 500)
    );
    let old: Meter =
        serde_json::from_str(r#"{"calls":1,"tokens":9,"millis":0}"#).expect("an old meter");
    assert_eq!(
        old.cached_tokens, 0,
        "a meter logged before S092 reads back"
    );
}

#[test]
fn a_replay_that_asks_other_effects_is_refused() {
    let mut log = drive(input(TaskKind::Answer), &[GOOD]);
    log.input.task.text = "Something else?".into();
    let e = replay(&log).expect_err("the prompt changed");
    assert_eq!(e, CoreError::ReplayMismatch { turn: 0 });
    assert_eq!(e.entry().problem, "core/replay-mismatch");
}

#[test]
fn a_claim_citing_a_codex_page_or_an_unseen_handle_is_dropped_after_the_repair() {
    let bad = r#"{"claims":[{"text":"Overview says so.","cites":["P1"]},{"text":"Also this.","cites":["ev_7"]}],"caveats":[]}"#;
    let log = drive(input(TaskKind::Answer), &[bad, bad]);
    let Some(Outcome::Delivered {
        delivery, dropped, ..
    }) = &log.outcome
    else {
        panic!("expected a delivery");
    };
    assert!(delivery.claims().is_empty());
    assert_eq!(dropped[0].problems[0].why, Unsupported::CodexPage);
    assert_eq!(dropped[1].problems[0].why, Unsupported::NotShown);
    assert_eq!(
        delivery.caveats()[1],
        "Left out because nothing read backs it (it cited a source the run was never shown): Also this."
    );
}

#[test]
fn an_unreadable_delivery_is_retried_once_with_the_validators_words_then_fails() {
    let mut run = Run::start(input(TaskKind::Answer));
    let Next::Effects(first) = run.next() else {
        panic!("effects expected");
    };
    run.feed(vec![reply(model_id(&first), "not json")]);
    let Next::Effects(second) = run.next() else {
        panic!("a retry expected");
    };
    let retry = serde_json::to_string(&second).expect("serialises");
    assert!(retry.contains("did not fit the form"));
    run.feed(vec![reply(model_id(&second), "still not json")]);
    let Next::Done(Outcome::Failed { failure }) = run.next() else {
        panic!("a failure expected");
    };
    assert_eq!(failure.problem, "core/delivery-unreadable");
    assert!(
        failure
            .message
            .starts_with("The model's final answer did not fit its form")
    );
}

#[test]
fn a_fill_run_delivers_a_checked_document() {
    let doc = r#"{"title":"The delay","sections":[{"heading":"Cause","claims":[{"text":"The delivery was missed.","cites":["ev_1"]}]}],"caveats":[]}"#;
    let log = drive(input(TaskKind::Fill), &[doc]);
    assert!(matches!(
        log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Document { .. },
            ref verification,
            ..
        }) if verification.verified
    ));
}

#[test]
fn a_run_past_a_ceiling_ends_over_budget_with_no_delivery() {
    let mut i = input(TaskKind::Answer);
    i.budget.calls = 1;
    let log = drive(i, &["not json"]);
    assert!(matches!(
        log.outcome,
        Some(Outcome::OverBudget {
            ceiling: Ceiling::Calls,
            ..
        })
    ));
}

#[test]
fn a_failed_model_call_ends_the_run_with_its_words() {
    let mut run = Run::start(input(TaskKind::Answer));
    let Next::Effects(e) = run.next() else {
        panic!("effects expected");
    };
    let failure = Failure {
        problem: "models/host-lost".into(),
        message: "The model host stopped answering.".into(),
        next_step: "Check the host is on.".into(),
    };
    run.feed(vec![EffectResult::Failed {
        id: model_id(&e),
        failure: failure.clone(),
    }]);
    // Nothing was found to quote in the answer's place (S445), so the failure is the run's.
    let mut next = run.next();
    if next == Next::Effects(Vec::new()) {
        run.feed(Vec::new());
        next = run.next();
    }
    assert_eq!(next, Next::Done(Outcome::Failed { failure }));
}

#[test]
fn feeding_without_the_awaited_result_fails_visibly() {
    let mut run = Run::start(input(TaskKind::Answer));
    let _ = run.next();
    run.feed(vec![]);
    let Next::Done(Outcome::Failed { failure }) = run.next() else {
        panic!("a failure expected");
    };
    assert_eq!(failure.problem, "core/missing-result");
    assert_eq!(
        failure.message,
        "The run stopped because a step's result never came back."
    );
}

#[test]
fn a_tool_output_shows_handles_never_keys_and_enters_the_ledger() {
    let mut book = HandleBook::new();
    let mut ledger = Ledger::new();
    let out = ToolOutput {
        text: "{0} supplier --CAUSED--> {1} delay ({2}) {{literal}}".into(),
        shown: vec![
            Shown {
                kind: HandleKind::Node,
                key: "n-a".into(),
            },
            Shown {
                kind: HandleKind::Node,
                key: "n-b".into(),
            },
            Shown {
                kind: HandleKind::Edge,
                key: "n-a|CAUSED|n-b".into(),
            },
        ],
        meter: Meter::default(),
    };
    let text = render_output(&mut book, &mut ledger, &out);
    assert_eq!(text, "N1 supplier --CAUSED--> N2 delay (E1) {literal}");
    assert!(ledger.contains(&Handle::parse("E1")));
    assert_eq!(ledger.len(), 3);
}

#[test]
fn a_step_with_no_reason_records_no_reason_given() {
    let r = StepRecord::new(2, Operation::Act, None, "  ");
    assert_eq!(r.reason, NO_REASON);
    assert_eq!(r.after, Some(1));
}

mod angles;
mod approvals;
mod catalogue;
mod change;
mod chat;
mod coverage;
mod direct;
mod doubt;
mod fit;
mod gate;
mod harness;
mod investigate;
mod kinds;
mod lookups;
mod parts;
mod pick;
mod quick;
mod research;
mod route;
mod stands;
mod start;
mod tool_loop;
mod triage;

#[test]
fn a_delivery_with_no_claims_says_there_is_no_answer_not_that_every_claim_is_backed() {
    let outcome = Outcome::Delivered {
        delivery: Delivery::Answer {
            claims: Vec::new(),
            caveats: vec!["Part 1 of the question is not answered.".into()],
        },
        verification: Verification {
            checked: true,
            verified: true,
            claims: Vec::new(),
            judged: None,
            warnings: Vec::new(),
        },
        dropped: Vec::new(),
        cut_short: None,
        reading: Reading::default(),
    };
    assert_eq!(
        outcome.words(),
        "Done, with no answer: nothing the run read backs one, and the caveats say what is missing."
    );
}
