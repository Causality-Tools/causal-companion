//! Story S367 through the app's own ask: a plain fact the map holds is answered from the map's
//! links and the quotes behind them, in a fixed form, with no plan and no writing asked of the chat
//! model; the answer is then checked fact by fact like any other. The folder is the demo's, the
//! chat model and the decision model stubs, and nothing here leaves this computer.

use super::pick::{chats, project};
use super::*;
use cc_core::Outcome;
use serde_json::json;

pub(super) fn sure(of: &str) -> serde_json::Value {
    json!({"type": "choice", "choice": of, "probabilities": {of: 1.0}, "confidence": 0.9})
}

/// A decision quoted in the map: who decided, the event, and the link between them with its quote.
pub(super) fn a_decision_in_the_map(app: &App, entry: &ProjectEntry) {
    let store = app.open_project(&entry.id).expect("open");
    let doc = cc_ingest::documents(&store).expect("documents").remove(0);
    let g = cc_graph::Graph::new(&store).expect("graph");
    let helen = g
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .expect("helen");
    let later = g
        .add_node(cc_graph::NewNode::new("EVENT", "the postponement"))
        .expect("postponement");
    g.add_edge(cc_graph::NewEdge {
        from: helen,
        kind: "DECIDED".into(),
        to: later,
        reason: cc_graph::Reason::new("she wrote to say so").expect("reason"),
        deterministic: false,
        evidence: vec![cc_graph::NewEvidence {
            doc_id: doc.id,
            start: 2,
            end: 30,
            snippet: "the decision to postpone was mine".into(),
        }],
    })
    .expect("decided");
}

/// System One sure the question is a plain fact and sure the link bears on it: code walks the map,
/// fetches the link's quotes, and writes the answer down. The chat model is asked nothing until
/// the answer is checked against its sources, and the answer says what it is.
#[tokio::test(flavor = "current_thread")]
async fn a_plain_fact_is_answered_from_the_map_and_no_model_writes_it() {
    let t = TempDir::new("app-s367-fact").expect("temp");
    let (app, entry, stub, s1) = project(&t, "fact").await;
    s1.answer_offering("take", &sure("leave"));
    s1.answer_offering("answers", &sure("answers"));
    a_decision_in_the_map(&app, &entry);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let before = chats(&stub);
    // The check of the answer's one claim, the one fact code wrote it as (S441): whether its quote
    // states it, which this System One does not answer, so the chat model judges it.
    stub.script_chat(ChatScript::answer(
        r#"{"stated":true,"why":"The passage says so."}"#,
    ));
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &entry,
            "Who decided the postponement?",
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    assert_eq!(chats(&stub) - before, 1, "only the check of the claim");
    assert!(frames.iter().any(
        |f| matches!(f, cc_core::Frame::StepStarted { words, role: None, .. } if words == "Answering from the map")
    ));
    let answer = asked.answer.expect("an answer");
    assert_eq!(answer.claims.len(), 1, "{:?}", answer.claims);
    assert_eq!(
        answer.claims[0].text,
        "Helen Okafor decided the postponement."
    );
    assert!(answer.verified, "{}", answer.verdict);
    assert!(
        answer.caveats.iter().any(|c| c == cc_core::FROM_THE_MAP),
        "{:?}",
        answer.caveats
    );
    let support = answer.support.expect("the claim was checked");
    assert_eq!((support.claims, support.stated), (1, 1), "{support:?}");
}

/// A claim the check corrects is a model's words: the answer no longer says no model wrote it.
#[test]
fn an_answer_from_the_map_that_the_check_corrected_says_so() {
    assert_eq!(
        crate::work::corrected_from_the_map(1),
        "Taken from the map's links as they stand, each with the quotes kept for it; the check against those quotes then corrected one claim's words."
    );
}

/// Story S378: a thing the question names comes with the links the map holds of it, each as it
/// reads and with its quote, those sharing the question's words first: what System One is shown when
/// it chooses whether the map answers the question.
#[tokio::test(flavor = "current_thread")]
async fn a_named_thing_comes_with_its_links_and_quotes_those_the_question_asks_about_first() {
    let t = TempDir::new("app-s378-shown").expect("temp");
    let (app, entry, _stub, _s1) = project(&t, "fact").await;
    a_decision_in_the_map(&app, &entry);
    let store = app.open_project(&entry.id).expect("open");
    let doc = cc_ingest::documents(&store).expect("documents").remove(0);
    let g = cc_graph::Graph::new(&store).expect("graph");
    let gallery = g
        .add_node(cc_graph::NewNode::new("PLACE", "the Lamp Room gallery"))
        .expect("gallery");
    // Walked first, by its kind, and sharing one word of the question where the decision shares two.
    g.add_edge(cc_graph::NewEdge {
        from: cc_graph::NodeId::of("EVENT", "the postponement"),
        kind: "CONCERNS".into(),
        to: gallery,
        reason: cc_graph::Reason::new("the gallery is where it opens").expect("reason"),
        deterministic: false,
        evidence: vec![cc_graph::NewEvidence {
            doc_id: doc.id,
            start: 40,
            end: 60,
            snippet: "the gallery stays closed".into(),
        }],
    })
    .expect("concerns");
    let found =
        crate::work::task_candidates(&store, "Who decided the postponement?").expect("candidates");
    assert_eq!(
        found,
        [cc_core::Candidate::Thing {
            name: "the postponement".into(),
            links: vec![
                "Helen Okafor decided the postponement: \"the decision to postpone was mine\""
                    .into(),
                "the postponement concerns the Lamp Room gallery: \"the gallery stays closed\""
                    .into(),
            ],
            found: false,
        }]
    );
}

/// Story S378: a question that names a thing of the map only in other words finds it by the links
/// whose names and quote share its words. "Who decided to postpone the opening?" names neither "the
/// spring exhibition" nor "the exhibition opening", but the decision quoted as "decided ... to
/// postpone the opening" is shown first, above the later decision to open, and its reason is the
/// quote's to give: a link written by decision says only how it was made.
#[tokio::test(flavor = "current_thread")]
async fn a_thing_named_in_other_words_is_found_by_its_links_and_their_quotes() {
    let t = TempDir::new("app-s378-other-words").expect("temp");
    let (app, entry, _stub, _s1) = project(&t, "fact").await;
    let store = app.open_project(&entry.id).expect("open");
    let doc = cc_ingest::documents(&store).expect("documents").remove(0);
    let g = cc_graph::Graph::new(&store).expect("graph");
    let helen = g
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .expect("helen");
    let decided = |to: &str, kind: &str, at: usize, quote: &str| {
        let to = g.add_node(cc_graph::NewNode::new(kind, to)).expect("thing");
        g.add_edge(cc_graph::NewEdge {
            from: helen.clone(),
            kind: "DECIDED".into(),
            to,
            reason: cc_graph::Reason::new(
                "Stated in the passage quoted, as the source's own assertion; classified as DECIDED by a stub.",
            )
            .expect("reason"),
            deterministic: false,
            evidence: vec![cc_graph::NewEvidence {
                doc_id: doc.id.clone(),
                start: at,
                end: at + quote.len(),
                snippet: quote.into(),
            }],
        })
        .expect("decided");
    };
    decided(
        "exhibition opening",
        "EVENT",
        200,
        "Helen Okafor decided to open the exhibition on 3 April 2026 instead.",
    );
    decided(
        "spring exhibition",
        "EVENT",
        10,
        "Helen Okafor decided on 24 February 2026 to postpone the opening of the spring exhibition.",
    );
    let found = crate::work::task_candidates(&store, "Who decided to postpone the opening?")
        .expect("candidates");
    assert_eq!(
        found.first(),
        Some(&cc_core::Candidate::Thing {
            name: "spring exhibition".into(),
            links: vec![
                "Helen Okafor decided spring exhibition: \"Helen Okafor decided on 24 February 2026 to postpone the opening of the spring exhibition.\""
                    .into()
            ],
            found: false,
        }),
        "{found:?}"
    );
    assert_eq!(
        found.len(),
        2,
        "the later decision to open shares two words too: {found:?}"
    );
    assert_eq!(
        cc_graph::Reason::new("Stated in the passage quoted, as the source's own assertion; classified as DECIDED by a stub.")
            .expect("reason")
            .shown(),
        "Stated in the passage quoted, as the source's own assertion"
    );
}

/// Story S383: one event told under three names, joined as the same, each decided by Helen Okafor in
/// a passage of its own, is answered once. One claim, under the name that stands for the event, cites
/// the quotes of all three, and System One is asked of one link, not of three.
#[tokio::test(flavor = "current_thread")]
async fn one_event_under_three_names_is_answered_once_with_every_quote() {
    let t = TempDir::new("app-s383-one-name").expect("temp");
    let (app, entry, stub, s1) = project(&t, "fact").await;
    s1.answer_offering("take", &sure("leave"));
    s1.answer_offering("answers", &sure("answers"));
    let store = app.open_project(&entry.id).expect("open");
    let doc = cc_ingest::documents(&store).expect("documents").remove(0);
    let g = cc_graph::Graph::new(&store).expect("graph");
    let quote = |at: usize, s: &str| cc_graph::NewEvidence {
        doc_id: doc.id.clone(),
        start: at,
        end: at + s.len(),
        snippet: s.into(),
    };
    let helen = g
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .expect("helen");
    let mut events = Vec::new();
    for (i, name) in [
        "postponement of the opening",
        "postponement of the spring exhibition opening",
        "postponement of the opening of the spring exhibition",
    ]
    .into_iter()
    .enumerate()
    {
        let e = g
            .add_node(cc_graph::NewNode::new("EVENT", name))
            .expect("event");
        g.add_edge(cc_graph::NewEdge {
            from: helen.clone(),
            kind: "DECIDED".into(),
            to: e.clone(),
            reason: cc_graph::Reason::new("she wrote to say so").expect("reason"),
            deterministic: false,
            evidence: vec![quote(
                10 + 60 * i,
                &format!("Helen Okafor decided the {name}"),
            )],
        })
        .expect("decided");
        events.push(e);
    }
    for pair in events.windows(2) {
        g.add_edge(cc_graph::NewEdge {
            from: pair[0].clone(),
            kind: "SAME_AS".into(),
            to: pair[1].clone(),
            reason: cc_graph::Reason::new("judged the same event by System One").expect("reason"),
            deterministic: false,
            evidence: vec![quote(300, "the postponement")],
        })
        .expect("joined");
    }
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    for _ in 0..3 {
        stub.script_chat(ChatScript::answer(
            r#"{"stated":true,"why":"The passage says so."}"#,
        ));
    }
    let asked = app
        .ask(
            &entry,
            "Who decided the postponement of the opening?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let answer = asked.answer.expect("an answer");
    assert_eq!(answer.claims.len(), 1, "{:?}", answer.claims);
    assert_eq!(
        answer.claims[0].text,
        "Helen Okafor decided postponement of the opening of the spring exhibition."
    );
    let quoted: std::collections::BTreeSet<&str> = answer.claims[0]
        .citations
        .iter()
        .map(|c| c.snippet.as_str())
        .filter(|q| q.starts_with("Helen Okafor decided the"))
        .collect();
    assert_eq!(quoted.len(), 3, "{:?}", answer.claims[0].citations);
    let bearing = s1
        .requests()
        .iter()
        .filter(|r| r.path == "/v1/systemone")
        .filter(|r| r.json().to_string().contains("A link of the map:"))
        .count();
    assert_eq!(bearing, 1, "one link asked about");
}

/// Story S383, at the epic's review: of one link told under two names of one event, joined as the
/// same, the quote that bears most on the question is the one shown, whichever is walked first. The
/// event's three names fill the cap of things as they are found: counted once before it, a third thing
/// was let in that the question does not ask about.
#[tokio::test(flavor = "current_thread")]
async fn of_one_link_under_two_names_the_quote_that_bears_most_is_shown() {
    let t = TempDir::new("app-s383-cap").expect("temp");
    let (app, entry, _stub, _s1) = project(&t, "fact").await;
    let store = app.open_project(&entry.id).expect("open");
    let doc = cc_ingest::documents(&store).expect("documents").remove(0);
    let g = cc_graph::Graph::new(&store).expect("graph");
    let quote = |at: usize, s: &str| cc_graph::NewEvidence {
        doc_id: doc.id.clone(),
        start: at,
        end: at + s.len(),
        snippet: s.into(),
    };
    let helen = g
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .expect("helen");
    let names = [
        "postponement of the opening of the spring exhibition",
        "postponement of the opening",
        "the opening of the spring exhibition",
    ];
    let events: Vec<cc_graph::NodeId> = names
        .iter()
        .map(|n| {
            g.add_node(cc_graph::NewNode::new("EVENT", *n))
                .expect("event")
        })
        .collect();
    for pair in events.windows(2) {
        g.add_edge(cc_graph::NewEdge {
            from: pair[0].clone(),
            kind: "SAME_AS".into(),
            to: pair[1].clone(),
            reason: cc_graph::Reason::new("judged the same event by System One").expect("reason"),
            deterministic: false,
            evidence: vec![quote(300, "the postponement")],
        })
        .expect("joined");
    }
    for (i, (to, said)) in [
        (&events[1], "Helen Okafor signed the note"),
        (&events[2], "Helen Okafor set the date of the postponement"),
    ]
    .into_iter()
    .enumerate()
    {
        g.add_edge(cc_graph::NewEdge {
            from: helen.clone(),
            kind: "DECIDED".into(),
            to: to.clone(),
            reason: cc_graph::Reason::new("she wrote to say so").expect("reason"),
            deterministic: false,
            evidence: vec![quote(10 + 60 * i, said)],
        })
        .expect("decided");
    }
    g.add_node(cc_graph::NewNode::new("PLACE", "Lamp Room gallery"))
        .expect("gallery");
    let found = crate::work::task_candidates(
        &store,
        "On what date was the postponement of the opening of the spring exhibition decided, at the Lamp Room gallery?",
    )
    .expect("candidates");
    let named: Vec<&str> = found
        .iter()
        .filter_map(|c| match c {
            cc_core::Candidate::Thing { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        named,
        ["postponement of the opening of the spring exhibition"],
        "the event's names fill the cap as found: {found:?}"
    );
    let cc_core::Candidate::Thing { links, .. } = &found[0] else {
        panic!("a thing first: {found:?}");
    };
    assert_eq!(
        links,
        &[
            "Helen Okafor decided postponement of the opening of the spring exhibition: \"Helen Okafor set the date of the postponement\""
        ],
        "one line, with the quote that bears on the date"
    );
}

/// Story S457 (ADR 0149): by default, with a chat model set up, the plain fact is written by it,
/// from the link System One judged to answer and the passage quoted for it, and nothing else of
/// the folder: not what search found, not the Wiki's index. Its claim is then checked as any other.
#[tokio::test(flavor = "current_thread")]
async fn with_a_chat_model_the_plain_fact_is_written_from_the_links_that_answer() {
    let t = TempDir::new("app-s457-links").expect("temp");
    let (app, entry, stub, s1) = project(&t, "fact").await;
    const { assert!(crate::LINKS_TO_WRITER, "the default") };
    app.set_links_to_writer(crate::LINKS_TO_WRITER);
    s1.answer_offering("take", &sure("leave"));
    s1.answer_offering("answers", &sure("answers"));
    a_decision_in_the_map(&app, &entry);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let before = chats(&stub);
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[{"text":"Helen Okafor decided the postponement.","cites":["ev_2"]}],"caveats":[]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"stated":true,"why":"The passage says so."}"#,
    ));
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &entry,
            "Who decided the postponement?",
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let prompts: Vec<String> = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .skip(before)
        .map(|r| {
            r.json()["messages"][1]["content"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    assert_eq!(prompts.len(), 2, "the writing, and the check of its claim");
    let written = &prompts[0];
    assert!(
        written.contains(
            "The links of the map that answer the task, each followed by the passages quoted for it"
        ) && written.contains("the decision to postpone was mine"),
        "{written}"
    );
    assert!(
        !written.contains("Material, each with its handle")
            && !written.contains("What the tools showed")
            && !written.contains("# "),
        "nothing else of the folder, and no index: {written}"
    );
    assert!(
        written.chars().count() < 2_000,
        "a small call: {} characters",
        written.chars().count()
    );
    let answer = asked.answer.expect("an answer");
    assert_eq!(answer.claims.len(), 1, "{:?}", answer.claims);
    assert_eq!(
        answer.claims[0].text,
        "Helen Okafor decided the postponement."
    );
    assert!(
        !answer.caveats.iter().any(|c| c == cc_core::FROM_THE_MAP),
        "{:?}",
        answer.caveats
    );
    assert!(
        frames.iter().any(|f| matches!(f, cc_core::Frame::Noted { words }
            if words.starts_with("Written from the 1 link of the map that System One judged to answer this"))),
        "the run says what the writer was given"
    );
}
