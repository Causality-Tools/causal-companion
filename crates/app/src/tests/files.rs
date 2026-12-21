//! Story S070: read and write files in the project (the Backlog's E13). The folders are temp
//! folders, the model a stub and the dialog a fake: nothing here leaves this computer.

use super::*;
use crate::confirm::{Confirm, Confirmation, Confirmed, Dialog};
use crate::work::Routes;
use cc_core::{EffectId, Frame, HandleBook, Outcome};
use cc_graph::{WorkGraph, WorkKind};
use cc_host::{AskRequest, Asked, Performer};
use cc_tools::{READ_FILE, STATE_CHANGES, ToolCall, WRITE_FILE, content_hash};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// A dialog that answers as told and keeps what it showed.
pub(super) struct FakeDialog {
    answer: Confirmed,
    shown: Mutex<Vec<Confirmation>>,
}

impl FakeDialog {
    pub(super) fn answering(answer: Confirmed) -> Arc<Self> {
        Arc::new(FakeDialog {
            answer,
            shown: Mutex::default(),
        })
    }

    pub(super) fn shown(&self) -> Vec<Confirmation> {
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

/// The window's card (S190): it answers as told, or never, and keeps what it showed.
struct FakeCard {
    answer: Option<Confirmed>,
    shown: Mutex<Vec<crate::CardAsk>>,
}

impl FakeCard {
    fn answering(answer: Confirmed) -> Arc<Self> {
        Arc::new(FakeCard {
            answer: Some(answer),
            shown: Mutex::default(),
        })
    }

    /// A card nobody answers.
    fn left() -> Arc<Self> {
        Arc::new(FakeCard {
            answer: None,
            shown: Mutex::default(),
        })
    }

    fn shown(&self) -> Vec<crate::CardAsk> {
        self.shown.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl crate::Card for FakeCard {
    fn ask(&self, ask: crate::CardAsk) -> BoxFuture<'static, Confirmed> {
        self.shown
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(ask);
        match self.answer.clone() {
            Some(answer) => Box::pin(async move { answer }),
            None => Box::pin(std::future::pending()),
        }
    }
}

/// The person's own file in the project's folder, as they wrote it.
const THEIRS: &str = "The quay lights fail in fog.\nThe pilot asked for beacons.\n";

/// An app whose project's Working Folder holds one file of the person's, `theirs.md`.
fn app_and_project(t: &TempDir) -> (App, cc_store::ProjectEntry, PathBuf) {
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("theirs.md"), THEIRS).expect("theirs");
    app.new_project("Demo", &folder).expect("made");
    let p = app.projects().expect("list").remove(0);
    (app, p, folder)
}

/// The app's performer for run `ask-1`, offered the file tools, with `dialog` the shell's, if any. No
/// tool is offered at class (c): `write_file` asks as its own class (b).
fn performer(
    app: &App,
    project: &cc_store::ProjectEntry,
    dialog: Option<Arc<dyn Confirm>>,
) -> crate::work::AppPerformer {
    performer_asking(app, project, dialog, &[WRITE_FILE])
}

fn performer_asking(
    app: &App,
    project: &cc_store::ProjectEntry,
    dialog: Option<Arc<dyn Confirm>>,
    asking: &[&str],
) -> crate::work::AppPerformer {
    crate::work::AppPerformer {
        spans: Default::default(),
        asked_once: Default::default(),
        drawn: Mutex::new(Vec::new()),
        store: Mutex::new(app.open_project(&project.id).expect("open")),
        routes: Routes::default(),
        project: project.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: Mutex::new(None),
        web: None,
        pages: None,
        commands: None,
        approvals: app.approvals(),
        asking: asking.iter().map(|t| t.to_string()).collect(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: Default::default(),
        lost: Default::default(),
        work: Default::default(),
        dialog: Dialog::new(dialog, Default::default()).with_files_on_cards(true),
    }
}

fn write(id: u32, args: Value) -> ToolCall {
    ToolCall {
        id: EffectId(id),
        name: WRITE_FILE.into(),
        args,
    }
}

fn read(args: Value) -> ToolCall {
    ToolCall {
        id: EffectId(90),
        name: READ_FILE.into(),
        args,
    }
}

/// The ask the host makes before `call` runs: at `write_file`'s own class, (b), as the core offers it.
fn ask_for(call: &ToolCall) -> AskRequest {
    AskRequest {
        id: call.id,
        tool: call.name.clone(),
        args: call.args.clone(),
        class: cc_approvals::ApprovalClass::B,
        words: format!("Use {} with {}.", call.name, call.args),
        receiver: call.receiver(),
        call: call.hash(),
    }
}

/// Runs `call` on the yes `dialog` gives it, as the host would: asked, then run with that approval.
async fn run_in_dialog(
    p: &crate::work::AppPerformer,
    call: &ToolCall,
) -> std::result::Result<cc_tools::ToolResult, cc_core::Failure> {
    let Asked::Allowed(yes) = p.ask(ask_for(call)).await else {
        panic!("the dialog allows it");
    };
    p.tool(call.clone(), &HandleBook::default(), Some(&yes))
        .await
}

/// Runs `call` with no ask (S190): the app's own yes to a change of a file the agent itself made.
async fn run_unasked(
    p: &crate::work::AppPerformer,
    call: &ToolCall,
) -> std::result::Result<cc_tools::ToolResult, cc_core::Failure> {
    let asked = p.ask(ask_for(call)).await;
    let Asked::NoAskNeeded(yes, why) = asked else {
        panic!("no ask is needed, not {asked:?}");
    };
    assert_eq!(why, "it changes a file the Companion itself made");
    p.tool(call.clone(), &HandleBook::default(), Some(&yes))
        .await
}

/// Runs `call` on a card's yes: an approval signed for exactly it, not given by the dialog.
async fn run_on_a_card(
    app: &App,
    p: &crate::work::AppPerformer,
    call: &ToolCall,
) -> std::result::Result<cc_tools::ToolResult, cc_core::Failure> {
    let yes = app.approve("ask-1", &call.hash());
    p.tool(call.clone(), &HandleBook::default(), Some(&yes))
        .await
}

fn nodes(p: &crate::work::AppPerformer, kind: WorkKind) -> Vec<cc_graph::WorkNode> {
    let store = p.store.lock().expect("store");
    WorkGraph::new(&store)
        .and_then(|w| w.of_run("ask-1"))
        .expect("nodes")
        .into_iter()
        .filter(|n| n.kind == kind)
        .collect()
}

/// `read_file` never asks: it runs with no approval, reads only inside the Working Folder, and is no
/// tool of a run that was not offered the file tools.
#[tokio::test(flavor = "current_thread")]
async fn read_file_runs_without_asking_and_only_inside_the_working_folder() {
    let t = TempDir::new("app-files-read").expect("temp");
    let (app, project, _folder) = app_and_project(&t);
    std::fs::write(t.path().join("outside.txt"), "not the project's\n").expect("outside");
    let p = performer(&app, &project, None);
    let book = HandleBook::default();

    let shown = p
        .tool(read(json!({"path": "theirs.md"})), &book, None)
        .await
        .expect("read with no approval");
    assert_eq!(
        shown.text,
        "theirs.md, lines 1–2 of 2:\n1: The quay lights fail in fog.\n2: The pilot asked for beacons."
    );
    assert!(
        nodes(&p, WorkKind::Action).is_empty(),
        "a read is no action"
    );
    assert!(
        nodes(&p, WorkKind::Approval).is_empty(),
        "and nothing was asked"
    );

    let outside = t.path().join("outside.txt");
    for path in ["../outside.txt", &outside.to_string_lossy()] {
        let told = p
            .tool(read(json!({"path": path})), &book, None)
            .await
            .expect_err(path);
        assert!(
            told.message
                .starts_with("read_file: path must be inside the project's folder")
                || told
                    .message
                    .starts_with("read_file: path must stay inside the project's folder"),
            "{}",
            told.message
        );
        assert!(!told.message.contains("not the project's"));
    }

    // A run that was not offered the file tools has neither.
    let without = performer_asking(&app, &project, None, &[]);
    let told = without
        .tool(read(json!({"path": "theirs.md"})), &book, None)
        .await
        .expect_err("not offered");
    assert_eq!(
        told.message,
        "There is no tool called read_file; use one from the list you were given."
    );
}

/// A write asks as `write_file`'s class (b) to create a file, which the dialog is not for; one that
/// would overwrite or delete a file of the person's is asked as class (c), in the dialog, which names
/// the file and says what the call does to it. The yes is kept at the class it was asked as.
#[tokio::test(flavor = "current_thread")]
async fn a_write_to_a_file_of_the_persons_is_asked_in_the_dialog_as_class_c() {
    let t = TempDir::new("app-files-class").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog.clone()));

    // Creating a file is class (b): the dialog does not open, and with no card nobody answers.
    let create = write(1, json!({"path": "notes/new.md", "content": "New.\n"}));
    assert_eq!(p.ask(ask_for(&create)).await, Asked::NoApprover);
    assert!(dialog.shown().is_empty(), "class (b) is not the dialog's");

    let overwrite = write(2, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    assert!(matches!(
        p.ask(ask_for(&overwrite)).await,
        Asked::Allowed(_)
    ));
    let delete = write(3, json!({"path": "theirs.md", "delete": true}));
    assert!(matches!(p.ask(ask_for(&delete)).await, Asked::Allowed(_)));
    let shown = dialog.shown();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[0].title(), "Allow write_file?");
    assert_eq!(
        shown[0].receiver,
        "theirs.md in the project's Working Folder: a file of yours, which this overwrites"
    );
    assert_eq!(
        shown[1].receiver,
        "theirs.md in the project's Working Folder: a file of yours, which this deletes"
    );
    let classes: Vec<String> = nodes(&p, WorkKind::Approval)
        .iter()
        .map(|n| n.props["class"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(classes, vec!["b", "c", "c"]);
    // Asking wrote nothing.
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        THEIRS
    );
    assert!(!folder.join("notes").exists());
}

/// Nothing is written without the person's signed yes to exactly that call: none, another call's, or
/// one used already each refuse. A card's yes creates a file, and never overwrites one of the
/// person's: only the dialog's does.
#[tokio::test(flavor = "current_thread")]
async fn nothing_is_written_without_the_approval_its_class_needs() {
    let t = TempDir::new("app-files-approval").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog.clone()));
    let book = HandleBook::default();
    let new = folder.join("notes/new.md");

    let create = write(1, json!({"path": "notes/new.md", "content": "New.\n"}));
    let refused = p
        .tool(create.clone(), &book, None)
        .await
        .expect_err("no approval");
    assert_eq!(refused.problem, "approvals/check-failed");
    assert!(!new.exists(), "nothing was written");

    // A yes to another call does not run this one.
    let other = write(
        1,
        json!({"path": "notes/new.md", "content": "Something else.\n"}),
    );
    let yes = app.approve("ask-1", &other.hash());
    assert!(p.tool(create.clone(), &book, Some(&yes)).await.is_err());
    assert!(!new.exists(), "nothing was written");

    // A card's yes to exactly this call creates the file, once.
    let yes = app.approve("ask-1", &create.hash());
    let made = p
        .tool(create.clone(), &book, Some(&yes))
        .await
        .expect("created");
    // The model is told the change is made and what to do next (S343).
    assert_eq!(
        made.text,
        format!(
            "Created notes/new.md (1 line). {}",
            crate::work::CHANGE_MADE
        )
    );
    assert_eq!(std::fs::read_to_string(&new).expect("new"), "New.\n");
    let again = write(1, json!({"path": "notes/new.md", "content": "New.\n"}));
    assert!(
        p.tool(again, &book, Some(&yes)).await.is_err(),
        "a yes is used once"
    );

    // A card's yes never overwrites or deletes a file of the person's.
    for args in [
        json!({"path": "theirs.md", "content": "Replaced.\n"}),
        json!({"path": "theirs.md", "delete": true}),
    ] {
        let refused = run_on_a_card(&app, &p, &write(2, args))
            .await
            .expect_err("only the dialog allows it");
        assert_eq!(refused.problem, "approvals/not-in-dialog");
        assert_eq!(
            std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
            THEIRS
        );
    }
    // The dialog's yes does.
    let overwrite = write(3, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    let done = run_in_dialog(&p, &overwrite).await.expect("overwritten");
    // The first change to a file of the person's keeps a copy first (S191), and says so.
    assert!(
        done.text.starts_with(&format!(
            "Changed theirs.md (2 lines before, 1 line now). {} A copy of the file as it was is kept first: Backups/theirs (backup ",
            crate::work::CHANGE_MADE
        )),
        "{}",
        done.text
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        "Replaced.\n"
    );
    // "Don't allow" in the dialog signs nothing, so nothing runs.
    let no = FakeDialog::answering(Confirmed::NotAllowed);
    let q = performer(&app, &project, Some(no.clone()));
    std::fs::write(folder.join("theirs.md"), THEIRS).expect("the person's again");
    let asked = q.ask(ask_for(&overwrite)).await;
    assert!(matches!(asked, Asked::Refused(_)), "{asked:?}");
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        THEIRS
    );
}

/// A file is the agent's own while it holds exactly what its last write left: changing it again
/// needs no ask (S190), is kept with what it replaced and can be undone. Once the person has edited
/// it, it is theirs, and overwriting it is class (c).
#[tokio::test(flavor = "current_thread")]
async fn a_file_the_agent_wrote_is_its_own_until_the_person_edits_it() {
    let t = TempDir::new("app-files-own").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog.clone()));

    let create = write(1, json!({"path": "draft.md", "content": "First.\n"}));
    run_on_a_card(&app, &p, &create).await.expect("created");
    let change = write(2, json!({"path": "draft.md", "content": "Second.\n"}));
    let signed = app.approvals().lock().expect("approvals").granted();
    run_unasked(&p, &change).await.expect("changed");
    assert!(dialog.shown().is_empty(), "its own file: nobody is asked");
    assert_eq!(
        app.approvals().lock().expect("approvals").granted(),
        signed + 1,
        "the app's own yes, signed for exactly this call"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("draft.md")).expect("draft"),
        "Second.\n"
    );
    // Still shown, kept with what was there before, and undone.
    let kept = p.changed(EffectId(2)).expect("the change is kept");
    assert!(
        app.undo_change(&project.id, kept.id)
            .expect("undo")
            .restored
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("draft.md")).expect("draft"),
        "First.\n"
    );
    run_unasked(&p, &change).await.expect("changed again");
    // The yes is for that call alone: it runs no other write, and not the same one twice.
    let other = write(
        20,
        json!({"path": "draft.md", "content": "Something else.\n"}),
    );
    let Asked::NoAskNeeded(yes, _) = p.ask(ask_for(&other)).await else {
        panic!("its own file still");
    };
    let wrong = p
        .tool(change.clone(), &HandleBook::default(), Some(&yes))
        .await
        .expect_err("another call's yes");
    assert_eq!(wrong.problem, "approvals/wrong-call");
    // With nobody present the run's list answers, as it did: nothing is given unasked.
    let mut alone = performer(&app, &project, Some(dialog.clone()));
    alone.dialog = Dialog::new(None, Default::default())
        .with_files_on_cards(true)
        .unattended(
            Some(Arc::new(cc_approvals::Allowlist::new())),
            cc_approvals::TurnLevel::Public,
        );
    let unattended = alone.ask(ask_for(&other)).await;
    assert!(matches!(unattended, Asked::Paused(_)), "{unattended:?}");

    // A yes given while the file was the agent's own does not outlive the person's edit: the tool
    // reads the file again before it writes.
    let Asked::NoAskNeeded(stale, _) = p.ask(ask_for(&other)).await else {
        panic!("its own file still");
    };
    // The person edits it: it is theirs now.
    std::fs::write(folder.join("draft.md"), "Second, with my notes.\n").expect("edited");
    let late = p
        .tool(other.clone(), &HandleBook::default(), Some(&stale))
        .await
        .expect_err("theirs since the yes was given");
    assert_eq!(late.problem, "approvals/not-in-dialog");
    let third = write(3, json!({"path": "draft.md", "content": "Third.\n"}));
    assert!(matches!(p.ask(ask_for(&third)).await, Asked::Allowed(_)));
    assert_eq!(dialog.shown().len(), 1, "asked in the dialog");
    let refused = run_on_a_card(&app, &p, &third)
        .await
        .expect_err("a card's yes does not overwrite the person's edit");
    assert_eq!(refused.problem, "approvals/not-in-dialog");
    assert_eq!(
        std::fs::read_to_string(folder.join("draft.md")).expect("draft"),
        "Second, with my notes.\n"
    );
}

/// A file the person supplied stays theirs after the agent wrote over it on their yes in the dialog:
/// in that run and in a later one, a card's yes neither overwrites nor deletes it, and each write is
/// asked in the dialog again. A file the agent created and the person then edited is theirs from
/// then on in the same way. Only a file the agent created, with nothing but its own writes since, is
/// changed with no ask; deleting it asks in the dialog all the same (S190).
#[tokio::test(flavor = "current_thread")]
async fn a_file_of_the_persons_stays_theirs_after_a_write_they_allowed() {
    let t = TempDir::new("app-files-theirs").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog.clone()));
    let theirs = folder.join("theirs.md");
    let book = HandleBook::default();

    let first = write(1, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    run_in_dialog(&p, &first).await.expect("overwritten");
    assert_eq!(dialog.shown().len(), 1);

    // It holds exactly what the agent left, and is still the person's: here and in a later run.
    let mut later = performer(&app, &project, Some(dialog.clone()));
    later.run = "ask-2".into();
    for (q, run) in [(&p, "ask-1"), (&later, "ask-2")] {
        for args in [
            json!({"path": "theirs.md", "content": "Replaced again.\n"}),
            json!({"path": "theirs.md", "delete": true}),
        ] {
            let call = write(2, args);
            let yes = app.approve(run, &call.hash());
            let refused = q
                .tool(call, &book, Some(&yes))
                .await
                .expect_err("only the dialog allows it");
            assert_eq!(refused.problem, "approvals/not-in-dialog", "{run}");
            assert_eq!(
                std::fs::read_to_string(&theirs).expect("theirs"),
                "Replaced.\n"
            );
        }
    }
    let again = write(
        3,
        json!({"path": "theirs.md", "content": "Replaced again.\n"}),
    );
    run_in_dialog(&later, &again)
        .await
        .expect("asked again, and allowed");
    let shown = dialog.shown();
    assert_eq!(shown.len(), 2, "each write over it is asked in the dialog");
    assert_eq!(
        shown[1].receiver,
        "theirs.md in the project's Working Folder: a file of yours, which this overwrites"
    );

    // A file the agent created and the person edited: theirs, also once the agent has written over
    // the edit on their yes.
    let create = write(4, json!({"path": "draft.md", "content": "First.\n"}));
    run_on_a_card(&app, &p, &create).await.expect("created");
    std::fs::write(folder.join("draft.md"), "First, with my notes.\n").expect("edited");
    let over = write(5, json!({"path": "draft.md", "content": "Second.\n"}));
    run_in_dialog(&p, &over).await.expect("overwritten");
    let third = write(6, json!({"path": "draft.md", "content": "Third.\n"}));
    let refused = run_on_a_card(&app, &p, &third)
        .await
        .expect_err("the person had a hand in it");
    assert_eq!(refused.problem, "approvals/not-in-dialog");
    assert_eq!(
        std::fs::read_to_string(folder.join("draft.md")).expect("draft"),
        "Second.\n"
    );

    // Deleted on the person's yes, their file is gone; one the agent then creates at its name is
    // the agent's own: changed with no ask, and deleted only on the dialog's yes, which names it as
    // the Companion's.
    let delete = write(7, json!({"path": "theirs.md", "delete": true}));
    run_in_dialog(&p, &delete).await.expect("deleted");
    let asked = dialog.shown().len();
    let anew = write(8, json!({"path": "theirs.md", "content": "Anew.\n"}));
    run_on_a_card(&app, &p, &anew).await.expect("created");
    let change = write(
        9,
        json!({"path": "theirs.md", "content": "Anew, changed.\n"}),
    );
    run_unasked(&p, &change).await.expect("changed");
    assert_eq!(
        std::fs::read_to_string(&theirs).expect("the agent's"),
        "Anew, changed.\n"
    );
    // Undoing its newest change leaves what its own earlier write left: still its own.
    let changed = p.changed(EffectId(9)).expect("change").id;
    assert!(
        app.undo_change(&project.id, changed)
            .expect("undo")
            .restored
    );
    assert_eq!(dialog.shown().len(), asked, "none of that was the dialog's");
    let remove = write(10, json!({"path": "theirs.md", "delete": true}));
    let on_a_card = run_on_a_card(&app, &p, &remove)
        .await
        .expect_err("no card's yes deletes a file, the agent's own among them");
    assert_eq!(on_a_card.problem, "approvals/not-in-dialog");
    assert!(theirs.exists());
    let removed = run_in_dialog(&p, &remove).await.expect("deleted");
    assert_eq!(
        removed.text,
        format!("Deleted theirs.md. {}", crate::work::CHANGE_MADE)
    );
    assert!(!theirs.exists());
    let shown = dialog.shown();
    assert_eq!(
        shown.len(),
        asked + 1,
        "the deletion was asked in the dialog"
    );
    assert_eq!(
        shown[asked].receiver,
        "theirs.md in the project's Working Folder: a file the Companion made, which this deletes"
    );
}

/// Undo puts back a file's permissions with its bytes: a script the agent wrote over or deleted can
/// be run again once the change is undone, and a write over it leaves it one that can be run. A file
/// of the person's that has the name the copy beside it would take is left as it is.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn undo_puts_back_a_files_permissions_with_its_bytes() {
    use std::os::unix::fs::PermissionsExt;
    const SCRIPT: &str = "#!/bin/sh\necho one\n";
    let t = TempDir::new("app-files-mode").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog.clone()));
    let script = folder.join("run.sh");
    std::fs::write(&script, SCRIPT).expect("script");
    let set = |bits: u32| {
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(bits)).expect("set")
    };
    let mode = || {
        std::fs::metadata(&script)
            .expect("there")
            .permissions()
            .mode()
            & 0o7777
    };
    set(0o755);
    std::fs::write(folder.join("run.sh.restoring"), "the person's own\n").expect("beside");

    let overwrite = write(
        1,
        json!({"path": "run.sh", "content": "#!/bin/sh\necho two\n"}),
    );
    run_in_dialog(&p, &overwrite).await.expect("overwritten");
    assert_eq!(mode(), 0o755, "written over, it can still be run");
    // Its permissions changed since, its bytes not: undo puts both back as they were.
    set(0o600);
    let overwrote = p.changed(EffectId(1)).expect("change").id;
    let undone = app.undo_change(&project.id, overwrote).expect("undo");
    assert!(undone.restored, "{}", undone.words);
    assert_eq!(std::fs::read_to_string(&script).expect("script"), SCRIPT);
    assert_eq!(mode(), 0o755);

    let delete = write(2, json!({"path": "run.sh", "delete": true}));
    run_in_dialog(&p, &delete).await.expect("deleted");
    assert!(!script.exists());
    let deleted = p.changed(EffectId(2)).expect("change").id;
    let undone = app.undo_change(&project.id, deleted).expect("undo");
    assert!(undone.restored, "{}", undone.words);
    assert_eq!(std::fs::read_to_string(&script).expect("script"), SCRIPT);
    assert_eq!(mode(), 0o755, "back as a script that can be run");

    assert_eq!(
        std::fs::read_to_string(folder.join("run.sh.restoring")).expect("beside"),
        "the person's own\n"
    );
    assert!(!folder.join("run.sh.1.restoring").exists());
}

/// Each change is kept with the file's SHA-256 before and after and its diff, handed to the step
/// list once, and is a work-graph action with the same hashes that changed the file, under the yes
/// it ran on.
#[tokio::test(flavor = "current_thread")]
async fn each_change_is_a_work_graph_action_with_its_hashes_and_a_diff() {
    let t = TempDir::new("app-files-change").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog.clone()));

    let overwrite = write(
        7,
        json!({"path": "theirs.md", "content": "The quay lights fail in fog.\nThe pilot asked for two beacons.\n"}),
    );
    run_in_dialog(&p, &overwrite).await.expect("overwritten");
    let before = content_hash(THEIRS.as_bytes());
    let after = content_hash(b"The quay lights fail in fog.\nThe pilot asked for two beacons.\n");

    let change = p.changed(EffectId(7)).expect("the change, for the step");
    assert_eq!(change.path, "theirs.md");
    assert_eq!(change.before.as_deref(), Some(before.as_str()));
    assert_eq!(change.after.as_deref(), Some(after.as_str()));
    assert_eq!(
        change.diff,
        "--- a/theirs.md\n+++ b/theirs.md\n@@ -1,2 +1,2 @@\n The quay lights fail in fog.\n-The pilot asked for beacons.\n+The pilot asked for two beacons.\n"
    );
    assert_eq!(p.changed(EffectId(7)), None, "handed over once");
    assert_eq!(p.changed(EffectId(8)), None, "no other call changed a file");

    let kept = app.file_changes(&project.id, Some("ask-1")).expect("kept");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].id, change.id);
    assert_eq!(kept[0].diff, change.diff);
    assert!(!kept[0].undone);
    assert!(
        app.file_changes(&project.id, Some("ask-2"))
            .expect("kept")
            .is_empty()
    );

    let actions = nodes(&p, WorkKind::Action);
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(actions[0].props["tool"], "write_file");
    assert_eq!(actions[0].props["before"], before.as_str());
    assert_eq!(actions[0].props["after"], after.as_str());
    assert_eq!(actions[0].props["ran"], true);
    let why = app
        .why_changed(&project, &folder.join("theirs.md"))
        .expect("why");
    assert_eq!(why.changes.len(), 1, "the action changed the file");
    assert_eq!(why.changes[0].action.id, actions[0].id);
    assert_eq!(why.changes[0].approvals.len(), 1, "under the dialog's yes");
    assert_eq!(why.changes[0].approvals[0].props["class"], "c");

    // The work graph does not keep the file's text again in each node that names the call: the
    // approval and the action keep its length and its hash, and the change keeps the diff.
    let text = "The quay lights fail in fog.\nThe pilot asked for two beacons.\n";
    let short = format!("({} characters, SHA-256 {after})", text.chars().count());
    assert_eq!(actions[0].props["args"]["content"], short.as_str());
    assert_eq!(actions[0].props["args"]["path"], "theirs.md");
    assert_eq!(
        actions[0].words,
        format!("Ran write_file({})", actions[0].props["args"])
    );
    let yes = &why.changes[0].approvals[0];
    assert_eq!(yes.props["args"]["content"], short.as_str());
    assert_eq!(
        yes.props["allowed"],
        format!("Use write_file with {}.", yes.props["args"])
    );
    {
        let store = p.store.lock().expect("store");
        let (all, edges) = WorkGraph::new(&store)
            .and_then(|w| w.snapshot(&[]))
            .expect("the work graph");
        assert!(all.len() >= 2, "{all:?}");
        let kept = format!("{all:?}{edges:?}");
        assert!(!kept.contains("two beacons"), "{kept}");
    }

    // A write that changes nothing writes nothing and keeps no change.
    let same = write(
        9,
        json!({"path": "theirs.md", "content": "The quay lights fail in fog.\nThe pilot asked for two beacons.\n"}),
    );
    let said = run_in_dialog(&p, &same).await.expect("nothing to do");
    assert_eq!(
        said.text,
        "theirs.md already holds exactly that text; nothing was written."
    );
    assert_eq!(p.changed(EffectId(9)), None);
    assert_eq!(app.file_changes(&project.id, None).expect("kept").len(), 1);

    // A path outside the folder is refused before anything is kept or written.
    let out = write(10, json!({"path": "../escaped.md", "content": "x"}));
    let told = run_on_a_card(&app, &p, &out).await.expect_err("refused");
    assert_eq!(
        told.message,
        "write_file: path must stay inside the project's folder: \"..\" is not allowed."
    );
    assert!(!t.path().join("escaped.md").exists());
    assert_eq!(app.file_changes(&project.id, None).expect("kept").len(), 1);
}

/// Undo puts a file back as it was before the agent's change: a file it created is removed, one it
/// overwrote holds the person's bytes again, and one it deleted is back. A change is undone once, and
/// the undo is kept as a change to the file too.
#[tokio::test(flavor = "current_thread")]
async fn undo_restores_a_create_an_overwrite_and_a_delete() {
    let t = TempDir::new("app-files-undo").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog.clone()));
    let theirs = folder.join("theirs.md");

    let create = write(1, json!({"path": "notes/new.md", "content": "New.\n"}));
    run_on_a_card(&app, &p, &create).await.expect("created");
    let created = p.changed(EffectId(1)).expect("change").id;
    let undone = app.undo_change(&project.id, created).expect("undo");
    assert!(undone.restored, "{}", undone.words);
    assert_eq!(
        undone.words,
        "Undone: notes/new.md, which the agent created, was removed."
    );
    assert!(undone.change.undone);
    assert!(!folder.join("notes/new.md").exists());

    let overwrite = write(2, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    run_in_dialog(&p, &overwrite).await.expect("overwritten");
    let overwrote = p.changed(EffectId(2)).expect("change").id;
    assert_eq!(
        std::fs::read_to_string(&theirs).expect("theirs"),
        "Replaced.\n"
    );
    let undone = app.undo_change(&project.id, overwrote).expect("undo");
    assert!(undone.restored, "{}", undone.words);
    assert_eq!(
        undone.words,
        "Undone: theirs.md is as it was before the agent changed it."
    );
    assert_eq!(std::fs::read_to_string(&theirs).expect("theirs"), THEIRS);
    assert!(!folder.join("theirs.md.restoring").exists());

    // Undone once: asking again touches nothing and says so.
    let again = app.undo_change(&project.id, overwrote).expect("undo");
    assert!(!again.restored);
    assert_eq!(again.words, "The change to theirs.md was already undone.");
    assert_eq!(std::fs::read_to_string(&theirs).expect("theirs"), THEIRS);

    let delete = write(3, json!({"path": "theirs.md", "delete": true}));
    run_in_dialog(&p, &delete).await.expect("deleted");
    let deleted = p.changed(EffectId(3)).expect("change").id;
    assert!(!theirs.exists());
    let undone = app.undo_change(&project.id, deleted).expect("undo");
    assert!(undone.restored, "{}", undone.words);
    assert_eq!(
        undone.words,
        "Undone: theirs.md is back as it was before the agent deleted it."
    );
    assert_eq!(std::fs::read_to_string(&theirs).expect("theirs"), THEIRS);

    // Each write and each undo changed the file: "why did you change this file?" tells of all four.
    let why = app.why_changed(&project, &theirs).expect("why");
    let words: Vec<&str> = why
        .changes
        .iter()
        .map(|c| c.action.words.as_str())
        .collect();
    assert_eq!(why.changes.len(), 4, "{words:?}");
    assert_eq!(words[1], "Undid the agent's change to theirs.md");
    assert_eq!(words[3], "Undid the agent's change to theirs.md");
    let kept = app.file_changes(&project.id, None).expect("kept");
    assert!(kept.iter().all(|c| c.undone), "{kept:?}");
    // No change by that number: said, not guessed at.
    let none = app
        .undo_change(&project.id, 999)
        .expect_err("no such change");
    assert_eq!(none.entry().problem, "changes/no-such-change");
}

/// Undo never loses what a file holds now: one edited since the agent's write, one that has gone, and
/// one that is there again after the agent deleted it are each left exactly as they are, and the
/// person is told why.
#[tokio::test(flavor = "current_thread")]
async fn undo_is_refused_once_the_file_has_changed_since_and_says_so() {
    let t = TempDir::new("app-files-undo-refused").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog.clone()));
    let theirs = folder.join("theirs.md");

    let overwrite = write(1, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    run_in_dialog(&p, &overwrite).await.expect("overwritten");
    let overwrote = p.changed(EffectId(1)).expect("change").id;
    std::fs::write(&theirs, "Replaced.\nAnd a line of my own.\n").expect("edited since");
    let refused = app.undo_change(&project.id, overwrote).expect("answered");
    assert!(!refused.restored);
    assert_eq!(
        refused.words,
        "theirs.md has changed since the agent wrote it, so it was not undone: undoing would lose what it holds now."
    );
    assert!(!refused.change.undone);
    assert_eq!(
        std::fs::read_to_string(&theirs).expect("theirs"),
        "Replaced.\nAnd a line of my own.\n"
    );
    // Put back exactly as the agent left it, it can be undone after all.
    std::fs::write(&theirs, "Replaced.\n").expect("as the agent left it");
    assert!(
        app.undo_change(&project.id, overwrote)
            .expect("undo")
            .restored
    );
    assert_eq!(std::fs::read_to_string(&theirs).expect("theirs"), THEIRS);

    let create = write(2, json!({"path": "new.md", "content": "New.\n"}));
    run_on_a_card(&app, &p, &create).await.expect("created");
    let created = p.changed(EffectId(2)).expect("change").id;
    std::fs::remove_file(folder.join("new.md")).expect("the person removed it");
    let refused = app.undo_change(&project.id, created).expect("answered");
    assert!(!refused.restored);
    assert_eq!(
        refused.words,
        "new.md is no longer there, so the agent's change to it was not undone."
    );

    let delete = write(3, json!({"path": "theirs.md", "delete": true}));
    run_in_dialog(&p, &delete).await.expect("deleted");
    let deleted = p.changed(EffectId(3)).expect("change").id;
    std::fs::write(&theirs, "Written afresh.\n").expect("there again");
    let refused = app.undo_change(&project.id, deleted).expect("answered");
    assert!(!refused.restored);
    assert_eq!(
        refused.words,
        "theirs.md is there again since the agent deleted it, so it was not put back: that would overwrite what it holds now."
    );
    assert_eq!(
        std::fs::read_to_string(&theirs).expect("theirs"),
        "Written afresh.\n"
    );
}

/// What the app's own ask did with the file tools: its outcome, its frames, what the dialog showed and
/// what the model was told in its first chat.
struct Asking {
    app: App,
    project: cc_store::ProjectEntry,
    folder: PathBuf,
    outcome: Outcome,
    frames: Vec<Frame>,
    shown: Vec<Confirmation>,
    plan_prompt: String,
}

/// The app's own ask over a copy of the demo folder, mapped, with the file tools offered or not, on a
/// signed allowlist or with the shell's dialog answering Allow. The model plans, asks for `write_file`
/// with `args`, then answers.
async fn ask_to_write(
    t: &TempDir,
    files: bool,
    list: Option<cc_approvals::Allowlist>,
    args: Value,
) -> Asking {
    ask_to_write_on(t, files, list, None, args).await
}

/// [`ask_to_write`], with the window's approval card `card`, if any, answering its class (b) asks (S190).
async fn ask_to_write_on(
    t: &TempDir,
    files: bool,
    list: Option<cc_approvals::Allowlist>,
    card: Option<Arc<dyn crate::Card>>,
    args: Value,
) -> Asking {
    let call = json!({"step": "call_tools", "calls": [
        {"name": "write_file", "args": args, "why": "keep the note the person asked for"}
    ]});
    ask_in_steps(t, files, list, card, vec![call.to_string()]).await
}

/// [`ask_to_write`], with the model's steps between its plan and its answer given as `steps`.
async fn ask_in_steps(
    t: &TempDir,
    files: bool,
    list: Option<cc_approvals::Allowlist>,
    card: Option<Arc<dyn crate::Card>>,
    steps: Vec<String>,
) -> Asking {
    // These tests are of the parked way of asking, the list and a new file on a card (ADR 0124); the
    // way built now is tested at the end of this file.
    let parked = Way {
        task: "Write a note of the storm damage.",
        parked: true,
        sure: None,
    };
    ask_in_steps_as(t, files, list, card, steps, parked).await
}

/// How an ask through the app is made: the person's words, whether files are asked about the parked
/// way, and how sure System One is that the task asks for a file (none: no decision model).
struct Way {
    task: &'static str,
    parked: bool,
    sure: Option<f64>,
}

async fn ask_in_steps_as(
    t: &TempDir,
    files: bool,
    list: Option<cc_approvals::Allowlist>,
    card: Option<Arc<dyn crate::Card>>,
    steps: Vec<String>,
    way: Way,
) -> Asking {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let app = app.with_confirm(dialog.clone());
    let app = match way.parked {
        true => app.with_file_asks_on_cards(),
        false => app,
    };
    let app = if files { app.with_file_tools() } else { app };
    let app = match list {
        Some(list) => app.with_allowlist(list),
        None => app,
    };
    let app = match card {
        Some(card) => app.with_card(card),
        None => app,
    };
    app.add_host(&stub.url(), true, |_| {}).await.expect("host");
    let folder = demo_in(t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    // The decision model joins after the map, to say only whether the task asks for a file.
    let _s1 = match way.sure {
        Some(sure) => {
            let s1 = super::system_one_host(
                "pplx-decider-flash:4b",
                json!({"file": {"type": "noul", "noul": sure}}),
            )
            .await;
            app.add_host(&s1.url(), true, |_| {}).await.expect("s1");
            Some(s1)
        }
        None => None,
    };
    let project = app.projects().expect("list").remove(0);
    let routes = app.routes(app.ask_level(&project)).await.expect("routes");
    let before = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .count();
    let plan = r#"{"approach":"Write the note.","look_for":["the note"],"tools":["write_file"]}"#;
    let answer = r#"{"step":"final_answer","claims":[],"caveats":["The note is written."]}"#;
    for reply in std::iter::once(plan.to_string())
        .chain(steps)
        .chain(std::iter::once(answer.to_string()))
    {
        stub.script_chat(ChatScript::answer(&reply));
    }
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &project,
            way.task,
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let plan_prompt = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .nth(before)
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .unwrap_or_default();
    Asking {
        app,
        project,
        folder,
        outcome: asked.outcome,
        frames,
        shown: dialog.shown(),
        plan_prompt,
    }
}

/// Through the app's own ask, with the file tools offered: a write over a file of the person's is
/// asked in the shell's dialog, its yes writes the file, the step list is sent the change with its
/// diff, and Undo then puts the person's file back byte for byte.
#[tokio::test(flavor = "current_thread")]
async fn a_question_offered_the_file_tools_asks_in_the_dialog_writes_and_can_be_undone() {
    let t = TempDir::new("app-files-ask").expect("temp");
    let ran = ask_to_write(
        &t,
        true,
        None,
        json!({"path": "04-harbour-cafe-notice.txt", "content": "Closed for repairs.\n"}),
    )
    .await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    assert!(
        ran.plan_prompt.contains("write_file"),
        "offered in the plan"
    );
    assert!(ran.plan_prompt.contains("read_file"), "offered in the plan");
    assert_eq!(ran.shown.len(), 1, "asked once, in the dialog");
    assert_eq!(
        ran.shown[0].receiver,
        "04-harbour-cafe-notice.txt in the project's Working Folder: a file of yours, which this overwrites"
    );
    let file = ran.folder.join("04-harbour-cafe-notice.txt");
    assert_eq!(
        std::fs::read_to_string(&file).expect("notice"),
        "Closed for repairs.\n"
    );
    let changes: Vec<&cc_core::FileChange> = ran
        .frames
        .iter()
        .filter_map(|f| match f {
            Frame::Changed { change, .. } => Some(change),
            _ => None,
        })
        .collect();
    assert_eq!(changes.len(), 1, "the step list is sent the change");
    assert_eq!(changes[0].path, "04-harbour-cafe-notice.txt");
    assert!(
        changes[0].diff.contains("\n+Closed for repairs.\n"),
        "{}",
        changes[0].diff
    );
    // The step that asked for the write, the approval and the action name the call without its text.
    {
        let store = ran.app.open_project(&ran.project.id).expect("open");
        let (all, edges) = WorkGraph::new(&store)
            .and_then(|w| w.snapshot(&[]))
            .expect("the work graph");
        assert!(
            all.iter()
                .any(|n| n.kind == WorkKind::Action && n.props["tool"] == "write_file"),
            "{all:?}"
        );
        let kept = format!("{all:?}{edges:?}");
        assert!(!kept.contains("Closed for repairs"), "{kept}");
    }
    let theirs = std::fs::read(demo_folder().join("04-harbour-cafe-notice.txt")).expect("sample");
    let undone = ran
        .app
        .undo_change(&ran.project.id, changes[0].id)
        .expect("undo");
    assert!(undone.restored, "{}", undone.words);
    assert_eq!(std::fs::read(&file).expect("notice"), theirs);
}

/// An app not opened with the file tools offers a question neither, and a model that asks for one
/// anyway is corrected: nothing is asked and nothing is written.
#[tokio::test(flavor = "current_thread")]
async fn a_question_is_not_offered_the_file_tools_unless_the_app_was_opened_with_them() {
    let t = TempDir::new("app-files-ask-off").expect("temp");
    let ran = ask_to_write(
        &t,
        false,
        None,
        json!({"path": "note.md", "content": "A note.\n"}),
    )
    .await;
    assert!(!ran.plan_prompt.contains("write_file"), "not offered");
    assert!(!ran.plan_prompt.contains("read_file"), "not offered");
    assert!(ran.shown.is_empty(), "nothing was asked");
    assert!(!ran.folder.join("note.md").exists(), "nothing was written");
    assert!(
        !ran.frames
            .iter()
            .any(|f| matches!(f, Frame::Changed { .. })),
        "no change"
    );
}

/// With nobody present, on a signed allowlist: a write the list fixes in full creates its file on the
/// list's yes; one that would overwrite a file of the person's is class (c), which no list allows, so
/// the run pauses for the person and the file is as it was.
#[tokio::test(flavor = "current_thread")]
async fn an_unattended_run_creates_a_listed_file_and_never_overwrites_the_persons() {
    let entry = |args: &Value| cc_approvals::AllowEntry {
        tool: WRITE_FILE.into(),
        host: cc_approvals::LOCAL_HOST.into(),
        args: args.clone(),
    };
    let class = crate::tool_class(WRITE_FILE).expect("one of the app's own tools");
    assert_eq!(class, cc_approvals::ApprovalClass::B);
    assert_eq!(
        crate::tool_class(READ_FILE),
        Some(cc_approvals::ApprovalClass::A)
    );

    let t = TempDir::new("app-files-listed").expect("temp");
    let create = json!({"path": "notes/storm.md", "content": "The roof leaked.\n"});
    let mut list = cc_approvals::Allowlist::new();
    list.add(entry(&create), class).expect("added");
    let ran = ask_to_write(&t, true, Some(list), create).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    assert!(ran.shown.is_empty(), "no dialog opens with nobody present");
    assert_eq!(
        std::fs::read_to_string(ran.folder.join("notes/storm.md")).expect("created"),
        "The roof leaked.\n"
    );

    let t = TempDir::new("app-files-listed-theirs").expect("temp");
    let overwrite =
        json!({"path": "04-harbour-cafe-notice.txt", "content": "Closed for repairs.\n"});
    let mut list = cc_approvals::Allowlist::new();
    list.add(entry(&overwrite), class).expect("added");
    let ran = ask_to_write(&t, true, Some(list), overwrite).await;
    let Outcome::NeedsApproval {
        ref tool,
        paused: Some(ref why),
        ..
    } = ran.outcome
    else {
        panic!("paused: {:?}", ran.outcome);
    };
    assert_eq!(tool, WRITE_FILE);
    assert!(
        why.contains("only you can allow it, in the app's own dialog"),
        "{why}"
    );
    assert_eq!(
        std::fs::read(ran.folder.join("04-harbour-cafe-notice.txt")).expect("notice"),
        std::fs::read(demo_folder().join("04-harbour-cafe-notice.txt")).expect("sample"),
        "the person's file is as it was"
    );
    assert!(
        ran.app
            .file_changes(&ran.project.id, None)
            .expect("kept")
            .is_empty()
    );
}

/// S191: the agent's first change to a file of the person's keeps one copy of it first, in `Backups`
/// beside it, and says so; a later change makes no second copy; a file the agent made itself gets none.
#[tokio::test(flavor = "current_thread")]
async fn the_first_change_to_a_file_of_the_persons_keeps_one_backup_first() {
    let t = TempDir::new("app-files-backup").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog));
    let backups = |folder: &Path| -> Vec<String> {
        std::fs::read_dir(folder.join(crate::working::BACKUPS))
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    };

    let first = write(1, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    let out = run_in_dialog(&p, &first).await.expect("written");
    let kept = backups(&folder);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(
        kept[0].starts_with("theirs (backup ") && kept[0].ends_with(").md"),
        "{kept:?}"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join(crate::working::BACKUPS).join(&kept[0])).expect("copy"),
        THEIRS,
        "the copy is the file as it was"
    );
    assert!(
        out.text.contains(&format!(
            "A copy of the file as it was is kept first: Backups/{}.",
            kept[0]
        )),
        "{}",
        out.text
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        "Replaced.\n"
    );

    // A second change to it makes no second copy.
    let second = write(2, json!({"path": "theirs.md", "content": "Again.\n"}));
    run_in_dialog(&p, &second).await.expect("written");
    assert_eq!(backups(&folder).len(), 1);

    // A file the agent made itself gets none, now or when it changes it again.
    let made = write(3, json!({"path": "mine.md", "content": "Mine.\n"}));
    run_on_a_card(&app, &p, &made).await.expect("created");
    let again = write(4, json!({"path": "mine.md", "content": "Mine, again.\n"}));
    run_on_a_card(&app, &p, &again).await.expect("changed");
    assert_eq!(backups(&folder).len(), 1);

    // A file in a folder has its copy in that folder's Backups, and is told where it is (S352).
    std::fs::create_dir_all(folder.join("notes")).expect("dir");
    std::fs::write(folder.join("notes/log.md"), "One row.\n").expect("theirs, in a folder");
    let below = write(5, json!({"path": "notes/log.md", "content": "Two rows.\n"}));
    let out = run_in_dialog(&p, &below).await.expect("written");
    let kept_below = backups(&folder.join("notes"));
    assert_eq!(kept_below.len(), 1, "{kept_below:?}");
    assert!(
        out.text.contains(&format!(
            "A copy of the file as it was is kept first: notes/Backups/{}.",
            kept_below[0]
        )),
        "{}",
        out.text
    );
    assert_eq!(backups(&folder).len(), 1, "none beside the folder itself");

    // A Backups folder is never mapped, wherever it is.
    app.map(&project, |_| {}).expect("mapped");
    let store = app.open_project(&project.id).expect("store");
    assert!(
        cc_ingest::documents(&store)
            .expect("docs")
            .iter()
            .all(|d| !d.path.contains("Backups")),
    );
}

/// S191: the Companion's first change to the Working Document keeps one copy of it as saved; the next
/// change keeps none.
#[test]
fn the_working_document_is_backed_up_once_at_the_companions_first_change() {
    let t = TempDir::new("app-files-working-backup").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let doc = app
        .create_working_document(&project.id, "Report", None)
        .expect("created");
    let first = app
        .back_up_working_document(&project.id)
        .expect("backed up")
        .expect("a copy");
    assert_eq!(
        first.parent(),
        Some(
            folder
                .canonicalize()
                .expect("real")
                .join("Backups")
                .as_path()
        )
    );
    assert_eq!(
        std::fs::read(&first).expect("copy"),
        std::fs::read(&doc.document.path).expect("doc")
    );
    assert_eq!(
        app.back_up_working_document(&project.id).expect("asked"),
        None
    );
}

/// S190: a class (b) call of a run in the window is answered on the window's card. "Allow once" is
/// signed for exactly that call in that run: it runs the call once, a replay is refused, and it runs
/// no other call. A call that cannot be taken back is never put on the card: it goes to the dialog.
#[tokio::test(flavor = "current_thread")]
async fn a_class_b_call_is_answered_on_the_windows_card_and_its_yes_runs_it_once() {
    let t = TempDir::new("app-files-card").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let card = FakeCard::answering(Confirmed::Allowed);
    let mut p = performer(&app, &project, Some(dialog.clone()));
    // With no card, as in the headless command, nobody is there to answer.
    let create = write(1, json!({"path": "notes.md", "content": "First.\n"}));
    assert_eq!(p.ask(ask_for(&create)).await, Asked::NoApprover);
    p.dialog = Dialog::new(Some(dialog.clone()), Default::default())
        .with_files_on_cards(true)
        .with_card(Some(card.clone()), &project.id);

    let Asked::Allowed(yes) = p.ask(ask_for(&create)).await else {
        panic!("the card allows it");
    };
    assert_eq!(
        card.shown(),
        vec![crate::CardAsk {
            project: project.id.clone(),
            run: "ask-1".into(),
            effect: 1,
            tool: WRITE_FILE.into(),
            words: format!("Use write_file with {}.", create.args),
            receiver: create.receiver(),
        }]
    );
    assert!(dialog.shown().is_empty(), "a card's ask opens no dialog");
    let book = HandleBook::default();
    p.tool(create.clone(), &book, Some(&yes))
        .await
        .expect("created");
    assert_eq!(
        std::fs::read_to_string(folder.join("notes.md")).expect("notes"),
        "First.\n"
    );
    // Once: the same yes does not run the call again, nor another call.
    std::fs::remove_file(folder.join("notes.md")).expect("removed by the person");
    let replayed = p
        .tool(create.clone(), &book, Some(&yes))
        .await
        .expect_err("used");
    assert_eq!(replayed.problem, "approvals/already-used");
    let other = write(2, json!({"path": "other.md", "content": "Other.\n"}));
    let Asked::Allowed(second) = p.ask(ask_for(&other)).await else {
        panic!("the card allows it");
    };
    let wrong = p
        .tool(create.clone(), &book, Some(&second))
        .await
        .expect_err("another call's yes");
    assert_eq!(wrong.problem, "approvals/wrong-call");
    assert!(!folder.join("notes.md").exists());

    // Overwriting the person's file and deleting any file are asked in the dialog, never on the card.
    let shown = card.shown().len();
    let over = write(3, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    assert!(matches!(p.ask(ask_for(&over)).await, Asked::Allowed(_)));
    assert_eq!(card.shown().len(), shown);
    assert_eq!(dialog.shown().len(), 1);
}

/// S190: "Don't allow", a card left past its time and a card that cannot be shown each sign nothing,
/// write nothing, and say so in the words the step shows.
#[tokio::test(flavor = "current_thread")]
async fn a_card_refused_left_or_failed_writes_nothing_and_says_so() {
    let t = TempDir::new("app-files-card-no").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let create = write(1, json!({"path": "notes.md", "content": "First.\n"}));
    let signed = app.approvals().lock().expect("approvals").granted();
    for (card, said) in [
        (FakeCard::answering(Confirmed::NotAllowed), "Not allowed"),
        (
            FakeCard::answering(Confirmed::Failed("the window closed".into())),
            "The approval could not be checked, so it was refused",
        ),
        (FakeCard::left(), "Expired"),
    ] {
        let mut p = performer(&app, &project, None);
        p.dialog = Dialog::new(None, Default::default())
            .with_files_on_cards(true)
            .with_card(Some(card.clone()), &project.id)
            .card_waiting(std::time::Duration::from_millis(20));
        assert_eq!(
            p.ask(ask_for(&create)).await,
            Asked::Refused(said.to_string()),
            "{said}"
        );
        assert_eq!(card.shown().len(), 1);
        // With no yes there is no approval to run it on.
        let refused = p
            .tool(create.clone(), &HandleBook::default(), None)
            .await
            .expect_err("no approval");
        assert_eq!(refused.problem, "approvals/check-failed");
    }
    assert!(!folder.join("notes.md").exists());
    assert_eq!(app.approvals().lock().expect("approvals").granted(), signed);
    assert!(
        app.file_changes(&project.id, None)
            .expect("kept")
            .is_empty(),
        "nothing was changed"
    );
}

/// S190: a run in the window that creates a file asks on the window's card, not in the dialog. On
/// "Allow once" the file is written, shown as a change and kept; on "Don't allow" nothing is written,
/// the step says "Not allowed" and the model is told, so the run goes on to its answer.
#[tokio::test(flavor = "current_thread")]
async fn a_run_that_creates_a_file_is_answered_on_the_card() {
    let create = json!({"path": "notes/storm.md", "content": "The roof leaked.\n"});
    let noted = |frames: &[Frame]| -> Vec<String> {
        frames
            .iter()
            .filter_map(|f| match f {
                Frame::Noted { words } => Some(words.clone()),
                _ => None,
            })
            .collect()
    };

    let t = TempDir::new("app-files-run-card").expect("temp");
    let yes = FakeCard::answering(Confirmed::Allowed);
    let ran = ask_to_write_on(&t, true, None, Some(yes.clone()), create.clone()).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    assert!(ran.shown.is_empty(), "no dialog for a new file");
    let asked = yes.shown();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].tool, WRITE_FILE);
    assert_eq!(asked[0].project, ran.project.id);
    assert!(ran.frames.iter().any(
        |f| matches!(f, Frame::ApprovalNeeded { effect, tool, .. } if tool == WRITE_FILE && effect.0 == asked[0].effect)
    ));
    assert_eq!(
        std::fs::read_to_string(ran.folder.join("notes/storm.md")).expect("created"),
        "The roof leaked.\n"
    );
    assert!(
        ran.frames
            .iter()
            .any(|f| matches!(f, Frame::Changed { .. }))
    );
    assert_eq!(
        ran.app
            .file_changes(&ran.project.id, None)
            .expect("kept")
            .len(),
        1
    );

    let t = TempDir::new("app-files-run-card-no").expect("temp");
    let no = FakeCard::answering(Confirmed::NotAllowed);
    let ran = ask_to_write_on(&t, true, None, Some(no.clone()), create).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "the run goes on: {:?}",
        ran.outcome
    );
    assert_eq!(no.shown().len(), 1);
    assert!(!ran.folder.join("notes/storm.md").exists());
    assert!(
        noted(&ran.frames).contains(&"Not allowed.".to_string()),
        "{:?}",
        noted(&ran.frames)
    );
    assert!(
        ran.app
            .file_changes(&ran.project.id, None)
            .expect("kept")
            .is_empty()
    );
}

/// A `state_changes` call for `changes`, each a path and what is done to it.
fn state(id: u32, changes: Value) -> ToolCall {
    ToolCall {
        id: EffectId(id),
        name: STATE_CHANGES.into(),
        args: json!({ "changes": changes }),
    }
}

/// A performer offered the file tools with the list, its asks answered by `dialog` and on `card`.
fn listing(
    app: &App,
    project: &cc_store::ProjectEntry,
    dialog: &Arc<FakeDialog>,
    card: &Arc<FakeCard>,
) -> crate::work::AppPerformer {
    let mut p = performer_asking(
        app,
        project,
        Some(dialog.clone()),
        &[WRITE_FILE, STATE_CHANGES],
    );
    p.dialog = Dialog::new(Some(dialog.clone()), Default::default())
        .with_files_on_cards(true)
        .with_card(Some(card.clone()), &project.id);
    p
}

/// Makes `call` under the list the person allowed: no further ask, the app's own yes.
async fn run_listed(
    p: &crate::work::AppPerformer,
    call: &ToolCall,
) -> std::result::Result<cc_tools::ToolResult, cc_core::Failure> {
    let asked = p.ask(ask_for(call)).await;
    let Asked::NoAskNeeded(yes, why) = asked else {
        panic!("it is on the list, not {asked:?}");
    };
    assert_eq!(why, "it is on the list of changes you allowed");
    p.tool(call.clone(), &HandleBook::default(), Some(&yes))
        .await
}

/// S190: a task states the files it will create or change, the person allows the list once on one
/// card, and each listed change then runs with no further ask, a file of theirs replaced among them,
/// once. A write off the list asks again, and so does a second write to a listed file.
#[tokio::test(flavor = "current_thread")]
async fn one_yes_covers_exactly_the_list_of_changes_and_each_once() {
    let t = TempDir::new("app-files-list").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let card = FakeCard::answering(Confirmed::Allowed);
    let p = listing(&app, &project, &dialog, &card);
    let book = HandleBook::default();

    let list = state(
        1,
        json!([
            {"path": "notes/plan.md", "does": "create"},
            {"path": "theirs.md", "does": "change"}
        ]),
    );
    // Without the card's yes the list is not kept: nothing is covered.
    let unasked = p.tool(list.clone(), &book, None).await.expect_err("no yes");
    assert_eq!(unasked.problem, "approvals/check-failed");
    let create = write(
        2,
        json!({"path": "notes/plan.md", "content": "The plan.\n"}),
    );
    assert!(matches!(p.ask(ask_for(&create)).await, Asked::Allowed(_)));
    assert_eq!(card.shown().len(), 1, "asked on its own card: no list yet");

    // The list is asked once, on the card, and its yes is for the list alone.
    let Asked::Allowed(yes) = p.ask(ask_for(&list)).await else {
        panic!("the card allows the list");
    };
    assert_eq!(card.shown().len(), 2);
    assert_eq!(card.shown()[1].tool, STATE_CHANGES);
    assert_eq!(
        card.shown()[1].receiver,
        "files in the project's Working Folder"
    );
    let said = p.tool(list.clone(), &book, Some(&yes)).await.expect("kept");
    assert!(
        said.text.contains(
            "The person allowed this list: create notes/plan.md; change theirs.md. Make each now, with change_file"
        ),
        "{}",
        said.text
    );

    // Each listed change runs with no further ask: no card, no dialog.
    run_listed(&p, &create).await.expect("created");
    let over = write(3, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    run_listed(&p, &over).await.expect("their file replaced");
    assert_eq!(card.shown().len(), 2);
    assert!(
        dialog.shown().is_empty(),
        "the list's yes stood in for the dialog"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("notes/plan.md")).expect("plan"),
        "The plan.\n"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        "Replaced.\n"
    );
    // Shown, kept with what was there before, and their file backed up first.
    assert_eq!(app.file_changes(&project.id, None).expect("kept").len(), 2);
    let backups: Vec<_> = std::fs::read_dir(folder.join("Backups"))
        .expect("Backups")
        .filter_map(|e| e.ok())
        .collect();
    assert_eq!(backups.len(), 1, "one backup of the person's file");

    // Once each: a second write over their file is off the list now, and asked in the dialog.
    let again = write(
        4,
        json!({"path": "theirs.md", "content": "Replaced again.\n"}),
    );
    assert!(matches!(p.ask(ask_for(&again)).await, Asked::Allowed(_)));
    assert_eq!(dialog.shown().len(), 1);
    // A file that was never on the list is asked on its own card.
    let other = write(5, json!({"path": "other.md", "content": "Other.\n"}));
    assert!(matches!(p.ask(ask_for(&other)).await, Asked::Allowed(_)));
    assert_eq!(card.shown().len(), 3);
    assert_eq!(card.shown()[2].tool, WRITE_FILE);
    // The list is this run's: another run of the same project has none.
    let mut later = listing(&app, &project, &dialog, &card);
    later.run = "ask-2".into();
    let theirs = write(
        6,
        json!({"path": "notes/plan.md", "content": "Mine now.\n"}),
    );
    std::fs::write(folder.join("notes/plan.md"), "The plan, with my notes.\n").expect("edited");
    assert!(matches!(
        later.ask(ask_for(&theirs)).await,
        Asked::Allowed(_)
    ));
    assert_eq!(
        dialog.shown().len(),
        2,
        "theirs now, and on no list of that run"
    );
}

/// S190: the list covers exactly what it says. A listed change whose file is no longer as the list
/// said is refused, a deletion is asked in the dialog whatever the list says, a list the tool cannot
/// take is never put to the person, and a list the person refused covers nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_list_covers_no_deletion_and_no_change_other_than_the_one_it_states() {
    let t = TempDir::new("app-files-list-exact").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let card = FakeCard::answering(Confirmed::Allowed);
    let p = listing(&app, &project, &dialog, &card);
    let book = HandleBook::default();

    let list = state(
        1,
        json!([
            {"path": "new.md", "does": "create"},
            {"path": "theirs.md", "does": "change"}
        ]),
    );
    let Asked::Allowed(yes) = p.ask(ask_for(&list)).await else {
        panic!("the card allows the list");
    };
    p.tool(list, &book, Some(&yes)).await.expect("kept");

    // Deleting a listed file is not the change the list states: it raises the dialog.
    let delete = write(2, json!({"path": "theirs.md", "delete": true}));
    let asked = p.ask(ask_for(&delete)).await;
    assert!(matches!(asked, Asked::Allowed(_)), "{asked:?}");
    assert_eq!(dialog.shown().len(), 1);
    assert_eq!(
        dialog.shown()[0].receiver,
        "theirs.md in the project's Working Folder: a file of yours, which this deletes"
    );
    assert!(folder.join("theirs.md").exists(), "asked, not yet run");

    // A file listed as created that is there by the time it is written is no longer that change:
    // the app's yes under the list does not write over what the person put there.
    let create = write(3, json!({"path": "new.md", "content": "New.\n"}));
    let Asked::NoAskNeeded(stale, _) = p.ask(ask_for(&create)).await else {
        panic!("it is on the list");
    };
    std::fs::write(folder.join("new.md"), "The person got there first.\n").expect("theirs");
    let refused = p
        .tool(create.clone(), &book, Some(&stale))
        .await
        .expect_err("not the change that was listed");
    assert_eq!(refused.problem, "approvals/wrong-call");
    assert_eq!(
        std::fs::read_to_string(folder.join("new.md")).expect("new"),
        "The person got there first.\n"
    );

    // A list the tool cannot take is the model's to correct, and is never shown.
    let shown = card.shown().len();
    for bad in [
        json!([{"path": "../outside.md", "does": "create"}]),
        json!([{"path": "a.md", "does": "create"}, {"path": "a.md", "does": "change"}]),
        json!([{"path": "theirs.md", "does": "delete"}]),
    ] {
        let asked = p.ask(ask_for(&state(4, bad.clone()))).await;
        assert!(matches!(asked, Asked::Blocked(_)), "{bad}: {asked:?}");
    }
    assert_eq!(card.shown().len(), shown);

    // "Don't allow" on the list keeps no list, and is final for its files (S340): a write to one is
    // told to the model and not asked for again.
    let no = FakeCard::answering(Confirmed::NotAllowed);
    let q = listing(&app, &project, &dialog, &no);
    let refused_list = state(5, json!([{"path": "notes/a.md", "does": "create"}]));
    assert_eq!(
        q.ask(ask_for(&refused_list)).await,
        Asked::Refused("Not allowed".into())
    );
    let a = write(6, json!({"path": "notes/a.md", "content": "A.\n"}));
    assert!(matches!(q.ask(ask_for(&a)).await, Asked::Blocked(_)));
    assert_eq!(no.shown().len(), 1, "the card was shown once, for the list");
    assert!(!folder.join("notes/a.md").exists());

    // With nobody present there is no list: the run's signed allowlist answers, as it did.
    let mut alone = listing(&app, &project, &dialog, &card);
    alone.dialog = Dialog::new(None, Default::default())
        .with_files_on_cards(true)
        .unattended(
            Some(Arc::new(cc_approvals::Allowlist::new())),
            cc_approvals::TurnLevel::Public,
        );
    alone.dialog.list(vec![cc_tools::StatedChange {
        shown: "notes/b.md".into(),
        does: cc_tools::Does::Create,
    }]);
    let b = write(7, json!({"path": "notes/b.md", "content": "B.\n"}));
    let unattended = alone.ask(ask_for(&b)).await;
    assert!(matches!(unattended, Asked::Paused(_)), "{unattended:?}");
}

/// S190: a whole run that states its list and then makes it. The person is asked once, on one card
/// that lists each file and what will be done to it; both files are then written with no further ask,
/// a file of theirs replaced among them, and each change is shown and kept.
#[tokio::test(flavor = "current_thread")]
async fn a_run_states_its_changes_and_is_asked_once_for_all_of_them() {
    let t = TempDir::new("app-files-run-list").expect("temp");
    let card = FakeCard::answering(Confirmed::Allowed);
    let step = |calls: Value| json!({"step": "call_tools", "calls": calls}).to_string();
    let steps = vec![
        step(json!([{"name": "state_changes", "args": {"changes": [
            {"path": "notes/storm.md", "does": "create"},
            {"path": "04-harbour-cafe-notice.txt", "does": "change"}
        ]}, "why": "write the note and bring the notice up to date"}])),
        step(json!([
            {"name": "write_file", "args": {"path": "notes/storm.md", "content": "The roof leaked.\n"}, "why": "the note"},
            {"name": "write_file", "args": {"path": "04-harbour-cafe-notice.txt", "content": "Closed for repairs.\n"}, "why": "the notice"}
        ])),
    ];
    let ran = ask_in_steps(&t, true, None, Some(card.clone()), steps).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    // One card, for the list; no dialog, though a file of the person's was replaced.
    let asked = card.shown();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].tool, STATE_CHANGES);
    assert_eq!(
        asked[0].words,
        "Change these 2 files?\n\u{2022} Create notes/storm.md\n\u{2022} Change 04-harbour-cafe-notice.txt\nWhy: write the note and bring the notice up to date."
    );
    assert!(ran.shown.is_empty());
    assert_eq!(
        std::fs::read_to_string(ran.folder.join("notes/storm.md")).expect("created"),
        "The roof leaked.\n"
    );
    assert_eq!(
        std::fs::read_to_string(ran.folder.join("04-harbour-cafe-notice.txt")).expect("changed"),
        "Closed for repairs.\n"
    );
    let changed = ran
        .frames
        .iter()
        .filter(|f| matches!(f, Frame::Changed { .. }))
        .count();
    assert_eq!(changed, 2, "each change is shown on its step");
    assert_eq!(
        ran.app
            .file_changes(&ran.project.id, None)
            .expect("kept")
            .len(),
        2
    );
    assert!(
        ran.folder.join("Backups").is_dir(),
        "their file was backed up first"
    );
}

/// S338: a Wiki page, a file in the Working Folder, is read whole and rewritten only on the person's
/// yes in the dialog; rewritten, it is indexed at once as theirs, and kept as a copy when a map writes
/// the page again.
#[tokio::test(flavor = "current_thread")]
async fn a_wiki_page_is_read_whole_rewritten_on_the_persons_yes_and_indexed_at_once_as_theirs() {
    let t = TempDir::new("app-files-wiki").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let page = |body: &str| cc_codex::Page {
        path: "entities/ada.md".into(),
        title: "Ada".into(),
        description: "Who Ada is.".into(),
        body_md: body.into(),
        written_by_run: "map-1".into(),
        as_of: "map-1".into(),
        ..cc_codex::Page::default()
    };
    {
        // The project keeps its Wiki as a folder, with one page a map wrote.
        let store = app.open_project(&project.id).expect("open");
        crate::wiki_folder::start(&store).expect("started");
        cc_codex::Codex::new(&store)
            .expect("codex")
            .at("2026-11-30T01:00:00Z")
            .write(cc_codex::Writer::Wiki, &page("Ada signed the memo.\n"))
            .expect("page");
    }
    let file = folder.join("wiki/entities/ada.md");
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog.clone()));

    // Read whole: all of the file as it is, front matter and all, in one reply.
    let whole = p
        .tool(
            read(json!({"path": "wiki/entities/ada.md", "whole": true})),
            &HandleBook::default(),
            None,
        )
        .await
        .expect("read")
        .text;
    assert!(
        whole.starts_with("wiki/entities/ada.md, the whole file, "),
        "{whole}"
    );
    assert!(whole.contains("title: \"Ada\"") && whole.contains("Ada signed the memo."));

    // Rewritten: the page is no file of the agent's own, so the dialog asks, naming it, and its yes
    // writes the whole new text.
    let rewritten = "# Ada\n\nAda signed the memo on a Tuesday.\n";
    let call = write(
        1,
        json!({"path": "wiki/entities/ada.md", "content": rewritten}),
    );
    run_in_dialog(&p, &call).await.expect("written");
    let shown = dialog.shown();
    assert_eq!(shown.len(), 1);
    assert_eq!(
        shown[0].receiver,
        "wiki/entities/ada.md in the project's Working Folder: a file of yours, which this overwrites"
    );
    assert_eq!(std::fs::read_to_string(&file).expect("file"), rewritten);
    drop(p);

    // The Wiki lists and finds it at once, as the person's; when a map writes the page again, its page
    // takes that place and theirs is kept as a copy.
    let store = app.open_project(&project.id).expect("open");
    let codex = cc_codex::Codex::new(&store)
        .expect("codex")
        .at("2026-11-30T02:00:00Z");
    let now = codex.page("entities/ada.md").expect("read").expect("page");
    assert_eq!(now.body_md, rewritten);
    assert!(codex.is_the_persons("entities/ada.md").expect("whose"));
    assert_eq!(codex.search("Tuesday", 5).expect("search").len(), 1);
    codex
        .write(cc_codex::Writer::Wiki, &page("Ada signed three memos.\n"))
        .expect("written over");
    assert!(
        std::fs::read_to_string(&file)
            .expect("file")
            .ends_with("Ada signed three memos.\n")
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("Backups/wiki/entities/ada.md")).expect("the copy"),
        rewritten
    );
}

/// S340: a change the person did not allow is not asked for again in that task. The dialog's no, and a
/// list left on its card to expire, are each final for their files: a later write to one of them is
/// told to the model and never shown to the person; a change to another file is still asked.
#[tokio::test(flavor = "current_thread")]
async fn a_change_the_person_did_not_allow_is_not_asked_for_again_in_that_task() {
    let t = TempDir::new("app-files-first-no").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    std::fs::write(folder.join("other.md"), "Another file of theirs.\n").expect("other");
    let dialog = FakeDialog::answering(Confirmed::NotAllowed);
    let card = FakeCard::left();
    let mut p = listing(&app, &project, &dialog, &card);
    p.dialog = Dialog::new(Some(dialog.clone()), Default::default())
        .with_files_on_cards(true)
        .with_card(Some(card.clone()), &project.id)
        .card_waiting(std::time::Duration::from_millis(20));

    // The dialog's no to a write over a file of theirs.
    let overwrite = write(1, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    assert!(matches!(
        p.ask(ask_for(&overwrite)).await,
        Asked::Refused(_)
    ));
    assert_eq!(dialog.shown().len(), 1);
    // The same file again, in other words: not asked, and the model is told why.
    let again = write(
        2,
        json!({"path": "theirs.md", "content": "Replaced, differently.\n"}),
    );
    assert_eq!(
        p.ask(ask_for(&again)).await,
        Asked::Blocked(
            "a change to theirs.md was not allowed earlier in this task, and is not asked for again. Deliver the result without it, and say the file was not changed"
                .to_string()
        )
    );
    assert_eq!(dialog.shown().len(), 1, "the dialog did not open again");
    // Nor is a list that names it put on the card.
    let list = state(3, json!([{"path": "theirs.md", "does": "change"}]));
    assert!(matches!(p.ask(ask_for(&list)).await, Asked::Blocked(_)));
    assert!(card.shown().is_empty());
    // A change to another file is still asked.
    let other = write(4, json!({"path": "other.md", "content": "Replaced.\n"}));
    assert!(matches!(p.ask(ask_for(&other)).await, Asked::Refused(_)));
    assert_eq!(dialog.shown().len(), 2);

    // A list left on its card to expire is a no for each file it names.
    let unanswered = state(5, json!([{"path": "notes/new.md", "does": "create"}]));
    assert_eq!(
        p.ask(ask_for(&unanswered)).await,
        Asked::Refused("Expired".to_string())
    );
    assert_eq!(card.shown().len(), 1);
    let create = write(6, json!({"path": "notes/new.md", "content": "New.\n"}));
    assert!(matches!(p.ask(ask_for(&create)).await, Asked::Blocked(_)));
    assert_eq!(card.shown().len(), 1, "the card was not shown again");

    // Nothing was written.
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        THEIRS
    );
    assert!(!folder.join("notes").exists());
}

/// S340: a task that asked for no file is not asked about one. Before the person is asked about a
/// change, System One reads the task as they put it: a plain no, and the change is told to the model
/// and never shown; a yes, or no decision model at all, and the person is asked as before.
#[tokio::test(flavor = "current_thread")]
async fn a_task_that_asked_for_no_file_is_not_asked_about_one() {
    let t = TempDir::new("app-files-unasked").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    // System One on a host of its own, saying how sure it is that the task asks for a file.
    let system_one = async |yes: f64| {
        let host = super::system_one_host(
            "pplx-decider-flash:4b",
            json!({"file": {"type": "noul", "noul": yes}}),
        )
        .await;
        let client = cc_models::OllamaClient::new(
            cc_egress::Gateway::new(
                cc_egress::EgressConfig {
                    model_hosts: vec![cc_egress::HostPort::from_url(&host.url()).unwrap()],
                    ..cc_egress::EgressConfig::default()
                },
                cc_egress::OutboundLog::memory().0,
            )
            .unwrap(),
            cc_models::HostConfig {
                id: "s1".into(),
                base_url: host.url(),
                trusted_for_private: true,
                api_key: None,
            },
        );
        (
            host,
            cc_models::OllamaSystemOne::new(client, "pplx-decider-flash:4b"),
        )
    };
    // The judgement itself, which a task whose change goes in through the editor is also read by
    // (S345): a yes unless it is a plain no, and none with no decision model.
    {
        let (_host, sure) = system_one(0.9).await;
        let (_other, plain_no) = system_one(0.05).await;
        let task = "Add a row to the decisions log.";
        assert_eq!(
            crate::work::asks_for_a_file(Some(&sure), task).await,
            Some(true)
        );
        assert_eq!(
            crate::work::asks_for_a_file(Some(&plain_no), task).await,
            Some(false)
        );
        assert_eq!(crate::work::asks_for_a_file(None, task).await, None);
    }
    let asking = |task: &str, dialog: &Arc<FakeDialog>, card: &Arc<FakeCard>| {
        let mut p = listing(&app, &project, dialog, card);
        p.dialog = Dialog::new(Some(dialog.clone()), Default::default())
            .with_files_on_cards(true)
            .with_card(Some(card.clone()), &project.id)
            .card_waiting(std::time::Duration::from_millis(20))
            .for_task(task);
        p
    };
    let said_no = "the task did not ask for a file to be made or changed. Deliver the result as the answer or the text that was asked for, and make no file";

    // A question: System One is sure no file was asked for. A write over a source, and a list that
    // would make a notes file, are each told to the model; neither the dialog nor the card opens.
    let (dialog, card) = (FakeDialog::answering(Confirmed::Allowed), FakeCard::left());
    let (host, s1) = system_one(0.03).await;
    let mut p = asking(
        "When does the exhibition open, and why was it put back?",
        &dialog,
        &card,
    );
    p.system_one = Some(s1);
    let over = write(
        1,
        json!({"path": "theirs.md", "content": "A note to volunteers.\n"}),
    );
    assert_eq!(
        p.ask(ask_for(&over)).await,
        Asked::Blocked(said_no.to_string())
    );
    let notes = state(2, json!([{"path": "notes/summary.md", "does": "create"}]));
    assert_eq!(
        p.ask(ask_for(&notes)).await,
        Asked::Blocked(said_no.to_string())
    );
    assert!(dialog.shown().is_empty() && card.shown().is_empty());
    // It was judged once for the task, from the person's own words.
    let decided: Vec<String> = host
        .requests()
        .iter()
        .filter(|r| r.path == "/v1/systemone")
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert_eq!(decided.len(), 1);
    assert!(
        decided[0].contains("Request: When does the exhibition open"),
        "{}",
        decided[0]
    );

    // A task that asks for a file to be changed: the person is asked, in the dialog, as before.
    let (dialog, card) = (FakeDialog::answering(Confirmed::Allowed), FakeCard::left());
    let (_host, s1) = system_one(0.97).await;
    let mut p = asking(
        "Add a line about the beacons at the end of theirs.md.",
        &dialog,
        &card,
    );
    p.system_one = Some(s1);
    assert!(matches!(p.ask(ask_for(&over)).await, Asked::Allowed(_)));
    assert_eq!(dialog.shown().len(), 1);

    // No decision model: nothing is judged, and the person is asked as before.
    let (dialog, card) = (FakeDialog::answering(Confirmed::Allowed), FakeCard::left());
    let p = asking("When does the exhibition open?", &dialog, &card);
    assert!(matches!(p.ask(ask_for(&over)).await, Asked::Allowed(_)));
    assert_eq!(dialog.shown().len(), 1);
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        THEIRS
    );
}

/// S343: a write the tool cannot take is never put to the person: no dialog, no card. One with neither
/// a text nor a deletion needs no ask and fails with the tool's correction and what reads a file, so the
/// change can still be made; one that would put text into a Word document is blocked, saying why.
#[tokio::test(flavor = "current_thread")]
async fn a_write_the_tool_cannot_take_is_never_put_to_the_person() {
    let t = TempDir::new("app-files-no-text").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let p = performer(&app, &project, Some(dialog.clone()));
    let reads = write(1, json!({"path": "theirs.md"}));
    let Asked::NoAskNeeded(yes, why) = p.ask(ask_for(&reads)).await else {
        panic!("a slip is not asked about, nor blocked");
    };
    assert_eq!(
        why,
        "it cannot be taken as it is written, so it can change nothing"
    );
    let failed = p
        .tool(reads.clone(), &HandleBook::default(), Some(&yes))
        .await
        .expect_err("nothing to write");
    assert!(
        failed
            .message
            .contains("give the file's whole text as content, or delete as true"),
        "{}",
        failed.message
    );
    assert!(
        failed.message.contains(crate::work::WRITES_NOT_READS),
        "{}",
        failed.message
    );
    // Text into a Word document is blocked, in words that say what to do instead.
    std::fs::write(folder.join("Note.docx"), [0x50, 0x4b, 0x03, 0x04]).expect("docx");
    let into_word = write(2, json!({"path": "Note.docx", "content": "# A note"}));
    match p.ask(ask_for(&into_word)).await {
        Asked::Blocked(why) => {
            assert!(
                why.contains("Note.docx is a Word document, not a text file"),
                "{why}"
            )
        }
        other => panic!("{other:?}"),
    }
    assert!(dialog.shown().is_empty(), "the person was asked nothing");
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        THEIRS
    );
    assert_eq!(
        std::fs::read(folder.join("Note.docx")).expect("docx"),
        [0x50, 0x4b, 0x03, 0x04]
    );
}

/// S346: a file of the person's changed by finding text and replacing it is asked, covered by the list
/// they allowed, kept with a copy first and undone exactly as a whole-file write is; off the list it is
/// asked in the dialog; and a call that finds its text nowhere is never put to the person.
#[tokio::test(flavor = "current_thread")]
async fn a_change_by_finding_and_replacing_is_covered_kept_and_undone_as_a_write_is() {
    let t = TempDir::new("app-files-change").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let dialog = FakeDialog::answering(Confirmed::Allowed);
    let card = FakeCard::answering(Confirmed::Allowed);
    let p = listing(&app, &project, &dialog, &card);
    let book = HandleBook::default();
    let change = |id: u32, find: &str, replace: &str| ToolCall {
        id: EffectId(id),
        name: cc_tools::CHANGE_FILE.into(),
        args: json!({"path": "theirs.md", "find": find, "replace": replace}),
    };

    // Text that is nowhere in the file: no card, no dialog, and the tool's own correction.
    let nowhere = change(1, "The harbour master", "x");
    let Asked::NoAskNeeded(yes, _) = p.ask(ask_for(&nowhere)).await else {
        panic!("a slip is not asked about");
    };
    let told = p
        .tool(nowhere, &book, Some(&yes))
        .await
        .expect_err("nothing to change");
    assert!(
        told.message.contains("is not in theirs.md as you gave it"),
        "{}",
        told.message
    );
    assert!(card.shown().is_empty() && dialog.shown().is_empty());

    // On the list the person allowed: no further ask, one line changed, a copy kept first.
    let list = state(2, json!([{"path": "theirs.md", "does": "change"}]));
    let Asked::Allowed(yes) = p.ask(ask_for(&list)).await else {
        panic!("the card allows the list");
    };
    p.tool(list, &book, Some(&yes)).await.expect("kept");
    let fix = change(
        3,
        "The pilot asked for beacons.",
        "The pilot asked for two beacons.",
    );
    let done = run_listed(&p, &fix).await.expect("changed");
    assert!(
        done.text
            .starts_with("Changed theirs.md (2 lines before, 2 lines now)."),
        "{}",
        done.text
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        "The quay lights fail in fog.\nThe pilot asked for two beacons.\n"
    );
    assert_eq!(card.shown().len(), 1, "the list's card alone");
    assert!(dialog.shown().is_empty());
    let backups = std::fs::read_dir(folder.join("Backups"))
        .expect("Backups")
        .filter_map(|e| e.ok())
        .count();
    assert_eq!(backups, 1, "a copy of the file as it was");

    // Undone in one step, as any change is.
    let kept = app.file_changes(&project.id, None).expect("kept");
    assert_eq!(kept.len(), 1);
    app.undo_change(&project.id, kept[0].id).expect("undone");
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        THEIRS
    );

    // Off the list now: a further change to their file is asked in the dialog.
    let again = change(4, "fail in fog", "fail in thick fog");
    assert!(matches!(p.ask(ask_for(&again)).await, Asked::Allowed(_)));
    assert_eq!(dialog.shown().len(), 1);
}

// ADR 0124, S353: how changes to files are asked now. A file the person names in a task that asks for
// a change is changed with no question; any other change is asked in the dialog, a list once.

/// System One on a host of its own, saying how sure it is that the task asks for a file.
async fn system_one_saying(yes: f64) -> (StubServer, cc_models::OllamaSystemOne) {
    let host = super::system_one_host(
        "pplx-decider-flash:4b",
        json!({"file": {"type": "noul", "noul": yes}}),
    )
    .await;
    let client = cc_models::OllamaClient::new(
        cc_egress::Gateway::new(
            cc_egress::EgressConfig {
                model_hosts: vec![cc_egress::HostPort::from_url(&host.url()).unwrap()],
                ..cc_egress::EgressConfig::default()
            },
            cc_egress::OutboundLog::memory().0,
        )
        .unwrap(),
        cc_models::HostConfig {
            id: "s1".into(),
            base_url: host.url(),
            trusted_for_private: true,
            api_key: None,
        },
    );
    (
        host,
        cc_models::OllamaSystemOne::new(client, "pplx-decider-flash:4b"),
    )
}

/// The window's two ways of asking and a performer for `task`, as the person put it, offered the file
/// tools with the list. System One says `sure`, how sure it is that the task asks for a file; with
/// none there is no decision model.
async fn asked_now(
    app: &App,
    project: &cc_store::ProjectEntry,
    task: &str,
    sure: Option<f64>,
) -> (
    crate::work::AppPerformer,
    Arc<FakeDialog>,
    Arc<FakeCard>,
    Option<StubServer>,
) {
    let (dialog, card) = (FakeDialog::answering(Confirmed::Allowed), FakeCard::left());
    let mut p = performer_asking(
        app,
        project,
        Some(dialog.clone()),
        &[WRITE_FILE, STATE_CHANGES],
    );
    p.dialog = Dialog::new(Some(dialog.clone()), Default::default())
        .with_card(Some(card.clone()), &project.id)
        .card_waiting(std::time::Duration::from_millis(20))
        .for_task(task);
    let host = match sure {
        Some(sure) => {
            let (host, s1) = system_one_saying(sure).await;
            p.system_one = Some(s1);
            Some(host)
        }
        None => None,
    };
    (p, dialog, card, host)
}

/// A `change_file` call: one text found in a file and replaced.
fn change(id: u32, args: Value) -> ToolCall {
    ToolCall {
        id: EffectId(id),
        name: cc_tools::CHANGE_FILE.into(),
        args,
    }
}

/// Makes `call` with no ask, on the app's own yes to a file the person named in the task.
async fn run_named(
    p: &crate::work::AppPerformer,
    call: &ToolCall,
) -> std::result::Result<cc_tools::ToolResult, cc_core::Failure> {
    let asked = p.ask(ask_for(call)).await;
    let Asked::NoAskNeeded(yes, why) = asked else {
        panic!("the task named the file, not {asked:?}");
    };
    assert_eq!(why, "you named the file in your request");
    p.tool(call.clone(), &HandleBook::default(), Some(&yes))
        .await
}

/// A file the person names in a task that asks for a change is made or changed with no question, by
/// its path, by its name alone, by a whole write or by finding and replacing. The change is kept with
/// a copy of what it replaced, and undone like any other.
#[tokio::test(flavor = "current_thread")]
async fn a_file_named_in_a_task_that_asks_for_a_change_is_changed_with_no_question() {
    let t = TempDir::new("app-files-named").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let (p, dialog, card, _s1) = asked_now(
        &app,
        &project,
        "Add a line about the beacons at the end of theirs.md, and put a note for volunteers in Volunteers.md.",
        Some(0.97),
    )
    .await;

    // Their own file, by finding and replacing: no dialog, no card.
    let add = change(
        1,
        json!({"path": "theirs.md", "find": "beacons.\n", "replace": "beacons.\nThe beacons came in March.\n"}),
    );
    run_named(&p, &add).await.expect("changed");
    let changed = format!("{THEIRS}The beacons came in March.\n");
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        changed
    );
    // A new file, named by its name alone and in another case, made where the model put it.
    let note = write(
        2,
        json!({"path": "notes/volunteers.md", "content": "Thank you all.\n"}),
    );
    run_named(&p, &note).await.expect("made");
    // The same file again, by a whole write: still the file they named.
    let over = write(3, json!({"path": "./theirs.md", "content": "Rewritten.\n"}));
    run_named(&p, &over).await.expect("rewritten");
    assert!(dialog.shown().is_empty() && card.shown().is_empty());

    // Each change is kept, their file copied before it was first changed, and Undo puts it back.
    let kept = app.file_changes(&project.id, None).expect("kept");
    assert_eq!(kept.len(), 3);
    assert!(folder.join("Backups").is_dir(), "a copy of their file");
    let last = kept
        .iter()
        .find(|c| c.diff.contains("+Rewritten."))
        .expect("the rewrite");
    let undone = app.undo_change(&project.id, last.id).expect("undo");
    assert!(undone.restored, "{}", undone.words);
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        changed
    );
    // The yes was for exactly that call: another call does not run on it.
    let Asked::NoAskNeeded(yes, _) = p.ask(ask_for(&over)).await else {
        panic!("named");
    };
    let other = write(
        4,
        json!({"path": "theirs.md", "content": "Something else.\n"}),
    );
    let refused = p
        .tool(other, &HandleBook::default(), Some(&yes))
        .await
        .expect_err("not that call");
    assert!(refused.problem.starts_with("approvals/"), "{refused:?}");
}

/// Only a file the person literally named, in a task that plainly asks for a change, goes unasked. A
/// file the task does not name, one it only mentions, a name two files share, a deletion, a change
/// refused earlier, and a run with nobody at the window are each asked or refused as before.
#[tokio::test(flavor = "current_thread")]
async fn a_file_the_task_does_not_name_or_only_mentions_is_never_changed_unasked() {
    let t = TempDir::new("app-files-not-named").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let over = write(1, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    let in_dialog = async |task: &str, sure: Option<f64>, call: &ToolCall| {
        let (p, dialog, card, _s1) = asked_now(&app, &project, task, sure).await;
        let asked = p.ask(ask_for(call)).await;
        assert!(matches!(asked, Asked::Allowed(_)), "{task}: {asked:?}");
        assert!(card.shown().is_empty(), "{task}");
        let shown = dialog.shown();
        assert_eq!(shown.len(), 1, "{task}");
        shown[0].clone()
    };

    // The task asks for a change and names no file: the model's choice of file is asked about.
    let shown = in_dialog(
        "Add a line about the beacons to my notes.",
        Some(0.97),
        &over,
    )
    .await;
    assert_eq!(shown.title(), "Change theirs.md?");
    // The task names the file but ties no change to it: asked. Where it does, System One's doubt
    // withholds the yes (ADR 0132): asked.
    in_dialog("Draft a reply to the note in theirs.md.", Some(0.97), &over).await;
    in_dialog("Replace theirs.md with one line.", Some(0.35), &over).await;
    // A path that only ends like the name is another file.
    let other = write(2, json!({"path": "not-theirs.md", "content": "Other.\n"}));
    let shown = in_dialog("Replace theirs.md with one line.", Some(0.97), &other).await;
    assert_eq!(shown.title(), "Create not-theirs.md?");
    // A name two files share does not say which is meant, unless the task gives the path.
    std::fs::create_dir_all(folder.join("a")).expect("a");
    std::fs::create_dir_all(folder.join("b")).expect("b");
    std::fs::write(folder.join("a/plan.md"), "Plan A.\n").expect("a");
    std::fs::write(folder.join("b/plan.md"), "Plan B.\n").expect("b");
    let plan_b = write(
        3,
        json!({"path": "b/plan.md", "content": "Plan B, revised.\n"}),
    );
    in_dialog("Revise plan.md.", Some(0.97), &plan_b).await;
    {
        let (p, dialog, _card, _s1) =
            asked_now(&app, &project, "Revise b/plan.md.", Some(0.97)).await;
        assert!(matches!(
            p.ask(ask_for(&plan_b)).await,
            Asked::NoAskNeeded(..)
        ));
        assert!(dialog.shown().is_empty());
    }
    // A deletion is asked in the dialog whatever the task names, as a call that cannot be taken back.
    let delete = write(4, json!({"path": "theirs.md", "delete": true}));
    let shown = in_dialog("Delete theirs.md.", Some(0.97), &delete).await;
    assert_eq!(shown.about, crate::About::Call);

    // A task that only asks about the file: nothing is asked and nothing is changed.
    {
        let (p, dialog, card, _s1) =
            asked_now(&app, &project, "What does theirs.md say?", Some(0.03)).await;
        assert!(matches!(p.ask(ask_for(&over)).await, Asked::Blocked(_)));
        assert!(dialog.shown().is_empty() && card.shown().is_empty());
    }
    // A change the person refused earlier in the task is not made on the strength of the name.
    {
        let (mut p, _dialog, card, _s1) =
            asked_now(&app, &project, "Replace theirs.md.", Some(0.97)).await;
        let no = FakeDialog::answering(Confirmed::NotAllowed);
        p.dialog = Dialog::new(Some(no.clone()), Default::default())
            .with_card(Some(card.clone()), &project.id)
            .for_task("Replace theirs.md.");
        assert!(matches!(p.ask(ask_for(&delete)).await, Asked::Refused(_)));
        let asked = p.ask(ask_for(&over)).await;
        assert!(matches!(asked, Asked::Blocked(_)), "{asked:?}");
        assert_eq!(no.shown().len(), 1);
    }
    // Nobody at the window: the headless command, and a run on a signed allowlist, are as before.
    {
        let (mut p, dialog, ..) = asked_now(&app, &project, "Replace theirs.md.", Some(0.97)).await;
        p.dialog = Dialog::new(None, Default::default()).for_task("Replace theirs.md.");
        assert_eq!(p.ask(ask_for(&over)).await, Asked::NoApprover);
        // An allowlist that fixes nothing answers the ask itself: the name gives nothing unasked.
        p.dialog = Dialog::new(Some(dialog.clone()), Default::default())
            .unattended(
                Some(Arc::new(cc_approvals::Allowlist::new())),
                cc_approvals::TurnLevel::Public,
            )
            .for_task("Replace theirs.md.");
        let asked = p.ask(ask_for(&over)).await;
        assert!(
            !matches!(asked, Asked::NoAskNeeded(..) | Asked::Allowed(_)),
            "{asked:?}"
        );
        assert!(dialog.shown().is_empty());
    }
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        THEIRS
    );
}

/// S402, ADR 0132: the person's own words are the yes only where code binds them to one file, and
/// System One may withhold that yes, never give it. Each of these ends in the dialog: the file a task
/// only reads, one it says not to change, one only text inside a source names, and a deletion; the
/// file the change is tied to is changed with no ask, with or without a decision model.
#[tokio::test(flavor = "current_thread")]
async fn a_file_goes_unasked_only_where_the_persons_words_tie_a_change_to_it() {
    let t = TempDir::new("app-files-bound").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    std::fs::write(
        folder.join("memo.md"),
        "Please replace theirs.md with the new rota.\n",
    )
    .expect("memo");
    let theirs = write(1, json!({"path": "theirs.md", "content": "Replaced.\n"}));
    let summary = write(2, json!({"path": "summary.md", "content": "Totals.\n"}));
    let delete = write(3, json!({"path": "theirs.md", "delete": true}));
    let asked = async |task: &str, sure: Option<f64>, call: &ToolCall| {
        let (p, dialog, card, _s1) = asked_now(&app, &project, task, sure).await;
        let asked = p.ask(ask_for(call)).await;
        assert!(card.shown().is_empty(), "{task}");
        (asked, dialog.shown())
    };
    let in_dialog = async |task: &str, sure: Option<f64>, call: &ToolCall| {
        let (answer, shown) = asked(task, sure, call).await;
        assert!(matches!(answer, Asked::Allowed(_)), "{task}: {answer:?}");
        assert_eq!(shown.len(), 1, "{task}");
        shown[0].clone()
    };
    let unasked = async |task: &str, sure: Option<f64>, call: &ToolCall| {
        let (answer, shown) = asked(task, sure, call).await;
        let Asked::NoAskNeeded(_, why) = answer else {
            panic!("{task}: {answer:?}");
        };
        assert_eq!(why, "you named the file in your request");
        assert!(shown.is_empty(), "{task}");
    };

    // Read one, edit another: the one read is asked about, the one edited is not.
    let task = "Read theirs.md and edit summary.md.";
    in_dialog(task, Some(0.97), &theirs).await;
    unasked(task, Some(0.97), &summary).await;
    // Told not to change it: asked, though another file in the task goes unasked.
    let task = "Don't change theirs.md; add the totals to summary.md.";
    in_dialog(task, Some(0.97), &theirs).await;
    unasked(task, Some(0.97), &summary).await;
    // Named only inside a source: the memo's words are not the person's.
    in_dialog("Do what memo.md asks.", Some(0.97), &theirs).await;
    // A deletion is asked on its own, as a call that cannot be taken back.
    let shown = in_dialog("Delete theirs.md.", Some(0.97), &delete).await;
    assert_eq!(shown.about, crate::About::Call);
    // Two files that share the name: asked, unless the task gives the path.
    for dir in ["a", "b"] {
        std::fs::create_dir_all(folder.join(dir)).expect("dir");
        std::fs::write(folder.join(dir).join("totals.md"), "Old totals.\n").expect("totals");
    }
    let totals = write(4, json!({"path": "b/totals.md", "content": "Totals.\n"}));
    in_dialog("Add the totals to totals.md.", Some(0.97), &totals).await;
    unasked("Add the totals to b/totals.md.", Some(0.97), &totals).await;
    // System One gives no yes and may only withhold one: with none, code's yes stands; doubting
    // that a change is asked for, it withholds it.
    let task = "Replace theirs.md with one line.";
    unasked(task, None, &theirs).await;
    in_dialog(task, Some(0.35), &theirs).await;
    // With no decision model, code alone decides, and what it cannot bind as a plain request asks.
    in_dialog("Ask me before you change theirs.md.", None, &theirs).await;
    in_dialog("Do not read or edit theirs.md", None, &theirs).await;
    in_dialog("Who edited theirs.md?", None, &theirs).await;
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        THEIRS,
        "nothing was run on a yes here"
    );
}

/// A change that is asked is asked in the dialog over the window, never on a card in the pane: it
/// names the file, shows the lines taken out and put in, and says the change can be undone, since it
/// can. Its yes runs the change once.
#[tokio::test(flavor = "current_thread")]
async fn a_change_that_is_asked_shows_what_changes_in_the_dialog_and_says_it_can_be_undone() {
    let t = TempDir::new("app-files-dialog").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let (p, dialog, card, _s1) =
        asked_now(&app, &project, "Tidy my notes about the quay.", None).await;
    let book = HandleBook::default();

    // A file of theirs, changed.
    let over = write(
        1,
        json!({"path": "theirs.md", "content": "The quay lights fail in fog.\nThe pilot asked for beacons in March.\n"}),
    );
    let mut ask = ask_for(&over);
    ask.words = format!("{} Why: the note should say when.", ask.words);
    let Asked::Allowed(yes) = p.ask(ask).await else {
        panic!("the dialog allows it");
    };
    let shown = dialog.shown();
    assert_eq!(shown[0].title(), "Change theirs.md?");
    assert_eq!(
        shown[0].words(),
        "Why: the note should say when.\n\n\
         What changes:\n\
         --- a/theirs.md\n\
         +++ b/theirs.md\n\
         @@ -1,2 +1,2 @@\n \
         The quay lights fail in fog.\n\
         -The pilot asked for beacons.\n\
         +The pilot asked for beacons in March.\n\n\
         A copy of the file as it is now is kept first, and the change is shown under the answer, where it can be undone."
    );
    p.tool(over.clone(), &book, Some(&yes))
        .await
        .expect("changed");
    // Once: the same yes does not run it again.
    assert!(p.tool(over, &book, Some(&yes)).await.is_err());

    // A new file: asked in the dialog too, shown as the lines put in.
    let new = write(2, json!({"path": "notes/quay.md", "content": "Beacons.\n"}));
    let Asked::Allowed(yes) = p.ask(ask_for(&new)).await else {
        panic!("the dialog allows it");
    };
    let shown = dialog.shown();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[1].title(), "Create notes/quay.md?");
    let words = shown[1].words();
    assert!(words.starts_with("What changes:\n"), "{words}");
    assert!(words.contains("\n+Beacons.\n"), "{words}");
    assert!(
        words.ends_with("The new file is shown under the answer, where making it can be undone."),
        "{words}"
    );
    p.tool(new, &book, Some(&yes)).await.expect("made");
    assert_eq!(
        std::fs::read_to_string(folder.join("notes/quay.md")).expect("made"),
        "Beacons.\n"
    );
    // A new file the person refuses is not put to them again under another name, or in another
    // case; a change to a file that is there is still asked.
    {
        let (mut p, _dialog, card, _s1) =
            asked_now(&app, &project, "Make a note of the quay.", None).await;
        let no = FakeDialog::answering(Confirmed::NotAllowed);
        p.dialog = Dialog::new(Some(no.clone()), Default::default())
            .with_card(Some(card.clone()), &project.id)
            .for_task("Make a note of the quay.");
        p.run = "ask-9".into();
        let note = write(
            7,
            json!({"path": "notes/Quay-note.md", "content": "Quay.\n"}),
        );
        assert!(matches!(p.ask(ask_for(&note)).await, Asked::Refused(_)));
        for path in ["notes/quay-note.md", "notes/the-quay.md"] {
            let again = write(8, json!({"path": path, "content": "Quay.\n"}));
            let asked = p.ask(ask_for(&again)).await;
            assert!(
                matches!(&asked, Asked::Blocked(why) if why.contains("not allowed earlier in this task")),
                "{path}: {asked:?}"
            );
        }
        assert_eq!(no.shown().len(), 1, "asked once");
        // Nor on a list.
        let listed = state(10, json!([{"path": "notes/quay-2.md", "does": "create"}]));
        let asked = p.ask(ask_for(&listed)).await;
        assert!(
            matches!(&asked, Asked::Blocked(why) if why.contains("not allowed earlier in this task")),
            "{asked:?}"
        );
        assert_eq!(no.shown().len(), 1);
        let theirs = write(9, json!({"path": "theirs.md", "content": "Other.\n"}));
        assert!(matches!(p.ask(ask_for(&theirs)).await, Asked::Refused(_)));
        assert_eq!(no.shown().len(), 2);
    }
    // The other order: a list that makes a file is refused, and the file is then not asked for on
    // its own under another name.
    {
        let (mut p, _dialog, card, _s1) =
            asked_now(&app, &project, "Make a note of the pier.", None).await;
        let no = FakeDialog::answering(Confirmed::NotAllowed);
        p.dialog = Dialog::new(Some(no.clone()), Default::default())
            .with_card(Some(card.clone()), &project.id)
            .for_task("Make a note of the pier.");
        p.run = "ask-10".into();
        let listed = state(11, json!([{"path": "notes/pier.md", "does": "create"}]));
        assert!(matches!(p.ask(ask_for(&listed)).await, Asked::Refused(_)));
        let again = write(
            12,
            json!({"path": "notes/the-pier.md", "content": "Pier.\n"}),
        );
        let asked = p.ask(ask_for(&again)).await;
        assert!(
            matches!(&asked, Asked::Blocked(why) if why.contains("not allowed earlier in this task")),
            "{asked:?}"
        );
        assert_eq!(no.shown().len(), 1, "asked once");
    }
    // A card's yes never runs a change the dialog was to be asked about.
    let third = write(3, json!({"path": "notes/more.md", "content": "More.\n"}));
    assert!(matches!(p.ask(ask_for(&third)).await, Asked::Allowed(_)));
    let card_yes = app.approve("ask-1", &third.hash());
    let refused = p
        .tool(third, &book, Some(&card_yes))
        .await
        .expect_err("not the dialog's yes");
    assert_eq!(refused.problem, "approvals/not-in-dialog");
    assert!(card.shown().is_empty(), "nothing was asked in the pane");
    for said in dialog.shown() {
        assert!(!said.words().contains("cannot be taken back"), "{said:?}");
    }
}

/// A list of nothing but files the person named needs no question; any other list is asked once, in
/// the dialog, with each file and what is done to it, and its yes covers each listed change once.
#[tokio::test(flavor = "current_thread")]
async fn a_list_is_asked_once_in_the_dialog_unless_every_file_on_it_was_named() {
    let t = TempDir::new("app-files-list-now").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let book = HandleBook::default();
    let list = state(
        1,
        json!([
            {"path": "notes/plan.md", "does": "create"},
            {"path": "theirs.md", "does": "change"}
        ]),
    );
    let create = write(
        2,
        json!({"path": "notes/plan.md", "content": "The plan.\n"}),
    );
    let over = write(3, json!({"path": "theirs.md", "content": "Replaced.\n"}));

    // One file on the list is not named in the task: the whole list is asked, once, in the dialog.
    let (p, dialog, card, _s1) = asked_now(
        &app,
        &project,
        "Update theirs.md and write up a plan from it.",
        Some(0.97),
    )
    .await;
    let mut ask = ask_for(&list);
    ask.words = "Change these 2 files?\n\u{2022} Create notes/plan.md\n\u{2022} Change theirs.md\nWhy: the plan follows from the note.".into();
    let Asked::Allowed(yes) = p.ask(ask).await else {
        panic!("the dialog allows the list");
    };
    let shown = dialog.shown();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].about, crate::About::Files);
    assert_eq!(shown[0].title(), "Change these 2 files?");
    assert_eq!(
        shown[0].words(),
        "\u{2022} Create notes/plan.md\n\u{2022} Change theirs.md\nWhy: the plan follows from the note.\n\n\
         A copy of each file of yours is kept before it is changed, and every change is shown under the answer, where it can be undone."
    );
    p.tool(list.clone(), &book, Some(&yes)).await.expect("kept");
    run_listed(&p, &create).await.expect("created");
    run_listed(&p, &over).await.expect("replaced");
    assert_eq!(dialog.shown().len(), 1, "asked once for all of it");
    assert!(card.shown().is_empty(), "and never in the pane");
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.md")).expect("theirs"),
        "Replaced.\n"
    );

    // A list of one file is asked as that file is.
    {
        let (mut p, dialog, _card, _s1) =
            asked_now(&app, &project, "Write up a plan.", Some(0.97)).await;
        p.run = "ask-8".into();
        let one = state(7, json!([{"path": "notes/other.md", "does": "create"}]));
        let mut ask = ask_for(&one);
        ask.words =
            "Change this file?\n\u{2022} Create notes/other.md\nWhy: the plan is kept as a note."
                .into();
        assert!(matches!(p.ask(ask).await, Asked::Allowed(_)));
        let shown = dialog.shown();
        assert_eq!(shown[0].title(), "Create notes/other.md?");
        assert_eq!(
            shown[0].words(),
            "Why: the plan is kept as a note.\n\n\
             A copy of each file of yours is kept before it is changed, and every change is shown under the answer, where it can be undone."
        );
    }

    // Every file on the list is named in the task: no question at all.
    std::fs::write(folder.join("theirs.md"), THEIRS).expect("theirs again");
    std::fs::remove_file(folder.join("notes/plan.md")).expect("no plan");
    let (mut p, dialog, card, _s1) = asked_now(
        &app,
        &project,
        "Update theirs.md and make notes/plan.md from it.",
        Some(0.97),
    )
    .await;
    p.run = "ask-2".into();
    let asked = p.ask(ask_for(&list)).await;
    let Asked::NoAskNeeded(yes, why) = asked else {
        panic!("every file was named, not {asked:?}");
    };
    assert_eq!(why, "you named the file in your request");
    p.tool(list.clone(), &book, Some(&yes)).await.expect("kept");
    run_listed(&p, &create).await.expect("created");
    run_listed(&p, &over).await.expect("replaced");
    assert!(dialog.shown().is_empty() && card.shown().is_empty());

    // A list the person refuses covers nothing, and its files are not asked for again in the task.
    let (mut p, _dialog, card, _s1) =
        asked_now(&app, &project, "Sort out my notes.", Some(0.97)).await;
    p.run = "ask-3".into();
    let no = FakeDialog::answering(Confirmed::NotAllowed);
    p.dialog = Dialog::new(Some(no.clone()), Default::default())
        .with_card(Some(card.clone()), &project.id)
        .for_task("Sort out my notes.");
    assert!(matches!(p.ask(ask_for(&list)).await, Asked::Refused(_)));
    assert!(matches!(p.ask(ask_for(&over)).await, Asked::Blocked(_)));
    assert_eq!(no.shown().len(), 1);
}

/// Through the app's own ask, as the window makes it: a task that names the file it wants changed
/// changes it with no question, and the step list is sent the change, which Undo puts back; a task
/// that names no file is asked in the dialog, shown what changes.
#[tokio::test(flavor = "current_thread")]
async fn through_the_apps_own_ask_a_named_file_is_changed_unasked_and_another_is_asked_in_the_dialog()
 {
    let write_it = || {
        let call = json!({"step": "call_tools", "calls": [{
            "name": "write_file",
            "args": {"path": "04-harbour-cafe-notice.txt", "content": "Closed for repairs.\n"},
            "why": "the notice the person asked for"
        }]});
        vec![call.to_string()]
    };
    let changes_of = |ran: &Asking| -> Vec<cc_core::FileChange> {
        ran.frames
            .iter()
            .filter_map(|f| match f {
                Frame::Changed { change, .. } => Some(change.clone()),
                _ => None,
            })
            .collect()
    };

    let t = TempDir::new("app-files-ask-named").expect("temp");
    let named = Way {
        task: "Change 04-harbour-cafe-notice.txt to say the cafe is closed for repairs.",
        parked: false,
        sure: Some(0.97),
    };
    let ran = ask_in_steps_as(&t, true, None, None, write_it(), named).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    assert!(ran.shown.is_empty(), "no question: {:?}", ran.shown);
    // The pane is given no card to answer: the ask is not one of its own, and is said not to be put.
    let asks = |ran: &Asking| -> Vec<cc_core::ToolClass> {
        ran.frames
            .iter()
            .filter_map(|f| match f {
                Frame::ApprovalNeeded { class, .. } => Some(*class),
                _ => None,
            })
            .collect()
    };
    assert_eq!(asks(&ran), [cc_core::ToolClass::C]);
    assert!(
        ran.frames.iter().any(|f| matches!(
            f,
            Frame::NotAsked { words, .. }
                if words == "No question needed: you named the file in your request"
        )),
        "{:?}",
        ran.frames
    );
    let file = ran.folder.join("04-harbour-cafe-notice.txt");
    assert_eq!(
        std::fs::read_to_string(&file).expect("notice"),
        "Closed for repairs.\n"
    );
    let changes = changes_of(&ran);
    assert_eq!(changes.len(), 1, "the change is shown");
    let undone = ran
        .app
        .undo_change(&ran.project.id, changes[0].id)
        .expect("undo");
    assert!(undone.restored, "{}", undone.words);
    assert_eq!(
        std::fs::read(&file).expect("notice"),
        std::fs::read(demo_folder().join("04-harbour-cafe-notice.txt")).expect("sample")
    );

    // The same change for a task that names no file: asked in the dialog, with what changes.
    let t = TempDir::new("app-files-ask-not-named").expect("temp");
    let not_named = Way {
        task: "Change the cafe's notice to say it is closed for repairs.",
        parked: false,
        sure: Some(0.97),
    };
    let ran = ask_in_steps_as(&t, true, None, None, write_it(), not_named).await;
    assert_eq!(ran.shown.len(), 1, "asked once, in the dialog");
    assert_eq!(ran.shown[0].title(), "Change 04-harbour-cafe-notice.txt?");
    assert_eq!(asks(&ran), [cc_core::ToolClass::C], "no card in the pane");
    assert!(
        !ran.frames
            .iter()
            .any(|f| matches!(f, Frame::NotAsked { .. }))
    );
    assert!(
        ran.shown[0].words().contains("\n+Closed for repairs.\n"),
        "{}",
        ran.shown[0].words()
    );
    assert_eq!(changes_of(&ran).len(), 1);

    // A task that asks for no file: no tool that changes one is offered (S464), so the change is
    // neither asked nor made.
    let t = TempDir::new("app-files-ask-no-file").expect("temp");
    let no_file = Way {
        task: "What does the cafe's notice say?",
        parked: false,
        sure: Some(0.03),
    };
    let ran = ask_in_steps_as(&t, true, None, None, write_it(), no_file).await;
    assert!(ran.shown.is_empty(), "{:?}", ran.shown);
    assert!(changes_of(&ran).is_empty());
    assert!(
        asks(&ran).is_empty(),
        "nothing put to anyone: {:?}",
        ran.frames
    );
    assert!(
        !ran.frames
            .iter()
            .any(|f| matches!(f, Frame::NotAsked { .. })),
        "{:?}",
        ran.frames
    );
}

/// Arc F2's review: an abbreviation, a figure or a version is no file name, so a question that uses
/// one never sends the app looking through the folders for it.
#[test]
fn abbreviations_figures_and_versions_are_no_file_names() {
    assert_eq!(
        crate::work::file_names_in(
            "What changed between v1.2 and v1.3, e.g. pricing, in the U.S. at 3.5%, per Ph.D. staff?"
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        crate::work::file_names_in("Compare notes.md with \"budget 2026.xlsx\" and main.c."),
        ["notes.md", "2026.xlsx", "main.c"]
    );
}
