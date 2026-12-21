//! Story S450 through the app's own ask (ADR 0145): a question about a folder whose every passage fits
//! one reading is written from all of it at once. The folder is the demo's, the chat model and the
//! decision model stubs, and nothing here leaves this computer.

use super::pick::{chats, project};
use super::*;
use cc_core::{DirectMode, Frame, Outcome};
use serde_json::json;

const S1: &str = "pplx-decider-flash:4b";

const WRITTEN: &str = r#"{"step":"final_answer","claims":[],"caveats":["The folder was read."]}"#;

fn decisions(s1: &StubServer) -> usize {
    s1.requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .count()
}

/// The one chat call of the ask, as it was sent: its instructions and its prompt.
fn sent(stub: &StubServer) -> (String, String) {
    let j = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| r.json())
        .next_back()
        .expect("a chat call");
    let text = |n: usize| {
        j["messages"][n]["content"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    (text(0), text(1))
}

/// The whole demo folder fits one reading: the chat model is asked once, to write, System One is
/// asked nothing, and the prompt opens with every passage in its documents' order. The answer says
/// what it started from and that nothing was searched.
#[tokio::test(flavor = "current_thread")]
async fn a_folder_that_fits_is_written_from_at_once_by_one_call() {
    let t = TempDir::new("app-s450-direct").expect("temp");
    let (app, entry, stub, s1) = project(&t, "look_up").await;
    app.set_direct(DirectMode::Thinking);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let (chats_before, decisions_before) = (chats(&stub), decisions(&s1));
    stub.script_chat(ChatScript::answer(WRITTEN));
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
    assert_eq!(chats(&stub) - chats_before, 1, "the writing alone");
    assert_eq!(
        decisions(&s1) - decisions_before,
        0,
        "System One is asked nothing"
    );
    assert!(
        !frames.iter().any(
            |f| matches!(f, Frame::StepStarted { words, .. } if words == "Choosing what to look up")
        ),
        "nothing is picked"
    );
    let (_, prompt) = sent(&stub);
    assert!(
        prompt.starts_with("The folder's passages, each with its handle in square brackets:\n["),
        "{}",
        prompt.chars().take(300).collect::<String>()
    );
    let task = prompt
        .find("Task: What does the folder say about the delay?")
        .expect("the task");
    // Every document of the folder is in front of the task, in the order of the paths.
    let store = app.open_project(&entry.id).expect("open");
    let mut paths: Vec<String> = cc_ingest::documents(&store)
        .expect("documents")
        .into_iter()
        .map(|d| d.path)
        .collect();
    paths.sort();
    let mut last = 0;
    for path in &paths {
        let at = prompt[last..]
            .find(&format!("({path}"))
            .unwrap_or_else(|| panic!("{path} is not in the prompt after the one before it"))
            + last;
        assert!(at < task, "{path} comes after the task");
        last = at;
    }
    let answer = asked.answer.expect("an answer");
    assert!(
        answer.reading.contains("Started from the whole folder:")
            && answer
                .reading
                .contains("Nothing was searched for the question."),
        "{}",
        answer.reading
    );
    let used = answer.settings.expect("what it ran with");
    assert!(
        used.settings
            .iter()
            .any(|u| u.setting == crate::effective::DIRECT
                && u.value == "written from all of it at once, thinking first"),
        "{:?}",
        used.settings
    );
}

/// Off, the same question is searched and picked as before; and a folder past the room is not given
/// whole, so its question goes as before too.
#[tokio::test(flavor = "current_thread")]
async fn off_or_past_one_reading_the_question_goes_as_before() {
    let t = TempDir::new("app-s450-off").expect("temp");
    let (app, entry, stub, s1) = project(&t, "look_up").await;
    app.set_direct(DirectMode::Off);
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let before = decisions(&s1);
    stub.script_chat(ChatScript::answer(WRITTEN));
    let mut frames = Vec::new();
    app.ask(
        &entry,
        "What does the folder say about the delay?",
        &routes,
        |f| frames.push(f),
        &cc_host::Cancel::new(),
    )
    .await
    .expect("asked");
    assert!(decisions(&s1) > before, "System One picks, as before");
    let store = app.open_project(&entry.id).expect("open");
    assert!(
        crate::direct::whole_folder(&store, usize::MAX)
            .expect("read")
            .is_some()
    );
    assert!(
        crate::direct::whole_folder(&store, 200)
            .expect("read")
            .is_none(),
        "past the room, the folder is not given whole"
    );
}

/// S455: the direct path is the default, and the window's way of asking takes it. A question typed
/// with no kind chosen is settled as an answer by System One, its one decision, and written at once
/// from the whole folder by one call.
#[tokio::test(flavor = "current_thread")]
async fn with_no_kind_chosen_an_answer_is_written_at_once_by_default() {
    assert_eq!(crate::DIRECT, DirectMode::Quick, "the default");
    let t = TempDir::new("app-s455-open").expect("temp");
    let (app, entry, stub, s1) = project(&t, "answer").await;
    app.set_levers(crate::Levers {
        direct: crate::DIRECT,
        ..crate::Levers::default()
    });
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let (chats_before, decisions_before) = (chats(&stub), decisions(&s1));
    stub.script_chat(ChatScript::answer(WRITTEN));
    let mut frames = Vec::new();
    let (asked, _) = app
        .ask_in_chat_as(
            &entry,
            "What does the folder say about the delay?",
            &routes,
            None,
            crate::Asking::default(),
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
    assert_eq!(chats(&stub) - chats_before, 1, "the writing alone");
    // Its decisions: the kind, and what the person's words ask for from now on, which every turn of
    // a chat is read for.
    let asked_of_it: Vec<String> = s1
        .requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .skip(decisions_before)
        .map(|q| q.json()["questions"].to_string())
        .collect();
    assert_eq!(asked_of_it.len(), 2, "{asked_of_it:?}");
    assert!(
        asked_of_it[0].contains("A question about what the project's files say")
            && asked_of_it[1].contains("said_1"),
        "System One settles the kind, and is asked nothing else of the question: {asked_of_it:?}"
    );
    let (_, prompt) = sent(&stub);
    assert!(
        prompt.starts_with("The folder's passages, each with its handle in square brackets:\n["),
        "{}",
        prompt.chars().take(300).collect::<String>()
    );
    // S458: what the writing was sent is kept with the run's result, by the host's own count.
    let wrote: Vec<&crate::ChatSent> = asked.sent.iter().filter(|s| s.wrote()).collect();
    assert_eq!(wrote.len(), 1, "{:?}", asked.sent);
    assert_eq!(
        (wrote[0].what.as_str(), wrote[0].tokens),
        ("write", Some(ChatScript::answer(WRITTEN).tokens_in))
    );
    assert!(wrote[0].chars > prompt.chars().count(), "{:?}", wrote[0]);
    let answer = asked.answer.expect("an answer");
    assert!(
        answer.reading.contains("Started from the whole folder:"),
        "{}",
        answer.reading
    );
}

/// S458: a host that gives no count of a call's tokens leaves them not counted, never a zero.
#[tokio::test]
async fn a_host_that_counts_no_tokens_leaves_what_was_sent_not_counted() {
    let t = TempDir::new("app-s458-uncounted").expect("temp");
    let (app, entry, stub, _s1) = project(&t, "answer").await;
    app.set_levers(crate::Levers {
        direct: crate::DIRECT,
        ..crate::Levers::default()
    });
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    stub.script_chat(ChatScript {
        tokens_in: 0,
        tokens_out: 0,
        ..ChatScript::answer(WRITTEN)
    });
    let (asked, _) = app
        .ask_in_chat_as(
            &entry,
            "What does the folder say about the delay?",
            &routes,
            None,
            crate::Asking::default(),
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let wrote: Vec<&crate::ChatSent> = asked.sent.iter().filter(|s| s.wrote()).collect();
    assert_eq!(wrote.len(), 1, "{:?}", asked.sent);
    assert_eq!(wrote[0].tokens, None);
    assert!(wrote[0].chars > 0);
}

/// S455: where System One is not sure of the kind, the question is not written at once: the planner
/// chooses the kind as before, starting from the whole folder, and the answer says nothing was
/// searched.
#[tokio::test(flavor = "current_thread")]
async fn with_the_kind_not_settled_the_planner_starts_from_the_whole_folder() {
    let t = TempDir::new("app-s455-unsure").expect("temp");
    let (app, entry, stub, s1) = project(&t, "answer").await;
    // Not sure between two kinds, whichever way it is asked.
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({"q": {"type": "choice", "choice": "answer",
            "probabilities": {"answer": 0.5, "draft": 0.5}, "confidence": 0.5}}),
    );
    app.set_levers(crate::Levers {
        direct: crate::DIRECT,
        ..crate::Levers::default()
    });
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    let chats_before = chats(&stub);
    stub.script_chat(ChatScript::answer(
        r#"{"approach":"Answer from the folder.","look_for":[],"tools":[],"parts":[],"kind":"answer"}"#,
    ));
    stub.script_chat(ChatScript::answer(WRITTEN));
    let mut frames = Vec::new();
    let (asked, _) = app
        .ask_in_chat_as(
            &entry,
            "What does the folder say about the delay?",
            &routes,
            None,
            crate::Asking::default(),
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let said: Vec<String> = frames
        .iter()
        .filter_map(|f| match f {
            Frame::StepStarted { words, .. } => Some(words.clone()),
            _ => None,
        })
        .collect();
    // The planner chose the kind, then the answer was written: the plan is not shown the folder, the
    // writing is.
    let prompts: Vec<String> = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .skip(chats_before)
        .map(|r| {
            r.json()["messages"][1]["content"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert_eq!(prompts.len(), 2, "a plan and the writing: {said:?}");
    let store = app.open_project(&entry.id).expect("open");
    for d in cc_ingest::documents(&store).expect("documents") {
        if cc_ingest::chunks(&store, &d.id).expect("chunks").is_empty() {
            continue;
        }
        assert!(
            !prompts[0].contains(&format!("({}", d.path))
                && prompts[1].contains(&format!("({}", d.path)),
            "{} is given to the writing alone",
            d.path
        );
    }
    let answer = asked
        .answer
        .unwrap_or_else(|| panic!("an answer: {:?} {said:?}", asked.outcome));
    assert!(
        answer.reading.contains("Started from the whole folder:")
            && answer
                .reading
                .contains("Nothing was searched for the question."),
        "{}",
        answer.reading
    );
}

/// S455: the turns of a chat the prompt carries are taken from the folder's room, which is never
/// less than nothing.
#[test]
fn a_chats_turns_are_taken_from_the_folders_room() {
    assert_eq!(crate::direct::room(40_000, 100_000, 0), 50_000);
    assert_eq!(
        crate::direct::room(40_000, 60_000, 0),
        40_000,
        "one reading at the least"
    );
    assert_eq!(crate::direct::room(40_000, 100_000, 30_000), 20_000);
    assert_eq!(crate::direct::room(40_000, 100_000, 90_000), 0);
}

/// The demo folder mapped and summarised, then a System One added that scores every document `read`
/// for a question.
async fn scored_project(
    t: &TempDir,
    read: f64,
    unsummarised: usize,
) -> (App, ProjectEntry, StubServer) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let made = app
        .new_project("Demo", &demo_in(t, "folder"))
        .expect("made");
    let entry = app.projects().expect("list").remove(0);
    assert_eq!(entry.id, made.id);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    // A summary resting on no passage of its document is not written, as the map leaves a few.
    for i in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(match i < unsummarised {
            true => {
                r#"{"sentences":[{"text":"It is part of the demo.","quote":"zq no such passage"}]}"#
            }
            false => r#"{"sentences":[{"text":"It is part of the demo.","quote":"the"}]}"#,
        }));
    }
    app.extract(&entry, &routes, |_| {})
        .await
        .expect("extracted");
    let s1 = system_one_host(S1, json!({"read": {"type": "noul", "noul": read}})).await;
    app.add_host(&s1.url(), false, |_| {})
        .await
        .expect("System One host");
    (app, entry, s1)
}

/// S461: the documents chosen for a question are given whole, best first while they fit, a document
/// too big with those before it passed over, then laid out in their paths' order; none where none fits.
#[tokio::test(flavor = "current_thread")]
async fn the_documents_chosen_are_given_whole_best_first_within_the_room() {
    let t = TempDir::new("app-s461-chosen").expect("temp");
    let (app, entry, _stub, _s1) = project(&t, "look_up").await;
    let store = app.open_project(&entry.id).expect("open");
    let mut docs = cc_ingest::documents(&store).expect("documents");
    docs.sort_by(|a, b| a.path.cmp(&b.path));
    let size = |id: &str| {
        crate::direct::chosen(&store, &[id.to_string()], usize::MAX)
            .expect("read")
            .map(|w| {
                w.material
                    .iter()
                    .map(|m| m.text.chars().count() + 12)
                    .sum::<usize>()
            })
            .expect("a document fits alone")
    };
    let (first, last) = (&docs[0], &docs[docs.len() - 1]);
    // Best first: the last path, then the first; both fit, laid out by path.
    let best = [last.id.clone(), first.id.clone()];
    let both = crate::direct::chosen(&store, &best, usize::MAX)
        .expect("read")
        .expect("both fit");
    assert_eq!(both.documents, 2);
    let path_of = |m: &cc_core::Material| m.text.contains(&format!("({}", first.path));
    assert!(path_of(&both.material[0]), "{:?}", both.material[0]);
    // Room for the best alone: the question goes as before, with no chosen document left unread.
    assert!(
        crate::direct::chosen(&store, &best, size(&last.id))
            .expect("read")
            .is_none()
    );
    assert!(
        crate::direct::chosen(&store, &best, 10)
            .expect("read")
            .is_none()
    );
}

/// Arc F1's refinement: in a project a deep map summarised, `question_cards` on the fast map scores
/// no more documents than before; the wider count is for cards alone, as measured.
#[tokio::test(flavor = "current_thread")]
async fn question_cards_score_no_more_where_a_deep_map_left_summaries() {
    let t = TempDir::new("app-f1-summaries-scored").expect("temp");
    let (app, entry, s1) = scored_project(&t, 0.9, 0).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let store = app.open_project(&entry.id).expect("open");
    let levers = crate::Levers {
        question_cards: true,
        deep_map: false,
        ..app.levers()
    };
    let before = decisions(&s1);
    let whole = app
        .chosen_whole(
            &store,
            &entry.id,
            "What was agreed?",
            &routes,
            usize::MAX,
            (&levers, &crate::searched::Searched::default(), 1),
        )
        .await
        .expect("chosen");
    assert_eq!(decisions(&s1) - before, 1, "one scored, as `most` says");
    assert_eq!(whole.and_then(|w| w.scored).map(|s| s.0), Some(1));
}

/// S461: System One scores each document's summary for the question; those at or above the line are
/// chosen and given whole, and with every score under it none is.
#[tokio::test(flavor = "current_thread")]
async fn system_one_chooses_the_documents_a_question_bears_on() {
    for (read, chosen, unsummarised) in [
        (0.9, true, 0),
        (0.1, false, 0),
        (0.9, true, 2),
        (0.1, false, 2),
    ] {
        let t = TempDir::new(&format!("app-s461-scored-{chosen}-{unsummarised}")).expect("temp");
        let (app, entry, s1) = scored_project(&t, read, unsummarised).await;
        let routes = app
            .routes(cc_models::Sensitivity::Private)
            .await
            .expect("routes");
        let store = app.open_project(&entry.id).expect("open");
        let before = decisions(&s1);
        let whole = app
            .chosen_whole(
                &store,
                &entry.id,
                "What was agreed?",
                &routes,
                usize::MAX,
                (
                    &app.levers(),
                    &crate::searched::Searched::default(),
                    crate::direct::SCORED_MOST,
                ),
            )
            .await
            .expect("chosen");
        let summarised = cc_extract::summaries(&store)
            .expect("summaries")
            .iter()
            .filter(|s| s.problem.is_none() && !s.sentences.is_empty())
            .count();
        assert!(summarised > 1);
        assert_eq!(
            summarised + unsummarised,
            DEMO_DOCS,
            "the map left {unsummarised} unsummarised"
        );
        assert_eq!(decisions(&s1) - before, summarised, "one score a document");
        assert_eq!(whole.is_some(), chosen, "scored {read}");
        // A document with no summary is read with those chosen, never on its own.
        if let Some(whole) = whole {
            assert_eq!(whole.documents, summarised + unsummarised, "{unsummarised}");
        }
    }
}

/// S466: past the most it scores, System One scores only the documents the question's own search
/// ranks first, and what was started from says how many of how many.
#[tokio::test(flavor = "current_thread")]
async fn past_the_most_it_scores_system_one_scores_only_those_search_ranks_first() {
    let t = TempDir::new("app-s466-fewer").expect("temp");
    let (app, entry, s1) = scored_project(&t, 0.9, 0).await;
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let store = app.open_project(&entry.id).expect("open");
    let question = "When did the harbour cafe close, and who agreed the opening?";
    // Search's own first three documents, by their file names.
    let names: std::collections::HashMap<String, String> = cc_ingest::folder_documents(&store)
        .expect("docs")
        .into_iter()
        .map(|d| {
            let name = d.path.rsplit('/').next().unwrap_or(&d.path).to_string();
            (d.id, name)
        })
        .collect();
    let mut first: Vec<String> = Vec::new();
    for hit in app
        .fused_passages(&app.levers(), &store, &[], question, cc_tools::GATHER)
        .expect("search")
    {
        let name = &names[&hit.chunk.doc_id];
        if first.len() < 3 && !first.contains(name) {
            first.push(name.clone());
        }
    }
    let (from, before) = (s1.requests().len(), decisions(&s1));
    let whole = app
        .chosen_whole(
            &store,
            &entry.id,
            question,
            &routes,
            usize::MAX,
            (&app.levers(), &crate::searched::Searched::default(), 3),
        )
        .await
        .expect("chosen")
        .expect("some are chosen");
    let asked = decisions(&s1) - before;
    assert!((1..=3).contains(&asked), "scored {asked}");
    assert_eq!(whole.scored, Some((asked, DEMO_DOCS)));
    assert_eq!(whole.documents, asked, "only those scored are chosen");
    let sent: Vec<String> = s1
        .requests()
        .split_off(from)
        .into_iter()
        .filter(|r| r.path == "/v1/systemone")
        .map(|r| r.json().to_string())
        .collect();
    let mut scored: Vec<&String> = names
        .values()
        .filter(|n| sent.iter().any(|r| r.contains(n.as_str())))
        .collect();
    scored.sort();
    let mut expected: Vec<&String> = first.iter().collect();
    expected.sort();
    assert_eq!(
        scored, expected,
        "the documents search ranks first are those scored"
    );
}

/// S461: what was started from says the documents were chosen, not the whole folder.
#[test]
fn chosen_documents_are_said_to_be_chosen() {
    let started = crate::work::StartedFrom {
        direct: Some((3, 40)),
        chosen: true,
        ..crate::work::StartedFrom::default()
    };
    assert_eq!(
        started.words().as_deref(),
        Some(
            "Started from 3 documents System One chose for the question, each whole: 40 passages. Nothing was searched for it."
        )
    );
}

/// S466: where System One scored only some, the start says how many of how many.
#[test]
fn documents_scored_of_the_summarised_are_said() {
    let started = crate::work::StartedFrom {
        direct: Some((2, 30)),
        chosen: true,
        scored: Some((24, 69)),
        ..crate::work::StartedFrom::default()
    };
    assert_eq!(
        started.words().as_deref(),
        Some(
            "Started from 2 documents System One chose for the question, each whole: 30 passages. System One scored the 24 of the 69 summarised that search ranked first; the rest were not scored."
        )
    );
}

/// S467: a summary is scored from its first sentences within the characters allowed, and a first
/// sentence longer than that alone is cut at a word.
#[test]
fn a_summary_is_scored_from_its_first_sentences() {
    let sentences = ["One two three.", "Four five six.", "Seven eight nine."];
    assert_eq!(
        crate::work::first_sentences(&sentences, 31),
        ["One two three.", "Four five six."]
    );
    assert_eq!(crate::work::first_sentences(&sentences, 600), sentences);
    assert_eq!(
        crate::work::first_sentences(&["Alpha beta gamma delta."], 12),
        ["Alpha beta"]
    );
    assert_eq!(
        crate::work::first_sentences(&["Ünïcödé wörds hëre"], 9),
        ["Ünïcödé"]
    );
    // A sentence of exactly the characters allowed is kept whole; a leading space cuts nothing.
    assert_eq!(
        crate::work::first_sentences(&["Ten chars."], 10),
        ["Ten chars."]
    );
    assert_eq!(
        crate::work::first_sentences(&[" Alpha beta gamma."], 11),
        ["Alpha beta"]
    );
}
