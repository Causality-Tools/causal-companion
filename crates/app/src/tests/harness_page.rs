//! Story S098: the project's harness page, `harness/index.md`, rebuilt from its work graph after every
//! run (E15-Learning.md).

use super::*;
use cc_codex::{Codex, HARNESS_PATH, INDEX_PATH};
use cc_graph::{Reason, WorkGraph, WorkKind, WorkLink, WorkTarget};
use serde_json::json;

const EXTRACTED: &str = r#"{"entities":[
  {"type":"PERSON","name":"Helen Okafor","quote":"Helen Okafor"},
  {"type":"EVENT","name":"Exhibition opening","quote":"The exhibition opens to the public on Saturday 14 March 2026."}],
 "relations":[
  {"from":"Helen Okafor","type":"DECIDED","to":"Exhibition opening","reason":"She holds the authority to set the opening date.","quote":"holds delegated authority to set and change the opening date"}]}"#;
const PLAN: &str = r#"{"approach":"Find who decided the opening date.","look_for":["the decision"],"tools":["resolve","neighbourhood"]}"#;
const ROUND_1: &str = r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find her"}]}"#;
const ROUND_2: &str = r#"{"step":"call_tools","calls":[{"name":"neighbourhood","args":{"node":"N1"},"why":"what she decided"}]}"#;
/// Two claims backed by the link the second lookup showed, the first naming someone its source does
/// not, and one citing a quote the run never saw.
const ANSWER: &str = r#"{"step":"final_answer","claims":[
  {"text":"Helen Okafor decided the opening date.","cites":["E1","E1"]},
  {"text":"The opening date was hers to set.","cites":["E1"]},
  {"text":"The lens was damaged.","cites":["ev_999"]}],"caveats":[]}"#;

/// The demo project mapped and extracted on a stub host: its first document gives a person, an event
/// and the decision between them.
async fn demo(t: &TempDir) -> (StubServer, App, ProjectEntry, Routes) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 1..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#,
        ));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    app.extract(&entry, &routes, |_| {})
        .await
        .expect("extracted");
    (stub, app, entry, routes)
}

fn harness_page(app: &App, entry: &ProjectEntry) -> Option<cc_codex::Page> {
    let store = app.open_project(&entry.id).expect("store");
    Codex::new(&store)
        .expect("codex")
        .page(HARNESS_PATH)
        .expect("page")
}

/// S098: after an ask, `harness/index.md` is rebuilt from the project's work graph: the task by its
/// kind and ending, the lookup whose link the supported claims cite and the one behind none, the name no
/// cited source mentions and the claim the verifier dropped. A run that ends without a delivery rebuilds
/// it too. The same rows give the same bytes, and the case index stays as it was.
#[tokio::test(flavor = "current_thread")]
async fn the_harness_page_is_rebuilt_from_the_work_graph_after_every_run() {
    let t = TempDir::new("app-harness-page").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    assert_eq!(harness_page(&app, &entry), None, "no run yet, no page");
    let index_before = {
        let store = app.open_project(&entry.id).expect("store");
        Codex::new(&store)
            .expect("codex")
            .page(INDEX_PATH)
            .expect("page")
            .expect("the case index")
    };
    assert_eq!(index_before.stale, None);

    // A plan, two lookups, an answer whose third claim cites a quote never shown, and its repair.
    for reply in [PLAN, ROUND_1, ROUND_2, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = app
        .ask(
            &entry,
            "What led to the delay, and who decided it?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let answer = asked.answer.expect("a delivery");
    assert_eq!(answer.claims.len(), 2, "{:?}", asked.outcome);

    let page = harness_page(&app, &entry).expect("the harness page");
    assert_eq!(page.written_by_run, answer.run);
    assert_eq!(page.stale, None);
    let body = &page.body_md;
    for words in [
        "## Tasks by kind\n\n- answer: 1 run (1 delivered).\n",
        "### What chose how to work\n\n- No System One model was there to read the task: 1 run.\n",
        "- neighbourhood: 1 of 1 lookup behind a supported claim; 1 thing shown is cited.\n",
        "- resolve: 0 of 1 lookup behind a supported claim.\n",
        "- Cited from what a run was shown at its start, by no lookup: 0 things.\n",
        "## Unresolved names\n\nNames a claim used that none of the sources it cites mentions.\n\n- Helen Okafor: 1 run.\n",
        ": The lens was damaged. (it cited a source the run was never shown).\n",
    ] {
        assert!(body.contains(words), "missing {words:?} in:\n{body}");
    }
    let behind = body
        .lines()
        .find(|l| l.contains(r#"neighbourhood {"node":"N1"}: 1 of the "#))
        .unwrap_or_else(|| panic!("the lookup behind the claims is listed:\n{body}"));
    assert!(
        behind.starts_with(&format!("- `{}` step ", answer.run))
            && behind.ends_with(" it showed is cited. Why: what she decided."),
        "{behind}"
    );
    assert!(
        !body.contains("resolve {"),
        "a lookup behind no claim is counted, not listed:\n{body}"
    );

    // The same rows give the same bytes: gathered twice they are equal, the page is their body, and a
    // rebuild that changes nothing leaves the page as it was.
    let store = app.open_project(&entry.id).expect("store");
    let rows = crate::work_graph::harness_rows(&store).expect("rows");
    assert_eq!(
        rows,
        crate::work_graph::harness_rows(&store).expect("again")
    );
    assert_eq!(&cc_codex::harness_body(&rows), body);
    crate::work::write_harness_page(&store, "another-run").expect("rebuilt");
    assert_eq!(
        Codex::new(&store)
            .expect("codex")
            .page(HARNESS_PATH)
            .expect("page"),
        Some(page.clone()),
        "left as it was"
    );
    // A run that only answers leaves the case index as it was, and current.
    assert_eq!(
        Codex::new(&store)
            .expect("codex")
            .page(INDEX_PATH)
            .expect("page"),
        Some(index_before)
    );
    drop(store);

    // A run stopped before its first step is a run too: the page is rebuilt with it.
    let cancel = cc_host::Cancel::new();
    cancel.cancel();
    let stopped = app
        .ask(&entry, "And why was it moved?", &routes, |_| {}, &cancel)
        .await
        .expect("asked");
    assert!(
        matches!(stopped.outcome, cc_core::Outcome::Stopped { .. }),
        "{:?}",
        stopped.outcome
    );
    let after = harness_page(&app, &entry).expect("the harness page");
    assert!(
        after
            .body_md
            .contains("- answer: 2 runs (1 delivered, 1 stopped).\n"),
        "{}",
        after.body_md
    );
    assert!(
        after
            .body_md
            .contains("- neighbourhood: 1 of 1 lookup behind a supported claim"),
        "the first run's rows are still counted:\n{}",
        after.body_md
    );
}

/// S098: the rows are gathered run by run from the work graph alone. Two runs recorded under one id are
/// two runs; steps with no outcome after them are a run with no recorded ending; a run recorded before
/// the outcome kept its kind is counted as "not recorded"; and what a claim cites that no lookup showed
/// was shown at the run's start.
#[test]
fn the_harness_rows_are_gathered_run_by_run_from_the_work_graph() {
    let t = TempDir::new("app-harness-rows").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let store = app.open_project(&entry.id).expect("store");
    let w = WorkGraph::new(&store).expect("work graph");
    let why = Reason::or_none("find the date");
    let step = |run: &str, n: u32, props: serde_json::Value| {
        let mut props = props;
        props["step"] = json!(n);
        w.add(run, WorkKind::Step, &format!("step {n}"), &why, &props)
            .expect("step")
    };
    let used = |from, key: &str| {
        w.link(
            from,
            WorkLink::Used,
            &WorkTarget::Evidence(key.into()),
            &why,
        )
        .expect("used");
    };
    let outcome = |run: &str, props: serde_json::Value| {
        w.add(run, WorkKind::Outcome, "Done.", &why, &props)
            .expect("outcome");
    };

    // The first run under "ask-1": one search behind a supported claim, one behind none, and a claim
    // that also cites a passage shown at the start.
    let search = step(
        "ask-1",
        2,
        json!({"operation": "read", "tool": "search_project", "args": {"query": "the date"}}),
    );
    used(search, "span:a:0:10");
    used(search, "span:a:20:30");
    let other = step(
        "ask-1",
        2,
        json!({"operation": "read", "tool": "search_project", "args": {"query": "the cost"}}),
    );
    used(other, "span:b:0:10");
    // An earlier check, then the last one: only the last says what stood.
    let first_check = step("ask-1", 3, json!({"operation": "verify"}));
    used(first_check, "span:b:0:10");
    let check = step("ask-1", 5, json!({"operation": "verify"}));
    used(check, "span:a:0:10");
    used(check, "span:start:0:10");
    outcome(
        "ask-1",
        json!({
            "ending": "delivered", "kind": "answer",
            "unresolved": ["Mina Okoro", "Mina Okoro"],
            "dropped_claims": [{"claim": "The roof leaked.", "why": "it cited nothing"}],
        }),
    );
    // A second run recorded under the same id, as two asks in one second are: its own steps, its own end.
    let again = step(
        "ask-1",
        2,
        json!({"operation": "read", "tool": "read_document", "args": {"path": "a.md"}}),
    );
    used(again, "span:a:0:10");
    outcome("ask-1", json!({"ending": "over_budget", "kind": "answer"}));
    // A run recorded before the outcome kept its kind, and one that never ended.
    outcome("ask-0", json!({"ending": "delivered"}));
    let lost = step(
        "ask-2",
        2,
        json!({"operation": "read", "tool": "read_document", "args": {"path": "b.md"}}),
    );
    used(lost, "span:b:0:10");
    let decision = |props: serde_json::Value, words: &str| {
        w.add("ask-1", WorkKind::Decision, words, &why, &props)
            .expect("decision");
    };
    decision(
        json!({"by": "System One", "decision": {"decision": "choice", "choice": "research"}}),
        "System One chose research with confidence 0.800",
    );
    decision(
        json!({"by": "System One", "decision": {"decision": "absent"}}),
        "System One gave no choice: no decision model is present",
    );
    decision(
        json!({"by": "System One", "decision": {"decision": "too_long"}}),
        "System One gave no choice: the task was too long for the decision model",
    );
    decision(json!({"by": "the planner"}), "The planner chose draft");

    let rows = crate::work_graph::harness_rows(&store).expect("rows");
    let tasks: Vec<(&str, Vec<(&str, usize)>)> = rows
        .tasks
        .iter()
        .map(|(k, e)| {
            (
                k.as_str(),
                e.iter().map(|(e, n)| (e.as_str(), *n)).collect(),
            )
        })
        .collect();
    assert_eq!(
        tasks,
        [
            ("answer", vec![("delivered", 1), ("over_budget", 1)]),
            ("not recorded", vec![("delivered", 1)]),
        ]
    );
    assert_eq!(rows.unfinished, 1);
    let reads: Vec<(&str, usize, usize, usize)> = rows
        .reads
        .iter()
        .map(|(t, r)| (t.as_str(), r.lookups, r.behind, r.cited))
        .collect();
    assert_eq!(
        reads,
        [("read_document", 2, 0, 0), ("search_project", 2, 1, 1)],
        "a lookup counts only against its own run's last check"
    );
    assert_eq!(rows.cited_from_start, 1);
    assert_eq!(rows.behind.len(), 1);
    let b = &rows.behind[0];
    assert_eq!(
        (
            b.run.as_str(),
            b.step,
            b.tool.as_str(),
            b.args.as_str(),
            b.why.as_str(),
            b.showed,
            b.cited
        ),
        (
            "ask-1",
            2,
            "search_project",
            r#"{"query":"the date"}"#,
            "find the date",
            2,
            1
        )
    );
    assert_eq!(
        rows.unresolved.iter().collect::<Vec<_>>(),
        [(&"Mina Okoro".to_string(), &1)],
        "a name is counted once a run"
    );
    assert_eq!(rows.dropped.len(), 1);
    assert_eq!(
        (rows.dropped[0].claim.as_str(), rows.dropped[0].why.as_str()),
        ("The roof leaked.", "it cited nothing")
    );
    let routed: Vec<(&str, usize)> = rows.routed.iter().map(|(w, n)| (w.as_str(), *n)).collect();
    assert_eq!(
        routed,
        [
            ("No System One model was there to read the task", 1),
            ("System One gave no choice", 1),
            ("System One read the task as research", 1),
            ("The planner chose draft", 1),
        ]
    );
}
