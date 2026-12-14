//! S181, S182, S183: a task from the window carries a kind. An unchecked kind runs with nothing
//! mapped, delivers with no support check, holds no claims and says "Not source-checked"; a checked
//! kind chosen with nothing mapped is still refused; an open kind is the planner's to choose.

use super::*;
use cc_core::TaskKind;

/// An app with one stub host, and a project over a folder with one file that is not mapped.
pub(super) async fn unmapped(t: &TempDir) -> (StubServer, App, ProjectEntry, Routes) {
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
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("dir");
    std::fs::write(folder.join("plan.md"), "# Plan\n\nThe opening is in May.\n").expect("file");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    (stub, app, entry, routes)
}

const PLAN: &str = r#"{"approach":"Talk it through.","look_for":[],"tools":[],"parts":[]}"#;
const CHAT_PLAN: &str =
    r#"{"approach":"Talk it through.","look_for":[],"tools":[],"parts":[],"kind":"chat"}"#;
const REPLY: &str = r#"{"step":"final_result","done":"A risk register lists each risk with its owner, likelihood, impact and response.","files":[],"caveats":[]}"#;

fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .count()
}

#[tokio::test(flavor = "current_thread")]
async fn a_chat_in_a_project_with_nothing_mapped_replies_and_is_not_source_checked() {
    let t = TempDir::new("app-kind-chat").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    stub.script_chat(ChatScript::answer(PLAN));
    stub.script_chat(ChatScript::answer(REPLY));
    let before = chats(&stub);
    let cancel = cc_host::Cancel::new();
    let (asked, turn) = app
        .ask_in_chat_as(
            &entry,
            "How would I lay out a risk register?",
            &routes,
            None,
            crate::Asking {
                kind: Some(TaskKind::Chat),
                open: None,
            },
            |_| {},
            &cancel,
        )
        .await
        .expect("asked");
    let answer = asked.answer.expect("a result");
    assert_eq!(answer.kind.as_deref(), Some("chat"));
    assert!(!answer.checked());
    assert_eq!(
        answer.written.as_ref().map(|w| w.done.as_str()),
        Some("A risk register lists each risk with its owner, likelihood, impact and response.")
    );
    assert!(answer.claims.is_empty());
    assert_eq!(answer.verdict, "Not source-checked.");
    assert!(answer.support.is_none(), "no support check ran");
    assert_eq!(turn, 1, "kept as the chat's first turn");
    // The plan and the reply, and no checker's call: nothing was verified or checked fact by fact.
    let asked_models: Vec<String> = stub.requests()[..]
        .iter()
        .filter(|r| r.path == "/api/chat")
        .skip(before)
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert!(
        asked_models.len() >= 2 && asked_models[1].contains("final_result"),
        "{} calls",
        asked_models.len()
    );
    assert!(
        asked_models
            .iter()
            .all(|b| !b.contains("You check whether")),
        "no support check"
    );
    // The file it was not asked to change is as it was.
    assert_eq!(
        std::fs::read_to_string(t.path().join("folder/plan.md")).expect("read"),
        "# Plan\n\nThe opening is in May.\n"
    );
}

/// S185: nothing is refused for want of a map. A checked kind with nothing mapped runs, says it read
/// nothing yet, and a file the task names that is not mapped is named as not read; an unchecked kind reads
/// that file directly.
#[tokio::test(flavor = "current_thread")]
async fn work_starts_before_anything_is_mapped() {
    let t = TempDir::new("app-kind-unmapped").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    stub.script_chat(ChatScript::answer(PLAN));
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[],"caveats":[]}"#,
    ));
    let cancel = cc_host::Cancel::new();
    let (asked, _) = app
        .ask_in_chat_as(
            &entry,
            "What does plan.md say?",
            &routes,
            None,
            crate::Asking {
                kind: Some(TaskKind::Answer),
                open: None,
            },
            |_| {},
            &cancel,
        )
        .await
        .expect("not refused");
    let answer = asked.answer.expect("an answer");
    assert!(
        answer
            .caveats
            .iter()
            .any(|c| c == crate::work::NOTHING_MAPPED),
        "{:?}",
        answer.caveats
    );
    assert!(
        answer.caveats.iter().any(
            |c| c == "plan.md was not read: it is not mapped yet, so nothing here rests on it."
        ),
        "{:?}",
        answer.caveats
    );

    // A chat reads the named file directly: its text is in the run's prompt, never as a source.
    stub.script_chat(ChatScript::answer(PLAN));
    stub.script_chat(ChatScript::answer(REPLY));
    let before = stub.requests().len();
    app.ask_in_chat_as(
        &entry,
        "Talk me through plan.md",
        &routes,
        None,
        crate::Asking {
            kind: Some(TaskKind::Chat),
            open: None,
        },
        |_| {},
        &cancel,
    )
    .await
    .expect("asked");
    let sent: Vec<String> = stub.requests()[before..]
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert!(
        sent.iter().any(
            |b| b.contains("Files the task names that are not mapped yet")
                && b.contains("The opening is in May.")
        ),
        "the named file's text reached the prompt"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn an_open_kind_is_the_planners_to_choose() {
    let t = TempDir::new("app-kind-open").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    stub.script_chat(ChatScript::answer(
        r#"{"approach":"Talk it through.","look_for":[],"tools":[],"parts":[],"kind":"chat"}"#,
    ));
    stub.script_chat(ChatScript::answer(REPLY));
    let cancel = cc_host::Cancel::new();
    let (asked, _) = app
        .ask_in_chat_as(
            &entry,
            "How would I lay out a risk register?",
            &routes,
            None,
            crate::Asking::default(),
            |_| {},
            &cancel,
        )
        .await
        .expect("asked");
    let answer = asked.answer.expect("a result");
    assert_eq!(answer.kind.as_deref(), Some("chat"));
    assert!(!answer.checked());
}

/// S384: an eval's answer task and a plain `harness ask` ask as the window does with no kind chosen:
/// the kind is open, so the planner's choice stands, the run is kept in no chat, and with the file
/// tools not asked for no request offers one, so nobody is waited on and no file changes.
#[tokio::test(flavor = "current_thread")]
async fn asking_as_the_window_leaves_the_kind_open_and_keeps_no_chat() {
    let t = TempDir::new("app-ask-as-window").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    stub.script_chat(ChatScript::answer(CHAT_PLAN));
    stub.script_chat(ChatScript::answer(REPLY));
    let cancel = cc_host::Cancel::new();
    let asked = app
        .ask_as_window(
            &entry,
            "How would I lay out a risk register?",
            &routes,
            |_| {},
            &cancel,
        )
        .await
        .expect("asked");
    let answer = asked.answer.expect("a result");
    assert_eq!(answer.kind.as_deref(), Some("chat"), "the planner chose");
    assert!(
        app.chat(&entry).expect("chat").latest().is_none(),
        "kept in no chat"
    );
    assert!(
        stub.requests()
            .iter()
            .all(|r| !String::from_utf8_lossy(&r.body).contains("write_file")),
        "no file tool offered"
    );
}

/// S248: "add a section on…" with the kind left open is the planner's to call a draft, with the open
/// file or with none; filling a response is not among the kinds it is offered.
#[tokio::test(flavor = "current_thread")]
async fn adding_to_the_open_document_with_the_kind_left_open_is_a_draft() {
    const DRAFT_PLAN: &str =
        r#"{"approach":"Write the section.","look_for":[],"tools":[],"parts":[],"kind":"draft"}"#;
    const SECTION: &str = r#"{"step":"final_document","title":"Delivery risks","sections":[{"heading":"Delivery risks","paragraphs":["The cases come from one maker."]}],"missing":[],"caveats":[]}"#;
    for open in [
        Some("Opening delay report.docx\n\nThe opening was put back."),
        None,
    ] {
        let t = TempDir::new("app-kind-add-section").expect("temp");
        let (stub, app, entry, routes) = unmapped(&t).await;
        stub.script_chat(ChatScript::answer(DRAFT_PLAN));
        stub.script_chat(ChatScript::answer(SECTION));
        let cancel = cc_host::Cancel::new();
        let (asked, _) = app
            .ask_in_chat_as(
                &entry,
                "Add a section on delivery risks",
                &routes,
                None,
                crate::Asking { kind: None, open },
                |_| {},
                &cancel,
            )
            .await
            .expect("asked");
        let answer = asked.answer.expect("a result");
        assert_eq!(answer.kind.as_deref(), Some("draft"), "open: {open:?}");
        assert!(!answer.checked());
        // The plan was asked for the kind, and a response to fill was not on offer.
        let plan = stub
            .requests()
            .into_iter()
            .filter(|r| r.path == "/api/chat")
            .map(|r| String::from_utf8_lossy(&r.body).into_owned())
            .find(|body| body.contains("\"kind\""))
            .expect("the plan's request");
        assert!(plan.contains("\"draft\""));
        assert!(
            !plan.contains("\"fill\""),
            "fill is never the planner's to choose"
        );
    }
}

/// S204: an unchecked draft is written as a Word file into the outputs folder with no anchor, no citation
/// map and no source; the answer it came from says it was not checked.
#[test]
fn an_unchecked_draft_is_written_as_word_with_no_sources() {
    let t = TempDir::new("app-kind-write").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let store = app.open_project(&entry.id).expect("store");
    let mut draft = two_claims();
    draft.claims.clear();
    draft.question = "Write a covering letter".into();
    draft.kind = Some("draft".into());
    draft.written = Some(crate::Written {
        title: "Covering letter".into(),
        sections: vec![crate::WrittenSection {
            heading: String::new(),
            paragraphs: vec![
                "Dear Panel,".into(),
                "We enclose our response, due by [missing: the deadline].".into(),
            ],
            runs: Vec::new(),
        }],
        ..crate::Written::default()
    });
    crate::work::save_last_answer(&store, &draft).expect("saved");
    drop(store);
    assert!(!app.answer_checked(&entry, "ask-1").expect("read"));
    let made = app
        .create_document(&entry, "ask-1", None, "harness 0.1.0", None)
        .expect("written");
    assert_eq!(made.drafted.claims, 0);
    let bytes = std::fs::read(&made.path).expect("the file");
    assert_eq!(
        cc_office::read_anchors(&bytes),
        Err(cc_office::OfficeError::NoAnchorMap)
    );
    let text = cc_office::docx_text(&bytes).expect("text");
    assert!(
        text.contains("Covering letter")
            && text.contains("We enclose our response, due by [missing: the deadline]."),
        "{text}"
    );
    // S275: the document the app wrote is left out of the evidence, so no map reads it.
    let store = app.open_project(&entry.id).expect("store");
    let left = cc_ingest::left_out_documents(&store).expect("left out");
    assert!(
        left.iter()
            .any(|(_, path)| path.ends_with("outputs/Write a covering letter.docx")),
        "{left:?}"
    );
}

/// S186: what a result drew on comes from what the run was shown, never from the model's words: a file
/// the model names in its reply that the run never read is not listed.
#[tokio::test(flavor = "current_thread")]
async fn what_a_result_drew_on_is_what_the_run_was_shown() {
    let t = TempDir::new("app-drew-on").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    app.map(&entry, |_| {}).expect("mapped");
    stub.script_chat(ChatScript::answer(PLAN));
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_result","done":"Going by budget.xlsx, the opening is in May.","files":[],"caveats":[]}"#,
    ));
    let cancel = cc_host::Cancel::new();
    let (asked, _) = app
        .ask_in_chat_as(
            &entry,
            "When is the opening?",
            &routes,
            None,
            crate::Asking {
                kind: Some(TaskKind::Chat),
                open: None,
            },
            |_| {},
            &cancel,
        )
        .await
        .expect("asked");
    let answer = asked.answer.expect("a result");
    let documents: Vec<&str> = answer
        .drew_on
        .documents
        .iter()
        .map(|d| d.first.document.as_str())
        .collect();
    assert_eq!(documents, ["plan.md"], "{:?}", answer.drew_on);
    assert!(answer.drew_on.documents[0].first.snippet.contains("May"));
}

/// S220: a skill in the box is on in every project with no install, its name and description in every
/// run's catalogue and its body when the question uses it; it names the kind it starts.
#[test]
fn a_skill_in_the_box_is_on_in_every_project_and_names_its_kind() {
    let t = TempDir::new("app-box-skills").expect("temp");
    let boxed = t.path().join("box");
    std::fs::create_dir_all(boxed.join("answer-a-form")).expect("dir");
    std::fs::write(
        boxed.join("answer-a-form/SKILL.md"),
        "---\nname: answer-a-form\ndescription: Answers a form's questions in place.\nkind: fill\n---\nList the form's questions, then answer each.\n",
    )
    .expect("skill");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
    .with_box_skills(boxed);
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let (skills, unloaded) = app.box_skills();
    assert!(unloaded.is_empty(), "{unloaded:?}");
    assert_eq!(skills[0].fields.kind.as_deref(), Some("fill"));
    let (cards, left_out) = app
        .skill_cards(&entry.id, "What is in the plan?")
        .expect("cards");
    assert!(left_out.is_empty(), "{left_out:?}");
    assert_eq!(
        (
            cards[0].name.as_str(),
            cards[0].description.as_str(),
            cards[0].body.is_none()
        ),
        (
            "answer-a-form",
            "Answers a form's questions in place.",
            true
        )
    );
    let (used, _) = app
        .skill_cards(&entry.id, "/answer-a-form the response form.")
        .expect("cards");
    assert_eq!(
        used[0].body.as_deref(),
        Some("List the form's questions, then answer each.")
    );
}

/// S222: a draft written from the folder becomes a new Word document in the Working Folder, made the
/// Working Document, a number added where its name is taken; one that drew on nothing makes none.
#[test]
fn a_draft_from_the_folder_becomes_a_new_working_document() {
    let t = TempDir::new("app-draft-doc").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let store = app.open_project(&entry.id).expect("store");
    let mut draft = two_claims();
    draft.claims.clear();
    draft.kind = Some("draft".into());
    draft.written = Some(crate::Written {
        title: "Opening plan".into(),
        sections: vec![crate::WrittenSection {
            heading: "Summary".into(),
            paragraphs: vec!["The opening is in May.".into()],
            runs: Vec::new(),
        }],
        ..crate::Written::default()
    });
    let mut nothing = draft.clone();
    nothing.run = "ask-2".into();
    draft.drew_on.documents.push(crate::DrewOnDocument {
        passages: 1,
        first: draft_cite(),
    });
    crate::work::save_last_answer(&store, &draft).expect("saved");
    crate::work::save_last_answer(&store, &nothing).expect("saved");
    drop(store);

    let made = app
        .draft_as_working_document(&entry.id, "ask-1", None)
        .expect("written");
    let real = folder.canonicalize().expect("real");
    assert_eq!(made.document.path, real.join("Opening plan.docx"));
    assert_eq!(
        app.working_document(&entry.id)
            .expect("read")
            .map(|d| d.path),
        Some(real.join("Opening plan.docx"))
    );
    let text =
        cc_office::docx_text(&std::fs::read(&made.document.path).expect("file")).expect("text");
    assert!(text.contains("The opening is in May."), "{text}");
    let again = app
        .draft_as_working_document(&entry.id, "ask-1", None)
        .expect("written again");
    assert_eq!(again.document.path, real.join("Opening plan (2).docx"));

    let refused = app.draft_as_working_document(&entry.id, "ask-2", None);
    assert!(
        matches!(&refused, Err(AppError::Work(e)) if e.message == "The folder holds nothing the app could read, so no document was made."),
        "{refused:?}"
    );
}

fn draft_cite() -> crate::Citation {
    crate::Citation {
        number: 1,
        handle: String::new(),
        doc_id: "d".into(),
        document: "plan.md".into(),
        start: 0,
        end: 10,
        snippet: "The opening".into(),
        place: None,
    }
}

/// S189: a draft is written by the drafter where one passed the writing measure, while the plan stays the
/// planner's; with none, the planner and answerer's model writes it, and the result says so.
#[tokio::test(flavor = "current_thread")]
async fn a_drafts_writing_goes_to_the_drafter_or_says_the_planners_model_wrote_it() {
    let t = TempDir::new("app-drafter").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    assert!(
        routes.get(cc_models::Role::Drafter).is_none(),
        "the stub's probe could not measure writing"
    );
    stub.script_chat(ChatScript::answer(PLAN));
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_document","title":"Note","sections":[{"heading":"","paragraphs":["The opening is in May."]}],"missing":[],"caveats":[]}"#,
    ));
    let cancel = cc_host::Cancel::new();
    let frames = std::sync::Mutex::new(Vec::new());
    let (asked, _) = app
        .ask_in_chat_as(
            &entry,
            "Write a one-line note on the opening.",
            &routes,
            None,
            crate::Asking {
                kind: Some(TaskKind::Draft),
                open: None,
            },
            |f| frames.lock().expect("frames").push(f),
            &cancel,
        )
        .await
        .expect("asked");
    let answer = asked.answer.expect("a result");
    // Said on the drafter's step, right after it starts, and never among the result's caveats (S250).
    let frames = frames.lock().expect("frames");
    let at = frames
        .iter()
        .position(|f| {
            matches!(
                f,
                cc_core::Frame::StepStarted {
                    role: Some(cc_core::Role::Drafter),
                    ..
                }
            )
        })
        .expect("the drafter's step");
    assert!(
        matches!(&frames[at + 1], cc_core::Frame::Noted { words } if words == crate::work::NO_DRAFTER),
        "{:?}",
        frames.get(at + 1)
    );
    assert!(
        !answer.caveats.iter().any(|c| c == crate::work::NO_DRAFTER),
        "{:?}",
        answer.caveats
    );
    // An unchecked run has no check after it: it ends at once, and says nothing of one (S276).
    assert!(matches!(frames.last(), Some(cc_core::Frame::Ended { .. })));
    assert!(!frames.iter().any(
        |f| matches!(f, cc_core::Frame::Noted { words } if words == crate::work::CHECKING_FACTS)
    ));
    assert_eq!(
        answer.written.map(|w| w.sections[0].paragraphs.clone()),
        Some(vec!["The opening is in May.".to_string()]),
        "the planner's model wrote it"
    );
}

/// S220: a box skill that says what an item of its work is gives the project a checklist at its first use,
/// drawn from the project's documents by one call and kept; the next use draws none; with no item found,
/// the turn says so and there is no checklist.
#[tokio::test(flavor = "current_thread")]
async fn a_skills_first_use_gives_the_project_its_checklist() {
    let t = TempDir::new("app-checklist").expect("temp");
    let boxed = t.path().join("box");
    std::fs::create_dir_all(boxed.join("answer-a-form")).expect("dir");
    std::fs::write(
        boxed.join("answer-a-form/SKILL.md"),
        "---\nname: answer-a-form\ndescription: Answers a form's questions in place.\nkind: chat\nchecklist: Each question the form asks.\n---\nAnswer each question.\n",
    )
    .expect("skill");
    let (stub, app, entry, routes) = unmapped(&t).await;
    let app = app.with_box_skills(boxed);
    app.map(&entry, |_| {}).expect("mapped");
    let ask = async |q: &str| {
        app.ask_in_chat_as(
            &entry,
            q,
            &routes,
            None,
            crate::Asking::default(),
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked")
        .0
    };
    // None found first: no checklist, and the turn says so.
    stub.script_chat(ChatScript::answer(r#"{"items":[]}"#));
    stub.script_chat(ChatScript::answer(CHAT_PLAN));
    stub.script_chat(ChatScript::answer(REPLY));
    let first = ask("/answer-a-form the plan").await;
    let caveats = first.answer.expect("a result").caveats;
    assert!(
        caveats
            .iter()
            .any(|c| c.contains("documents hold no item it describes")),
        "{caveats:?}"
    );
    assert_eq!(app.checklist(&entry.id).expect("read"), None);
    // Then two.
    stub.script_chat(ChatScript::answer(
        r#"{"items":[{"title":"When is the opening?","weight":"20%"},{"title":"Who decides?","weight":null}]}"#,
    ));
    stub.script_chat(ChatScript::answer(CHAT_PLAN));
    stub.script_chat(ChatScript::answer(REPLY));
    let second = ask("/answer-a-form the plan").await;
    assert!(
        second.answer.expect("a result").caveats.iter().any(|c| c == "The answer-a-form checklist was made from the project's documents: 2 items, in the project pane."),
    );
    let list = app
        .checklist(&entry.id)
        .expect("read")
        .expect("a checklist");
    assert_eq!(list.skill, "answer-a-form");
    assert_eq!(list.progress(), "0 of 2");
    assert_eq!(list.items[0].weight.as_deref(), Some("20%"));
    // The next use draws none: the plan and the reply are all it asks.
    stub.script_chat(ChatScript::answer(CHAT_PLAN));
    stub.script_chat(ChatScript::answer(REPLY));
    let third = ask("/answer-a-form again").await;
    assert!(third.answer.is_some());
}

/// S250: what a run read is named as the person knows it: a passage by its document's path, each
/// document once; a document that has left the project said as such; a Wiki page by its path; and
/// never a key.
#[test]
fn what_a_run_read_is_named_by_document_and_never_by_key() {
    let paths: std::collections::BTreeMap<String, String> = [
        ("doc_a".to_string(), "01-exhibition-plan.md".to_string()),
        (
            "doc_b".to_string(),
            "Minutes/09-steering-group.docx".to_string(),
        ),
    ]
    .into();
    let keys: Vec<String> = [
        "span:doc_a:0:40",
        "span:doc_b:10:90",
        "span:doc_a:195:297",
        "span:doc_gone:5:9",
        "index.md",
        "n_12|caused|n_40",
    ]
    .iter()
    .map(|k| (*k).to_string())
    .collect();
    let named = crate::work::names_of(&paths, &keys);
    assert_eq!(
        named,
        [
            "01-exhibition-plan.md",
            "Minutes/09-steering-group.docx",
            crate::DOCUMENT_GONE,
            "the Wiki page index.md",
            "1 passage of the map",
        ]
    );
    assert!(
        named
            .iter()
            .all(|n| !n.contains("span:") && !n.contains("doc_"))
    );
    assert!(crate::work::names_of(&paths, &[]).is_empty());
}

/// S253: a question that starts a skill is read as the skill and what was asked of it; the app knows
/// whether that skill can still be used in the project; and the skill a project was made to start is
/// kept until a question is asked or the person takes it off.
#[test]
fn a_started_skill_is_read_from_its_question_and_kept_for_the_project_until_asked() {
    use crate::addons::skill_asked;
    assert_eq!(
        skill_asked("/review-a-document"),
        Some(("review-a-document", ""))
    );
    assert_eq!(
        skill_asked("  /write-from-a-folder  a one-page summary "),
        Some(("write-from-a-folder", "a one-page summary"))
    );
    // Not a skill's name: a path, a capital, nothing after the stroke, or no stroke at all.
    assert_eq!(skill_asked("/tmp/notes.txt holds the list"), None);
    assert_eq!(skill_asked("/Review the minutes"), None);
    assert_eq!(skill_asked("/ what is this"), None);
    assert_eq!(skill_asked("What led to the delay?"), None);

    let t = TempDir::new("app-started-skill").expect("temp");
    let boxed = t.path().join("box");
    std::fs::create_dir_all(boxed.join("review-a-document")).expect("dir");
    std::fs::write(
        boxed.join("review-a-document/SKILL.md"),
        "---\nname: review-a-document\ndescription: Reviews the open document.\nkind: edit\n---\nRead the document and suggest changes.\n",
    )
    .expect("skill");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
    .with_box_skills(boxed);
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    assert!(app.skill_installed(&entry.id, "review-a-document"));
    assert!(!app.skill_installed(&entry.id, "old-skill"));

    // Made to start it: kept, however often it is read, until it is cleared.
    assert_eq!(app.started_with(&entry.id).expect("read"), None);
    app.set_started_with(&entry.id, Some("review-a-document"))
        .expect("kept");
    assert_eq!(
        app.started_with(&entry.id).expect("read").as_deref(),
        Some("review-a-document")
    );
    assert_eq!(
        app.started_with(&entry.id).expect("read").as_deref(),
        Some("review-a-document")
    );
    // Another project is not started with it.
    assert_eq!(app.started_with("another").expect("read"), None);
    app.set_started_with(&entry.id, None).expect("cleared");
    assert_eq!(app.started_with(&entry.id).expect("read"), None);
}

/// S264: what a writer marked up is read before anything shows or writes it. No asterisk, hash or list
/// mark is left in the words; bold and italic are kept as runs beside them; a markdown heading among the
/// paragraphs is a section's heading; and a gap's mark is kept as it was written.
#[test]
fn a_drafts_markup_is_read_into_headings_and_runs_and_no_mark_is_left() {
    let claim = |text: &str| cc_core::Claim {
        text: text.into(),
        cites: Vec::new(),
    };
    let delivery = cc_core::Delivery::Document {
        title: "# What happens next".into(),
        sections: vec![cc_core::DraftSection {
            heading: "**What happens next**".into(),
            claims: vec![
                claim("The four problems each carry a follow-on step."),
                claim(
                    "**Display cases (Brackwater Cases Ltd).** Delivery is now *27 March*. [missing: a confirmation]",
                ),
                claim("## Still open\n- no re-inspection date\n- the conservator's name"),
            ],
        }],
        caveats: Vec::new(),
        changes: Vec::new(),
    };
    let w = crate::Written::of(&delivery, false).expect("an unchecked delivery");
    assert_eq!(w.title, "What happens next");
    assert_eq!(w.sections.len(), 2);
    let first = &w.sections[0];
    assert_eq!(first.heading, "What happens next");
    assert_eq!(
        first.paragraphs,
        vec![
            "The four problems each carry a follow-on step.",
            "Display cases (Brackwater Cases Ltd). Delivery is now 27 March. [missing: a confirmation]",
        ]
    );
    // One entry a paragraph once any has formatting: the plain one as a single plain run.
    assert_eq!(first.runs.len(), 2);
    assert!(first.runs[0].iter().all(|r| !r.bold && !r.italic));
    let looks: Vec<(&str, bool, bool)> = first.runs[1]
        .iter()
        .map(|r| (r.text.as_str(), r.bold, r.italic))
        .collect();
    assert_eq!(
        looks,
        vec![
            ("Display cases (Brackwater Cases Ltd).", true, false),
            (" Delivery is now ", false, false),
            ("27 March", false, true),
            (". [missing: a confirmation]", false, false),
        ]
    );
    let second = &w.sections[1];
    assert_eq!(second.heading, "Still open");
    assert_eq!(
        second.paragraphs,
        vec![
            "\u{2022} no re-inspection date",
            "\u{2022} the conservator's name"
        ]
    );
    // A section with nothing formatted keeps no runs, so what is kept of it is as it always was.
    assert!(second.runs.is_empty());
    let all = format!("{w:?}");
    assert!(
        !all.contains("**") && !all.contains("## ") && !all.contains("\"- "),
        "{all}"
    );
}

/// S264: written as a new document, bold and italic are Word's own, and the title is written once: a
/// first heading that only says the title again is left out.
#[test]
fn a_draft_written_as_a_document_has_words_formatting_and_its_title_once() {
    let mut answer = two_claims();
    answer.claims.clear();
    answer.kind = Some("draft".into());
    let delivery = cc_core::Delivery::Document {
        title: "Why the opening was postponed".into(),
        sections: vec![cc_core::DraftSection {
            heading: "Why the opening  was postponed".into(),
            claims: vec![cc_core::Claim {
                text: "**Storm damage.** Water came in on *9 February*.".into(),
                cites: Vec::new(),
            }],
        }],
        caveats: Vec::new(),
        changes: Vec::new(),
    };
    answer.written = crate::Written::of(&delivery, false);
    let (draft, moved) = crate::work::answer_draft(&answer, "harness 0.1.0");
    assert_eq!(moved, 0);
    assert_eq!(draft.title, "Why the opening was postponed");
    assert_eq!(draft.sections[0].heading, "");
    assert_eq!(
        draft.sections[0].paragraphs[0].spans,
        vec![
            cc_office::Span::Styled {
                text: "Storm damage.".into(),
                bold: true,
                italic: false
            },
            cc_office::Span::Plain(" Water came in on ".into()),
            cc_office::Span::Styled {
                text: "9 February".into(),
                bold: false,
                italic: true
            },
            cc_office::Span::Plain(".".into()),
        ]
    );
    let bytes = cc_office::write_docx(&draft, None).expect("writes");
    let text = cc_office::docx_text(&bytes).expect("reads back");
    assert!(
        text.contains("Storm damage. Water came in on 9 February."),
        "{text}"
    );
    assert!(!text.contains('*'), "{text}");
    assert_eq!(
        text.matches("Why the opening was postponed").count(),
        1,
        "{text}"
    );
}

/// S209: where the file tools are kept for the kinds that change files, as the window runs the app,
/// an edit is shown them and no other kind is; a task whose kind is open is shown them while it plans,
/// and after that only if it turned out an edit. Found in the window on 30 November 2026: asked a
/// question, a run offered the tools tried to make a notes file and did not answer; asked for a draft,
/// one asked to write it over a source document.
#[tokio::test(flavor = "current_thread")]
async fn the_file_tools_kept_for_the_kinds_that_change_files_are_shown_to_no_other_kind() {
    let t = TempDir::new("app-kind-files").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    let app = app.with_file_tools_for_file_kinds();
    app.map(&entry, |_| {}).expect("mapped");
    let routes = routes.uncached();
    let cancel = cc_host::Cancel::new();
    const ANSWER_PLAN: &str =
        r#"{"approach":"Read the plan.","look_for":[],"tools":[],"parts":[],"kind":"answer"}"#;
    const EDIT_PLAN: &str =
        r#"{"approach":"Change the plan.","look_for":[],"tools":[],"parts":[],"kind":"edit"}"#;
    const ANSWER: &str =
        r#"{"step":"final_answer","claims":[],"caveats":["The files do not say."]}"#;
    // What each chat request of one task put before the model.
    let asked = async |kind: Option<TaskKind>, replies: [&str; 2]| -> Vec<String> {
        for reply in replies {
            stub.script_chat(ChatScript::answer(reply));
        }
        let before = stub.requests().len();
        let _ = app
            .ask_in_chat_as(
                &entry,
                "When is the opening?",
                &routes,
                None,
                crate::Asking { kind, open: None },
                |_| {},
                &cancel,
            )
            .await;
        stub.requests()[before..]
            .iter()
            .filter(|r| r.path == "/api/chat")
            .map(|r| String::from_utf8_lossy(&r.body).into_owned())
            .collect()
    };
    // A prompt lists each tool it offers on a line of its own, by name.
    let shown = |bodies: &[String]| {
        bodies
            .iter()
            .filter(|b| b.contains("- write_file: ") || b.contains("- read_file: "))
            .count()
    };

    // An edit is offered them.
    let edit = asked(Some(TaskKind::Edit), [PLAN, REPLY]).await;
    assert!(shown(&edit) > 0, "an edit is shown the file tools");
    // No other kind the person chooses is: not an answer, a draft or a chat.
    for (kind, replies) in [
        (TaskKind::Answer, [PLAN, ANSWER]),
        (TaskKind::Draft, [PLAN, REPLY]),
        (TaskKind::Chat, [PLAN, REPLY]),
    ] {
        let bodies = asked(Some(kind), replies).await;
        assert!(!bodies.is_empty(), "{kind:?}");
        assert_eq!(shown(&bodies), 0, "{kind:?} is never shown the file tools");
    }
    // Left open: shown while it plans; once it works as an answer or a chat, not shown; as an edit, shown.
    for (plan, reply, after) in [
        (ANSWER_PLAN, ANSWER, false),
        (CHAT_PLAN, REPLY, false),
        (EDIT_PLAN, REPLY, true),
    ] {
        let bodies = asked(None, [plan, reply]).await;
        assert!(bodies.len() >= 2, "{}", bodies.len());
        assert!(shown(&bodies[..1]) > 0, "shown while its kind is open");
        assert_eq!(shown(&bodies[1..]) > 0, after, "after {plan}");
    }
}

/// S345: a task whose change goes in through the editor is offered no file tools: an edit or a
/// transformation asked with something selected in the open document, and a draft with a Word document
/// open. A task that names another file of the folder is offered them as before, and one whose kind is
/// open loses them once it is taken as one of those kinds. The product owner's ruling of 1 December 2026.
#[tokio::test(flavor = "current_thread")]
async fn a_task_whose_change_goes_in_through_the_editor_is_offered_no_file_tools() {
    let t = TempDir::new("app-kind-editor").expect("temp");
    let (stub, app, entry, routes) = unmapped(&t).await;
    let app = app.with_file_tools();
    app.map(&entry, |_| {}).expect("mapped");
    let routes = routes.uncached();
    let cancel = cc_host::Cancel::new();
    const ANSWER_PLAN: &str =
        r#"{"approach":"Read the plan.","look_for":[],"tools":[],"parts":[],"kind":"answer"}"#;
    const EDIT_PLAN: &str =
        r#"{"approach":"Rewrite it.","look_for":[],"tools":[],"parts":[],"kind":"edit"}"#;
    const ANSWER: &str =
        r#"{"step":"final_answer","claims":[],"caveats":["The files do not say."]}"#;
    let open = |file: &str, selection: &str| {
        crate::open::OpenFile {
            file: file.into(),
            selection: selection.into(),
            text: "Thank you all for your patience.".into(),
            ..crate::open::OpenFile::default()
        }
        .words()
    };
    // What each chat request of one task put before the model.
    let asked =
        async |kind: Option<TaskKind>, task: &str, open: &str, replies: [&str; 2]| -> Vec<String> {
            for reply in replies {
                stub.script_chat(ChatScript::answer(reply));
            }
            let before = stub.requests().len();
            let _ = app
                .ask_in_chat_as(
                    &entry,
                    task,
                    &routes,
                    None,
                    crate::Asking {
                        kind,
                        open: Some(open),
                    },
                    |_| {},
                    &cancel,
                )
                .await;
            stub.requests()[before..]
                .iter()
                .filter(|r| r.path == "/api/chat")
                .map(|r| String::from_utf8_lossy(&r.body).into_owned())
                .collect()
        };
    let shown = |bodies: &[String]| {
        bodies
            .iter()
            .filter(|b| b.contains("- write_file: ") || b.contains("- read_file: "))
            .count()
    };
    let word = open("Note.docx", "Thank you all");
    let word_unselected = open("Note.docx", "");
    let text = open("notes.md", "");

    // An edit or a transformation of what is selected, and a draft with a Word document open: none.
    for (kind, open) in [
        (TaskKind::Edit, &word),
        (TaskKind::Transform, &word),
        (TaskKind::Draft, &word_unselected),
    ] {
        let bodies = asked(Some(kind), "Make this warmer.", open, [PLAN, REPLY]).await;
        assert!(!bodies.is_empty(), "{kind:?}");
        assert_eq!(shown(&bodies), 0, "{kind:?} goes in through the editor");
    }
    // An edit with nothing selected, and a draft beside a file that is not a Word document: offered.
    for (kind, open) in [(TaskKind::Edit, &word_unselected), (TaskKind::Draft, &text)] {
        let bodies = asked(Some(kind), "Tidy the notes.", open, [PLAN, REPLY]).await;
        assert!(shown(&bodies) > 0, "{kind:?} is offered them as before");
    }
    // A task that names another file of the folder is about that file, whatever is selected.
    let named = asked(
        Some(TaskKind::Edit),
        "Add a line to plan.md saying the opening is in May.",
        &word,
        [PLAN, REPLY],
    )
    .await;
    assert!(shown(&named) > 0, "a task naming another file keeps them");
    // Left open with something selected: shown while it plans; taken as an edit, no more; as an answer,
    // still, as any answer is.
    for (plan, reply, after) in [(EDIT_PLAN, REPLY, false), (ANSWER_PLAN, ANSWER, true)] {
        let bodies = asked(None, "Make this warmer.", &word, [plan, reply]).await;
        assert!(bodies.len() >= 2, "{}", bodies.len());
        assert!(shown(&bodies[..1]) > 0, "shown while its kind is open");
        assert_eq!(shown(&bodies[1..]) > 0, after, "after {plan}");
    }
}
