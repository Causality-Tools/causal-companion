//! Story S369 (the Backlog's E27), the one coarse setting. With System One first switched
//! off, no step is given to the decision model: a map reads every passage with the chat model and
//! says so, a question takes its slower paths, a decision host that is down pauses nothing, and
//! work put off for it is read. Nothing kept is lost, and switching it on again asks nothing twice.
//! The chat model and System One are stubs on this machine, and every file is made up.

use super::adopt::open_app;
use super::focus::{S1, TEXT, answer, decisions, ran, reply};
use super::reader::{ADA, read_closely, stock_project};
use super::*;
use cc_core::{Frame, Outcome};

fn off(app: &App) {
    let set = app
        .set_harness_setting("system_one_first", "off")
        .expect("set");
    assert!(!set.system_one_first);
}

/// What a project keeps of System One's work: the graph, the skim's cards and the links classified.
fn kept(app: &App, entry: &ProjectEntry) -> (String, usize, Vec<crate::ProposalShown>) {
    let store = app.open_project(&entry.id).expect("open");
    (
        Graph::new(&store)
            .expect("graph")
            .fingerprint()
            .expect("fingerprint"),
        cc_extract::reader::cards(&store, None)
            .expect("cards")
            .len(),
        app.proposals(entry).expect("proposals"),
    )
}

/// Off, a map asks the decision model nothing and says why in its own words, which are not those of
/// a project with no decision model; what System One did before stays, and switching it on again
/// asks nothing a second time.
#[tokio::test(flavor = "current_thread")]
async fn switched_off_a_map_asks_the_decision_model_nothing_and_loses_nothing() {
    let t = TempDir::new("app-s369-off").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("sponsors.md"), TEXT).expect("write");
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
    assert!(app.harness_settings().expect("settings").system_one_first);

    // On, as it is by default: the passage is skimmed and a link classified.
    let on = app.routes(app.level(&entry)).await.expect("routes");
    assert!(on.system_one().is_some() && !on.system_one_off());
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(&reply()));
    }
    let first = ran(&app, &entry, &on).await;
    assert!(
        matches!(first.gate, Gate::Skimmed { .. }),
        "{:?}",
        first.gate
    );
    assert_eq!(first.focus.as_ref().map(|f| f.written), Some(1));
    let before = kept(&app, &entry);
    assert_eq!((before.1, before.2.len()), (1, 1));
    let asked = decisions(&s1);
    assert!(
        asked >= 3,
        "the skim and the two requests of the focus step"
    );

    // Off: the routes hand out no decision model, no Locate and no record of one away.
    off(&app);
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(routes.system_one().is_none() && routes.decision_model(Some(&entry.id)).is_none());
    assert!(routes.locate().is_none() && routes.decision_away().is_none());
    assert!(routes.system_one_off());
    assert_eq!(routes.no_decision_model(), crate::SYSTEM_ONE_OFF);
    let second = ran(&app, &entry, &routes).await;
    assert_eq!(second.gate, Gate::SwitchedOff);
    assert_eq!(
        second.gate.words(),
        "No passage was skimmed: System One first is switched off in Settings, so every passage is read with the chat model, as before. What System One decided earlier is kept."
    );
    assert!(second.focus.is_none() && second.categories.is_none());
    assert_eq!(
        second.joining.words(),
        "Same events not joined: System One first is switched off in Settings."
    );
    assert_eq!(
        decisions(&s1),
        asked,
        "nothing is asked of the decision model"
    );
    assert_eq!(
        (second.report.parts_done, second.report.retracted.edges),
        (0, 0),
        "what was read is not read again, and nothing is taken back"
    );
    assert_eq!(kept(&app, &entry), before, "nothing kept is lost");
    // On again: its cards and its classified links stand, so nothing is asked a second time.
    app.set_harness_setting("system_one_first", "on")
        .expect("set");
    let again = app.routes(app.level(&entry)).await.expect("routes");
    assert!(again.system_one().is_some() && !again.system_one_off());
    let third = ran(&app, &entry, &again).await;
    let Gate::Skimmed { report, .. } = &third.gate else {
        panic!("skimmed again: {:?}", third.gate);
    };
    assert_eq!((report.asked, report.already), (0, 1));
    assert_eq!(decisions(&s1), asked, "no passage is asked about again");
    assert_eq!(kept(&app, &entry), before);
}

/// Off, a decision model whose host is down pauses nothing: the map does not wait for it, the parts
/// an earlier map put off because it was not answering are read with the chat model, and nothing
/// stays deferred.
#[tokio::test(flavor = "current_thread")]
async fn switched_off_a_decision_host_that_is_down_pauses_nothing_and_what_was_put_off_is_read() {
    let t = TempDir::new("app-s369-down").expect("temp");
    let (app, entry, stub, s1, parts) = stock_project(&t).await;
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    // Its host fails every request: the map pauses, and every part is put off.
    s1.respond_json(
        "/v1/systemone",
        503,
        &serde_json::json!({"error": "the model is not loaded"}),
    );
    let paused = ran(&app, &entry, &routes).await;
    assert_eq!(read_closely(&stub), 0);
    assert_eq!(
        paused.reading.expect("paused").deferred.get("unanswered"),
        Some(&parts)
    );
    // Then the host cannot be read at all: on, the routes would say the model is away.
    for path in ["/api/tags", "/api/version", "/api/ps"] {
        s1.respond_json(path, 503, &serde_json::json!({"error": "starting"}));
    }
    let away = app.routes(app.level(&entry)).await.expect("routes");
    assert!(away.decision_away().is_some());

    off(&app);
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(routes.decision_away().is_none() && routes.system_one().is_none());
    let before = decisions(&s1);
    for _ in 0..40 {
        stub.script_chat(ChatScript::answer(ADA));
    }
    let read = ran(&app, &entry, &routes).await;
    assert_eq!(read.gate, Gate::SwitchedOff);
    assert_eq!(
        read_closely(&stub),
        parts,
        "every part is read, with the chat model"
    );
    assert_eq!(read.report.parts_done, parts);
    assert_eq!(decisions(&s1), before);
    let store = app.open_project(&entry.id).expect("open");
    let left = cc_extract::reader::queue::deferred(&store, cc_extract::reader::queue::MAP)
        .expect("deferred");
    assert!(left.is_empty(), "nothing stays put off: {}", left.len());
}

/// Off, a question is planned and written by the chat model with nothing asked of a decision model
/// that is down, and the run does not say one failed to answer: none was asked.
#[tokio::test(flavor = "current_thread")]
async fn switched_off_a_question_takes_its_slower_path_and_blames_no_decision_model() {
    let t = TempDir::new("app-s369-ask").expect("temp");
    let (app, entry, stub, s1) = super::pick::project(&t, "look_up").await;
    for path in ["/api/tags", "/api/version", "/api/ps"] {
        s1.respond_json(path, 503, &serde_json::json!({"error": "starting"}));
    }
    off(&app);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    assert!(routes.system_one().is_none() && routes.decision_away().is_none());
    let (chats, asked) = (super::pick::chats(&stub), decisions(&s1));
    for reply in [
        r#"{"approach":"Answer from the summaries.","look_for":["the delay"],"lookups":[]}"#,
        r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#,
    ] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let mut frames = Vec::new();
    let run = app
        .ask(
            &entry,
            "What does the folder say about the delay?",
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert!(
        matches!(run.outcome, Outcome::Delivered { .. }),
        "{:?}",
        run.outcome
    );
    assert_eq!(
        super::pick::chats(&stub) - chats,
        2,
        "the plan, then the writing"
    );
    assert_eq!(
        decisions(&s1),
        asked,
        "nothing is asked of the decision model"
    );
    assert!(
        !frames.iter().any(|f| matches!(f, Frame::Noted { words }
            if words.contains("decision model did not answer") || words.contains("not answering"))),
        "{frames:?}"
    );
}

/// S369, criterion 3: a map says the level it is working as it enters it, how long it took, and
/// where the reading stands, and whether a decision model serves the project; none of it carries a
/// word of a document.
#[tokio::test(flavor = "current_thread")]
async fn a_map_tells_its_levels_its_time_and_where_the_reading_stands_in_no_documents_words() {
    let t = TempDir::new("app-s369-told").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("sponsors.md"), TEXT).expect("write");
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

    // Before anything is read: one passage, not skimmed, its part owed to the closer reading.
    let before = app.reading_state(&entry, &routes).expect("state");
    assert_eq!(
        (before.documents, before.passages, before.skimmed),
        (1, 1, 0)
    );
    assert_eq!((before.read, before.waiting), (0, 1));
    assert!(before.put_off.is_empty());
    assert!(matches!(
        before.decision,
        crate::DecisionState::Serving { .. }
    ));

    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(&reply()));
    }
    let told = std::cell::RefCell::new(Vec::<String>::new());
    let ran = match app
        .extract(&entry, &routes, |step| {
            if let ExtractStep::Doing(d) = step {
                told.borrow_mut().push(d.words.clone());
            }
        })
        .await
        .expect("ran")
    {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    };
    let told = told.into_inner();
    // Each level is said as it is entered, in the order the map works them.
    let at = |words: &str| {
        told.iter()
            .position(|w| w.eq_ignore_ascii_case(words))
            .unwrap_or_else(|| panic!("{words} was not told: {told:?}"))
    };
    let order = [
        at(crate::work::SKIMMING),
        at(MapStep::Reading.words()),
        at(crate::work::NAMING_CATEGORIES),
        at(crate::work::CLASSIFYING_LINKS),
        at(MapStep::Wiki.words()),
    ];
    assert!(order.is_sorted(), "{order:?} in {told:?}");
    assert!(crate::map_took(ran.took).starts_with("The map took "));

    let after = app.reading_state(&entry, &routes).expect("state");
    assert_eq!((after.skimmed, after.read, after.waiting), (1, 1, 0));
    assert_eq!((after.links_written, after.links_held), (1, 0));
    let lines = after.lines();
    assert_eq!(
        lines[..6],
        [
            "1 passage in 1 document is indexed by its words.",
            "0 of 1 passage is embedded: the meaning model is not downloaded, so search is by words alone.",
            "1 of 1 passage is skimmed.",
            "1 of 1 passage is read closely, for the things and links it holds.",
            "Nothing is put off for a later map.",
            "No passage waits to be read closely.",
        ]
    );
    assert_eq!(
        lines[6],
        "Links classified by decision: 1 written into the map, 0 kept as proposals."
    );
    assert!(lines[7].starts_with("The decision model is "), "{lines:?}");

    // No diagnostic carries a word of the document: counts and the app's own words only.
    let mut said = told.clone();
    said.extend(lines);
    said.push(ran.gate.words());
    said.extend(ran.reading.as_ref().map(|r| r.words()));
    said.extend(ran.focus.as_ref().and_then(|f| f.words()));
    said.extend(ran.categories.as_ref().and_then(|c| c.words()));
    said.push(ran.joining.words());
    for line in &said {
        for phrase in ["Tidewell", "spring opening", "museum", "paid for"] {
            assert!(!line.contains(phrase), "{phrase} in: {line}");
        }
    }

    // Away, then switched off: each is said in its own words.
    for path in ["/api/tags", "/api/version", "/api/ps"] {
        s1.respond_json(path, 503, &serde_json::json!({"error": "starting"}));
    }
    let away = app.routes(app.level(&entry)).await.expect("routes");
    let state = app.reading_state(&entry, &away).expect("state");
    assert!(matches!(state.decision, crate::DecisionState::Away { .. }));
    let last = state.lines().pop().expect("a line");
    assert!(
        last.starts_with("The decision model is set up and was not answering: "),
        "{last}"
    );
    off(&app);
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let state = app.reading_state(&entry, &routes).expect("state");
    assert_eq!(state.decision, crate::DecisionState::Off);
    assert_eq!(
        state.lines().pop().expect("a line"),
        "System One first is switched off in Settings: every passage is read with the chat model."
    );
}

/// How long something took, in words.
#[test]
fn a_time_taken_is_said_in_words() {
    use std::time::Duration;
    for (secs, words) in [
        (0, "under a second"),
        (1, "1 second"),
        (42, "42 seconds"),
        (60, "1 minute"),
        (185, "3 minutes 5 seconds"),
        (3600, "1 hour"),
        (4320, "1 hour 12 minutes"),
    ] {
        assert_eq!(crate::took_words(Duration::from_secs(secs)), words);
    }
}

/// The failure table's last row (System One, "When something is missing"): with the chat model's
/// host refusing every request, a fact the map holds is still answered from the map, and says its
/// claim was not checked fact by fact; a question that needs the chat model to write gets the
/// passages its look-ups found, quoted, and the answer says in the host's own words why no model
/// wrote it (S445).
#[tokio::test(flavor = "current_thread")]
async fn with_the_chat_models_host_away_the_map_still_answers_a_fact_and_a_written_answer_says_why_not()
 {
    let down = serde_json::json!({"error": "the model is not loaded"});
    let t = TempDir::new("app-s369-chat-fact").expect("temp");
    let (app, entry, stub, s1) = super::pick::project(&t, "fact").await;
    s1.answer_offering("take", &super::quick::sure("leave"));
    s1.answer_offering("answers", &super::quick::sure("answers"));
    super::quick::a_decision_in_the_map(&app, &entry);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    stub.respond_json("/api/chat", 503, &down);
    let asked = app
        .ask(
            &entry,
            "Who decided the postponement?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    let answer = asked.answer.expect("an answer");
    assert_eq!(answer.claims.len(), 1);
    assert!(answer.caveats.iter().any(|c| c == cc_core::FROM_THE_MAP));
    let note = answer.support.expect("a report").note.expect("a note");
    assert!(
        note.starts_with("Not checked fact by fact: the check failed"),
        "{note}"
    );

    let t = TempDir::new("app-s369-chat-written").expect("temp");
    let (app, entry, stub, _s1) = super::pick::project(&t, "look_up").await;
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    stub.respond_json("/api/chat", 503, &down);
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &entry,
            "Why was the opening postponed?",
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "what was found is quoted: {:?}",
        asked.outcome
    );
    let answer = asked.answer.expect("an answer");
    assert!(
        answer.caveats[0].starts_with(cc_core::CHAT_DID_NOT_WRITE)
            && answer.caveats[0].contains("refused the request")
            && answer.caveats[0].contains(cc_core::QUOTED_INSTEAD),
        "{:?}",
        answer.caveats
    );
    // What to do about it is told with why, as it was when the run failed.
    let failure = asked.outcome.chat_failed().expect("the failure");
    assert_eq!(failure.problem, "models/host-refused");
    assert!(
        !failure.next_step.is_empty() && answer.caveats[0].ends_with(&failure.next_step),
        "{:?}",
        answer.caveats
    );
    assert!(!answer.claims.is_empty());
    assert!(
        answer
            .claims
            .iter()
            .all(|c| c.text.starts_with('"') && !c.citations.is_empty()),
        "{:?}",
        answer.claims
    );
    // The chat model was asked on the writing step, after the look-ups that need none.
    let steps: Vec<&str> = frames
        .iter()
        .filter_map(|f| match f {
            Frame::StepStarted { words, .. } => Some(words.as_str()),
            _ => None,
        })
        .collect();
    assert!(steps.contains(&"Writing the answer"), "{steps:?}");
}

/// The failure table's row for a host under pressure: a decision host that refuses each request as
/// one too many is asked again after a wait, a bounded number of times, and is never taken for
/// away. A passage whose skim is still refused has no card and waits for the decision model, never
/// read by the chat model in its place (S406), and the map says how many could not be skimmed;
/// nothing waits on the host for ever.
#[tokio::test(flavor = "current_thread")]
async fn a_decision_host_that_stays_full_is_waited_for_then_the_passage_waits() {
    let t = TempDir::new("app-s369-full").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("sponsors.md"), TEXT).expect("write");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    s1.respond_json(
        "/v1/systemone",
        429,
        &serde_json::json!({"error": "Inference queue is full; retry later"}),
    );
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(&reply()));
    }
    let before = decisions(&s1);
    let full = ran(&app, &entry, &routes).await;
    let Gate::Skimmed { report, .. } = &full.gate else {
        panic!("a full host is not an absent one: {:?}", full.gate);
    };
    assert_eq!((report.asked, report.failed, report.lost), (0, 1, false));
    assert!(
        full.gate.words().contains(
            "1 could not be skimmed (1 failed, 0 longer than it reads): they wait for the decision model, and none is read by the chat model in its place."
        ),
        "{}",
        full.gate.words()
    );
    // Each try of the skim was sent again after a wait, never once only.
    let sent = decisions(&s1) - before;
    assert!(
        sent > cc_models::BUSY_RETRIES as usize,
        "asked again after a wait: {sent}"
    );
    assert_eq!(
        full.report.parts_done, 0,
        "nothing read in the decision model's place"
    );
    // Full is not away: the next routes still hold the decision model, and nothing was put off. The
    // passage's part waits for it, owed (S406).
    let next = app.routes(app.level(&entry)).await.expect("routes");
    assert!(next.system_one().is_some() && next.decision_away().is_none());
    let state = app.reading_state(&entry, &next).expect("state");
    assert!(state.put_off.is_empty() && state.waiting == 1, "{state:?}");
}

/// Off, a document that is rewritten or goes from its folder still takes its classified link and
/// what was kept of it out of the map: that tidying is code's, and waits for no decision model.
#[tokio::test(flavor = "current_thread")]
async fn switched_off_a_changed_or_missing_document_still_takes_its_classified_link_back() {
    for gone in [false, true] {
        let t = TempDir::new("app-s369-off-changed").expect("temp");
        let folder = t.path().join("folder");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("sponsors.md"), TEXT).expect("write");
        std::fs::write(folder.join("shop.md"), "The shop opens at ten.").expect("write");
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
        let on = app.routes(app.level(&entry)).await.expect("routes");
        for _ in 0..12 {
            stub.script_chat(ChatScript::answer(&reply()));
        }
        let first = ran(&app, &entry, &on).await;
        assert_eq!(first.focus.as_ref().map(|f| f.written), Some(1));
        assert_eq!(app.proposals(&entry).expect("listed").len(), 1);
        let link = |app: &App| {
            let store = app.open_project(&entry.id).expect("open");
            Graph::new(&store)
                .expect("graph")
                .edge(
                    &cc_graph::NodeId::of("ORGANISATION", "The Tidewell appeal"),
                    "DECIDED",
                    &cc_graph::NodeId::of("EVENT", "The spring opening"),
                )
                .expect("read")
        };
        assert!(link(&app).is_some());

        off(&app);
        if gone {
            std::fs::remove_file(folder.join("sponsors.md")).expect("remove");
        } else {
            std::fs::write(
                folder.join("sponsors.md"),
                "The museum is closed on Mondays.",
            )
            .expect("rewrite");
        }
        app.map(&entry, |_| {}).expect("mapped again");
        let routes = app.routes(app.level(&entry)).await.expect("routes");
        assert!(routes.system_one_off());
        let asked = decisions(&s1);
        for _ in 0..12 {
            stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
        }
        let second = ran(&app, &entry, &routes).await;
        assert_eq!(second.gate, Gate::SwitchedOff);
        assert!(second.focus.is_none());
        assert_eq!(
            decisions(&s1),
            asked,
            "nothing is asked of the decision model"
        );
        assert!(
            link(&app).is_none(),
            "gone={gone}: the classified link is taken back"
        );
        assert_eq!(
            app.proposals(&entry).expect("listed"),
            Vec::new(),
            "gone={gone}: nothing is kept of a passage that is no longer there"
        );
        let stands = app.reading_state(&entry, &routes).expect("state");
        assert_eq!((stands.links_written, stands.links_held), (0, 0));
    }
}

/// A map the decision model's host paused: the reading state counts the parts that wait, says why
/// in words, and does not speak of the decision model as if it had answered.
#[tokio::test(flavor = "current_thread")]
async fn a_paused_map_says_what_waits_and_why() {
    let t = TempDir::new("app-s369-waits").expect("temp");
    let (app, entry, stub, s1, parts) = stock_project(&t).await;
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    s1.respond_json(
        "/v1/systemone",
        503,
        &serde_json::json!({"error": "the model is not loaded"}),
    );
    let paused = ran(&app, &entry, &routes).await;
    assert_eq!(read_closely(&stub), 0);
    let stands = app.reading_state(&entry, &routes).expect("state");
    // Every passage lies in a part put off unanswered: each is counted once, as put off, and none
    // as read or as waiting.
    assert!(parts >= 1);
    assert_eq!(
        (stands.skimmed, stands.read, stands.failed, stands.waiting),
        (0, 0, 0, 0)
    );
    assert_eq!(stands.put_off, vec![("unanswered".to_string(), 30)]);
    assert_eq!(stands.not_read(), stands.passages);
    assert!(
        paused
            .gate
            .words()
            .contains("The decision model stopped answering part way"),
        "{}",
        paused.gate.words()
    );
    let lines = stands.lines();
    assert_eq!(
        lines[..6],
        [
            "30 passages in 1 document are indexed by their words.",
            "0 of 30 passages are embedded: the meaning model is not downloaded, so search is by words alone.",
            "0 of 30 passages are skimmed.",
            "0 of 30 passages are read closely, for the things and links each holds.",
            "Put off for a later map: 30 passages not skimmed, the decision model not answering.",
            "No passage waits to be read closely.",
        ]
    );
    assert!(
        lines[6].starts_with(&format!("The decision model is {S1} at "))
            && lines[6].ends_with("; it did not answer when the last map asked."),
        "{}",
        lines[6]
    );
    // Every reason a part is put off for has its own words here: none falls to the plain ones.
    use cc_extract::reader::queue::PutOff;
    for why in [
        PutOff::Low("scored low".into()),
        PutOff::Candidates,
        PutOff::Tokens,
        PutOff::Time,
        PutOff::Unanswered,
    ] {
        let state = crate::ReadingState {
            put_off: vec![(why.key().to_string(), 2)],
            ..stands.clone()
        };
        let line = state.lines().remove(4);
        assert!(
            line.starts_with("Put off for a later map: 2 passages ")
                && !line.ends_with("passages put off."),
            "{}: {line}",
            why.key()
        );
    }
}
