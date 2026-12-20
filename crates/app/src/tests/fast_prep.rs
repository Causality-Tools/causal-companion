//! Arc F1, fast prep (ADR 0153), through the app's own map: with the `deep-map` lever off a map makes
//! each document's card by code, has System One label it, groups the topics, writes the graph from
//! the cards and the living Wiki, and asks the chat model nothing. The folder is the demo's, the
//! models stubs, and nothing here leaves this computer.

use super::*;
use crate::{Extraction, fast_prep::FastReport};
use serde_json::json;

const S1: &str = "pplx-decider-flash:4b";

fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .count()
}

fn decisions(s1: &StubServer) -> usize {
    s1.requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .count()
}

/// A Demo project mapped, its files read, with the fast map on and System One there to label, or not.
async fn fast(t: &TempDir, with_s1: bool) -> (App, ProjectEntry, StubServer, Option<StubServer>) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.set_levers(crate::Levers {
        deep_map: false,
        ..crate::Levers::default()
    });
    app.add_host(&stub.url(), true, |_| {}).await.expect("host");
    let s1 = match with_s1 {
        true => {
            let noul = |p: f64| json!({"type": "noul", "noul": p});
            let s1 = system_one_host(
                S1,
                json!({
                    "decisions": noul(0.9), "actions": noul(0.8), "dates": noul(0.7),
                    "causes": noul(0.6), "problems": noul(0.1)
                }),
            )
            .await;
            s1.answer_instructed(
                "In this document, what is",
                &json!({"type": "choice", "choice": "person",
                    "probabilities": {"person": 1.0}, "confidence": 0.9}),
            );
            app.add_host(&s1.url(), true, |_| {})
                .await
                .expect("System One host");
            Some(s1)
        }
        false => None,
    };
    let folder = demo_in(t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    let entry = app.projects().expect("list").remove(0);
    (app, entry, stub, s1)
}

async fn fast_map(app: &App, entry: &ProjectEntry) -> FastReport {
    let routes = app.routes(app.level(entry)).await.expect("routes");
    match app.extract(entry, &routes, |_| {}).await.expect("mapped") {
        Extraction::Fast(f) => *f,
        other => panic!("not a fast map: {other:?}"),
    }
}

/// S471, S473, S474, S476, S477: the fast map's steps, each timed; every document's card made and
/// labelled; the names System One typed in the graph with their places as evidence; the Wiki's pages
/// written by code. The chat model is asked nothing, and a second map of the same folder asks
/// System One nothing either.
#[tokio::test(flavor = "current_thread")]
async fn a_fast_map_makes_cards_labels_a_graph_and_a_wiki_and_asks_the_chat_model_nothing() {
    let t = TempDir::new("app-f1-fast").expect("temp");
    let (app, entry, stub, s1) = fast(&t, true).await;
    let s1 = s1.expect("System One");
    let chats_before = chats(&stub);
    let report = fast_map(&app, &entry).await;
    assert_eq!(
        chats(&stub),
        chats_before,
        "the chat model is asked nothing"
    );
    let store = app.open_project(&entry.id).expect("store");
    let documents = cc_ingest::folder_documents(&store).expect("docs").len();
    assert_eq!(report.documents, documents);
    assert!(report.carded);
    assert_eq!(report.labelled, documents, "{report:?}");
    assert_eq!(report.not_labelled, 0);
    let steps: Vec<&str> = report.steps.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(steps, ["cards", "labels", "topics", "graph", "wiki"]);
    assert!(report.timings().contains("labels "), "{}", report.timings());
    // Every card kept, labelled, its names typed.
    let kept = cc_extract::card::kept_cards(&store).expect("cards");
    assert_eq!(kept.len(), documents);
    for k in kept.values() {
        let labels = k.labels.expect("labelled");
        assert_eq!(
            labels.words(),
            ["decisions", "actions", "dates and deadlines", "causes"]
        );
    }
    let typed = kept
        .values()
        .flat_map(|k| k.kinds.clone().unwrap_or_default().into_values())
        .filter(|t| t == "PERSON")
        .count();
    assert!(typed > 0, "names typed");
    // The graph holds them, each with its place in its document.
    assert!(report.things > 0, "{report:?}");
    let graph = cc_graph::Graph::new(&store).expect("graph");
    let doc = kept.keys().next().expect("a document").clone();
    let cited = graph.cited_by_document(&doc).expect("cited");
    assert!(!cited.nodes.is_empty(), "{doc} names things in the graph");
    // The living Wiki: the overview, the timeline and a card per document.
    let codex = cc_codex::Codex::new(&store).expect("codex");
    let overview = codex
        .page(crate::living_wiki::OVERVIEW)
        .expect("page")
        .expect("overview");
    assert!(
        overview.body_md.contains(&format!("{documents} documents")),
        "{}",
        overview.body_md
    );
    assert!(
        overview
            .body_md
            .contains("## Where the decisions are, System One says")
    );
    assert!(
        codex
            .page(crate::living_wiki::TIMELINE)
            .expect("page")
            .is_some()
    );
    for id in kept.keys() {
        assert!(
            codex
                .page(&crate::living_wiki::card_path(id))
                .expect("page")
                .is_some(),
            "a card page for {id}"
        );
    }
    assert!(app.nothing_to_read(&entry).expect("read"));
    // Mapped again with nothing changed: no card made, no label asked.
    let asked = decisions(&s1);
    let again = fast_map(&app, &entry).await;
    assert!(!again.carded);
    assert_eq!(again.labelled, 0);
    assert_eq!(decisions(&s1), asked, "System One is asked nothing again");
    assert_eq!(chats(&stub), chats_before);
}

/// S474's failure state: with no System One the cards stand unlabelled, the map says why, and the
/// dates and amounts they name still reach the graph.
#[tokio::test(flavor = "current_thread")]
async fn with_no_system_one_the_cards_stand_unlabelled_and_the_map_says_so() {
    let t = TempDir::new("app-f1-no-s1").expect("temp");
    let (app, entry, stub, _) = fast(&t, false).await;
    let before = chats(&stub);
    let report = fast_map(&app, &entry).await;
    assert_eq!(chats(&stub), before);
    assert_eq!(report.labelled, 0);
    assert_eq!(report.not_labelled, report.documents);
    assert_eq!(
        report.labels_why.as_deref(),
        Some("no System One is set up")
    );
    assert!(
        report.words().contains("not: no System One is set up"),
        "{}",
        report.words()
    );
    let store = app.open_project(&entry.id).expect("store");
    assert!(
        cc_extract::card::kept_cards(&store)
            .expect("cards")
            .values()
            .all(|k| k.labels.is_none())
    );
    assert!(
        !app.nothing_to_read(&entry).expect("read"),
        "labels still owed"
    );
}

/// S478: with no summary, System One scores each document from its card; where it scores only the
/// first, the document whose card names what the question names comes first, beside search.
#[tokio::test(flavor = "current_thread")]
async fn with_no_summaries_documents_are_chosen_from_their_cards_named_ones_first() {
    let t = TempDir::new("app-f1-choose").expect("temp");
    let (app, entry, _stub, s1) = fast(&t, true).await;
    let s1 = s1.expect("System One");
    s1.answer_questions(
        "/v1/systemone",
        &json!({"read": {"type": "noul", "noul": 0.9}}),
    );
    fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    assert!(cc_extract::summaries(&store).expect("summaries").is_empty());
    let kept = cc_extract::card::kept_cards(&store).expect("cards");
    // A name one card alone holds.
    let (doc, name) = kept
        .iter()
        .find_map(|(id, k)| {
            k.card
                .names
                .iter()
                .find(|n| {
                    n.chars().count() >= 4
                        && kept
                            .values()
                            .filter(|o| o.card.handles().contains(&n.to_lowercase()))
                            .count()
                            == 1
                })
                .map(|n| (id.clone(), n.clone()))
        })
        .expect("a name one card holds");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let before = decisions(&s1);
    let whole = app
        .chosen_whole(
            &store,
            &entry.id,
            &format!("What did {name} do?"),
            &routes,
            usize::MAX,
            (&app.levers(), &crate::searched::Searched::default(), 1),
        )
        .await
        .expect("chosen")
        .expect("one is chosen");
    assert_eq!(decisions(&s1) - before, 1, "one card scored");
    assert_eq!(whole.scored, Some((1, kept.len())));
    let path = &kept[&doc].card.path;
    let scored = s1
        .requests()
        .iter()
        .rfind(|r| r.path == "/v1/systemone")
        .map(|r| r.json().to_string())
        .expect("the scoring");
    assert!(scored.contains(path.as_str()), "{path} scored: {scored}");
}

/// S479, S480: a document read in depth at question time is read through by System One alone, marked
/// read at its text, and its card page says so; asked again, it is not read again.
#[tokio::test(flavor = "current_thread")]
async fn a_chosen_document_is_read_in_depth_once_and_its_card_shows_it() {
    let t = TempDir::new("app-f1-deep").expect("temp");
    let (app, entry, stub, s1) = fast(&t, true).await;
    let s1 = s1.expect("System One");
    fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    let doc = cc_extract::card::kept_cards(&store)
        .expect("cards")
        .keys()
        .next()
        .expect("a document")
        .clone();
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let (chats_before, asked_before) = (chats(&stub), decisions(&s1));
    let deep = app
        .deepen(&entry, &routes, std::slice::from_ref(&doc), &|| false)
        .await
        .expect("deepened");
    assert_eq!(deep.read, std::slice::from_ref(&doc), "{deep:?}");
    assert_eq!(
        chats(&stub),
        chats_before,
        "System One alone reads in depth"
    );
    assert!(decisions(&s1) > asked_before, "System One was asked");
    let codex = cc_codex::Codex::new(&store).expect("codex");
    let card = codex
        .page(&crate::living_wiki::card_path(&doc))
        .expect("page")
        .expect("card page");
    assert!(
        card.body_md.contains("## Read in depth"),
        "{}",
        card.body_md
    );
    let asked = decisions(&s1);
    let again = app
        .deepen(&entry, &routes, std::slice::from_ref(&doc), &|| false)
        .await
        .expect("again");
    assert!(again.read.is_empty());
    assert_eq!(again.already, 1);
    assert_eq!(decisions(&s1), asked, "nothing asked again");
}

/// S479: what a question settles on names its documents, each once.
#[test]
fn the_documents_of_a_chosen_whole_are_named_from_its_passages() {
    let m = |key: &str| cc_core::Material {
        kind: cc_core::HandleKind::Evidence,
        key: key.into(),
        text: String::new(),
    };
    let w = crate::direct::Whole {
        material: vec![
            m("span:d1:0:10"),
            m("span:d1:10:20"),
            m("span:d2:0:5"),
            m("summary:x"),
        ],
        documents: 2,
        scored: None,
    };
    assert_eq!(w.doc_ids(), ["d1", "d2"]);
}

/// S481: with nothing asked, the documents are read in depth batch after batch until none is left;
/// while a question is asked, reading in depth stops before asking System One anything.
#[tokio::test(flavor = "current_thread")]
async fn documents_are_read_in_depth_while_nothing_is_asked_and_a_question_stops_it() {
    let t = TempDir::new("app-f1-idle").expect("temp");
    let (app, entry, _stub, s1) = fast(&t, true).await;
    let s1 = s1.expect("System One");
    fast_map(&app, &entry).await;
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let documents = {
        let store = app.open_project(&entry.id).expect("store");
        cc_extract::card::kept_cards(&store).expect("cards").len()
    };
    // A question being asked: nothing is read, and System One is asked nothing.
    {
        let _asking = app.asking_now();
        assert!(app.is_asking());
        let before = decisions(&s1);
        let held = app
            .deepen_idle(&entry, &routes, 2, &|| false)
            .await
            .expect("held");
        assert!(held.read.is_empty(), "{held:?}");
        assert!(held.why.is_some());
        assert_eq!(decisions(&s1), before);
    }
    assert!(!app.is_asking());
    let mut read = 0;
    for _ in 0..documents {
        let batch = app
            .deepen_idle(&entry, &routes, 2, &|| false)
            .await
            .expect("batch");
        assert!(batch.read.len() <= 2);
        if batch.read.is_empty() {
            break;
        }
        read += batch.read.len();
    }
    assert_eq!(read, documents, "every document read in depth");
    let last = app
        .deepen_idle(&entry, &routes, 2, &|| false)
        .await
        .expect("none left");
    assert!(last.read.is_empty() && last.why.is_none());
}
