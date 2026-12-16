//! Story S045: the graph store, reasoned edges, evidence and typed walks (the Backlog's E07).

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
    // A module's id is lowercase kebab (S116), so its namespace may hold a hyphen.
    let kebab = Ontology::base()
        .with_node_overlay("my-module.MILESTONE", "EVENT")
        .and_then(|o| o.with_edge_overlay("my-module.LED_TO", None))
        .expect("a kebab namespace");
    assert!(kebab.allows_edge("my-module.LED_TO"));
    // A link refines a base link or none (S310).
    assert!(matches!(
        Ontology::base().with_edge_overlay("mod.LED_TO", Some("WIDGET")),
        Err(OverlayError::UnknownBase(_))
    ));
    assert!(matches!(
        Ontology::base().with_edge_overlay("mod.LED_TO", Some("PERSON")),
        Err(OverlayError::UnknownBase(_))
    ));
    assert!(
        Ontology::base()
            .with_edge_overlay("mod.LED_TO", Some("CAUSED"))
            .is_ok()
    );
    assert!(matches!(
        Ontology::base().with_node_overlay("My-Module.MILESTONE", "EVENT"),
        Err(OverlayError::BadName(_))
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
        .expect("an organisation");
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
    assert_eq!(
        g.identity(&org).expect("an organisation"),
        [org2.clone(), org.clone()]
    );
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

#[test]
fn what_a_document_alone_gives_the_map_is_unmoved_when_another_cites_the_same_link() {
    // S300: a document's Wiki pages are judged on this, so a later document of the same map that
    // reads the same link leaves them current.
    let (_t, s) = project("alone");
    let g = Graph::new(&s).expect("graph");
    let a = g
        .add_node(NewNode::new("PERSON", "Ada").with_evidence(ev("d1", 0, "Ada")))
        .expect("a");
    let b = g
        .add_node(NewNode::new("EVENT", "Delay").with_evidence(ev("d1", 9, "Delay")))
        .expect("b");
    g.add_edge(edge(
        &a,
        "DECIDED",
        &b,
        "she did",
        vec![ev("d1", 5, "decided")],
    ))
    .expect("edge");
    let before = g.cited_by_document_alone("d1").expect("facts");
    assert_eq!(before.edges[0].evidence_ids.len(), 1);
    g.add_edge(edge(
        &a,
        "DECIDED",
        &b,
        "she did",
        vec![ev("d2", 3, "decided")],
    ))
    .expect("merged");
    assert_eq!(g.cited_by_document_alone("d1").expect("facts"), before);
    // All of what cites it still moves: the link now has the other's evidence too.
    assert_eq!(
        g.cited_by_document("d1").expect("facts").edges[0]
            .evidence_ids
            .len(),
        2
    );
    let theirs = g.cited_by_document_alone("d2").expect("facts");
    assert_eq!((theirs.nodes.len(), theirs.edges.len()), (0, 1));
    assert_eq!(theirs.edges[0].evidence_ids.len(), 1);

    // S327: what one pass reads for every document is what is read one document at a time, and a
    // document's own evidence is what "alone" keeps on each link.
    let every = g.cited_by_every_document().expect("every");
    let own = g.evidence_by_document().expect("own");
    assert_eq!(every.len(), 2);
    for doc in ["d1", "d2"] {
        assert_eq!(
            every[doc],
            g.cited_by_document(doc).expect("facts"),
            "{doc}"
        );
        let mut alone = every[doc].clone();
        for e in &mut alone.edges {
            e.evidence_ids.retain(|id| own[doc].contains(id));
        }
        assert_eq!(
            alone,
            g.cited_by_document_alone(doc).expect("facts"),
            "{doc}"
        );
    }
    assert!(!every.contains_key("d9"), "a document that cites nothing");
}

/// Four tellings of one postponement, a café decision by the same person, and a storm.
fn tellings(g: &Graph<'_>) -> (Vec<NodeId>, NodeId) {
    let helen = g
        .add_node(NewNode::new("PERSON", "Helen Okafor"))
        .expect("helen");
    let mut posts = Vec::new();
    for (i, name) in [
        "postponement of the opening of the exhibition",
        "postponement of the exhibition",
        "postponed opening to 16 May",
        "decision to postpone the launch",
    ]
    .iter()
    .enumerate()
    {
        let id = g
            .add_node(NewNode::new("EVENT", *name).with_evidence(ev(&format!("d{i}"), 0, name)))
            .expect("event");
        g.add_edge(edge(
            &helen,
            "DECIDED",
            &id,
            "she decided",
            vec![ev(&format!("d{i}"), 30, "decided")],
        ))
        .expect("decided");
        posts.push(id);
    }
    let cafe = g
        .add_node(
            NewNode::new("EVENT", "reopening of the harbour cafe put back")
                .with_evidence(ev("c", 0, "put back")),
        )
        .expect("cafe");
    g.add_edge(edge(
        &helen,
        "DECIDED",
        &cafe,
        "she decided",
        vec![ev("c", 9, "I have decided")],
    ))
    .expect("cafe decided");
    g.add_node(NewNode::new("EVENT", "severe storm").with_evidence(ev("s", 0, "storm")))
        .expect("storm");
    (posts, cafe)
}

#[tokio::test]
async fn the_same_event_told_four_times_is_joined_and_the_cafe_stays_apart() {
    let (_t, s) = project("events");
    let g = Graph::new(&s).expect("graph");
    let (posts, cafe) = tellings(&g);
    let asked = std::cell::Cell::new(0);
    // A scripted judge: postponements are one event; anything with the café is not; the rest unsure.
    let judge =
        async |q: &str, a: &str, b: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            asked.set(asked.get() + 1);
            assert!(q.contains("same real event"));
            let post = |s: &str| s.contains("postpone");
            Ok(if post(a) && post(b) {
                Judgement {
                    same: true,
                    confidence: 0.95,
                }
            } else if a.contains("cafe") || b.contains("cafe") {
                Judgement {
                    same: false,
                    confidence: 0.9,
                }
            } else {
                Judgement {
                    same: false,
                    confidence: 0.55,
                }
            })
        };
    let pairs = g.event_pairs(DEFAULT_PAIR_CAP).expect("pairs");
    assert!(pairs.iter().all(|p| p.a != p.b));
    assert!(
        pairs[0].a_summary.contains("decided by: Helen Okafor"),
        "{}",
        pairs[0].a_summary
    );
    let r = g
        .join_events(&judge, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    let class = g.identity(&posts[0]).expect("identity");
    assert_eq!(class.len(), 4, "{r:?}");
    assert!(posts.iter().all(|p| class.contains(p)));
    assert!(!class.contains(&cafe), "the café decision stays apart");
    let link = g
        .edge(&r.linked[0].from, "SAME_AS", &r.linked[0].to)
        .expect("edge")
        .expect("there");
    assert!(
        link.reason
            .as_str()
            .starts_with("judged the same event by the judge: ")
    );
    assert_eq!(link.evidence_ids.len(), 2, "both sources cited");
    assert!(r.linked.len() <= 3, "a pair already joined is not asked");

    // Again: every pair was judged or joined, so nothing is asked; an undone link is never remade.
    let before = asked.get();
    let again = g
        .join_events(&judge, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("again");
    assert_eq!((again.judged, asked.get()), (0, before));
    let (x, y) = (r.linked[0].from.clone(), r.linked[0].to.clone());
    assert!(
        g.undo_same_as(&x, &y, "two different meetings")
            .expect("undo")
    );
    g.join_events(&judge, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("after undo");
    assert!(
        !g.identity(&x).expect("identity").contains(&y),
        "an undone pair is never rejoined"
    );
}

#[tokio::test]
async fn an_unsure_judgement_is_listed_and_a_failed_one_is_asked_again() {
    let (_t, s) = project("events-unsure");
    let g = Graph::new(&s).expect("graph");
    let (posts, _) = tellings(&g);
    let unsure =
        async |_: &str, _: &str, _: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            Ok(Judgement {
                same: true,
                confidence: 0.6,
            })
        };
    let all = g.event_pairs(100).expect("pairs").len();
    let r = g.join_events(&unsure, DEFAULT_LINE, 2).await.expect("join");
    assert!(r.passes > 1, "passes of two pairs until none is left");
    assert_eq!(
        (r.candidates, r.judged, r.linked.len(), r.unsure.len()),
        (all, all, 0, all)
    );
    assert_eq!(g.identity(&posts[0]).expect("identity").len(), 1);
    let failing =
        async |_: &str, _: &str, _: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            Err(cc_catalogue::Entry::new(
                "models/x",
                "The model could not be reached.",
                "Try again.",
            ))
        };
    let (_t2, s2) = project("events-failing");
    let g = Graph::new(&s2).expect("graph");
    tellings(&g);
    let waiting = g.event_pairs(DEFAULT_PAIR_CAP).expect("pairs").len();
    let r = g
        .join_events(&failing, DEFAULT_LINE, 1)
        .await
        .expect("join");
    assert_eq!(
        (r.passes, r.failures.len()),
        (1, 1),
        "a pass of only failures ends the run"
    );
    assert!(r.failures[0].ends_with("The model could not be reached."));
    assert_eq!(
        g.event_pairs(DEFAULT_PAIR_CAP).expect("pairs").len(),
        waiting,
        "a pair the judge could not answer is asked again"
    );
}

/// S053: the pairs a judge left unjoined without being sure are read back as they stand, and the
/// identities with the member that stands for each.
#[tokio::test]
async fn unsure_pairs_are_read_back_until_joined_or_undone_and_each_identity_names_who_stands_for_it()
 {
    let (_t, s) = project("events-unsure-read");
    let g = Graph::new(&s).expect("graph");
    let (posts, _) = tellings(&g);
    let unsure =
        async |_: &str, _: &str, _: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            Ok(Judgement {
                same: false,
                confidence: 0.55,
            })
        };
    let r = g
        .join_events(&unsure, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    let listed = g.unsure_pairs(DEFAULT_LINE).expect("unsure");
    assert!(!listed.is_empty());
    assert_eq!(listed.len(), r.unsure.len());
    assert!(
        listed
            .iter()
            .all(|p| !p.same && p.confidence < DEFAULT_LINE)
    );
    // A "different" the judge was sure of is no longer worth checking.
    assert!(g.unsure_pairs(0.5).expect("unsure").is_empty());
    assert!(g.identity_classes().expect("classes").is_empty());

    // The person says one pair is not the same: it is not listed again.
    let first = listed[0].clone();
    g.undo_same_as(&first.a, &first.b, "two different meetings")
        .expect("undone");
    let after = g.unsure_pairs(DEFAULT_LINE).expect("unsure");
    assert_eq!(after.len(), listed.len() - 1);
    assert!(!after.contains(&first));

    // A pair joined since is one identity, with the member that stands for it, and is not listed.
    let pair = after[0].clone();
    g.add_edge(edge(
        &pair.a,
        "SAME_AS",
        &pair.b,
        "the person said so",
        vec![ev("d0", 0, "postponement")],
    ))
    .expect("joined");
    assert!(
        !g.unsure_pairs(DEFAULT_LINE)
            .expect("unsure")
            .contains(&pair)
    );
    let classes = g.identity_classes().expect("classes");
    assert_eq!(classes.len(), 1);
    let (stands, members) = &classes[0];
    let mut both = vec![pair.a.clone(), pair.b.clone()];
    both.sort();
    assert_eq!(*members, both);
    assert!(members.contains(stands));
    assert!(posts.contains(stands));
}

/// S392: joined by System One only, a pair it is unsure of stays two and is listed for the person;
/// its sure answers stand as ever, and nothing goes to the chat model.
#[tokio::test]
async fn by_system_one_only_an_unsure_pair_stays_two_and_is_listed() {
    let (_t, s) = project("events-system-one-only");
    let g = Graph::new(&s).expect("graph");
    let (posts, cafe) = tellings(&g);
    g.add_node(NewNode::new("EVENT", "storm damage").with_evidence(ev("s2", 0, "damage")))
        .expect("storm damage");
    let post = |s: &str| s.contains("postpone");
    let pages = std::cell::Cell::new(0);
    let system_one = by_page(&pages, |a, b| {
        if post(a) && post(b) {
            (true, 0.9)
        } else if a.contains("cafe") || b.contains("cafe") {
            (false, 0.95)
        } else {
            (true, 0.6)
        }
    });
    let r = g
        .join_events_by_system_one(&system_one, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((r.by_chat, r.by_system_one), (0, r.judged));
    assert!(!g.identity(&posts[0]).expect("identity").contains(&cafe));
    assert!(!r.linked.is_empty(), "a sure yes still joins");
    assert!(!r.unsure.is_empty(), "an unsure pair is counted");
    let storm = NodeId::of("EVENT", "storm damage");
    let listed = g.unsure_pairs(DEFAULT_LINE).expect("unsure");
    assert!(
        listed.iter().any(|p| p.a == storm || p.b == storm),
        "and listed for the person: {listed:?}"
    );
    assert!(
        !g.identity(&storm)
            .expect("identity")
            .iter()
            .any(|n| posts.contains(n)),
        "it stays two"
    );
}

/// System One for a page of pairs: reads each question's two numbers, finds the events they stand for
/// on the page, and answers as `says`, counting the pages.
fn by_page<'a>(
    pages: &'a std::cell::Cell<usize>,
    says: impl Fn(&str, &str) -> (bool, f64) + 'a,
) -> impl AsyncFn(
    &PairsPage,
) -> std::result::Result<
    std::collections::BTreeMap<String, Judgement>,
    cc_catalogue::Entry,
> + 'a {
    async move |page: &PairsPage| {
        pages.set(pages.get() + 1);
        let told = |n: &str| {
            let line = format!("[{n}] ");
            page.state
                .lines()
                .find_map(|l| l.strip_prefix(line.as_str()))
                .expect("the event is on the page")
                .to_string()
        };
        Ok(page
            .asks
            .iter()
            .map(|(name, words)| {
                let mut numbers = words.split(['[', ']']).skip(1).step_by(2);
                let (a, b) = (numbers.next().expect("a"), numbers.next().expect("b"));
                let (same, confidence) = says(&told(a), &told(b));
                (name.clone(), Judgement { same, confidence })
            })
            .collect())
    }
}

/// S427: a map's pairs are asked about a page at a time, each event told once; a page whose request
/// fails joins nothing, and its pairs are asked again.
#[tokio::test]
async fn pairs_are_asked_about_together_and_a_failed_page_waits() {
    let (_t, s) = project("events-by-page");
    let g = Graph::new(&s).expect("graph");
    let (posts, _) = tellings(&g);
    let away = async |_: &PairsPage| Err(cc_catalogue::Entry::new("test/away", "Away.", "Wait."));
    let r = g
        .join_events_by_system_one(&away, DEFAULT_LINE, PAIRS_A_PAGE)
        .await
        .expect("ran");
    assert_eq!((r.judged, r.linked.len()), (0, 0));
    let waiting = r.failures.len();
    assert!(waiting > 1);
    let pages = std::cell::Cell::new(0);
    let post = |s: &str| s.contains("postpone");
    let yes = by_page(&pages, |a, b| (post(a) && post(b), 0.95));
    let r = g
        .join_events_by_system_one(&yes, DEFAULT_LINE, PAIRS_A_PAGE)
        .await
        .expect("ran");
    assert!(r.judged > 1 && r.judged <= waiting, "{r:?}");
    assert_eq!(pages.get(), 1, "one request for them all");
    assert_eq!(g.identity(&posts[0]).expect("identity").len(), 4);
}

#[tokio::test]
async fn the_mixed_judge_asks_system_one_first_and_the_chat_model_only_when_it_is_unsure() {
    let (_t, s) = project("events-mixed");
    let g = Graph::new(&s).expect("graph");
    let (posts, cafe) = tellings(&g);
    g.add_node(NewNode::new("EVENT", "storm damage").with_evidence(ev("s2", 0, "damage")))
        .expect("storm damage");
    let chat_calls = std::cell::Cell::new(0);
    let post = |s: &str| s.contains("postpone");
    let system_one =
        async |_: &str, a: &str, b: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            Ok(if post(a) && post(b) {
                Judgement {
                    same: true,
                    confidence: 0.9,
                }
            } else if a.contains("cafe") || b.contains("cafe") {
                Judgement {
                    same: false,
                    confidence: 0.95,
                }
            } else {
                Judgement {
                    same: true,
                    confidence: 0.6,
                }
            })
        };
    let chat =
        async |_: &str, _: &str, _: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            chat_calls.set(chat_calls.get() + 1);
            Ok(Judgement {
                same: false,
                confidence: 0.9,
            })
        };
    let r = g
        .join_events_mixed(&system_one, &chat, DEFAULT_LINE, 1)
        .await
        .expect("join");
    assert_eq!(g.identity(&posts[0]).expect("identity").len(), 4, "{r:?}");
    assert!(!g.identity(&posts[0]).expect("identity").contains(&cafe));
    assert_eq!(r.by_system_one + r.by_chat, r.judged);
    assert_eq!(
        r.by_chat,
        chat_calls.get(),
        "the chat model is asked only when System One is unsure"
    );
    assert!(r.by_chat > 0 && r.by_system_one > 0);
    assert!(r.linked.iter().all(|l| {
        l.reason
            .starts_with("judged the same event by System One: ")
    }));
    let words = DecidedBy::ChatModel {
        system_one: Some(Judgement {
            same: true,
            confidence: 0.6,
        }),
    }
    .words();
    assert_eq!(
        words,
        "the chat model, after System One was unsure (same at 0.60)"
    );
    // System One fails a request, whatever the reason (S372, at the epic's review): no pair goes to
    // the chat model in its place; each fails and is asked again next time.
    let (_t2, s2) = project("events-mixed-down");
    let g2 = Graph::new(&s2).expect("graph");
    tellings(&g2);
    let down =
        async |_: &str, _: &str, _: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            Err(cc_catalogue::Entry::new(
                "models/x",
                "System One is not running.",
                "Start it.",
            ))
        };
    let r2 = g2
        .join_events_mixed(&down, &chat, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((r2.judged, r2.by_chat, r2.linked.len()), (0, 0, 0));
    assert!(!r2.failures.is_empty());
    // System One said to have stopped answering (S372): no pair is handed to the chat model in its
    // place. Each fails, nothing is judged or joined, and the pairs are asked again next time.
    let (_t3, s3) = project("events-mixed-away");
    let g3 = Graph::new(&s3).expect("graph");
    tellings(&g3);
    let away =
        async |_: &str, _: &str, _: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            Err(cc_catalogue::Entry::new(
                cc_catalogue::DECISION_AWAY,
                "The decision model has stopped answering, so it was not asked.",
                "Check that the model host is running.",
            ))
        };
    let asked = std::cell::Cell::new(0);
    let never =
        async |_: &str, _: &str, _: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            asked.set(asked.get() + 1);
            Ok(Judgement {
                same: true,
                confidence: 0.99,
            })
        };
    let r3 = g3
        .join_events_mixed(&away, &never, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(asked.get(), 0, "the chat model is not asked in its place");
    assert_eq!((r3.judged, r3.linked.len()), (0, 0));
    assert!(!r3.failures.is_empty());
}

#[test]
fn the_shape_counts_groups_and_the_overview_starts_from_the_best_connected() {
    let (_t, s) = project("shape");
    let g = Graph::new(&s).expect("graph");
    let (ada, miss, delay, late) = story(&g);
    let cafe = g
        .add_node(NewNode::new("PLACE", "The café"))
        .expect("an unlinked node");
    let a = g.add_node(NewNode::new("ORGANISATION", "Acme")).expect("a");
    let b = g.add_node(NewNode::new("ORGANISATION", "Bolt")).expect("b");
    g.add_edge(edge(
        &a,
        "CONCERNS",
        &b,
        "they trade",
        vec![ev("d3", 0, "trade")],
    ))
    .expect("a second group");

    let shape = g.shape().expect("shape");
    assert_eq!(
        (shape.nodes, shape.edges, shape.dated, shape.unlinked),
        (7, 4, 3, 1)
    );
    assert_eq!((shape.groups, shape.largest_group), (2, 4));
    assert_eq!(shape.edge_kinds[0], ("CAUSED".to_string(), 2));
    assert_eq!(shape.node_kinds[0], ("EVENT".to_string(), 3));

    // The delay has three links, so it leads; the unlinked café comes last.
    let top = g.best_connected(10).expect("overview");
    assert_eq!(top.items[0].id, delay);
    assert_eq!(top.items.last().map(|n| n.id.clone()), Some(cafe));
    assert!(!top.stopped_at_budget);
    assert!(g.best_connected(2).expect("budget").stopped_at_budget);

    // Among Ada, the missed delivery and the late launch no edge joins two of them; add the delay and
    // its three edges all show.
    assert!(
        g.edges_among(&[ada.clone(), miss.clone(), late.clone()])
            .expect("none")
            .is_empty()
    );
    assert_eq!(
        g.edges_among(&[ada, miss, delay, late])
            .expect("three")
            .len(),
        3
    );
}

// ---- S137 the graph forgets what a re-extraction replaces ----

#[test]
fn a_new_reading_takes_back_what_only_the_old_one_wrote() {
    let (_t, store) = project("retract");
    let g = Graph::new(&store).expect("graph");
    let old = g.for_part("h1:v1");
    let new = g.for_part("h1:v2");
    // The old reading: Ada, a delay, and Ada DECIDED the delay, all on doc d.
    let ada = old
        .add_node(NewNode::new("PERSON", "Ada Byron").with_evidence(ev("d", 0, "Ada Byron")))
        .expect("ada");
    let delay = old
        .add_node(NewNode::new("EVENT", "the delay").with_evidence(ev("d", 20, "the delay")))
        .expect("delay");
    old.add_edge(edge(
        &ada,
        "DECIDED",
        &delay,
        "she decided",
        vec![ev("d", 0, "Ada Byron decided")],
    ))
    .expect("edge");
    // A thing from before readings were recorded, and one another document holds up too.
    g.add_node(NewNode::new("PLACE", "the quay").with_evidence(ev("d", 40, "the quay")))
        .expect("legacy");
    g.add_node(
        NewNode::new("ORGANISATION", "Brackwater")
            .with_evidence(ev("d", 60, "Brackwater"))
            .with_evidence(ev("e", 0, "Brackwater")),
    )
    .expect("two documents");
    // The new reading writes Ada again, from the same passage.
    new.add_node(NewNode::new("PERSON", "Ada Byron").with_evidence(ev("d", 0, "Ada Byron")))
        .expect("ada again");

    let r = g
        .retract_stale("d", &["h1:v2".to_string()])
        .expect("retracted");
    let names: Vec<String> = store
        .db()
        .rows("SELECT name FROM graph_node ORDER BY name", &[])
        .expect("names")
        .iter()
        .map(|r| r.text(0).expect("name").to_string())
        .collect();
    assert!(
        names.contains(&"Ada Byron".to_string()),
        "the new reading wrote it: {names:?}"
    );
    assert!(
        !names.contains(&"the delay".to_string()),
        "only the old reading wrote it"
    );
    assert!(
        !names.contains(&"the quay".to_string()),
        "written before readings were recorded"
    );
    assert!(
        names.contains(&"Brackwater".to_string()),
        "another document holds it up"
    );
    assert_eq!((r.nodes, r.edges), (2, 1));
    assert_eq!(g.stats().expect("stats").edges, 0);

    // A document no longer there: everything its text held up goes.
    let r = g.retract_stale("d", &[]).expect("missing");
    let names: Vec<String> = store
        .db()
        .rows("SELECT name FROM graph_node ORDER BY name", &[])
        .expect("names")
        .iter()
        .map(|r| r.text(0).expect("name").to_string())
        .collect();
    assert_eq!(names, ["Brackwater"], "held up by e only now");
    assert_eq!(r.nodes, 1);
    let left: i64 = store
        .db()
        .rows("SELECT count(*) FROM evidence WHERE doc_id = 'd'", &[])
        .expect("count")[0]
        .int(0)
        .expect("n");
    assert_eq!(left, 0, "evidence nothing cites is gone");
}

// ---- S138 one thing, one identity ----

#[test]
fn a_web_address_is_never_its_owner_and_is_linked_as_its_website() {
    assert!(identity::is_web_address("lampworks.ai"));
    assert!(identity::is_web_address("www.example.org"));
    assert!(identity::is_web_address("https://gullhaven.studio/"));
    for not in ["Lampworks", "v2.5", "e.g.", "Dr. Smith", "U.S."] {
        assert!(!identity::is_web_address(not), "{not}");
    }
    let (_t, s) = project("websites");
    let g = Graph::new(&s).expect("graph");
    let org = g
        .add_node(
            NewNode::new("ORGANISATION", "Acme Ltd")
                .with_alias("acme.io")
                .with_evidence(ev("d", 0, "Acme Ltd")),
        )
        .expect("an organisation");
    let site = g
        .add_node(NewNode::new("ORGANISATION", "acme.io").with_evidence(ev("d", 20, "acme.io")))
        .expect("site");
    let r = g.link_identities().expect("linked");
    assert!(
        !g.identity(&org).expect("identity").contains(&site),
        "never the same thing, even given as another name"
    );
    assert_eq!(r.websites, 1);
    assert!(g.edge(&site, "WEBSITE_OF", &org).expect("edge").is_some());
    // A second pass adds nothing again.
    assert_eq!(g.link_identities().expect("again").websites, 0);
}

#[test]
fn a_part_of_a_body_is_never_joined_to_it_by_another_name() {
    let (_t, s) = project("parts");
    let g = Graph::new(&s).expect("graph");
    let council = g
        .add_node(NewNode::new("ORGANISATION", "SCC").with_evidence(ev("d", 0, "SCC")))
        .expect("council");
    // The source calls a programme of SCC "SCC" too.
    let programme = g
        .add_node(
            NewNode::new("ORGANISATION", "SCC Heritage Programme")
                .with_alias("SCC")
                .with_evidence(ev("d", 10, "SCC Heritage Programme")),
        )
        .expect("programme");
    // And a network linked to SCC as part of it, also called "SCC".
    let network = g
        .add_node(
            NewNode::new("ORGANISATION", "HERN")
                .with_alias("SCC")
                .with_evidence(ev("d", 40, "HERN")),
        )
        .expect("network");
    g.add_edge(edge(
        &network,
        "PART_OF",
        &council,
        "an SCC network",
        vec![ev("d", 40, "HERN")],
    ))
    .expect("part of");
    g.link_identities().expect("linked");
    let class = g.identity(&council).expect("identity");
    assert!(!class.contains(&programme), "its name holds SCC's and more");
    assert!(!class.contains(&network), "a part of it");
}

#[tokio::test(flavor = "current_thread")]
async fn system_one_s_fairly_sure_different_stands_without_the_chat_model() {
    let (_t, s) = project("events-different");
    let g = Graph::new(&s).expect("graph");
    tellings(&g);
    let chat_calls = std::cell::Cell::new(0);
    let different =
        async |_: &str, _: &str, _: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            Ok(Judgement {
                same: false,
                confidence: DIFFERENT_LINE,
            })
        };
    let chat =
        async |_: &str, _: &str, _: &str| -> std::result::Result<Judgement, cc_catalogue::Entry> {
            chat_calls.set(chat_calls.get() + 1);
            Ok(Judgement {
                same: true,
                confidence: 0.95,
            })
        };
    let r = g
        .join_events_mixed(&different, &chat, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((chat_calls.get(), r.by_chat, r.linked.len()), (0, 0, 0));
    assert_eq!(r.by_system_one, r.judged);
}

// ---- S139 what each link type may join ----

#[test]
fn a_link_joining_kinds_its_type_does_not_allow_is_refused_in_words() {
    let (_t, s) = project("ends");
    let g = Graph::new(&s).expect("graph");
    let site = g
        .add_node(NewNode::new("DOCUMENT", "acme.io").with_evidence(ev("d", 0, "acme.io")))
        .expect("site");
    let org = g
        .add_node(NewNode::new("ORGANISATION", "Acme").with_evidence(ev("d", 10, "Acme")))
        .expect("an organisation");
    let amount = g
        .add_node(NewNode::new("AMOUNT", "£5k").with_evidence(ev("d", 20, "£5k")))
        .expect("amount");
    // An amount link must point at an AMOUNT.
    let wrong = g.add_edge(edge(
        &site,
        "INVOLVES_AMOUNT",
        &org,
        "a guess",
        vec![ev("d", 0, "acme.io")],
    ));
    match wrong {
        Err(GraphError::EndsNotAllowed(k, f, t)) => {
            assert_eq!(
                (k.as_str(), f.as_str(), t.as_str()),
                ("INVOLVES_AMOUNT", "DOCUMENT", "ORGANISATION")
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        cc_catalogue::Catalogued::entry(&GraphError::EndsNotAllowed(
            "INVOLVES_AMOUNT".into(),
            "DOCUMENT".into(),
            "ORGANISATION".into()
        ))
        .message,
        "An INVOLVES_AMOUNT link from a DOCUMENT to an ORGANISATION does not fit what that link joins, so it was not saved."
    );
    g.add_edge(edge(
        &org,
        "INVOLVES_AMOUNT",
        &amount,
        "it spends it",
        vec![ev("d", 10, "Acme")],
    ))
    .expect("an amount to an AMOUNT");
    // A decision is taken by someone: a document decides nothing.
    let doc_decides = g.add_edge(edge(
        &site,
        "DECIDED",
        &amount,
        "x",
        vec![ev("d", 0, "acme.io")],
    ));
    assert!(matches!(doc_decides, Err(GraphError::EndsNotAllowed(..))));
    // An overlay type passes where its apex is named.
    let o = Ontology::base()
        .with_node_overlay("m.PRODUCT", "TASK")
        .expect("overlay");
    assert!(o.allows_ends("WEBSITE_OF", "DOCUMENT", "m.PRODUCT"));
    assert!(!o.allows_ends("WEBSITE_OF", "DOCUMENT", "AMOUNT"));
    assert!(
        o.allows_ends("CONCERNS", "AMOUNT", "DATE"),
        "a type with no rule joins anything"
    );
}

// ---- S376 causes and order in time join happenings; a date is said of what happened ----

#[test]
fn a_cause_or_an_order_in_time_joins_only_events_claims_issues_and_tasks() {
    let o = Ontology::base()
        .with_node_overlay("m.INCIDENT", "EVENT")
        .expect("overlay");
    for link in ["CAUSED", "CONTRIBUTED_TO", "PRECEDED"] {
        assert!(o.allows_ends(link, "EVENT", "EVENT"), "{link}");
        assert!(o.allows_ends(link, "ISSUE", "EVENT"), "{link}");
        assert!(o.allows_ends(link, "CLAIM", "TASK"), "{link}");
        assert!(
            o.allows_ends(link, "m.INCIDENT", "EVENT"),
            "{link}: an overlay of an event"
        );
        for other in [
            "PERSON",
            "ORGANISATION",
            "PLACE",
            "DATE",
            "AMOUNT",
            "DOCUMENT",
        ] {
            assert!(!o.allows_ends(link, other, "EVENT"), "{link} from {other}");
            assert!(!o.allows_ends(link, "EVENT", other), "{link} to {other}");
        }
    }
    assert!(o.allows_ends("ON_DATE", "EVENT", "DATE"));
    assert!(o.allows_ends("ON_DATE", "DOCUMENT", "DATE"));
    assert!(o.allows_ends("ON_DATE", "TASK", "DATE"));
    assert!(
        !o.allows_ends("ON_DATE", "PERSON", "DATE"),
        "a person is not dated"
    );
    assert!(!o.allows_ends("ON_DATE", "ORGANISATION", "DATE"));
}

// ---- S315 an overlay passes wherever the base type it refines passes ----

#[test]
fn an_overlay_passes_where_its_base_type_is_named_as_where_its_apex_is() {
    let o = Ontology::base()
        .with_node_overlay("m.PRODUCT", "TASK")
        .and_then(|o| o.with_node_overlay("m.FEE", "AMOUNT"))
        .and_then(|o| o.with_node_overlay("m.DEADLINE", "DATE"))
        .expect("overlays");
    // WEBSITE_OF names the apex OBJECT; INVOLVES_AMOUNT and ON_DATE name the plain base types.
    assert!(o.allows_ends("WEBSITE_OF", "DOCUMENT", "m.PRODUCT"));
    assert!(
        o.allows_ends("INVOLVES_AMOUNT", "EVENT", "m.FEE"),
        "an overlay refining AMOUNT is an amount"
    );
    assert!(
        o.allows_ends("ON_DATE", "EVENT", "m.DEADLINE"),
        "an overlay refining DATE is a date"
    );
    // Its base, not merely its apex: a date shares an amount's apex and is still no amount.
    assert!(!o.allows_ends("INVOLVES_AMOUNT", "EVENT", "m.DEADLINE"));
    assert!(!o.allows_ends("ON_DATE", "EVENT", "m.FEE"));
}

// ---- S138 a name the planner made up still finds what its words name ----

#[test]
fn a_long_made_up_name_finds_the_things_its_words_name() {
    let (_t, s) = project("resolve-words");
    let g = Graph::new(&s).expect("graph");
    let fail = g
        .add_node(NewNode::new("EVENT", "failure of the toughening furnace"))
        .expect("failure");
    let cases = g
        .add_node(NewNode::new("ORGANISATION", "Brackwater Cases Ltd"))
        .expect("cases");
    g.add_node(NewNode::new("PLACE", "the furnace room"))
        .expect("room");
    let found: Vec<NodeId> = g
        .resolve("display cases furnace failure Brackwater Cases", 10)
        .expect("resolved")
        .items
        .into_iter()
        .map(|n| n.id)
        .collect();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.contains(&fail) && found.contains(&cases));
    // One shared word is not enough for a name of several.
    assert!(
        g.resolve("furnace inspection report", 10)
            .expect("r")
            .items
            .is_empty()
    );
    // A whole name still wins over words.
    let exact = g.resolve("Brackwater Cases Ltd", 10).expect("exact").items;
    assert_eq!(exact.len(), 1);
}

// ---- S174 a document left out of the evidence leaves the graph too ----

#[test]
fn a_document_left_out_takes_its_evidence_and_what_only_it_held_up_out_of_the_graph() {
    let (_t, store) = project("left-out");
    let g = Graph::new(&store).expect("graph");
    let (ada, miss, delay, late) = story(&g);
    // Ada is also named in the draft, d1, and nowhere else; the delay is named in d2 as well.
    g.add_node(NewNode::new("PERSON", "Ada Byron").with_evidence(ev("d1", 0, "Ada Byron")))
        .expect("ada named");
    g.add_node(NewNode::new("EVENT", "The delay").with_evidence(ev("d2", 20, "The delay")))
        .expect("delay named");
    // A link the rules made holds without evidence.
    g.add_edge(NewEdge {
        deterministic: true,
        evidence: vec![],
        ..edge(&miss, "PRECEDED", &delay, "dated earlier", vec![])
    })
    .expect("preceded");
    let before = g.stats().expect("stats");

    let r = g.retract_document("d1").expect("retracted");
    // d1 held the DECIDED and CAUSED links alone, and Ada's name: both links go, and Ada, left with
    // nothing. The missed delivery keeps the link the rules made; the delay its d2 evidence and link.
    assert_eq!(r.edges, 2, "{r:?}");
    assert_eq!(r.nodes, 1);
    assert_eq!(r.evidence_links, 3);
    assert!(
        g.node(&ada).expect("read").is_none(),
        "Ada had nothing left"
    );
    for kept in [&miss, &delay, &late] {
        assert!(
            g.node(kept).expect("read").is_some(),
            "{kept:?} is still held up"
        );
    }
    let after = g.stats().expect("stats");
    assert_eq!(after.nodes, before.nodes - 1);
    assert_eq!(after.edges, before.edges - 2);
    assert_eq!(
        store
            .db()
            .rows("SELECT 1 FROM evidence WHERE doc_id = 'd1'", &[])
            .expect("rows")
            .len(),
        0,
        "none of d1's evidence is left"
    );
    // Taken out twice, nothing more changes.
    assert_eq!(g.retract_document("d1").expect("again").edges, 0);
}

// ---- S171 the things a question names, in a project drawn on ----

#[test]
fn the_things_a_text_names_are_found_by_their_names_and_other_names_as_whole_words() {
    let (_t, store) = project("named-in");
    let g = Graph::new(&store).expect("graph");
    let (ada, _miss, delay, _late) = story(&g);
    g.add_node(NewNode::new("PERSON", "Ada Byron").with_alias("Countess of Lovelace"))
        .expect("alias");
    let found = g
        .named_in("Who told the Countess of Lovelace about the delay?", 5)
        .expect("named");
    assert_eq!(
        found.iter().map(|n| &n.id).collect::<Vec<_>>(),
        [&ada, &delay],
        "longest names first"
    );
    // "The delay" is four letters or more as a whole; parts of words never match.
    assert!(g.named_in("Delayed launches", 5).expect("named").is_empty());
    assert_eq!(g.named_in("the delay", 1).expect("named").len(), 1);
}

// ---- S378 the links a question's words find, by the names of their ends and their first quote ----

#[test]
fn links_are_found_by_the_words_of_their_ends_and_quote_those_carrying_most_first() {
    let (_t, store) = project("links-carrying");
    let g = Graph::new(&store).expect("graph");
    let (ada, miss, delay, late) = story(&g);
    let words = |ws: &[&str]| ws.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    // "parts late" is the quote of the missed delivery's cause: "parts" and "late" both, where the
    // delay's own cause of the late launch carries only "late" in its end's name.
    let found = g
        .links_carrying(&words(&["parts", "late"]), 5)
        .expect("found");
    assert_eq!(
        found
            .iter()
            .map(|l| (&l.from.id, l.kind.as_str(), &l.to.id))
            .collect::<Vec<_>>(),
        [(&miss, "CAUSED", &delay), (&delay, "CAUSED", &late)]
    );
    assert_eq!(found[0].quote.as_deref(), Some("parts late"));
    // Matched in lower case anywhere, by the start of a word as much as by a whole one.
    assert_eq!(
        g.links_carrying(&words(&["SIGNE"]), 5).expect("found")[0]
            .from
            .id,
        ada
    );
    assert_eq!(
        g.links_carrying(&words(&["parts", "late"]), 1)
            .expect("found")
            .len(),
        1
    );
    assert!(
        g.links_carrying(&words(&["nowhere"]), 5)
            .expect("found")
            .is_empty()
    );
    assert!(g.links_carrying(&[], 5).expect("found").is_empty());
    // S388: lower case holds outside ASCII, where SQLite's own lower() folds only A to Z.
    let oko = g
        .add_node(NewNode::new("EVENT", "Ökologie Verband"))
        .expect("oko");
    let tokyo = g
        .add_node(NewNode::new("EVENT", "東京電力"))
        .expect("tokyo");
    g.add_edge(NewEdge {
        deterministic: true,
        ..edge(&oko, "CAUSED", &tokyo, "Ökologie", Vec::new())
    })
    .expect("oko edge");
    for word in ["ökologie", "ÖKOLOGIE", "東京"] {
        let found = g.links_carrying(&words(&[word]), 5).expect("found");
        assert_eq!(
            found
                .iter()
                .map(|l| (&l.from.id, &l.to.id))
                .collect::<Vec<_>>(),
            [(&oko, &tokyo)],
            "{word}"
        );
    }
    // One thing under two names is no link a question finds.
    let byron = g
        .add_node(NewNode::new("PERSON", "Lady Byron"))
        .expect("byron");
    g.add_edge(NewEdge {
        deterministic: true,
        evidence: Vec::new(),
        ..edge(&ada, "SAME_AS", &byron, "the same person", Vec::new())
    })
    .expect("same as");
    assert!(
        g.links_carrying(&words(&["lady"]), 5)
            .expect("found")
            .iter()
            .all(|l| l.kind != "SAME_AS")
    );
}

#[test]
fn a_reason_is_shown_without_the_model_that_classified_its_link() {
    let made = Reason::new(format!(
        "Stated in the passage quoted, as the source's own assertion{CLASSIFIED_BY}DECIDED by a model."
    ))
    .expect("reason");
    assert_eq!(
        made.shown(),
        "Stated in the passage quoted, as the source's own assertion"
    );
    let given = Reason::new("she signed the memo").expect("reason");
    assert_eq!(given.shown(), "she signed the memo");
}

// ---- S102 the names a text carries, however short ----

#[test]
fn a_text_carries_a_things_name_however_short_and_its_id_with_it() {
    let (_t, store) = project("carried-by");
    let g = Graph::new(&store).expect("graph");
    let (ada, ..) = story(&g);
    let short = g
        .add_node(NewNode::new("PERSON", "Ox"))
        .expect("a short name");
    // A name under four letters is no name a question is read for, and is one a text carries.
    assert!(g.named_in("start from ox", 5).expect("named").is_empty());
    assert_eq!(
        g.carried_by("- resolve(name: {ox})", 5)
            .expect("carried")
            .iter()
            .map(|n| &n.id)
            .collect::<Vec<_>>(),
        [&short]
    );
    // An id is its type and its name, so a text that carries an id carries the name.
    let carried = g
        .carried_by(&format!("- neighbourhood(node: {})", ada.as_str()), 5)
        .expect("carried");
    assert_eq!(carried.iter().map(|n| &n.id).collect::<Vec<_>>(), [&ada]);
    // Whole words only, and nothing where no name is.
    assert!(
        g.carried_by("- resolve(name: {oxen})", 5)
            .expect("carried")
            .is_empty()
    );
}

// ---- S142 a join is judged again when the joining rule changes ----

type Answer = std::result::Result<Judgement, cc_catalogue::Entry>;

fn same(confidence: f64) -> Judgement {
    Judgement {
        same: true,
        confidence,
    }
}

fn different(confidence: f64) -> Judgement {
    Judgement {
        same: false,
        confidence,
    }
}

/// Events one person decided, so that every pair of them is put to the judge.
fn decided_events(g: &Graph<'_>, names: &[&str]) -> Vec<NodeId> {
    let helen = g
        .add_node(NewNode::new("PERSON", "Helen Okafor"))
        .expect("helen");
    names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let id = g
                .add_node(NewNode::new("EVENT", *name).with_evidence(ev(&format!("d{i}"), 0, name)))
                .expect("event");
            g.add_edge(edge(
                &helen,
                "DECIDED",
                &id,
                "she decided",
                vec![ev(&format!("d{i}"), 60, "decided")],
            ))
            .expect("decided");
            id
        })
        .collect()
}

/// The version of the rule and whether the judging holds the link, as kept with a pair.
fn kept(s: &ProjectStore, a: &NodeId, b: &NodeId) -> Option<(Option<String>, bool)> {
    let (x, y) = if a.as_str() <= b.as_str() {
        (a, b)
    } else {
        (b, a)
    };
    s.db()
        .rows(
            "SELECT rule, joined FROM graph_identity_judged WHERE a = ? AND b = ?",
            &[x.as_str().into(), y.as_str().into()],
        )
        .expect("rows")
        .first()
        .map(|r| {
            (
                r.opt_text(0).expect("rule").map(str::to_string),
                r.int(1).expect("joined") == 1,
            )
        })
}

/// S142, S396: the rule is kept by judge. System One's part changes with its model and the question;
/// the chat model's with its instructions; the line a "same" needs is in neither.
#[test]
fn the_rule_s_version_is_kept_by_judge_and_holds_no_line() {
    let rule = joining_rule("decider:4b", "Answer in JSON.");
    assert_eq!(rule, joining_rule("decider:4b", "Answer in JSON."));
    assert!(
        rule.system_one
            .starts_with("System One decider:4b, question "),
        "{rule:?}"
    );
    assert!(
        rule.chat.starts_with("chat instructions ")
            && rule
                .chat
                .ends_with(&format!(", different at {DIFFERENT_LINE}")),
        "{rule:?}"
    );
    let model = joining_rule("decider:8b", "Answer in JSON.");
    assert_ne!(rule.system_one, model.system_one);
    assert_eq!(rule.chat, model.chat);
    let instructions = joining_rule("decider:4b", "Answer in JSON, briefly.");
    assert_eq!(rule.system_one, instructions.system_one);
    assert_ne!(rule.chat, instructions.chat);
}

#[tokio::test(flavor = "current_thread")]
async fn a_new_rule_judges_every_pair_again_undoes_a_join_and_makes_others() {
    let (_t, s) = project("rule-change");
    let g = Graph::new(&s).expect("graph");
    let e = decided_events(
        &g,
        &[
            "postponement of the opening of the exhibition",
            "postponement of the exhibition",
            "postponed opening to 16 May",
            "reopening of the harbour cafe put back",
        ],
    );
    let (first, second, third, cafe) = (&e[0], &e[1], &e[2], &e[3]);
    // The older rule joins the café's reopening to the postponed opening, wrongly, and nothing else.
    let older = async |_: &str, a: &str, b: &str| -> Answer {
        let both =
            |x: &str, y: &str| (a.contains(x) && b.contains(y)) || (a.contains(y) && b.contains(x));
        Ok(if both("16 May", "cafe") {
            same(0.9)
        } else {
            different(0.9)
        })
    };
    let v1 = g.under_rule("the older rule");
    let r1 = v1
        .join_events(&older, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(
        (
            r1.judged,
            r1.linked.len(),
            r1.judged_again,
            r1.undone,
            r1.made
        ),
        (6, 1, 0, 0, 0),
        "{r1:?}"
    );
    assert!(g.identity(third).expect("identity").contains(cafe));
    // Each pair keeps the version that judged it, joined or kept apart.
    assert_eq!(
        kept(&s, third, cafe),
        Some((Some("the older rule".into()), true))
    );
    assert_eq!(
        kept(&s, first, second),
        Some((Some("the older rule".into()), false))
    );
    // Under the same rule nothing is asked again.
    let again = v1
        .join_events(&older, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("again");
    assert_eq!((again.judged, again.judged_again), (0, 0));

    // The newer rule: the postponements are one event, and the café's reopening is another.
    let asked = std::cell::RefCell::new(Vec::new());
    let newer = async |_: &str, a: &str, b: &str| -> Answer {
        asked.borrow_mut().push((a.to_string(), b.to_string()));
        Ok(if a.contains("postpone") && b.contains("postpone") {
            same(0.95)
        } else {
            different(0.9)
        })
    };
    let v2 = g.under_rule("the newer rule");
    let r2 = v2
        .join_events(&newer, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    // The wrong join is judged first, each side as it stands without it, and taken out.
    let (a, b) = asked.borrow()[0].clone();
    assert!(
        a.starts_with("\"postponed opening to 16 May\"")
            && b.starts_with("\"reopening of the harbour cafe"),
        "{a} / {b}"
    );
    assert_eq!(
        (
            r2.judged,
            r2.judged_again,
            r2.undone,
            r2.made,
            r2.linked.len()
        ),
        // The first two are joined while the wrong join waits for its answer; then what stands for
        // them is asked against each of the two that came apart: four questions for the six pairs.
        (4, 4, 1, 2, 2),
        "{r2:?}"
    );
    let class = g.identity(first).expect("identity");
    assert_eq!(class, {
        let mut c = vec![first.clone(), second.clone(), third.clone()];
        c.sort();
        c
    });
    assert_eq!(g.identity(cafe).expect("identity"), vec![cafe.clone()]);
    assert_eq!(
        kept(&s, third, cafe),
        Some((Some("the newer rule".into()), false))
    );
    assert_eq!(
        kept(&s, first, second),
        Some((Some("the newer rule".into()), true))
    );
    // Taken out by the rule, not by the person: nothing was undone by hand, so a later rule may join it.
    assert!(
        s.db()
            .rows("SELECT 1 FROM graph_identity_undone", &[])
            .expect("rows")
            .is_empty()
    );
    let before = asked.borrow().len();
    let r3 = v2
        .join_events(&newer, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("again");
    assert_eq!((r3.judged, asked.borrow().len()), (0, before));
}

#[tokio::test(flavor = "current_thread")]
async fn a_right_join_chained_to_a_wrong_one_is_asked_on_its_own_and_stands() {
    let (_t, s) = project("rule-change-chain");
    let g = Graph::new(&s).expect("graph");
    let e = decided_events(
        &g,
        &[
            "reopening of the harbour cafe put back",
            "postponed opening to 16 May",
            "postponement of the exhibition",
        ],
    );
    let (cafe, may, exhibition) = (&e[0], &e[1], &e[2]);
    // The older rule joins the postponed opening to the café's reopening, wrongly, and to the
    // exhibition's postponement, rightly: two joins in one identity.
    let older = async |_: &str, a: &str, b: &str| -> Answer {
        let named = |x: &str| x.starts_with("\"postponed opening to 16 May\"");
        Ok(if named(a) || named(b) {
            same(0.9)
        } else {
            different(0.9)
        })
    };
    let r1 = g
        .under_rule("the older rule")
        .join_events(&older, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(r1.linked.len(), 2, "{r1:?}");
    assert_eq!(g.identity(may).expect("identity").len(), 3);

    // The newer rule reads the name each description starts with: two postponements are one event.
    let asked = std::cell::RefCell::new(Vec::new());
    let newer = async |_: &str, a: &str, b: &str| -> Answer {
        asked.borrow_mut().push((a.to_string(), b.to_string()));
        let postponed = |x: &str| x.starts_with("\"postpone");
        Ok(if postponed(a) && postponed(b) {
            same(0.95)
        } else {
            different(0.9)
        })
    };
    let v2 = g.under_rule("the newer rule");
    let r2 = v2
        .join_events(&newer, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    // Each join is asked of its own two events: the café is in neither side of the right one.
    let on_their_own = |x: &str, y: &str| {
        asked.borrow().iter().any(|(a, b)| {
            (a.starts_with(x) && b.starts_with(y)) || (a.starts_with(y) && b.starts_with(x))
        })
    };
    assert!(
        on_their_own(
            "\"postponed opening to 16 May\"",
            "\"postponement of the exhibition\""
        ),
        "{:?}",
        asked.borrow()
    );
    assert!(
        on_their_own(
            "\"postponed opening to 16 May\"",
            "\"reopening of the harbour cafe"
        ),
        "{:?}",
        asked.borrow()
    );
    assert_eq!(
        (r2.judged, r2.judged_again, r2.undone, r2.made),
        (2, 2, 1, 0),
        "{r2:?}"
    );
    assert_eq!(g.identity(may).expect("identity"), {
        let mut c = vec![may.clone(), exhibition.clone()];
        c.sort();
        c
    });
    assert_eq!(g.identity(cafe).expect("identity"), vec![cafe.clone()]);
    assert_eq!(
        kept(&s, may, exhibition),
        Some((Some("the newer rule".into()), true))
    );
    assert_eq!(
        kept(&s, cafe, may),
        Some((Some("the newer rule".into()), false))
    );
    let again = v2
        .join_events(&newer, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("again");
    assert_eq!(again.judged, 0, "{again:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_join_the_new_rule_parts_is_not_asked_again_under_what_stands_for_its_side() {
    let (_t, s) = project("rule-change-side");
    let g = Graph::new(&s).expect("graph");
    let e = decided_events(
        &g,
        &[
            "depot flood",
            "flooding of the depot",
            "great flood at the depot in March",
        ],
    );
    let (flood, flooding, great) = (&e[0], &e[1], &e[2]);
    // The older rule joins the first two; the person joins the third to the first by hand.
    let older = async |_: &str, a: &str, b: &str| -> Answer {
        Ok(if a.contains("great") || b.contains("great") {
            different(0.9)
        } else {
            same(0.9)
        })
    };
    let r1 = g
        .under_rule("the older rule")
        .join_events(&older, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((r1.judged, r1.linked.len()), (3, 1), "{r1:?}");
    g.add_edge(edge(
        flood,
        "SAME_AS",
        great,
        "the person joined them",
        vec![ev("d0", 0, "depot flood")],
    ))
    .expect("joined by hand");

    // The join is asked of what stands for each side, the fuller name on the first's, and parted.
    let asked = std::cell::RefCell::new(Vec::new());
    let newer = async |_: &str, a: &str, b: &str| -> Answer {
        asked.borrow_mut().push((a.to_string(), b.to_string()));
        Ok(different(0.9))
    };
    let r2 = g
        .under_rule("the newer rule")
        .join_events(&newer, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    // Asked once: the same two sides are not put forward again as a new pair in the next pass.
    assert_eq!(asked.borrow().len(), 1, "{:?}", asked.borrow());
    let (a, b) = asked.borrow()[0].clone();
    assert!(
        a.starts_with("\"great flood at the depot in March\"")
            && b.starts_with("\"flooding of the depot\""),
        "{a} / {b}"
    );
    assert_eq!(
        (r2.judged, r2.judged_again, r2.undone, r2.made),
        (1, 1, 1, 0),
        "{r2:?}"
    );
    assert_eq!(
        kept(&s, flood, flooding),
        Some((Some("the newer rule".into()), false))
    );
    assert_eq!(
        kept(&s, great, flooding),
        Some((Some("the newer rule".into()), false))
    );
    assert_eq!(
        g.identity(flooding).expect("identity"),
        vec![flooding.clone()]
    );
    assert!(
        g.identity(flood).expect("identity").contains(great),
        "the join by hand stands"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_map_judges_200_pairs_again_and_the_rest_at_the_next() {
    let (_t, s) = project("rule-change-many");
    let g = Graph::new(&s).expect("graph");
    // 21 events one person decided: 210 pairs, ten more than one map judges.
    let names: Vec<String> = (0..21).map(|i| format!("site visit number {i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    decided_events(&g, &names);
    let no = async |_: &str, _: &str, _: &str| -> Answer { Ok(different(0.9)) };
    for rule in ["the older rule", "the newer rule"] {
        let v = g.under_rule(rule);
        let first = v
            .join_events(&no, DEFAULT_LINE, DEFAULT_PAIR_CAP)
            .await
            .expect("join");
        assert_eq!(
            (first.judged, first.stopped_at_cap),
            (MAX_JUDGED_PER_RUN, true),
            "{rule}"
        );
        let next = v
            .join_events(&no, DEFAULT_LINE, DEFAULT_PAIR_CAP)
            .await
            .expect("join");
        assert_eq!((next.judged, next.stopped_at_cap), (10, false), "{rule}");
        // Under the newer rule every one of them was judged before.
        let again = if rule == "the newer rule" {
            (200, 10)
        } else {
            (0, 0)
        };
        assert_eq!((first.judged_again, next.judged_again), again, "{rule}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn what_the_person_decided_by_hand_is_never_judged_again() {
    let (_t, s) = project("rule-change-by-hand");
    let g = Graph::new(&s).expect("graph");
    // Three pairs with nothing in common across them: only each pair's own two are put to the judge.
    let add = |name: &str, doc: &str| {
        g.add_node(NewNode::new("EVENT", name).with_evidence(ev(doc, 0, name)))
            .expect("event")
    };
    let (board, board2) = (
        add("board meeting in March", "b0"),
        add("March board meeting", "b1"),
    );
    let (visit, visit2) = (
        add("audit site visit", "v0"),
        add("site visit for the audit", "v1"),
    );
    let (flood, flood2) = (add("flood at the depot", "f0"), add("depot flood", "f1"));
    let older = async |_: &str, a: &str, _: &str| -> Answer {
        Ok(if a.contains("board") {
            same(0.95)
        } else {
            different(0.9)
        })
    };
    let r1 = g
        .under_rule("the older rule")
        .join_events(&older, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((r1.judged, r1.linked.len()), (3, 1), "{r1:?}");
    // The person parts the two the rule joined, and joins two it kept apart.
    assert!(
        g.undo_same_as(&board, &board2, "two different meetings")
            .expect("undone")
    );
    g.add_edge(edge(
        &visit,
        "SAME_AS",
        &visit2,
        "the person joined them",
        vec![ev("v0", 0, "audit site visit")],
    ))
    .expect("joined by hand");

    // A newer rule that would join everything is asked only about the pair nobody decided.
    let asked = std::cell::RefCell::new(Vec::new());
    let newer = async |_: &str, a: &str, _: &str| -> Answer {
        asked.borrow_mut().push(a.to_string());
        Ok(same(0.95))
    };
    let r2 = g
        .under_rule("the newer rule")
        .join_events(&newer, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(asked.borrow().len(), 1, "{:?}", asked.borrow());
    assert!(asked.borrow()[0].contains("depot"), "{:?}", asked.borrow());
    assert_eq!(
        (r2.judged, r2.judged_again, r2.undone, r2.made),
        (1, 1, 0, 1),
        "{r2:?}"
    );
    assert!(g.identity(&flood).expect("identity").contains(&flood2));
    assert!(
        !g.identity(&board).expect("identity").contains(&board2),
        "a separation by hand stands"
    );
    // A rule that would part everything leaves the join made by hand, and judges again the one it made.
    let asked_parting = std::cell::RefCell::new(Vec::new());
    let parting = async |_: &str, a: &str, _: &str| -> Answer {
        asked_parting.borrow_mut().push(a.to_string());
        Ok(different(0.95))
    };
    let r3 = g
        .under_rule("a rule that parts")
        .join_events(&parting, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(
        asked_parting.borrow().len(),
        1,
        "{:?}",
        asked_parting.borrow()
    );
    assert_eq!((r3.judged_again, r3.undone, r3.made), (1, 1, 0), "{r3:?}");
    assert!(!g.identity(&flood).expect("identity").contains(&flood2));
    assert!(
        g.identity(&visit).expect("identity").contains(&visit2),
        "a join by hand stands"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_join_stands_until_the_new_rule_answers_and_an_unsure_answer_undoes_and_lists_it() {
    let (_t, s) = project("rule-change-waits");
    let g = Graph::new(&s).expect("graph");
    let e = decided_events(&g, &["depot flood", "flood at the depot"]);
    let yes = async |_: &str, _: &str, _: &str| -> Answer { Ok(same(0.95)) };
    g.under_rule("the older rule")
        .join_events(&yes, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert!(g.identity(&e[0]).expect("identity").contains(&e[1]));
    // The judge cannot answer: the join stands, and the pair is asked again next time.
    let down = async |_: &str, _: &str, _: &str| -> Answer {
        Err(cc_catalogue::Entry::new(
            "models/x",
            "The model could not be reached.",
            "Try again.",
        ))
    };
    let v2 = g.under_rule("the newer rule");
    let r = v2
        .join_events(&down, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((r.failures.len(), r.judged_again, r.undone), (1, 0, 0));
    assert!(g.identity(&e[0]).expect("identity").contains(&e[1]));
    assert_eq!(
        kept(&s, &e[0], &e[1]),
        Some((Some("the older rule".into()), true))
    );
    // Still the same under the newer rule: the join stands, and its reason is the newer judgement.
    let surer = async |_: &str, _: &str, _: &str| -> Answer { Ok(same(0.99)) };
    let r = v2
        .join_events(&surer, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(
        (r.judged_again, r.undone, r.made, r.linked.len()),
        (1, 0, 0, 0),
        "{r:?}"
    );
    let link = g
        .edge(&e[0], "SAME_AS", &e[1])
        .expect("edge")
        .or(g.edge(&e[1], "SAME_AS", &e[0]).expect("edge"))
        .expect("the join stands");
    assert!(
        link.reason.as_str().contains("(confidence 0.99; "),
        "{}",
        link.reason.as_str()
    );
    assert_eq!(link.evidence_ids.len(), 2, "its sources are kept");
    // Not sure enough under a third rule: the join is taken out and the pair listed for the person.
    let unsure = async |_: &str, _: &str, _: &str| -> Answer { Ok(same(0.6)) };
    let r = g
        .under_rule("a third rule")
        .join_events(&unsure, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(
        (r.judged_again, r.undone, r.unsure.len()),
        (1, 1, 1),
        "{r:?}"
    );
    assert!(!g.identity(&e[0]).expect("identity").contains(&e[1]));
}

#[tokio::test(flavor = "current_thread")]
async fn a_pair_judged_before_versions_were_kept_is_judged_again() {
    let (_t, s) = project("rule-change-before");
    // The file as it was before versions were kept: every migration before the sixth, which keeps
    // them.
    let (owner, steps) = MIGRATIONS;
    s.migrate((owner, &steps[..5])).expect("the older schema");
    let old = Graph {
        store: &s,
        ontology: Ontology::base(),
        part: None,
        rule: None,
    };
    let e = decided_events(
        &old,
        &["depot flood", "flood at the depot", "flooded depot"],
    );
    // One join the judging made, known by its reason, and one made another way.
    old.add_edge(edge(
        &e[0],
        "SAME_AS",
        &e[1],
        "judged the same event by System One: \"depot flood\" and \"flood at the depot\" (confidence 0.90; 100% of the shorter name's words in common)",
        vec![ev("d0", 0, "depot flood")],
    ))
    .expect("judged join");
    old.add_edge(edge(
        &e[1],
        "SAME_AS",
        &e[2],
        "the source calls flood at the depot \"flooded depot\" too",
        vec![ev("d1", 0, "flood at the depot")],
    ))
    .expect("another join");
    for (a, b) in [(&e[0], &e[1]), (&e[1], &e[2])] {
        let (x, y) = if a.as_str() <= b.as_str() {
            (a, b)
        } else {
            (b, a)
        };
        s.db()
            .exec(
                "INSERT INTO graph_identity_judged (a, b, same, confidence, judged_by) VALUES (?, ?, 1, 0.9, 'System One')",
                &[x.as_str().into(), y.as_str().into()],
            )
            .expect("judged");
    }
    let g = Graph::new(&s).expect("the graph, with versions kept");
    assert_eq!(kept(&s, &e[0], &e[1]), Some((None, true)));
    assert_eq!(kept(&s, &e[1], &e[2]), Some((None, false)));
    let asked = std::cell::Cell::new(0);
    let no = async |_: &str, _: &str, _: &str| -> Answer {
        asked.set(asked.get() + 1);
        Ok(different(0.9))
    };
    let r = g
        .under_rule(joining_rule("decider:4b", "Answer in JSON."))
        .join_events(&no, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((r.judged_again, r.undone, r.made), (1, 1, 0), "{r:?}");
    assert_eq!(
        g.identity(&e[1]).expect("identity"),
        {
            let mut c = vec![e[1].clone(), e[2].clone()];
            c.sort();
            c
        },
        "the join the judging did not make stands"
    );
    assert_eq!(asked.get(), 1, "only the join the judging made");
}

// ---- S374 a join made by judgement outlives the next map ----

/// Two documents that each tell one event, read under a part of their own, and the two events
/// joined by a judgement: the ids of the two events.
async fn two_readings_joined(g: &Graph<'_>) -> (NodeId, NodeId) {
    let mut events = Vec::new();
    for (i, name) in [
        "postponement of the opening of the exhibition",
        "postponement of the exhibition",
    ]
    .iter()
    .enumerate()
    {
        let doc = format!("d{i}");
        let reading = g.for_part(format!("p{i}:v1"));
        let helen = reading
            .add_node(NewNode::new("PERSON", "Helen Okafor").with_evidence(ev(
                &doc,
                100,
                "Helen Okafor",
            )))
            .expect("helen");
        let event = reading
            .add_node(NewNode::new("EVENT", *name).with_evidence(ev(&doc, 0, name)))
            .expect("event");
        reading
            .add_edge(edge(
                &helen,
                "DECIDED",
                &event,
                "she decided",
                vec![ev(&doc, 60, "decided")],
            ))
            .expect("decided");
        events.push(event);
    }
    let judge = async |_: &str, _: &str, _: &str| -> Answer { Ok(same(0.9)) };
    let joined = g
        .under_rule("the rule")
        .join_events(&judge, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(joined.linked.len(), 1, "the two tellings are joined");
    (events[0].clone(), events[1].clone())
}

fn joins(s: &ProjectStore) -> i64 {
    s.db()
        .rows(
            "SELECT count(*) FROM graph_edge WHERE type = 'SAME_AS'",
            &[],
        )
        .expect("rows")[0]
        .int(0)
        .expect("count")
}

#[tokio::test(flavor = "current_thread")]
async fn a_map_of_an_unchanged_folder_takes_back_no_join() {
    let (_t, s) = project("join-outlives");
    let g = Graph::new(&s).expect("graph");
    let (a, b) = two_readings_joined(&g).await;
    // The next map reads nothing again: every part of both documents is current.
    for i in 0..2 {
        let r = g
            .retract_stale(&format!("d{i}"), &[format!("p{i}:v1")])
            .expect("retract");
        assert_eq!(
            (r.nodes, r.edges, r.evidence_links),
            (0, 0, 0),
            "nothing changed in d{i}"
        );
    }
    assert_eq!(joins(&s), 1, "the join stands");
    assert_eq!(kept(&s, &a, &b), Some((Some("the rule".to_string()), true)));
    // And it is not put to the judge again.
    let again = g
        .under_rule("the rule")
        .event_pairs(DEFAULT_PAIR_CAP)
        .expect("pairs");
    assert!(again.is_empty(), "{again:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_join_whose_document_changed_is_judged_again_and_one_left_with_no_quote_goes() {
    let (_t, s) = project("join-changed");
    let g = Graph::new(&s).expect("graph");
    let (a, b) = two_readings_joined(&g).await;
    // A new reading of one document tells its event in other words.
    let reread = |i: usize, name: &str| {
        let doc = format!("d{i}");
        let reading = g.for_part(format!("p{i}:v2"));
        let helen = reading
            .add_node(NewNode::new("PERSON", "Helen Okafor").with_evidence(ev(
                &doc,
                100,
                "Helen Okafor",
            )))
            .expect("helen");
        let event = reading
            .add_node(NewNode::new("EVENT", name).with_evidence(ev(&doc, 7, "put back, she said")))
            .expect("event");
        reading
            .add_edge(edge(
                &helen,
                "DECIDED",
                &event,
                "she decided",
                vec![ev(&doc, 60, "decided")],
            ))
            .expect("decided");
        g.retract_stale(&doc, &[format!("p{i}:v2")])
            .expect("retract")
    };
    let r = reread(0, "postponement of the opening of the exhibition");
    assert_eq!((r.nodes, r.edges), (0, 0), "the event and its join stand");
    assert_eq!(joins(&s), 1);
    // The join lost the quote it rested on there: it is judged again, and stands until then.
    assert_eq!(kept(&s, &a, &b), Some((None, true)));
    let pairs = g
        .under_rule("the rule")
        .event_pairs(DEFAULT_PAIR_CAP)
        .expect("pairs");
    assert_eq!(pairs.len(), 1);
    assert!(pairs[0].joined, "put forward as a join to judge again");

    // The other document changes too: the join has no quote left, and goes.
    let r = reread(1, "postponement of the exhibition");
    assert_eq!((r.nodes, r.edges), (0, 1), "only the join goes");
    assert_eq!(joins(&s), 0);
    assert_eq!(kept(&s, &a, &b), None, "its judgement is forgotten");
    // So the pair is put to the judge afresh, not left parted for good.
    let pairs = g
        .under_rule("the rule")
        .event_pairs(DEFAULT_PAIR_CAP)
        .expect("pairs");
    assert_eq!(pairs.len(), 1);
    assert!(!pairs[0].joined);
}

#[tokio::test(flavor = "current_thread")]
async fn a_join_goes_with_a_document_that_left_and_its_judgement_with_it() {
    let (_t, s) = project("join-left");
    let g = Graph::new(&s).expect("graph");
    let (a, b) = two_readings_joined(&g).await;
    let r = g.retract_stale("d1", &[]).expect("missing");
    assert_eq!(r.nodes, 1, "the event only that document told");
    assert_eq!(joins(&s), 0);
    assert_eq!(kept(&s, &a, &b), None);
}

/// A join lost before the fix left its judgement behind with no link: the next joining puts the
/// pair to the judge again instead of leaving it parted for good.
#[tokio::test(flavor = "current_thread")]
async fn a_join_lost_before_is_put_to_the_judge_again() {
    let (_t, s) = project("join-lost-before");
    let g = Graph::new(&s).expect("graph");
    let (a, b) = two_readings_joined(&g).await;
    // As the older code left it: the link taken back, the judgement still saying it holds one.
    s.db()
        .exec("DELETE FROM graph_edge WHERE type = 'SAME_AS'", &[])
        .expect("lost");
    assert_eq!(kept(&s, &a, &b), Some((Some("the rule".to_string()), true)));
    let judge = async |_: &str, _: &str, _: &str| -> Answer { Ok(same(0.9)) };
    let again = g
        .under_rule("the rule")
        .join_events(&judge, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(again.linked.len(), 1, "joined again");
    assert_eq!(joins(&s), 1);
}

/// Story S366, criterion 5: two events that share an actor are a pair worth asking about, and are
/// never joined for that. Only a sure "the same" joins them: a "different", an unsure "same" and no
/// answer each leave them two events.
#[tokio::test]
async fn two_events_sharing_an_actor_are_not_joined() {
    let (_t, s) = project("events-shared-actor");
    let g = Graph::new(&s).expect("graph");
    let ada = g
        .add_node(NewNode::new("PERSON", "Ada Finch"))
        .expect("ada");
    let mut events = Vec::new();
    for (name, doc, quote) in [
        ("Kiln relining", "d1", "Ada Finch ran the kiln relining"),
        ("Spring opening", "d2", "Ada Finch opened the spring season"),
    ] {
        let e = g
            .add_node(NewNode::new("EVENT", name).with_evidence(ev(doc, 0, quote)))
            .expect("event");
        g.add_edge(NewEdge {
            from: ada.clone(),
            kind: "PARTICIPATED_IN".into(),
            to: e.clone(),
            reason: Reason::new("the source says so").expect("reason"),
            deterministic: false,
            evidence: vec![ev(doc, 0, quote)],
        })
        .expect("took part");
        events.push(e);
    }
    let pairs = g.event_pairs(10).expect("pairs");
    assert_eq!(pairs.len(), 1, "the shared actor makes them a candidate");
    assert!(pairs[0].signals.contains("1 linked thing(s) in common"));
    type Said = std::result::Result<Judgement, cc_catalogue::Entry>;
    let different = async |_: &str, _: &str, _: &str| -> Said {
        Ok(Judgement {
            same: false,
            confidence: 0.9,
        })
    };
    let unsure = async |_: &str, _: &str, _: &str| -> Said {
        Ok(Judgement {
            same: true,
            confidence: DEFAULT_LINE - 0.01,
        })
    };
    let silent = async |_: &str, _: &str, _: &str| -> Said {
        Err(cc_catalogue::Entry::new(
            "models/x",
            "The model could not be reached.",
            "Try again.",
        ))
    };
    let r = g
        .join_events(&silent, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((r.linked.len(), r.failures.len()), (0, 1));
    let g = g.under_rule("unsure");
    let r = g
        .join_events(&unsure, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((r.linked.len(), r.unsure.len()), (0, 1));
    let g = g.under_rule("different");
    let r = g
        .join_events(&different, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((r.judged, r.linked.len()), (1, 0));
    for e in &events {
        assert_eq!(
            g.identity(e).expect("identity").len(),
            1,
            "still two events"
        );
    }
    assert!(
        g.edge(&events[0], "SAME_AS", &events[1])
            .expect("read")
            .is_none()
    );
    assert!(
        g.edge(&events[1], "SAME_AS", &events[0])
            .expect("read")
            .is_none()
    );
}

/// Story S383, criterion 2: two events that share only a date are no pair, so nothing can join
/// them; two that share only an actor are asked, and joined only on a sure "the same" (above).
#[test]
fn two_events_sharing_only_a_date_are_no_pair() {
    let (_t, s) = project("events-shared-date");
    let g = Graph::new(&s).expect("graph");
    for (name, doc) in [("Kiln relining", "d1"), ("Spring opening", "d2")] {
        g.add_node(
            NewNode::new("EVENT", name)
                .occurred_at("2026-03-14")
                .with_evidence(ev(doc, 0, name)),
        )
        .expect("event");
    }
    assert!(g.event_pairs(10).expect("pairs").is_empty());
    // Nor are two linked to one date as a thing of the map (the epic's review).
    let day = g
        .add_node(NewNode::new("DATE", "14 March 2026").with_evidence(ev("d1", 0, "14 March")))
        .expect("date");
    for name in ["Kiln relining", "Spring opening"] {
        g.add_edge(NewEdge {
            from: NodeId::of("EVENT", name),
            kind: "ON_DATE".into(),
            to: day.clone(),
            reason: Reason::new("the day it happened").expect("reason"),
            deterministic: true,
            evidence: Vec::new(),
        })
        .expect("on the day");
    }
    assert!(g.event_pairs(10).expect("pairs").is_empty());
}

/// S396, criterion 1: the joining rule is kept by judge. A pair System One judged is asked again
/// only when its model or the question changes, never when the chat model's instructions do.
#[tokio::test(flavor = "current_thread")]
async fn a_pair_is_judged_again_only_when_its_judges_part_of_the_rule_changes() {
    let (_t, s) = project("rule-by-judge");
    let g = Graph::new(&s).expect("graph");
    let e = decided_events(&g, &["depot flood", "flood at the depot"]);
    let asked = std::cell::Cell::new(0);
    let yes = by_page(&asked, |_, _| (true, 0.95));
    let first = joining_rule("decider", "the chat model's instructions");
    g.under_rule(first.clone())
        .join_events_by_system_one(&yes, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(asked.get(), 1);
    assert_eq!(
        kept(&s, &e[0], &e[1]),
        Some((Some(first.system_one.clone()), true))
    );
    // The chat model's instructions change: System One's join is not asked again.
    g.under_rule(joining_rule("decider", "other instructions"))
        .join_events_by_system_one(&yes, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(asked.get(), 1);
    assert!(g.identity(&e[0]).expect("identity").contains(&e[1]));
    // System One's model changes: the join is asked again.
    let r = g
        .under_rule(joining_rule("decider v2", "other instructions"))
        .join_events_by_system_one(&yes, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!((asked.get(), r.judged_again), (2, 1));
}

/// S396, criterion 2: a new line alone reads the kept judgements again, asking nothing: a join no
/// longer above it is taken out and listed, and joined again when the line comes back.
#[tokio::test(flavor = "current_thread")]
async fn a_new_line_reads_the_kept_judgements_again_asking_nothing() {
    let (_t, s) = project("line-reread");
    let g = Graph::new(&s).expect("graph");
    let e = decided_events(&g, &["depot flood", "flood at the depot"]);
    let asked = std::cell::Cell::new(0);
    let fairly = by_page(&asked, |_, _| (true, 0.85));
    let g = g.under_rule(joining_rule("decider", "instructions"));
    g.join_events_by_system_one(&fairly, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert!(g.identity(&e[0]).expect("identity").contains(&e[1]));
    let r = g
        .join_events_by_system_one(&fairly, 0.9, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(asked.get(), 1, "nothing asked");
    assert_eq!((r.undone, r.unsure.len()), (1, 1), "{r:?}");
    assert!(!g.identity(&e[0]).expect("identity").contains(&e[1]));
    let r = g
        .join_events_by_system_one(&fairly, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(asked.get(), 1, "nothing asked");
    assert_eq!((r.made, r.linked.len()), (1, 1), "{r:?}");
    assert!(g.identity(&e[0]).expect("identity").contains(&e[1]));
    assert!(r.linked[0].reason.contains("read again at 0.8"), "{r:?}");
}

/// S396, criterion 4: a judgement kept under a rule of before S396, all of it in one string, is kept
/// under its judge's part, so landing the change asks nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_rule_kept_before_is_carried_over_by_judge_asking_nothing() {
    let (_t, s) = project("rule-carried");
    let g = Graph::new(&s).expect("graph");
    let e = decided_events(&g, &["depot flood", "flood at the depot"]);
    let asked = std::cell::Cell::new(0);
    let yes = by_page(&asked, |_, _| (true, 0.95));
    let rule = joining_rule("decider", "instructions");
    g.under_rule(rule.clone())
        .join_events_by_system_one(&yes, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    // As it was kept before S396.
    let question = rule.system_one.rsplit(' ').next().expect("its question");
    let chat = rule.chat["chat instructions ".len()..]
        .split(',')
        .next()
        .expect("its instructions");
    let old = format!(
        "same at 0.8, different at 0.6, System One decider, question {question}, chat instructions {chat}"
    );
    s.db()
        .exec(
            "UPDATE graph_identity_judged SET rule = ?1",
            &[old.as_str().into()],
        )
        .expect("as before");
    g.under_rule(rule.clone())
        .join_events_by_system_one(&yes, DEFAULT_LINE, DEFAULT_PAIR_CAP)
        .await
        .expect("join");
    assert_eq!(asked.get(), 1, "nothing asked");
    assert_eq!(kept(&s, &e[0], &e[1]), Some((Some(rule.system_one), true)));
}
