//! Story S029: the work graph, its reasons, its walk and its isolation from the causal graph
//! (E05-Agent-Loop.md).

use super::*;
use crate::{Graph, NO_REASON, NewNode};
use cc_store::testing::{TempDir, temp_project};
use serde_json::json;

fn project(name: &str) -> (TempDir, ProjectStore) {
    temp_project(name).expect("project")
}

fn why(text: &str) -> Reason {
    Reason::or_none(text)
}

/// S029: each kind of node and each kind of edge is kept with its reason, and a blank reason is "no
/// reason given", never empty: the tables refuse an empty one as the type does.
#[test]
fn every_node_and_edge_is_kept_with_its_reason_and_an_empty_one_is_refused() {
    let (_t, store) = project("work-kinds");
    let w = WorkGraph::new(&store).expect("work graph");
    let step = w
        .add(
            "run-1",
            WorkKind::Step,
            "Planning (step 1)",
            &why("a plan first"),
            &json!({"operation": "plan"}),
        )
        .expect("step");
    let next = w
        .add(
            "run-1",
            WorkKind::Step,
            "Acting (step 2)",
            &why(""),
            &json!({}),
        )
        .expect("step");
    let decision = w
        .add(
            "run-1",
            WorkKind::Decision,
            "System One chose answer",
            &why("the kind given stands"),
            &json!({"probabilities": {"answer": 900}}),
        )
        .expect("decision");
    let approval = w
        .add(
            "run-1",
            WorkKind::Approval,
            "The person allowed write_note",
            &why("write the note"),
            &json!({"class": "b"}),
        )
        .expect("approval");
    let action = w
        .add(
            "run-1",
            WorkKind::Action,
            "Ran write_note",
            &why("write the note"),
            &json!({"before": null, "after": "ab12"}),
        )
        .expect("action");
    let outcome = w
        .add(
            "run-1",
            WorkKind::Outcome,
            "Done.",
            &why("the run ended"),
            &json!({}),
        )
        .expect("outcome");

    let links = [
        (step, WorkLink::LedTo, WorkTarget::Work(next), ""),
        (
            step,
            WorkLink::DecidedBy,
            WorkTarget::Work(decision),
            "routed",
        ),
        (
            step,
            WorkLink::Used,
            WorkTarget::Evidence("span:doc:0:9".into()),
            "read it",
        ),
        (
            step,
            WorkLink::Used,
            WorkTarget::Node("PERSON:ada".into()),
            "named",
        ),
        (next, WorkLink::LedTo, WorkTarget::Work(action), "write it"),
        (
            action,
            WorkLink::ApprovedBy,
            WorkTarget::Work(approval),
            "the person said yes",
        ),
        (
            action,
            WorkLink::Changed,
            WorkTarget::File("/w/notes.md".into()),
            "write the note",
        ),
        (
            next,
            WorkLink::LedTo,
            WorkTarget::Work(outcome),
            "the run ended",
        ),
    ];
    for (from, link, to, reason) in &links {
        assert!(w.link(*from, *link, to, &why(reason)).expect("linked"));
    }
    // A second time adds nothing.
    assert!(
        !w.link(step, WorkLink::LedTo, &WorkTarget::Work(next), &why(""))
            .expect("again")
    );

    let nodes = w.of_run("run-1").expect("run");
    assert_eq!(
        nodes.iter().map(|n| n.kind).collect::<Vec<_>>(),
        [
            WorkKind::Step,
            WorkKind::Step,
            WorkKind::Decision,
            WorkKind::Approval,
            WorkKind::Action,
            WorkKind::Outcome,
        ]
    );
    assert_eq!(nodes[1].reason.as_str(), NO_REASON);
    let from_step = w.edges_from(step).expect("edges");
    assert_eq!(from_step.len(), 4);
    assert_eq!(from_step[0].reason.as_str(), NO_REASON);
    assert_eq!(from_step[2].to, WorkTarget::Evidence("span:doc:0:9".into()));
    assert_eq!(
        w.edges_into(action).expect("into")[0].reason.as_str(),
        "write it"
    );
    assert_eq!(
        w.latest("run-1", WorkKind::Outcome)
            .expect("latest")
            .map(|n| n.id),
        Some(outcome)
    );
    assert_eq!(action.to_string(), format!("w{}", action.0));

    // The type refuses an empty reason, and so do the tables, whoever writes to them.
    assert!(Reason::new("  ").is_err());
    assert_eq!(why("  ").as_str(), NO_REASON);
    let db = store.db();
    for refused in [
        "INSERT INTO work_node (run, kind, words, reason) VALUES ('r', 'step', 'w', ' ')",
        "INSERT INTO work_node (run, kind, words, reason) VALUES ('r', 'thought', 'w', 'x')",
        "INSERT INTO work_node (run, kind, words, reason) VALUES ('r', 'step', '', 'x')",
    ] {
        assert!(db.exec(refused, &[]).is_err(), "{refused}");
    }
    for (sql, params) in [
        (
            "INSERT INTO work_edge (from_node, type, to_node, reason) VALUES (?, 'LED_TO', ?, '')",
            vec![step.0.into(), next.0.into()],
        ),
        (
            "INSERT INTO work_edge (from_node, type, to_node, reason) VALUES (?, 'CAUSED', ?, 'x')",
            vec![step.0.into(), next.0.into()],
        ),
        (
            "INSERT INTO work_edge (from_node, type, to_node, reason) VALUES (?, 'CHANGED', ?, 'x')",
            vec![action.0.into(), next.0.into()],
        ),
        (
            "INSERT INTO work_edge (from_node, type, to_kind, to_key, reason) VALUES (?, 'LED_TO', 'file', '/x', 'x')",
            vec![step.0.into()],
        ),
        (
            "INSERT INTO work_edge (from_node, type, to_node, reason) VALUES (?, 'LED_TO', 999, 'x')",
            vec![step.0.into()],
        ),
    ] {
        assert!(db.exec(sql, &params).is_err(), "{sql}");
    }
}

/// S029: an edge joins only what its kind means; a missing end and a loop are refused, in words.
#[test]
fn an_edge_that_does_not_fit_its_kind_is_refused() {
    let (_t, store) = project("work-ends");
    let w = WorkGraph::new(&store).expect("work graph");
    let r = why("x");
    let step = w
        .add("run", WorkKind::Step, "s", &r, &json!({}))
        .expect("step");
    let action = w
        .add("run", WorkKind::Action, "a", &r, &json!({}))
        .expect("action");
    let file = WorkTarget::File("/w/notes.md".into());
    let refused = [
        (step, WorkLink::Changed, file.clone()),
        (action, WorkLink::Changed, WorkTarget::Work(step)),
        (step, WorkLink::LedTo, file.clone()),
        (action, WorkLink::Used, WorkTarget::Evidence("e".into())),
        (step, WorkLink::Used, file),
        (action, WorkLink::ApprovedBy, WorkTarget::Work(step)),
        (step, WorkLink::DecidedBy, WorkTarget::Work(action)),
    ];
    for (from, link, to) in &refused {
        let e = w.link(*from, *link, to, &r).unwrap_err();
        assert!(
            matches!(e, GraphError::EndsNotAllowed(..)),
            "{link:?} {to:?}: {e}"
        );
    }
    let e = w
        .link(step, WorkLink::Changed, &WorkTarget::File("/x".into()), &r)
        .unwrap_err();
    assert_eq!(
        crate::Catalogued::entry(&e).message,
        "A CHANGED link from a step to a file does not fit what that link joins, so it was not saved."
    );
    assert!(matches!(
        w.link(step, WorkLink::LedTo, &WorkTarget::Work(WorkId(999)), &r),
        Err(GraphError::MissingEnd(_))
    ));
    assert!(matches!(
        w.link(WorkId(999), WorkLink::LedTo, &WorkTarget::Work(step), &r),
        Err(GraphError::MissingEnd(_))
    ));
    assert!(matches!(
        w.link(step, WorkLink::LedTo, &WorkTarget::Work(step), &r),
        Err(GraphError::SelfLoop)
    ));
    assert!(matches!(
        w.add("run", WorkKind::Step, " ", &r, &json!({})),
        Err(GraphError::EmptyName)
    ));
}

/// S029: a far end named by a blank key is refused in words, never dropped as if it were there already;
/// and a row the tables' CHECKs refuse is an error, while only the same edge again is skipped.
#[test]
fn an_edge_to_a_blank_key_is_refused_never_dropped() {
    let (_t, store) = project("work-blank");
    let w = WorkGraph::new(&store).expect("work graph");
    let r = why("x");
    let step = w
        .add("run", WorkKind::Step, "s", &r, &json!({}))
        .expect("step");
    let action = w
        .add("run", WorkKind::Action, "a", &r, &json!({}))
        .expect("action");
    for (from, link, to) in [
        (step, WorkLink::Used, WorkTarget::Evidence(String::new())),
        (step, WorkLink::Used, WorkTarget::Page(" ".into())),
        (step, WorkLink::Used, WorkTarget::Node("\t".into())),
        (action, WorkLink::Changed, WorkTarget::File(String::new())),
    ] {
        let e = w.link(from, link, &to, &r).unwrap_err();
        assert!(matches!(e, GraphError::EmptyName), "{to:?}: {e}");
    }
    assert!(w.edges_from(step).expect("edges").is_empty());
    assert!(w.edges_from(action).expect("edges").is_empty());

    // The tables refuse a blank key themselves, as an error rather than a row skipped.
    let refused = store.db().exec(
        "INSERT INTO work_edge (from_node, type, to_kind, to_key, reason)
         VALUES (?, 'USED', 'evidence', ' ', 'x') ON CONFLICT DO NOTHING",
        &[step.0.into()],
    );
    assert!(refused.is_err(), "{refused:?}");

    let span = WorkTarget::Evidence("span:doc:0:4".into());
    assert!(w.link(step, WorkLink::Used, &span, &r).expect("linked"));
    assert!(!w.link(step, WorkLink::Used, &span, &r).expect("again"));
    assert_eq!(w.edges_from(step).expect("edges").len(), 1);
}

/// S029: no table of the causal graph references the work graph, and the causal graph's code never
/// names its tables: the work graph may point at the causal graph, never the reverse. Work rows change
/// neither the causal graph's counts nor its fingerprint.
#[test]
fn the_causal_graph_never_points_into_the_work_graph() {
    let (_t, store) = project("work-apart");
    let g = Graph::new(&store).expect("graph");
    g.add_node(NewNode::new("PERSON", "Ada Byron"))
        .expect("ada");
    let (stats, print) = (g.stats().expect("stats"), g.fingerprint().expect("print"));
    let w = WorkGraph::new(&store).expect("work graph");
    let s = w
        .add("run", WorkKind::Step, "s", &why("x"), &json!({}))
        .expect("step");
    w.link(
        s,
        WorkLink::Used,
        &WorkTarget::Node("PERSON:ada byron".into()),
        &why("it named her"),
    )
    .expect("used");
    assert_eq!(g.stats().expect("stats"), stats);
    assert_eq!(g.fingerprint().expect("print"), print);

    let db = store.db();
    let tables = db
        .rows(
            "SELECT name, coalesce(sql, '') FROM sqlite_master WHERE type = 'table'",
            &[],
        )
        .expect("tables");
    let mut work = 0;
    for t in &tables {
        let (name, sql) = (t.text(0).expect("name"), t.text(1).expect("sql"));
        let targets: Vec<String> = db
            .rows(
                "SELECT \"table\" FROM pragma_foreign_key_list(?)",
                &[name.into()],
            )
            .expect("keys")
            .iter()
            .map(|r| r.text(0).expect("table").to_string())
            .collect();
        if name.starts_with("work_") {
            work += 1;
            assert!(
                targets.iter().all(|t| t == "work_node"),
                "{name}: {targets:?}"
            );
        } else {
            assert!(!sql.contains("work_"), "{name} names the work graph");
            assert!(
                targets.iter().all(|t| !t.starts_with("work_")),
                "{name} references the work graph"
            );
        }
    }
    assert_eq!(work, 2);
    for (file, text) in [
        ("lib.rs", include_str!("../lib.rs")),
        ("events.rs", include_str!("../events.rs")),
        ("identity.rs", include_str!("../identity.rs")),
        ("ontology.rs", include_str!("../ontology.rs")),
        ("shape.rs", include_str!("../shape.rs")),
    ] {
        assert!(
            !text.contains("work_node") && !text.contains("work_edge"),
            "{file} reads the work graph"
        );
    }
}

/// Writes one run that changes `file`: routed, planned, looked into, asked, the tool's step, the action
/// and the outcome. Gives the ids in that order, with the decision and the approval last.
fn run_changing(w: &WorkGraph<'_>, run: &str, file: &str) -> Vec<WorkId> {
    let add = |kind, words: &str, reason: &str| {
        w.add(run, kind, words, &why(reason), &json!({}))
            .expect("added")
    };
    let led = |from, to, reason: &str| {
        w.link(from, WorkLink::LedTo, &WorkTarget::Work(to), &why(reason))
            .expect("led to")
    };
    let route = add(
        WorkKind::Step,
        "Choosing how to work (step 1)",
        "the kind given stands",
    );
    let decision = add(
        WorkKind::Decision,
        "System One chose answer",
        "the kind given stands",
    );
    w.link(
        route,
        WorkLink::DecidedBy,
        &WorkTarget::Work(decision),
        &why("routed"),
    )
    .expect("decided");
    let plan = add(WorkKind::Step, "Planning (step 2)", "a plan first");
    led(route, plan, "a plan first");
    let look = add(
        WorkKind::Step,
        "Looking into it (step 3)",
        "the plan: note who moved the date",
    );
    led(plan, look, "the plan: note who moved the date");
    w.link(
        look,
        WorkLink::Used,
        &WorkTarget::Evidence("span:doc:0:20".into()),
        &why("the plan: note who moved the date"),
    )
    .expect("used");
    let approval = add(
        WorkKind::Approval,
        "The person allowed write_note",
        "write the note",
    );
    led(look, approval, "write the note");
    let tool = add(
        WorkKind::Step,
        "Looking something up (step 4)",
        "write the note",
    );
    led(look, tool, "write the note");
    let action = add(WorkKind::Action, "Ran write_note", "write the note");
    led(tool, action, "write the note");
    w.link(
        action,
        WorkLink::Changed,
        &WorkTarget::File(file.into()),
        &why("write the note"),
    )
    .expect("changed");
    w.link(
        action,
        WorkLink::ApprovedBy,
        &WorkTarget::Work(approval),
        &why("allowed for exactly this call"),
    )
    .expect("approved");
    let outcome = add(WorkKind::Outcome, "Done.", "the run ended: delivered");
    led(tool, outcome, "the run ended: delivered");
    vec![route, plan, look, tool, action, outcome, decision, approval]
}

/// S029: "why did you change this file?" walks back from each change through its approval and the
/// steps that led to it, to the plan and the decision it came from, and cites every node; no model is
/// asked. A file nothing changed has no changes.
#[test]
fn why_a_file_changed_is_walked_back_to_the_plan_and_cites_its_nodes() {
    let (_t, store) = project("work-why");
    let w = WorkGraph::new(&store).expect("work graph");
    let first = run_changing(&w, "run-1", "/w/notes.md");
    let second = run_changing(&w, "run-2", "/w/notes.md");
    run_changing(&w, "run-3", "/w/other.md");

    let answer = why_changed(&store, "/w/notes.md").expect("why");
    assert_eq!(answer.file, "/w/notes.md");
    assert_eq!(answer.changes.len(), 2, "oldest first, one for each run");
    let c = &answer.changes[0];
    let [
        route,
        plan,
        look,
        tool,
        action,
        _outcome,
        decision,
        approval,
    ] = first[..]
    else {
        panic!("eight ids");
    };
    assert_eq!(c.action.id, action);
    assert_eq!(c.action.words, "Ran write_note");
    assert_eq!(c.reason.as_str(), "write the note");
    assert_eq!(
        c.approvals.iter().map(|n| n.id).collect::<Vec<_>>(),
        [approval]
    );
    assert_eq!(
        c.steps.iter().map(|n| n.id).collect::<Vec<_>>(),
        [tool, look, plan, route],
        "nearest first, back to the run's first step"
    );
    assert_eq!(
        c.steps[1].reason.as_str(),
        "the plan: note who moved the date"
    );
    assert_eq!(
        c.decisions.iter().map(|n| n.id).collect::<Vec<_>>(),
        [decision]
    );
    assert!(!c.stopped_at_cap);
    assert_eq!(answer.changes[1].action.id, second[4]);
    assert_eq!(answer.changes[1].action.run, "run-2");
    assert_eq!(
        answer.cites()[..7],
        [action, approval, tool, look, plan, route, decision]
    );
    assert!(
        why_changed(&store, "/w/never.md")
            .expect("why")
            .changes
            .is_empty()
    );
}

/// S029: a walk back over a very long run stops at its cap and says so.
#[test]
fn a_walk_back_stops_at_its_cap() {
    let (_t, store) = project("work-cap");
    let w = WorkGraph::new(&store).expect("work graph");
    let mut last = w
        .add("run", WorkKind::Step, "s", &why("x"), &json!({}))
        .expect("step");
    for _ in 0..WALK_CAP + 5 {
        let next = w
            .add("run", WorkKind::Step, "s", &why("x"), &json!({}))
            .expect("step");
        w.link(last, WorkLink::LedTo, &WorkTarget::Work(next), &why("x"))
            .expect("led");
        last = next;
    }
    let action = w
        .add("run", WorkKind::Action, "a", &why("x"), &json!({}))
        .expect("action");
    w.link(last, WorkLink::LedTo, &WorkTarget::Work(action), &why("x"))
        .expect("led");
    w.link(
        action,
        WorkLink::Changed,
        &WorkTarget::File("/f".into()),
        &why("x"),
    )
    .expect("changed");
    let c = &w.why_changed("/f").expect("why").changes[0];
    assert_eq!(c.steps.len(), WALK_CAP);
    assert!(c.stopped_at_cap);
}

/// S098: the whole work graph is read in one snapshot, every run's nodes in the order written, with
/// only the edges of the links asked for.
#[test]
fn a_snapshot_holds_every_runs_nodes_and_only_the_links_asked_for() {
    let (_t, store) = project("work-snapshot");
    let w = WorkGraph::new(&store).expect("work graph");
    let first = run_changing(&w, "run-1", "/a");
    let second = run_changing(&w, "run-2", "/b");
    let (nodes, edges) = w.snapshot(&[WorkLink::Used]).expect("snapshot");
    assert_eq!(nodes.len(), first.len() + second.len());
    assert!(
        nodes.windows(2).all(|w| w[0].id < w[1].id),
        "in the order written"
    );
    assert_eq!(
        nodes.iter().filter(|n| n.run == "run-2").count(),
        second.len()
    );
    assert_eq!(edges.len(), 2, "one USED edge a run");
    assert!(
        edges
            .iter()
            .all(|e| e.link == WorkLink::Used
                && e.to == WorkTarget::Evidence("span:doc:0:20".into()))
    );
    assert_eq!((edges[0].from, edges[1].from), (first[2], second[2]));
    let (_, none) = w.snapshot(&[]).expect("snapshot");
    assert!(none.is_empty());
}
