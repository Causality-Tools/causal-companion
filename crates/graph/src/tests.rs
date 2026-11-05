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

#[test]
fn planted_name_variants_are_joined_within_their_kind_and_the_walks_follow_them() {
    let (_t, s) = project("identity");
    let g = Graph::new(&s).expect("graph");
    let helen = g
        .add_node(
            NewNode::new("PERSON", "Helen Okafor")
                .with_alias("Director")
                .with_evidence(ev("d1", 0, "Helen Okafor, Director")),
        )
        .expect("helen");
    let ms = g.add_node(NewNode::new("PERSON", "Ms Okafor")).expect("ms");
    let initial = g
        .add_node(NewNode::new("PERSON", "H. Okafor"))
        .expect("initial");
    let director = g
        .add_node(NewNode::new("PERSON", "the Director"))
        .expect("director");
    let tom = g
        .add_node(NewNode::new("PERSON", "Tom Pryce"))
        .expect("tom");
    let tim = g
        .add_node(NewNode::new("PERSON", "Tim Pryce"))
        .expect("tim");
    let pryce = g
        .add_node(NewNode::new("PERSON", "Mr Pryce"))
        .expect("pryce");
    let org = g
        .add_node(NewNode::new("ORGANISATION", "Halvey Fitout Ltd"))
        .expect("org");
    let org2 = g
        .add_node(NewNode::new("ORGANISATION", "Halvey Fitout"))
        .expect("org2");
    // An event that shares the surname is never joined to a person.
    let event = g.add_node(NewNode::new("EVENT", "Okafor")).expect("event");
    let delay = g
        .add_node(NewNode::new("EVENT", "Postponement").occurred_at("2026-02-24"))
        .expect("delay");
    g.add_edge(edge(
        &ms,
        "DECIDED",
        &delay,
        "the minutes say she decided",
        vec![ev("d2", 0, "Ms Okafor decided")],
    ))
    .expect("decided");

    let report = g.link_identities().expect("link");
    let mut class = g.identity(&helen).expect("identity");
    class.sort();
    let mut want = vec![helen.clone(), ms.clone(), initial.clone(), director.clone()];
    want.sort();
    assert_eq!(class, want, "{report:?}");
    assert!(
        !g.identity(&event).expect("event").contains(&helen),
        "never across kinds"
    );
    assert_eq!(g.identity(&org).expect("org"), [org2.clone(), org.clone()]);
    assert_eq!(
        report.unsure,
        [Unsure {
            node: pryce.clone(),
            candidates: vec![tim.clone(), tom.clone()]
        }],
        "two people share the surname: listed, not joined"
    );
    let why = g
        .edge(&ms, "SAME_AS", &helen)
        .expect("edge")
        .expect("linked");
    assert_eq!(
        why.reason.as_str(),
        "\"Ms Okafor\" gives only the surname, and no other person in this project has that surname"
    );
    let alias = g
        .edge(&director, "SAME_AS", &helen)
        .expect("edge")
        .expect("by alias");
    assert!(
        !alias.deterministic && alias.evidence_ids.len() == 1,
        "an alias link cites its source"
    );

    // "the Director" resolves to Helen Okafor and reaches the decision made under "Ms Okafor".
    let r = g.resolve("the Director", 5).expect("resolve");
    assert_eq!(
        r.items.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        [helen.as_str()]
    );
    let n = g.neighbourhood(&helen, &["DECIDED"], 10).expect("walk");
    assert_eq!(n.items.len(), 1);
    assert_eq!(n.items[0].node.id, delay);
    assert!(
        g.neighbourhood(&helen, &[], 10)
            .expect("all")
            .items
            .iter()
            .all(|x| x.edge.kind != "SAME_AS")
    );
    assert_eq!(
        g.causal_paths(&director, &delay, 2, 5)
            .expect("paths")
            .items
            .len(),
        1
    );

    // Across kinds is refused by the type check; an undone link stays undone.
    let mut across = edge(&helen, "SAME_AS", &event, "same word", vec![]);
    across.deterministic = true;
    assert!(matches!(
        g.add_edge(across),
        Err(GraphError::SameAsAcrossKinds(_, _))
    ));
    assert!(
        g.undo_same_as(&initial, &helen, "H. Okafor is her brother")
            .expect("undo")
    );
    assert!(!g.identity(&helen).expect("identity").contains(&initial));
    assert!(
        g.link_identities().expect("again").linked.is_empty(),
        "an undone pair is not joined again"
    );
    let mut back = edge(&initial, "SAME_AS", &helen, "try again", vec![]);
    back.deterministic = true;
    assert!(
        matches!(g.add_edge(back), Err(GraphError::IdentityUndone(why)) if why == "H. Okafor is her brother")
    );
}

#[test]
fn the_timeline_orders_by_date_and_says_which_dates_come_from_the_document() {
    let (_t, s) = project("timeline");
    let g = Graph::new(&s).expect("graph");
    let stated = g
        .add_node(NewNode::new("EVENT", "Inspection failed").occurred_at("2026-02-17"))
        .expect("stated");
    let inferred = g
        .add_node(NewNode::new("EVENT", "Storm").date_from_document("2026-02-10"))
        .expect("inferred");
    let late = g
        .add_node(NewNode::new("EVENT", "Cases delivered").date_from_document("2026-03-27"))
        .expect("late");
    let t = g.timeline(&TimelineQuery::default(), 10).expect("timeline");
    assert_eq!(
        t.items
            .iter()
            .map(|n| (n.id.clone(), n.date_inferred))
            .collect::<Vec<_>>(),
        [
            (inferred.clone(), true),
            (stated.clone(), false),
            (late.clone(), true)
        ]
    );
    // A date the source states replaces an inferred one; an inferred one never replaces a stated one.
    g.add_node(NewNode::new("EVENT", "Storm").occurred_at("2026-02-09"))
        .expect("stated now");
    g.add_node(NewNode::new("EVENT", "Inspection failed").date_from_document("2026-02-24"))
        .expect("kept");
    let t = g.timeline(&TimelineQuery::default(), 10).expect("timeline");
    assert_eq!(
        t.items
            .iter()
            .map(|n| (n.occurred_at.clone().unwrap_or_default(), n.date_inferred))
            .collect::<Vec<_>>(),
        [
            ("2026-02-09".into(), false),
            ("2026-02-17".into(), false),
            ("2026-03-27".into(), true)
        ]
    );
}

#[test]
fn a_documents_facts_are_the_nodes_and_edges_citing_it() {
    let (_t, s) = project("cited");
    let g = Graph::new(&s).expect("graph");
    let a = g
        .add_node(NewNode::new("PERSON", "Ada").with_evidence(ev("d1", 0, "Ada")))
        .expect("a");
    let b = g
        .add_node(NewNode::new("EVENT", "Delay").with_evidence(ev("d2", 0, "Delay")))
        .expect("b");
    g.add_edge(edge(
        &a,
        "DECIDED",
        &b,
        "she did",
        vec![ev("d1", 5, "decided")],
    ))
    .expect("edge");
    let f = g.cited_by_document("d1").expect("facts");
    assert_eq!(
        f.nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        [a.as_str()]
    );
    assert_eq!(f.edges.len(), 1);
    let f2 = g.cited_by_document("d2").expect("facts");
    assert_eq!((f2.nodes.len(), f2.edges.len()), (1, 0));
    assert_eq!(
        g.cited_by_document("d9").expect("none"),
        DocumentFacts::default()
    );
}
