//! The inversion's path tests (S399 onward): each runs the product's normal defaults on stubs on this
//! machine, the chat model refusing every call where none should be needed, and asserts the path
//! from the trace of every model call, answered from the cache or not (`cc_models::paths`). Every
//! file is made up.

use super::adopt::open_app;
use super::focus::S1;
use super::*;
use cc_core::{Frame, Outcome};
use cc_models::{ChatPurpose, paths};

/// A stated cause, made up.
pub(super) const POSTPONED: &str =
    "The exhibition was postponed because the safety inspection failed.";

/// What a decision model says of the stated causes ([`CAUSES`]), as scripted: each statement reports an
/// event, and one led to the other, as the document's own assertion (S426).
pub(super) fn scripted(s1: &StubServer) {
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
    let kinds = [
        "event",
        "person",
        "organisation",
        "place",
        "claim",
        "issue",
        "task",
        "none",
    ];
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({
            "kind_0": choice("event", &kinds),
            "kind_1": choice("event", &kinds),
            "pair_0": choice("stated", &["stated", "none", "thin", "denied"]),
            "way": choice("b_to_a", &["a_to_b", "b_to_a", "both", "unclear"]),
            "stance": choice("asserted", &["asserted", "supposed", "denied", "disputed"]),
            "speaker": choice("source", &["source", "named", "unclear"]),
        }),
    );
    s1.answer_choosing(cc_extract::focus::LINK, "caused, or brought about", 0.95);
    s1.tells_causes(&CAUSES.map(|(_, _, cause)| cause));
}

/// S406, turning S399's pin around (The inversion, A; tests F02 and F16): a cold map of a stated
/// cause, on the product's normal defaults, the chat model refusing every call, finds the two events
/// by code and System One, which says what led to what, and writes the link with the sentence as its
/// evidence. Its
/// trace holds no `extract-part` and no `propose-categories`: the only chat calls are the map's
/// prose (summaries and the Wiki), each refused and none a reason the map fails.
#[tokio::test(flavor = "current_thread")]
async fn a_cold_map_of_a_stated_cause_makes_its_link_with_the_chat_model_refusing() {
    let _ships = crate::tests::ships().deep();
    let t = TempDir::new("app-s406-path").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("notice.md"), POSTPONED).expect("write");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    scripted(&s1);
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    stub.refuse_chat();
    let from = app.cache().trace().len();

    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(
        routes.system_one().is_some() && !routes.system_one_off(),
        "the normal defaults: System One first, on"
    );
    let ran = match app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("the map ran")
    {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };

    let trace = app.cache().trace().split_off(from);
    assert_eq!(
        paths::chat_only(
            &trace,
            &[
                ChatPurpose::SummariseDocument,
                ChatPurpose::SummariseFolders,
                ChatPurpose::WikiDigest,
                ChatPurpose::WikiOverview,
            ],
        ),
        Ok(()),
        "no chat extraction and no category proposal"
    );
    assert_eq!(paths::asked_for(&trace, "extract-part").0, 0);
    assert!(paths::asked_for(&trace, "skim").0 >= 1, "{trace:?}");
    assert_eq!(paths::before(&trace, "skim", "causes"), Ok(()));
    let causes = ran.causes.expect("causes were looked for");
    assert_eq!(
        (causes.things, causes.written, causes.held),
        (2, 1, 0),
        "{causes:?}"
    );
    assert_eq!(ran.report.parts_done, 0, "no part read by the chat model");
    assert!(ran.report.parts_by_code > 0, "{:?}", ran.report);
    assert!(!ran.stopped);

    let store = app.open_project(&entry.id).expect("store");
    let evidence = cc_graph::Graph::new(&store)
        .expect("graph")
        .evidence(&cc_graph::EvidenceOf::Edge {
            from: cc_graph::NodeId::of("EVENT", "the safety inspection failed"),
            kind: "CAUSED".into(),
            to: cc_graph::NodeId::of("EVENT", "The exhibition was postponed"),
        })
        .expect("read");
    assert_eq!(
        evidence
            .iter()
            .map(|e| e.snippet.as_str())
            .collect::<Vec<_>>(),
        vec![POSTPONED],
        "the link stands on the sentence that states it"
    );

    // Mapped again, nothing changed: no decision is asked again, and the chat model reads nothing.
    let again_from = app.cache().trace().len();
    let _ = app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("ran again");
    let again = app.cache().trace().split_off(again_from);
    assert_eq!(paths::asked_for(&again, "causes").0, 0, "{again:?}");
    assert_eq!(paths::asked_for(&again, "extract-part").0, 0, "{again:?}");
}

/// Two made-up passages of a kind of relationship no shared link type names: paying for an event.
pub(super) const SPRING: &str = "The spring opening went ahead because Tidewell Trust paid for it.";
pub(super) const SUMMER: &str =
    "The summer fair went ahead because Harbour Lights Ltd paid for it.";

/// A choice the decision model is sure of, the rest of its probability spread over the others.
fn sure_of(key: &str, all: &[&str]) -> serde_json::Value {
    let mut p = serde_json::Map::new();
    let rest = 0.03 / (all.len() - 1) as f64;
    for o in all {
        p.insert(
            (*o).into(),
            serde_json::json!(if *o == key { 0.97 } else { rest }),
        );
    }
    serde_json::json!({"type": "choice", "choice": key, "probabilities": p})
}

/// What a decision model says of a sponsor's passage, as scripted: the payer is an organisation, and
/// its paying is why the event went ahead; the skim is sure the passage relates
/// them in a way no shared type names; focus sorts the pair into the category, the payer to the
/// event, as the document's own assertion.
pub(super) fn sponsors_scripted(s1: &StubServer) {
    let kinds = [
        "event",
        "person",
        "organisation",
        "place",
        "claim",
        "issue",
        "task",
        "none",
    ];
    for (words, kind) in [
        ("what is \"Tidewell Trust\"?", "organisation"),
        ("what is \"Harbour Lights Ltd\"?", "organisation"),
    ] {
        s1.answer_instructed(words, &sure_of(kind, &kinds));
    }
    let noul = |v: f64| serde_json::json!({"type": "noul", "noul": v});
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({
            "unnamed": noul(0.9),
            "pair_0": sure_of("stated", &["stated", "none", "thin", "denied"]),
            "pair_1": sure_of("none", &["stated", "none", "thin", "denied"]),
            "way": sure_of("b_to_a", &["a_to_b", "b_to_a", "both", "unclear"]),
            "stance": sure_of("asserted", &["asserted", "supposed", "denied", "disputed"]),
            "speaker": sure_of("source", &["source", "named", "unclear"]),
        }),
    );
    s1.answer_choosing(cc_extract::focus::LINK, "It is called SPONSORS", 0.95);
    s1.tells_causes(&[
        (
            "Tidewell Trust paid for it",
            "The spring opening went ahead",
        ),
        (
            "Harbour Lights Ltd paid for it",
            "The summer fair went ahead",
        ),
    ]);
}

/// The one chat answer the path needs: the category proposed for the first passage.
pub(super) fn sponsors_proposed() -> String {
    serde_json::json!({
        "change": "add",
        "proposals": [{
            "name": "SPONSORS", "parent": "PARTICIPATED_IN", "family": "structural",
            "definition": "An organisation pays towards an event without running it.",
            "from": ["ORGANISATION"], "to": ["EVENT"], "direction": "directed",
            "differs": "Taking part covers anyone present; this is paying only.",
            "examples": [{"passage": "P1", "from": "Tidewell Trust",
                          "to": "The spring opening went ahead",
                          "quote": "Tidewell Trust paid for it"}]
        }]
    })
    .to_string()
}

/// The categories a link between the payer and the event carries, under the shared type.
pub(super) fn sponsor_link(
    app: &App,
    entry: &ProjectEntry,
    payer: &str,
    event: &str,
) -> Vec<String> {
    let store = app.open_project(&entry.id).expect("open");
    cc_graph::Categories::open(&store)
        .expect("categories")
        .on_link(
            &cc_graph::NodeId::of("ORGANISATION", payer),
            "PARTICIPATED_IN",
            &cc_graph::NodeId::of("EVENT", event),
        )
        .expect("read")
        .into_iter()
        .map(|s| s.category)
        .collect()
}

/// S407 (The inversion; tests F03 and F19): a passage of a relationship no shared type names is put
/// to the chat model once, in the map's one bounded request; the category admitted in code is
/// offered to System One's focus step in the same map, which sorts the link into it. A later map,
/// with a new passage of the same kind, asks no new proposal and no chat reading: System One reuses
/// the category. The chat model refuses every other call.
#[tokio::test(flavor = "current_thread")]
async fn a_new_kind_of_relationship_is_proposed_once_then_reused_by_system_one() {
    let _ships = crate::tests::ships().deep();
    let t = TempDir::new("app-s407-path").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("spring.md"), SPRING).expect("write");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    sponsors_scripted(&s1);
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    stub.refuse_chat_but("new category of link");
    stub.script_chat(ChatScript::answer(&sponsors_proposed()));
    let from = app.cache().trace().len();

    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let ran = match app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("the map ran")
    {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };
    let trace = app.cache().trace().split_off(from);
    let prose = [
        ChatPurpose::SummariseDocument,
        ChatPurpose::SummariseFolders,
        ChatPurpose::WikiDigest,
        ChatPurpose::WikiOverview,
    ];
    let mut needed = prose.to_vec();
    needed.push(ChatPurpose::ProposeCategories);
    assert_eq!(paths::chat_only(&trace, &needed), Ok(()), "{trace:?}");
    assert_eq!(paths::asked_for(&trace, "propose-categories").0, 1);
    assert_eq!(paths::asked_for(&trace, "extract-part").0, 0);
    assert_eq!(paths::before(&trace, "propose-categories", "focus"), Ok(()));
    let cats = ran.categories.clone().expect("the categories' step ran");
    assert_eq!(cats.provisional, ["SPONSORS"], "{cats:?}");
    assert_eq!(ran.report.parts_done, 0, "no part read by the chat model");
    assert_eq!(
        sponsor_link(
            &app,
            &entry,
            "Tidewell Trust",
            "The spring opening went ahead"
        ),
        ["SPONSORS"],
        "{:?}",
        ran.focus
    );

    // A new passage of the same kind, mapped later: System One sorts it into the category, and
    // nothing is proposed or read by the chat model.
    std::fs::write(folder.join("summer.md"), SUMMER).expect("write");
    let again_from = app.cache().trace().len();
    app.map(&entry, |_| {}).expect("mapped");
    let again = match app
        .extract(&entry, &routes, |_| {})
        .await
        .expect("ran again")
    {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };
    let trace = app.cache().trace().split_off(again_from);
    assert_eq!(paths::chat_only(&trace, &prose), Ok(()), "{trace:?}");
    assert_eq!(paths::asked_for(&trace, "propose-categories").0, 0);
    assert_eq!(paths::asked_for(&trace, "extract-part").0, 0);
    assert_eq!(again.report.parts_done, 0);
    let focus = again.focus.clone().expect("links were classified");
    assert_eq!(focus.written, 1, "System One wrote it: {focus:?}");
    assert_eq!(
        sponsor_link(
            &app,
            &entry,
            "Harbour Lights Ltd",
            "The summer fair went ahead"
        ),
        ["SPONSORS"],
        "{:?}",
        again.focus
    );
}

/// A made-up order in time with no cause stated, and a made-up correction of the stated cause.
pub(super) const OPENED: &str = "The exhibition opened after the safety inspection passed.";
pub(super) const CORRECTED: &str = "Two things are true: the exhibition was postponed; the safety inspection failed. The second did not cause the first.";

/// What a decision model says of the three passages, as scripted: every clause an event; the
/// cause is a cause, until `denies` says the text says it is wrong; the order in time only an order.
pub(super) fn time_and_correction_scripted(s1: &StubServer, denies: bool) {
    let kinds = [
        "event",
        "person",
        "organisation",
        "place",
        "claim",
        "issue",
        "task",
        "none",
    ];
    for words in [
        "what is \"The exhibition opened",
        "what is \"the safety inspection passed",
    ] {
        s1.answer_instructed(
            &format!("In this passage, {words}"),
            &sure_of("event", &kinds),
        );
    }
    s1.tells_of_causes(
        &[
            "The exhibition was postponed",
            "the exhibition was postponed",
        ]
        .map(|postponed| {
            (
                "the safety inspection failed",
                postponed,
                if denies { "wrong" } else { "cause" },
            )
        }),
    );
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({
            "pair_0": sure_of("stated", &["stated", "none", "thin", "denied"]),
            "way": sure_of("b_to_a", &["a_to_b", "b_to_a", "both", "unclear"]),
            "stance": sure_of("asserted", &["asserted", "supposed", "denied", "disputed"]),
            "speaker": sure_of("source", &["source", "named", "unclear"]),
        }),
    );
    let link = cc_extract::focus::LINK;
    s1.answer_choosing_where("exhibition opened\"", link, "came before", 0.95);
}

/// The links of one kind the map holds from `from` to `to`, by the names of two events.
pub(super) fn event_link(
    app: &App,
    entry: &ProjectEntry,
    from: &str,
    kind: &str,
    to: &str,
) -> bool {
    let store = app.open_project(&entry.id).expect("open");
    cc_graph::Graph::new(&store)
        .expect("graph")
        .edge(
            &cc_graph::NodeId::of("EVENT", from),
            kind,
            &cc_graph::NodeId::of("EVENT", to),
        )
        .expect("read")
        .is_some()
}

/// S408 (The inversion; test F04): with the chat model refusing every call, a passage that states a
/// cause makes the link, and one that puts two events in order with "after" makes an order in time
/// and never a cause; a later passage that corrects the cause keeps its denial, and the link it
/// denies is held as a disputed proposal, so the map holds both what was said and what was denied,
/// each on its own document, and asserts neither.
#[tokio::test(flavor = "current_thread")]
async fn a_correction_is_kept_against_a_cause_and_after_alone_is_no_cause() {
    let _ships = crate::tests::ships().deep();
    let t = TempDir::new("app-s408-path").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("notice.md"), POSTPONED).expect("write");
    std::fs::write(folder.join("opening.md"), OPENED).expect("write");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    time_and_correction_scripted(&s1, false);
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    stub.refuse_chat();
    let prose = [
        ChatPurpose::SummariseDocument,
        ChatPurpose::SummariseFolders,
        ChatPurpose::WikiDigest,
        ChatPurpose::WikiOverview,
    ];
    let from = app.cache().trace().len();
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let ran = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };
    let trace = app.cache().trace().split_off(from);
    assert_eq!(paths::chat_only(&trace, &prose), Ok(()), "{trace:?}");
    let (failed, cause, opened) = (
        "the safety inspection failed",
        "The exhibition was postponed",
        ("the safety inspection passed", "The exhibition opened"),
    );
    assert!(
        event_link(&app, &entry, failed, "CAUSED", cause),
        "{:?}",
        ran.focus
    );
    assert!(
        event_link(&app, &entry, opened.0, "PRECEDED", opened.1),
        "{:?}",
        ran.focus
    );
    assert!(
        !event_link(&app, &entry, opened.0, "CAUSED", opened.1),
        "coming first in time is no cause"
    );

    // The correction, mapped later: its denial is kept, the link it denies stands on its own
    // document, and both are there to be read.
    std::fs::write(folder.join("correction.md"), CORRECTED).expect("write");
    time_and_correction_scripted(&s1, true);
    let again_from = app.cache().trace().len();
    app.map(&entry, |_| {}).expect("mapped");
    let again = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };
    let trace = app.cache().trace().split_off(again_from);
    assert_eq!(paths::chat_only(&trace, &prose), Ok(()), "{trace:?}");
    assert_eq!(paths::asked_for(&trace, "extract-part").0, 0);
    let store = app.open_project(&entry.id).expect("open");
    let kept = cc_graph::Proposals::open(&store)
        .expect("proposals")
        .list()
        .expect("listed");
    let denied: Vec<(&str, String, bool)> = kept
        .iter()
        .filter(|p| p.stance.as_str() == "denied")
        .map(|p| (p.kind.as_str(), p.doc_id.clone(), p.written))
        .collect();
    // "It did not cause it" denies that it was one of several causes too.
    let mut kinds: Vec<&str> = denied.iter().map(|d| d.0).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["CAUSED", "CONTRIBUTED_TO"], "{kept:?}");
    assert!(
        denied.iter().all(|d| !d.2),
        "a denial is never written as a link"
    );
    // As a denial elsewhere does (S382): the stated link is held, kept as a proposal on its own
    // document with why, so the map shows the dispute and asserts neither side.
    let stated: Vec<(&str, bool, &str)> = kept
        .iter()
        .filter(|p| p.kind == "CAUSED" && p.stance.as_str() == "asserted")
        .map(|p| (p.doc_id.as_str(), p.written, p.why.as_str()))
        .collect();
    assert_eq!(stated.len(), 1, "{kept:?}");
    assert_ne!(stated[0].0, denied[0].1, "each on its own document");
    assert_eq!(
        (stated[0].1, stated[0].2),
        (false, cc_graph::Why::DisputedElsewhere.words()),
        "{kept:?}"
    );
    assert!(
        !event_link(&app, &entry, failed, "CAUSED", cause),
        "a disputed cause is not asserted: {:?}",
        again.focus
    );
}

/// S409 (The inversion; test F05): on the product's defaults a map defers. A long made-up stock list
/// the skim scores low throughout is indexed whole; the parts the reader puts off get no things,
/// focus or reading, and are kept for later; a question aimed at a line in a part put off still
/// finds it, by words and meaning. The chat model refuses every call.
#[tokio::test(flavor = "current_thread")]
async fn a_low_passage_put_off_by_default_is_still_found_by_a_targeted_question() {
    let _ships = crate::tests::ships().deep();
    let t = TempDir::new("app-s409-path").expect("temp");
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
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.1);
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Stock", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    stub.refuse_chat();
    assert_eq!(app.levers().reader, crate::ReaderMode::Defer);
    let from = app.cache().trace().len();
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let ran = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };
    let trace = app.cache().trace().split_off(from);
    assert_eq!(
        paths::chat_only(
            &trace,
            &[
                ChatPurpose::SummariseDocument,
                ChatPurpose::SummariseFolders,
                ChatPurpose::WikiDigest,
                ChatPurpose::WikiOverview,
            ],
        ),
        Ok(()),
        "{trace:?}"
    );
    assert_eq!(paths::asked_for(&trace, "extract-part").0, 0);
    let reading = ran.reading.clone().expect("the reader planned the reading");
    assert!(reading.put_off_low && reading.put_off() >= 1, "{reading:?}");
    assert_eq!(ran.report.parts_deferred, reading.put_off());

    // A line in the middle of a part put off: no things were looked for in it.
    let store = app.open_project(&entry.id).expect("open");
    let kept =
        cc_extract::reader::queue::deferred(&store, cc_extract::reader::queue::MAP).expect("kept");
    let part = kept.last().expect("a part put off");
    let doc = cc_ingest::documents(&store).expect("docs").remove(0).id;
    let middle = (part.start + part.end) / 2;
    let passage = cc_ingest::chunks(&store, &doc)
        .expect("chunks")
        .into_iter()
        .find(|c| c.start <= middle && middle < c.end)
        .expect("the passage there");
    let line = passage
        .text
        .split("\n\n")
        .find(|l| l.contains("bay "))
        .expect("a line")
        .trim()
        .to_string();
    let bay = line
        .rsplit("bay ")
        .next()
        .expect("its bay")
        .trim_end_matches('.')
        .to_string();
    let looked_for = s1
        .requests()
        .iter()
        .map(|q| q.json().to_string())
        .filter(|q| q.contains("In this passage, what is"))
        .filter(|q| q.contains(&format!("bay {bay}.")))
        .count();
    assert_eq!(looked_for, 0, "put off: nothing looked for in {line}");

    // A question aimed at it finds it all the same.
    let hits = app
        .fused_passages(
            &crate::Levers::default(),
            &store,
            &[],
            &format!("What did Ada Byron count in bay {bay}?"),
            5,
        )
        .expect("search");
    assert!(
        hits.iter().any(|h| h.chunk.text.contains(&line)),
        "{line} among {:?}",
        hits.iter().map(|h| &h.snippet).collect::<Vec<_>>()
    );
}

/// Three made-up stated causes, each in a document of its own.
pub(super) const CAUSES: [(&str, &str, (&str, &str)); 3] = [
    (
        "notice.md",
        POSTPONED,
        (
            "the safety inspection failed",
            "The exhibition was postponed",
        ),
    ),
    (
        "ferry.md",
        "The ferry was cancelled because the harbour wall cracked.",
        ("the harbour wall cracked", "The ferry was cancelled"),
    ),
    (
        "concert.md",
        "The concert was moved because the main hall flooded.",
        ("the main hall flooded", "The concert was moved"),
    ),
];

/// The texts the causes step was asked about, by the stub's record of requests: each made-up text
/// the times it was sent to ask what its statements are.
pub(super) fn causes_asks(s1: &StubServer) -> std::collections::BTreeMap<&'static str, usize> {
    let sent: Vec<String> = s1
        .requests()
        .iter()
        .map(|q| q.json().to_string())
        .filter(|q| q.contains("What is statement ["))
        .collect();
    CAUSES
        .iter()
        .map(|(_, text, (cause, effect))| {
            let asked = |q: &&String| q.contains(cause) && q.contains(effect);
            (*text, sent.iter().filter(asked).count())
        })
        .collect()
}

/// S426: in a map the person starts, the documents' summaries, which are the chat model's, are written
/// beside the links step, which is the decision model's: the links are asked about while the chat
/// model is still at its first summary.
#[tokio::test(flavor = "current_thread")]
async fn summaries_are_written_beside_the_links_step_and_never_hold_it_up() {
    let t = TempDir::new("app-s426-beside").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    for (file, text, _) in CAUSES {
        let more = "Rupert Vane told Harbour Glass on 12 March 2031.";
        std::fs::write(folder.join(file), format!("{text} {more}")).expect("write");
    }
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    scripted(&s1);
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    stub.refuse_chat();
    stub.hold("/api/chat", 1500);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let from = app.cache().trace().len();
    app.extract(&entry, &routes, |_| {}).await.expect("ran");

    let trace = app.cache().trace().split_off(from);
    let first = |of: &dyn Fn(&cc_models::Traced) -> bool| trace.iter().position(of);
    let links = first(&|t| t.role == "system-one" && t.purpose == "focus");
    let summary = first(&|t| t.purpose == ChatPurpose::SummariseDocument.name());
    assert!(
        links.expect("links asked about") < summary.expect("a summary asked for"),
        "{:?}",
        trace.iter().map(|t| &t.purpose).collect::<Vec<_>>()
    );
}

/// S410 (The inversion; tests F06 and F07): a map stopped part way through finding things keeps
/// what it did; the next, one the app starts on its own, finishes the pending passages and
/// classifies their links with nothing answered asked again and no link written twice; a map of the
/// unchanged folder then asks System One nothing for a finished stage, and the backlog says how
/// far the passages have come. The chat model refuses every call.
#[tokio::test(flavor = "current_thread")]
async fn a_stopped_map_resumes_on_its_own_with_nothing_twice_and_an_unchanged_folder_asks_nothing()
{
    let _ships = crate::tests::ships().deep();
    let t = TempDir::new("app-s410-path").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    for (file, text, _) in CAUSES {
        std::fs::write(folder.join(file), text).expect("write");
    }
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    scripted(&s1);
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    stub.refuse_chat();
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");

    // Stopped once the first text has been asked about.
    let stop = || causes_asks(&s1).values().sum::<usize>() >= 1;
    let first = match app
        .extract_until(&entry, &routes, |_| {}, &stop)
        .await
        .expect("ran")
    {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };
    assert!(first.stopped, "{:?}", first.causes);
    let causes = first.causes.clone().expect("the step ran");
    assert_eq!(
        (causes.stretches, causes.failed, causes.left),
        (0, 0, 3),
        "{causes:?}"
    );
    assert!(first.focus.is_none(), "no links after a stop");
    let backlog = first.backlog.clone().expect("inverted");
    assert_eq!(
        (
            backlog.indexed,
            backlog.skimmed,
            backlog.enriched,
            backlog.waiting
        ),
        (3, 3, 0, 3),
        "{backlog:?}"
    );

    // Resumed by a map the app starts on its own. Passages are asked about side by side, so a Stop
    // gives up those still out, and they are asked again; none that was answered is.
    let from = app.cache().trace().len();
    let resumed = match app
        .extract_on_its_own(&entry, &routes, |_| {}, &|| false)
        .await
        .expect("ran")
    {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };
    assert!(!resumed.stopped);
    let times: Vec<usize> = causes_asks(&s1).into_values().collect();
    assert!(
        times.contains(&1) && times.iter().all(|n| (1..=2).contains(n)),
        "the one answered is not asked again: {times:?}"
    );
    let sent: Vec<String> = s1
        .requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .map(|q| q.json().to_string())
        .collect();
    let distinct: std::collections::BTreeSet<&String> = sent.iter().collect();
    assert_eq!(
        sent.len() - distinct.len(),
        times.iter().sum::<usize>() - times.len(),
        "and nothing else is"
    );
    let trace = app.cache().trace().split_off(from);
    assert_eq!(paths::asked_for(&trace, "extract-part").0, 0);
    let causes = resumed.causes.clone().expect("causes found on its own");
    assert_eq!(causes.written, 3, "{causes:?}");
    let backlog = resumed.backlog.clone().expect("inverted");
    assert_eq!(
        (
            backlog.enriched,
            backlog.waiting,
            backlog.put_off,
            backlog.failed
        ),
        (3, 0, 0, 0),
        "{backlog:?}"
    );
    assert_eq!(
        backlog.words(),
        "Passages: 3 indexed, 3 skimmed, 3 looked at for things and links."
    );
    let store = app.open_project(&entry.id).expect("store");
    let graph = cc_graph::Graph::new(&store).expect("graph");
    for (_, text, (cause, effect)) in CAUSES {
        let evidence = graph
            .evidence(&cc_graph::EvidenceOf::Edge {
                from: cc_graph::NodeId::of("EVENT", cause),
                kind: "CAUSED".into(),
                to: cc_graph::NodeId::of("EVENT", effect),
            })
            .expect("read");
        assert_eq!(
            evidence
                .iter()
                .map(|e| e.snippet.as_str())
                .collect::<Vec<_>>(),
            vec![text],
            "one link, on its one sentence"
        );
    }

    // The folder unchanged: no stage that finished asks System One anything again.
    let again_from = app.cache().trace().len();
    let again = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };
    let trace = app.cache().trace().split_off(again_from);
    for step in ["skim", "found", "causes", "focus", "extract-part"] {
        assert_eq!(paths::asked_for(&trace, step).0, 0, "{step}: {trace:?}");
    }
    assert_eq!(again.backlog, resumed.backlog);
}

/// Found in the review of arc I2: with System One first switched off after an inverted map, the
/// parts code and System One had mapped counted as read, and the chat model read none of them.
/// Off, the map reads every part as before.
#[tokio::test(flavor = "current_thread")]
async fn switched_off_after_an_inverted_map_the_chat_model_reads_every_part() {
    let t = TempDir::new("app-s410-off").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("notice.md"), POSTPONED).expect("write");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    s1.answers_the_skim(0.9);
    scripted(&s1);
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    // Only a reading is answered: the prose of a map is refused, as it is no part of this.
    stub.refuse_chat_but("Types of thing you may record");
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let on = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => panic!("a chat model is set up"),
    };
    assert_eq!(
        (on.report.parts_done, on.report.parts_by_code),
        (0, 1),
        "{:?}",
        on.report
    );

    let set = app
        .set_harness_setting("system_one_first", "off")
        .expect("set");
    assert!(!set.system_one_first);
    for _ in 0..4 {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let off = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => panic!("a chat model is set up"),
    };
    assert_eq!(
        (off.report.parts_done, off.report.parts_by_code),
        (1, 0),
        "{:?}",
        off.report
    );
}

/// Found in the review of arc I2: with no chat model set up, a passage left over for one was
/// recorded as a failed reading, which kept the rest of its document from being taken back where
/// it changed. It waits instead, and the backlog says so.
#[tokio::test(flavor = "current_thread")]
async fn with_no_chat_model_what_is_left_over_waits_and_is_counted() {
    let t = TempDir::new("app-s410-nochat").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("notice.md"), POSTPONED).expect("write");
    let app = open_app(&t);
    let s1 = system_one_host(S1, serde_json::json!({})).await;
    // The skim finds the passage likely to state a relationship; code and System One find no
    // thing in it, so it is left over for a chat model, and none is set up.
    s1.answers_the_skim(0.9);
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    app.new_project("Harbour Glass", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(routes.extractors().is_empty());
    let ran = match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };
    assert!(ran.report.failures.is_empty(), "{:?}", ran.report.failures);
    assert_eq!(
        (ran.report.parts_done, ran.report.parts_waiting),
        (0, 1),
        "{:?}",
        ran.report
    );
    let backlog = ran.backlog.expect("inverted");
    assert_eq!((backlog.enriched, backlog.for_chat), (1, 1), "{backlog:?}");
    assert_eq!(
        backlog.words(),
        "Passages: 1 indexed, 1 skimmed, 1 looked at for things and links (1 of them left over for a chat model to read, and none is set up)."
    );
}

/// F08 (S411): a run starts with no chat model at all. A plain fact the map holds is answered from
/// the map with its quote; a question that needs prose returns the passages its look-ups found,
/// quoted and citing them, saying no model wrote them. Nothing is planned or written by a chat model,
/// and nothing is invented.
#[tokio::test(flavor = "current_thread")]
async fn with_no_chat_model_a_graph_question_is_answered_and_prose_is_quoted_not_written() {
    let _ships = crate::tests::ships();
    let t = TempDir::new("app-s411-path").expect("temp");
    let (app, entry, stub, s1) = super::pick::project(&t, "fact").await;
    s1.answer_offering("take", &super::quick::sure("leave"));
    s1.answer_offering("answers", &super::quick::sure("answers"));
    super::quick::a_decision_in_the_map(&app, &entry);
    // The chat model's host taken away once the folder is mapped: no route can plan or write.
    let hosts = app.hosts().expect("hosts");
    let chat = hosts
        .list()
        .await
        .expect("hosts")
        .into_iter()
        .find(|h| stub.url().starts_with(h.base_url.trim_end_matches('/')))
        .expect("the chat host");
    hosts.remove(&chat.id).expect("removed");
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    assert!(
        routes.get(cc_models::Role::Planner).is_none(),
        "no chat model"
    );
    let chats_before = super::pick::chats(&stub);

    let asked = app
        .ask(
            &entry,
            "Who decided the postponement?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("a run starts with no chat model");
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    let answer = asked.answer.expect("an answer");
    assert_eq!(answer.claims.len(), 1, "{answer:?}");
    assert!(answer.caveats.iter().any(|c| c == cc_core::FROM_THE_MAP));
    assert!(
        !answer.claims[0].citations.is_empty(),
        "the fact keeps its source"
    );
    assert_eq!(
        super::pick::chats(&stub),
        chats_before,
        "no chat model asked"
    );

    // A follow-up in a chat goes on from its own words and says so, as nothing reads the turns
    // before it; it never ends for want of a planner (the review of arc I3).
    let (first, turn) = app
        .ask_in_chat(
            &entry,
            "Who decided the postponement?",
            &routes,
            None,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("a chat's first turn");
    assert!(
        matches!(first.outcome, Outcome::Delivered { .. }),
        "{:?}",
        first.outcome
    );
    let mut frames = Vec::new();
    let (next, _) = app
        .ask_in_chat(
            &entry,
            "So who decided the postponement in the end?",
            &routes,
            Some(turn),
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("a follow-up with no chat model");
    assert!(
        matches!(next.outcome, Outcome::Delivered { .. }),
        "{:?}",
        next.outcome
    );
    assert!(
        frames.iter().any(|f| matches!(
            f,
            Frame::Noted { words } if words.contains("taken in its own words")
        )),
        "the follow-up says it was taken in its own words"
    );
    assert_eq!(
        super::pick::chats(&stub),
        chats_before,
        "no chat model asked"
    );

    // A question System One sends to the look-ups: what they found is quoted, never written. A pick
    // that would hand the plan up looks things up instead, as there is no planner to hand it to.
    for way in ["look_up", "hand_up"] {
        quoted_with_no_chat_model(way).await;
    }
}

async fn quoted_with_no_chat_model(way: &str) {
    let t = TempDir::new("app-s411-path-quoted").expect("temp");
    let (app, entry, stub, _s1) = super::pick::project(&t, way).await;
    let hosts = app.hosts().expect("hosts");
    let chat = hosts
        .list()
        .await
        .expect("hosts")
        .into_iter()
        .find(|h| stub.url().starts_with(h.base_url.trim_end_matches('/')))
        .expect("the chat host");
    hosts.remove(&chat.id).expect("removed");
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let chats_before = super::pick::chats(&stub);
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
        "{:?}",
        asked.outcome
    );
    let answer = asked.answer.as_ref().expect("an answer");
    assert!(
        answer.caveats.iter().any(|c| c == cc_core::NOT_WRITTEN),
        "{way}: {answer:?}"
    );
    assert!(!answer.claims.is_empty());
    assert!(
        answer.claims.iter().all(|c| !c.citations.is_empty()),
        "{answer:?}"
    );
    // The passage sharing most words with the question first, quoted as it stands; where it is
    // comes with its citation, never in its words (from arc I3's live check).
    let first = &answer.claims[0].text;
    assert!(first.starts_with('"'), "{answer:?}");
    // Each quote is its sources' own words, as the app's real material and look-ups give them: never
    // a summary or a label beside them (the second review of arc I3).
    let flat = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    for claim in &answer.claims {
        let cited: Vec<&str> = claim.citations.iter().map(|c| c.snippet.as_str()).collect();
        assert!(
            flat(&cited.join(" ")).contains(&flat(claim.text.trim_matches('"'))),
            "{way}: {claim:?}"
        );
    }
    assert!(
        cc_core::bears_on("Why was the opening postponed?", first) > 0,
        "{answer:?}"
    );
    assert_eq!(
        super::pick::chats(&stub),
        chats_before,
        "no chat model was asked anything"
    );
    assert!(
        !frames.iter().any(|f| matches!(
            f,
            Frame::StepStarted {
                role: Some(cc_core::Role::Planner),
                ..
            }
        )),
        "no step was the chat model's"
    );
}

/// A cause stated in the map (S412): "the failed safety inspection" caused "the postponement", which
/// Helen Okafor decided, each link quoted from the project's first document.
pub(super) fn a_cause_in_the_map(app: &App, entry: &ProjectEntry) {
    let store = app.open_project(&entry.id).expect("open");
    let doc = cc_ingest::documents(&store).expect("documents").remove(0);
    let g = cc_graph::Graph::new(&store).expect("graph");
    let helen = g
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .expect("helen");
    let later = g
        .add_node(cc_graph::NewNode::new("EVENT", "the postponement"))
        .expect("postponement");
    let failed = g
        .add_node(cc_graph::NewNode::new(
            "EVENT",
            "the failed safety inspection",
        ))
        .expect("inspection");
    for (from, kind, (start, end), said) in [
        (
            helen,
            "DECIDED",
            (2, 30),
            "the decision to postpone was mine",
        ),
        (
            failed,
            "CAUSED",
            (40, 90),
            "postponed because the safety inspection failed",
        ),
    ] {
        g.add_edge(cc_graph::NewEdge {
            from,
            kind: kind.into(),
            to: later.clone(),
            reason: cc_graph::Reason::new("the source says so").expect("reason"),
            deterministic: false,
            evidence: vec![cc_graph::NewEvidence {
                doc_id: doc.id.clone(),
                start,
                end,
                snippet: said.into(),
            }],
        })
        .expect("link");
    }
}

/// S421, ADR 0135: trace C at the default routing. System One is not sure of the kind the first time,
/// so it is asked again, between the kind given and its own leading other, and sure the second time;
/// the why, asked with the kind left open as the window asks, is answered from the map with no plan
/// and no writer, the chat model refusing.
#[tokio::test(flavor = "current_thread")]
async fn at_the_default_routing_an_unsure_route_is_asked_again_and_the_why_needs_no_chat_model() {
    let t = TempDir::new("app-s421-path").expect("temp");
    let (app, entry, stub, s1) = super::pick::project(&t, "fact").await;
    app.set_levers(crate::Levers {
        route: crate::Levers::default().route,
        ..app.levers()
    });
    s1.answer_instructed(
        "Which kind of task is this?",
        &serde_json::json!({"type": "choice", "choice": "answer",
            "probabilities": {"answer": 0.5, "research": 0.4, "unknown": 0.1}, "confidence": 0.3}),
    );
    s1.answer_instructed(cc_core::ROUTE_AGAIN, &super::quick::sure("answer"));
    s1.answer_offering("take", &super::quick::sure("leave"));
    s1.answer_offering("answers", &super::quick::sure("answers"));
    a_cause_in_the_map(&app, &entry);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    stub.refuse_chat();
    let from = app.cache().trace().len();
    let asked = app
        .ask_as_window(
            &entry,
            "What caused the postponement?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let answer = asked.answer.expect("an answer");
    assert_eq!(
        answer.claims[0].text,
        "The failed safety inspection caused the postponement."
    );
    let trace = app.cache().trace().split_off(from);
    assert_eq!(paths::asked_for(&trace, "route").0, 1, "{trace:?}");
    assert_eq!(paths::asked_for(&trace, "route-again").0, 1, "{trace:?}");
    assert_eq!(paths::asked_for(&trace, "plan").0, 0, "{trace:?}");
    assert_eq!(paths::asked_for(&trace, "write").0, 0, "{trace:?}");
    // The only chat calls are the support check's, refused: a claim code wrote from the map is the
    // one fact it was written as, never sent to be split (S441), and this System One gives no
    // answer of it, so the chat model is asked to judge it.
    let chat: Vec<&str> = trace
        .iter()
        .filter(|c| c.tier == cc_models::Tier::Chat)
        .map(|c| c.purpose.as_str())
        .collect();
    assert!(
        !chat.is_empty() && chat.iter().all(|p| *p == "judge-fact"),
        "{trace:?}"
    );
    // The harness page counts one reading of the task's kind: the one that settled it.
    let store = app.open_project(&entry.id).expect("open");
    let rows = crate::work_graph::harness_rows(&store).expect("rows");
    let routed: Vec<(&str, usize)> = rows.routed.iter().map(|(w, n)| (w.as_str(), *n)).collect();
    assert_eq!(
        routed,
        [("System One read the task as answer and chose it", 1)]
    );
}

/// Trace C (S412, F08): "What caused the postponement?" over a cause the map states is answered from
/// that link and its quote, as a reported explanation, with no plan. On the shipping defaults the
/// chat model is asked once to write it from the link alone (ADR 0149); refusing, code writes it.
/// The decision touching the same event is no cause and is not given.
#[tokio::test(flavor = "current_thread")]
async fn a_why_the_map_states_a_cause_for_is_answered_from_it_with_no_planner_or_writer() {
    let _ships = crate::tests::ships_the_loop();
    let t = TempDir::new("app-s412-path").expect("temp");
    let (app, entry, stub, s1) = super::pick::project(&t, "fact").await;
    s1.answer_offering("take", &super::quick::sure("leave"));
    s1.answer_offering("answers", &super::quick::sure("answers"));
    a_cause_in_the_map(&app, &entry);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    stub.refuse_chat();
    let from = app.cache().trace().len();
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &entry,
            "What caused the postponement?",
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
    let answer = asked.answer.expect("an answer");
    assert_eq!(answer.claims.len(), 1, "{answer:?}");
    assert_eq!(
        answer.claims[0].text,
        "The failed safety inspection caused the postponement."
    );
    assert!(!answer.claims[0].citations.is_empty());
    assert!(answer.caveats.iter().any(|c| c == cc_core::FROM_THE_MAP));
    assert!(answer.caveats.iter().any(|c| c == cc_core::REPORTED_CAUSE));
    let trace = app.cache().trace().split_off(from);
    assert_eq!(paths::asked_for(&trace, "plan").0, 0, "{trace:?}");
    // The one writing call is from the links (ADR 0149), refused here; nothing else asks it to
    // write, plan or look further.
    assert_eq!(paths::asked_for(&trace, "write").0, 1, "{trace:?}");
    assert!(
        trace
            .iter()
            .filter(|t| t.tier == cc_models::Tier::Chat)
            .all(|t| t.purpose == "write" || t.purpose == "judge-fact"),
        "{trace:?}"
    );
    assert!(
        !frames.iter().any(|f| matches!(
            f,
            Frame::StepStarted {
                operation: cc_core::Operation::Plan,
                role: Some(cc_core::Role::Planner),
                ..
            }
        )),
        "no plan step was the chat model's"
    );
}

/// S413: a follow-up that refers back needs no plan. After "What caused the postponement?", System
/// One says "And why did that happen?" does not stand on its own; code binds it to the question
/// before it, so the thing that question named is offered, and the cause the map states for it is
/// given as the answer. The chat model refuses throughout: no plan is asked for, and the step says how the
/// follow-up was read. One System One is unsure of is left to the planner, as before.
#[tokio::test(flavor = "current_thread")]
async fn a_follow_up_that_refers_back_is_bound_to_the_turn_before_and_never_planned() {
    let t = TempDir::new("app-s413-path").expect("temp");
    let (app, entry, stub, s1) = super::pick::project(&t, "fact").await;
    s1.answer_offering("take", &super::quick::sure("leave"));
    s1.answer_offering("answers", &super::quick::sure("answers"));
    s1.answer_instructed(
        "on its own",
        &serde_json::json!({"type": "noul", "noul": 0.04}),
    );
    a_cause_in_the_map(&app, &entry);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    stub.refuse_chat();
    let (first, turn) = app
        .ask_in_chat(
            &entry,
            "What caused the postponement?",
            &routes,
            None,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("a chat's first turn");
    assert!(
        matches!(first.outcome, Outcome::Delivered { .. }),
        "{:?}",
        first.outcome
    );
    let from = app.cache().trace().len();
    let mut frames = Vec::new();
    let (next, _) = app
        .ask_in_chat(
            &entry,
            "And why did that happen?",
            &routes,
            Some(turn),
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("the follow-up");
    assert!(
        matches!(next.outcome, Outcome::Delivered { .. }),
        "{:?}",
        next.outcome
    );
    let answer = next.answer.expect("an answer");
    assert_eq!(answer.claims.len(), 1, "{answer:?}");
    assert_eq!(
        answer.claims[0].text,
        "The failed safety inspection caused the postponement."
    );
    assert!(answer.caveats.iter().any(|c| c == cc_core::FROM_THE_MAP));
    let trace = app.cache().trace().split_off(from);
    assert_eq!(paths::asked_for(&trace, "plan").0, 0, "{trace:?}");
    assert_eq!(paths::asked_for(&trace, "write").0, 0, "{trace:?}");
    assert_eq!(
        trace
            .iter()
            .filter(|c| c.role == "system-one" && c.purpose == "follow-up")
            .count(),
        1,
        "System One is asked once whether the follow-up stands on its own: {trace:?}"
    );
    assert!(
        frames.iter().any(|f| matches!(
            f,
            Frame::Noted { words } if words.contains("read with the question before it: What caused the postponement?")
        )),
        "the step says how the follow-up was read"
    );
}

/// S413: a follow-up System One is unsure of is left unread, for the planner as before: never taken
/// as standing alone, never bound. Sure it refers back, it is bound to the turn before it, and to
/// what that turn was itself bound to.
#[tokio::test(flavor = "current_thread")]
async fn a_follow_up_system_one_is_unsure_of_is_left_for_the_planner() {
    let t = TempDir::new("app-s413-unsure").expect("temp");
    let (app, entry, _stub, s1) = super::pick::project(&t, "fact").await;
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let decider = routes.decision_model(Some(&entry.id));
    let before = cc_core::PastTurn {
        task: "And why did that happen?".into(),
        claims: Vec::new(),
        caveats: Vec::new(),
        bound_to: Some("What caused the postponement?".into()),
    };
    let asked = crate::follow_up::asked_before(&before);
    // Each case asks in other words, and is answered by them.
    for (yes, question, read) in [
        (0.5, "And who decided it?", cc_core::FollowUp::Unread),
        (0.41, "And who agreed it?", cc_core::FollowUp::Unread),
        (0.59, "And who signed it?", cc_core::FollowUp::Unread),
        (0.9, "Who runs the museum?", cc_core::FollowUp::Alone),
        (
            0.04,
            "And who paid for it?",
            cc_core::FollowUp::Bound {
                to: "What caused the postponement? And why did that happen?".into(),
            },
        ),
    ] {
        s1.answer_stating(
            "on its own",
            question,
            &serde_json::json!({"type": "noul", "noul": yes}),
        );
        assert_eq!(
            crate::follow_up::read(decider.as_ref(), question, &asked).await,
            read,
            "{yes}: {question}"
        );
    }
    // With no decision model, and with nothing asked before, nothing is read.
    assert_eq!(
        crate::follow_up::read(None, "And who decided it?", &asked).await,
        cc_core::FollowUp::Unread
    );
    assert_eq!(
        crate::follow_up::read(decider.as_ref(), "And who decided it?", "  ").await,
        cc_core::FollowUp::Unread
    );
}

/// F09 on the real tools (S415): the demo folder's look-ups, as the tools write them, place their
/// passages in documents not read; the gate, answered short, has code offer reading those
/// documents, System One takes, the real `read_document` runs, and the gate is asked again, all
/// before the one writing.
#[tokio::test(flavor = "current_thread")]
async fn short_of_the_task_the_real_look_ups_findings_are_offered_and_the_gate_asked_again() {
    let _ships = crate::tests::ships_the_loop();
    let t = TempDir::new("app-s415-path").expect("temp");
    let (app, entry, stub, s1) = super::pick::project(&t, "look_up").await;
    let cc_core::Question::Choice { instructions, .. } = cc_core::gate_question();
    s1.answer_instructed(&instructions, &super::quick::sure(cc_core::GATE_SHORT));
    s1.answer_offering("take", &super::quick::sure("take"));
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#,
    ));
    let from = app.cache().trace().len();
    let mut frames = Vec::new();
    let asked = app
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
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    let trace = app.cache().trace().split_off(from);
    let purposes: Vec<&str> = trace.iter().map(|c| c.purpose.as_str()).collect();
    let gates: Vec<usize> = (0..purposes.len())
        .filter(|i| purposes[*i] == "gate")
        .collect();
    assert!(gates.len() >= 2, "the gate asked again: {purposes:?}");
    assert!(
        purposes[gates[0]..gates[1]].contains(&"take"),
        "System One asked to take what the first look-ups found: {purposes:?}"
    );
    let write = purposes
        .iter()
        .position(|p| *p == "write")
        .expect("a writing");
    assert!(gates.iter().all(|g| *g < write), "{purposes:?}");
    assert_eq!(paths::asked_for(&trace, "write").0, 1, "{purposes:?}");
    // The document read in the round is one the first look-ups' passages came from, as the tool
    // placed them: the question names none.
    let judged = frames
        .iter()
        .position(|f| matches!(f, Frame::StepStarted { words, .. } if words == "Judging whether what was found is enough"))
        .expect("the gate's step");
    let read: Vec<&str> = frames[judged..]
        .iter()
        .filter_map(|f| match f {
            Frame::ToolCalled { name, summary, .. } if name == "read_document" => {
                Some(summary.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(
        !read.is_empty(),
        "a document read after the gate: {frames:?}"
    );
}
