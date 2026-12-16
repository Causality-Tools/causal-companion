//! Story S428: the person's yes or no to a cause that waits. The claims are the test's own.

use crate::{
    Brings, Categories, Claim, ClaimBy, Decided, Graph, Kept, NewEvidence, NewNode, NodeId,
    Ontology, Proposals, Speaker, Stance, Way, Why,
};
use cc_store::ProjectStore;
use cc_store::testing::temp_project;

const DOC: &str = "Minutes. Ann thinks the flood delayed the opening. Next item.";
const QUOTE: &str = "Ann thinks the flood delayed the opening.";

fn by(version: &str) -> ClaimBy<'_> {
    ClaimBy {
        model: "decider:test",
        version,
    }
}

fn decided(speaker: Speaker) -> Decided {
    Decided {
        fits: 0.95,
        direction: (Way::Forward, 0.95),
        stance: (Stance::Asserted, 0.95),
        speaker: (speaker, 0.95),
    }
}

fn ends() -> (NodeId, NodeId) {
    (
        NodeId::of("EVENT", "the flood"),
        NodeId::of("EVENT", "the delay of the opening"),
    )
}

/// Offers the flood as the cause of the delay, as the causes step does, from the passage `item`.
fn offer(store: &ProjectStore, item: &str, speaker: Speaker) -> Kept {
    let frozen = Categories::open(store)
        .unwrap()
        .freeze(&Ontology::base())
        .unwrap();
    let (a, b) = ends();
    // Each end has its own words for evidence, as the causes step gives them.
    let node = |name: &str| {
        let mut n = NewNode::new("EVENT", name);
        n.evidence.push(NewEvidence {
            doc_id: "d1".into(),
            start: 20,
            end: 29,
            snippet: name.into(),
        });
        n
    };
    let (flood, delay) = (node("the flood"), node("the delay of the opening"));
    let part = format!("found:{item}");
    Proposals::open(store)
        .unwrap()
        .offer_with(
            &frozen,
            &Claim {
                pair: (&a, &b),
                link: "CAUSED",
                decided: decided(speaker),
                doc_id: "d1",
                item,
                evidence: Some(NewEvidence {
                    doc_id: "d1".into(),
                    start: 9,
                    end: 9 + QUOTE.chars().count(),
                    snippet: QUOTE.into(),
                }),
            },
            &by("v1"),
            Brings {
                also: &[],
                ends: Some(([&flood, &delay], &part)),
            },
        )
        .unwrap()
        .0
}

fn counts(store: &ProjectStore) -> (i64, i64) {
    let s = Graph::new(store).unwrap().stats().unwrap();
    (s.nodes, s.edges)
}

#[test]
fn a_held_cause_waits_and_a_yes_puts_it_in_the_map_with_its_quote() {
    let (_d, store) = temp_project("answers-yes").unwrap();
    assert_eq!(
        offer(&store, "i1", Speaker::Named),
        Kept::Held(Why::Reported)
    );
    let props = Proposals::open(&store).unwrap();
    let (a, b) = ends();
    let waits = props.to_check().unwrap();
    assert_eq!(waits.len(), 1);
    assert_eq!(waits[0].ends[0].1, "the flood");
    assert_eq!(waits[0].answer, None);
    assert_eq!(counts(&store), (0, 0), "nothing stands in the map for it");

    assert!(props.answer(&a, &b, true).unwrap());
    assert_eq!(counts(&store), (2, 1));
    let g = Graph::new(&store).unwrap();
    let e = &g.edges_among(&[a.clone(), b.clone()]).unwrap()[0];
    assert!(e.reason.as_str().starts_with("You said yes"));
    assert_eq!(e.evidence_ids.len(), 1);
    assert_eq!(props.to_check().unwrap()[0].answer, Some(true));

    // A map that reads the document again takes back nothing of it while its words stand there, at
    // whatever place, and all of it once they are gone.
    let parts = props.person_parts("d1", DOC).unwrap();
    assert_eq!(parts.len(), 1);
    g.retract_stale("d1", &parts).unwrap();
    assert_eq!(counts(&store), (2, 1));
    let moved = format!("A line put before. {DOC}");
    let parts = props.person_parts("d1", &moved).unwrap();
    assert!(parts.is_empty());
    g.retract_stale("d1", &parts).unwrap();
    assert_eq!(counts(&store), (0, 0));
    let find = |doc: &str, words: &str| {
        (doc == "d1")
            .then(|| moved.find(words))
            .flatten()
            .map(|b| moved[..b].chars().count())
    };
    assert_eq!(props.write_answers(find).unwrap(), 1);
    assert_eq!(counts(&store), (2, 1));
    assert_eq!(props.person_parts("d1", &moved).unwrap().len(), 1);
    assert_eq!(props.write_answers(|_, _| None).unwrap(), 0);

    // Taken back, it waits again and leaves nothing behind.
    props.unanswer(&a, &b).unwrap();
    assert_eq!(counts(&store), (0, 0));
    assert_eq!(props.to_check().unwrap()[0].answer, None);
}

#[test]
fn a_no_keeps_the_cause_out_whatever_a_model_says_later() {
    let (_d, store) = temp_project("answers-no").unwrap();
    offer(&store, "i1", Speaker::Named);
    let props = Proposals::open(&store).unwrap();
    let (a, b) = ends();
    assert!(props.answer(&a, &b, false).unwrap());
    assert_eq!(props.to_check().unwrap()[0].answer, Some(false));
    assert_eq!(
        offer(&store, "i2", Speaker::Source),
        Kept::Held(Why::TurnedDown)
    );
    assert_eq!(counts(&store), (0, 0));
    // Taken back, the next passage that states it writes it, and nothing is left to check.
    props.unanswer(&a, &b).unwrap();
    assert_eq!(offer(&store, "i3", Speaker::Source), Kept::Written);
    assert_eq!(counts(&store), (2, 1));
    assert!(props.to_check().unwrap().is_empty());
    // An answer to a cause that does not wait is none.
    assert!(!props.answer(&b, &a, true).unwrap());
}

#[test]
fn a_yes_taken_back_leaves_what_a_passage_wrote() {
    let (_d, store) = temp_project("answers-both").unwrap();
    offer(&store, "i1", Speaker::Named);
    let props = Proposals::open(&store).unwrap();
    let (a, b) = ends();
    props.answer(&a, &b, true).unwrap();
    assert_eq!(offer(&store, "i2", Speaker::Source), Kept::Written);
    props.unanswer(&a, &b).unwrap();
    let left: Vec<String> = Graph::new(&store)
        .unwrap()
        .edges_among(&[a, b])
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(left, ["CAUSED"]);
}
