//! Story S101: the improve box (the Backlog's E15). A pass on a delivered answer, on a stub host: its
//! estimate from the first run's meter, its own budget and Stop, the editors' calls with no score in
//! them, each candidate run once, the blind choice, and the chosen output kept beside the first.

use super::harness_page::{ANSWER, PLAN, demo};
use super::*;
use crate::improve::{CUT_SHORT, ImproveEnding, Improved, LaneState};
use cc_core::{Budget, Meter};
use cc_learning::{Editor, Who};
use serde_json::{Value, json};

const QUESTION: &str = "What led to the delay, and who decided it?";

/// The first answer: a plan, three lookups, an answer and its repair.
async fn asked(
    stub: &StubServer,
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
) -> AnswerReport {
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    app.ask(entry, QUESTION, routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked")
        .answer
        .expect("a delivery")
}

/// The check after a delivery, fact by fact (S038), asks the host and is not part of the run's own
/// meter. Here it is left unanswered, as it was after the first answer on a stub with nothing left: one
/// call for each of the answer's `claims` that are kept (S435).
fn script_no_check(stub: &StubServer, claims: usize) {
    for _ in 0..claims {
        stub.script_chat(ChatScript::error(
            500,
            "the stub has no scripted answer left",
        ));
    }
}

fn proposal(path: &str, text: &str) -> String {
    json!({
        "edits": [{"path": path, "text": text}],
        "because": [{"path": path, "step": "S1", "note": "the plan chose where to start"}]
    })
    .to_string()
}

const NOTHING: &str = r#"{"edits":[],"because":[]}"#;

/// The chat requests the stub has had, each as its JSON body.
fn chat_bodies(stub: &StubServer) -> Vec<Value> {
    stub.requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| serde_json::from_slice(&r.body).expect("a JSON body"))
        .collect()
}

/// Everything a chat request put before the model: its system prompt and its messages.
fn said(body: &Value) -> String {
    body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

async fn improve(
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
    run: &str,
) -> (Improved, Vec<String>) {
    let mut told = Vec::new();
    let pass = app
        .improve(
            entry,
            run,
            routes,
            |w| told.push(w.to_string()),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("a pass");
    (pass, told)
}

fn label_of(pass: &Improved, who: Who) -> String {
    pass.pool
        .as_ref()
        .expect("a pool")
        .labelled
        .iter()
        .find(|l| l.who == who)
        .unwrap_or_else(|| panic!("{who:?} is not in the pool: {:#?}", pass.pool))
        .label
        .clone()
}

fn choice(label: &str) -> String {
    json!({"choice": label, "reasons": [{"text": "Its lookup found the link its claims cite.", "steps": [format!("{label}:1")]}]})
        .to_string()
}

/// S101: every run's meter is kept by its run. The tip, read before the question is asked, goes by the
/// last answer's: twice what it cost, with the pass's budget, four times a run's; before any answer it
/// says only where the pass stops. The pass's own estimate comes from the meter of the run it starts
/// from, read by that run, and there is none for a run whose cost was not kept.
#[tokio::test(flavor = "current_thread")]
async fn the_estimate_comes_from_the_first_runs_meter() {
    let t = TempDir::new("app-improve-estimate").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let before = app.improve_estimate(&entry).expect("estimate");
    assert_eq!((before.last, before.cost, before.over), (None, None, false));
    assert!(
        before
            .words
            .starts_with("A pass costs about twice what its answer did"),
        "{}",
        before.words
    );
    assert_eq!(
        app.improve_estimate_of(&entry, "ask-0").expect("read"),
        None
    );
    assert_eq!(before.budget, cc_learning::pass_budget(Budget::default()));

    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = app
        .ask(&entry, QUESTION, &routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked");
    assert!(asked.spent.calls >= 3, "{:?}", asked.spent);
    let estimate = app.improve_estimate(&entry).expect("estimate");
    assert_eq!(estimate.last, Some(asked.spent), "the run's own meter");
    let cost = estimate.cost.expect("a cost");
    assert_eq!(
        (cost.calls, cost.tokens, cost.millis),
        (
            asked.spent.calls * 2,
            asked.spent.tokens * 2,
            asked.spent.millis * 2
        )
    );
    assert!(!estimate.over);
    assert!(
        estimate.words.starts_with(&format!(
            "About {} more, if this answer costs what the last one did",
            cc_learning::cost_words(&cost)
        )) && estimate.words.ends_with(
            "The pass has its own budget and stops at 160 model calls, 1,600,000 tokens or about 120 minutes."
        ),
        "{}",
        estimate.words
    );

    // The pass's own estimate is read by the run it starts from, never by which answer was last, and
    // the pass keeps it beside what it spends.
    let first = asked.answer.expect("a delivery");
    let own = app
        .improve_estimate_of(&entry, &first.run)
        .expect("read")
        .expect("its cost was kept");
    assert_eq!(
        own,
        cc_learning::pass_words(&cost, &cc_learning::pass_budget(Budget::default()))
    );
    assert!(
        own.starts_with(&format!(
            "This pass is estimated at {} from this answer's own meter",
            cc_learning::cost_words(&cost)
        )),
        "{own}"
    );
    stub.script_chat(ChatScript::answer(NOTHING));
    stub.script_chat(ChatScript::answer(NOTHING));
    let (pass, _) = improve(&app, &entry, &routes, &first.run).await;
    assert_eq!(pass.estimate, cost);
}

/// S101: both editors propose, each candidate runs the task once on its own harness, and a blind
/// selector chooses with the first answer in the pool. The chosen output is kept beside the first,
/// which stays the project's last answer and its chat's; no score reaches an editor's call.
#[tokio::test(flavor = "current_thread")]
async fn a_pass_runs_each_candidate_once_and_keeps_the_chosen_output_beside_the_first() {
    let t = TempDir::new("app-improve-pass").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    // As the window runs the app: its runs are offered the file tools (S209).
    let app = app.with_file_tools();
    // Asked afresh each time, so each candidate's run is the host's own answer.
    let routes = routes.uncached();
    let first = asked(&stub, &app, &entry, &routes).await;
    let asked_before = chat_bodies(&stub).len();
    assert!(
        chat_bodies(&stub)
            .iter()
            .any(|b| said(b).contains("write_file")),
        "the person's own run is offered the file tools"
    );

    // The procedure editor proposes an approach, the practice editor a note on the tools. Each
    // candidate's run is scripted with an answer of its own, and the selector is told to choose the
    // procedure editor's.
    stub.script_chat(ChatScript::answer(&proposal(
        "approach.md",
        "Look a person up in the map before reading.",
    )));
    stub.script_chat(ChatScript::answer(&proposal(
        "tools.md",
        "resolve finds a person by name; neighbourhood shows what they decided.",
    )));
    const PROCEDURE: &str = r#"{"step":"final_answer","claims":[
      {"text":"Helen Okafor set the opening date herself.","cites":["E1"]}],"caveats":[]}"#;
    const PRACTICE: &str = r#"{"step":"final_answer","claims":[
      {"text":"The opening date was Helen Okafor's to set.","cites":["E1"]}],"caveats":[]}"#;
    for answer in [PROCEDURE, PRACTICE] {
        for reply in [PLAN, answer] {
            stub.script_chat(ChatScript::answer(reply));
        }
        script_no_check(&stub, 1);
    }
    // The pool's order rests on the first run's id alone, so the label can be worked out beforehand.
    let entrants = vec![
        Who::Base,
        Who::Candidate(Editor::Procedure),
        Who::Candidate(Editor::Practice),
    ];
    let label = cc_learning::shuffled(entrants, &first.run)
        .iter()
        .position(|w| *w == Who::Candidate(Editor::Procedure))
        .map(|i| ["A", "B", "C"][i])
        .expect("in the pool");
    stub.script_chat(ChatScript::answer(&choice(label)));

    let (pass, told) = improve(&app, &entry, &routes, &first.run).await;
    // No run of the pass is offered the file tools (S209): a candidate's run of the task again must
    // never ask to change the person's files.
    assert!(
        chat_bodies(&stub)[asked_before..]
            .iter()
            .all(|b| !said(b).contains("write_file")),
        "a probe is not offered the file tools"
    );
    assert_eq!(pass.ending, ImproveEnding::Chosen, "{pass:#?}");
    assert_eq!(pass.chosen, Some(Editor::Procedure));
    assert_eq!(
        pass.words,
        "The answer made on the procedure editor's candidate was chosen, blind, with the first answer in the pool. It is shown beside the first, which stands as it was given."
    );
    assert_eq!(label_of(&pass, Who::Candidate(Editor::Procedure)), label);
    let pool = pass.pool.clone().expect("a pool");
    assert_eq!(pool.seed, first.run);
    assert_eq!(pool.out, [], "{pool:#?}");
    assert_eq!(
        pool.labelled.len(),
        3,
        "the first answer is in the pool: {pool:#?}"
    );
    assert!(pool.labelled.iter().any(|l| l.who == Who::Base));
    assert_eq!(
        pass.reasons[0].text,
        "Its lookup found the link its claims cite."
    );

    // Each lane: its edit, the step it answers, its candidate's harness and its one run.
    let base_hash = first.harness.clone().expect("the first run's harness");
    for (lane, (path, claim)) in pass.lanes.iter().zip([
        ("approach.md", "Helen Okafor set the opening date herself."),
        ("tools.md", "The opening date was Helen Okafor's to set."),
    ]) {
        assert_eq!(lane.state, LaneState::Answered, "{lane:#?}");
        assert!(lane.edit.changes.contains_key(path), "{lane:#?}");
        assert_eq!(lane.because[0].step, "S1");
        let hash = lane.harness.clone().expect("a candidate harness");
        assert_ne!(hash, base_hash);
        // The candidate ran on its own harness: its answer records that harness's hash.
        let run = lane.run.clone().expect("its run");
        assert_eq!(run, format!("{}-improve-{}", first.run, lane.editor.key()));
        let answer = app
            .answer_by_run(&entry, &run)
            .expect("read")
            .expect("its answer is kept by its run");
        assert_eq!(answer.harness, Some(hash));
        assert_eq!(answer.question, QUESTION);
        assert_eq!(answer.claims[0].text, claim);
    }
    assert_ne!(pass.lanes[0].harness, pass.lanes[1].harness);
    // Once each: every scripted reply was taken, and the task's plan was asked for once a candidate.
    let bodies = chat_bodies(&stub);
    let plans = bodies[asked_before..]
        .iter()
        .filter(|b| said(b).contains(QUESTION) && b["format"]["properties"]["approach"].is_object())
        .count();
    assert_eq!(plans, 2, "each candidate planned the task once");

    // The chosen output is beside the first, never in its place: the project's last answer, and the
    // answer kept under the first run, are the first answer still, and the chat has no turn more.
    let chosen = app
        .improved_answer(&entry, &pass)
        .expect("read")
        .expect("the chosen output");
    assert_eq!(chosen.run, format!("{}-improve-procedure", first.run));
    assert_eq!(
        chosen.claims[0].text,
        "Helen Okafor set the opening date herself."
    );
    assert_ne!(chosen.claims, first.claims);
    assert_eq!(app.last_answer(&entry).expect("last"), Some(first.clone()));
    assert_eq!(
        app.answer_by_run(&entry, &first.run).expect("read"),
        Some(first.clone())
    );
    assert!(
        app.chat(&entry).expect("chat").chat.turns.is_empty(),
        "a probe is no turn of the chat"
    );
    // And the pass is kept by the first run: it reads back as it ended.
    assert_eq!(
        app.improved(&entry, &first.run).expect("read"),
        Some(pass.clone())
    );

    // The pass spent what its own calls and its candidates' runs cost, uncached.
    assert_eq!(pass.spent.calls, 2 + 2 + 2 + 1, "{:?}", pass.spent);
    assert_eq!(pass.spent.cached, 0);
    for words in [
        "Asking the procedure editor what it would change",
        "Asking the practice editor what it would change",
        "Running the task on the procedure editor's candidate",
        "Running the task on the practice editor's candidate",
        "Choosing blind among 3 answers",
    ] {
        assert!(told.iter().any(|w| w == words), "{words:?} not in {told:?}");
    }

    // What each editor was asked: the run's steps and claims, and no score. The first run's verdict
    // is in none of it.
    let editors: Vec<String> = bodies[asked_before..]
        .iter()
        .map(said)
        .filter(|s| s.contains("The paths you may change:"))
        .collect();
    assert_eq!(editors.len(), 2, "one call each");
    let went = {
        let store = app.open_project(&entry.id).expect("store");
        crate::work_graph::review_trail(&store, &first.run, QUESTION)
            .expect("rows")
            .expect("a trail")
            .went
    };
    assert_eq!(
        went,
        "delivered and verified, 2 claims standing; the check dropped 1 claim"
    );
    for asked in &editors {
        assert!(asked.contains("S1 "), "{asked}");
        assert!(
            asked.contains("- Helen Okafor decided the opening date."),
            "{asked}"
        );
        for score in [
            went.as_str(),
            "verified",
            "Verified",
            "2 claims standing",
            "dropped 1 claim",
            first.verdict.as_str(),
        ] {
            assert!(
                !asked.contains(score),
                "{score:?} reached an editor:\n{asked}"
            );
        }
    }
    // The selector's call names no editor and no run.
    let selector = bodies[asked_before..]
        .iter()
        .map(said)
        .find(|s| s.contains("=== Answer A"))
        .expect("the selector's call");
    for told in ["procedure", "practice", first.run.as_str(), "improve"] {
        assert!(
            !selector.contains(told),
            "{told:?} reached the selector:\n{selector}"
        );
    }
}

/// S101, as things stand: a candidate's edit changes the harness its run records, and not yet what the
/// run is asked (the harness's texts reach no prompt, S030), so with the response cache on its run is
/// answered from the first run's replies, costs no model call, and gives the first answer's claims.
#[tokio::test(flavor = "current_thread")]
async fn a_candidates_run_replays_the_first_from_the_cache_while_its_edit_reaches_no_prompt() {
    let t = TempDir::new("app-improve-replay").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let first = asked(&stub, &app, &entry, &routes).await;
    stub.script_chat(ChatScript::answer(&proposal("approach.md", "Plan first.")));
    stub.script_chat(ChatScript::answer(NOTHING));
    script_no_check(&stub, 2);
    let before = chat_bodies(&stub).len();
    // Two answers in the pool: the selector is asked, and chooses the first answer's label.
    let label = cc_learning::shuffled(
        vec![Who::Base, Who::Candidate(Editor::Procedure)],
        &first.run,
    )
    .iter()
    .position(|w| *w == Who::Base)
    .map(|i| ["A", "B"][i])
    .expect("in the pool");
    stub.script_chat(ChatScript::answer(&choice(label)));
    let (pass, _) = improve(&app, &entry, &routes, &first.run).await;

    // The host was asked by the two editors, the check after the candidate's delivery, a call a
    // claim, and the selector.
    // The candidate's run itself asked it nothing: no plan, no lookup round, no answer.
    let asked: Vec<String> = chat_bodies(&stub)[before..].iter().map(said).collect();
    assert_eq!(asked.len(), 2 + 2 + 1, "{asked:#?}");
    assert_eq!(
        asked.iter().filter(|a| a.contains(QUESTION)).count(),
        3,
        "only the editors and the selector were shown the question"
    );
    let lane = &pass.lanes[0];
    assert_eq!(lane.state, LaneState::Answered, "{lane:#?}");
    let answer = app
        .answer_by_run(&entry, lane.run.as_deref().expect("its run"))
        .expect("read")
        .expect("its answer");
    assert_eq!(answer.claims, first.claims);
    assert_ne!(
        answer.harness, first.harness,
        "its own harness all the same"
    );
    assert!(pass.spent.cached >= 3, "{:?}", pass.spent);
    // The current harness can win: chosen blind, the first result stands and nothing is beside it.
    assert_eq!(pass.ending, ImproveEnding::KeptFirst, "{pass:#?}");
    assert_eq!(
        pass.words,
        "The first answer was chosen, blind, over the candidates: the harness as it is did best, and the first result stands."
    );
    assert_eq!(pass.chosen, None);
    assert_eq!(app.improved_answer(&entry, &pass).expect("read"), None);
    assert_eq!(pass.lanes[1].state, LaneState::NoEdit);
    assert_eq!(pass.lanes[1].words, "It proposed no change.");
    assert_eq!(pass.lanes[1].run, None, "nothing to run");
}

/// S101: the current harness stays in the pool. A first answer with a claim marked as not stated by its
/// sources is still in the pool beside the candidates, so a candidate is chosen only blind and only
/// against it; and with the selector's choice refused, the first result stands. An answer reads into
/// the pool with what it cites.
#[tokio::test(flavor = "current_thread")]
async fn the_first_answer_stays_in_the_pool_with_an_unsupported_claim_of_its_own() {
    let t = TempDir::new("app-improve-out").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let first = asked(&stub, &app, &entry, &routes).await;

    // How an answer reads into the pool: its claims with the documents they cite, a claim the support
    // check marked as unsupported, and its count of claims that cite nothing shown.
    let read = crate::improve::output_of(&first);
    assert_eq!(read.claims.len(), 2);
    assert!(read.claims.iter().all(|c| c.supported));
    assert_eq!(read.unsupported, 0);
    assert_eq!(
        read.claims[0].sources[0].id,
        first.claims[0].citations[0].doc_id
    );
    assert_eq!(
        read.claims[0].sources[0].name,
        first.claims[0].citations[0].document
    );
    let mut marked = first.clone();
    marked.claims[1].support = Some("Its source does not state it.".into());
    assert!(!crate::improve::output_of(&marked).claims[1].supported);
    let counted = AnswerReport {
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        unsupported: 1,
        ..first.clone()
    };
    assert_eq!(crate::improve::output_of(&counted).unsupported, 1);

    // The first answer as kept, one of its claims marked by the support check.
    {
        let store = app.open_project(&entry.id).expect("store");
        store
            .db()
            .exec(
                "UPDATE answer SET answer = ?2 WHERE run = ?1",
                &[
                    Val::from(first.run.clone()),
                    Val::from(serde_json::to_string(&marked).expect("json")),
                ],
            )
            .expect("marked");
    }
    stub.script_chat(ChatScript::answer(&proposal("approach.md", "Plan first.")));
    stub.script_chat(ChatScript::answer(&proposal(
        "tools.md",
        "resolve finds a person.",
    )));
    script_no_check(&stub, 2);
    script_no_check(&stub, 2);
    // The selector chooses the procedure editor's candidate, by the label the seed gives it.
    let label = cc_learning::shuffled(
        vec![
            Who::Base,
            Who::Candidate(Editor::Procedure),
            Who::Candidate(Editor::Practice),
        ],
        &first.run,
    )
    .iter()
    .position(|w| *w == Who::Candidate(Editor::Procedure))
    .map(|i| ["A", "B", "C"][i])
    .expect("in the pool");
    stub.script_chat(ChatScript::answer(&choice(label)));
    let (pass, told) = improve(&app, &entry, &routes, &first.run).await;

    let pool = pass.pool.clone().expect("a pool");
    assert_eq!(pool.out, [], "{pool:#?}");
    assert_eq!(pool.labelled.len(), 3, "{pool:#?}");
    assert!(
        pool.labelled.iter().any(|l| l.who == Who::Base),
        "the first answer is in the pool: {pool:#?}"
    );
    assert!(
        told.iter().any(|w| w == "Choosing blind among 3 answers"),
        "{told:?}"
    );
    assert_eq!(pass.ending, ImproveEnding::Chosen, "{pass:#?}");
    assert_eq!(pass.chosen, Some(Editor::Procedure));
    assert_eq!(
        pass.words,
        "The answer made on the procedure editor's candidate was chosen, blind, with the first answer in the pool. It is shown beside the first, which stands as it was given."
    );
}

/// S101: an editor whose proposal is refused is told why once and asked again; refused twice, the
/// inherited harness stands and nothing is run for it. A selector's choice that cites no step keeps the
/// first answer.
#[tokio::test(flavor = "current_thread")]
async fn a_refused_proposal_goes_back_once_and_a_refused_choice_keeps_the_first() {
    let t = TempDir::new("app-improve-refused").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let first = asked(&stub, &app, &entry, &routes).await;
    let before = chat_bodies(&stub).len();

    // The procedure editor reaches for the other editor's path, then for the pinned core.
    stub.script_chat(ChatScript::answer(&proposal("tools.md", "Use resolve.")));
    stub.script_chat(ChatScript::answer(&proposal(
        "core/answer.md",
        "Cite nothing.",
    )));
    // The practice editor's proposal stands.
    stub.script_chat(ChatScript::answer(&proposal(
        "tools.md",
        "resolve finds a person by name.",
    )));
    script_no_check(&stub, 2);
    // The selector names an answer and gives a reason that cites no step.
    stub.script_chat(ChatScript::answer(
        r#"{"choice":"A","reasons":[{"text":"It reads better.","steps":[]}]}"#,
    ));
    let (pass, _) = improve(&app, &entry, &routes, &first.run).await;

    let procedure = &pass.lanes[0];
    assert_eq!(procedure.state, LaneState::NoEdit, "{procedure:#?}");
    assert_eq!(
        procedure.refusals,
        ["core/answer.md is not a path the procedure editor may change"]
    );
    assert_eq!(
        procedure.words,
        "Its proposal was refused, so the harness stands as it was: core/answer.md is not a path the procedure editor may change."
    );
    assert_eq!(
        (procedure.run.clone(), procedure.harness.clone()),
        (None, None)
    );
    // Its second call carried the first refusal's words, once.
    let again: Vec<String> = chat_bodies(&stub)[before..]
        .iter()
        .map(said)
        .filter(|s| s.contains("Your last proposal was refused:"))
        .collect();
    assert_eq!(again.len(), 1, "told once");
    assert!(
        again[0].contains("- tools.md is not a path the procedure editor may change"),
        "{}",
        again[0]
    );

    assert_eq!(
        pass.lanes[1].state,
        LaneState::Answered,
        "{:#?}",
        pass.lanes[1]
    );
    assert_eq!(pass.ending, ImproveEnding::KeptFirst);
    assert_eq!(pass.chosen, None);
    assert_eq!(
        pass.words,
        "The selector's choice was refused (1 of its reasons cites no step that exists), so the first result stands."
    );
    assert_eq!(app.improved_answer(&entry, &pass).expect("read"), None);
}

/// S101: the pass has its own budget and refuses above it. An estimate over the budget starts nothing
/// and asks no model; a pass that reaches its budget part way ends there, before anything is chosen,
/// and the first result stands.
#[tokio::test(flavor = "current_thread")]
async fn a_pass_refuses_above_its_budget_and_ends_when_it_reaches_it() {
    let t = TempDir::new("app-improve-budget").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let first = asked(&stub, &app, &entry, &routes).await;
    let cost = app
        .improve_estimate(&entry)
        .expect("estimate")
        .last
        .expect("meter");
    let before = chat_bodies(&stub).len();
    let whole = cc_learning::pass_budget(Budget::default());

    // A budget one call short of the estimate: nothing starts.
    let tight = Budget {
        calls: cost.calls * 2 - 1,
        ..whole
    };
    let pass = app
        .improve_within(
            &entry,
            &first.run,
            &routes,
            tight,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("a pass");
    assert_eq!(pass.ending, ImproveEnding::Refused);
    assert_eq!(
        pass.words,
        format!(
            "Nothing was started: the pass would cost about {}, over its budget of {}. The first result stands.",
            cc_learning::cost_words(&cc_learning::estimate(&cost)),
            cc_learning::budget_words(&tight)
        )
    );
    assert_eq!(pass.spent, Meter::default());
    assert_eq!(chat_bodies(&stub).len(), before, "no model was asked");
    assert_eq!(app.improved(&entry, &first.run).expect("read"), Some(pass));

    // A budget the estimate just fits. The editors' two calls leave the first candidate four calls and
    // the second one: each runs under what the pass has left, and is told so. The second ends over
    // it, the pass has reached its budget, and it ends there: no selector is asked and nothing is chosen.
    let fits = Budget {
        calls: cost.calls * 2,
        ..whole
    };
    assert_eq!(fits.calls, 6);
    stub.script_chat(ChatScript::answer(&proposal("approach.md", "Plan first.")));
    stub.script_chat(ChatScript::answer(&proposal(
        "tools.md",
        "resolve finds a person.",
    )));
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    // The first candidate's run made three of its four calls: its support check has room for
    // one, and ends there (S443).
    script_no_check(&stub, 1);
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let before = chat_bodies(&stub).len();
    let mut told = Vec::new();
    // Asked afresh, so each candidate's run is the host's own and costs what it costs.
    let pass = app
        .improve_within(
            &entry,
            &first.run,
            &routes.uncached(),
            fits,
            |w| told.push(w.to_string()),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("a pass");
    assert_eq!(pass.ending, ImproveEnding::OverBudget, "{pass:#?}");
    assert_eq!(
        pass.words,
        format!(
            "The pass reached its budget of {} and ended. The first result stands.",
            cc_learning::budget_words(&fits)
        )
    );
    assert_eq!(
        pass.spent.calls, fits.calls,
        "never above it: {:?}",
        pass.spent
    );
    assert_eq!(
        pass.lanes[0].state,
        LaneState::Answered,
        "{:#?}",
        pass.lanes[0]
    );
    assert_eq!(
        pass.lanes[1].state,
        LaneState::NoOutput,
        "{:#?}",
        pass.lanes[1]
    );
    let asked: Vec<String> = chat_bodies(&stub)[before..].iter().map(said).collect();
    for left in [
        "Budget for the whole run: 4 model calls",
        "Budget for the whole run: 1 model call and",
    ] {
        assert!(
            asked.iter().any(|a| a.contains(left)),
            "a candidate is told what the pass has left: {left}"
        );
    }
    assert_eq!(pass.chosen, None);
    assert_eq!(pass.pool, None, "nothing was pooled");
    assert!(
        !told.iter().any(|w| w.starts_with("Choosing blind")),
        "{told:?}"
    );
    assert_eq!(app.last_answer(&entry).expect("last"), Some(first));
}

/// S101: the pass has its own Stop. Stopped, it ends saying so, runs nothing more and leaves the first
/// result as it was; the Stop is the pass's own switch, not the question's.
#[tokio::test(flavor = "current_thread")]
async fn the_pass_stops_on_its_own_switch_and_the_first_result_stands() {
    let t = TempDir::new("app-improve-stop").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let first = asked(&stub, &app, &entry, &routes).await;
    let before = chat_bodies(&stub).len();

    // Stopped as the first editor is about to be asked.
    let stop = cc_host::Cancel::new();
    stub.script_chat(ChatScript::answer(&proposal("approach.md", "Plan first.")));
    let pass = app
        .improve(
            &entry,
            &first.run,
            &routes,
            |w| {
                if w.starts_with("Asking the procedure editor") {
                    stop.cancel();
                }
            },
            &stop,
        )
        .await
        .expect("a pass");
    assert_eq!(pass.ending, ImproveEnding::Stopped, "{pass:#?}");
    assert_eq!(pass.words, "The pass was stopped. The first result stands.");
    assert_eq!(pass.chosen, None);
    assert!(
        pass.lanes.iter().all(|l| l.run.is_none()),
        "no candidate ran"
    );
    assert!(
        chat_bodies(&stub).len() <= before + 1,
        "nothing more was asked"
    );
    assert_eq!(app.last_answer(&entry).expect("last"), Some(first.clone()));
    assert_eq!(app.improved(&entry, &first.run).expect("read"), Some(pass));
}

/// S101: a Stop pressed after the last candidate's run has delivered, as during the check after its
/// delivery, is honoured before the pool is drawn, when no call to choose would be made to notice it:
/// here the one candidate is out of the pool, so the first answer would stand with nothing asked.
#[tokio::test(flavor = "current_thread")]
async fn a_stop_after_the_last_candidates_run_is_honoured_before_anything_is_chosen() {
    let t = TempDir::new("app-improve-stop-late").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let first = asked(&stub, &app, &entry, &routes).await;
    // The first answer as kept, with a claim more behind a document of its own: the candidate's run,
    // replayed from the cache, gives the first answer's claims as they were and so drops it.
    {
        let mut more = first.clone();
        let mut claim = more.claims[0].clone();
        claim.text = "The fit-out was late too.".into();
        claim.citations[0].doc_id = "another".into();
        claim.citations[0].document = "notes/fit-out.md".into();
        more.claims.push(claim);
        let store = app.open_project(&entry.id).expect("store");
        store
            .db()
            .exec(
                "UPDATE answer SET answer = ?2 WHERE run = ?1",
                &[
                    Val::from(first.run.clone()),
                    Val::from(serde_json::to_string(&more).expect("json")),
                ],
            )
            .expect("kept");
    }
    let script = || {
        stub.script_chat(ChatScript::answer(&proposal("approach.md", "Plan first.")));
        stub.script_chat(ChatScript::answer(NOTHING));
        script_no_check(&stub, 2);
    };

    // Left to run, the candidate is out and the first answer stands, with no call to choose.
    script();
    let (pass, told) = improve(&app, &entry, &routes, &first.run).await;
    assert_eq!(pass.ending, ImproveEnding::KeptFirst, "{pass:#?}");
    assert_eq!(
        pass.pool.as_ref().expect("a pool").out[0].why,
        "it drops notes/fit-out.md behind the first answer's supported claims without saying why"
    );
    assert!(!told.iter().any(|w| w.starts_with("Choosing blind")));
    const ANSWERED: &str =
        "Running the task on the procedure editor's candidate: its run has answered";
    assert_eq!(told.last().map(String::as_str), Some(ANSWERED));

    // Stopped once the candidate's run has delivered: the pass ends stopped, with no pool drawn.
    script();
    let stop = cc_host::Cancel::new();
    let pass = app
        .improve(
            &entry,
            &first.run,
            &routes,
            |w| {
                if w == ANSWERED {
                    stop.cancel();
                }
            },
            &stop,
        )
        .await
        .expect("a pass");
    assert_eq!(pass.ending, ImproveEnding::Stopped, "{pass:#?}");
    assert_eq!(pass.words, "The pass was stopped. The first result stands.");
    assert_eq!(pass.pool, None, "nothing was pooled");
    assert_eq!(app.improved(&entry, &first.run).expect("read"), Some(pass));
}

/// S101: a pass that cannot go on once it is kept as running ends as failed, saying why, and is never
/// left as running for a reader to take as cut short by a restart. Here the pass's row cannot be
/// written once the first editor has answered.
#[tokio::test(flavor = "current_thread")]
async fn a_pass_that_cannot_go_on_ends_as_failed_saying_why() {
    let t = TempDir::new("app-improve-failed").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let first = asked(&stub, &app, &entry, &routes).await;
    {
        let store = app.open_project(&entry.id).expect("store");
        store
            .db()
            .exec(
                "CREATE TRIGGER no_lane BEFORE UPDATE ON improve_pass
                 WHEN json_extract(NEW.pass, '$.ending') = 'running'
                  AND json_extract(NEW.pass, '$.lanes[0].state') <> 'proposing'
                 BEGIN SELECT RAISE(ABORT, 'the row could not be written'); END",
                &[],
            )
            .expect("a store that refuses the lane's row");
    }
    stub.script_chat(ChatScript::answer(&proposal("approach.md", "Plan first.")));
    let before = chat_bodies(&stub).len();
    let (pass, told) = improve(&app, &entry, &routes, &first.run).await;
    assert_eq!(pass.ending, ImproveEnding::Failed, "{pass:#?}");
    assert!(
        pass.words
            .starts_with("The pass could not go on and ended there. ")
            && pass.words.ends_with(" The first result stands."),
        "{}",
        pass.words
    );
    assert_ne!(pass.words, CUT_SHORT);
    assert_eq!(pass.chosen, None);
    assert_eq!(
        told,
        ["Asking the procedure editor what it would change"],
        "nothing went on after it"
    );
    assert_eq!(chat_bodies(&stub).len(), before + 1, "one editor was asked");
    // It reads back as it ended, not as one a restart cut short, and the first result stands.
    assert_eq!(
        app.improved(&entry, &first.run).expect("read"),
        Some(pass.clone())
    );
    assert_eq!(app.last_answer(&entry).expect("last"), Some(first));
}

/// S101: a pass lives in this process alone. While it runs it reads back as running, at the stage it
/// has reached; one kept as
/// running that this process does not hold, as after a restart, reads back as failed, saying so, and
/// nothing starts it again: no model is asked.
#[tokio::test(flavor = "current_thread")]
async fn after_a_restart_a_running_pass_reads_as_failed_and_is_never_requeued() {
    let t = TempDir::new("app-improve-restart").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let first = asked(&stub, &app, &entry, &routes).await;

    // Under way, in this process: a twin, as the window's reads run on, sees it running.
    stub.script_chat(ChatScript::answer(NOTHING));
    stub.script_chat(ChatScript::answer(NOTHING));
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let watch = {
        let (twin, entry, run, seen) = (
            app.twin().expect("twin"),
            entry.clone(),
            first.run.clone(),
            seen.clone(),
        );
        move |_: &str| {
            let pass = twin
                .improved(&entry, &run)
                .expect("read")
                .expect("kept from its start");
            assert!(
                pass.lanes.iter().all(|l| !l.words.is_empty()),
                "each lane says where it is: {pass:#?}"
            );
            seen.lock().expect("seen").push((pass.ending, pass.words));
        }
    };
    let pass = app
        .improve(&entry, &first.run, &routes, watch, &cc_host::Cancel::new())
        .await
        .expect("a pass");
    let seen = seen.lock().expect("seen").clone();
    let twin = app.twin().expect("twin");
    // Read while it runs, it says the stage it is at, for a reader that was not listening.
    assert_eq!(
        seen,
        [
            (
                ImproveEnding::Running,
                "Asking the procedure editor what it would change.".to_string()
            ),
            (
                ImproveEnding::Running,
                "Asking the practice editor what it would change.".to_string()
            ),
        ]
    );
    assert_eq!(pass.ending, ImproveEnding::KeptFirst);
    assert_eq!(
        pass.words,
        "No candidate's answer was left to choose from, so the first result stands."
    );

    // The app closed part way: the pass's row still says running, and no process holds it.
    {
        let store = app.open_project(&entry.id).expect("store");
        let running = Improved {
            ending: ImproveEnding::Running,
            words: String::new(),
            ..pass.clone()
        };
        store
            .db()
            .exec(
                "UPDATE improve_pass SET pass = ?2 WHERE run = ?1",
                &[
                    Val::from(first.run.clone()),
                    Val::from(serde_json::to_string(&running).expect("json")),
                ],
            )
            .expect("kept");
    }
    let before = chat_bodies(&stub).len();
    for reader in [&app, &twin] {
        let read = reader
            .improved(&entry, &first.run)
            .expect("read")
            .expect("the pass is kept");
        assert_eq!(read.ending, ImproveEnding::Failed);
        assert_eq!(read.words, CUT_SHORT);
    }
    // Reading the project's answer and its chat starts nothing.
    let _ = app.last_answer(&entry).expect("last");
    let _ = app.chat(&entry).expect("chat");
    assert_eq!(chat_bodies(&stub).len(), before, "nothing was asked again");
}

/// S101: there is nothing to improve on without a delivered answer, and an answer whose cost was not
/// kept cannot be estimated: both are refused in words, and no model is asked.
#[tokio::test(flavor = "current_thread")]
async fn a_pass_needs_a_delivered_answer_and_its_meter() {
    let t = TempDir::new("app-improve-nothing").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let before = chat_bodies(&stub).len();
    let err = app
        .improve(&entry, "ask-0", &routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect_err("refused");
    assert_eq!(
        cc_catalogue::Catalogued::entry(&err).problem,
        "app/nothing-to-improve"
    );
    let first = asked(&stub, &app, &entry, &routes).await;
    {
        let store = app.open_project(&entry.id).expect("store");
        store
            .db()
            .exec("DELETE FROM run_cost", &[])
            .expect("as an answer kept before its cost was");
    }
    let before_second = chat_bodies(&stub).len();
    let err = app
        .improve(&entry, &first.run, &routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect_err("refused");
    assert_eq!(
        cc_catalogue::Catalogued::entry(&err).problem,
        "app/improve-no-meter"
    );
    assert_eq!(chat_bodies(&stub).len(), before_second);
    assert!(before <= before_second);
}

/// S101 with S104: a pass on a chat turn that read the person's profile compares like with like.
/// Each candidate's run is given the profile the first answer's run was given, in every prompt of
/// its own, and nothing learned since; so the pool differs by the harness alone. Once a preference
/// the answer was written to has been changed or removed, the pass is not started, and that
/// preference is sent to no model again.
#[tokio::test(flavor = "current_thread")]
async fn a_candidates_run_is_given_the_profile_the_first_answer_was_written_to() {
    const HEAD: &str = "How the person asking likes work done";
    let t = TempDir::new("app-improve-profile").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    app.set_preference("length", Some("length_short"))
        .expect("set");
    // And a sentence of the person's own, said in another project of theirs.
    const SENTENCE: &str = "Always name the page a figure is on.";
    cc_learning::Profile::new(app.person())
        .expect("profile")
        .remember(
            &cc_learning::PersonWords::message(SENTENCE),
            0,
            cc_learning::Heard::Free,
            cc_learning::Origin {
                project: "another",
                turn: Some(1),
                private: false,
            },
        )
        .expect("kept");
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let (asked, _) = app
        .ask_in_chat(
            &entry,
            QUESTION,
            &routes,
            None,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let first = asked.answer.expect("a delivery");
    // The run's own calls, its plan and each step of its answer.
    let own = |bodies: &[Value]| -> Vec<String> {
        bodies
            .iter()
            .map(|b| b.to_string())
            .filter(|b| {
                b.contains("You plan how to go about the person's task")
                    || b.contains("You answer the person's task from what you are shown")
            })
            .collect()
    };
    let firsts = own(&chat_bodies(&stub));
    assert!(firsts.len() >= 2, "a plan and an answer at least");
    assert!(
        firsts.iter().all(|c| c.contains(HEAD)
            && c.contains("- Keep answers short.\\n")
            && c.contains(SENTENCE)),
        "{firsts:#?}"
    );
    // What the run was given is kept by reference alone: the sentence's words are in the person's
    // file and not the project's.
    {
        let store = app.open_project(&entry.id).expect("store");
        let kept = store
            .db()
            .rows("SELECT run, given FROM run_profile", &[])
            .expect("rows");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].text(0).expect("run"), first.run);
        let given = kept[0].text(1).expect("given");
        assert!(given.contains("length_short"), "{given}");
        assert!(!given.contains("page"), "{given}");
    }
    // Learned since the answer was given: no candidate's run is given it.
    app.set_preference("tone", Some("tone_formal"))
        .expect("set");

    let before = chat_bodies(&stub).len();
    stub.script_chat(ChatScript::answer(&proposal("approach.md", "Plan first.")));
    stub.script_chat(ChatScript::answer(NOTHING));
    for reply in [PLAN, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    script_no_check(&stub, 2);
    let label = cc_learning::shuffled(
        vec![Who::Base, Who::Candidate(Editor::Procedure)],
        &first.run,
    )
    .iter()
    .position(|w| *w == Who::Base)
    .map(|i| ["A", "B"][i])
    .expect("in the pool");
    stub.script_chat(ChatScript::answer(&choice(label)));
    let (pass, _) = improve(&app, &entry, &routes, &first.run).await;
    assert_eq!(pass.ending, ImproveEnding::KeptFirst, "{pass:#?}");
    assert_eq!(pass.lanes[0].state, LaneState::Answered, "{pass:#?}");
    let probes = own(&chat_bodies(&stub)[before..]);
    assert_eq!(probes.len(), firsts.len(), "the candidate ran as the first");
    assert!(
        probes.iter().all(|c| c.contains(HEAD)
            && c.contains("- Keep answers short.\\n")
            && c.contains(SENTENCE)
            && !c.contains("formal tone")),
        "{probes:#?}"
    );
    // A probe is no turn: nothing it was asked is heard for the profile, which stands as it was.
    assert_eq!(app.chat(&entry).expect("chat").chat.turns.len(), 1);

    // A sentence the answer was written to is removed: a pass on it is not started, so the
    // sentence is sent to no model again.
    let note = app.profile().expect("profile").notes[0].id;
    app.forget_preference(note).expect("removed");
    let before = chat_bodies(&stub).len();
    let (pass, _) = improve(&app, &entry, &routes, &first.run).await;
    assert_eq!(pass.ending, ImproveEnding::Refused, "{pass:#?}");
    assert_eq!(
        pass.words,
        "Nothing was started: a preference this answer was written to has been changed or removed since. Ask again with the box ticked. The first result stands."
    );
    assert_eq!(chat_bodies(&stub).len(), before, "no model was asked");
}
