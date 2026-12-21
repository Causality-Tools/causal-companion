//! Story S098: the project's harness page, `harness/index.md`, rebuilt from its work graph after every
//! run (the Backlog's E15).

use super::*;
use cc_codex::{Codex, HARNESS_PATH, INDEX_PATH};
use cc_graph::{Reason, WorkGraph, WorkKind, WorkLink, WorkTarget};
use serde_json::json;

const EXTRACTED: &str = r#"{"entities":[
  {"type":"PERSON","name":"Helen Okafor","quote":"Helen Okafor"},
  {"type":"EVENT","name":"Exhibition opening","quote":"The exhibition opens to the public on Saturday 14 March 2026."}],
 "relations":[
  {"from":"Helen Okafor","type":"DECIDED","to":"Exhibition opening","reason":"She holds the authority to set the opening date.","quote":"holds delegated authority to set and change the opening date"}]}"#;
/// The plan names its three lookups, run at once (S238): the map by name, so no handle is needed first.
pub(super) const PLAN: &str = r#"{"approach":"Find who decided the opening date.","look_for":["the decision"],"lookups":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find her"},{"name":"resolve","args":{"name":"Tomas Brandt"},"why":"find him"},{"name":"neighbourhood","args":{"node":"Helen Okafor"},"why":"what she decided"}]}"#;
/// Two claims backed by the link the second lookup showed, the first naming someone its source does
/// not, and one citing a quote the run never saw.
pub(super) const ANSWER: &str = r#"{"step":"final_answer","claims":[
  {"text":"Helen Okafor decided the opening date.","cites":["E1","E1"]},
  {"text":"The opening date was hers to set.","cites":["E1"]},
  {"text":"The lens was damaged.","cites":["ev_999"]}],"caveats":[]}"#;

/// The demo project mapped and extracted on a stub host: its first document gives a person, an event
/// and the decision between them.
pub(super) async fn demo(t: &TempDir) -> (StubServer, App, ProjectEntry, Routes) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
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
/// kind and ending, the lookup whose link the supported claims cite and the ones behind none, the name
/// that did not resolve, the name no cited source mentions and the claim the verifier dropped. A run
/// that ends without a delivery rebuilds it too. The same rows give the same bytes, and the Wiki's index
/// stays as it was.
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
            .expect("the Wiki's index")
    };
    assert_eq!(index_before.stale, None);

    // A plan, three lookups (one of a name the map does not hold), an answer whose third claim cites a
    // quote never shown, and its repair.
    for reply in [PLAN, ANSWER, ANSWER] {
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
        "- resolve: 0 of 2 lookups behind a supported claim.\n",
        "- Cited from what a run was shown at its start, by no lookup: 0 things.\n",
        // The name the map does not hold did not resolve; the one it found is not listed with it.
        "## Unresolved names\n\nNames a run looked up in the map that matched nothing there.\n\n- Tomas Brandt: 1 run.\n\n## ",
        // A name a claim that stood used, which the link it cites does not mention.
        "cites mentions them.\n\n- Helen Okafor: 1 run.\n",
        ": The lens was damaged. (it cited a source the run was never shown).\n",
    ] {
        assert!(body.contains(words), "missing {words:?} in:\n{body}");
    }
    let behind = body
        .lines()
        .find(|l| l.contains(r#"neighbourhood {"node":"Helen Okafor"}: 1 of the "#))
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
    // A run that only answers leaves the Wiki's index as it was, and current.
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
/// two runs; steps with no outcome after them are a run with no recorded ending; what a claim cites that
/// no lookup showed was shown at the run's start. Only a delivered run's last check says what stood. A
/// run recorded before the outcome kept its kind is counted as "not recorded" and its reads are not
/// counted. A name did not resolve when a lookup of it in the map ran and showed nothing. System One's
/// reading of the task is told apart from its choosing.
#[test]
fn the_harness_rows_are_gathered_run_by_run_from_the_work_graph() {
    let t = TempDir::new("app-harness-rows").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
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
    // Names looked up in the map: one that matched nothing, twice; one that was found; one whose lookup
    // did not run; and a search that found nothing, which is no name.
    let looked_up = |name: &str, ran: bool| {
        step(
            "ask-1",
            2,
            json!({"operation": "read", "tool": "resolve", "args": {"name": name}, "ran": ran}),
        )
    };
    looked_up("Tomas Brandt", true);
    looked_up(" Tomas Brandt", true);
    let found = looked_up("Mina Okoro", true);
    used(found, "node:mina");
    looked_up("Ada Byron", false);
    step(
        "ask-1",
        2,
        json!({"operation": "read", "tool": "search_project", "args": {"query": "Wren Hale"}, "ran": true}),
    );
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
            "unmentioned": ["Mina Okoro", "Mina Okoro"],
            "dropped_claims": [{"claim": "The roof leaked.", "why": "it cited nothing"}],
        }),
    );
    // A second run recorded under the same id, as two asks in one second are: its own steps, its own end.
    // Its one check sent it to repair and it ran out there: what that check found backed is behind no
    // claim anyone was given.
    let again = step(
        "ask-1",
        2,
        json!({"operation": "read", "tool": "read_document", "args": {"path": "a.md"}}),
    );
    used(again, "span:a:0:10");
    let unrepaired = step("ask-1", 3, json!({"operation": "verify"}));
    used(unrepaired, "span:a:0:10");
    used(unrepaired, "span:start:0:10");
    outcome("ask-1", json!({"ending": "over_budget", "kind": "answer"}));
    // A run recorded before the outcome kept its kind, or a lookup its tool: which lookup showed what
    // its claims cite is not known, so it is not counted as shown at its start.
    let old_read = step("ask-0", 2, json!({"operation": "read"}));
    used(old_read, "span:old:0:10");
    let old_check = step("ask-0", 3, json!({"operation": "verify"}));
    used(old_check, "span:old:0:10");
    outcome("ask-0", json!({"ending": "delivered"}));
    // And one that never ended, checked once.
    let lost = step(
        "ask-2",
        2,
        json!({"operation": "read", "tool": "read_document", "args": {"path": "b.md"}}),
    );
    used(lost, "span:b:0:10");
    let unended = step("ask-2", 3, json!({"operation": "verify"}));
    used(unended, "span:b:0:10");
    let decision = |props: serde_json::Value, words: &str| {
        w.add("ask-1", WorkKind::Decision, words, &why, &props)
            .expect("decision");
    };
    // A reading that set no kind, one recorded before that was kept, and one that chose.
    decision(
        json!({"by": "System One", "decision": {"decision": "choice", "choice": "research"}, "routed": false}),
        "System One chose research with confidence 0.800",
    );
    decision(
        json!({"by": "System One", "decision": {"decision": "choice", "choice": "research"}}),
        "System One chose research with confidence 0.700",
    );
    decision(
        json!({"by": "System One", "decision": {"decision": "choice", "choice": "draft"}, "routed": true}),
        "System One chose draft with confidence 0.900",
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
        [
            ("read_document", 2, 0, 0),
            ("resolve", 4, 0, 0),
            ("search_project", 3, 1, 1)
        ],
        "a lookup counts only against the last check of its own run, and only when that run delivered"
    );
    assert_eq!(
        rows.cited_from_start, 1,
        "only what a delivered run with its lookups kept cites"
    );
    assert_eq!(rows.reads_not_kept, 1);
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
        [(&"Tomas Brandt".to_string(), &1)],
        "a name the map did not hold, once a run; not one found, one never looked up, or a search"
    );
    assert_eq!(
        rows.unmentioned.iter().collect::<Vec<_>>(),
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
            ("System One read the task as draft and chose it", 1),
            ("System One read the task as research, without choosing", 2),
            ("The planner chose draft", 1),
        ]
    );
}

/// S098: a project drawn on never hands its harness page to the asking run. What its own runs dropped,
/// looked up or could not resolve is on that page in the very words a related question uses, and its
/// Codex is searched for the question; the pages of its knowledge are handed over, and that page never.
#[test]
fn a_project_drawn_on_never_hands_over_its_harness_page() {
    let t = TempDir::new("app-harness-drawn").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let reply = app
        .new_project("Harbour reply", &demo_folder())
        .expect("made");
    let company = app
        .new_project_as(
            "Company project",
            &demo_in(&t, "company"),
            crate::Sharing::Shared,
        )
        .expect("made");
    let entries = app.projects().expect("list");
    let entry = |id: &str| entries.iter().find(|p| p.id == id).expect("listed").clone();
    let (reply, company) = (entry(&reply.id), entry(&company.id));
    app.map(&company, |_| {}).expect("mapped");
    app.map(&reply, |_| {}).expect("mapped");
    app.draw_on(&reply.id, &company.id).expect("added");

    // The company project has been asked: its run looked a name up that the map did not hold, and
    // the verifier dropped a claim and warned of a name. Its harness page is rebuilt from those rows.
    let theirs = app.open_project(&company.id).expect("theirs");
    let w = WorkGraph::new(&theirs).expect("work graph");
    let why = Reason::or_none("find who damaged the lens");
    w.add(
        "ask-1",
        WorkKind::Step,
        "step 2",
        &why,
        &json!({"step": 2, "operation": "read", "tool": "resolve", "args": {"name": "Tomas Brandt"}, "ran": true}),
    )
    .expect("step");
    w.add(
        "ask-1",
        WorkKind::Outcome,
        "Done.",
        &why,
        &json!({
            "ending": "delivered", "kind": "answer",
            "unmentioned": ["Helen Okafor"],
            "dropped_claims": [{"claim": "Tomas Brandt damaged the lens.", "why": "it cited nothing"}],
        }),
    )
    .expect("outcome");
    crate::work::write_harness_page(&theirs, "ask-1").expect("the harness page");
    let question = "Did Tomas Brandt damage the lens, as Helen Okafor said?";
    let codex = Codex::new(&theirs)
        .expect("codex")
        .at("2026-11-09T10:00:00Z");
    let found: Vec<String> = codex
        .search(question, 10)
        .expect("search")
        .into_iter()
        .map(|h| h.path)
        .collect();
    assert_eq!(
        found,
        [HARNESS_PATH],
        "the page holds the question's words, and the person's search finds it"
    );

    let (files, _) = app.drawn_files(&reply.id).expect("opened");
    let drawn = crate::work::drawn_of(&files);
    let store = app.open_project(&reply.id).expect("store");
    let material = |app: &App| {
        app.ask_material(
            &crate::Levers::default(),
            &store,
            &drawn,
            question,
            &crate::work::ReadWhole::default(),
            &[],
        )
        .expect("material")
    };
    let handed_over = |material: &[cc_core::Material]| -> Vec<String> {
        material
            .iter()
            .filter(|m| m.kind == cc_core::HandleKind::Page)
            .map(|m| m.key.clone())
            .collect()
    };
    let (first, started) = material(&app);
    assert_eq!(handed_over(&first), Vec::<String>::new());
    assert!(
        first
            .iter()
            .all(|m| !m.key.contains("harness/") && !m.text.contains("damaged the lens")),
        "{first:?}"
    );
    assert!(
        !started.words().unwrap_or_default().contains("Wiki page"),
        "no page is said to have come from it: {:?}",
        started.words()
    );

    // Pages of its knowledge on the same words are handed over, as many as there is room for: the
    // harness's page takes none of their places.
    for (path, title) in [
        ("entities/helen-okafor.md", "Helen Okafor"),
        ("entities/tomas-brandt.md", "Tomas Brandt"),
    ] {
        codex
            .write(
                cc_codex::Writer::Wiki,
                &cc_codex::Page {
                    path: path.into(),
                    title: title.into(),
                    description: "Who they are.".into(),
                    body_md: format!("{title} works with the lens."),
                    written_by_run: "run_1".into(),
                    as_of: "fp".into(),
                    ..cc_codex::Page::default()
                },
            )
            .expect("page");
    }
    let (second, started) = material(&app);
    let mut pages = handed_over(&second);
    pages.sort();
    assert_eq!(
        pages,
        [
            cc_ingest::qualify(&company.id, "entities/helen-okafor.md"),
            cc_ingest::qualify(&company.id, "entities/tomas-brandt.md"),
        ]
    );
    assert!(
        second.iter().all(|m| !m.text.contains("damaged the lens")),
        "{second:?}"
    );
    let words = started.words().expect("said");
    assert!(words.contains("2 Wiki pages."), "{words}");
}

/// What a run leaves on record never costs the person its answer: a record its project's file
/// refuses is said beside the answer, which is delivered and saved.
#[tokio::test(flavor = "current_thread")]
async fn a_record_the_projects_file_refuses_is_said_beside_the_answer() {
    let t = TempDir::new("app-record-refused").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    {
        let store = app.open_project(&entry.id).expect("store");
        store.migrate(crate::MIGRATIONS).expect("migrated");
        store
            .db()
            .exec(
                "CREATE TRIGGER cost_refused BEFORE INSERT ON run_cost
                 BEGIN SELECT RAISE(ABORT, 'the file is full'); END",
                &[],
            )
            .expect("trigger");
    }
    for reply in [PLAN, ANSWER, ANSWER] {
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
        .expect("the ask is not failed by its record");
    let answer = asked.answer.expect("a delivery");
    assert_eq!(answer.claims.len(), 2, "{:?}", asked.outcome);
    let said = |caveats: &[String]| {
        caveats
            .iter()
            .filter(|c| {
                c.starts_with("What this run cost could not be recorded (")
                    && c.ends_with("); the answer stands.")
            })
            .count()
    };
    assert_eq!(said(&answer.caveats), 1, "{:?}", answer.caveats);
    let kept = app
        .last_answer(&entry)
        .expect("read")
        .expect("the answer is saved");
    assert_eq!(said(&kept.caveats), 1, "saved with it: {:?}", kept.caveats);
}

/// S098: the harness page is a view of rows already kept, so one that cannot be written never costs
/// the person their answer. The answer is delivered and saved with a caveat saying so, a run that
/// delivers nothing ends as it ended, and the next run that can write the page rebuilds it with every run.
#[tokio::test(flavor = "current_thread")]
async fn a_harness_page_that_cannot_be_written_is_said_beside_the_answer() {
    let t = TempDir::new("app-harness-refused").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    {
        let store = app.open_project(&entry.id).expect("store");
        Codex::new(&store).expect("codex");
        store
            .db()
            .exec(
                "CREATE TRIGGER harness_refused BEFORE INSERT ON codex_page
                 WHEN NEW.path = 'harness/index.md'
                 BEGIN SELECT RAISE(ABORT, 'the page is refused'); END",
                &[],
            )
            .expect("trigger");
        crate::work::write_harness_page(&store, "ask-0").expect_err("refused");
    }
    for reply in [PLAN, ANSWER, ANSWER] {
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
        .expect("the ask is not failed by its page");
    let answer = asked.answer.expect("a delivery");
    assert_eq!(answer.claims.len(), 2, "{:?}", asked.outcome);
    let said = |caveats: &[String]| {
        caveats
            .iter()
            .filter(|c| {
                c.starts_with("This project's harness page could not be rebuilt after this run (")
                    && c.ends_with("); the next run rebuilds it.")
            })
            .count()
    };
    assert_eq!(said(&answer.caveats), 1, "{:?}", answer.caveats);
    let kept = app
        .last_answer(&entry)
        .expect("read")
        .expect("the answer is saved");
    assert_eq!(kept.run, answer.run);
    assert_eq!(said(&kept.caveats), 1, "saved with it: {:?}", kept.caveats);
    assert_eq!(harness_page(&app, &entry), None);

    // A run that delivers nothing ends as it ended.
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
    assert_eq!(harness_page(&app, &entry), None);

    // Once the page can be written, the next run rebuilds it from the rows, with every run.
    app.open_project(&entry.id)
        .expect("store")
        .db()
        .exec("DROP TRIGGER harness_refused", &[])
        .expect("dropped");
    let cancel = cc_host::Cancel::new();
    cancel.cancel();
    app.ask(&entry, "And who moved it?", &routes, |_| {}, &cancel)
        .await
        .expect("asked");
    let page = harness_page(&app, &entry).expect("the harness page");
    assert!(
        page.body_md
            .contains("- answer: 3 runs (1 delivered, 2 stopped).\n"),
        "{}",
        page.body_md
    );
    assert!(
        page.body_md.contains("- Tomas Brandt: 1 run.\n"),
        "{}",
        page.body_md
    );
}
