//! Story S029: the work graph the host writes as it performs a run's effects, the documents the app
//! writes, "why did you change this file?", and the work graph kept in its own project (the Backlog's E05).

use super::*;
use crate::work_graph::{Recorder, file_key, hash_of};
use cc_core::{
    Decision, Failure, HandleBook, HandleKind, Material, Meter, ModelReply, Question, RouteMode,
    RunInput, StepRecord, TaskKind, ToolClass, ToolOffer,
};
use cc_graph::{WorkGraph, WorkKind, WorkLink, WorkTarget};
use cc_host::{AskRequest, Asked, Host, ModelCall, Performer, TokenSink};
use cc_store::ProjectStore;
use cc_tools::{ToolCall, ToolResult};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// A run's performer with a scripted model, System One choosing "answer", a person who says yes, and a
/// fake changing tool that writes the note its arguments name into the Working Folder. It writes the
/// work graph through the same [`Recorder`] the app's performer does.
struct Scripted {
    store: Mutex<ProjectStore>,
    folder: PathBuf,
    run: String,
    replies: Mutex<Vec<String>>,
    approvals: std::sync::Arc<Mutex<cc_approvals::Approvals>>,
    work: Recorder,
}

impl Scripted {
    fn store(&self) -> std::sync::MutexGuard<'_, ProjectStore> {
        self.store.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Performer for Scripted {
    async fn model(
        &self,
        call: ModelCall,
        _tokens: TokenSink<'_>,
    ) -> std::result::Result<ModelReply, Failure> {
        let text = self
            .replies
            .lock()
            .ok()
            .and_then(|mut r| r.pop())
            .unwrap_or_default();
        let meter = Meter {
            calls: 1,
            tokens: 120,
            millis: 5,
            ..Meter::default()
        };
        self.work
            .model(&self.store(), call.role, "stub-model", "stub-host", meter);
        Ok(ModelReply {
            text,
            meter,
            moved: None,
        })
    }

    async fn tool(
        &self,
        call: ToolCall,
        _book: &HandleBook,
        approval: Option<&cc_approvals::Approval>,
    ) -> std::result::Result<ToolResult, Failure> {
        let store = self.store();
        let before = Recorder::before(&store, &call);
        let path = self
            .folder
            .join(call.args["path"].as_str().expect("a path"));
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        std::fs::write(&path, call.args["text"].as_str().expect("text")).expect("written");
        let result = Ok(ToolResult {
            text: "Written.".into(),
            shown: Vec::new(),
            meter: Meter::default(),
        });
        self.work
            .acted(&store, &self.run, &call, before, &result, approval);
        result
    }

    async fn ask(&self, request: AskRequest) -> Asked {
        let yes = self
            .approvals
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .grant(
                &self.run,
                &request.call,
                crate::now_millis() + cc_approvals::LIFETIME_MILLIS,
            );
        let answer = Asked::Allowed(yes);
        self.work.asked(&self.store(), &self.run, &request, &answer);
        answer
    }

    async fn decide(&self, _state: &str, question: &Question) -> Decision {
        let Question::Choice { criteria, .. } = question;
        let p: BTreeMap<String, f64> = criteria
            .keys()
            .map(|k| (k.clone(), if k == "answer" { 0.9 } else { 0.02 }))
            .collect();
        Decision::choice("answer", &p, 0.9)
    }

    fn record(&self, step: &StepRecord, book: &HandleBook) -> std::result::Result<(), Failure> {
        if let Some(f) = self.work.take_failure() {
            return Err(f);
        }
        self.work
            .step(&self.store(), &self.run, step, book)
            .map_err(|e| Failure::from(e.entry()))
    }
}

const PLAN: &str = r#"{"approach":"Note the new date, then answer.","look_for":["the opening date"],"tools":["write_note"],"parts":[]}"#;
const WRITE: &str = r#"{"step":"call_tools","calls":[{"name":"write_note","args":{"path":"notes/today.md","text":"The opening moved to May."},"why":"keep the new date in today's note"}]}"#;
const FINAL: &str = r#"{"step":"final_answer","claims":[{"text":"The opening moved to May.","cites":["ev_1"]}],"caveats":[]}"#;

fn input() -> RunInput {
    let mut i = RunInput::new(TaskKind::Answer, "When does the exhibition open?");
    i.route = RouteMode::Shadow;
    i.material = vec![Material {
        kind: HandleKind::Evidence,
        key: "span:doc:0:25".into(),
        text: "The opening moved to May.".into(),
    }];
    i.tools = vec![ToolOffer {
        name: "write_note".into(),
        description: "Writes a note into the Working Folder.".into(),
        schema: serde_json::json!({
            "type": "object",
            "properties": { "path": { "type": "string" }, "text": { "type": "string" } },
            "required": ["path", "text"],
            "additionalProperties": false
        }),
        class: ToolClass::B,
    }];
    // It changes something, so the writer calls it after the lookups (S238).
    i.acts = vec!["write_note".into()];
    i
}

fn app_with_folder(t: &TempDir) -> (App, ProjectEntry, PathBuf) {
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
    let folder = folder.canonicalize().expect("real");
    (app, entry, folder)
}

/// Runs the scripted run as `ask-1` and ends its work graph with its outcome.
async fn scripted_run(app: &App, entry: &ProjectEntry, folder: &Path) -> cc_core::Outcome {
    scripted_as(app, entry, folder, "ask-1", input(), FINAL).await
}

/// Runs the scripted run as `run` on `input` and ends its work graph with its outcome.
async fn scripted_as(
    app: &App,
    entry: &ProjectEntry,
    folder: &Path,
    run: &str,
    input: RunInput,
    last: &str,
) -> cc_core::Outcome {
    let mut replies = vec![PLAN.to_string(), WRITE.to_string(), last.to_string()];
    replies.reverse();
    let p = Scripted {
        store: Mutex::new(app.open_project(&entry.id).expect("store")),
        folder: folder.to_path_buf(),
        run: run.into(),
        replies: Mutex::new(replies),
        approvals: app.approvals(),
        work: Recorder::default(),
    };
    let outcome = Host::new()
        .run(input, &p, |_| {}, &cc_host::Cancel::new())
        .await;
    p.work
        .outcome(&p.store(), run, TaskKind::Answer, &outcome)
        .expect("the outcome kept");
    outcome
}

/// S029: as the host performs a scripted run, it writes step, action, approval, decision and outcome
/// nodes, and `LED_TO`, `USED`, `CHANGED`, `APPROVED_BY` and `DECIDED_BY` edges, each with its reason or
/// "no reason given"; a step carries its operation, role, model, host and meter, and the action its
/// hashes before and after.
#[tokio::test(flavor = "current_thread")]
async fn a_scripted_run_writes_every_kind_of_node_and_edge_with_its_reason() {
    let t = TempDir::new("app-work-run").expect("temp");
    let (app, entry, folder) = app_with_folder(&t);
    let outcome = scripted_run(&app, &entry, &folder).await;
    assert!(
        matches!(outcome, cc_core::Outcome::Delivered { ref verification, .. } if verification.verified),
        "{outcome:?}"
    );
    let store = app.open_project(&entry.id).expect("store");
    let w = WorkGraph::new(&store).expect("work graph");
    let nodes = w.of_run("ask-1").expect("nodes");
    let kinds: BTreeSet<WorkKind> = nodes.iter().map(|n| n.kind).collect();
    assert_eq!(kinds, WorkKind::ALL.into_iter().collect());
    let mut links = BTreeSet::new();
    let mut used = Vec::new();
    for n in &nodes {
        for e in w.edges_from(n.id).expect("edges") {
            assert!(!e.reason.as_str().trim().is_empty());
            links.insert(e.link);
            if e.link == WorkLink::Used {
                used.push(e.to);
            }
        }
    }
    assert_eq!(links, WorkLink::ALL.into_iter().collect());
    assert!(used.contains(&WorkTarget::Evidence("span:doc:0:25".into())));

    let plan = nodes
        .iter()
        .find(|n| n.kind == WorkKind::Step && n.props["operation"] == "plan")
        .expect("the plan step");
    assert_eq!(plan.props["role"], "planner");
    assert_eq!(plan.props["model"], "stub-model");
    assert_eq!(plan.props["host"], "stub-host");
    assert_eq!(plan.props["meter"]["calls"], 1);
    assert_eq!(plan.props["meter"]["tokens"], 120);
    // The run's first step carries the hash of the harness tree it ran on, and no other step (S030).
    let steps: Vec<_> = nodes.iter().filter(|n| n.kind == WorkKind::Step).collect();
    assert_eq!(steps[0].props["harness"], cc_core::PINNED_HASH);
    assert!(steps[1..].iter().all(|s| s.props.get("harness").is_none()));
    // And the orientation it had, here none and why (S054).
    assert_eq!(steps[0].props["oriented"]["had"], "none");
    assert_eq!(steps[0].props["oriented"]["why"], cc_core::NO_ORIENTATION);
    assert!(steps[1..].iter().all(|s| s.props.get("oriented").is_none()));
    let decision = nodes
        .iter()
        .find(|n| n.kind == WorkKind::Decision)
        .expect("the decision");
    assert!(
        decision
            .words
            .starts_with("System One chose answer with confidence 0.900"),
        "{}",
        decision.words
    );
    // Routing only records what it would have picked here, and the decision says so (S098).
    assert_eq!(decision.props["routed"], false);
    let action = nodes
        .iter()
        .find(|n| n.kind == WorkKind::Action)
        .expect("the action");
    let note = folder.join("notes").join("today.md");
    assert_eq!(action.props["before"], serde_json::Value::Null);
    assert_eq!(action.props["after"].as_str(), hash_of(&note).as_deref());
    assert_eq!(
        action.props["path"].as_str(),
        Some(file_key(&note).as_str())
    );
    assert_eq!(action.reason.as_str(), "keep the new date in today's note");
    let outcome = nodes
        .iter()
        .find(|n| n.kind == WorkKind::Outcome)
        .expect("the outcome");
    assert_eq!(outcome.props["verified"], true);
    assert_eq!(outcome.reason.as_str(), "the run ended: delivered");
}

/// S029: "why did you change this file?" walks the work graph back from the change, through the
/// person's yes and the steps that led to it, to the plan and System One's decision, citing each node;
/// a path inside the project's folder is found as given. A Word document the app wrote from the run's
/// answer is answered the same way, from the run's outcome.
#[tokio::test(flavor = "current_thread")]
async fn why_a_file_changed_is_answered_from_the_record() {
    let t = TempDir::new("app-work-why").expect("temp");
    let (app, entry, folder) = app_with_folder(&t);
    scripted_run(&app, &entry, &folder).await;

    let note = folder.join("notes").join("today.md");
    let why = app.why_changed(&entry, &note).expect("why");
    assert_eq!(why.changes.len(), 1);
    let c = &why.changes[0];
    assert!(
        c.action.words.starts_with("Ran write_note("),
        "{}",
        c.action.words
    );
    assert_eq!(c.reason.as_str(), "keep the new date in today's note");
    assert_eq!(c.approvals.len(), 1);
    assert!(
        c.approvals[0]
            .words
            .starts_with("The person allowed write_note("),
        "{}",
        c.approvals[0].words
    );
    assert_eq!(c.approvals[0].props["class"], "b");
    assert_eq!(c.approvals[0].props["by"], "the person");
    assert_eq!(
        c.steps[0].reason.as_str(),
        "keep the new date in today's note"
    );
    let operations: Vec<&str> = c
        .steps
        .iter()
        .filter_map(|s| s.props["operation"].as_str())
        .collect();
    assert_eq!(
        operations.last(),
        Some(&"route"),
        "back to the run's first step"
    );
    assert!(operations.contains(&"plan"), "{operations:?}");
    assert_eq!(c.decisions.len(), 1);
    assert!(c.decisions[0].words.starts_with("System One chose answer"));
    assert_eq!(why.cites().len(), 2 + c.steps.len() + 1);
    // Named relative to the project's folder, it is found under it.
    let relative = app
        .why_changed(&entry, Path::new("notes/today.md"))
        .expect("why");
    assert_eq!(relative.changes.len(), 1);
    assert!(
        app.why_changed(&entry, &folder.join("never.md"))
            .expect("why")
            .changes
            .is_empty()
    );

    // The answer written as Word: led to by the run's outcome, under the person's yes.
    let store = app.open_project(&entry.id).expect("store");
    crate::work::save_last_answer(&store, &two_claims()).expect("saved");
    drop(store);
    let asked = "Write this answer as a Word document in Demo's outputs folder?";
    let made = app
        .create_document(&entry, "ask-1", None, "harness 0.1.0", Some(asked))
        .expect("written");
    let why = app.why_changed(&entry, &made.path).expect("why");
    assert_eq!(why.changes.len(), 1);
    let c = &why.changes[0];
    assert_eq!(
        c.action.words,
        "Wrote the answer to \"What are A and B?\" as a Word document"
    );
    assert_eq!(
        c.action.props["after"].as_str(),
        hash_of(&made.path).as_deref()
    );
    assert_eq!(c.approvals[0].words, format!("The person allowed: {asked}"));
    assert_eq!(c.steps[0].kind, WorkKind::Outcome);
    assert!(c.steps.iter().any(|s| s.props["operation"] == "plan"));
}

/// S029: a tracked change the app writes (S087) is kept in the work graph of the project whose folder
/// holds the file, with its hashes before and after. Made by the builder's own command, nothing was asked,
/// so it is kept with no approval; under the person's yes it is kept with exactly the words they were
/// shown, class (b) beside the original, (c) into it. A file in no project's folder is kept in none.
#[test]
fn a_tracked_change_is_kept_in_the_project_that_holds_the_file() {
    let t = TempDir::new("app-work-revise").expect("temp");
    let (app, entry, folder) = app_with_folder(&t);
    let original = folder.join("contract.docx");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/docx/editor-spike/structured-marked.docx"),
        &original,
    )
    .expect("copy");
    let target = cc_office::ParagraphTarget::Index(1);
    let beside = app
        .update_document(
            &original,
            &target,
            crate::DocumentChange::Text("The supplier delivers in May."),
            &"The plan moved the date.".into(),
            crate::UpdateInto::NewVersion,
            None,
        )
        .expect("updated");
    assert_eq!(beside.kept_in, ["Demo"]);
    assert!(beside.not_kept.is_empty());
    let why = app.why_changed(&entry, &beside.path).expect("why");
    let c = &why.changes[0];
    assert_eq!(
        c.action.words,
        "Replaced paragraph 2 of contract.docx as a tracked change"
    );
    assert_eq!(c.reason.as_str(), "The plan moved the date.");
    assert!(
        c.approvals.is_empty(),
        "nobody was asked: {:?}",
        c.approvals
    );
    assert_eq!(c.action.props["before"], serde_json::Value::Null);
    {
        let store = app.open_project(&entry.id).expect("store");
        let graph = WorkGraph::new(&store).expect("work graph");
        assert!(
            graph
                .of_run(&c.action.run)
                .expect("nodes")
                .iter()
                .all(|n| n.kind != WorkKind::Approval),
            "no approval is invented for a change nobody was asked about"
        );
    }

    let shown = "Replace paragraph 2 of contract.docx as a tracked change, written beside it?";
    let asked = app
        .update_document(
            &original,
            &target,
            crate::DocumentChange::Text("The supplier delivers in June."),
            &"The plan moved it again.".into(),
            crate::UpdateInto::NewVersion,
            Some(shown),
        )
        .expect("updated");
    let c = &app.why_changed(&entry, &asked.path).expect("why").changes[0];
    assert_eq!(c.approvals.len(), 1);
    assert_eq!(c.approvals[0].words, format!("The person allowed: {shown}"));
    assert_eq!(c.approvals[0].props["allowed"], shown);
    assert_eq!(c.approvals[0].props["class"], "b");

    let before = hash_of(&original);
    let shown = "Replace paragraph 2 of contract.docx in the file itself?";
    let into = app
        .update_document(
            &original,
            &target,
            crate::DocumentChange::Text("Into it."),
            &"".into(),
            crate::UpdateInto::Original,
            Some(shown),
        )
        .expect("into");
    let c = &app.why_changed(&entry, &into.path).expect("why").changes[0];
    assert_eq!(c.reason.as_str(), cc_graph::NO_REASON);
    assert_eq!(c.approvals[0].props["class"], "c");
    assert_eq!(c.approvals[0].props["allowed"], shown);
    assert_eq!(c.action.props["before"].as_str(), before.as_deref());
    assert_ne!(c.action.props["before"], c.action.props["after"]);

    // A formatting change is kept the same way, in its own words.
    let formatted = app
        .update_document(
            &original,
            &cc_office::ParagraphTarget::Index(2),
            crate::DocumentChange::Format(&cc_office::Formatting {
                bold: Some(true),
                ..cc_office::Formatting::default()
            }),
            &"The brief asks for it in bold.".into(),
            crate::UpdateInto::NewVersion,
            None,
        )
        .expect("formatted");
    assert_eq!(formatted.kept_in, ["Demo"]);
    let c = &app
        .why_changed(&entry, &formatted.path)
        .expect("why")
        .changes[0];
    assert_eq!(
        c.action.words,
        "Changed the formatting of paragraph 3 of contract.docx as a tracked change"
    );
    assert_eq!(c.reason.as_str(), "The brief asks for it in bold.");

    let elsewhere = t.path().join("elsewhere.docx");
    std::fs::copy(&original, &elsewhere).expect("copy");
    let outside = app
        .update_document(
            &elsewhere,
            &target,
            crate::DocumentChange::Text("Out."),
            &"".into(),
            crate::UpdateInto::NewVersion,
            None,
        )
        .expect("outside");
    assert!(outside.kept_in.is_empty());
}

/// S088: a deck is updated as `<name> (agent).pptx` beside the original, which is left as it was, and
/// into the original only as the person said; the change is kept in the work graph of the project whose
/// folder holds it, under their yes (class b beside it, c into it). A change that is refused, and an
/// update that asks for nothing, write no file.
#[test]
fn a_deck_is_updated_beside_the_original_and_the_change_is_kept() {
    let t = TempDir::new("app-work-deck").expect("temp");
    let (app, entry, folder) = app_with_folder(&t);
    let original = folder.join("plan.pptx");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pptx/deck.pptx"),
        &original,
    )
    .expect("copy");
    let before = std::fs::read(&original).expect("bytes");
    let change = |slide: usize, text: &str, why: &str| cc_office::DeckUpdate {
        add: Vec::new(),
        replace: vec![cc_office::ShapeChange {
            slide,
            shape: cc_office::ShapeTarget::Body,
            paragraphs: vec![cc_office::Paragraph::plain(text)],
            because: why.into(),
        }],
    };
    let shown = "Replace the body of slide 1 of plan.pptx, written beside it?";
    let beside = app
        .update_deck(
            &original,
            &change(1, "Three days on site.", "The plan added a day."),
            crate::UpdateInto::NewVersion,
            Some(shown),
        )
        .expect("updated");
    assert_eq!(beside.path, folder.join("plan (agent).pptx"));
    assert_eq!((&beside.added, &beside.changed), (&Vec::new(), &vec![1]));
    assert_eq!(beside.kept_in, ["Demo"]);
    assert_eq!(
        std::fs::read(&original).expect("bytes"),
        before,
        "the original is untouched"
    );
    let slides = cc_office::deck_text(&std::fs::read(&beside.path).expect("bytes")).expect("deck");
    assert!(slides[0].text.contains("Three days on site."));
    assert!(slides[0].text.contains(
        "replaced the text of the body. Before: \"Two days on site, then a written report. \
         Travel & hotel are booked by the team.\" Why: The plan added a day."
    ));
    let c = &app.why_changed(&entry, &beside.path).expect("why").changes[0];
    assert_eq!(
        c.action.words,
        "Updated the deck plan.pptx: replaced text on slide 1"
    );
    assert_eq!(c.reason.as_str(), "The plan added a day.");
    assert_eq!(c.approvals[0].props["class"], "b");
    assert_eq!(c.approvals[0].props["allowed"], shown);
    assert_eq!(c.action.props["before"], serde_json::Value::Null);

    // What cannot be done writes nothing: a slide the deck does not have, a slide added to a deck with
    // no layout, and an update that asks for nothing.
    let refused = app
        .update_deck(
            &original,
            &change(7, "Nowhere.", ""),
            crate::UpdateInto::NewVersion,
            None,
        )
        .expect_err("no such slide");
    assert_eq!(refused.entry().problem, "office/slide-not-found");
    let nothing = app
        .update_deck(
            &original,
            &cc_office::DeckUpdate::default(),
            crate::UpdateInto::NewVersion,
            None,
        )
        .expect_err("nothing asked");
    assert_eq!(nothing.entry().problem, "app/no-deck-change");
    assert!(!folder.join("plan (agent 2).pptx").exists());
    assert_eq!(std::fs::read(&original).expect("bytes"), before);

    let hash = hash_of(&original);
    let into = app
        .update_deck(
            &original,
            &change(1, "Into it.", ""),
            crate::UpdateInto::Original,
            Some("Replace the body of slide 1 of plan.pptx in the file itself?"),
        )
        .expect("into");
    assert_eq!(into.path, original);
    let c = &app.why_changed(&entry, &into.path).expect("why").changes[0];
    assert_eq!(c.reason.as_str(), cc_graph::NO_REASON);
    assert_eq!(c.approvals[0].props["class"], "c");
    assert_eq!(c.action.props["before"].as_str(), hash.as_deref());
    assert_ne!(c.action.props["before"], c.action.props["after"]);
}

/// S029: the app's own performer, not a stand-in, keeps an asking tool's work: its ask, answered by
/// nobody, as an unattended approval; no action when the approval check refuses the call; and, run on the
/// person's yes, an action led to by the step that asked for it, with the file it names hashed before
/// and after, `APPROVED_BY` that yes, and no `CHANGED` when the file did not change. A tool that does not
/// ask is no action.
#[tokio::test(flavor = "current_thread")]
async fn the_apps_own_performer_keeps_an_asking_tools_action_under_its_yes() {
    let t = TempDir::new("app-work-performer").expect("temp");
    let (app, entry, folder) = app_with_folder(&t);
    let note = folder.join("notes.md");
    std::fs::write(&note, "The opening moved to May.").expect("written");
    // `read_document` is a read tool; here it stands in for a tool whose class asks, naming a file.
    let performer = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        drawn: Mutex::new(Vec::new()),
        store: Mutex::new(app.open_project(&entry.id).expect("open")),
        routes: Routes::default(),
        project: entry.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: ["read_document".to_string()].into_iter().collect(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: Default::default(),
        lost: Default::default(),
        work: Default::default(),
        dialog: Default::default(),
    };
    let book = HandleBook::new();
    let call = ToolCall {
        id: cc_core::EffectId(7),
        name: "read_document".into(),
        args: serde_json::json!({"path": "notes.md"}),
    };
    performer
        .record(
            &StepRecord::new(1, cc_core::Operation::Plan, None, "a plan first"),
            &book,
        )
        .expect("kept");
    let mut asking = StepRecord::new(
        2,
        cc_core::Operation::Act,
        None,
        "read the note before its date",
    );
    asking.call = Some(call.id);
    performer.record(&asking, &book).expect("kept");
    let request = AskRequest {
        id: call.id,
        tool: call.name.clone(),
        args: call.args.clone(),
        class: cc_approvals::ApprovalClass::B,
        words: "Read notes.md".into(),
        receiver: call.receiver(),
        call: call.hash(),
    };
    assert_eq!(performer.ask(request.clone()).await, Asked::NoApprover);

    let nodes = |kind: WorkKind| -> Vec<cc_graph::WorkNode> {
        let store = performer.store.lock().expect("store");
        WorkGraph::new(&store)
            .and_then(|w| w.of_run("ask-1"))
            .expect("nodes")
            .into_iter()
            .filter(|n| n.kind == kind)
            .collect()
    };
    let unattended = nodes(WorkKind::Approval);
    assert_eq!(unattended.len(), 1);
    assert_eq!(unattended[0].props["answer"], "unattended");
    assert_eq!(unattended[0].props["by"], serde_json::Value::Null);

    // Refused by the approval check: the tool never runs, and no action is kept.
    performer
        .tool(call.clone(), &book, None)
        .await
        .expect_err("no approval");
    assert!(nodes(WorkKind::Action).is_empty());

    // The person's yes, kept as the app's performer keeps an answer, then the call run on it.
    let yes = app.approve("ask-1", &call.hash());
    {
        let store = performer.store.lock().expect("store");
        performer
            .work
            .asked(&store, "ask-1", &request, &Asked::Allowed(yes.clone()));
    }
    performer
        .tool(call.clone(), &book, Some(&yes))
        .await
        .expect("runs on the person's yes");
    let actions = nodes(WorkKind::Action);
    assert_eq!(actions.len(), 1);
    let action = &actions[0];
    assert!(
        action.words.starts_with("Ran read_document("),
        "{}",
        action.words
    );
    assert_eq!(action.reason.as_str(), "read the note before its date");
    assert_eq!(
        action.props["path"].as_str(),
        Some(file_key(&note).as_str())
    );
    assert_eq!(action.props["before"].as_str(), hash_of(&note).as_deref());
    assert_eq!(action.props["before"], action.props["after"]);
    assert_eq!(action.props["ran"], true);
    let allowed = nodes(WorkKind::Approval)
        .into_iter()
        .find(|n| n.props["answer"] == "allowed")
        .expect("the yes");
    {
        let store = performer.store.lock().expect("store");
        let w = WorkGraph::new(&store).expect("work graph");
        let from = w.edges_from(action.id).expect("edges");
        assert_eq!(
            from.iter()
                .map(|e| (e.link, e.to.clone()))
                .collect::<Vec<_>>(),
            [(WorkLink::ApprovedBy, WorkTarget::Work(allowed.id))],
            "under the person's yes, and nothing changed"
        );
        let into = w.edges_into(action.id).expect("edges");
        let asked_in = nodes_by_words(&w, "Acting (step 2)");
        assert!(
            into.iter()
                .any(|e| e.link == WorkLink::LedTo && e.from == asked_in),
            "led to by the step that asked for it: {into:?}"
        );
    }

    // A tool that does not ask is no action.
    let open = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        asking: Default::default(),
        ..performer
    };
    open.tool(call, &book, None)
        .await
        .expect("no approval needed");
    {
        let store = open.store.lock().expect("store");
        let w = WorkGraph::new(&store).expect("work graph");
        assert_eq!(
            w.of_run("ask-1")
                .expect("nodes")
                .iter()
                .filter(|n| n.kind == WorkKind::Action)
                .count(),
            1
        );
    }
    assert!(
        app.why_changed(&entry, &note)
            .expect("why")
            .changes
            .is_empty(),
        "a file the tool did not change has no change to explain"
    );
}

/// The id of a run's node with these words.
fn nodes_by_words(w: &WorkGraph<'_>, words: &str) -> cc_graph::WorkId {
    w.of_run("ask-1")
        .expect("nodes")
        .into_iter()
        .find(|n| n.words == words)
        .unwrap_or_else(|| panic!("no node {words:?}"))
        .id
}

/// S029: a Word document whose write cannot be kept in the work graph is not left in the outputs folder
/// for the person told it failed.
#[test]
fn a_document_not_kept_in_the_work_graph_is_not_left_behind() {
    let t = TempDir::new("app-work-orphan").expect("temp");
    let (app, entry, folder) = app_with_folder(&t);
    let store = app.open_project(&entry.id).expect("store");
    crate::work::save_last_answer(&store, &two_claims()).expect("saved");
    WorkGraph::new(&store).expect("work graph");
    // The project's file refuses every work-graph node from here on.
    store
        .db()
        .exec(
            &format!(
                "CREATE TRIGGER refuse BEFORE INSERT ON work_{} BEGIN SELECT RAISE(ABORT, 'refused'); END",
                "node"
            ),
            &[],
        )
        .expect("trigger");
    drop(store);
    let e = app
        .create_document(&entry, "ask-1", None, "harness 0.1.0", Some("Write it?"))
        .unwrap_err();
    assert!(matches!(e, AppError::Work(_)), "{e:?}");
    let left: Vec<_> = std::fs::read_dir(folder.join("outputs"))
        .expect("outputs")
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(left.is_empty(), "left behind: {left:?}");
}

/// S029: the work graph stays in its own project. A run in a project drawing on a Private one writes its
/// steps into its own file only; a step may point at the drawn project's evidence, but the drawn file,
/// open only to read, cannot even open a work graph, and keeps none of the run's rows. Each project's
/// "why" reads its own record alone, and the shared cache holds no work tables.
#[test]
fn the_work_graph_never_leaves_its_own_project() {
    use cc_host::Performer as _;
    let t = TempDir::new("app-work-sealed").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let reply_folder = t.path().join("reply");
    let company_folder = t.path().join("company");
    for f in [&reply_folder, &company_folder] {
        std::fs::create_dir_all(f).expect("folder");
    }
    let reply = app.new_project("Reply", &reply_folder).expect("made");
    let company = app
        .new_project_as("Company", &company_folder, crate::Sharing::Private)
        .expect("made");
    app.draw_on(&reply.id, &company.id).expect("drawn on");
    let entries = app.projects().expect("list");
    let entry = |id: &str| entries.iter().find(|p| p.id == id).expect("listed").clone();
    let (reply, company) = (entry(&reply.id), entry(&company.id));

    // The Private project's own record of a change to one of its files.
    let theirs = company_folder.join("plan.md");
    std::fs::write(&theirs, "the plan").expect("written");
    {
        let store = app.open_project(&company.id).expect("store");
        crate::work_graph::wrote(
            &store,
            "ask-9",
            "Wrote the plan",
            "the person asked for it",
            &theirs,
            None,
            None,
        )
        .expect("kept");
    }

    // A step of a run in the drawing project, using a span of the drawn project's evidence.
    let (files, _) = app.drawn_files(&reply.id).expect("opened");
    assert!(
        WorkGraph::new(&files[0].store)
            .and_then(|w| w.add(
                "ask-1",
                WorkKind::Step,
                "Checking every source (step 1)",
                &cc_graph::Reason::or_none(""),
                &serde_json::json!({})
            ))
            .is_err(),
        "a project drawn on is open only to read: nothing is written into it"
    );
    let performer = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        drawn: Mutex::new(files),
        store: Mutex::new(app.open_project(&reply.id).expect("open")),
        routes: Routes::default(),
        project: reply.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: Default::default(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: Default::default(),
        lost: Default::default(),
        work: Default::default(),
        dialog: Default::default(),
    };
    let drawn_span = format!("span:{}/doc:0:8", company.id);
    let mut book = HandleBook::new();
    let ev = book.mint(HandleKind::Evidence, &drawn_span);
    let mut step = StepRecord::new(1, cc_core::Operation::Verify, None, "checked");
    step.used = vec![ev];
    performer.record(&step, &book).expect("kept");
    drop(performer);

    let reply_store = app.open_project(&reply.id).expect("store");
    let ours = WorkGraph::new(&reply_store).expect("work graph");
    let nodes = ours.of_run("ask-1").expect("nodes");
    assert_eq!(nodes.len(), 1);
    assert_eq!(
        ours.edges_from(nodes[0].id).expect("edges")[0].to,
        WorkTarget::Evidence(drawn_span)
    );
    assert!(ours.of_run("ask-9").expect("nodes").is_empty());
    let company_store = app.open_project(&company.id).expect("store");
    let theirs_graph = WorkGraph::new(&company_store).expect("work graph");
    assert!(theirs_graph.of_run("ask-1").expect("nodes").is_empty());
    drop((reply_store, company_store));

    assert!(
        app.why_changed(&reply, &theirs)
            .expect("why")
            .changes
            .is_empty(),
        "the drawing project never reads the drawn one's record"
    );
    assert_eq!(
        app.why_changed(&company, &theirs)
            .expect("why")
            .changes
            .len(),
        1
    );
    let shared = app
        .person()
        .open_shared(cc_models::SHARED_FILE)
        .expect("the shared cache");
    let work_tables = shared
        .db()
        .rows(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'work!_%' ESCAPE '!'",
            &[],
        )
        .expect("tables");
    assert_eq!(work_tables[0].int(0).expect("count"), 0);
}

/// S029: only the work graph's own module names its tables, so the causal graph, the reads of projects
/// drawn on (`ingest`, `tools`), the Wiki and the response cache never read a work-graph row.
#[test]
fn only_the_work_graph_names_its_tables() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let needles = [format!("work_{}", "node"), format!("work_{}", "edge")];
    let owners = ["crates/graph/src/work.rs", "crates/graph/src/work/tests.rs"];
    let mut found = Vec::new();
    let mut stack = vec![root.join("crates"), root.join("apps")];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.')
                || ["target", "node_modules", "dist", "gen"].contains(&name.as_str())
            {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .is_some_and(|x| x == "rs" || x == "ts" || x == "tsx")
            {
                let rel = p
                    .strip_prefix(&root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = std::fs::read_to_string(&p).unwrap_or_default();
                if !owners.contains(&rel.as_str())
                    && needles.iter().any(|n| text.contains(n.as_str()))
                {
                    found.push(rel);
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "these name the work graph's tables: {found:?}"
    );
}

/// S029: a real ask through the app's own performer keeps its steps in the project's work graph, the
/// answering model and its host on the planner's steps, and ends it with the run's outcome.
#[tokio::test(flavor = "current_thread")]
async fn an_ask_keeps_its_steps_and_outcome_in_the_work_graph() {
    let t = TempDir::new("app-work-ask").expect("temp");
    let (a, b, app, entry, routes) = two_hosts(&t).await;
    // The planner answers its plan on whichever host it is routed to; the step after finds no answer
    // scripted and fails the run, which still ends the work graph with its outcome.
    for stub in [&a, &b] {
        stub.script_chat(ChatScript::answer(PLAN));
    }
    let turn = app
        .ask_in_chat(
            &entry,
            "Who decided the opening date?",
            &routes,
            None,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked")
        .1;
    let chat = app.chat(&entry).expect("chat");
    let run = chat.run_of(turn).expect("its run").to_string();
    let store = app.open_project(&entry.id).expect("store");
    let w = WorkGraph::new(&store).expect("work graph");
    let nodes = w.of_run(&run).expect("nodes");
    let planner = nodes
        .iter()
        .find(|n| n.kind == WorkKind::Step && n.props["role"] == "planner")
        .expect("a planner's step");
    assert_eq!(planner.props["model"], "qwen3.8:27b");
    assert!(
        planner.props["host"]
            .as_str()
            .is_some_and(|h| !h.is_empty())
    );
    assert!(planner.props["meter"]["calls"].as_u64().unwrap_or(0) >= 1);
    // A project with no module declaring a harness runs on the pinned core alone, and its first step
    // says so by the core's hash (S030).
    let first = nodes
        .iter()
        .find(|n| n.kind == WorkKind::Step)
        .expect("a step");
    assert_eq!(first.props["harness"], cc_core::PINNED_HASH);
    // The app's run is oriented by the project's index, gathered for it as no map has written
    // one, and its first step says so with the index's size (S054).
    assert_eq!(first.props["oriented"]["had"], "given", "{}", first.props);
    assert!(
        first.props["oriented"]["from"][0]
            .as_str()
            .is_some_and(|f| f.starts_with("the Wiki's index")),
        "{}",
        first.props
    );
    assert!(first.props["oriented"]["chars"].as_u64().unwrap_or(0) > 0);
    let outcome = w
        .latest(&run, WorkKind::Outcome)
        .expect("read")
        .expect("the outcome");
    let into = w.edges_into(outcome.id).expect("edges");
    assert!(
        into.iter().any(|e| e.link == WorkLink::LedTo),
        "led to by the run's last step"
    );
}

/// S032: a reading in two parts, run through the app's own performer on a pool of two hosts, sends one
/// reader to each host, each call carrying its share of the budget; a reader still streaming past its
/// share is abandoned there and the run goes on, and the abandoned calls' model, host and meter are on
/// the Read step all the same (S029).
#[tokio::test(flavor = "current_thread")]
async fn a_readings_sub_runs_spread_across_the_pool_and_an_abandoned_one_stays_in_the_work_graph() {
    let t = TempDir::new("app-sub-runs").expect("temp");
    let (a, b, app, entry, routes) = two_hosts(&t).await;
    assert_eq!(routes.spread(cc_models::Role::PartReader).len(), 2);
    let mut input = RunInput::new(TaskKind::Answer, "What led to the delay?");
    input.route = RouteMode::Off;
    let item = |key: &str, text: &str| Material {
        kind: HandleKind::Evidence,
        key: key.into(),
        text: text.into(),
    };
    input.material = vec![
        item("doc-1:0-40", "The supplier missed the March delivery."),
        item("doc-2:0-38", "Work on site stopped for three weeks."),
    ];
    input.limits.read_chars = 60;
    // A budget whose shares, three ways, leave each reader about 900 characters of reply.
    let asked = match cc_core::Run::start(input.clone()).next() {
        cc_core::Next::Effects(effects) => effects
            .iter()
            .filter_map(|e| match e {
                cc_core::Effect::Model {
                    system,
                    prompt,
                    schema,
                    sub_run: Some(_),
                    ..
                } => Some(
                    system.chars().count()
                        + prompt.chars().count()
                        + schema.as_ref().map_or(0, |s| s.to_string().chars().count()),
                ),
                _ => None,
            })
            .max()
            .expect("two readers"),
        cc_core::Next::Done(o) => panic!("no reading: {o:?}"),
    };
    let share = u64::try_from((asked + 900).div_ceil(3)).expect("small");
    input.budget.tokens = 3 * share;
    // Each reader streams one short note, then a note far longer than its share leaves, then falls silent:
    // only its share ends it. The answer is asked after, on whichever host the answerer is routed to.
    let long = format!(
        r#"{{"notes":[{{"text":"The supplier missed the March delivery.","cites":["ev_1"]}},{{"text":"{}","cites":["ev_1"]}}],"gaps":[]}}"#,
        "and then the work stopped again ".repeat(120).trim_end()
    );
    let answer = r#"{"claims":[{"text":"The supplier missed the March delivery.","cites":["ev_1"]}],"caveats":[]}"#;
    for stub in [&a, &b] {
        stub.script_chat(ChatScript::answer(&long).hanging_after(500));
        stub.script_chat(ChatScript::answer(answer));
    }
    let performer = crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        drawn: Mutex::new(Vec::new()),
        store: Mutex::new(app.open_project(&entry.id).expect("open")),
        routes: routes.clone(),
        project: entry.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: Default::default(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: crate::work::HostSlots::of(&routes, cc_models::Role::PartReader),
        lost: Default::default(),
        work: Default::default(),
        dialog: Default::default(),
    };
    let (outcome, log) = Host::new()
        .run_logged(input, &performer, |_| {}, &cc_host::Cancel::new())
        .await;

    // One reader on each host, each call carrying its own share.
    let readers_on = |s: &cc_egress::testing::StubServer| {
        s.requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .filter_map(|q| serde_json::from_slice::<serde_json::Value>(&q.body).ok())
            .filter(|v| v["format"]["properties"].get("notes").is_some())
            .count()
    };
    assert_eq!((readers_on(&a), readers_on(&b)), (1, 1));
    let shares: Vec<(u32, u64)> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            cc_core::Effect::Model {
                role: cc_core::Role::PartReader,
                sub_run: Some(s),
                ..
            } => Some((s.part, s.tokens)),
            _ => None,
        })
        .collect();
    assert_eq!(shares, [(1, share), (2, share)]);
    // Both readers ended at their share, and the run went on to deliver.
    let cc_core::Outcome::Delivered {
        verification,
        reading,
        ..
    } = &outcome
    else {
        panic!("expected a delivery, got {outcome:?}");
    };
    assert!(verification.verified);
    assert_eq!(reading.past_share, [1, 2]);

    // The Read step carries the abandoned calls: their model, a host, and both calls in its meter.
    let store = app.open_project(&entry.id).expect("store");
    let w = WorkGraph::new(&store).expect("work graph");
    let read = w
        .of_run("ask-1")
        .expect("nodes")
        .into_iter()
        .find(|n| n.kind == WorkKind::Step && n.props["role"] == "part_reader")
        .expect("the Read step");
    assert_eq!(read.props["model"], "qwen3.8:27b", "{}", read.props);
    assert!(read.props["host"].as_str().is_some_and(|h| !h.is_empty()));
    assert_eq!(read.props["meter"]["calls"], 2, "{}", read.props);
    let tokens = read.props["meter"]["tokens"].as_u64().unwrap_or(0);
    assert!(
        tokens >= 2 * share,
        "each counted at least its share: {tokens}"
    );
}

/// S061: the work view draws a recorded run's steps, actions, approvals, decisions and outcome, each edge
/// with its reason; a step's `USED` edges land on the thing and the link in the map it was shown, each
/// named in words and handed over with the view so it can be drawn, while a quoted source is said in
/// words and drawn nowhere; something gone from the map since is said to be gone, never dropped; and only
/// the newest runs are drawn, the older counted.
#[tokio::test(flavor = "current_thread")]
async fn the_work_view_lays_a_runs_steps_over_the_things_they_used() {
    let t = TempDir::new("app-work-view").expect("temp");
    let (app, entry, folder) = app_with_folder(&t);
    let (helen, later) = {
        let store = app.open_project(&entry.id).expect("store");
        let g = cc_graph::Graph::new(&store).expect("graph");
        let helen = g
            .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
            .expect("helen");
        let later = g
            .add_node(cc_graph::NewNode::new("EVENT", "The postponement"))
            .expect("postponement");
        g.add_edge(cc_graph::NewEdge {
            from: helen.clone(),
            kind: "DECIDED".into(),
            to: later.clone(),
            reason: cc_graph::Reason::new("she wrote to say so").expect("reason"),
            deterministic: false,
            evidence: vec![cc_graph::NewEvidence {
                doc_id: "doc".into(),
                start: 0,
                end: 25,
                snippet: "The opening moved to May.".into(),
            }],
        })
        .expect("decided");
        (helen, later)
    };
    let link = format!("{helen}|DECIDED|{later}");
    let mut shown = input();
    shown.material.push(Material {
        kind: HandleKind::Node,
        key: helen.to_string(),
        text: "Helen Okafor, a person".into(),
    });
    shown.material.push(Material {
        kind: HandleKind::Edge,
        key: link.clone(),
        text: "Helen Okafor decided the postponement".into(),
    });
    // The answer cites the quote, the thing and the link, so its check uses each.
    const CITES_ALL: &str = r#"{"step":"final_answer","claims":[{"text":"The opening moved to May.","cites":["ev_1"]},{"text":"Helen Okafor decided the postponement.","cites":["N1","E1"]}],"caveats":[]}"#;
    let outcome = scripted_as(&app, &entry, &folder, "ask-1", shown, CITES_ALL).await;
    assert!(
        matches!(outcome, cc_core::Outcome::Delivered { ref verification, .. } if verification.verified),
        "{outcome:?}"
    );

    let store = app.open_project(&entry.id).expect("store");
    let view = crate::work_view(&store, crate::WORK_VIEW_RUNS).expect("view");
    let kinds: BTreeSet<WorkKind> = view.nodes.iter().map(|n| n.kind).collect();
    assert_eq!(kinds, WorkKind::ALL.into_iter().collect());
    assert!(view.nodes.iter().all(|n| n.run == "ask-1"));
    assert_eq!(view.runs_left_out, 0);
    assert!(
        view.edges
            .iter()
            .all(|e| !e.edge.reason.as_str().trim().is_empty())
    );
    let steps: BTreeSet<cc_graph::WorkId> = view
        .nodes
        .iter()
        .filter(|n| n.kind == WorkKind::Step)
        .map(|n| n.id)
        .collect();
    assert!(
        view.nodes
            .iter()
            .filter(|n| n.kind == WorkKind::Step)
            .all(|n| n.props["step"].as_u64().is_some()),
        "each step keeps its place in the turn's step list"
    );
    let used: Vec<&crate::WorkViewEdge> = view
        .edges
        .iter()
        .filter(|e| e.edge.link == WorkLink::Used)
        .collect();
    assert!(used.iter().all(|e| steps.contains(&e.edge.from)));
    let on_helen = used
        .iter()
        .find(|e| e.in_map.as_deref() == Some(helen.as_str()))
        .expect("a step used Helen");
    assert_eq!(on_helen.far, "Helen Okafor");
    let on_link = used
        .iter()
        .find(|e| e.in_map.as_deref() == Some(link.as_str()))
        .expect("a step used the link");
    assert_eq!(on_link.far, "Helen Okafor DECIDED The postponement");
    let quoted = used
        .iter()
        .find(|e| e.edge.to == WorkTarget::Evidence("span:doc:0:25".into()))
        .expect("a step used the quote");
    assert_eq!(quoted.in_map, None);
    assert_eq!(quoted.far, "a quoted source");
    let mut things: Vec<&str> = view.things.iter().map(|n| n.name.as_str()).collect();
    things.sort_unstable();
    assert_eq!(things, ["Helen Okafor", "The postponement"]);
    assert_eq!(view.links.len(), 1);
    assert_eq!(view.links[0].reason.as_str(), "she wrote to say so");
    // Edges between work nodes name their far node in its words.
    let led = view
        .edges
        .iter()
        .find(|e| e.edge.link == WorkLink::LedTo)
        .expect("a step led to another");
    assert!(view.nodes.iter().any(|n| n.words == led.far));

    // A thing gone from the map since is said to be gone, and not placed.
    let w = WorkGraph::new(&store).expect("work graph");
    let step = w
        .add(
            "ask-2",
            WorkKind::Step,
            "Looked something up (step 1)",
            &cc_graph::Reason::or_none(""),
            &serde_json::json!({"step": 1}),
        )
        .expect("step");
    w.link(
        step,
        WorkLink::Used,
        &WorkTarget::Node("PERSON:nobody".into()),
        &cc_graph::Reason::or_none(""),
    )
    .expect("used");
    let newest = crate::work_view(&store, 1).expect("view");
    assert!(newest.nodes.iter().all(|n| n.run == "ask-2"));
    assert_eq!(newest.runs_left_out, 1);
    assert_eq!(newest.edges.len(), 1);
    assert_eq!(newest.edges[0].in_map, None);
    assert_eq!(
        newest.edges[0].far,
        "a thing no longer in the map (PERSON:nobody)"
    );
    assert_eq!(newest.edges[0].edge.reason.as_str(), "no reason given");
    assert!(newest.things.is_empty());
}

/// S361: System One's choice between a further look and stopping is kept on its step as a decision
/// of its own use, and is no reading of the task: the Wiki's count of how tasks were read does not
/// take it for one, as it does the route's.
#[test]
fn a_choice_to_look_further_or_stop_is_kept_and_is_no_reading_of_the_task() {
    let t = TempDir::new("app-work-further").expect("temp");
    let (app, entry, _) = app_with_folder(&t);
    let store = app.open_project(&entry.id).expect("store");
    let work = Recorder::default();
    let book = HandleBook::default();
    let p: BTreeMap<String, f64> = [
        (cc_core::FURTHER_STOP.to_string(), 0.9),
        (cc_core::FURTHER_LOOK.to_string(), 0.1),
    ]
    .into_iter()
    .collect();
    let mut further = StepRecord::new(
        2,
        cc_core::Operation::Investigate,
        None,
        "System One chose stop: sure enough to stop, so the writing stands",
    );
    further.decision = Some(Decision::choice(cc_core::FURTHER_STOP, &p, 0.5));
    work.step(&store, "ask-1", &further, &book).expect("kept");
    let rows = crate::work_graph::harness_rows(&store).expect("rows");
    assert!(rows.routed.is_empty(), "{:?}", rows.routed);
    let (nodes, _) = WorkGraph::new(&store)
        .expect("work graph")
        .snapshot(&[])
        .expect("snapshot");
    let decision = nodes
        .iter()
        .find(|n| n.kind == WorkKind::Decision)
        .expect("a decision");
    assert_eq!(decision.props["use"], "further");
    assert_eq!(decision.props["decision"]["choice"], "stop");
    assert!(
        decision.words.ends_with("so the writing stands"),
        "{}",
        decision.words
    );

    // A route's decision is a reading of the task, and is counted.
    let q: BTreeMap<String, f64> = [("draft".to_string(), 0.9), ("answer".to_string(), 0.1)]
        .into_iter()
        .collect();
    let mut route = StepRecord::new(1, cc_core::Operation::Route, None, "routed as draft");
    route.decision = Some(Decision::choice("draft", &q, 0.5));
    route.routed = true;
    work.step(&store, "ask-1", &route, &book).expect("kept");
    let rows = crate::work_graph::harness_rows(&store).expect("rows");
    assert_eq!(rows.routed.values().sum::<usize>(), 1, "{:?}", rows.routed);
}
