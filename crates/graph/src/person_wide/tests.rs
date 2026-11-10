//! Story S048: Shared projects feed the person-wide graph (E07-Ingest-and-Graph.md).

use super::*;
use crate::{NewEdge, NewEvidence, NewNode, Reason};
use cc_store::testing::TempDir;
use cc_store::{DataDir, Key, ProjectStore};

struct Fixture {
    _t: TempDir,
    person: PersonStore,
}

fn fixture(name: &str) -> Fixture {
    let t = TempDir::new(name).expect("temp");
    let dir = DataDir::new(t.path().join("data"));
    let person = PersonStore::open(&dir, &Key::generate(), &[7; 32]).expect("person");
    Fixture { _t: t, person }
}

impl Fixture {
    fn project(&self, name: &str) -> (String, ProjectStore) {
        let p = self.person.create_project(name).expect("made");
        let store = self.person.open_project(&p.id, "a test").expect("open");
        (p.id, store)
    }
}

fn ev(doc: &str, snippet: &str) -> NewEvidence {
    NewEvidence {
        doc_id: doc.into(),
        start: 0,
        end: snippet.chars().count(),
        snippet: snippet.into(),
    }
}

/// A supplier and who runs it, as one project's documents tell it.
fn supplier(store: &ProjectStore, company: &str, head: &str, doc: &str) -> (NodeId, NodeId) {
    let g = Graph::new(store).expect("graph");
    let quote = format!("{head} runs {company}");
    let org = g
        .add_node(NewNode::new("ORGANISATION", company).with_evidence(ev(doc, &quote)))
        .expect("company");
    let person = g
        .add_node(NewNode::new("PERSON", head).with_evidence(ev(doc, &quote)))
        .expect("head");
    g.add_edge(NewEdge {
        from: person.clone(),
        kind: "PART_OF".into(),
        to: org.clone(),
        reason: Reason::new("the source says who runs it").expect("reason"),
        deterministic: false,
        evidence: vec![ev(doc, &quote)],
    })
    .expect("link");
    (org, person)
}

fn feed(pw: &PersonWide<'_>, project: &str, store: &ProjectStore) -> PwCounts {
    let given = Graph::new(store)
        .expect("graph")
        .contribution()
        .expect("read");
    pw.replace(project, &given).expect("fed")
}

fn at(project: &str, id: &NodeId) -> PwRef {
    PwRef::new(project, id.clone())
}

/// A judge that always gives `p`, counting how often it was asked.
fn always(
    p: f64,
    asked: &std::cell::Cell<usize>,
) -> impl AsyncFn(&str, &str, &str) -> std::result::Result<f64, Entry> + '_ {
    async move |_q: &str, _a: &str, _b: &str| {
        asked.set(asked.get() + 1);
        Ok(p)
    }
}

#[test]
fn a_project_gives_its_things_links_and_evidence_with_itself_as_provenance_and_takes_them_back() {
    let f = fixture("pw-feed");
    let (one, one_store) = f.project("One");
    let (two, two_store) = f.project("Two");
    let (org, head) = supplier(&one_store, "Brackwater Ltd", "Helen Okafor", "d1");
    supplier(&two_store, "Saltmere Mills", "Tomas Reyes", "d9");
    let pw = PersonWide::open(&f.person).expect("open");

    let fed = feed(&pw, &one, &one_store);
    assert_eq!(
        fed,
        PwCounts {
            nodes: 2,
            edges: 1,
            evidence: 1
        }
    );
    feed(&pw, &two, &two_store);
    assert_eq!(
        pw.feeding().expect("feeding").len(),
        2,
        "each project is held under its own id"
    );

    // Each thing, link and quote names the project it came from.
    let found = pw.named("brackwater ltd").expect("named");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].at, at(&one, &org));
    assert_eq!(found[0].kind, "ORGANISATION");
    let links = pw.links_of(&at(&one, &org)).expect("links");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].project, one);
    assert_eq!(links[0].edge.from, head);
    assert_eq!(links[0].edge.reason.as_str(), "the source says who runs it");
    let quotes = pw
        .evidence(&one, &links[0].edge.evidence_ids)
        .expect("evidence");
    assert_eq!(quotes.len(), 1);
    assert_eq!(quotes[0].doc_id, "d1");
    assert_eq!(quotes[0].snippet, "Helen Okafor runs Brackwater Ltd");
    assert!(
        pw.evidence(&two, &links[0].edge.evidence_ids)
            .expect("evidence")
            .is_empty(),
        "a quote is read under the project that gave it"
    );

    // Feeding again replaces what the project gave, never doubles it.
    assert_eq!(feed(&pw, &one, &one_store), fed);

    // Taking the project out leaves the other's facts alone.
    assert_eq!(pw.remove(&one).expect("removed"), fed);
    assert!(pw.named("brackwater ltd").expect("named").is_empty());
    assert!(pw.node(&at(&one, &org)).expect("node").is_none());
    assert!(pw.links_of(&at(&one, &org)).expect("links").is_empty());
    assert!(
        pw.evidence(&one, &links[0].edge.evidence_ids)
            .expect("evidence")
            .is_empty()
    );
    assert_eq!(pw.named("Saltmere Mills").expect("named").len(), 1);
    let left = pw.feeding().expect("feeding");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].0, two);
    assert_eq!(pw.remove(&one).expect("again"), PwCounts::default());
    // What was taken out is overwritten in the file, not left in a freed page.
    let rows = f
        .person
        .db()
        .rows("PRAGMA secure_delete", &[])
        .expect("pragma");
    assert_eq!(rows[0].int(0).expect("on"), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn a_sure_match_is_joined_with_its_probability_in_the_reason_and_an_unsure_one_is_listed() {
    let f = fixture("pw-join");
    let (one, one_store) = f.project("One");
    let (two, two_store) = f.project("Two");
    let (org_one, head_one) = supplier(&one_store, "Brackwater Ltd", "Helen Okafor", "d1");
    let (org_two, head_two) = supplier(&two_store, "Brackwater", "Dr Helen Okafor", "d9");
    let pw = PersonWide::open(&f.person).expect("open");
    feed(&pw, &one, &one_store);
    feed(&pw, &two, &two_store);

    // The judge is sure of the companies and not of the people.
    let seen = std::cell::RefCell::new(Vec::new());
    let judge = async |q: &str, a: &str, b: &str| -> std::result::Result<f64, Entry> {
        assert_eq!(q, PERSON_WIDE_QUESTION);
        seen.borrow_mut().push((a.to_string(), b.to_string()));
        Ok(if a.contains("organisation") {
            0.97
        } else {
            0.55
        })
    };
    let report = pw
        .join(&judge, "System One", PERSON_WIDE_LINE, PERSON_WIDE_PAIR_CAP)
        .await
        .expect("joined");
    assert_eq!((report.judged, report.waiting), (2, 0));
    assert!(report.failures.is_empty());
    // What the judge read of each: its name and kind, a link and a quote, and no project's name.
    let seen = seen.into_inner();
    assert!(
        seen.iter().any(|(a, b)| a
            == "\"Brackwater Ltd\" (organisation). Links: Helen Okafor part of it. Source says: \"Helen Okafor runs Brackwater Ltd\"."
            || b
                == "\"Brackwater Ltd\" (organisation). Links: Helen Okafor part of it. Source says: \"Helen Okafor runs Brackwater Ltd\"."),
        "{seen:?}"
    );

    assert_eq!(report.linked.len(), 1);
    let joined = &report.linked[0];
    let ends = [joined.a.at.clone(), joined.b.at.clone()];
    assert!(ends.contains(&at(&one, &org_one)) && ends.contains(&at(&two, &org_two)));
    assert_eq!(joined.probability, Some(0.97));
    assert!(
        joined
            .reason
            .starts_with("judged the same organisation by System One: "),
        "{}",
        joined.reason
    );
    assert!(
        joined.reason.ends_with(
            "(probability 0.97; matched on \"brackwater\", the name of the first and the name without its title or company suffix of the second)"
        ) || joined.reason.ends_with(
            "(probability 0.97; matched on \"brackwater\", the name without its title or company suffix of the first and the name of the second)"
        ),
        "{}",
        joined.reason
    );
    assert_eq!(pw.merges().expect("merges"), report.linked);

    // The two are one identity, and what both projects know of it is read together.
    let class = pw.identity(&at(&one, &org_one)).expect("identity");
    assert_eq!(class.len(), 2);
    assert!(class.contains(&at(&two, &org_two)));
    let links = pw.links_of(&at(&two, &org_two)).expect("links");
    let from: Vec<&str> = links.iter().map(|l| l.project.as_str()).collect();
    assert!(from.contains(&one.as_str()) && from.contains(&two.as_str()));

    // The people are listed for the person, with the probability, and are not one.
    assert_eq!(report.unsure.len(), 1);
    let listed = pw.unsure().expect("unsure");
    assert_eq!(listed, report.unsure);
    assert_eq!(listed[0].probability, 0.55);
    let ends = [listed[0].a.at.clone(), listed[0].b.at.clone()];
    assert!(ends.contains(&at(&one, &head_one)) && ends.contains(&at(&two, &head_two)));
    assert_eq!(
        pw.identity(&at(&one, &head_one)).expect("identity"),
        vec![at(&one, &head_one)]
    );

    // A second pass asks nothing again: one pair is joined, the other waits for the person.
    let asked = std::cell::Cell::new(0);
    let again = pw
        .join(always(0.99, &asked), "System One", PERSON_WIDE_LINE, 10)
        .await
        .expect("again");
    assert_eq!((asked.get(), again.judged), (0, 0));

    // The person confirms the listed pair: it is joined, saying so, and leaves the list.
    let confirmed = pw
        .confirm(&at(&two, &head_two), &at(&one, &head_one))
        .expect("confirmed");
    assert!(
        confirmed.reason.starts_with("confirmed by you: ")
            && confirmed
                .reason
                .contains("the judge's probability was 0.55"),
        "{}",
        confirmed.reason
    );
    assert!(pw.unsure().expect("unsure").is_empty());
    assert_eq!(
        pw.identity(&at(&one, &head_one)).expect("identity").len(),
        2
    );
}

#[tokio::test(flavor = "current_thread")]
async fn an_undone_merge_is_never_proposed_again_even_after_the_project_leaves_and_returns() {
    let f = fixture("pw-undone");
    let (one, one_store) = f.project("One");
    let (two, two_store) = f.project("Two");
    let (org_one, _) = supplier(&one_store, "Brackwater", "Helen Okafor", "d1");
    let (org_two, _) = supplier(&two_store, "Brackwater", "Tomas Reyes", "d9");
    let pw = PersonWide::open(&f.person).expect("open");
    feed(&pw, &one, &one_store);
    feed(&pw, &two, &two_store);
    let (a, b) = (at(&one, &org_one), at(&two, &org_two));

    let asked = std::cell::Cell::new(0);
    let report = pw
        .join(always(0.95, &asked), "System One", PERSON_WIDE_LINE, 10)
        .await
        .expect("joined");
    assert_eq!((asked.get(), report.linked.len()), (1, 1));

    // Undone: the link goes, and the pair is not put forward again.
    assert!(pw.undo(&b, &a).expect("undone"));
    assert!(pw.merges().expect("merges").is_empty());
    assert_eq!(pw.identity(&a).expect("identity"), vec![a.clone()]);
    assert!(pw.pairs(10).expect("pairs").0.is_empty());
    let again = pw
        .join(always(0.99, &asked), "System One", PERSON_WIDE_LINE, 10)
        .await
        .expect("again");
    assert_eq!(
        (asked.get(), again.judged),
        (1, 0),
        "the judge is not asked"
    );
    assert!(!pw.undo(&a, &b).expect("nothing left to undo"));

    // The project leaves (marked Private, say) and comes back: still not proposed, and nothing
    // readable of the pair was kept meanwhile.
    pw.remove(&one).expect("removed");
    let kept = f
        .person
        .db()
        .rows("SELECT pair FROM pw_undone", &[])
        .expect("rows");
    assert_eq!(kept.len(), 1);
    let digest = kept[0].text(0).expect("digest");
    assert!(digest.len() == 64 && !digest.contains("brackwater") && !digest.contains(&one));
    feed(&pw, &one, &one_store);
    assert!(pw.pairs(10).expect("pairs").0.is_empty());
    let back = pw
        .join(always(0.99, &asked), "System One", PERSON_WIDE_LINE, 10)
        .await
        .expect("back");
    assert_eq!((asked.get(), back.judged), (1, 0));

    // A rejected unsure pair is remembered the same way.
    let (head_one, head_two) = {
        let g1 = Graph::new(&one_store).expect("graph");
        let g2 = Graph::new(&two_store).expect("graph");
        (
            g1.add_node(NewNode::new("PERSON", "Ana Petrova"))
                .expect("one"),
            g2.add_node(NewNode::new("PERSON", "Ana Petrova"))
                .expect("two"),
        )
    };
    feed(&pw, &one, &one_store);
    feed(&pw, &two, &two_store);
    let report = pw
        .join(always(0.4, &asked), "System One", PERSON_WIDE_LINE, 10)
        .await
        .expect("unsure");
    assert_eq!((asked.get(), report.unsure.len()), (2, 1));
    assert!(
        pw.undo(&at(&one, &head_one), &at(&two, &head_two))
            .expect("rejected")
    );
    assert!(pw.unsure().expect("unsure").is_empty());
    assert!(pw.pairs(10).expect("pairs").0.is_empty());

    // Only the person joins what they parted.
    let rejoined = pw.confirm(&a, &b).expect("joined by the person");
    assert_eq!(rejoined.probability, None);
    assert!(
        rejoined.reason.starts_with("joined by you: "),
        "{}",
        rejoined.reason
    );
    assert_eq!(pw.identity(&a).expect("identity").len(), 2);
}

#[tokio::test(flavor = "current_thread")]
async fn only_things_of_one_kind_in_two_projects_are_put_forward_and_a_failed_answer_is_asked_again()
 {
    let f = fixture("pw-pairs");
    let (one, one_store) = f.project("One");
    let (two, two_store) = f.project("Two");
    {
        let g = Graph::new(&one_store).expect("graph");
        g.add_node(NewNode::new("PERSON", "Halvey")).expect("p");
        // The same name twice in one project is that project's own to join.
        g.add_node(NewNode::new("ORGANISATION", "Halvey Ltd"))
            .expect("o");
        g.add_node(NewNode::new("ORGANISATION", "Halvey"))
            .expect("o");
        g.add_node(NewNode::new("EVENT", "The launch")).expect("e");
        g.add_node(NewNode::new("PERSON", "J. Castell").with_alias("Jo Castell"))
            .expect("p");
    }
    {
        let g = Graph::new(&two_store).expect("graph");
        g.add_node(NewNode::new("PLACE", "Halvey")).expect("pl");
        g.add_node(NewNode::new("EVENT", "The launch")).expect("e");
        g.add_node(NewNode::new("PERSON", "Jo Castell")).expect("p");
    }
    let pw = PersonWide::open(&f.person).expect("open");
    feed(&pw, &one, &one_store);
    feed(&pw, &two, &two_store);

    // Only the person named by another name in one project meets the other's: a place is no person,
    // and an event is not put forward.
    let (pairs, waiting) = pw.pairs(10).expect("pairs");
    assert_eq!(waiting, 0);
    assert_eq!(pairs.len(), 1, "{pairs:?}");
    assert_eq!(pairs[0].a.kind, "PERSON");
    let names = [pairs[0].a.name.as_str(), pairs[0].b.name.as_str()];
    assert!(names.contains(&"J. Castell") && names.contains(&"Jo Castell"));
    assert!(
        pairs[0].matched.contains("another name"),
        "{}",
        pairs[0].matched
    );
    let with_alias = if pairs[0].a.name == "J. Castell" {
        &pairs[0].a_summary
    } else {
        &pairs[0].b_summary
    };
    assert_eq!(
        with_alias,
        "\"J. Castell\" (person). Also called: Jo Castell."
    );

    // A judge that cannot answer leaves the pair to be asked again.
    let failing = async |_: &str, _: &str, _: &str| -> std::result::Result<f64, Entry> {
        Err(Entry::new(
            "test/unanswered",
            "No answer came.",
            "Try again.",
        ))
    };
    let report = pw
        .join(&failing, "System One", PERSON_WIDE_LINE, 10)
        .await
        .expect("ran");
    assert_eq!(report.judged, 0);
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].ends_with(": No answer came."));
    assert_eq!(pw.pairs(10).expect("pairs").0.len(), 1);

    // Past the cap a pair waits and is said to.
    assert_eq!(pw.pairs(0).expect("pairs"), (Vec::new(), 1));

    // Two of one project, or of two kinds, are refused when the person joins them.
    let mercer = at(&one, &NodeId::of("ORGANISATION", "Halvey"));
    let e = pw
        .confirm(
            &mercer,
            &at(&one, &NodeId::of("ORGANISATION", "Halvey Ltd")),
        )
        .expect_err("one project");
    assert!(matches!(e, GraphError::NotAcrossProjects));
    let e = pw
        .confirm(&mercer, &at(&two, &NodeId::of("PLACE", "Halvey")))
        .expect_err("two kinds");
    assert!(matches!(e, GraphError::SameAsAcrossKinds(..)));
    let e = pw
        .confirm(&mercer, &at(&two, &NodeId::of("ORGANISATION", "Nobody")))
        .expect_err("not there");
    assert!(matches!(e, GraphError::NoSuchNode(_)));
}

#[tokio::test(flavor = "current_thread")]
async fn a_join_goes_when_a_new_reading_no_longer_holds_what_it_joined() {
    let f = fixture("pw-reread");
    let (one, one_store) = f.project("One");
    let (two, two_store) = f.project("Two");
    let (org_one, _) = supplier(&one_store, "Brackwater", "Helen Okafor", "d1");
    let (org_two, _) = supplier(&two_store, "Brackwater", "Tomas Reyes", "d9");
    let pw = PersonWide::open(&f.person).expect("open");
    feed(&pw, &one, &one_store);
    feed(&pw, &two, &two_store);
    let asked = std::cell::Cell::new(0);
    pw.join(always(0.95, &asked), "System One", PERSON_WIDE_LINE, 10)
        .await
        .expect("joined");
    assert_eq!(pw.merges().expect("merges").len(), 1);

    // The second project's document is gone from its folder, and its map forgot what it held up.
    Graph::new(&two_store)
        .expect("graph")
        .retract_document("d9")
        .expect("retracted");
    assert_eq!(feed(&pw, &two, &two_store), PwCounts::default());
    assert!(pw.merges().expect("merges").is_empty());
    assert!(pw.node(&at(&two, &org_two)).expect("node").is_none());
    assert_eq!(
        pw.identity(&at(&one, &org_one)).expect("identity"),
        vec![at(&one, &org_one)]
    );
}
