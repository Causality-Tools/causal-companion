//! Story S362 (E27-System-One-First.md), the reader in a map: with a decision model routed, a map
//! skims each passage of the folders' documents in one request and keeps its card, in the gate's
//! place, and sets nothing aside; with none, it reads every passage as before and says so. The chat
//! model and System One are stubs on this machine, and every file is made up.

use super::adopt::open_app;
use super::*;

const S1: &str = "pplx-decider-flash:4b";
const ADA: &str =
    r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"}],"relations":[]}"#;

async fn mapped(
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
    stub: &StubServer,
) -> ExtractionRan {
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(ADA));
    }
    match app.extract(entry, routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel => panic!("a chat model routes to the extractor"),
    }
}

fn skims(s1: &StubServer) -> Vec<serde_json::Value> {
    s1.requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .map(|q| q.json())
        .filter(|v| v["questions"].get("causal").is_some())
        .collect()
}

#[tokio::test(flavor = "current_thread")]
async fn a_map_skims_each_passage_and_keeps_its_card_and_with_no_decision_model_reads_as_before() {
    let t = TempDir::new("app-reader-skim").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("minutes.md"),
        "# Minutes\n\nAda Byron decided to delay the launch, because the parts arrived late.",
    )
    .expect("write");
    std::fs::write(
        folder.join("listing.md"),
        "Contents. See also. Back to top.",
    )
    .expect("write");

    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    assert_eq!(
        app.levers().reader,
        crate::ReaderMode::Order,
        "the reader is how a map reads"
    );
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");

    // Criterion 6: with no decision model nothing is skimmed, every passage is read, and the map
    // says so.
    let without = app.routes(app.level(&entry)).await.expect("routes");
    assert!(without.system_one().is_none());
    let ran = mapped(&app, &entry, &without, &stub).await;
    assert_eq!(ran.gate, crate::work::Gate::NotSkimmed);
    assert_eq!(
        ran.gate.words(),
        "No passage was skimmed: no host this project may use holds a System One decision model, so every passage is read as before."
    );
    assert_eq!((ran.report.parts_done, ran.report.set_aside), (2, 0));
    {
        let store = app.open_project(&entry.id).expect("open");
        assert_eq!(
            cc_extract::reader::cards(&store, None)
                .expect("cards")
                .len(),
            0
        );
    }

    // With one: each passage is skimmed in one request, and its card kept.
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let ran = mapped(&app, &entry, &routes, &stub).await;
    let crate::work::Gate::Skimmed { report, by } = &ran.gate else {
        panic!("the skim ran: {:?}", ran.gate);
    };
    assert_eq!(
        (report.asked, report.already, report.failed, report.total),
        (2, 0, 0, 2)
    );
    assert!(by.starts_with("pplx-decider-flash:4b at "), "{by}");
    assert_eq!(
        ran.gate.words(),
        format!(
            "System One ({by}) has skimmed 2 of 2 passages, 2 of them now, and keeps a card for each."
        )
    );
    let asked = skims(&s1);
    assert_eq!(asked.len(), 2, "one request a passage");
    let minutes = asked
        .iter()
        .find(|v| v["state"].as_str().is_some_and(|s| s.contains("Ada Byron")))
        .expect("the minutes");
    // The first map put Ada Byron in the graph: the passage that names her is asked against that,
    // and the listing, which names nothing recorded, is not.
    assert_eq!(
        minutes["state"],
        "Already recorded:\n- person: Ada Byron\n\nDocument: minutes.md\nSection: Minutes\n\nPassage:\n# Minutes\n\nAda Byron decided to delay the launch, because the parts arrived late."
    );
    assert_eq!(minutes["questions"]["importance"]["type"], "score");
    assert_eq!(minutes["questions"]["worth"]["type"], "noul");
    assert!(minutes["questions"].get("new").is_some());
    let listing = asked
        .iter()
        .find(|v| v["state"].as_str().is_some_and(|s| s.contains("Contents.")))
        .expect("the listing");
    assert_eq!(
        listing["state"],
        "Document: listing.md\n\nPassage:\nContents. See also. Back to top."
    );
    assert!(
        listing["questions"].get("new").is_none(),
        "nothing to compare against"
    );
    let store = app.open_project(&entry.id).expect("open");
    let cards = cc_extract::reader::cards(&store, None).expect("cards");
    assert_eq!(cards.len(), 2);
    for card in &cards {
        assert_eq!((card.causal, card.worth, card.importance), (900, 900, 1000));
        assert_eq!(card.by.model, S1);
    }
    use cc_extract::reader::Known;
    let mut new: Vec<Known> = cards.iter().map(|c| c.new).collect();
    new.sort_by_key(|k| matches!(k, Known::Unknown));
    assert_eq!(new, [Known::Scored(500), Known::Unknown]);
    // Nothing is set aside, and a map again asks nothing again.
    assert_eq!(cc_extract::set_aside(&store, None).expect("aside").len(), 0);
    let ran = mapped(&app, &entry, &routes, &stub).await;
    let crate::work::Gate::Skimmed { report, .. } = &ran.gate else {
        panic!("the skim ran: {:?}", ran.gate);
    };
    assert_eq!((report.asked, report.already), (0, 2));
    assert_eq!(skims(&s1).len(), 2);
}

/// S363, criteria 3 and 4, in a map: where the reader puts low parts off, a long report whose every
/// passage the skim scores low is read at its opening and its closing, with the sample and the share
/// for coverage; the parts between are put off, kept, and said; and the next map, reading low parts
/// last, takes every one of them up and asks about no part twice.
#[tokio::test(flavor = "current_thread")]
async fn a_map_puts_low_parts_off_says_so_and_a_later_map_takes_them_up() {
    let t = TempDir::new("app-reader-queue").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    let mut text = String::new();
    for n in 0..600 {
        text.push_str(&format!(
            "Stock list line {n}: Ada Byron counted the plain shelf brackets in bay {n}.\n\n"
        ));
    }
    std::fs::write(folder.join("stock.md"), text.trim_end()).expect("write");

    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.1);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Stock", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let parts = {
        let store = app.open_project(&entry.id).expect("open");
        cc_extract::estimate(&store, &cc_graph::Ontology::base())
            .expect("estimate")
            .calls
    };
    assert!(parts >= 5, "a report of several parts: {parts}");
    let read = |stub: &StubServer| {
        stub.requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .map(|q| q.json().to_string())
            .filter(|body| body.contains("Types of thing you may record"))
            .count()
    };

    app.read_as(crate::ReaderMode::Defer);
    for _ in 0..40 {
        stub.script_chat(ChatScript::answer(ADA));
    }
    let ran = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel => panic!("a chat model routes to the extractor"),
    };
    let first = ran.reading.clone().expect("the queue planned the reading");
    assert!(first.put_off_low);
    assert_eq!(
        first.floors, 2,
        "its opening and its closing: {first:?} {:?}",
        ran.gate
    );
    assert_eq!(first.coverage, 1);
    let put_off = first.put_off();
    assert!(put_off >= 1, "{first:?}");
    assert_eq!(first.taken + put_off, parts);
    assert_eq!(first.deferred.get("low"), Some(&put_off));
    assert_eq!(ran.report.parts_done, first.taken);
    assert_eq!(ran.report.parts_deferred, put_off);
    assert!(
        first.words().contains(&format!(
            "put off and kept for a later reading: {put_off} scored low by the skim."
        )),
        "{}",
        first.words()
    );
    let asked_first = read(&stub);
    assert_eq!(asked_first, first.taken, "one call a part read");
    {
        let store = app.open_project(&entry.id).expect("open");
        let kept = cc_extract::reader::queue::deferred(&store, cc_extract::reader::queue::MAP)
            .expect("kept");
        assert_eq!(kept.len(), put_off);
    }

    // The next map, as a map reads by default: what was put off is taken up, and nothing is left.
    app.read_as(crate::ReaderMode::Order);
    for _ in 0..40 {
        stub.script_chat(ChatScript::answer(ADA));
    }
    let ran = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel => panic!("a chat model routes to the extractor"),
    };
    let second = ran.reading.expect("the queue planned the reading");
    assert_eq!((second.taken, second.taken_up), (put_off, put_off));
    assert_eq!((second.already, second.put_off()), (first.taken, 0));
    assert_eq!(ran.report.parts_done, put_off);
    assert_eq!(read(&stub), parts, "each part asked about once");
    let store = app.open_project(&entry.id).expect("open");
    assert!(
        cc_extract::reader::queue::deferred(&store, cc_extract::reader::queue::MAP)
            .expect("kept")
            .is_empty()
    );
}
