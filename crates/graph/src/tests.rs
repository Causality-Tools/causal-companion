//! Story S045: the graph store, reasoned edges, evidence and typed walks (E07-Ingest-and-Graph.md).

use super::*;
use cc_store::testing::{TempDir, temp_project};

fn project(name: &str) -> (TempDir, ProjectStore) {
    temp_project(name).expect("project")
}

fn ev(doc: &str, start: usize, snippet: &str) -> NewEvidence {
    NewEvidence {
        doc_id: doc.into(),
        start,
        end: start + snippet.chars().count(),
        snippet: snippet.into(),
    }
}

fn edge(
    from: &NodeId,
    kind: &str,
    to: &NodeId,
    reason: &str,
    evidence: Vec<NewEvidence>,
) -> NewEdge {
    NewEdge {
        from: from.clone(),
        kind: kind.into(),
        to: to.clone(),
        reason: Reason::new(reason).expect("reason"),
        deterministic: false,
        evidence,
    }
}

/// Ada decided the delay; the missed delivery caused it; the delay caused the late launch.
fn story(g: &Graph<'_>) -> (NodeId, NodeId, NodeId, NodeId) {
    let ada = g
        .add_node(NewNode::new("PERSON", "Ada Byron"))
        .expect("ada");
    let miss = g
        .add_node(NewNode::new("EVENT", "Missed delivery").occurred_at("2026-02-20"))
        .expect("miss");
    let delay = g
        .add_node(NewNode::new("EVENT", "The delay").occurred_at("2026-03-01"))
        .expect("delay");
    let late = g
        .add_node(NewNode::new("EVENT", "Late launch").occurred_at("2026-05-10"))
        .expect("late");
    g.add_edge(edge(
        &ada,
        "DECIDED",
        &delay,
        "she signed the memo",
        vec![ev("d1", 10, "Ada signed")],
    ))
    .expect("decided");
    g.add_edge(edge(
        &miss,
        "CAUSED",
        &delay,
        "the parts were late",
        vec![ev("d1", 40, "parts late")],
    ))
    .expect("caused");
    g.add_edge(edge(
        &delay,
        "CAUSED",
        &late,
        "launch moved",
        vec![ev("d2", 0, "moved to May")],
    ))
    .expect("caused");
    (ada, miss, delay, late)
}

#[test]
fn node_ids_come_from_the_type_and_the_normalised_name() {
    assert_eq!(
        NodeId::of("PERSON", "  Jane   DOE ").as_str(),
        "PERSON:jane doe"
    );
    assert_eq!(
        NodeId::of("PERSON", "Jane-Doe"),
        NodeId::of("PERSON", "jane doe")
    );
    let (_t, s) = project("ids");
    let g = Graph::new(&s).expect("graph");
    let a = g.add_node(NewNode::new("PERSON", "Jane Doe")).expect("a");
    let b = g.add_node(NewNode::new("PERSON", "jane  doe")).expect("b");
    assert_eq!(a, b);
    assert_eq!(g.stats().expect("stats").nodes, 1);
    assert!(matches!(
        g.add_node(NewNode::new("WIDGET", "x")),
        Err(GraphError::TypeNotAllowed(t)) if t == "WIDGET"
    ));
    assert!(matches!(
        g.add_node(NewNode::new("PERSON", " - ")),
        Err(GraphError::EmptyName)
    ));
}

#[test]
fn an_edge_needs_a_reason_and_a_non_deterministic_edge_needs_evidence() {
    // The Rust type cannot be built empty…
    assert!(matches!(Reason::new(""), Err(GraphError::EmptyReason)));
    assert!(matches!(
        Reason::try_from("   "),
        Err(GraphError::EmptyReason)
    ));
    let (_t, s) = project("edges");
    let g = Graph::new(&s).expect("graph");
    let ada = g.add_node(NewNode::new("PERSON", "Ada")).expect("ada");
    let delay = g.add_node(NewNode::new("EVENT", "Delay")).expect("delay");
    // …a non-deterministic edge without evidence is refused before the table…
    assert!(matches!(
        g.add_edge(edge(&ada, "DECIDED", &delay, "she signed", vec![])),
        Err(GraphError::NoEvidence)
    ));
    assert!(matches!(
        g.add_edge(edge(
            &ada,
            "DECIDED",
            &ada,
            "she signed",
            vec![ev("d", 0, "x")]
        )),
        Err(GraphError::SelfLoop)
    ));
    assert!(matches!(
        g.add_edge(edge(
            &ada,
            "DECIDED",
            &NodeId::of("EVENT", "nothing"),
            "r",
            vec![ev("d", 0, "x")]
        )),
        Err(GraphError::MissingEnd(_))
    ));
    // …and the table refuses both again when the type is bypassed.
    let db = s.db();
    let raw = |reason: &str, deterministic: bool, evidence: &str| {
        db.exec(
            "INSERT INTO graph_edge (from_id, type, to_id, reason, deterministic, evidence_ids) VALUES (?, 'DECIDED', ?, ?, ?, ?)",
            &[ada.as_str().into(), delay.as_str().into(), reason.into(), deterministic.into(), evidence.into()],
        )
    };
    assert!(matches!(
        raw("", false, "[\"ev_1\"]"),
        Err(StoreError::Refused(_))
    ));
    assert!(matches!(
        raw("   ", true, "[]"),
        Err(StoreError::Refused(_))
    ));
    assert!(matches!(
        raw("she signed", false, "[]"),
        Err(StoreError::Refused(_))
    ));
    g.add_edge(edge(
        &ada,
        "DECIDED",
        &delay,
        "she signed the memo",
        vec![ev("d", 3, "signed")],
    ))
    .expect("a reasoned, evidenced edge");
    // A deterministic edge needs no evidence.
    let mut det = edge(
        &ada,
        "PARTICIPATED_IN",
        &delay,
        "named in the minutes' attendee list",
        vec![],
    );
    det.deterministic = true;
    assert_eq!(g.add_edge(det).expect("deterministic"), Added::New);
    assert_eq!(g.stats().expect("stats").edges, 2);
}

#[test]
fn the_same_edge_again_keeps_its_reason_and_joins_its_evidence() {
    let (_t, s) = project("merge");
    let g = Graph::new(&s).expect("graph");
    let (ada, _, delay, _) = story(&g);
    let again = edge(
        &ada,
        "DECIDED",
        &delay,
        "a second reason",
        vec![ev("d3", 5, "Ada again")],
    );
    assert_eq!(g.add_edge(again).expect("merge"), Added::Merged);
    let n = g.neighbourhood(&ada, &["DECIDED"], 10).expect("walk");
    assert_eq!(n.items.len(), 1);
    assert_eq!(n.items[0].edge.reason.as_str(), "she signed the memo");
    let spans = g
        .evidence(&EvidenceOf::Edge {
            from: ada,
            kind: "DECIDED".into(),
            to: delay,
        })
        .expect("evidence");
    assert_eq!(
        spans.iter().map(|e| e.snippet.as_str()).collect::<Vec<_>>(),
        ["Ada signed", "Ada again"]
    );
}

#[test]
fn the_walks_answer_from_one_snapshot() {
    let (_t, s) = project("walks");
    let g = Graph::new(&s).expect("graph");
    let (ada, miss, delay, late) = story(&g);

    let r = g.resolve("ada", 10).expect("resolve");
    assert_eq!(
        r.items.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        [ada.as_str()]
    );
    // Every top-ranked candidate, never just the first.
    g.add_node(NewNode::new("PERSON", "Ada Lovelace"))
        .expect("second ada");
    let r = g.resolve("Ada", 10).expect("resolve");
    assert_eq!(r.items.len(), 2, "both start with the name");
    let r = g.resolve("Ada", 1).expect("resolve");
    assert!(r.stopped_at_budget);

    let e = g
        .edge(&ada, "DECIDED", &delay)
        .expect("edge")
        .expect("there");
    assert_eq!(e.reason.as_str(), "she signed the memo");
    assert_eq!(e.evidence_ids.len(), 1);
    assert_eq!(g.edge(&delay, "DECIDED", &ada).expect("edge"), None);

    let n = g.neighbourhood(&delay, &[], 10).expect("neighbourhood");
    assert_eq!(n.items.len(), 3);
    assert!(
        n.items
            .iter()
            .any(|x| x.direction == Direction::Out && x.node.id == late)
    );
    assert!(matches!(
        g.neighbourhood(&NodeId::of("EVENT", "nothing"), &[], 10),
        Err(GraphError::NoSuchNode(_))
    ));

    let p = g.causal_paths(&miss, &late, 4, 10).expect("paths");
    assert_eq!(p.items.len(), 1);
    assert_eq!(
        p.items[0]
            .edges
            .iter()
            .map(|e| e.to.clone())
            .collect::<Vec<_>>(),
        [delay.clone(), late.clone()]
    );
    assert!(
        g.causal_paths(&late, &miss, 4, 10)
            .expect("none")
            .items
            .is_empty()
    );
    assert!(
        g.causal_paths(&miss, &late, 1, 10)
            .expect("too short")
            .items
            .is_empty()
    );

    let t = g.timeline(&TimelineQuery::default(), 10).expect("timeline");
    assert_eq!(
        t.items.iter().map(|n| n.id.clone()).collect::<Vec<_>>(),
        [miss.clone(), delay.clone(), late.clone()]
    );
    let t = g
        .timeline(
            &TimelineQuery {
                around: Some(late.clone()),
                ..Default::default()
            },
            10,
        )
        .expect("around");
    assert_eq!(
        t.items.iter().map(|n| n.id.clone()).collect::<Vec<_>>(),
        [delay.clone(), late.clone()]
    );
    let t = g
        .timeline(
            &TimelineQuery {
                from: Some("2026-03".into()),
                to: Some("2026-04".into()),
                ..Default::default()
            },
            10,
        )
        .expect("span");
    assert_eq!(t.items.len(), 1);

    let all = g
        .evidence(&EvidenceOf::Edge {
            from: miss.clone(),
            kind: "CAUSED".into(),
            to: delay.clone(),
        })
        .expect("ev");
    assert_eq!(all.len(), 1);
    assert_eq!(
        (all[0].doc_id.as_str(), all[0].start, all[0].end),
        ("d1", 40, 50)
    );
    let by_id = g
        .evidence(&EvidenceOf::Ids(vec![all[0].id.clone()]))
        .expect("by id");
    assert_eq!(by_id, all);
}

#[test]
fn the_fingerprint_moves_only_when_the_graph_does() {
    let (_t, s) = project("fingerprint");
    let g = Graph::new(&s).expect("graph");
    let empty = g.fingerprint().expect("fp");
    story(&g);
    let full = g.fingerprint().expect("fp");
    assert_ne!(empty, full);
    g.add_node(NewNode::new("PERSON", "Ada Byron"))
        .expect("seen again");
    assert_eq!(g.fingerprint().expect("fp"), full);
}

#[test]
fn overlays_are_namespaced_and_inherit_their_apex() {
    let o = Ontology::base()
        .with_node_overlay("mod.MILESTONE", "EVENT")
        .expect("overlay");
    assert_eq!(o.apex("mod.MILESTONE"), Some("EVENT"));
    assert!(matches!(
        Ontology::base().with_node_overlay("PERSON", "PERSON"),
        Err(OverlayError::BadName(_))
    ));
    assert!(matches!(
        Ontology::base().with_node_overlay("mod.X", "WIDGET"),
        Err(OverlayError::UnknownBase(_))
    ));
    assert_eq!(BASE_TYPES.len(), 10);
}

#[test]
fn graph_failures_have_their_words() {
    let e = GraphError::EmptyReason.entry();
    assert_eq!(e.problem, "graph/empty-reason");
    assert_eq!(
        e.words(),
        "A link between two things had no reason, so it was not saved. It was not saved, and is counted among what was dropped."
    );
}
