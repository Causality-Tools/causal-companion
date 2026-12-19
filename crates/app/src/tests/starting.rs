//! What a question starts from (S431, ADR 0141): what fits it, within one reading, however many
//! documents the folder holds. The folder is made up, the models are stubs, and nothing here leaves
//! this computer.

use super::*;
use crate::starting::Start;
use cc_core::{HandleKind, Material, Outcome};
use cc_models::paths;

/// How many documents the made-up folder holds beside the two about the lantern parade.
const OTHERS: usize = 60;

/// What the two documents about the parade say, and the question they answer.
const PARADE: &str = "The lantern parade needs three hundred paper lanterns.";
const ASKED: &str = "How many paper lanterns does the lantern parade need?";

/// A folder whose documents' summaries alone are far more than one reading, two of its documents
/// about the parade, in a folder of their own.
fn many_documents(t: &TempDir) -> std::path::PathBuf {
    let folder = t.path().join("many");
    std::fs::create_dir_all(folder.join("parade")).expect("folder");
    for (name, rest) in [
        ("plan", "Ann Lee orders them."),
        ("budget", "They cost little."),
    ] {
        std::fs::write(
            folder.join(format!("parade/{name}.txt")),
            format!("{PARADE} {rest}"),
        )
        .expect("written");
    }
    for i in 0..OTHERS {
        let line = format!("The shed number {i} was painted green and its roof was mended. ");
        std::fs::write(folder.join(format!("shed-{i:02}.txt")), line.repeat(12)).expect("written");
    }
    folder
}

/// Every document of the project summarised, then its folders, each summary quoting the document's
/// first words.
async fn summarised(store: &cc_store::ProjectStore) {
    let one = async |_s: &str, user: &str, _x: &serde_json::Value| {
        let sentences = match user.contains("lantern") {
            true => serde_json::json!([
                {"text": "It is about the parade.", "quote": "lantern parade"},
                {"text": "It needs lanterns.", "quote": "three hundred paper lanterns"},
            ]),
            false => serde_json::json!([
                {"text": "It is about a shed.", "quote": "painted green"},
            ]),
        };
        Ok::<_, cc_catalogue::Entry>(serde_json::json!({ "sentences": sentences }).to_string())
    };
    for d in cc_ingest::documents(store).expect("documents") {
        cc_extract::summarise_document(store, &d.id, &one)
            .await
            .expect("summarised");
    }
    let folders = async |_s: &str, _u: &str, _x: &serde_json::Value| {
        Ok::<_, cc_catalogue::Entry>(
            r#"{"sentences":[{"text":"The sheds and the parade.","rests_on":["S1"]}]}"#.to_string(),
        )
    };
    cc_extract::summarise_folders(store, &folders)
        .await
        .expect("folders");
}

async fn project_of_many(t: &TempDir) -> (App, ProjectEntry, StubServer, StubServer) {
    let (app, _, stub, s1) = super::pick::project(t, "write").await;
    let made = app
        .new_project("Many", &many_documents(t))
        .expect("a second project");
    let entry = app
        .projects()
        .expect("list")
        .into_iter()
        .find(|p| p.id == made.id)
        .expect("listed");
    app.map(&entry, |_| {}).expect("mapped");
    summarised(&app.open_project(&entry.id).expect("store")).await;
    (app, entry, stub, s1)
}

fn chars(material: &[Material]) -> usize {
    material.iter().map(cc_core::material_chars).sum()
}

/// S431: only the summaries of the documents search finds for the question are given, with the whole
/// project's and their folder's, each sentence under its passage's key; and all of it fits the room,
/// however little that is.
#[tokio::test(flavor = "current_thread")]
async fn a_question_starts_from_what_fits_it_within_one_reading() {
    let t = TempDir::new("app-s431-fits").expect("temp");
    let (app, entry, _stub, _s1) = project_of_many(&t).await;
    let store = app.open_project(&entry.id).expect("store");
    let levers = crate::Levers::default();
    let passages = app
        .fused_passages(&levers, &store, &[], ASKED, 2)
        .expect("search");
    let start = |room: usize| {
        crate::starting::material(&levers, &store, &[], ASKED, &passages, &[], room)
            .expect("material")
    };
    let Start {
        wiki: material,
        passages: beside,
        started,
    } = start(40_000);
    assert!(
        !beside.is_empty()
            && beside
                .iter()
                .all(|m| !material.iter().any(|x| x.key == m.key)),
        "search's passages are kept apart, each once: {beside:?}"
    );
    assert!(chars(&material) <= 40_000);
    assert!(
        material
            .iter()
            .all(|m| m.kind == HandleKind::Evidence && m.key.starts_with("span:")),
        "each is kept under a passage of a document: {material:?}"
    );
    assert!(
        material
            .iter()
            .any(|m| m.text.contains("(summary of the whole project)"))
    );
    assert!(
        material
            .iter()
            .any(|m| m.text.contains("(summary of the folder parade)")),
        "the folder the fitting documents are in: {material:?}"
    );
    assert!(
        !material.iter().any(|m| m.text.contains("about a shed")),
        "no document that does not fit: {material:?}"
    );
    assert_eq!((started.summaries, started.summarised), (2, OTHERS + 2));
    let words = started.words().expect("said");
    assert!(
        words.contains(&format!("2 of the {} documents summarised", OTHERS + 2)),
        "{words}"
    );
    // Little room: less is given, the project's first, and never more than the room.
    for room in [0, 200, 700, 1_500] {
        let less = start(room);
        let all = chars(&less.wiki) + chars(&less.passages);
        assert!(all <= room, "{room}: {all}");
        assert!(less.wiki.len() <= material.len());
    }
    // With the summaries switched off there is none, and the passages start the question.
    let off = crate::Levers {
        summaries: false,
        ..levers
    };
    let Start { wiki, started, .. } =
        crate::starting::material(&off, &store, &[], ASKED, &passages, &[], 40_000)
            .expect("material");
    assert!(wiki.iter().all(|m| !m.text.contains("(summary of ")));
    assert_eq!((started.project, started.summaries), (false, 0));
    assert!(started.passages > 0);
}

/// The run's calls by step, for a question asked as [`crate::App::ask`] asks it, with its answer.
async fn asked(
    app: &App,
    entry: &ProjectEntry,
    question: &str,
) -> (crate::AnswerReport, Vec<cc_models::Traced>) {
    let routes = app.routes(app.ask_level(entry)).await.expect("routes");
    let from = app.cache().trace().len();
    let asked = app
        .ask(entry, question, &routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked");
    assert!(
        matches!(asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    (
        asked.answer.expect("an answer"),
        app.cache().trace().split_off(from),
    )
}

/// The last answer the chat model was asked to write, as it was sent.
fn written(stub: &StubServer) -> serde_json::Value {
    stub.requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| r.json())
        .rfind(|j| {
            j["messages"][0]["content"]
                .as_str()
                .is_some_and(|s| s.starts_with("You answer the person's task"))
        })
        .expect("an answer was asked for")
}

fn yes(noul: f64) -> serde_json::Value {
    serde_json::json!({"type": "noul", "noul": noul})
}

fn times(trace: &[cc_models::Traced], step: &str) -> usize {
    paths::asked_for(trace, step).0
}

/// S431 through the app's own ask: over a folder whose summaries are many readings, System One is not
/// asked about each document and nothing is read in parts.
#[tokio::test(flavor = "current_thread")]
async fn a_question_on_a_large_folder_is_read_in_no_parts_and_asks_of_no_document_by_itself() {
    let t = TempDir::new("app-s431-path").expect("temp");
    let (app, entry, stub, _s1) = project_of_many(&t).await;
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#,
    ));
    let (_, trace) = asked(&app, &entry, ASKED).await;
    for step in ["read-whole", "read-part", "plan"] {
        assert_eq!(times(&trace, step), 0, "{step}: {trace:?}");
    }
    assert_eq!(times(&trace, "write"), 1, "{trace:?}");
    // Not sure that it was enough, the run writes as it did, thinking where the model can.
    assert_eq!(written(&stub)["think"], true);
}

/// S434: of the documents search's passages are in, the page System One reads as holding the answer is
/// given whole, before anything else; one it does not is not opened.
#[tokio::test(flavor = "current_thread")]
async fn the_page_that_holds_the_answer_is_opened_whole_before_anything_else() {
    let t = TempDir::new("app-s434-page").expect("temp");
    let (app, entry, _stub, s1) = project_of_many(&t).await;
    s1.answer_stating(
        crate::work::WHOLE_QUESTION,
        "Document: parade/plan.txt",
        &yes(0.9),
    );
    s1.answer_instructed(crate::work::WHOLE_QUESTION, &yes(0.3));
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let store = app.open_project(&entry.id).expect("store");
    let levers = crate::Levers::default();
    let passages = app
        .fused_passages(&levers, &store, &[], ASKED, 10)
        .expect("search");
    let decider = routes.decision_model(Some(&entry.id));
    let (pages, _) = crate::starting::pages_that_fit(decider.as_ref(), &store, ASKED, &passages)
        .await
        .expect("chosen");
    assert_eq!(pages.len(), 1, "{pages:?}");
    let Start { wiki, started, .. } =
        crate::starting::material(&levers, &store, &[], ASKED, &passages, &pages, 40_000)
            .expect("material");
    assert!(
        wiki[0].text.contains("Ann Lee orders them.")
            && wiki[0].text.ends_with("(parade/plan.txt)"),
        "{:?}",
        wiki[0]
    );
    assert_eq!(started.opened, ["parade/plan.txt"]);
    let words = started.words().expect("said");
    assert!(words.contains("read whole parade/plan.txt"), "{words}");
    let (none, _) = crate::starting::pages_that_fit(None, &store, ASKED, &passages)
        .await
        .expect("chosen");
    assert!(none.is_empty(), "with no System One none is opened");
}

/// S435: a fact System One is sure of is stated with no chat model asked, and it is judged with the
/// claim it is from, before the passages; one it is not sure of goes to the checker, in the full check.
#[tokio::test(flavor = "current_thread")]
async fn a_fact_system_one_is_sure_of_is_not_judged_by_the_chat_model() {
    for (noul, judged) in [(0.97, 0), (0.9, 1)] {
        let t = TempDir::new("app-s435-fact").expect("temp");
        let (app, entry, stub, s1) = project_of_many(&t).await;
        app.set_levers(crate::Levers {
            route: cc_core::RouteMode::Off,
            triage: cc_core::TriageMode::Off,
            rerank: false,
            // The full check: what System One is not sure of goes to the checker (S451).
            full_check: true,
            ..crate::Levers::default()
        });
        s1.answer_instructed(
            cc_core::START_FIRST,
            &super::quick::sure(cc_core::GATE_ENOUGH),
        );
        s1.answer_instructed(crate::support::FACT_QUESTION, &yes(noul));
        for reply in [
            r#"{"step":"final_answer","claims":[{"text":"The lantern parade needs three hundred paper lanterns.","cites":["ev_2","ev_3"]}],"caveats":[]}"#,
            r#"{"stated":true,"why":"The passage says so."}"#,
        ] {
            stub.script_chat(ChatScript::answer(reply));
        }
        let (answer, trace) = asked(&app, &entry, ASKED).await;
        assert_eq!(times(&trace, "judge-fact"), judged, "{noul}: {trace:?}");
        assert!(answer.claims[0].support.is_none(), "{answer:?}");
        assert_eq!(answer.support.map(|s| s.stated), Some(1));
        let state = s1
            .requests()
            .iter()
            .map(|r| r.json())
            .find(|j| j["questions"]["states"].is_object())
            .expect("System One was asked of the fact")["state"]
            .clone();
        assert!(
            state.as_str().is_some_and(|s| s.starts_with(
                "The person was told: The lantern parade needs three hundred paper lanterns.\n\nPassages:\n"
            ) && s.ends_with("Claim: The lantern parade needs three hundred paper lanterns.")),
            "{state}"
        );
    }
}

/// S432 through the app's own ask: System One sure that the Wiki and the map answer the question, the
/// chat model writes once, with no plan, no pick and no look-up; its claim cites the document's
/// passage, never a page; and the answer says that search's passages were not read.
#[tokio::test(flavor = "current_thread")]
async fn a_question_the_wiki_answers_is_written_at_once_and_cites_the_passage() {
    let t = TempDir::new("app-s432-path").expect("temp");
    let (app, entry, stub, s1) = project_of_many(&t).await;
    s1.answer_instructed(
        cc_core::START_FIRST,
        &super::quick::sure(cc_core::GATE_ENOUGH),
    );
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[{"text":"The lantern parade needs three hundred paper lanterns.","cites":["ev_2","ev_3"]}],"caveats":[]}"#,
    ));
    let (answer, trace) = asked(&app, &entry, ASKED).await;
    assert_eq!(times(&trace, "start"), 1, "{trace:?}");
    for step in ["plan", "pick", "take", "gate", "read-part", "read-whole"] {
        assert_eq!(times(&trace, step), 0, "{step}: {trace:?}");
    }
    assert_eq!(times(&trace, "write"), 1, "{trace:?}");
    // S434: a short answer, written without thinking.
    let sent = written(&stub);
    assert_eq!(sent["think"], false, "{sent}");
    let cited = &answer.claims[0].citations;
    assert!(!cited.is_empty(), "{answer:?}");
    assert!(
        cited.iter().all(|c| c.document.starts_with("parade/")),
        "each citation is a document's passage: {cited:?}"
    );
    assert!(
        answer
            .reading
            .contains("so search's passages were not read."),
        "{}",
        answer.reading
    );
    let store = app.open_project(&entry.id).expect("store");
    let rows = crate::work_graph::harness_rows(&store).expect("rows");
    assert!(rows.routed.is_empty(), "no reading of the kind: {rows:?}");
}

/// S433 through the app's own ask: short of an answer with the Wiki alone, System One judges again
/// once search's passages are read, and is sure: the chat model writes once, nothing is planned,
/// picked or looked up, and the answer names the passages it started from.
#[tokio::test(flavor = "current_thread")]
async fn a_question_the_wiki_does_not_answer_is_answered_from_searchs_passages() {
    let t = TempDir::new("app-s433-path").expect("temp");
    let (app, entry, stub, s1) = project_of_many(&t).await;
    s1.answer_stating(
        cc_core::START_FIRST,
        "Passages search found",
        &super::quick::sure(cc_core::GATE_ENOUGH),
    );
    s1.answer_instructed(
        cc_core::START_FIRST,
        &super::quick::sure(cc_core::GATE_SHORT),
    );
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#,
    ));
    let (answer, trace) = asked(&app, &entry, ASKED).await;
    assert_eq!(times(&trace, "start"), 2, "{trace:?}");
    for step in ["plan", "pick", "take", "gate", "read-part"] {
        assert_eq!(times(&trace, step), 0, "{step}: {trace:?}");
    }
    assert_eq!(times(&trace, "write"), 1, "{trace:?}");
    assert!(
        answer.reading.contains("search found for the question")
            && !answer.reading.contains("were not read"),
        "{}",
        answer.reading
    );
}

/// S432: a follow-up in a chat that the Wiki answers is not planned by the chat model.
#[tokio::test(flavor = "current_thread")]
async fn a_follow_up_the_wiki_answers_is_not_planned() {
    let t = TempDir::new("app-s432-chat").expect("temp");
    let (app, entry, stub, s1) = project_of_many(&t).await;
    s1.answer_instructed(
        cc_core::START_FIRST,
        &super::quick::sure(cc_core::GATE_ENOUGH),
    );
    const WRITTEN: &str =
        r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#;
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let mut after = None;
    for question in [ASKED, "What is the lantern parade's plan?"] {
        stub.script_chat(ChatScript::answer(WRITTEN));
        let from = app.cache().trace().len();
        let (asked, turn) = app
            .ask_in_chat(
                &entry,
                question,
                &routes,
                after,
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
        let trace = app.cache().trace().split_off(from);
        assert_eq!(times(&trace, "plan"), 0, "{question}: {trace:?}");
        assert_eq!(times(&trace, "write"), 1, "{question}: {trace:?}");
        after = Some(turn);
    }
}

/// S432: what the Wiki's front page says is given sentence by sentence under the passage each cites,
/// the person's own page that fits comes before it all, and once a document no longer reads as the
/// page quotes it, the page is not taken at its word.
#[tokio::test(flavor = "current_thread")]
async fn the_persons_page_then_the_wikis_overview_start_a_question_under_their_passages() {
    use super::wiki::{DIGEST, MEMO, OVERVIEW, SUMMARY, WHOLE, extracted, memo_project};
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-s432-wiki").expect("temp");
    let (app, entry, folder) = memo_project(&t, &stub).await;
    for answer in [MEMO, SUMMARY, WHOLE, DIGEST, OVERVIEW] {
        stub.script_chat(ChatScript::answer(answer));
    }
    extracted(&app, &entry).await;
    crate::wiki_pages::write_new(
        &app.open_project(&entry.id).expect("store"),
        "Launch terms",
        "The launch is the first sailing of the ferry.",
    )
    .expect("the person's page");
    app.map(&entry, |_| {}).expect("mapped with the page");
    let start = |question: &str| {
        let store = app.open_project(&entry.id).expect("store");
        let levers = crate::Levers::default();
        let passages = app
            .fused_passages(&levers, &store, &[], question, 10)
            .expect("search");
        crate::starting::material(&levers, &store, &[], question, &passages, &[], 40_000)
            .expect("material")
    };
    let Start { wiki, started, .. } = start("Who decided to delay the launch?");
    assert!(
        wiki[0].text.contains("first sailing of the ferry")
            && wiki[0].text.contains("the person's own Wiki page"),
        "{wiki:?}"
    );
    let told = wiki
        .iter()
        .find(|m| m.text.contains("(the Wiki's page "))
        .expect("the front page's overview");
    assert!(
        told.text
            .starts_with("Ada Byron decided to delay the launch (the Wiki's page "),
        "{}",
        told.text
    );
    assert!(
        told.text
            .ends_with("Its passage: \"Ada Byron decided to delay\""),
        "{}",
        told.text
    );
    assert!(
        wiki.iter().all(|m| m.kind == HandleKind::Evidence),
        "{wiki:?}"
    );
    let words = started.words().expect("said");
    assert!(
        words.contains("From the Wiki: your own page wiki/Launch-terms.md, and the page "),
        "{words}"
    );

    std::fs::write(
        folder.join("memo.md"),
        "# Memo\n\nThe launch was put off by the harbour board, not by Ada.",
    )
    .expect("changed");
    app.map(&entry, |_| {}).expect("mapped again");
    let Start { wiki, .. } = start("Who decided to delay the launch?");
    assert!(
        wiki.iter().all(|m| !m.text.contains("(the Wiki's page ")),
        "the page quotes what the memo no longer says: {wiki:?}"
    );
}
