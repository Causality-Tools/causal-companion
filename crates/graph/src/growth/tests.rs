//! Story S292: the graph's feed, what was added and what was taken back, in order
//! (E10-Graph-and-Wiki-Views.md).

use super::*;
use crate::{NewEdge, NewEvidence, NewNode, Reason};
use cc_store::testing::{TempDir, temp_project};
use std::collections::BTreeMap;

pub(crate) fn project(name: &str) -> (TempDir, ProjectStore) {
    temp_project(name).expect("project")
}

pub(crate) fn ev(doc: &str, start: usize, snippet: &str) -> NewEvidence {
    NewEvidence {
        doc_id: doc.into(),
        start,
        end: start + snippet.chars().count(),
        snippet: snippet.into(),
    }
}

pub(crate) fn event(g: &Graph<'_>, name: &str, doc: &str) -> NodeId {
    g.add_node(NewNode::new("EVENT", name).with_evidence(ev(doc, 0, name)))
        .expect("event")
}

pub(crate) fn caused(g: &Graph<'_>, from: &NodeId, to: &NodeId, doc: &str) -> Added {
    g.add_edge(NewEdge {
        from: from.clone(),
        kind: "CAUSED".into(),
        to: to.clone(),
        reason: Reason::new(format!("{from} led to {to}")).expect("reason"),
        deterministic: false,
        evidence: vec![ev(doc, 100, "led to")],
    })
    .expect("link")
}

/// The record as written: number, stored or taken back, and the thing's id or the link's `from|TYPE|to`.
pub(crate) fn record(s: &ProjectStore) -> Vec<(i64, bool, String)> {
    s.db()
        .rows(
            "SELECT n, added, from_id, type, to_id FROM graph_change ORDER BY n",
            &[],
        )
        .expect("record")
        .iter()
        .map(|r| {
            let item = match r.opt_text(4).expect("to") {
                Some(to) => format!(
                    "{}|{}|{to}",
                    r.text(2).expect("from"),
                    r.text(3).expect("type")
                ),
                None => r.text(2).expect("id").to_string(),
            };
            (r.int(0).expect("n"), r.int(1).expect("added") == 1, item)
        })
        .collect()
}

/// What the graph's own tables hold now: each thing's name by id, each link's reason by `from|TYPE|to`.
pub(crate) fn stored(s: &ProjectStore) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let nodes = s
        .db()
        .rows("SELECT id, name FROM graph_node", &[])
        .expect("nodes")
        .iter()
        .map(|r| {
            (
                r.text(0).expect("id").to_string(),
                r.text(1).expect("name").to_string(),
            )
        })
        .collect();
    let edges = s
        .db()
        .rows("SELECT from_id, type, to_id, reason FROM graph_edge", &[])
        .expect("edges")
        .iter()
        .map(|r| {
            (
                format!(
                    "{}|{}|{}",
                    r.text(0).expect("from"),
                    r.text(1).expect("type"),
                    r.text(2).expect("to")
                ),
                r.text(3).expect("reason").to_string(),
            )
        })
        .collect();
    (nodes, edges)
}

/// A view that does only what it is handed, and fails the test if a read hands it something a view
/// would have to think about: a thing it already draws, a link whose end it does not draw, or the
/// taking back of something it never drew.
#[derive(Default)]
pub(crate) struct View {
    pub(crate) nodes: BTreeMap<String, String>,
    pub(crate) edges: BTreeMap<String, String>,
    pub(crate) at: u32,
}

impl View {
    pub(crate) fn apply(&mut self, grown: Growth) {
        if grown.restart {
            self.nodes.clear();
            self.edges.clear();
        }
        for (from, kind, to) in grown.gone_edges {
            let id = format!("{from}|{kind}|{to}");
            assert!(self.edges.remove(&id).is_some(), "{id} was never drawn");
        }
        for id in grown.gone_nodes {
            assert!(
                self.nodes.remove(id.as_str()).is_some(),
                "{id} was never drawn"
            );
            assert!(
                !self
                    .edges
                    .keys()
                    .any(|e| e.starts_with(&format!("{id}|")) || e.ends_with(&format!("|{id}"))),
                "{id} went and left a link behind"
            );
        }
        for n in grown.nodes {
            assert!(
                self.nodes.insert(n.id.to_string(), n.name).is_none(),
                "{} was handed twice",
                n.id
            );
        }
        for e in grown.edges {
            for end in [&e.from, &e.to] {
                assert!(
                    self.nodes.contains_key(end.as_str()),
                    "a link came before its end {end}"
                );
            }
            let id = format!("{}|{}|{}", e.from, e.kind, e.to);
            assert!(
                self.edges.insert(id.clone(), e.reason).is_none(),
                "{id} was handed twice"
            );
        }
        self.at = grown.newest;
    }

    /// Reads until the record says there is no more, `page` changes a read.
    pub(crate) fn catch_up(&mut self, g: &Graph<'_>, page: usize) {
        loop {
            let grown = g.growth(self.at, page).expect("growth");
            let more = grown.more;
            self.apply(grown);
            if !more {
                break;
            }
        }
    }
}

// ---- criterion 1: the record ----

#[test]
fn every_thing_and_link_stored_is_recorded_once_under_a_rising_number() {
    let (_t, s) = project("growth-record");
    let g = Graph::new(&s).expect("graph");
    assert_eq!(g.newest_change().expect("newest"), 0, "nothing ever stored");
    let flood = event(&g, "Depot flood", "d1");
    let delay = event(&g, "The delay", "d1");
    assert_eq!(caused(&g, &flood, &delay, "d1"), Added::New);
    // Seen again, and a link that only gains evidence: the graph a view draws did not change.
    event(&g, "Depot flood", "d2");
    assert_eq!(caused(&g, &flood, &delay, "d2"), Added::Merged);
    assert_eq!(
        record(&s),
        [
            (1, true, "EVENT:depot flood".to_string()),
            (2, true, "EVENT:the delay".to_string()),
            (
                3,
                true,
                "EVENT:depot flood|CAUSED|EVENT:the delay".to_string()
            ),
        ]
    );
    assert_eq!(g.newest_change().expect("newest"), 3);
}

#[test]
fn every_way_of_taking_back_is_recorded_and_no_number_is_used_twice() {
    let (_t, s) = project("growth-taken-back");
    let g = Graph::new(&s).expect("graph");
    let flood = event(&g, "Depot flood", "d1");
    let delay = event(&g, "The delay", "d1");
    let late = event(&g, "Late launch", "d2");
    let flooded = event(&g, "Flood at the depot", "d2");
    caused(&g, &flood, &delay, "d1");
    caused(&g, &delay, &late, "d2");
    g.add_edge(NewEdge {
        from: flood.clone(),
        kind: "SAME_AS".into(),
        to: flooded.clone(),
        reason: Reason::new("the same flood, named twice").expect("reason"),
        deterministic: true,
        evidence: Vec::new(),
    })
    .expect("joined");
    let before = record(&s).len();
    assert_eq!(before, 7);

    // An un-joining.
    assert!(
        g.undo_same_as(&flood, &flooded, "two floods")
            .expect("undone")
    );
    // A retraction: the first document is no longer there, so what only it held up goes, links first.
    let r = g.retract_stale("d1", &[]).expect("retracted");
    assert_eq!((r.nodes, r.edges), (2, 2), "{r:?}");
    // A document taken out of the evidence.
    g.retract_document("d2").expect("taken out");
    // Stored again after being taken back: a new number, never the old one.
    event(&g, "Depot flood", "d3");

    let all = record(&s);
    let after: Vec<(bool, &str)> = all[before..]
        .iter()
        .map(|(_, added, item)| (*added, item.as_str()))
        .collect();
    assert_eq!(
        after,
        [
            (false, "EVENT:depot flood|SAME_AS|EVENT:flood at the depot"),
            (false, "EVENT:depot flood|CAUSED|EVENT:the delay"),
            (false, "EVENT:depot flood"),
            (false, "EVENT:the delay|CAUSED|EVENT:late launch"),
            (false, "EVENT:the delay"),
            (false, "EVENT:flood at the depot"),
            (false, "EVENT:late launch"),
            (true, "EVENT:depot flood"),
        ]
    );
    let numbers: Vec<i64> = all.iter().map(|(n, _, _)| *n).collect();
    assert_eq!(
        numbers,
        (1..=15).collect::<Vec<i64>>(),
        "rising, none twice"
    );

    // Even if the newest lines of the record were ever cut away, their numbers are not given again.
    s.db()
        .exec("DELETE FROM graph_change WHERE n > 10", &[])
        .expect("cut");
    event(&g, "A new event", "d3");
    assert_eq!(record(&s).last().expect("last").0, 16);
}

#[test]
fn the_record_is_written_in_the_transaction_of_the_change() {
    let (_t, s) = project("growth-same-transaction");
    let g = Graph::new(&s).expect("graph");
    let flood = event(&g, "Depot flood", "d1");
    let delay = event(&g, "The delay", "d1");
    caused(&g, &flood, &delay, "d1");
    // A change that is rolled back leaves no line; one that fails half way leaves the graph and the
    // record as they were, together.
    let failed: Result<()> = s.db().tx(|tx| {
        tx.exec(
            "DELETE FROM graph_edge WHERE from_id = ?",
            &[flood.as_str().into()],
        )?;
        assert_eq!(
            tx.rows("SELECT count(*) FROM graph_change", &[])?[0].int(0)?,
            4,
            "the line is there with the change, before anything is committed"
        );
        Err(GraphError::EmptyName)
    });
    assert!(failed.is_err());
    assert_eq!(record(&s).len(), 3);
    assert_eq!(stored(&s).1.len(), 1);
    // A link refused (its end is not in the graph) writes nothing.
    let nowhere = NodeId::of("EVENT", "Never stored");
    assert!(
        g.add_edge(NewEdge {
            from: flood.clone(),
            kind: "CAUSED".into(),
            to: nowhere,
            reason: Reason::new("it did").expect("reason"),
            deterministic: false,
            evidence: vec![ev("d1", 5, "it did")],
        })
        .is_err()
    );
    assert_eq!(record(&s).len(), 3);
}

#[test]
fn a_graph_mapped_before_the_record_was_kept_is_recorded_things_first_then_links() {
    let (_t, s) = project("growth-mapped-before");
    // The file as it was before the record: every migration but the last.
    let (owner, steps) = MIGRATIONS;
    s.migrate((owner, &steps[..steps.len() - 2]))
        .expect("the older schema");
    let old = Graph {
        store: &s,
        ontology: Ontology::base(),
        part: None,
        rule: None,
    };
    let flood = event(&old, "Depot flood", "d1");
    let delay = event(&old, "The delay", "d1");
    caused(&old, &flood, &delay, "d1");
    let late = event(&old, "Late launch", "d2");
    caused(&old, &delay, &late, "d2");

    let g = Graph::new(&s).expect("the graph, with its record");
    let items: Vec<String> = record(&s).into_iter().map(|(_, _, item)| item).collect();
    assert_eq!(
        items,
        [
            "EVENT:depot flood",
            "EVENT:the delay",
            "EVENT:late launch",
            "EVENT:depot flood|CAUSED|EVENT:the delay",
            "EVENT:the delay|CAUSED|EVENT:late launch",
        ]
    );
    let mut view = View::default();
    view.catch_up(&g, 2);
    assert_eq!((view.nodes.clone(), view.edges.clone()), stored(&s));
    // And it goes on from there.
    event(&g, "A new event", "d3");
    assert_eq!(g.growth(5, GROWTH_READ).expect("growth").nodes.len(), 1);
}

// ---- criterion 2: the walk ----

#[test]
fn from_nothing_the_graph_is_replayed_in_the_order_it_was_written() {
    let (_t, s) = project("growth-replay");
    let g = Graph::new(&s).expect("graph");
    let flood = g
        .add_node(
            NewNode::new("EVENT", "Depot flood")
                .occurred_at("2026-02-20")
                .with_evidence(ev("d1", 0, "Depot flood")),
        )
        .expect("flood");
    let ada = g
        .add_node(NewNode::new("PERSON", "Ada Byron").with_evidence(ev("d1", 20, "Ada Byron")))
        .expect("ada");
    let delay = event(&g, "The delay", "d1");
    caused(&g, &flood, &delay, "d1");
    g.add_edge(NewEdge {
        from: ada.clone(),
        kind: "DECIDED".into(),
        to: delay.clone(),
        reason: Reason::new("she signed the memo").expect("reason"),
        deterministic: false,
        evidence: vec![ev("d1", 40, "Ada signed")],
    })
    .expect("decided");

    let grown = g.growth(0, GROWTH_READ).expect("growth");
    assert_eq!(
        grown,
        Growth {
            nodes: vec![
                GrownNode {
                    id: flood.clone(),
                    kind: "EVENT".into(),
                    name: "Depot flood".into(),
                    occurred_at: Some("2026-02-20".into()),
                },
                GrownNode {
                    id: ada.clone(),
                    kind: "PERSON".into(),
                    name: "Ada Byron".into(),
                    occurred_at: None,
                },
                GrownNode {
                    id: delay.clone(),
                    kind: "EVENT".into(),
                    name: "The delay".into(),
                    occurred_at: None,
                },
            ],
            edges: vec![
                GrownEdge {
                    from: flood.clone(),
                    kind: "CAUSED".into(),
                    to: delay.clone(),
                    reason: "EVENT:depot flood led to EVENT:the delay".into(),
                },
                GrownEdge {
                    from: ada,
                    kind: "DECIDED".into(),
                    to: delay,
                    reason: "she signed the memo".into(),
                },
            ],
            gone_nodes: Vec::new(),
            gone_edges: Vec::new(),
            newest: 5,
            more: false,
            restart: false,
            hidden: 0,
        }
    );
    // Nothing new since: an empty read at the same number.
    assert_eq!(
        g.growth(5, GROWTH_READ).expect("growth"),
        Growth {
            newest: 5,
            ..Growth::default()
        }
    );
}

#[test]
fn what_is_stored_and_taken_back_within_one_read_is_not_handed() {
    let (_t, s) = project("growth-netted");
    let g = Graph::new(&s).expect("graph");
    let flood = event(&g, "Depot flood", "kept");
    let seen = g.newest_change().expect("newest");
    // Stored and taken back after the view last read: it never hears of them.
    let delay = event(&g, "The delay", "gone");
    caused(&g, &flood, &delay, "gone");
    g.retract_stale("gone", &[]).expect("retracted");
    let grown = g.growth(seen, GROWTH_READ).expect("growth");
    assert_eq!(
        grown,
        Growth {
            newest: 5,
            ..Growth::default()
        }
    );

    // Taken back and stored again within one read: the view draws it already and is told nothing;
    // the link that went with it and did not come back is taken back.
    let late = event(&g, "Late launch", "again");
    caused(&g, &flood, &late, "again");
    let seen = g.newest_change().expect("newest");
    g.retract_stale("again", &[]).expect("retracted");
    event(&g, "Late launch", "again");
    let grown = g.growth(seen, GROWTH_READ).expect("growth");
    assert_eq!(
        grown,
        Growth {
            gone_edges: vec![(flood.clone(), "CAUSED".into(), late.clone())],
            newest: 10,
            ..Growth::default()
        }
    );
    // Read change by change, the same history is handed as it happened.
    let mut step = View::default();
    step.catch_up(&g, 1);
    let mut whole = View::default();
    whole.catch_up(&g, GROWTH_READ);
    assert_eq!((step.nodes.clone(), step.edges.clone()), stored(&s));
    assert_eq!((whole.nodes, whole.edges), stored(&s));
}

/// A map's worth of writing and taking back, read at every pace: whatever the size of a read and
/// wherever it falls, a view that only applies what it is handed ends up drawing the stored graph, is
/// never handed a link before its ends, and is never told to take back what it does not draw.
#[test]
fn a_view_that_applies_each_read_as_given_always_draws_the_stored_graph() {
    let (_t, s) = project("growth-any-pace");
    let g = Graph::new(&s).expect("graph");
    let mut seed: u64 = 292;
    let mut next = |below: u64| -> u64 {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % below
    };
    let mut views: Vec<(View, usize)> = [1, 2, 3, 7, GROWTH_READ]
        .into_iter()
        .map(|page| (View::default(), page))
        .collect();
    let name = |i: u64| format!("Event {i}");
    for round in 0..400 {
        match next(10) {
            0..=4 => {
                let i = next(12);
                event(&g, &name(i), &format!("doc{}", next(4)));
            }
            5..=7 => {
                let (a, b) = (next(12), next(12));
                let (from, to) = (NodeId::of("EVENT", &name(a)), NodeId::of("EVENT", &name(b)));
                // Refused when an end is not stored or both ends are one thing: nothing is written.
                let _ = g.add_edge(NewEdge {
                    from,
                    kind: "CAUSED".into(),
                    to,
                    reason: Reason::new(format!("{a} led to {b}")).expect("reason"),
                    deterministic: false,
                    evidence: vec![ev(&format!("doc{}", next(4)), 100, "led to")],
                });
            }
            8 => {
                g.retract_stale(&format!("doc{}", next(4)), &[])
                    .expect("retracted");
            }
            _ => {
                g.retract_document(&format!("doc{}", next(4)))
                    .expect("taken out");
            }
        }
        // Each view reads at its own beat, so reads fall across every kind of boundary.
        for (i, (view, page)) in views.iter_mut().enumerate() {
            if round % (i + 1) == 0 {
                view.catch_up(&g, *page);
                assert_eq!(
                    (view.nodes.clone(), view.edges.clone()),
                    stored(&s),
                    "round {round}, {page} a read"
                );
            }
        }
    }
    let (nodes, edges) = stored(&s);
    assert!(
        record(&s).len() > nodes.len() + edges.len() + 50,
        "the run took things back as well as storing them"
    );
    // A view opened afterwards and reading the whole history one change at a time ends on it too.
    let mut late = View::default();
    late.catch_up(&g, 1);
    assert_eq!((late.nodes, late.edges), (nodes, edges));
}

// ---- criterion 3: the cost of a read ----

#[test]
fn one_read_covers_at_most_500_changes_and_says_there_are_more() {
    let (_t, s) = project("growth-pages");
    let g = Graph::new(&s).expect("graph");
    for i in 0..520 {
        g.add_node(NewNode::new("EVENT", format!("Event {i}")))
            .expect("event");
    }
    let first = g.growth(0, GROWTH_READ).expect("first");
    assert_eq!(
        (first.nodes.len(), first.newest, first.more),
        (500, 500, true)
    );
    assert_eq!(first.nodes[499].name, "Event 499");
    let second = g.growth(first.newest, GROWTH_READ).expect("second");
    assert_eq!(
        (second.nodes.len(), second.newest, second.more),
        (20, 520, false)
    );
    assert_eq!(second.nodes[0].name, "Event 500");
}

#[test]
fn a_read_walks_only_what_is_new_and_no_other_table() {
    let (_t, s) = project("growth-cost");
    let _g = Graph::new(&s).expect("graph");
    let plan: Vec<String> = s
        .db()
        .rows(
            &format!("EXPLAIN QUERY PLAN {CHANGES_AFTER}"),
            &[0_i64.into(), 501_i64.into()],
        )
        .expect("plan")
        .iter()
        .map(|r| r.text(3).expect("detail").to_string())
        .collect();
    assert_eq!(plan.len(), 1, "{plan:?}");
    assert!(
        plan[0].starts_with("SEARCH graph_drawn_change USING INTEGER PRIMARY KEY (rowid>?)"),
        "the read starts at the number asked from and goes on from there: {plan:?}"
    );
}

// ---- criterion 4: a number the record does not hold ----

#[test]
fn a_number_beyond_the_record_starts_again_from_nothing() {
    let (_t, s) = project("growth-restart");
    let g = Graph::new(&s).expect("graph");
    let flood = event(&g, "Depot flood", "d1");
    let delay = event(&g, "The delay", "d1");
    caused(&g, &flood, &delay, "d1");
    // The view read up to 40 in a file since put back from a backup that holds 3 changes.
    let grown = g.growth(40, GROWTH_READ).expect("growth");
    assert!(grown.restart);
    assert_eq!(
        (grown.nodes.len(), grown.edges.len(), grown.newest),
        (2, 1, 3)
    );
    let mut view = View {
        at: 40,
        ..View::default()
    };
    view.nodes
        .insert("EVENT:from the newer file".into(), "x".into());
    view.catch_up(&g, 2);
    assert_eq!((view.nodes, view.edges), stored(&s));
    // At the record's own newest number nothing starts again.
    assert!(!g.growth(3, GROWTH_READ).expect("growth").restart);
    // An empty record asked from beyond it: start again, with nothing to draw.
    let (_t2, s2) = project("growth-restart-empty");
    let empty = Graph::new(&s2).expect("graph");
    assert_eq!(
        empty.growth(7, GROWTH_READ).expect("growth"),
        Growth {
            restart: true,
            ..Growth::default()
        }
    );
}
