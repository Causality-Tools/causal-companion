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
pub(super) async fn fast(
    t: &TempDir,
    with_s1: bool,
) -> (App, ProjectEntry, StubServer, Option<StubServer>) {
    let folder = demo_in(t, "folder");
    fast_in(t, with_s1, &folder).await
}

/// As [`fast`], the person's app rather than an eval's arm: its levers are not set whole, so each
/// project's own Fast or Deep steers it (S485).
pub(super) async fn persons_fast(
    t: &TempDir,
    with_s1: bool,
) -> (App, ProjectEntry, StubServer, Option<StubServer>) {
    let folder = demo_in(t, "folder");
    fast_made(t, with_s1, &folder, false).await
}

/// As [`fast`], over `folder`.
async fn fast_in(
    t: &TempDir,
    with_s1: bool,
    folder: &std::path::Path,
) -> (App, ProjectEntry, StubServer, Option<StubServer>) {
    fast_made(t, with_s1, folder, true).await
}

/// As [`fast`], over `folder`, an eval's arm or the person's app.
async fn fast_made(
    t: &TempDir,
    with_s1: bool,
    folder: &std::path::Path,
    arm: bool,
) -> (App, ProjectEntry, StubServer, Option<StubServer>) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    match arm {
        true => app.set_levers(crate::Levers {
            deep_map: false,
            ..crate::Levers::default()
        }),
        false => app.set_deep_map(false),
    }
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
            // A reading in depth skims its documents' passages before it pairs their things: here
            // none looks likely to state a link, so nothing is paired (the path tests pair them).
            s1.answers_the_skim(0.1);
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
    app.new_project("Demo", folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    let entry = app.projects().expect("list").remove(0);
    (app, entry, stub, s1)
}

pub(super) async fn fast_map(app: &App, entry: &ProjectEntry) -> FastReport {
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
    let (doc, person) = kept
        .iter()
        .find_map(|(id, k)| {
            let kinds = k.kinds.as_ref()?;
            let (name, _) = kinds.iter().find(|(_, kind)| *kind == "PERSON")?;
            Some((id.clone(), name.clone()))
        })
        .expect("a name typed a person");
    let cited = graph.cited_by_document(&doc).expect("cited");
    assert!(
        cited
            .nodes
            .iter()
            .any(|n| n.kind == "PERSON" && n.name.eq_ignore_ascii_case(&person)),
        "{person} stands in the graph as a person, with its place in {doc}: {:?}",
        cited.nodes
    );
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

/// Arc F1's review, findings 1 and 4: a document edited loses from the graph what its old text
/// named, and gains what its new text names; a map stopped before its graph step leaves the cards
/// for the next map to write, and a project is not "nothing to read" until it has.
#[tokio::test(flavor = "current_thread")]
async fn an_edited_document_loses_its_old_facts_and_a_stopped_map_graphs_them_next_time() {
    let t = TempDir::new("app-f1-edit").expect("temp");
    let (app, entry, _stub, _) = fast(&t, false).await;
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    // Stopped before the graph: the cards are kept, the graph is not written, and the next map
    // writes it though no card changed.
    let stopped = app
        .fast_map(&entry, &routes, &|| true)
        .await
        .expect("stopped");
    assert!(
        stopped.stopped && stopped.carded && stopped.things == 0,
        "{stopped:?}"
    );
    assert!(!app.nothing_to_read(&entry).expect("read"));
    let next = fast_map(&app, &entry).await;
    assert!(!next.carded && next.things > 0, "{next:?}");
    assert!(app.nothing_to_read(&entry).expect("read"));
    // An edit: the old date and amount leave the graph, the new ones come.
    let file = t.path().join("folder").join("01-exhibition-plan.md");
    let says = |date: &str, amount: &str| {
        format!("# Exhibition plan\n\nThe opening is on {date}, within a budget of {amount}.\n")
    };
    std::fs::write(&file, says("14 March 2031", "£12,400")).expect("write");
    app.map(&entry, |_| {}).expect("read again");
    fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    let doc = cc_ingest::folder_documents(&store)
        .expect("docs")
        .into_iter()
        .find(|d| d.path.ends_with("01-exhibition-plan.md"))
        .expect("the plan")
        .id;
    let names = |store: &cc_store::ProjectStore| -> Vec<String> {
        cc_graph::Graph::new(store)
            .expect("graph")
            .cited_by_document(&doc)
            .expect("cited")
            .nodes
            .into_iter()
            .map(|n| n.name)
            .collect()
    };
    let before = names(&store);
    assert!(
        before.iter().any(|n| n.contains("2031")) && before.iter().any(|n| n.contains("12,400")),
        "the date and the amount reach the graph: {before:?}"
    );
    std::fs::write(&file, says("21 April 2032", "£9,900")).expect("write");
    app.map(&entry, |_| {}).expect("read again");
    fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    let after = names(&store);
    assert!(
        after.iter().any(|n| n.contains("2032")) && after.iter().any(|n| n.contains("9,900")),
        "the new date and amount come: {after:?}"
    );
    assert!(
        !after
            .iter()
            .any(|n| n.contains("2031") || n.contains("12,400")),
        "the old text's facts are taken back: {after:?}"
    );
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
        Some(crate::work::NO_DECISION_MODEL)
    );
    assert!(
        report.things > 0,
        "dates and amounts reach the graph: {report:?}"
    );
    assert!(
        report
            .words()
            .contains(&format!("not: {}", crate::work::NO_DECISION_MODEL)),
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
    // The labels wait for a map the person starts: opening the project does not map it again
    // each time while System One is away (arc F1's review, finding 5).
    assert!(app.nothing_to_read(&entry).expect("read"));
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
    // A name one card alone holds, whose document search does not rank first: so it is the name that
    // brings it first, not search's own order.
    let search_first = |question: &str| {
        app.fused_passages(&app.levers(), &store, &[], question, 500)
            .expect("search")
            .first()
            .map(|hit| hit.chunk.doc_id.clone())
    };
    let (doc, name) = kept
        .iter()
        .flat_map(|(id, k)| k.card.names.iter().map(move |n| (id, n)))
        .find(|(id, n)| {
            n.chars().count() >= 4
                && kept
                    .values()
                    .filter(|o| o.card.handles().contains(&n.to_lowercase()))
                    .count()
                    == 1
                && search_first(&format!("What did {n} do?")).as_ref() != Some(*id)
        })
        .map(|(id, n)| (id.clone(), n.clone()))
        .expect("a name one card holds, its document not search's first");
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

/// A document changed since the fast map carded it has no card to be judged by: it is read with
/// those chosen, never left out unread, as the chosen path searches nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_document_changed_since_the_fast_map_is_read_with_those_chosen() {
    let t = TempDir::new("app-f2-changed").expect("temp");
    let folder = demo_in(&t, "folder");
    let (app, entry, _stub, s1) = fast_in(&t, true, &folder).await;
    let s1 = s1.expect("System One");
    s1.answer_questions(
        "/v1/systemone",
        &json!({"read": {"type": "noul", "noul": 0.9}}),
    );
    fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    let changed = cc_ingest::folder_documents(&store)
        .expect("docs")
        .into_iter()
        .find(|d| d.path.ends_with(".md") && folder.join(&d.path).is_file())
        .expect("a note in the folder");
    let file = folder.join(&changed.path);
    let mut text = std::fs::read_to_string(&file).expect("the note");
    text.push_str("\n\nAdded since the map: the opening moved to June.\n");
    std::fs::write(&file, text).expect("changed");
    // Read again, not mapped again: its card no longer stands for its text.
    app.map(&entry, |_| {}).expect("read again");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let whole = app
        .chosen_whole(
            &store,
            &entry.id,
            "When does the opening happen?",
            &routes,
            usize::MAX,
            (&app.levers(), &crate::searched::Searched::default(), 1),
        )
        .await
        .expect("chosen")
        .expect("some are chosen");
    assert!(
        whole.doc_ids().contains(&changed.id),
        "{:?}",
        whole.doc_ids()
    );
}

/// Arc F1's refinement: with `question_cards`, System One scores up to
/// [`crate::direct::CARDS_SCORED_MOST`] cards for a question, not search's first few, so a document
/// search ranks low is still judged; and each card it scores is led by its document's sentence that
/// shares the question's words.
#[tokio::test(flavor = "current_thread")]
async fn with_question_cards_every_card_is_scored_each_led_by_the_sentence_the_question_names() {
    let t = TempDir::new("app-f1-question-cards").expect("temp");
    let (app, entry, _stub, s1) = fast(&t, true).await;
    let s1 = s1.expect("System One");
    s1.answer_questions(
        "/v1/systemone",
        &json!({"read": {"type": "noul", "noul": 0.9}}),
    );
    fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    let kept = cc_extract::card::kept_cards(&store).expect("cards");
    let (doc, name) = kept
        .iter()
        .find_map(|(id, k)| {
            k.card
                .names
                .iter()
                .find(|n| n.chars().count() >= 4 && n.contains(' '))
                .map(|n| (id.clone(), n.clone()))
        })
        .expect("a card naming someone");
    let question = format!("What did {name} do?");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let levers = crate::Levers {
        question_cards: true,
        ..app.levers()
    };
    let before = decisions(&s1);
    let whole = app
        .chosen_whole(
            &store,
            &entry.id,
            &question,
            &routes,
            usize::MAX,
            (&levers, &crate::searched::Searched::default(), 1),
        )
        .await
        .expect("chosen")
        .expect("chosen");
    assert_eq!(decisions(&s1) - before, kept.len(), "every card scored");
    assert_eq!(whole.scored, None, "none left unscored");
    let text = cc_ingest::parsed(&store, &doc)
        .expect("read")
        .expect("parsed")
        .text;
    let brief = kept[&doc]
        .card
        .brief_for(&text, &question, crate::work::SCORED_CHARS);
    let led = brief
        .lines()
        .find(|l| l.starts_with("- "))
        .expect("a sentence leads");
    assert!(led.contains(name.as_str()), "{brief}");
    let escaped = serde_json::to_string(led).expect("json");
    let escaped = &escaped[1..escaped.len() - 1];
    assert!(
        s1.requests()
            .iter()
            .filter(|r| r.path == "/v1/systemone")
            .any(|r| r.json().to_string().contains(escaped)),
        "{led} sent"
    );
}

/// The night's review (21 December 2026): a page a research run kept from the web is no document of the
/// folder, and has no card to be judged by: it is left to search, never read with those chosen.
#[tokio::test(flavor = "current_thread")]
async fn a_page_kept_from_the_web_is_not_read_with_those_chosen() {
    let t = TempDir::new("app-f2-kept-page").expect("temp");
    let (app, entry, _stub, s1) = fast(&t, true).await;
    let s1 = s1.expect("System One");
    s1.answer_questions(
        "/v1/systemone",
        &json!({"read": {"type": "noul", "noul": 0.9}}),
    );
    fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    let scratch = t.path().join("pages");
    std::fs::create_dir_all(&scratch).expect("scratch");
    let address = "https://ports.example.org/lights";
    let (page, _) = cc_ingest::keep_fetched(
        &store,
        &cc_ingest::InProcess,
        &scratch,
        &cc_ingest::FetchedPage {
            asked: address,
            address,
            host: "ports.example.org",
            kind: "html",
            query: None,
            at: 1_794_319_320,
        },
        b"<html><body><p>The opening date was set by the board.</p></body></html>".to_vec(),
        &cc_ingest::Caps::default(),
    )
    .expect("kept");
    assert!(
        cc_ingest::answering(&store)
            .expect("answering")
            .contains(&page.id),
        "the page may answer a question"
    );
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let whole = app
        .chosen_whole(
            &store,
            &entry.id,
            "Who set the opening date?",
            &routes,
            usize::MAX,
            (
                &app.levers(),
                &crate::searched::Searched::default(),
                crate::direct::SCORED_MOST,
            ),
        )
        .await
        .expect("chosen")
        .expect("some are chosen");
    let chosen = whole.doc_ids();
    assert!(!chosen.is_empty());
    assert!(
        !chosen.contains(&page.id),
        "the kept page is left to search: {chosen:?}"
    );
}

/// S482: on the fast map, past the cut, the cards System One scores are taken in turn from search's
/// ranking and code's by the question's words in one sentence: a long note that answers in one
/// sentence, which search ranks below many short notes that scatter the same words, is scored; with
/// the lever off it is left past the cut.
#[tokio::test(flavor = "current_thread")]
async fn a_card_search_ranks_past_the_cut_is_scored_when_one_sentence_holds_the_question() {
    let t = TempDir::new("app-s482-two-rankings").expect("temp");
    let folder = t.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    for n in 0..60 {
        std::fs::write(
            folder.join(format!("note-{n:02}.md")),
            format!(
                "Harbour note {n}. The harbour was busy. A board met elsewhere. People agree on little. \
                 The lantern shop opened. Repairs to the quay went on."
            ),
        )
        .expect("note");
    }
    let mut long = String::from("# The keeper's year\n\n");
    for n in 0..40 {
        long.push_str(&format!(
            "Day {n}: the keeper walked the cliff path, logged the weather and fed the gulls.\n"
        ));
    }
    long.push_str("The harbour board agreed the lantern repairs on Tuesday.\n");
    std::fs::write(folder.join("keepers-year.md"), &long).expect("long");
    let (app, entry, _stub, s1) = fast_in(&t, true, &folder).await;
    let s1 = s1.expect("System One");
    s1.answer_questions(
        "/v1/systemone",
        &json!({"read": {"type": "noul", "noul": 0.9}}),
    );
    fast_map(&app, &entry).await;
    let store = app.open_project(&entry.id).expect("store");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let question = "What did the harbour board agree about the lantern repairs?";
    // Search alone ranks the long note past the most the cards' scoring takes.
    let target = cc_ingest::folder_documents(&store)
        .expect("docs")
        .into_iter()
        .find(|d| d.path.ends_with("keepers-year.md"))
        .expect("the long note")
        .id;
    let mut by_search: Vec<String> = Vec::new();
    for hit in app
        .fused_passages(&app.levers(), &store, &[], question, 500)
        .expect("search")
    {
        if !by_search.contains(&hit.chunk.doc_id) {
            by_search.push(hit.chunk.doc_id);
        }
    }
    let place = by_search.iter().position(|d| *d == target);
    assert!(
        place.is_none_or(|p| p >= crate::direct::CARDS_SCORED_MOST),
        "search places it at {place:?}"
    );
    let scored_target = |from: usize| {
        s1.requests()
            .split_off(from)
            .iter()
            .filter(|r| r.path == "/v1/systemone")
            .any(|r| r.json().to_string().contains("keepers-year.md"))
    };
    for on in [false, true] {
        let levers = crate::Levers {
            question_cards: on,
            ..app.levers()
        };
        let (from, before) = (s1.requests().len(), decisions(&s1));
        app.chosen_whole(
            &store,
            &entry.id,
            question,
            &routes,
            usize::MAX,
            (
                &levers,
                &crate::searched::Searched::default(),
                crate::direct::SCORED_MOST,
            ),
        )
        .await
        .expect("chosen");
        let scored = decisions(&s1) - before;
        match on {
            false => {
                assert_eq!(scored, crate::direct::SCORED_MOST);
                assert!(!scored_target(from), "past search's cut");
            }
            true => {
                assert_eq!(scored, crate::direct::CARDS_SCORED_MOST);
                assert!(scored_target(from), "taken by the question's words");
            }
        }
    }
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

/// S479: a document is marked read in depth only once all of it is: where System One fails the
/// finding step's requests, what was read is kept, the document is read in part, and what is left
/// is read the next time.
#[tokio::test(flavor = "current_thread")]
async fn a_document_read_in_part_is_not_marked_read_in_depth() {
    let t = TempDir::new("app-f1-part").expect("temp");
    let (app, entry, _stub, s1) = fast(&t, true).await;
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
    s1.fail_where("kind_0", 500);
    let deep = app
        .deepen(&entry, &routes, std::slice::from_ref(&doc), &|| false)
        .await
        .expect("deepened");
    assert!(deep.read.is_empty(), "{deep:?}");
    assert_eq!(deep.partly, std::slice::from_ref(&doc), "{deep:?}");
    assert!(deep.left > 0, "{deep:?}");
    let sha = cc_ingest::folder_documents(&store)
        .expect("docs")
        .into_iter()
        .find(|d| d.id == doc)
        .expect("the document")
        .sha256;
    assert!(
        cc_extract::card::read_deep(&store, &[(doc.clone(), sha)])
            .expect("deep")
            .is_empty()
    );
    s1.answer_all_again();
    // Its failures may have marked System One as not answering: that it is heard again stands in for
    // the look every 30 seconds, which a test cannot wait for.
    cc_models::HostQueue::of(&s1.url()).heard(S1, true);
    let again = app
        .deepen(&entry, &routes, std::slice::from_ref(&doc), &|| false)
        .await
        .expect("again");
    assert_eq!(again.read, std::slice::from_ref(&doc), "{again:?}");
}

/// S479: a question written from the whole folder reads its documents in depth beside the answer,
/// and never waits for it: with System One slow to find things, the answer comes back at once, the
/// reading in depth is dropped where it stands, and no document is marked read in depth.
#[tokio::test(flavor = "current_thread")]
async fn a_question_never_waits_for_its_reading_in_depth() {
    let t = TempDir::new("app-f1-race").expect("temp");
    let (app, entry, stub, s1) = fast(&t, true).await;
    let s1 = s1.expect("System One");
    fast_map(&app, &entry).await;
    app.set_direct(cc_core::DirectMode::Thinking);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    // Every request of the finding step is held half a minute.
    s1.hold_where("kind_0", 30_000);
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[],"caveats":["The folder was read."]}"#,
    ));
    let began = std::time::Instant::now();
    app.ask(
        &entry,
        "What does the folder say about the delay?",
        &routes,
        |_| {},
        &cc_host::Cancel::new(),
    )
    .await
    .expect("asked");
    assert!(
        began.elapsed() < std::time::Duration::from_secs(10),
        "the answer waited {:?}",
        began.elapsed()
    );
    let finding = s1
        .requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone" && q.json().to_string().contains("kind_0"))
        .count();
    assert!(finding > 0, "reading in depth began beside the answer");
    let store = app.open_project(&entry.id).expect("store");
    let current: Vec<(String, String)> = cc_ingest::folder_documents(&store)
        .expect("docs")
        .into_iter()
        .map(|d| (d.id, d.sha256))
        .collect();
    assert!(
        cc_extract::card::read_deep(&store, &current)
            .expect("deep")
            .is_empty(),
        "nothing is marked read in depth"
    );
}

/// Arc F1's review, finding 10: a card's handle is named by a question only as a whole word.
#[test]
fn a_question_names_a_document_only_by_whole_words() {
    use crate::work::names_whole;
    assert!(names_whole("what did tom reyes decide?", "tom reyes"));
    assert!(names_whole("the port, in march", "port"));
    assert!(!names_whole("what does the report say?", "port"));
    assert!(!names_whole("reports", "report"));
    assert!(!names_whole("anything", ""));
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
