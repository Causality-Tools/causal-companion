//! Story S362 (the Backlog's E27), the reader in a map: with a decision model routed, a map
//! skims each passage of the folders' documents in one request and keeps its card, in the gate's
//! place, and sets nothing aside; with none, it reads every passage as before and says so. The chat
//! model and System One are stubs on this machine, and every file is made up.

use super::adopt::open_app;
use super::*;

const S1: &str = "pplx-decider-flash:4b";
pub(super) const ADA: &str =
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
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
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
        crate::ReaderMode::Defer,
        "the reader is how a map reads: deferring, by default (S409)"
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
    assert_eq!(ran.report.parts_done, 2);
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
    // A passage the labelled gate set aside in an older project (S381) is cleared by the next map,
    // which asks nothing again.
    let aside = || {
        store
            .db()
            .rows("SELECT 1 FROM gate_set_aside", &[])
            .expect("aside")
            .len()
    };
    assert_eq!(aside(), 0);
    store
        .db()
        .exec(
            "INSERT INTO gate_set_aside (chunk_id, item, model, yes, line)
             SELECT id, 'x', 'm', 10, 150 FROM chunk LIMIT 1",
            &[],
        )
        .expect("set aside before");
    assert_eq!(aside(), 1);
    let ran = mapped(&app, &entry, &routes, &stub).await;
    assert_eq!(aside(), 0, "cleared");
    let crate::work::Gate::Skimmed { report, .. } = &ran.gate else {
        panic!("the skim ran: {:?}", ran.gate);
    };
    assert_eq!((report.asked, report.already), (0, 2));
    assert_eq!(skims(&s1).len(), 2);
}

/// S363, criteria 3 and 4, in a map: where the reader puts low parts off, a long report whose every
/// passage the skim scores low is read at its opening and its closing, with the sample and the share
/// for coverage; the parts between are put off, kept, and said; and the next map, reading low parts
/// last, takes every one of them up and asks about no part twice. Inverted (S406): a passage the
/// skim scores low is never left over for the chat model, so each part taken is mapped by code and
/// System One, and none is read by the chat model.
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
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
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
    // What is put off is not looked at for things either (S409): only the passages a part to be
    // read holds.
    let found = ran.found.clone().expect("things were looked for");
    assert!(
        found.passages < ran.report.passages,
        "{found:?} {:?}",
        ran.report
    );
    assert_eq!(
        (ran.report.parts_done, ran.report.parts_by_code),
        (0, first.taken)
    );
    assert_eq!(ran.report.parts_deferred, put_off);
    assert!(
        first.words().contains(&format!(
            "put off and kept for a later reading: {put_off} scored low by the skim."
        )),
        "{}",
        first.words()
    );
    assert_eq!(read(&stub), 0, "nothing left over for the chat model");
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
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    };
    let second = ran.reading.expect("the queue planned the reading");
    assert_eq!((second.taken, second.taken_up), (put_off, put_off));
    assert_eq!((second.already, second.put_off()), (first.taken, 0));
    assert_eq!(
        (ran.report.parts_done, ran.report.parts_by_code),
        (0, put_off)
    );
    assert_eq!(read(&stub), 0, "nothing left over for the chat model");
    let store = app.open_project(&entry.id).expect("open");
    assert!(
        cc_extract::reader::queue::deferred(&store, cc_extract::reader::queue::MAP)
            .expect("kept")
            .is_empty()
    );
}

const POSTPONED: &str = "Zoë Okafor decided on 24 February to postpone the opening, because the glass furnace had failed.";

/// Where `words` sits in `text`: in characters, and in UTF-8 bytes.
fn place_of(text: &str, words: &str) -> ((usize, usize), (usize, usize)) {
    let byte = text.find(words).expect("there");
    let start = text[..byte].chars().count();
    (
        (start, start + words.chars().count()),
        (byte, byte + words.len()),
    )
}

/// S364, end to end in the app: a passage's evidence comes from the extraction where no host serves
/// Locate; from Locate where a host was found to serve it, each span placed from the unit that host
/// counts in and kept only as the source's own words inside the passage; and from the extraction
/// again when Locate's reply fails its checks. A recording stands in for the model: it is
/// hand-written on made-up text, and says so.
#[tokio::test(flavor = "current_thread")]
async fn a_passages_evidence_is_located_where_a_host_serves_it_and_extracted_where_none_does() {
    let t = TempDir::new("app-reader-locate").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("decision.md"), POSTPONED).expect("write");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Opening", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(
            r#"{"entities":[{"type":"PERSON","name":"Zoë Okafor","quote":"Zoë Okafor decided"}],"relations":[]}"#,
        ));
    }
    app.extract(&entry, &routes, |_| {}).await.expect("ran");
    let (chunk, ontology) = {
        let store = app.open_project(&entry.id).expect("open");
        let doc = cc_ingest::documents(&store).expect("docs").remove(0).id;
        let chunk = cc_ingest::chunks(&store, &doc).expect("chunks").remove(0);
        (chunk, cc_graph::Ontology::base())
    };
    assert_eq!(chunk.text, POSTPONED);
    // What to find is put as Locate takes it: in plain words that name it, not as a question. Asked
    // "Why was the opening postponed?" on its own, the model found no span in this sentence.
    let what = "The reason the opening was postponed";

    // Criterion 4: no host serves Locate, so the spans are the extraction's, checked.
    assert!(routes.locate_model(Some(&entry.id)).is_none());
    let extracted = app
        .evidence_in(&entry, &routes, &chunk.id, what)
        .await
        .expect("found");
    use cc_extract::reader::locate::FoundBy;
    assert_eq!(extracted.by, FoundBy::Extraction);
    assert_eq!(extracted.found.len(), 1);
    assert_eq!(extracted.found[0].text, "Zoë Okafor decided");
    assert_eq!(
        extracted.words(),
        "1 span from the extraction there is, checked against the source (no host this project may use serves Locate)."
    );

    // The recording, replayed: Locate's spans, each the source's own words at its place. It is the
    // model's own reply to this made-up sentence, and says which model sent it (S360).
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("locate-made-up-recording.json")).expect("json");
    assert!(
        recording[0]["note"]
            .as_str()
            .is_some_and(|n| n.starts_with("Recorded on ") && n.contains("as the model sent it")),
        "a recording says where it came from"
    );
    let replay = cc_models::ReplayDecisions::from_json(
        &recording,
        "perplexity-ai/pplx-decider-v1.3",
        "a decision service, recorded",
    )
    .expect("a recording");
    let store = app.open_project(&entry.id).expect("open");
    let located = crate::reader::evidence_with(&store, &ontology, &chunk.id, what, Some(&replay))
        .await
        .expect("found");
    assert_eq!((located.by, located.refused), (FoundBy::Locate, 0));
    let words: Vec<&str> = located.found.iter().map(|f| f.text.as_str()).collect();
    assert_eq!(words, ["the glass furnace had failed"]);
    for f in &located.found {
        assert_eq!(
            cc_ingest::slice_chars(POSTPONED, f.start - chunk.start, f.end - chunk.start),
            Some(f.text.as_str())
        );
    }
    drop(store);

    // A host found to serve Locate, counting UTF-8 bytes: the route is made, and a span after the
    // accent is placed from bytes at its characters.
    let (chars, bytes) = place_of(POSTPONED, "glass furnace had failed");
    assert_ne!(chars, bytes, "the accent moves the bytes on");
    let s1 = system_one_host(
        "pplx-decider-v1.3:27b",
        serde_json::json!({
            "who": {"type": "locate", "spans": [
                {"start": 76, "end": 88, "text": "Maria Keller", "score": 0.97}]},
            "signer": {"type": "locate", "spans": [
                {"start": 44, "end": 56, "text": "Maria Keller", "score": 0.97}]},
            "span": {"type": "locate", "spans": [
                {"start": bytes.0, "end": bytes.1, "text": "glass furnace had failed", "score": 0.9}]},
        }),
    )
    .await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(routes.locate().is_some(), "its probe found Locate served");
    let by_host = app
        .evidence_in(&entry, &routes, &chunk.id, what)
        .await
        .expect("found");
    assert_eq!(by_host.by, FoundBy::Locate);
    assert_eq!(by_host.found.len(), 1);
    let f = &by_host.found[0];
    assert_eq!(
        (f.start, f.end, f.text.as_str()),
        (
            chunk.start + chars.0,
            chunk.start + chars.1,
            "glass furnace had failed"
        )
    );
    // What it was sent: the passage's own text, and nothing else, in a request of its own.
    let asked: Vec<serde_json::Value> = s1
        .requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .map(|q| q.json())
        .filter(|v| v["questions"].get("span").is_some())
        .collect();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["state"], POSTPONED);
    assert_eq!(
        asked[0]["questions"].as_object().map(|q| q.len()),
        Some(1),
        "spans are asked alone"
    );

    // Criterion 5: a reply whose span is not the passage's text at its offsets is refused whole, the
    // words never looked for elsewhere; the extraction's spans stand in, and the telling says why.
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({"span": {"type": "locate", "spans": [
            {"start": bytes.0 + 2, "end": bytes.1 + 2, "text": "glass furnace had failed", "score": 0.9}]}}),
    );
    let refused = app
        .evidence_in(&entry, &routes.uncached(), &chunk.id, what)
        .await
        .expect("found");
    assert_eq!(refused.by, FoundBy::Extraction);
    assert_eq!(refused.found, extracted.found);
    assert!(
        refused
            .locate_not_used
            .as_deref()
            .is_some_and(|why| why.starts_with("Locate did not answer: ")),
        "{:?}",
        refused.locate_not_used
    );
}

/// S385: a skim whose own last requests mark the decision model as not answering, with no request
/// after them to hear so, is counted lost all the same: one passage, tried three times, each failing,
/// so nothing it did not skim goes to the chat model in its place.
#[tokio::test(flavor = "current_thread")]
async fn a_skim_whose_last_tries_mark_the_model_away_is_counted_lost() {
    let t = TempDir::new("app-s385-last-lost").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("note.md"),
        "Ada Byron counted the plain shelf brackets.",
    )
    .expect("write");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Note", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    s1.respond_json(
        "/v1/systemone",
        503,
        &serde_json::json!({"error": "the model is not loaded"}),
    );
    for _ in 0..10 {
        stub.script_chat(ChatScript::answer(ADA));
    }
    let ran = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    };
    let Gate::Skimmed { report: skim, .. } = &ran.gate else {
        panic!("the skim began: {:?}", ran.gate);
    };
    assert_eq!((skim.asked, skim.failed), (0, 1), "{skim:?}");
    assert!(skim.lost, "its own tries marked the model away: {skim:?}");
    assert_eq!(read_closely(&stub), 0, "nothing read in the skim's place");
}

/// A folder of one long made-up report and one short note, with a chat host and a decision host,
/// mapped as far as the passages: the app, the project, the two hosts and how many parts a whole
/// reading asks about.
pub(super) async fn stock_project(
    t: &TempDir,
) -> (
    crate::App,
    crate::ProjectEntry,
    StubServer,
    StubServer,
    usize,
) {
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
    s1.answers_the_skim(0.9);
    let app = open_app(t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Stock", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let parts = {
        let store = app.open_project(&entry.id).expect("open");
        cc_extract::estimate(&store, &cc_graph::Ontology::base())
            .expect("estimate")
            .calls
    };
    assert!(parts >= 5, "a report of several parts: {parts}");
    (app, entry, stub, s1, parts)
}

/// The parts the chat model was asked to read closely.
pub(super) fn read_closely(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .map(|q| q.json().to_string())
        .filter(|body| body.contains("Types of thing you may record"))
        .count()
}

/// S372, criteria 1 to 3 (ADR 0129): a decision model that stops answering during a map pauses the
/// skim and the reading it orders. No part goes to the chat model in its place, what is unread is
/// kept as deferred work with that reason, the joining is not handed to the chat model either, and
/// the map says so. Once it answers again, the next map takes everything up.
#[tokio::test(flavor = "current_thread")]
async fn a_decision_model_that_stops_answering_pauses_the_map_and_the_next_map_takes_it_up() {
    let t = TempDir::new("app-s372-lost").expect("temp");
    let (app, entry, stub, s1, parts) = stock_project(&t).await;
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let at = routes
        .system_one()
        .expect("a decision model answers")
        .client
        .host()
        .base_url
        .clone();
    // Its host fails every request from here on.
    s1.respond_json(
        "/v1/systemone",
        503,
        &serde_json::json!({"error": "the model is not loaded"}),
    );
    for _ in 0..40 {
        stub.script_chat(ChatScript::answer(ADA));
    }
    let ran = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    };
    let Gate::Skimmed { report: skim, .. } = &ran.gate else {
        panic!("the skim began: {:?}", ran.gate);
    };
    assert!(skim.lost && skim.asked == 0, "{skim:?}");
    assert!(
        ran.gate
            .words()
            .contains("The decision model stopped answering part way"),
        "{}",
        ran.gate.words()
    );
    assert_eq!(read_closely(&stub), 0, "nothing read in the skim's place");
    let first = ran.reading.clone().expect("a paused reading says so");
    assert_eq!((first.taken, first.put_off()), (0, parts));
    assert_eq!(first.deferred.get("unanswered"), Some(&parts));
    assert!(
        first
            .words()
            .contains("not skimmed, the decision model not answering"),
        "{}",
        first.words()
    );
    assert_eq!(
        ran.joining,
        Joining::Skipped("the decision model was not answering".into())
    );
    // Asked a handful of times, then not at all: the rest failed at once, unsent.
    let sent = s1
        .requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone" && q.json().to_string().contains("Stock list"))
        .count();
    assert!(
        sent <= 8 * 3,
        "it was not asked about every passage: {sent}"
    );
    {
        let store = app.open_project(&entry.id).expect("open");
        let kept = cc_extract::reader::queue::deferred(&store, cc_extract::reader::queue::MAP)
            .expect("kept");
        assert_eq!(kept.len(), parts);
    }

    // It answers again, and a request has been let through to hear so; it finds no things, so
    // what it skims likely is left over for the chat model (S406).
    s1.answers_the_decision_test();
    s1.answers_the_skim(0.9);
    s1.finds_no_things();
    cc_models::HostQueue::of(&at).heard(S1, true);
    for _ in 0..40 {
        stub.script_chat(ChatScript::answer(ADA));
    }
    let ran = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    };
    let second = ran.reading.expect("the queue planned the reading");
    assert_eq!((second.taken, second.taken_up), (parts, parts));
    assert_eq!(second.put_off(), 0);
    assert_eq!(read_closely(&stub), parts, "each part asked about once");
}

/// S372, criterion 1 (ADR 0129): a decision model that is set up, on a host that cannot be read as
/// the map begins, is not the same as none set up. The routes say it is away, the map skims
/// nothing and reads nothing in the skim's place, and says so.
#[tokio::test(flavor = "current_thread")]
async fn a_decision_model_away_as_the_map_begins_is_not_read_around() {
    let t = TempDir::new("app-s372-away").expect("temp");
    let (app, entry, stub, s1, parts) = stock_project(&t).await;
    for path in ["/api/tags", "/api/version", "/api/ps"] {
        s1.respond_json(path, 503, &serde_json::json!({"error": "starting"}));
    }
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(routes.system_one().is_none());
    let away = routes.decision_away().expect("set up, and away");
    assert!(away.starts_with(S1), "{away}");
    for _ in 0..40 {
        stub.script_chat(ChatScript::answer(ADA));
    }
    let ran = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    };
    assert!(matches!(ran.gate, Gate::Away { .. }), "{:?}", ran.gate);
    assert!(
        ran.gate.words().contains("is not answering"),
        "{}",
        ran.gate.words()
    );
    assert_eq!(read_closely(&stub), 0, "nothing read in the skim's place");
    let reading = ran.reading.expect("a paused reading says so");
    assert_eq!(reading.deferred.get("unanswered"), Some(&parts));
}
