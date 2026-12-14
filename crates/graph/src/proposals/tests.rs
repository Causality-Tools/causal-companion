//! Story S366: the policy and the proposals' store. The decisions here are written by the test, never
//! a model's: each fixture proves what code guarantees whatever the scores say.

use super::*;
use crate::{Admitted, Categories, EvidenceOf, NewNode, Proposal as CategoryProposal};
use cc_store::testing::{TempDir, temp_project};

const MODEL: &str = "decider:test";
const BY: ClaimBy<'static> = ClaimBy {
    model: MODEL,
    version: "v1",
};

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

/// Every answer as sure as can be: the source itself asserts it, A to B.
fn sure() -> Decided {
    Decided {
        fits: 0.99,
        direction: (Way::Forward, 0.99),
        stance: (Stance::Asserted, 0.99),
        speaker: (Speaker::Source, 0.99),
    }
}

fn ground<'a>(link: &'a str, kinds: (&'a str, &'a str)) -> Ground<'a> {
    Ground {
        link,
        kinds,
        has_evidence: true,
        disputed_elsewhere: false,
    }
}

/// A flood, a closure and a board, as candidates the parsers and a reading left.
fn things(store: &ProjectStore) -> (NodeId, NodeId, NodeId) {
    let g = Graph::new(store).expect("graph").for_part("p1:v1");
    let flood = g
        .add_node(NewNode::new("EVENT", "The March flood").with_evidence(ev("d1", 0, "the flood")))
        .expect("flood");
    let closure = g
        .add_node(
            NewNode::new("EVENT", "The gallery closure").with_evidence(ev("d1", 20, "the closure")),
        )
        .expect("closure");
    let board = g
        .add_node(
            NewNode::new("ORGANISATION", "Harbour Board").with_evidence(ev("d1", 40, "the Board")),
        )
        .expect("board");
    (flood, closure, board)
}

fn frozen(store: &ProjectStore) -> Frozen {
    Categories::open(store)
        .expect("categories")
        .freeze(&Ontology::base())
        .expect("frozen")
}

fn causes(store: &ProjectStore) -> usize {
    usize::try_from(
        store
            .db()
            .rows(
                "SELECT count(*) FROM graph_edge WHERE type IN ('CAUSED', 'CONTRIBUTED_TO')",
                &[],
            )
            .unwrap()[0]
            .int(0)
            .unwrap(),
    )
    .unwrap()
}

#[test]
fn a_sure_asserted_claim_with_evidence_becomes_a_link() {
    let o = Ontology::base();
    assert_eq!(
        policy(&o, &ground("CAUSED", ("EVENT", "EVENT")), &sure()),
        Verdict::Write { reversed: false }
    );
    let back = Decided {
        direction: (Way::Backward, 0.95),
        ..sure()
    };
    assert_eq!(
        policy(&o, &ground("CAUSED", ("EVENT", "EVENT")), &back),
        Verdict::Write { reversed: true }
    );
}

/// Criterion 5: a denied cause is never written as a cause, whatever the scores.
#[test]
fn a_denied_cause_is_not_written_as_a_cause() {
    let o = Ontology::base();
    for p in [0.2, 0.6, 0.99] {
        for fits in [0.5, 0.99] {
            let d = Decided {
                fits,
                stance: (Stance::Denied, p),
                ..sure()
            };
            assert_eq!(
                policy(&o, &ground("CAUSED", ("EVENT", "EVENT")), &d),
                Verdict::Hold(Why::Denied)
            );
        }
    }
    let (_d, store) = project("denied");
    let (flood, closure, _) = things(&store);
    let props = Proposals::open(&store).unwrap();
    let kept = props
        .offer(
            &frozen(&store),
            &Claim {
                pair: (&flood, &closure),
                link: "CAUSED",
                decided: Decided {
                    stance: (Stance::Denied, 0.99),
                    ..sure()
                },
                doc_id: "d1",
                item: "p1",
                evidence: Some(ev("d1", 0, "the flood did not cause the closure")),
            },
            &BY,
        )
        .unwrap();
    assert_eq!(kept, Kept::Held(Why::Denied));
    assert_eq!(causes(&store), 0);
    let all = props.list().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(
        (all[0].stance, all[0].written, all[0].kind.as_str()),
        (Stance::Denied, false, "CAUSED")
    );
    assert_eq!(all[0].why, "the source says it is not so");
}

/// Criterion 5: a reported claim is kept as reported, with who is said to say it left to the
/// proposal, and is no link.
#[test]
fn a_reported_claim_is_kept_as_reported() {
    let o = Ontology::base();
    let d = Decided {
        speaker: (Speaker::Named, 0.9),
        ..sure()
    };
    for link in ["CAUSED", "PARTICIPATED_IN", "CONCERNS"] {
        assert_eq!(
            policy(&o, &ground(link, ("ORGANISATION", "EVENT")), &d),
            Verdict::Hold(Why::Reported),
            "{link}"
        );
    }
    let (_d, store) = project("reported");
    let (flood, closure, _) = things(&store);
    let props = Proposals::open(&store).unwrap();
    let before = Graph::new(&store).unwrap().fingerprint().unwrap();
    props
        .offer(
            &frozen(&store),
            &Claim {
                pair: (&flood, &closure),
                link: "CAUSED",
                decided: d,
                doc_id: "d1",
                item: "p1",
                evidence: Some(ev("d1", 0, "the Board says the flood caused the closure")),
            },
            &BY,
        )
        .unwrap();
    let all = props.list().unwrap();
    assert_eq!(
        (all[0].speaker, all[0].stance, all[0].written),
        (Speaker::Named, Stance::Asserted, false)
    );
    assert_eq!(
        Graph::new(&store).unwrap().fingerprint().unwrap(),
        before,
        "the map holds nothing of a claim that is only reported"
    );
}

/// Criterion 4: an uncertain cause stays a proposal, where the same answers make any other link.
#[test]
fn an_uncertain_cause_stays_a_proposal() {
    let o = Ontology::base();
    let fairly = Decided {
        fits: 0.8,
        direction: (Way::Forward, 0.8),
        stance: (Stance::Asserted, 0.8),
        speaker: (Speaker::Source, 0.8),
    };
    const { assert!(LINK_AT <= 0.8 && 0.8 < CAUSE_AT) };
    assert_eq!(
        policy(&o, &ground("PRECEDED", ("EVENT", "EVENT")), &fairly),
        Verdict::Write { reversed: false }
    );
    for link in ["CAUSED", "CONTRIBUTED_TO"] {
        assert!(matches!(
            policy(&o, &ground(link, ("EVENT", "EVENT")), &fairly),
            Verdict::Hold(_)
        ));
    }
    assert_eq!(
        policy(
            &o,
            &ground("CAUSED", ("EVENT", "EVENT")),
            &Decided {
                fits: 0.8,
                ..sure()
            }
        ),
        Verdict::Hold(Why::UncertainCause)
    );
    // Who says it must be clear for a cause; which way it runs too.
    assert_eq!(
        policy(
            &o,
            &ground("CAUSED", ("EVENT", "EVENT")),
            &Decided {
                speaker: (Speaker::Unclear, 0.9),
                ..sure()
            }
        ),
        Verdict::Hold(Why::SpeakerUnclear)
    );
    // A decision is of what happens, never of a date (S376).
    assert_eq!(
        policy(&o, &ground("DECIDED", ("PERSON", "DATE")), &sure()),
        Verdict::Hold(Why::TypesRefuse)
    );
    assert_eq!(
        policy(&o, &ground("DECIDED", ("PERSON", "EVENT")), &sure()),
        Verdict::Write { reversed: false }
    );
    assert_eq!(
        policy(
            &o,
            &ground("CAUSED", ("EVENT", "EVENT")),
            &Decided {
                direction: (Way::Both, 0.99),
                ..sure()
            }
        ),
        Verdict::Hold(Why::DirectionUnclear)
    );
    // Following in time is never a cause, and is a link of time.
    let follows = Decided {
        stance: (Stance::Follows, 0.99),
        ..sure()
    };
    assert_eq!(
        policy(&o, &ground("CAUSED", ("EVENT", "EVENT")), &follows),
        Verdict::Hold(Why::FollowsOnly)
    );
    assert_eq!(
        policy(&o, &ground("PRECEDED", ("EVENT", "EVENT")), &follows),
        Verdict::Write { reversed: false }
    );
}

/// Criterion 4: evidence, types and the ontology each hold a proposal back by themselves.
#[test]
fn evidence_types_and_the_ontology_must_each_pass() {
    let o = Ontology::base();
    let none = Ground {
        has_evidence: false,
        ..ground("PARTICIPATED_IN", ("ORGANISATION", "EVENT"))
    };
    assert_eq!(policy(&o, &none, &sure()), Verdict::Hold(Why::NoEvidence));
    for link in ["SAME_AS", "MENTIONED_IN", "INVENTED", "project.SPONSORS"] {
        assert_eq!(
            policy(&o, &ground(link, ("ORGANISATION", "EVENT")), &sure()),
            Verdict::Hold(Why::NotInOntology),
            "{link}"
        );
    }
    // Taking part runs from a person or an organisation: the other way is refused whatever was
    // decided, and an unsure direction is settled by the types where only one way passes.
    assert!(o.allows_ends("PARTICIPATED_IN", "ORGANISATION", "EVENT"));
    assert!(!o.allows_ends("PARTICIPATED_IN", "EVENT", "ORGANISATION"));
    let wrong_way = Decided {
        direction: (Way::Backward, 0.99),
        ..sure()
    };
    assert_eq!(
        policy(
            &o,
            &ground("PARTICIPATED_IN", ("ORGANISATION", "EVENT")),
            &wrong_way
        ),
        Verdict::Hold(Why::TypesRefuse)
    );
    let unsure_way = Decided {
        direction: (Way::Unclear, 0.4),
        ..sure()
    };
    assert_eq!(
        policy(
            &o,
            &ground("PARTICIPATED_IN", ("EVENT", "ORGANISATION")),
            &unsure_way
        ),
        Verdict::Write { reversed: true }
    );
    assert_eq!(
        policy(&o, &ground("CONCERNS", ("EVENT", "EVENT")), &unsure_way),
        Verdict::Hold(Why::DirectionUnclear),
        "the types allow both ways, so they settle nothing"
    );
    let unsure = Decided {
        fits: 0.6,
        ..sure()
    };
    assert_eq!(
        policy(&o, &ground("CONCERNS", ("EVENT", "EVENT")), &unsure),
        Verdict::Hold(Why::Unsure)
    );
}

/// Criteria 4 and 6: a link is written through the graph with its reason and its evidence, under
/// the passage's own part; the same claim again changes nothing.
#[test]
fn a_link_is_written_with_its_reason_and_evidence_and_a_repeat_is_harmless() {
    let (_d, store) = project("written");
    let (flood, closure, _) = things(&store);
    let props = Proposals::open(&store).unwrap();
    let f = frozen(&store);
    let claim = Claim {
        pair: (&closure, &flood),
        link: "CAUSED",
        decided: Decided {
            direction: (Way::Backward, 0.97),
            ..sure()
        },
        doc_id: "d1",
        item: "p1",
        evidence: Some(ev("d1", 0, "the flood closed the gallery")),
    };
    assert_eq!(props.offer(&f, &claim, &BY).unwrap(), Kept::Written);
    let g = Graph::new(&store).unwrap();
    let edge = g
        .edge(&flood, "CAUSED", &closure)
        .unwrap()
        .expect("the cause, the way it runs");
    assert!(!edge.deterministic);
    assert!(
        edge.reason
            .as_str()
            .contains("classified as CAUSED by decider:test")
    );
    let quoted = g
        .evidence(&EvidenceOf::Ids(edge.evidence_ids.clone()))
        .unwrap();
    assert_eq!(quoted.len(), 1);
    assert_eq!(quoted[0].snippet, "the flood closed the gallery");
    let map = g.fingerprint().unwrap();

    assert_eq!(props.offer(&f, &claim, &BY).unwrap(), Kept::Written);
    assert_eq!(props.list().unwrap().len(), 1, "one row for one claim");
    assert_eq!(props.counts().unwrap(), (1, 0));
    assert_eq!(Graph::new(&store).unwrap().fingerprint().unwrap(), map);

    // The part stands while its passage's text does, and the link goes when it does not.
    let items = BTreeSet::from(["p1".to_string()]);
    let standing = props.standing_parts("d1", &items).unwrap();
    assert_eq!(standing, ["focus:p1"]);
    let mut current = vec!["p1:v1".to_string()];
    current.extend(standing);
    assert_eq!(g.retract_stale("d1", &current).unwrap().edges, 0);
    assert!(g.edge(&flood, "CAUSED", &closure).unwrap().is_some());
    assert_eq!(
        props.standing_parts("d1", &BTreeSet::new()).unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        g.retract_stale("d1", &["p1:v1".to_string()]).unwrap().edges,
        1
    );
    assert!(g.edge(&flood, "CAUSED", &closure).unwrap().is_none());
    assert_eq!(props.keep_only(&BTreeSet::new()).unwrap(), 1);
    assert!(props.list().unwrap().is_empty());
}

/// Criterion 5: two conflicting claims are both kept, and the cause they disagree on is a proposal
/// whichever came first.
#[test]
fn two_conflicting_claims_are_both_kept() {
    for denial_first in [false, true] {
        let (_d, store) = project("conflict");
        let (flood, closure, _) = things(&store);
        let props = Proposals::open(&store).unwrap();
        let f = frozen(&store);
        let asserted = Claim {
            pair: (&flood, &closure),
            link: "CAUSED",
            decided: sure(),
            doc_id: "d1",
            item: "p1",
            evidence: Some(ev("d1", 0, "the flood closed the gallery")),
        };
        let denied = Claim {
            pair: (&closure, &flood),
            link: "CAUSED",
            decided: Decided {
                stance: (Stance::Denied, 0.95),
                direction: (Way::Backward, 0.9),
                ..sure()
            },
            doc_id: "d2",
            item: "p9",
            evidence: Some(ev(
                "d2",
                4,
                "the closure was planned, not caused by the flood",
            )),
        };
        if denial_first {
            assert_eq!(
                props.offer(&f, &denied, &BY).unwrap(),
                Kept::Held(Why::Denied)
            );
            assert_eq!(
                props.offer(&f, &asserted, &BY).unwrap(),
                Kept::Held(Why::DisputedElsewhere)
            );
        } else {
            assert_eq!(props.offer(&f, &asserted, &BY).unwrap(), Kept::Written);
            assert_eq!(causes(&store), 1);
            assert_eq!(
                props.offer(&f, &denied, &BY).unwrap(),
                Kept::Held(Why::Denied)
            );
        }
        assert_eq!(causes(&store), 0, "denial first: {denial_first}");
        let all = props.list().unwrap();
        assert_eq!(all.len(), 2, "both claims are kept");
        assert!(all.iter().all(|p| !p.written));
        let stances: BTreeSet<&str> = all.iter().map(|p| p.stance.as_str()).collect();
        assert_eq!(stances, BTreeSet::from(["asserted", "denied"]));
        let docs: BTreeSet<&str> = all.iter().map(|p| p.doc_id.as_str()).collect();
        assert_eq!(docs, BTreeSet::from(["d1", "d2"]));
        assert!(all.iter().all(|p| p.evidence.is_some()));
    }
}

/// A claim two sources disagree on that is no cause: both are kept, and the asserted link stands.
#[test]
fn a_disputed_link_that_is_no_cause_stands_beside_its_denial() {
    let (_d, store) = project("mild");
    let (flood, _, board) = things(&store);
    let props = Proposals::open(&store).unwrap();
    let f = frozen(&store);
    let claim = |stance, doc: &'static str, item: &'static str| Claim {
        pair: (&board, &flood),
        link: "CONCERNS",
        decided: Decided {
            stance: (stance, 0.95),
            ..sure()
        },
        doc_id: doc,
        item,
        evidence: Some(ev(doc, 0, "the Board discussed the flood")),
    };
    assert_eq!(
        props
            .offer(&f, &claim(Stance::Asserted, "d1", "p1"), &BY)
            .unwrap(),
        Kept::Written
    );
    assert_eq!(
        props
            .offer(&f, &claim(Stance::Denied, "d2", "p2"), &BY)
            .unwrap(),
        Kept::Held(Why::Denied)
    );
    assert!(
        Graph::new(&store)
            .unwrap()
            .edge(&board, "CONCERNS", &flood)
            .unwrap()
            .is_some()
    );
    assert_eq!(props.counts().unwrap(), (1, 1));
}

/// A link sorted into one of the project's own categories is of the shared type, the category
/// beside it; a category that moved since the batch was frozen ends the write.
#[test]
fn a_category_is_kept_beside_the_link_a_proposal_writes() {
    let (_d, store) = project("category");
    let (flood, _, board) = things(&store);
    let cats = Categories::open(&store).unwrap();
    let p = CategoryProposal::from_json(&json!({
        "name": "INSPECTED", "parent": "CONCERNS", "family": "semantic",
        "definition": "An organisation inspects the damage an event left.",
        "from": ["ORGANISATION"], "to": ["EVENT"], "direction": "directed",
        "differs": "Concerns is any connection; this is an inspection.",
        "examples": [{"passage": "P1", "from": "Harbour Board", "to": "The March flood",
                      "quote": "the Board inspected the flood damage"}]
    }))
    .map(|mut p| {
        p.examples[0].found = true;
        p
    })
    .expect("shape");
    let old = frozen(&store);
    let shared = Ontology::base();
    assert!(matches!(
        cats.admit(&shared, &p, MODEL, &mut crate::Batch::default())
            .unwrap(),
        Ok(Admitted::Provisional(_))
    ));
    let props = Proposals::open(&store).unwrap();
    let claim = Claim {
        pair: (&board, &flood),
        link: "project.INSPECTED",
        decided: sure(),
        doc_id: "d1",
        item: "p1",
        evidence: Some(ev("d1", 0, "the Board inspected the flood damage")),
    };
    assert!(matches!(
        props.offer(&old, &claim, &BY),
        Err(GraphError::CategoriesMoved)
    ));
    assert!(props.list().unwrap().is_empty());
    let now = cats.freeze(&shared).unwrap();
    assert_eq!(props.offer(&now, &claim, &BY).unwrap(), Kept::Written);
    assert!(
        Graph::new(&store)
            .unwrap()
            .edge(&board, "CONCERNS", &flood)
            .unwrap()
            .is_some()
    );
    assert_eq!(cats.links("INSPECTED").unwrap(), 1);
    assert_eq!(
        props.list().unwrap()[0].category.as_deref(),
        Some("INSPECTED")
    );
    // The other way round the category's ends refuse it.
    let wrong = Claim {
        decided: Decided {
            direction: (Way::Backward, 0.99),
            ..sure()
        },
        item: "p2",
        ..claim.clone()
    };
    assert_eq!(
        props.offer(&now, &wrong, &BY).unwrap(),
        Kept::Held(Why::TypesRefuse)
    );
}

/// A passage is classified once for its text and a version, and a try that did not finish is
/// counted and tried again.
#[test]
fn a_passage_is_classified_once_for_a_version() {
    let (_d, store) = project("once");
    let props = Proposals::open(&store).unwrap();
    assert!(!props.focused("d1", "p1", "v1").unwrap());
    props.tried("d1", "p1", &BY).unwrap();
    props.tried("d1", "p1", &BY).unwrap();
    assert_eq!(props.attempts("d1", "p1", "v1").unwrap(), 2);
    assert!(!props.focused("d1", "p1", "v1").unwrap());
    props
        .done("d1", "p1", &BY, "1 link", &BTreeSet::new())
        .unwrap();
    assert!(props.focused("d1", "p1", "v1").unwrap());
    assert!(!props.focused("d1", "p1", "v2").unwrap(), "another version");
    assert!(!props.focused("d1", "p2", "v1").unwrap(), "another text");
    props
        .done("d1", "p1", &BY, "1 link", &BTreeSet::new())
        .unwrap();
    assert_eq!(
        props
            .keep_only(&BTreeSet::from([("d1".to_string(), "p1".to_string())]))
            .unwrap(),
        0
    );
    assert_eq!(props.keep_only(&BTreeSet::new()).unwrap(), 1);
    assert!(!props.focused("d1", "p1", "v1").unwrap());
}

fn count(store: &ProjectStore, sql: &str) -> i64 {
    store.db().rows(sql, &[]).unwrap()[0].int(0).unwrap()
}

/// S368, criterion 3: the link, its evidence and the proposal's row are one transaction. A write
/// that fails at its last step leaves nothing of the link, and the retry leaves no duplicate.
#[test]
fn a_write_that_fails_leaves_nothing_half_written_and_a_retry_no_duplicate() {
    let (_d, store) = project("whole");
    let (flood, closure, _) = things(&store);
    let props = Proposals::open(&store).unwrap();
    let f = frozen(&store);
    let claim = Claim {
        pair: (&flood, &closure),
        link: "CAUSED",
        decided: sure(),
        doc_id: "d1",
        item: "p1",
        evidence: Some(ev("d1", 0, "the flood closed the gallery")),
    };
    let quotes = "SELECT count(*) FROM evidence";
    let (before, quoted) = (
        Graph::new(&store).unwrap().fingerprint().unwrap(),
        count(&store, quotes),
    );
    // The last step of the transaction is made to fail, after the link and its evidence.
    store
        .db()
        .exec(
            "CREATE TRIGGER refuse BEFORE INSERT ON link_proposal
             BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
            &[],
        )
        .unwrap();
    assert!(props.offer(&f, &claim, &BY).is_err());
    assert_eq!(causes(&store), 0, "no link without its record");
    assert_eq!(count(&store, quotes), quoted, "and no quote left behind");
    assert_eq!(Graph::new(&store).unwrap().fingerprint().unwrap(), before);
    assert!(props.list().unwrap().is_empty());
    assert!(
        props
            .standing_parts("d1", &BTreeSet::from(["p1".to_string()]))
            .unwrap()
            .is_empty()
    );

    store.db().exec("DROP TRIGGER refuse", &[]).unwrap();
    for _ in 0..2 {
        assert_eq!(props.offer(&f, &claim, &BY).unwrap(), Kept::Written);
    }
    assert_eq!(causes(&store), 1);
    assert_eq!(count(&store, quotes), quoted + 1);
    assert_eq!(props.list().unwrap().len(), 1, "a repeat replaces its row");
}

/// S368, criteria 1 and 3: a passage looked at again keeps only what the new look says. A link
/// only the earlier look wrote is taken back with its quote; one both wrote stays, once.
#[test]
fn a_passage_looked_at_again_keeps_only_what_the_new_look_says() {
    let (_d, store) = project("again");
    let (flood, closure, board) = things(&store);
    let props = Proposals::open(&store).unwrap();
    let f = frozen(&store);
    let cause = Claim {
        pair: (&flood, &closure),
        link: "CAUSED",
        decided: sure(),
        doc_id: "d1",
        item: "p1",
        evidence: Some(ev("d1", 0, "the flood closed the gallery")),
    };
    let concern = Claim {
        pair: (&board, &flood),
        link: "CONCERNS",
        evidence: Some(ev("d1", 40, "the Board met about the flood")),
        ..cause.clone()
    };
    let quotes = "SELECT count(*) FROM evidence";
    let quoted = count(&store, quotes);
    // A first look that failed part way: both links written, the passage not recorded as done.
    let (_, k_cause) = props.offer_keyed(&f, &cause, &BY).unwrap();
    let (_, k_concern) = props.offer_keyed(&f, &concern, &BY).unwrap();
    props.tried("d1", "p1", &BY).unwrap();
    assert_eq!((causes(&store), props.list().unwrap().len()), (1, 2));

    // The retry says only the concern: the same key, so no second row and no second link.
    let (_, again) = props.offer_keyed(&f, &concern, &BY).unwrap();
    assert_eq!(again, k_concern);
    assert_ne!(k_cause, k_concern);
    props
        .done("d1", "p1", &BY, "1 link", &BTreeSet::from([again]))
        .unwrap();
    assert_eq!(causes(&store), 0, "what only the failed try wrote is gone");
    assert_eq!(count(&store, quotes), quoted + 1, "with its quote");
    let kept = props.list().unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!((kept[0].kind.as_str(), kept[0].written), ("CONCERNS", true));
    assert!(
        Graph::new(&store)
            .unwrap()
            .edge(&board, "CONCERNS", &flood)
            .unwrap()
            .is_some()
    );

    // A look under a new version that says nothing takes the rest back.
    let v2 = ClaimBy {
        version: "v2",
        ..BY
    };
    props
        .done("d1", "p1", &v2, "nothing", &BTreeSet::new())
        .unwrap();
    assert!(props.list().unwrap().is_empty());
    assert_eq!(count(&store, quotes), quoted);
    assert!(props.focused("d1", "p1", "v2").unwrap());
    assert!(!props.focused("d1", "p1", "v1").unwrap());
    assert_eq!(
        count(&store, "SELECT count(*) FROM focus_passage"),
        1,
        "one record a passage"
    );
}

/// S368, criterion 1: what depended on a claim that goes is queued. A cause held because another
/// passage denied it is asked about again once that passage is gone, or once a new look at it no
/// longer denies; while the denial stands, nothing is asked again.
#[test]
fn a_denial_that_goes_puts_the_cause_it_held_back_in_the_queue() {
    for gone in ["its document changed", "a new look no longer denies"] {
        let (_d, store) = project("depends");
        let (flood, closure, _) = things(&store);
        let props = Proposals::open(&store).unwrap();
        let f = frozen(&store);
        let asserted = Claim {
            pair: (&flood, &closure),
            link: "CAUSED",
            decided: sure(),
            doc_id: "d1",
            item: "p1",
            evidence: Some(ev("d1", 0, "the flood closed the gallery")),
        };
        let denied = Claim {
            pair: (&closure, &flood),
            decided: Decided {
                stance: (Stance::Denied, 0.95),
                direction: (Way::Backward, 0.9),
                ..sure()
            },
            doc_id: "d2",
            item: "p9",
            evidence: Some(ev("d2", 4, "the closure was not caused by the flood")),
            ..asserted.clone()
        };
        let (_, k_denied) = props.offer_keyed(&f, &denied, &BY).unwrap();
        props
            .done("d2", "p9", &BY, "1 held", &BTreeSet::from([k_denied]))
            .unwrap();
        let (kept, k_asserted) = props.offer_keyed(&f, &asserted, &BY).unwrap();
        assert_eq!(kept, Kept::Held(Why::DisputedElsewhere));
        props
            .done("d1", "p1", &BY, "1 held", &BTreeSet::from([k_asserted]))
            .unwrap();
        let both = BTreeSet::from([
            ("d1".to_string(), "p1".to_string()),
            ("d2".to_string(), "p9".to_string()),
        ]);
        assert_eq!(props.keep_only(&both).unwrap(), 0);
        assert!(
            props.focused("d1", "p1", "v1").unwrap(),
            "the denial stands"
        );

        if gone == "its document changed" {
            let only = BTreeSet::from([("d1".to_string(), "p1".to_string())]);
            assert_eq!(props.keep_only(&only).unwrap(), 2, "{gone}");
        } else {
            let v2 = ClaimBy {
                version: "v2",
                ..BY
            };
            props
                .done("d2", "p9", &v2, "nothing", &BTreeSet::new())
                .unwrap();
        }
        assert!(!props.focused("d1", "p1", "v1").unwrap(), "{gone}");
        assert!(
            gone != "its document changed" || !props.focused("d2", "p9", "v1").unwrap(),
            "{gone}"
        );
        assert_eq!(causes(&store), 0);
        // Asked again, the cause is no longer disputed anywhere, and is written.
        let (kept, key) = props.offer_keyed(&f, &asserted, &BY).unwrap();
        assert_eq!(kept, Kept::Written, "{gone}");
        props
            .done("d1", "p1", &BY, "1 link", &BTreeSet::from([key]))
            .unwrap();
        assert_eq!(causes(&store), 1);
        let all = props.list().unwrap();
        assert_eq!(all.len(), 1, "{gone}: {all:?}");
        assert!(all[0].written);
    }
}

fn tables(store: &ProjectStore) -> Vec<String> {
    store
        .db()
        .rows(
            "SELECT name FROM sqlite_master WHERE type = 'table'
               AND (name = 'link_proposal' OR name = 'focus_passage') ORDER BY name",
            &[],
        )
        .unwrap()
        .iter()
        .map(|r| r.text(0).unwrap().to_string())
        .collect()
}

/// The upgrade and the way back: a project mapped by a build from before proposals opens
/// unchanged, and the way back leaves its map as readings and rules made it.
#[test]
fn an_existing_project_opens_unchanged_and_the_way_back_leaves_it_as_it_was() {
    let (_d, store) = project("upgrade");
    let (flood, closure, board) = things(&store);
    // A reading's own link, on a quote a classification will also hold.
    let g = Graph::new(&store).unwrap();
    g.for_part("p1:v1")
        .add_edge(NewEdge {
            from: board.clone(),
            kind: "CONCERNS".into(),
            to: flood.clone(),
            reason: Reason::new("the source says so").unwrap(),
            deterministic: false,
            evidence: vec![ev("d1", 40, "the Board discussed the flood")],
        })
        .unwrap();
    Categories::open(&store).unwrap();
    let map = g.fingerprint().unwrap();
    assert_eq!(tables(&store), Vec::<String>::new());

    let props = Proposals::open(&store).unwrap();
    assert_eq!(tables(&store), ["focus_passage", "link_proposal"]);
    assert_eq!(Graph::new(&store).unwrap().fingerprint().unwrap(), map);
    assert!(props.list().unwrap().is_empty());

    let f = frozen(&store);
    let offer = |pair, link, quote: (usize, &str)| {
        props
            .offer(
                &f,
                &Claim {
                    pair,
                    link,
                    decided: sure(),
                    doc_id: "d1",
                    item: "p1",
                    evidence: Some(ev("d1", quote.0, quote.1)),
                },
                &BY,
            )
            .unwrap()
    };
    assert_eq!(
        offer(
            (&flood, &closure),
            "CAUSED",
            (0, "the flood closed the gallery")
        ),
        Kept::Written
    );
    assert_eq!(
        offer(
            (&board, &flood),
            "CONCERNS",
            (40, "the Board discussed the flood")
        ),
        Kept::Written
    );
    assert_ne!(Graph::new(&store).unwrap().fingerprint().unwrap(), map);

    forget_proposals(&store).unwrap();
    assert_eq!(tables(&store), Vec::<String>::new());
    assert_eq!(
        Graph::new(&store).unwrap().fingerprint().unwrap(),
        map,
        "the link only a classification made is gone, and the reading's stands on its quote"
    );
    // And forward again: the file opens as a project that never had a proposal.
    assert!(Proposals::open(&store).unwrap().list().unwrap().is_empty());
}
