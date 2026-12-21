//! The skim with a scripted decision model (S362): one request a passage, a card with every field,
//! nothing asked twice, "unknown" where nothing was supplied to compare, a changed source dropping its
//! cards, a failed skim leaving none, and the store's change with its way back. Every file is made up.

use super::*;
use cc_ingest::map_folder;
use cc_store::testing::{TempDir, temp_project};
use std::cell::RefCell;

const DECISION: &str = "Helen Okafor decided on 24 February to postpone the opening, because the glass furnace had failed.";
const CONTENTS: &str = "Contents. See also. Back to top.";
const CASES: &str = "The display cases arrive on 27 March.";

fn project() -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new("reader-folder").unwrap();
    for (name, text) in [
        ("decision.md", DECISION),
        ("contents.md", CONTENTS),
        ("cases.md", CASES),
    ] {
        std::fs::write(folder.path().join(name), text).unwrap();
    }
    let (data, store) = temp_project("reader").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    (folder, data, store)
}

const BY: SkimBy<'static> = SkimBy {
    model: "decider:test",
    digest: "",
    host: "a mock, not the model",
    retries: 1,
    at_once: 2,
    only: None,
    novelty: true,
};

/// A scripted decision model: every question answered, a contents list low and the rest high. It
/// keeps each request it was sent.
fn scripted(
    sent: &RefCell<Vec<(String, Vec<SkimAsk>)>>,
) -> impl AsyncFn(&str, &[SkimAsk], &str) -> Result<SkimSaid, Entry> + '_ {
    async move |state: &str, asks: &[SkimAsk], _revision: &str| {
        sent.borrow_mut().push((state.to_string(), asks.to_vec()));
        let low = state.contains("Contents.");
        Ok(SkimSaid::Answers(
            asks.iter()
                .map(|q| {
                    let v = match q.name.as_str() {
                        "neighbours" | "unnamed" | "deep" | "contradicts" => 0.1,
                        "topic_CAUSED" if !low => 0.8,
                        n if n.starts_with("topic_") => 0.2,
                        _ if low => 0.1,
                        _ => 0.9,
                    };
                    (q.name.clone(), v)
                })
                .collect(),
        ))
    }
}

fn every_doc(store: &ProjectStore) -> BTreeSet<String> {
    cc_ingest::documents(store)
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect()
}

/// S362, criteria 3 and 4: one request a passage holds the whole bundle, each question with its own
/// instructions and the passage in the state; a card is kept for each passage with every field of
/// the Reader page; and a second skim asks nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_passage_is_skimmed_in_one_request_and_its_card_is_kept() {
    let (_f, _d, store) = project();
    let ontology = Ontology::base();
    let sent = RefCell::new(Vec::new());
    let mut told = Vec::new();
    let r = skim(
        &store,
        &ontology,
        BY,
        &every_doc(&store),
        scripted(&sent),
        |done, total| told.push((done, total)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(
        r,
        SkimReport {
            asked: 3,
            total: 3,
            ..SkimReport::default()
        }
    );
    assert_eq!(told.last(), Some(&(3, 3)));
    let sent_now = sent.borrow().clone();
    assert_eq!(sent_now.len(), 3, "one request a passage");
    let (state, asks) = sent_now
        .iter()
        .find(|(s, _)| s.contains("Helen Okafor"))
        .expect("the decision");
    assert_eq!(
        state,
        &format!("Document: decision.md\n\nPassage:\n{DECISION}"),
        "the state is where the passage is and the passage itself"
    );
    let names: Vec<&str> = asks.iter().map(|q| q.name.as_str()).collect();
    for name in [
        "worth",
        "causal",
        "importance",
        "subject",
        "neighbours",
        "unnamed",
        "deep",
        "topic_CAUSED",
        "topic_DECIDED",
    ] {
        assert!(names.contains(&name), "{name} of {names:?}");
    }
    assert!(
        !names.iter().any(|n| n.starts_with("topic_SAME_AS")),
        "bookkeeping links are no topic"
    );
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "each question has its own name");
    assert!(asks.iter().all(|q| !q.instructions.trim().is_empty()));
    assert!(matches!(
        &asks.iter().find(|q| q.name == "importance").unwrap().kind,
        AskKind::Levels(levels) if levels.len() == 4
    ));

    let kept = cards(&store, None).unwrap();
    assert_eq!(kept.len(), 3);
    let card = kept
        .iter()
        .find(|c| c.chunk_id.starts_with(&cc_ingest::doc_id("decision.md")))
        .expect("its card");
    let doc = cc_ingest::documents(&store)
        .unwrap()
        .into_iter()
        .find(|d| d.path == "decision.md")
        .unwrap();
    assert_eq!(card.doc_id, doc.id);
    assert_eq!(
        card.revision,
        format!("{}:1", doc.sha256),
        "the source's revision"
    );
    assert_eq!(
        card.preview.len(),
        1,
        "the passage holds its document's opening"
    );
    assert_eq!(card.topics.get("CAUSED"), Some(&800));
    assert_eq!(card.topics.get("DECIDED"), Some(&200));
    assert_eq!(
        (card.worth, card.causal, card.importance, card.subject),
        (900, 900, 900, 900)
    );
    assert_eq!((card.neighbours, card.unnamed, card.deep), (100, 100, 100));
    assert_eq!(card.next, Next::Closely("it looks causal (0.90)".into()));
    assert_eq!(
        (card.by.model.as_str(), card.by.host.as_str()),
        ("decider:test", "a mock, not the model")
    );
    assert_eq!(card.by.ontology, crate::prompt_version(&ontology));
    assert!(card.by.at > 0, "when");
    let contents = kept
        .iter()
        .find(|c| c.chunk_id.starts_with(&cc_ingest::doc_id("contents.md")))
        .unwrap();
    assert_eq!(
        contents.next,
        Next::Deferred(
            "the skim scored it low: cause 0.10, worth recording 0.10, importance 0.10".into()
        )
    );

    // The gate's question was one of the bundle's: its answer is where the gate keeps its own, so
    // the person's labels still draw its line.
    let gate = crate::gate_state(&store, BY.model).unwrap();
    let mut yes: Vec<u16> = gate.passages.iter().map(|p| p.yes).collect();
    yes.sort();
    assert_eq!(yes, [100, 900, 900]);

    // Nothing is asked twice.
    let again = skim(
        &store,
        &ontology,
        BY,
        &every_doc(&store),
        scripted(&sent),
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((again.asked, again.already), (0, 3));
    assert_eq!(sent.borrow().len(), 3);
    // What a passage scored for one question is kept apart, and reused only for that question.
    keep_relevance(
        &store,
        &card.chunk_id,
        "Why did the opening slip?",
        0.82,
        BY.model,
    )
    .unwrap();
    assert_eq!(
        relevance_for(&store, &card.chunk_id, "Why did the opening slip?").unwrap(),
        Some(820)
    );
    assert_eq!(
        relevance_for(&store, &card.chunk_id, "When do the cases arrive?").unwrap(),
        None
    );
}

/// S362, criterion 4, and S363, criterion 6: with nothing to compare against, whether a passage is
/// new, contradicts or closes a gap is "unknown", set by code and never asked. Once the graph holds
/// something the passage names, the three are asked, alone, of a passage still to be read; they are
/// not asked again while the graph and the categories stay as they were, and are asked again once
/// either changes.
#[tokio::test(flavor = "current_thread")]
async fn what_is_new_is_unknown_with_nothing_to_compare_and_asked_again_when_the_graph_changes() {
    let (_f, _d, store) = project();
    let ontology = Ontology::base();
    let sent = RefCell::new(Vec::new());
    let unread = every_doc(&store);
    let run = async || {
        skim(
            &store,
            &ontology,
            BY,
            &unread,
            scripted(&sent),
            |_, _| {},
            &|| false,
        )
        .await
        .unwrap()
    };
    run().await;
    for (_, asks) in sent.borrow().iter() {
        assert!(
            !asks
                .iter()
                .any(|q| ["new", "contradicts", "gap"].contains(&q.name.as_str()))
        );
    }
    for card in cards(&store, None).unwrap() {
        assert_eq!(
            (card.new, card.contradicts, card.gap, card.known_as_of),
            (Known::Unknown, Known::Unknown, Known::Unknown, None)
        );
    }
    // The graph learns of a thing the decision names.
    let graph = Graph::with_ontology(&store, ontology.clone()).unwrap();
    graph
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .unwrap();
    sent.borrow_mut().clear();
    let r = run().await;
    assert_eq!((r.asked, r.already, r.novelty_again), (0, 3, 1));
    let sent_now = sent.borrow().clone();
    assert_eq!(sent_now.len(), 1, "only the passage that names it is asked");
    let (state, asks) = &sent_now[0];
    assert!(
        state.starts_with("Already recorded:\n- person: Helen Okafor\n\nDocument: decision.md")
    );
    assert_eq!(
        asks.iter().map(|q| q.name.as_str()).collect::<Vec<_>>(),
        ["new", "contradicts", "gap"],
        "the three alone"
    );
    let card = cards(&store, Some(&cc_ingest::doc_id("decision.md")))
        .unwrap()
        .remove(0);
    assert_eq!(
        (card.new, card.contradicts, card.gap),
        (Known::Scored(900), Known::Scored(100), Known::Scored(900))
    );
    assert_eq!(
        card.known_as_of,
        Some(known_stamp(&store, &ontology).unwrap())
    );
    assert_eq!(card.causal, 900, "the rest of the card stands");
    // The same graph and categories: not asked again.
    run().await;
    assert_eq!(sent.borrow().len(), 1);
    // The graph changes: asked again. A document already read is not.
    graph
        .add_node(cc_graph::NewNode::new("PERSON", "Claire Mendes"))
        .unwrap();
    let none = BTreeSet::new();
    skim(
        &store,
        &ontology,
        BY,
        &none,
        scripted(&sent),
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(
        sent.borrow().len(),
        1,
        "a passage already read is not asked again"
    );
    assert_eq!(run().await.novelty_again, 1);
    assert_eq!(sent.borrow().len(), 2);
}

/// S362, criterion 3: a changed source drops its cards, and the others stand.
#[tokio::test(flavor = "current_thread")]
async fn a_changed_source_drops_its_cards() {
    let (folder, _d, store) = project();
    let ontology = Ontology::base();
    let sent = RefCell::new(Vec::new());
    let unread = every_doc(&store);
    skim(
        &store,
        &ontology,
        BY,
        &unread,
        scripted(&sent),
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    std::fs::write(
        folder.path().join("cases.md"),
        "The display cases arrive on 3 April, a week late.",
    )
    .unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    let rows = store
        .db()
        .rows("SELECT doc_id FROM skim_card ORDER BY doc_id", &[])
        .unwrap();
    let left: Vec<String> = rows
        .iter()
        .map(|r| r.text(0).unwrap().to_string())
        .collect();
    let mut expected = vec![
        cc_ingest::doc_id("decision.md"),
        cc_ingest::doc_id("contents.md"),
    ];
    expected.sort();
    assert_eq!(
        left, expected,
        "the changed source's card is gone from the store"
    );
    let r = skim(
        &store,
        &ontology,
        BY,
        &unread,
        scripted(&sent),
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((r.asked, r.already), (1, 2), "only the new text is skimmed");
    assert!(sent.borrow().last().unwrap().0.contains("3 April"));
}

/// A skim that fails is tried again within its retries; one that still fails, a reply that leaves a
/// question out, and a passage longer than the model reads leave no card, so each is read closely. A
/// stop is asked before each request.
#[tokio::test(flavor = "current_thread")]
async fn a_failed_skim_leaves_no_card_and_a_stop_is_heeded() {
    let (_f, _d, store) = project();
    let ontology = Ontology::base();
    let unread = every_doc(&store);
    let tries = RefCell::new(BTreeMap::<String, usize>::new());
    let flaky = async |state: &str, asks: &[SkimAsk], _revision: &str| -> Result<SkimSaid, Entry> {
        let key = state.lines().next().unwrap_or_default().to_string();
        let n = {
            let mut t = tries.borrow_mut();
            let n = t.entry(key.clone()).or_insert(0);
            *n += 1;
            *n
        };
        let all = |v: f64| SkimSaid::Answers(asks.iter().map(|q| (q.name.clone(), v)).collect());
        if key.contains("decision.md") {
            // Fails once, then answers: within its one retry.
            return if n == 1 {
                Err(Entry::new(
                    "models/bad-answer",
                    "A reply failed its checks.",
                    "Try again.",
                ))
            } else {
                Ok(all(0.9))
            };
        }
        if key.contains("cases.md") {
            return Err(Entry::new(
                "models/bad-answer",
                "A reply failed its checks.",
                "Try again.",
            ));
        }
        // A reply with one answer missing.
        Ok(SkimSaid::Answers(
            asks.iter().skip(1).map(|q| (q.name.clone(), 0.1)).collect(),
        ))
    };
    let r = skim(&store, &ontology, BY, &unread, &flaky, |_, _| {}, &|| false)
        .await
        .unwrap();
    assert_eq!((r.asked, r.failed, r.too_long), (1, 2, 0));
    assert_eq!(
        tries.borrow().get("Document: cases.md"),
        Some(&2),
        "one retry, no more"
    );
    assert_eq!(cards(&store, None).unwrap().len(), 1);
    let long = async |_: &str, _: &[SkimAsk], _: &str| Ok::<_, Entry>(SkimSaid::TooLong);
    let r = skim(&store, &ontology, BY, &unread, &long, |_, _| {}, &|| false)
        .await
        .unwrap();
    assert_eq!((r.asked, r.already, r.too_long), (0, 1, 2));
    let never = async |_: &str, _: &[SkimAsk], _: &str| -> Result<SkimSaid, Entry> {
        panic!("asked after a stop")
    };
    let r = skim(&store, &ontology, BY, &unread, &never, |_, _| {}, &|| true)
        .await
        .unwrap();
    assert!(r.stopped);
}

fn card_scoring(causal: u16, worth: u16, importance: u16) -> SkimCard {
    SkimCard {
        chunk_id: "d.0".into(),
        doc_id: "d".into(),
        revision: "r:1".into(),
        preview: Vec::new(),
        topics: BTreeMap::new(),
        worth,
        causal,
        importance,
        subject: 500,
        new: Known::Unknown,
        contradicts: Known::Unknown,
        gap: Known::Unknown,
        known_as_of: None,
        neighbours: 0,
        unnamed: 0,
        deep: 0,
        next: Next::Closely(String::new()),
        by: SkimmedBy {
            ontology: "o".into(),
            model: "m".into(),
            host: "h".into(),
            at: 0,
            key: String::new(),
        },
    }
}

/// A passage is low only when it is low on cause, worth and importance together and nothing else
/// speaks for it; in between, or with a sign that it matters, it is read.
#[test]
fn a_passage_is_low_only_when_every_sign_is_low() {
    assert!(next_of(&card_scoring(100, 100, 100)).is_low());
    assert!(next_of(&card_scoring(299, 299, 399)).is_low());
    assert_eq!(
        next_of(&card_scoring(300, 100, 100)),
        Next::Closely("the skim was not sure it is low".into())
    );
    assert!(!next_of(&card_scoring(100, 300, 100)).is_low());
    assert!(!next_of(&card_scoring(100, 100, 400)).is_low());
    assert_eq!(
        next_of(&card_scoring(100, 100, 700)),
        Next::Closely("it looks important (0.70)".into())
    );
    let mut c = card_scoring(100, 100, 100);
    c.contradicts = Known::Scored(600);
    assert_eq!(
        next_of(&c),
        Next::Closely("it may contradict what is recorded".into())
    );
    let mut c = card_scoring(100, 100, 100);
    c.deep = 700;
    assert_eq!(next_of(&c), Next::Closely("it is dense".into()));
    let mut c = card_scoring(900, 100, 100);
    c.neighbours = 800;
    assert_eq!(
        next_of(&c),
        Next::Neighbours("it looks causal (0.90), and it needs the passages beside it".into())
    );
    // Needing its neighbours does not lift a low passage.
    let mut c = card_scoring(100, 100, 100);
    c.neighbours = 900;
    assert!(next_of(&c).is_low());
}

/// Everything a project file holds of its sources: each one's parsed text and its passages.
fn sources(store: &ProjectStore) -> Vec<String> {
    let mut out = Vec::new();
    for sql in [
        "SELECT doc_id || char(0) || text || char(0) || pages FROM parsed_document ORDER BY doc_id",
        "SELECT id || char(0) || start_char || char(0) || end_char || char(0) || text FROM chunk ORDER BY id",
    ] {
        for r in store.db().rows(sql, &[]).unwrap().iter() {
            out.push(r.text(0).unwrap().to_string());
        }
    }
    out
}

fn tables(store: &ProjectStore) -> Vec<String> {
    store
        .db()
        .rows(
            "SELECT name FROM sqlite_master WHERE name LIKE 'skim_%' OR name LIKE 'reader_%' ORDER BY name",
            &[],
        )
        .unwrap()
        .iter()
        .map(|r| r.text(0).unwrap().to_string())
        .collect()
}

/// S362, criterion 5: a project made before the reader gains its tables at the first skim with no
/// source text changed, and the way back takes them away again: the file then has no table, trigger
/// or ledger row of the reader's, every source's text and passages are as they were, and the folder
/// maps and changes as it did before.
#[tokio::test(flavor = "current_thread")]
async fn a_project_made_before_the_reader_is_upgraded_and_the_way_back_loses_no_source_text() {
    let (folder, _d, store) = project();
    // As a build from before the reader left it: mapped, with the extraction's and the graph's tables,
    // none of ours.
    store.migrate(crate::MIGRATIONS).unwrap();
    store.migrate(cc_graph::MIGRATIONS).unwrap();
    assert_eq!(tables(&store), Vec::<String>::new());
    let before = sources(&store);
    assert_eq!(before.len(), 6);
    let owners = |store: &ProjectStore| -> Vec<String> {
        store
            .db()
            .rows("SELECT owner FROM store_migration ORDER BY owner", &[])
            .unwrap()
            .iter()
            .map(|r| r.text(0).unwrap().to_string())
            .collect()
    };
    let owners_before = owners(&store);
    assert!(!owners_before.contains(&"reader".to_string()));

    let ontology = Ontology::base();
    let sent = RefCell::new(Vec::new());
    let unread = every_doc(&store);
    skim(
        &store,
        &ontology,
        BY,
        &unread,
        scripted(&sent),
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(
        tables(&store),
        [
            "reader_deferred",
            "reader_key",
            "skim_card",
            "skim_card_doc",
            "skim_card_passage_gone",
            "skim_question",
            "skim_tries",
            "skim_tries_passage_gone"
        ]
    );
    assert!(owners(&store).contains(&"reader".to_string()));
    assert_eq!(
        sources(&store),
        before,
        "the upgrade changes no source text"
    );

    forget_reader(&store).unwrap();
    assert_eq!(tables(&store), Vec::<String>::new());
    assert_eq!(owners(&store), owners_before);
    assert_eq!(sources(&store), before, "the way back loses no source text");
    // The file works as it did: a changed source is read again, with nothing of the reader's there.
    std::fs::write(
        folder.path().join("cases.md"),
        "The cases arrive on 3 April.",
    )
    .unwrap();
    let report = map_folder(folder.path(), &store, |_| {}).unwrap();
    assert_eq!((report.parsed, report.unchanged), (1, 2));
    forget_reader(&store).unwrap();
}

/// S363: a project whose store has the skim's tables and not yet the queue's gains the table of
/// deferred work at its next reading, its cards kept.
#[tokio::test(flavor = "current_thread")]
async fn a_project_skimmed_before_the_queue_gains_its_table_and_keeps_its_cards() {
    let (_f, _d, store) = project();
    store.migrate(cc_graph::MIGRATIONS).unwrap();
    store.migrate(crate::MIGRATIONS).unwrap();
    // As the build that first skimmed left it: the reader's first step alone.
    store
        .migrate((READER_MIGRATIONS.0, &READER_MIGRATIONS.1[..1]))
        .unwrap();
    assert!(!tables(&store).contains(&"reader_deferred".to_string()));
    let sent = RefCell::new(Vec::new());
    skim(
        &store,
        &Ontology::base(),
        BY,
        &every_doc(&store),
        scripted(&sent),
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    assert!(tables(&store).contains(&"reader_deferred".to_string()));
    assert_eq!(cards(&store, None).unwrap().len(), 3);
    assert!(queue::deferred(&store, queue::MAP).unwrap().is_empty());
}

/// S372, criterion 2: once the decision model is said to have stopped answering, the skim asks
/// nothing more and says it was lost. The passages left have no card.
#[tokio::test(flavor = "current_thread")]
async fn a_decision_model_that_stops_answering_ends_the_skim() {
    let (_f, _d, store) = project();
    let ontology = Ontology::base();
    let unread = every_doc(&store);
    let calls = std::cell::Cell::new(0usize);
    let gone = async |_: &str, asks: &[SkimAsk], _: &str| -> Result<SkimSaid, Entry> {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            return Ok(SkimSaid::Answers(
                asks.iter().map(|q| (q.name.clone(), 0.9)).collect(),
            ));
        }
        Err(Entry::new(
            cc_catalogue::DECISION_AWAY,
            "The decision model has stopped answering, so it was not asked.",
            "Check that the model host is running.",
        ))
    };
    let r = skim(&store, &ontology, BY, &unread, &gone, |_, _| {}, &|| false)
        .await
        .unwrap();
    assert!(r.lost && !r.stopped);
    assert_eq!(r.asked, 1, "the one it answered has its card");
    assert!(r.total >= 3 && r.failed == r.total - 1, "{r:?}");
    assert_eq!(calls.get(), 2, "not tried again, and the rest never asked");
    assert_eq!(cards(&store, None).unwrap().len(), 1);
}

/// A passage whose skim fails at each of three skims is given up, as the other steps give up a
/// passage: no card, and not asked again. A skim the decision model went away from counts no try,
/// not even of the passages that failed before it went.
#[tokio::test(flavor = "current_thread")]
async fn a_passage_whose_skim_fails_at_three_skims_is_given_up() {
    let (_f, _d, store) = project();
    let ontology = Ontology::base();
    let unread = every_doc(&store);
    // The first two passages fail at both their tries, then the model goes away.
    let calls = std::cell::Cell::new(0usize);
    let away = async |_: &str, _: &[SkimAsk], _: &str| -> Result<SkimSaid, Entry> {
        calls.set(calls.get() + 1);
        if calls.get() <= 4 {
            return Err(Entry::new(
                "models/bad-answer",
                "A reply failed its checks.",
                "Try again.",
            ));
        }
        Err(Entry::new(
            cc_catalogue::DECISION_AWAY,
            "The decision model has stopped answering, so it was not asked.",
            "Check that the model host is running.",
        ))
    };
    let failing = async |_: &str, _: &[SkimAsk], _: &str| -> Result<SkimSaid, Entry> {
        Err(Entry::new(
            "models/bad-answer",
            "A reply failed its checks.",
            "Try again.",
        ))
    };
    let r = skim(&store, &ontology, BY, &unread, &away, |_, _| {}, &|| false)
        .await
        .unwrap();
    assert!(r.lost, "{r:?}");
    let total = r.total;
    for n in 1..=3 {
        let r = skim(&store, &ontology, BY, &unread, &failing, |_, _| {}, &|| {
            false
        })
        .await
        .unwrap();
        assert_eq!((r.failed, r.given_up), (total, 0), "skim {n}: {r:?}");
    }
    let never = async |_: &str, _: &[SkimAsk], _: &str| -> Result<SkimSaid, Entry> {
        panic!("a passage given up was asked again")
    };
    let r = skim(&store, &ontology, BY, &unread, &never, |_, _| {}, &|| false)
        .await
        .unwrap();
    assert_eq!((r.asked, r.failed, r.given_up), (0, 0, total), "{r:?}");
    assert!(cards(&store, None).unwrap().is_empty());
}

/// A reading in depth asks a card that stands nothing again: what is new against what is known is
/// read by the deep map's reader alone, which asks it again once that changes.
#[tokio::test(flavor = "current_thread")]
async fn a_reading_in_depth_asks_no_standing_card_what_is_new() {
    let (_f, _d, store) = project();
    let ontology = Ontology::base();
    let unread = every_doc(&store);
    let sent = RefCell::new(Vec::new());
    skim(
        &store,
        &ontology,
        BY,
        &unread,
        &scripted(&sent),
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    // What is known changes: the deep map's reader would ask the cards' three questions again.
    let graph = Graph::with_ontology(&store, ontology.clone()).unwrap();
    graph
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .unwrap();
    let depth = SkimBy {
        novelty: false,
        ..BY
    };
    let never = async |_: &str, _: &[SkimAsk], _: &str| -> Result<SkimSaid, Entry> {
        panic!("a standing card was asked again in depth")
    };
    let r = skim(
        &store,
        &ontology,
        depth,
        &unread,
        &never,
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((r.asked, r.novelty_again), (0, 0), "{r:?}");
    assert_eq!(r.already, r.total);
}

/// S390, criterion 1; S396: a card is used only under the key it was skimmed under, which moves
/// with the model's digest, its name and the skim's questions: another build of the model skims
/// every passage again, and a card under another key is not used.
#[tokio::test(flavor = "current_thread")]
async fn a_card_stands_on_its_models_digest_and_questions() {
    let (_f, _d, store) = project();
    let ontology = Ontology::base();
    let sent = RefCell::new(Vec::new());
    skim(
        &store,
        &ontology,
        BY,
        &every_doc(&store),
        scripted(&sent),
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    let first = cards(&store, None).unwrap();
    assert_eq!(first.len(), 3);
    let key = skim_key(&ontology, BY.model, BY.digest);
    assert!(first.iter().all(|c| c.by.key == key));
    assert_ne!(key, skim_key(&ontology, BY.model, "sha256:other"));
    assert_ne!(key, skim_key(&ontology, "decider:other", BY.digest));
    // Another build of the model: every passage is skimmed again, none taken as already done.
    let other = SkimBy {
        digest: "sha256:other",
        ..BY
    };
    let r = skim(
        &store,
        &ontology,
        other,
        &every_doc(&store),
        scripted(&sent),
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((r.asked, r.already), (3, 0));
    // A card kept under another key than the last skim's is not used.
    store
        .db()
        .exec(
            "UPDATE skim_card SET card = json_set(card, '$.by.key', 'old')
             WHERE rowid = (SELECT min(rowid) FROM skim_card)",
            &[],
        )
        .unwrap();
    assert_eq!(cards(&store, None).unwrap().len(), 2);
}

/// S396, criteria 3 and 4: a card kept under its key before, which held the extraction prompt and
/// the lines, is carried over to its key now: nothing is asked, and when it was skimmed stays.
#[tokio::test(flavor = "current_thread")]
async fn a_card_kept_under_its_key_before_is_carried_over_asking_nothing() {
    let (_f, _d, store) = project();
    let ontology = Ontology::base();
    let sent = RefCell::new(Vec::new());
    skim(
        &store,
        &ontology,
        BY,
        &every_doc(&store),
        scripted(&sent),
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    let key = skim_key(&ontology, BY.model, BY.digest);
    let old = old_skim_key(&ontology, BY.model, BY.digest);
    assert_ne!(key, old);
    // As a build before S396 left it.
    store
        .db()
        .exec(
            "UPDATE skim_card SET card = json_set(card, '$.by.key', ?1)",
            &[old.as_str().into()],
        )
        .unwrap();
    store
        .db()
        .exec("UPDATE reader_key SET key = ?1", &[old.as_str().into()])
        .unwrap();
    let when = |store: &ProjectStore| {
        store
            .db()
            .rows("SELECT skimmed_at FROM skim_card ORDER BY chunk_id", &[])
            .unwrap()
            .iter()
            .map(|r| r.int(0).unwrap())
            .collect::<Vec<_>>()
    };
    let before = when(&store);
    let asked = std::cell::Cell::new(0usize);
    let never = async |_: &str, _: &[SkimAsk], _: &str| -> Result<SkimSaid, Entry> {
        asked.set(asked.get() + 1);
        Err(Entry::new(
            cc_catalogue::DECISION_AWAY,
            "Not to be asked.",
            "None.",
        ))
    };
    let r = skim(
        &store,
        &ontology,
        BY,
        &every_doc(&store),
        &never,
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((r.asked, r.already, asked.get()), (0, 3, 0), "{r:?}");
    let now = cards(&store, None).unwrap();
    assert_eq!(now.len(), 3);
    assert!(now.iter().all(|c| c.by.key == key && c.next == next_of(c)));
    assert_eq!(when(&store), before);
}

/// S394: a skim is about its passage, not the facts recorded so far, so a passage keeps one subject
/// as the map grows.
#[test]
fn a_skim_is_about_its_passage_whatever_is_recorded() {
    let bare = skim_state("a.docx", Some("Plan"), &[], "The parcel was late.");
    let grown = skim_state(
        "a.docx",
        Some("Plan"),
        &["EVENT the parcel's delay".into()],
        "The parcel was late.",
    );
    assert_ne!(bare, grown);
    assert_eq!(skim_subject(&bare), skim_subject(&grown));
    assert!(skim_subject(&grown).starts_with("Document: a.docx"));
}
