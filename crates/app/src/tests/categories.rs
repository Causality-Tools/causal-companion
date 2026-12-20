//! Story S365 (the Backlog's E27) in a map: a passage the skim finds to describe a kind of
//! relationship no link type names is put to the chat model once, the category it proposes is
//! admitted in code and stands as provisional, the map says so, the next map asks nothing, and the
//! person lists it, confirms it and takes it back. The chat model and System One are stubs on this
//! machine, their replies scripted, and the file is made up.

use super::adopt::open_app;
use super::*;

const S1: &str = "pplx-decider-flash:4b";
const TEXT: &str = "Tidewell Trust paid for the spring opening of the museum.";

/// One reply that serves every call of the map: what the passage holds, for the reading, and the
/// category proposed from it, for the categories' step.
fn reply() -> String {
    serde_json::json!({
        "entities": [
            {"type": "ORGANISATION", "name": "Tidewell Trust", "quote": "Tidewell Trust"},
            {"type": "EVENT", "name": "The spring opening", "quote": "the spring opening"}
        ],
        "relations": [
            {"from": "Tidewell Trust", "type": "PARTICIPATED_IN", "to": "The spring opening",
             "reason": "it paid for it", "quote": "Tidewell Trust paid for the spring opening"}
        ],
        "change": "add",
        "proposals": [{
            "name": "SPONSORS", "parent": "PARTICIPATED_IN", "family": "structural",
            "definition": "An organisation pays towards an event without running it.",
            "from": ["ORGANISATION"], "to": ["EVENT"], "direction": "directed",
            "differs": "Taking part covers anyone present; this is paying only.",
            "examples": [{"passage": "P1", "from": "Tidewell Trust", "to": "The spring opening",
                          "quote": "Tidewell Trust paid for the spring opening"}]
        }]
    })
    .to_string()
}

async fn mapped(
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
    stub: &StubServer,
) -> ExtractionRan {
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(&reply()));
    }
    match app.extract(entry, routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    }
}

/// The requests the chat stub was sent about the folder's categories.
fn category_asks(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .filter(|q| q.json().to_string().contains("new category of link"))
        .count()
}

/// Whether the link the passage states is in the map, under the link type every project shares,
/// and the categories kept beside it.
fn link(app: &App, entry: &ProjectEntry) -> (bool, Vec<String>) {
    let store = app.open_project(&entry.id).expect("open");
    let ontology = app.modules().ontology_of(&store).expect("ontology");
    let g = Graph::with_ontology(&store, ontology).expect("graph");
    let (from, to) = (
        cc_graph::NodeId::of("ORGANISATION", "Tidewell Trust"),
        cc_graph::NodeId::of("EVENT", "The spring opening"),
    );
    let there = g
        .edge(&from, "PARTICIPATED_IN", &to)
        .expect("read")
        .is_some();
    let on = cc_graph::Categories::open(&store)
        .expect("categories")
        .on_link(&from, "PARTICIPATED_IN", &to)
        .expect("read")
        .into_iter()
        .map(|s| s.category)
        .collect();
    (there, on)
}

#[tokio::test(flavor = "current_thread")]
async fn a_map_gains_a_category_says_so_and_the_person_confirms_and_takes_it_back() {
    let t = TempDir::new("app-categories").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("sponsors.md"), TEXT).expect("write");

    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    // The decision model answers the skim, and is sure the passage describes a relationship none
    // of the names fits.
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    let mut answers = serde_json::Map::new();
    let noul = |v: f64| serde_json::json!({"type": "noul", "noul": v});
    for name in ["worth", "causal", "subject", "unnamed"] {
        answers.insert(name.into(), noul(0.9));
    }
    for name in ["neighbours", "deep", "contradicts", "new", "gap"] {
        answers.insert(name.into(), noul(0.1));
    }
    answers.insert(
        "importance".into(),
        serde_json::json!({"type": "score", "score": 3.0,
            "probabilities": {"0": 0.01, "1": 0.01, "2": 0.01, "3": 0.97}}),
    );
    for link in cc_graph::BASE_EDGES {
        answers.insert(format!("topic_{link}"), noul(0.2));
    }
    s1.answer_questions("/v1/systemone", &serde_json::Value::Object(answers));
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    assert_eq!(app.categories(&entry).expect("none yet"), Vec::new());

    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let ran = mapped(&app, &entry, &routes, &stub).await;
    let report = ran.categories.clone().expect("the step ran");
    assert_eq!(
        (
            report.queued,
            report.asked,
            report.provisional.as_slice(),
            report.links
        ),
        (1, 1, &["SPONSORS".to_string()][..], 1),
        "{report:?}"
    );
    assert_eq!(
        report.words().as_deref(),
        Some(
            "Categories: 1 passage described a relationship none of the link types names. Added for this project, provisional until you confirm or take back: SPONSORS. 1 link now carries a new category."
        )
    );
    assert_eq!(category_asks(&stub), 1, "one request for the batch");

    // The link keeps the type every project shares, and the category is kept beside it: a
    // category is no type of link, so what a reading is keyed on cannot move with one.
    {
        let store = app.open_project(&entry.id).expect("open");
        let ontology = app.modules().ontology_of(&store).expect("ontology");
        assert!(!ontology.allows_edge("project.SPONSORS"));
    }
    assert_eq!(link(&app, &entry), (true, vec!["SPONSORS".to_string()]));
    let shown = app.categories(&entry).expect("listed");
    assert_eq!(shown.len(), 1);
    let c = &shown[0];
    assert_eq!(
        (
            c.name.as_str(),
            c.state,
            c.parent.as_str(),
            c.family,
            c.links
        ),
        (
            "SPONSORS",
            "provisional",
            "PARTICIPATED_IN",
            "structural",
            1
        )
    );
    assert_eq!(
        c.example.as_deref(),
        Some("Tidewell Trust paid for the spring opening")
    );
    assert_eq!(c.proposed_by, "qwen3.8:27b");

    // The next map of the unchanged folder reads nothing again and asks for no category.
    let skims = s1
        .requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        // The skim's requests: the focus step asks the same model about pairs (S366).
        .filter(|q| q.json().to_string().contains("\"importance\""))
        .count();
    let again = mapped(&app, &entry, &routes, &stub).await;
    assert_eq!(
        (again.report.parts_done, again.report.parts_skipped),
        (0, 1),
        "no part is read again"
    );
    assert_eq!(
        (
            again.report.retracted.edges,
            again.report.retracted.evidence_links
        ),
        (0, 0)
    );
    assert_eq!(category_asks(&stub), 1, "no second request");
    assert_eq!(again.categories.as_ref().and_then(|c| c.words()), None);
    assert_eq!(
        s1.requests()
            .iter()
            .filter(|q| q.path == "/v1/systemone")
            .filter(|q| q.json().to_string().contains("\"importance\""))
            .count(),
        skims,
        "no passage is skimmed again"
    );
    assert_eq!(link(&app, &entry), (true, vec!["SPONSORS".to_string()]));

    // The person's yes, then their change of mind: the link stands, as it was before the category.
    assert_eq!(
        app.confirm_category(&entry, "SPONSORS").expect("confirmed"),
        "SPONSORS is confirmed for Harbour Glass: links may be sorted into it from the next map on."
    );
    assert_eq!(
        app.categories(&entry).expect("listed")[0].state,
        "confirmed"
    );
    assert_eq!(
        app.take_back_category(&entry, "SPONSORS")
            .expect("taken back"),
        "SPONSORS is taken back for Harbour Glass: 1 link stands without it, and 0 links only it had made are removed. 1 passage waits again for a category. The Wiki catches up at the next map."
    );
    assert_eq!(link(&app, &entry), (true, Vec::new()));
    let shown = app.categories(&entry).expect("listed");
    assert_eq!((shown[0].state, shown[0].links), ("taken back", 0));
    let failed = app
        .reject_category(&entry, "SPONSORS")
        .expect_err("it does not wait");
    assert!(failed.to_string().contains("SPONSORS"), "{failed}");
    // The map after reads nothing again. Its passage is put once more, the chat model told the name
    // was turned down; proposed again all the same, the name is refused in code, and that is the end.
    let after = mapped(&app, &entry, &routes, &stub).await;
    assert_eq!(after.report.parts_done, 0);
    assert_eq!(category_asks(&stub), 2);
    let asked = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .map(|q| q.json().to_string())
        .rfind(|q| q.contains("new category of link"))
        .expect("the request");
    assert!(
        asked.contains("Turned down before, so never to be proposed again under this or a similar name: SPONSORS."),
        "{asked}"
    );
    let report = after.categories.expect("the step ran");
    assert_eq!(
        report.refused,
        ["SPONSORS: SPONSORS was turned down or taken back before"]
    );
    assert!(report.provisional.is_empty());
    assert_eq!(link(&app, &entry), (true, Vec::new()));
    let last = mapped(&app, &entry, &routes, &stub).await;
    assert_eq!(
        category_asks(&stub),
        2,
        "a passage is put once for each time it waits"
    );
    assert_eq!(last.categories.and_then(|c| c.words()), None);
}
