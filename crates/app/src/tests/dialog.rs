//! Story S067: a class (c) call confirmed in the shell's native dialog, whose yes alone runs it
//! (the Backlog's E06).

use super::*;
use crate::confirm::{Confirm, Confirmation, Confirmed, Dialog, NOT_ALLOWED};
use cc_core::{HandleBook, HandleKind, Material, RunInput, TaskKind, ToolClass};
use cc_graph::{WorkGraph, WorkKind};
use cc_host::{AskRequest, Asked, Host, Performer};
use cc_tools::ToolCall;
use futures_util::future::BoxFuture;
use std::sync::{Arc, Mutex};

/// A dialog that answers as told and keeps what it showed.
struct FakeDialog {
    answer: Confirmed,
    shown: Mutex<Vec<Confirmation>>,
}

impl FakeDialog {
    fn answering(answer: Confirmed) -> Arc<Self> {
        Arc::new(FakeDialog {
            answer,
            shown: Mutex::default(),
        })
    }

    fn shown(&self) -> Vec<Confirmation> {
        self.shown.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl Confirm for FakeDialog {
    fn confirm(&self, ask: Confirmation) -> BoxFuture<'static, Confirmed> {
        self.shown
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(ask);
        let answer = self.answer.clone();
        Box::pin(async move { answer })
    }
}

/// The tool standing in for one that cannot be taken back: `resolve`, a read tool, here class (c).
const TOOL: &str = "resolve";

fn app_and_project(t: &TempDir) -> (App, cc_store::ProjectEntry) {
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
    let p = app.projects().expect("list").remove(0);
    (app, p)
}

/// The app's performer for run `ask-1`, with `TOOL` asking as class (c) and `dialog` the shell's, if any.
fn performer(
    app: &App,
    project: &cc_store::ProjectEntry,
    routes: Routes,
    dialog: Option<Arc<dyn Confirm>>,
) -> crate::work::AppPerformer {
    let class_c: std::collections::BTreeSet<String> = [TOOL.to_string()].into_iter().collect();
    crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        drawn: Mutex::new(Vec::new()),
        store: Mutex::new(app.open_project(&project.id).expect("open")),
        routes,
        project: project.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: class_c.clone(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: Default::default(),
        lost: Default::default(),
        work: Default::default(),
        dialog: Dialog::new(dialog, class_c),
    }
}

fn call() -> ToolCall {
    ToolCall {
        id: cc_core::EffectId(4),
        name: TOOL.into(),
        args: serde_json::json!({"name": "Helen Okafor"}),
    }
}

/// The ask the host makes of the performer before `call` runs.
fn ask_for(call: &ToolCall, class: cc_approvals::ApprovalClass) -> AskRequest {
    AskRequest {
        id: call.id,
        tool: call.name.clone(),
        args: call.args.clone(),
        class,
        words: format!(
            "Use {} with {}. Why: find who wrote it.",
            call.name, call.args
        ),
        receiver: call.receiver(),
        call: call.hash(),
    }
}

fn approvals_kept(performer: &crate::work::AppPerformer) -> Vec<cc_graph::WorkNode> {
    let store = performer.store.lock().expect("store");
    WorkGraph::new(&store)
        .and_then(|w| w.of_run("ask-1"))
        .expect("nodes")
        .into_iter()
        .filter(|n| n.kind == WorkKind::Approval)
        .collect()
}

/// S067: a class (c) call is asked in the shell's dialog, which shows the plain action, the exact text and
/// the receiver; its yes runs the call once, and the yes is kept as the person's.
#[tokio::test(flavor = "current_thread")]
async fn a_class_c_call_is_asked_in_the_dialog_and_its_yes_runs_it_once() {
    let t = TempDir::new("app-dialog-yes").expect("temp");
    let (app, project) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Routes::default(), Some(dialog.clone()));
    let call = call();
    let book = HandleBook::default();

    let Asked::Allowed(yes) = p.ask(ask_for(&call, cc_approvals::ApprovalClass::C)).await else {
        panic!("the dialog's yes is an approval");
    };
    let shown = dialog.shown();
    assert_eq!(shown.len(), 1, "one dialog for one call");
    assert_eq!(shown[0].title(), "Allow resolve?");
    assert!(
        shown[0]
            .action
            .starts_with(r#"Use resolve with {"name":"Helen Okafor"}"#)
    );
    assert_eq!(shown[0].text, "{\n  \"name\": \"Helen Okafor\"\n}");
    assert_eq!(
        shown[0].receiver,
        "whatever resolve reaches (the call names no receiver)"
    );
    let words = shown[0].words();
    for part in [&shown[0].action, &shown[0].text, &shown[0].receiver] {
        assert!(words.contains(part.as_str()), "{words}");
    }

    p.tool(call.clone(), &book, Some(&yes))
        .await
        .expect("runs on the dialog's yes");
    let again = p.tool(call.clone(), &book, Some(&yes)).await.unwrap_err();
    assert_eq!(again.problem, "approvals/already-used");
    let kept = approvals_kept(&p);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].props["answer"], "allowed");
    assert_eq!(kept[0].props["class"], "c");
    assert_eq!(kept[0].props["by"], "the person");
}

/// S067: the dialog names who or what receives a call, as its arguments say, below the exact text.
#[test]
fn the_dialog_names_the_receiver_below_the_exact_text() {
    let sent = ToolCall {
        id: cc_core::EffectId(1),
        name: "send_message".into(),
        args: serde_json::json!({"to": "b@example.org", "body": "The draft, as agreed."}),
    };
    let c = Confirmation::of(&ask_for(&sent, cc_approvals::ApprovalClass::C));
    assert_eq!(c.receiver, "b@example.org");
    let words = c.words();
    let text = words
        .find("\"body\": \"The draft, as agreed.\"")
        .expect("the exact text");
    let receiver = words
        .find("Who or what receives it: b@example.org")
        .expect("the receiver");
    assert!(text < receiver, "{words}");
    assert!(words.starts_with("Use send_message with"), "{words}");
}

/// S067: an approval made any way but the dialog, as `App::approve` makes a card's (all a window command
/// could reach), never runs a class (c) call; the dialog's own does.
#[tokio::test(flavor = "current_thread")]
async fn an_approval_from_outside_the_dialog_never_runs_a_class_c_call() {
    let t = TempDir::new("app-dialog-card").expect("temp");
    let (app, project) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Routes::default(), Some(dialog.clone()));
    let call = call();
    let book = HandleBook::default();

    let card = app.approve("ask-1", &call.hash());
    let refused = p.tool(call.clone(), &book, Some(&card)).await.unwrap_err();
    assert_eq!(refused.problem, "approvals/not-in-dialog");
    assert!(dialog.shown().is_empty(), "no dialog was asked");

    // The dialog's yes for the same call still runs it.
    let Asked::Allowed(yes) = p.ask(ask_for(&call, cc_approvals::ApprovalClass::C)).await else {
        panic!("the dialog's yes");
    };
    p.tool(call, &book, Some(&yes))
        .await
        .expect("runs on the dialog's yes");
}

/// S067: "Don't allow", the dialog closed without allowing (as Escape does), or a dialog that could not be
/// shown each refuse, in words for the model; the call then has no approval to run on.
#[tokio::test(flavor = "current_thread")]
async fn dont_allow_escape_or_an_error_in_the_dialog_refuses() {
    let t = TempDir::new("app-dialog-no").expect("temp");
    let (app, project) = app_and_project(&t);
    let call = call();
    let book = HandleBook::default();
    for (answer, said) in [
        (Confirmed::NotAllowed, NOT_ALLOWED.to_string()),
        (
            Confirmed::Failed("the window was closing".into()),
            "The app's dialog could not be shown (the window was closing), so it was refused"
                .to_string(),
        ),
    ] {
        let dialog = FakeDialog::answering(answer);
        let p = performer(&app, &project, Routes::default(), Some(dialog.clone()));
        let asked = p.ask(ask_for(&call, cc_approvals::ApprovalClass::C)).await;
        assert_eq!(asked, Asked::Refused(said));
        assert_eq!(dialog.shown().len(), 1);
        let not_run = p.tool(call.clone(), &book, None).await.unwrap_err();
        assert_eq!(not_run.problem, "approvals/check-failed");
        assert_eq!(
            approvals_kept(&p).last().map(|n| n.props["answer"].clone()),
            Some(serde_json::json!("refused"))
        );
    }
}

/// S067: only a class (c) call opens the dialog; a class (b) call is for its card, which nobody answers in
/// the app's runs yet, and with no dialog, as in the headless command, a class (c) call stops the run.
#[tokio::test(flavor = "current_thread")]
async fn only_a_class_c_call_opens_the_dialog_and_without_one_nobody_answers() {
    let t = TempDir::new("app-dialog-only-c").expect("temp");
    let (app, project) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Routes::default(), Some(dialog.clone()));
    let call = call();
    assert_eq!(
        p.ask(ask_for(&call, cc_approvals::ApprovalClass::B)).await,
        Asked::NoApprover
    );
    assert!(dialog.shown().is_empty());
    let headless = performer(&app, &project, Routes::default(), None);
    assert_eq!(
        headless
            .ask(ask_for(&call, cc_approvals::ApprovalClass::C))
            .await,
        Asked::NoApprover
    );
}

/// The run of a question whose model asks for `TOOL`, offered as class (c), then answers from what it was
/// shown; `dialog` answers the ask. The stub host's chats, for what the model was told.
async fn run_asking(
    t: &TempDir,
    dialog: Arc<FakeDialog>,
) -> (
    cc_core::Outcome,
    Vec<cc_core::Frame>,
    StubServer,
    usize,
    Vec<cc_graph::WorkNode>,
) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let (app, project) = app_and_project(t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    let mut input = RunInput::new(TaskKind::Answer, "Who wrote the notice?");
    input.limits.plan = false;
    input.material = vec![Material {
        kind: HandleKind::Evidence,
        key: "span:doc:0:30".into(),
        text: "The notice was signed on Monday.".into(),
    }];
    input.tools = cc_tools::offers(&cc_tools::read_tool_set())
        .into_iter()
        .filter(|o| o.name == TOOL)
        .map(|mut o| {
            o.class = ToolClass::C;
            o
        })
        .collect();
    let chats_before = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .count();
    stub.script_chat(ChatScript::answer(
        r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find who wrote it"}]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[{"text":"The notice was signed on Monday.","cites":["ev_1"]}],"caveats":[]}"#,
    ));
    let p = performer(&app, &project, routes, Some(dialog));
    let mut frames = Vec::new();
    let outcome = Host::new()
        .run(input, &p, |f| frames.push(f), &cc_host::Cancel::new())
        .await;
    let actions = {
        let store = p.store.lock().expect("store");
        WorkGraph::new(&store)
            .and_then(|w| w.of_run("ask-1"))
            .expect("nodes")
            .into_iter()
            .filter(|n| n.kind == WorkKind::Action)
            .collect()
    };
    (outcome, frames, stub, chats_before, actions)
}

/// The chats a run sent after `before`, as text.
fn chats_after(stub: &StubServer, before: usize) -> Vec<String> {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .skip(before)
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .collect()
}

/// S067: through the host, a class (c) call's "Don't allow" in the dialog is told to the model, which goes
/// on another way; the step list was told the ask is class (c).
#[tokio::test(flavor = "current_thread")]
async fn dont_allow_in_the_dialog_is_told_to_the_model() {
    let t = TempDir::new("app-dialog-run-no").expect("temp");
    let dialog = FakeDialog::answering(Confirmed::NotAllowed);
    let (outcome, frames, stub, before, actions) = run_asking(&t, dialog.clone()).await;
    assert!(
        matches!(outcome, cc_core::Outcome::Delivered { ref verification, .. } if verification.verified),
        "{outcome:?}"
    );
    assert_eq!(dialog.shown().len(), 1);
    assert!(frames.iter().any(|f| matches!(
        f,
        cc_core::Frame::ApprovalNeeded { tool, class: ToolClass::C, .. } if tool == TOOL
    )));
    assert!(actions.is_empty(), "nothing ran");
    let chats = chats_after(&stub, before);
    assert_eq!(chats.len(), 2, "asked, then answered");
    assert!(
        chats[1].contains("You were not allowed to run resolve")
            && chats[1].contains(&format!("The person said: {NOT_ALLOWED}")),
        "{}",
        chats[1]
    );
}

/// S067: through the host, the dialog's yes runs the class (c) call once, as an action under that yes.
#[tokio::test(flavor = "current_thread")]
async fn the_dialogs_yes_runs_the_call_once_in_a_run() {
    let t = TempDir::new("app-dialog-run-yes").expect("temp");
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let (outcome, _, stub, before, actions) = run_asking(&t, dialog.clone()).await;
    assert!(
        matches!(outcome, cc_core::Outcome::Delivered { ref verification, .. } if verification.verified),
        "{outcome:?}"
    );
    assert_eq!(dialog.shown().len(), 1);
    assert_eq!(actions.len(), 1, "ran once");
    assert_eq!(actions[0].props["ran"], true);
    let chats = chats_after(&stub, before);
    assert_eq!(chats.len(), 2);
    assert!(!chats[1].contains("You were not allowed"), "{}", chats[1]);
}

/// A card that answers Allow and keeps what it was asked (S190).
struct YesCard(Mutex<Vec<crate::CardAsk>>);

impl crate::Card for YesCard {
    fn ask(&self, ask: crate::CardAsk) -> BoxFuture<'static, Confirmed> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).push(ask);
        Box::pin(async { Confirmed::Allowed })
    }
}

/// S190: a call that cannot be taken back is never put on the window's card. With a card that would
/// say yes to anything, a class (c) ask goes to the dialog alone; with no dialog nobody answers it; and
/// the yes a card gives to a class (b) ask of the same call does not run it.
#[tokio::test(flavor = "current_thread")]
async fn a_call_that_cannot_be_taken_back_is_never_put_on_the_card() {
    let t = TempDir::new("app-dialog-card").expect("temp");
    let (app, project) = app_and_project(&t);
    let card = Arc::new(YesCard(Mutex::default()));
    let class_c: std::collections::BTreeSet<String> = [TOOL.to_string()].into_iter().collect();
    let with = |dialog: Option<Arc<dyn Confirm>>| {
        let mut p = performer(&app, &project, Routes::default(), None);
        p.dialog = Dialog::new(dialog, class_c.clone()).with_card(Some(card.clone()), &project.id);
        p
    };

    // No dialog: the card is not asked in its place.
    let alone = with(None);
    let asked = alone
        .ask(ask_for(&call(), cc_approvals::ApprovalClass::C))
        .await;
    assert_eq!(asked, Asked::NoApprover);
    assert!(card.0.lock().expect("card").is_empty());

    // With the dialog: it is asked there, and the card still is not.
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = with(Some(dialog.clone()));
    assert!(matches!(
        p.ask(ask_for(&call(), cc_approvals::ApprovalClass::C))
            .await,
        Asked::Allowed(_)
    ));
    assert_eq!(dialog.shown().len(), 1);
    assert!(card.0.lock().expect("card").is_empty());

    // A yes the card gives, to the same call asked as class (b), is not the dialog's: the tool, which
    // this run holds at class (c), does not run on it.
    let Asked::Allowed(from_card) = p
        .ask(ask_for(&call(), cc_approvals::ApprovalClass::B))
        .await
    else {
        panic!("the card answers a class (b) ask");
    };
    assert_eq!(card.0.lock().expect("card").len(), 1);
    let refused = p
        .tool(call(), &HandleBook::default(), Some(&from_card))
        .await
        .expect_err("only the dialog allows it");
    assert_eq!(refused.problem, "approvals/not-in-dialog");
}
