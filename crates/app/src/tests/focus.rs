//! Story S366 (the Backlog's E27) in a map: the things a passage names are paired by rule,
//! the decision model says what the passage states of the pair, code's policy writes the link with
//! its evidence, the map says so, the next map asks nothing again, and the person lists what was
//! classified. Story S368: the Wiki's prose follows what the step changed, and nothing else. The
//! chat model and System One are stubs on this machine, their replies scripted, and the file is
//! made up.

use super::adopt::open_app;
use super::*;

pub(super) const S1: &str = "pplx-decider-flash:4b";
pub(super) const TEXT: &str = "The Tidewell appeal paid for the spring opening of the museum.";

/// The reading's reply: the two things, and that the appeal took part.
pub(super) fn reply() -> String {
    serde_json::json!({
        "entities": [
            {"type": "ORGANISATION", "name": "The Tidewell appeal", "quote": "The Tidewell appeal"},
            {"type": "EVENT", "name": "The spring opening", "quote": "the spring opening"}
        ],
        "relations": [
            {"from": "The Tidewell appeal", "type": "PARTICIPATED_IN", "to": "The spring opening",
             "reason": "it paid for it", "quote": "The Tidewell appeal paid for the spring opening"}
        ]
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

pub(super) fn decisions(s1: &StubServer) -> usize {
    s1.requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .count()
}

#[tokio::test(flavor = "current_thread")]
async fn a_map_classifies_a_link_by_decision_says_so_and_asks_nothing_again() {
    let t = TempDir::new("app-focus").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("sponsors.md"), TEXT).expect("write");

    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    // The decision model answers the skim, which finds the passage causal, and then the two
    // requests of the focus step: the passage states a relationship of the pair, and of the links
    // offered it states one (the appeal decided the opening), as the document's own
    // assertion.
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    answer(&s1, "stated");
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    assert_eq!(app.proposals(&entry).expect("none yet"), Vec::new());

    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let ran = mapped(&app, &entry, &routes, &stub).await;
    let report = ran.focus.clone().expect("the step ran");
    assert_eq!(
        (
            report.passages,
            report.pairs,
            report.written,
            report.held,
            report.failed
        ),
        (1, 1, 1, 0, 0),
        "{report:?}"
    );
    assert_eq!(
        report.words().as_deref(),
        Some(
            "Links by decision: 1 passage looked at, 1 pair of things put to the decision model. 1 link written; 0 kept as proposals, not established."
        )
    );
    // The second request offered the links the two kinds allow, and not again the one the reading
    // had written; the model chose the decision.
    let asked: Vec<String> = s1
        .requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .map(|q| q.json().to_string())
        .filter(|q| q.contains("link_0"))
        .collect();
    assert_eq!(asked.len(), 1, "one request for the pair");
    assert!(asked[0].contains("made the decision, or gave the approval or ruling, that is"));
    assert!(!asked[0].contains("took part in"));
    assert!(
        asked[0].contains(TEXT),
        "the state is the passage's own text"
    );

    let shown = app.proposals(&entry).expect("listed");
    assert_eq!(shown.len(), 1);
    let p = &shown[0];
    assert_eq!(
        (p.from.as_str(), p.link.as_str(), p.to.as_str(), p.written),
        ("The Tidewell appeal", "DECIDED", "The spring opening", true)
    );
    assert_eq!(
        (p.stance, p.speaker, p.path.as_str()),
        ("stated as fact", "by the document itself", "sponsors.md")
    );
    // No host here serves Locate: the reading's span stands in, because it names both ends.
    assert_eq!(
        p.quote.as_deref(),
        Some("The Tidewell appeal paid for the spring opening")
    );
    {
        let store = app.open_project(&entry.id).expect("open");
        let g = Graph::new(&store).expect("graph");
        let link = g
            .edge(
                &cc_graph::NodeId::of("ORGANISATION", "The Tidewell appeal"),
                "DECIDED",
                &cc_graph::NodeId::of("EVENT", "The spring opening"),
            )
            .expect("read")
            .expect("the link");
        assert!(link.reason.as_str().contains("classified as DECIDED"));
        assert_eq!(link.evidence_ids.len(), 1);
    }

    // The next map of the unchanged folder reads nothing, asks the decision model nothing, and
    // takes nothing back.
    let before = decisions(&s1);
    let again = mapped(&app, &entry, &routes, &stub).await;
    assert_eq!(
        (again.report.parts_done, again.report.retracted.edges),
        (0, 0)
    );
    assert_eq!(decisions(&s1), before, "no passage is asked about again");
    assert_eq!(again.focus.as_ref().and_then(|f| f.words()), None);
    assert_eq!(app.proposals(&entry).expect("listed").len(), 1);
}

/// The decision model says `standing` of the one pair and, when it is asked which link the passage
/// states, chooses the decision (S376).
pub(super) fn answer(s1: &StubServer, standing: &str) {
    s1.answer_questions("/v1/systemone", &says(standing));
    s1.answer_choosing(cc_extract::focus::LINK, "made the decision", 0.95);
}

/// What the decision model says of the one pair: whether the passage states a relationship, and,
/// of the link it chose, its way, stance and speaker, as the document's own assertion.
pub(super) fn says(standing: &str) -> serde_json::Value {
    let choice = |key: &str, all: &[&str]| {
        let mut p = serde_json::Map::new();
        let rest = 0.03 / (all.len() - 1) as f64;
        for o in all {
            p.insert(
                (*o).into(),
                serde_json::json!(if *o == key { 0.97 } else { rest }),
            );
        }
        serde_json::json!({"type": "choice", "choice": key, "probabilities": p})
    };
    let mut answers = serde_json::Map::new();
    answers.insert(
        "pair_0".into(),
        choice(standing, &["stated", "none", "thin", "denied"]),
    );
    answers.insert(
        "way".into(),
        choice("a_to_b", &["a_to_b", "b_to_a", "both", "unclear"]),
    );
    answers.insert(
        "stance".into(),
        choice("asserted", &["asserted", "supposed", "denied", "disputed"]),
    );
    answers.insert(
        "speaker".into(),
        choice("source", &["source", "named", "unclear"]),
    );
    serde_json::Value::Object(answers)
}

/// The chat calls that asked for a page's overview, each one's body.
fn overviews_asked(stub: &StubServer) -> Vec<String> {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .filter(|b| b.contains("You write the overview at the top of one page"))
        .collect()
}

pub(super) async fn ran(app: &App, entry: &ProjectEntry, routes: &Routes) -> ExtractionRan {
    match app.extract(entry, routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    }
}

/// S368, criterion 4, and going back (criterion 5): the Wiki is written from the graph the step
/// left, by the mechanism there is. A link the step wrote is among the facts of the page whose
/// overview is asked for; a map that changes nothing asks for no overview; and when the step's
/// links are taken back, the page whose facts changed is asked for again, once.
#[tokio::test(flavor = "current_thread")]
async fn the_wiki_is_rewritten_only_where_a_classified_link_changed_a_pages_facts() {
    let t = TempDir::new("app-focus-wiki").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("sponsors.md"), format!("# Sponsors\n\n{TEXT}")).expect("write");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    answer(&s1, "stated");
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");

    let summary = r#"{"sentences":[{"text":"It is about the opening.","quote":"the"}]}"#;
    let whole = r#"{"sentences":[{"text":"The folder tells of an opening.","rests_on":["S1"]}]}"#;
    let digest = r#"{"summary":"The Tidewell appeal paid for the opening [c1.2]."}"#;
    let overview =
        r#"{"overview":"The Tidewell appeal paid for the spring opening of the museum [e1]."}"#;
    for answer in [reply().as_str(), summary, whole, digest, overview] {
        stub.script_chat(ChatScript::answer(answer));
    }
    let first = ran(&app, &entry, &routes).await;
    assert_eq!(
        first.focus.as_ref().map(|f| f.written),
        Some(1),
        "{:?}",
        first.focus
    );
    let wiki = first.wiki.expect("wiki");
    assert_eq!((wiki.written, wiki.unchanged), (1, 0), "{wiki:?}");
    let asked = overviews_asked(&stub);
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].contains("The Tidewell appeal -DECIDED-> The spring opening"),
        "the link the step wrote is among the page's facts: {}",
        asked[0]
    );
    let chat_calls = |stub: &StubServer| {
        stub.requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .count()
    };

    // Nothing changed: the step asks nothing, no fact moved, and no prose is asked for.
    let (chats, asks) = (chat_calls(&stub), decisions(&s1));
    let second = ran(&app, &entry, &routes).await;
    let wiki = second.wiki.expect("wiki");
    assert_eq!((wiki.written, wiki.unchanged), (0, 1), "{wiki:?}");
    assert_eq!((chat_calls(&stub), decisions(&s1)), (chats, asks));

    // Going back: what the step classified is taken back, and its tables with it. The next map
    // puts the link back from the answer the app kept, asking the decision model nothing, so the
    // page's facts are as they were and no prose is asked for.
    let back = || {
        let store = app.open_project(&entry.id).expect("open");
        cc_graph::forget_proposals(&store).expect("the way back");
    };
    back();
    assert_eq!(app.proposals(&entry).expect("listed"), Vec::new());
    let restored = ran(&app, &entry, &routes).await;
    assert_eq!(restored.focus.as_ref().map(|f| f.written), Some(1));
    let wiki = restored.wiki.expect("wiki");
    assert_eq!((wiki.written, wiki.unchanged), (0, 1), "{wiki:?}");
    // Who, when and where (S427) went back with them, and is asked afresh, once: the reading has since
    // put more in the map for the names to bear on.
    assert_eq!((chat_calls(&stub), decisions(&s1)), (chats, asks + 1));

    // Back again, the kept answers dropped, and the decision model now finds no relationship: the
    // link stays away. The prose that told of it is asked for again, the chapter's digest and the
    // front page's overview, and no other call is made of the chat model.
    back();
    app.cache.forget_project(&entry.id).expect("kept answers");
    s1.answer_questions("/v1/systemone", &says("none"));
    for answer in [
        r#"{"summary":"The Tidewell appeal came before the spring opening [c1.3]."}"#,
        r#"{"overview":"The Tidewell appeal came before the spring opening of the museum [e1]."}"#,
    ] {
        stub.script_chat(ChatScript::answer(answer));
    }
    let third = ran(&app, &entry, &routes).await;
    let report = third.focus.clone().expect("the step ran again");
    assert_eq!(
        (report.passages, report.written, report.no_relation),
        (1, 0, 1),
        "{report:?}"
    );
    let wiki = third.wiki.expect("wiki");
    assert_eq!((wiki.written, wiki.unchanged), (1, 0), "{wiki:?}");
    let asked = overviews_asked(&stub);
    assert_eq!(asked.len(), 2);
    assert!(!asked[1].contains("DECIDED"));
    assert!(asked[1].contains("The Tidewell appeal -PARTICIPATED_IN-> The spring opening"));
    let since: Vec<String> = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .skip(chats)
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .collect();
    assert_eq!(since.len(), 2, "the digest, the overview and nothing else");
    assert!(since[0].contains("You write the digest of one chapter"));
    assert!(!since[0].contains("DECIDED"));
    assert!(since[1].contains("You write the overview at the top of one page"));
    assert_eq!(app.proposals(&entry).expect("listed"), Vec::new());
}
