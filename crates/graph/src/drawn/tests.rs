//! Story S301: the core chooses which things are drawn beyond 2,000 (E10-Graph-and-Wiki-Views.md).

use super::*;
use crate::growth::tests::{View, caused, ev, event, project, stored};
use crate::{GROWTH_READ, NewEdge, Reason};
use std::collections::BTreeMap;

/// The stored graph as a view should draw it: the things drawn, and the links whose two ends are.
fn drawn_graph(
    g: &Graph<'_>,
    s: &ProjectStore,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let drawn = g.drawn_ids().expect("drawn");
    let (nodes, edges) = stored(s);
    let nodes: BTreeMap<_, _> = nodes
        .into_iter()
        .filter(|(id, _)| drawn.contains(id))
        .collect();
    let edges = edges
        .into_iter()
        .filter(|(id, _)| {
            let mut ends = id.splitn(3, '|');
            let from = ends.next().unwrap_or_default();
            let to = ends.nth(1).unwrap_or_default();
            nodes.contains_key(from) && nodes.contains_key(to)
        })
        .collect();
    (nodes, edges)
}

fn ids(view: &View) -> Vec<String> {
    view.nodes.keys().cloned().collect()
}

// ---- criterion 1: the rule ----

#[test]
fn beyond_the_most_a_new_thing_waits_and_nothing_drawn_leaves_while_things_are_stored() {
    let (_t, s) = project("drawn-wait");
    let g = Graph::new(&s).expect("graph");
    assert_eq!(DRAWN_MOST, 2000);
    g.set_drawn_most(3).expect("most");
    let a = event(&g, "A", "d1");
    event(&g, "B", "d1");
    event(&g, "C", "d1");
    let d = event(&g, "D", "d2");
    let e = event(&g, "E", "d2");
    // D becomes the best connected while a map runs: it still waits, and nothing drawn leaves for it.
    caused(&g, &d, &e, "d2");
    caused(&g, &d, &a, "d2");
    let mut view = View::default();
    view.catch_up(&g, GROWTH_READ);
    assert_eq!(ids(&view), ["EVENT:a", "EVENT:b", "EVENT:c"]);
    assert!(view.edges.is_empty(), "no link has both ends drawn");
    assert_eq!(g.growth(view.at, GROWTH_READ).expect("growth").hidden, 2);
    assert_eq!(g.not_drawn().expect("count"), 2);
    assert_eq!(
        (view.nodes.clone(), view.edges.clone()),
        drawn_graph(&g, &s)
    );
}

#[test]
fn choosing_afresh_draws_the_best_connected_a_tie_going_to_the_thing_stored_first() {
    let (_t, s) = project("drawn-choose");
    let g = Graph::new(&s).expect("graph");
    g.set_drawn_most(3).expect("most");
    let a = event(&g, "A", "d1");
    event(&g, "B", "d1");
    event(&g, "C", "d1");
    let d = event(&g, "D", "d2");
    let e = event(&g, "E", "d2");
    caused(&g, &d, &e, "d2");
    caused(&g, &d, &a, "d2");
    // D has two links, A and E one each (A stored first), B and C none.
    assert_eq!(g.choose_drawn().expect("chosen"), 4);
    let drawn: BTreeSet<String> = g.drawn_ids().expect("drawn").into_iter().collect();
    assert_eq!(
        drawn.into_iter().collect::<Vec<_>>(),
        ["EVENT:a", "EVENT:d", "EVENT:e"]
    );
    assert_eq!(
        g.choose_drawn().expect("again"),
        0,
        "the same rule chooses the same"
    );
    assert_eq!(g.not_drawn().expect("count"), 2);
}

#[test]
fn a_graph_mapped_before_is_drawn_by_the_same_rule() {
    let (_t, s) = project("drawn-before");
    let (owner, steps) = MIGRATIONS;
    s.migrate((owner, &steps[..steps.len() - 1]))
        .expect("the schema before the drawn set");
    // More than a view draws, the last stored the best connected: written straight to the old tables.
    s.db()
        .tx(|tx| -> Result<()> {
            for i in 0..DRAWN_MOST + 3 {
                tx.exec(
                    "INSERT INTO graph_node (id, type, apex, name, norm_name) VALUES (?, 'EVENT', 'EVENT', ?, ?)",
                    &[format!("EVENT:e{i}").into(), format!("E{i}").into(), format!("e{i}").into()],
                )?;
            }
            let hub = format!("EVENT:e{}", DRAWN_MOST + 2);
            for i in 0..3 {
                tx.exec(
                    "INSERT INTO graph_edge (from_id, type, to_id, reason, deterministic) VALUES (?, 'CAUSED', ?, 'led to', 1)",
                    &[hub.clone().into(), format!("EVENT:e{i}").into()],
                )?;
            }
            Ok(())
        })
        .expect("the older graph");
    let g = Graph::new(&s).expect("the graph, with its drawn set");
    let drawn = g.drawn_ids().expect("drawn");
    assert_eq!(drawn.len(), DRAWN_MOST as usize);
    assert!(
        drawn.contains(&format!("EVENT:e{}", DRAWN_MOST + 2)),
        "the hub is drawn"
    );
    assert!(
        !drawn.contains(&format!("EVENT:e{}", DRAWN_MOST + 1)),
        "the last stored with no link waits"
    );
    assert_eq!(g.not_drawn().expect("count"), 3);
    let mut view = View::default();
    view.catch_up(&g, GROWTH_READ);
    assert_eq!(view.nodes.len(), DRAWN_MOST as usize);
    assert_eq!(view.edges.len(), 3);
    assert_eq!(
        g.choose_drawn().expect("chosen"),
        0,
        "the migration and the choice agree"
    );
}

// ---- criterion 2: leaving and joining are told in the feed ----

#[test]
fn a_thing_leaving_the_drawn_set_is_taken_back_and_one_joining_is_stored() {
    let (_t, s) = project("drawn-told");
    let g = Graph::new(&s).expect("graph");
    g.set_drawn_most(3).expect("most");
    let a = event(&g, "A", "d1");
    let b = event(&g, "B", "d1");
    event(&g, "C", "d1");
    caused(&g, &a, &b, "d1");
    let d = event(&g, "D", "d2");
    let e = event(&g, "E", "d2");
    caused(&g, &d, &e, "d2");
    caused(&g, &d, &a, "d2");
    let mut view = View::default();
    view.catch_up(&g, GROWTH_READ);
    let at = view.at;
    g.choose_drawn().expect("chosen");
    // A has 2 links, D 2, B 1, E 1: A, D, then B (stored before E); C leaves.
    let told = g.growth(at, GROWTH_READ).expect("growth");
    let gone: Vec<String> = told.gone_nodes.iter().map(NodeId::to_string).collect();
    let joined: Vec<String> = told.nodes.iter().map(|n| n.id.to_string()).collect();
    let linked: Vec<String> = told
        .edges
        .iter()
        .map(|l| format!("{}|{}|{}", l.from, l.kind, l.to))
        .collect();
    assert_eq!(gone, ["EVENT:c"]);
    assert_eq!(joined, ["EVENT:d"]);
    assert_eq!(linked, ["EVENT:d|CAUSED|EVENT:a"]);
    assert_eq!(told.hidden, 2);
    view.apply(told);
    assert_eq!(
        (view.nodes.clone(), view.edges.clone()),
        drawn_graph(&g, &s)
    );
}

#[test]
fn a_view_that_applies_each_read_as_given_always_draws_the_drawn_graph() {
    let (_t, s) = project("drawn-any-pace");
    let g = Graph::new(&s).expect("graph");
    g.set_drawn_most(5).expect("most");
    let mut seed: u64 = 301;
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
    let mut chosen = 0;
    for round in 0..400 {
        match next(12) {
            0..=4 => {
                event(&g, &name(next(12)), &format!("doc{}", next(4)));
            }
            5..=7 => {
                let (a, b) = (next(12), next(12));
                let _ = g.add_edge(NewEdge {
                    from: NodeId::of("EVENT", &name(a)),
                    kind: "CAUSED".into(),
                    to: NodeId::of("EVENT", &name(b)),
                    reason: Reason::new(format!("{a} led to {b}")).expect("reason"),
                    deterministic: false,
                    evidence: vec![ev(&format!("doc{}", next(4)), 100, "led to")],
                });
            }
            8 => {
                g.retract_stale(&format!("doc{}", next(4)), &[])
                    .expect("retracted");
            }
            9 => {
                g.retract_document(&format!("doc{}", next(4)))
                    .expect("taken out");
            }
            _ => chosen += g.choose_drawn().expect("chosen"),
        }
        let drawn = g.drawn_ids().expect("drawn");
        assert!(drawn.len() <= 5, "round {round}: {} drawn", drawn.len());
        for (i, (view, page)) in views.iter_mut().enumerate() {
            if round % (i + 1) == 0 {
                view.catch_up(&g, *page);
                assert_eq!(
                    (view.nodes.clone(), view.edges.clone()),
                    drawn_graph(&g, &s),
                    "round {round}, {page} a read"
                );
            }
        }
    }
    assert!(
        chosen > 10,
        "the drawn set was chosen afresh {chosen} times"
    );
    let mut late = View::default();
    late.catch_up(&g, 1);
    assert_eq!((late.nodes, late.edges), drawn_graph(&g, &s));
}
