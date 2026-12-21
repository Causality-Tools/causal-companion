//! Arc F3: Map again (S486). The folder is the demo's, the models stubs, and nothing here leaves
//! this computer.

use super::*;
use cc_codex::Writer;

/// The map's own Wiki pages: those its writers own.
fn map_pages(store: &cc_store::ProjectStore) -> Vec<String> {
    let mapped = [
        Writer::Cards,
        Writer::Extraction,
        Writer::Chapters,
        Writer::Wiki,
    ];
    cc_codex::Codex::new(store)
        .expect("wiki")
        .list()
        .expect("pages")
        .into_iter()
        .map(|p| p.path)
        .filter(|p| mapped.iter().any(|w| w.owns(p)))
        .collect()
}

/// The decisions System One was sent, not the checks of its host.
fn decisions(s1: &StubServer) -> usize {
    s1.requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .count()
}

fn passages(store: &cc_store::ProjectStore) -> i64 {
    store
        .db()
        .rows("SELECT count(*) FROM chunk", &[])
        .expect("count")[0]
        .int(0)
        .expect("n")
}

/// S486: Map again takes away what a fast map made, its graph, cards and Wiki pages, files and all,
/// keeps the passages, the saved replies, a page of the person's own and a cause they said yes to,
/// written back into the graph at once; and the map then makes it
/// all again as it was, asking System One nothing it was asked before. Chosen Deep, the project's
/// deep reading is taken away too, so its next map has every document to read again.
#[tokio::test(flavor = "current_thread")]
async fn map_again_takes_away_what_the_map_made_and_keeps_what_the_person_made() {
    let t = TempDir::new("app-f3-again").expect("temp");
    let (app, entry, _stub, s1) = super::fast_prep::persons_fast(&t, true).await;
    let s1 = s1.expect("System One");
    let mapped = super::fast_prep::fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    let before = cc_graph::Graph::new(&store)
        .expect("graph")
        .stats()
        .expect("stats");
    // The fast map's graph holds the things the cards name, each with its places as evidence.
    assert!(before.nodes > 0 && before.evidence > 0, "{before:?}");
    let pages = map_pages(&store);
    assert!(!pages.is_empty());
    let read = passages(&store);
    let asked = decisions(&s1);
    assert!(asked > 0, "System One labelled the cards");
    // The Wiki's folder, its cards among its files, and a page of the person's own beside them.
    let wiki = t.path().join("folder").join("wiki");
    let card = pages
        .iter()
        .find(|p| Writer::Cards.owns(p))
        .expect("a card");
    assert!(wiki.join(card).exists(), "{}", wiki.join(card).display());
    std::fs::write(
        wiki.join("my-notes.md"),
        "# My notes\n\nThe opening date matters.\n",
    )
    .expect("written");
    // A cause the person said yes to, kept as the window keeps it (S428), from a document's words.
    let doc = cc_ingest::folder_documents(&store).expect("docs").remove(0);
    let text = cc_ingest::parsed(&store, &doc.id)
        .expect("parsed")
        .expect("text")
        .text;
    let words: String = text.chars().take(40).collect();
    let (cause, effect) = (
        cc_graph::NodeId::of("EVENT", "the failed inspection"),
        cc_graph::NodeId::of("EVENT", "the delayed opening"),
    );
    cc_graph::Proposals::open(&store).expect("proposals");
    let ends = serde_json::json!({
        "from": {"kind": "EVENT", "name": "the failed inspection"},
        "to": {"kind": "EVENT", "name": "the delayed opening"},
    });
    store
        .db()
        .exec(
            "INSERT INTO cause_answer
                 (from_id, to_id, type, yes, ends, doc_id, start_char, end_char, snippet, at)
             VALUES (?, ?, 'CONTRIBUTED_TO', 1, ?, ?, 0, ?, ?, 0)",
            &[
                cause.as_str().into(),
                effect.as_str().into(),
                ends.to_string().into(),
                doc.id.as_str().into(),
                i64::try_from(words.chars().count()).expect("n").into(),
                words.as_str().into(),
            ],
        )
        .expect("answered");
    let said_yes = |store: &cc_store::ProjectStore| {
        store
            .db()
            .rows(
                "SELECT count(*) FROM graph_edge WHERE from_id = ? AND to_id = ?",
                &[cause.as_str().into(), effect.as_str().into()],
            )
            .expect("count")[0]
            .int(0)
            .expect("n")
    };

    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let cleared = app.clear_map(&entry, &routes).expect("cleared");
    assert_eq!(
        (cleared.things, cleared.links),
        (
            usize::try_from(before.nodes).expect("n"),
            usize::try_from(before.edges).expect("n")
        )
    );
    assert!(cleared.pages >= pages.len(), "{cleared:?}");
    let after = cc_graph::Graph::new(&store)
        .expect("graph")
        .stats()
        .expect("stats");
    // Nothing of the map's is left: only the cause the person said yes to, written back at once.
    assert_eq!((after.nodes, after.edges), (2, 1), "{after:?}");
    assert_eq!(said_yes(&store), 1);
    assert!(
        cc_extract::card::kept_cards(&store)
            .expect("cards")
            .is_empty()
    );
    assert!(map_pages(&store).is_empty(), "{:?}", map_pages(&store));
    assert!(
        !wiki.join(card).exists(),
        "the card's file goes with its page"
    );
    assert!(wiki.join("my-notes.md").exists(), "the person's page stays");
    assert_eq!(passages(&store), read, "the passages stay");
    assert!(
        !app.nothing_to_read(&entry).expect("to read"),
        "all to map again"
    );

    let again = super::fast_prep::fast_map(&app, &entry).await;
    assert_eq!(again.labelled, mapped.labelled, "{again:?}");
    let remade = cc_graph::Graph::new(&store)
        .expect("graph")
        .stats()
        .expect("stats");
    assert_eq!(
        (remade.nodes, remade.edges),
        (before.nodes + 2, before.edges + 1),
        "the map as it was, and the person's yes"
    );
    assert_eq!(said_yes(&store), 1);
    assert_eq!(map_pages(&store).len(), pages.len());
    assert!(wiki.join(card).exists());
    assert_eq!(
        decisions(&s1),
        asked,
        "every label answered from what was saved"
    );

    // Chosen Deep and mapped so, the deep reading is taken away too.
    app.set_maps_deep(&entry.id, true).expect("chosen");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    app.extract(&entry, &routes, |_| {})
        .await
        .expect("mapped deep");
    let parts = |store: &cc_store::ProjectStore| {
        store
            .db()
            .rows("SELECT count(*) FROM extract_part", &[])
            .expect("count")[0]
            .int(0)
            .expect("n")
    };
    assert!(parts(&store) > 0, "the deep map read parts");
    app.clear_map(&entry, &routes).expect("cleared");
    assert_eq!(parts(&store), 0);
    assert!(!app.nothing_to_read(&entry).expect("to read"));
}

/// S486: Map again on a project chosen Deep, with no model that may read it, is refused with words
/// before anything goes: the graph, the map's pages and the way it was last mapped stand, as its map
/// could not make them again. Chosen Fast, which needs no model, the same routes clear it, and the
/// way it was last mapped is forgotten until the next map ends (S485).
#[tokio::test(flavor = "current_thread")]
async fn map_again_with_no_model_to_map_deep_is_refused_and_takes_nothing_away() {
    let t = TempDir::new("app-f3-again-refused").expect("temp");
    let (app, entry, _stub, _s1) = super::fast_prep::persons_fast(&t, true).await;
    super::fast_prep::fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    let stats = || {
        cc_graph::Graph::new(&store)
            .expect("graph")
            .stats()
            .expect("stats")
    };
    let held = stats();
    let pages = map_pages(&store);
    let mapped_as = || {
        app.person()
            .setting(&format!("mapped-as.{}", entry.id))
            .expect("setting")
    };
    assert_eq!(mapped_as().as_deref(), Some("fast"));

    app.set_maps_deep(&entry.id, true).expect("chosen");
    let none = crate::Routes::default();
    let refused = app.clear_map(&entry, &none).expect_err("refused");
    let told = refused.entry();
    assert_eq!(told.problem, "app/no-deep-mapper");
    assert!(
        told.message
            .starts_with("Map again was not started: Demo is mapped Deep")
            && told.message.ends_with("What the map made is kept."),
        "{}",
        told.message
    );
    assert!(told.next_step.ends_with("Or choose Fast, then map again."));
    assert_eq!(stats(), held, "the graph stands");
    assert_eq!(map_pages(&store), pages, "the map's pages stand");
    assert_eq!(mapped_as().as_deref(), Some("fast"));

    app.set_maps_deep(&entry.id, false).expect("chosen");
    let cleared = app.clear_map(&entry, &none).expect("cleared");
    assert_eq!(cleared.things, usize::try_from(held.nodes).expect("n"));
    assert!(map_pages(&store).is_empty());
    assert_eq!(mapped_as(), None, "forgotten until the next map ends");
}

/// S486: Map again while a question is being answered is refused before anything goes, as the
/// question's reading in depth writes into the map; once the answer has ended it goes ahead.
#[tokio::test(flavor = "current_thread")]
async fn map_again_while_a_question_is_answered_is_refused_and_takes_nothing_away() {
    let t = TempDir::new("app-f3-again-asking").expect("temp");
    let (app, entry, _stub, _s1) = super::fast_prep::persons_fast(&t, true).await;
    super::fast_prep::fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    let pages = map_pages(&store);
    assert!(!pages.is_empty());
    let routes = app.routes(app.level(&entry)).await.expect("routes");

    let asking = app.asking_now();
    let refused = app.clear_map(&entry, &routes).expect_err("refused");
    let told = refused.entry();
    assert_eq!(told.problem, "app/question-running");
    assert!(told.message.ends_with("What the map made is kept."));
    assert_eq!(map_pages(&store), pages, "the map's pages stand");

    drop(asking);
    app.clear_map(&entry, &routes).expect("cleared");
    assert!(map_pages(&store).is_empty());
}
