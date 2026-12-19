//! Story S069: unattended runs on a signed allowlist (the Backlog's E06). The list is kept in a file and
//! signed under the keychain's approval key; the runs here use `resolve`, a read tool, offered as class (b)
//! to stand in for one that acts.

use super::*;
use crate::allowlist::add_as;
use crate::confirm::Dialog;
use cc_approvals::{AllowEntry, ApprovalClass, TurnLevel};
use cc_core::{HandleKind, Material, Outcome, RunInput, TaskKind, ToolClass};
use cc_graph::{WorkGraph, WorkKind, WorkNode};
use cc_host::Host;
use serde_json::json;
use std::sync::Mutex;

/// The tool standing in for one that acts: `resolve`, a read tool, here class (b).
const TOOL: &str = "resolve";

fn entry(tool: &str, args: serde_json::Value) -> AllowEntry {
    AllowEntry {
        tool: tool.into(),
        host: cc_approvals::LOCAL_HOST.into(),
        args,
    }
}

/// An approval key as a composition root hands one over from the keychain: random, so each call's is
/// another computer's.
fn a_key() -> ApprovalKey {
    ApprovalKey::new(*Key::generate().as_bytes())
}

/// S069: entries added to a list in a file are signed under the keychain's key, and read back whole.
#[test]
fn each_entry_added_is_signed_and_the_list_reads_back_whole() {
    let t = TempDir::new("app-allowlist-add").expect("temp");
    let key = a_key();
    let file = t.path().join("nightly.allowlist.json");

    // The entry is kept trimmed, its host lower-cased, as a call's host is read.
    let added = add_to_allowlist(
        &file,
        &key,
        AllowEntry {
            tool: " resolve ".into(),
            host: " Search.Example.ORG ".into(),
            args: json!({"name": "{who}"}),
        },
    )
    .expect("added");
    assert!(added.new, "{added:?}");
    assert_eq!(added.entry.tool, "resolve");
    assert_eq!(added.entry.host, "search.example.org");
    let again = add_to_allowlist(
        &file,
        &key,
        AllowEntry {
            tool: "resolve".into(),
            host: "search.example.org".into(),
            args: json!({"name": "{who}"}),
        },
    )
    .expect("again");
    assert!(!again.new);
    let read = add_to_allowlist(
        &file,
        &key,
        entry("search_project", json!({"query": "{q}"})),
    )
    .expect("a read tool");
    assert_eq!(read.class, ApprovalClass::A);
    assert_eq!(read.entries, 2);

    let kept = read_allowlist(&file, &key).expect("read");
    assert_eq!(kept.voided, None);
    assert_eq!(kept.entries.len(), 2);
    let list = open_allowlist(&file, &key).expect("holds");
    assert_eq!(list.entries(), kept.entries.as_slice());
}

/// S069: editing the list voids its signature: one byte of a template flipped, and it allows nothing; it is
/// never signed again by the next entry added, and a list signed on another computer does not hold here.
#[test]
fn editing_the_list_voids_it_and_an_edit_is_never_signed_again() {
    let t = TempDir::new("app-allowlist-edit").expect("temp");
    let key = a_key();
    let file = t.path().join("list.json");
    add_to_allowlist(
        &file,
        &key,
        entry(TOOL, json!({"name": "{who}", "kind": "person"})),
    )
    .expect("added");

    let text = std::fs::read_to_string(&file).expect("kept");
    let at = text.find("\"person\"").expect("the fixed kind");
    let mut bytes = text.into_bytes();
    bytes[at + 1] = b'q';
    std::fs::write(&file, &bytes).expect("edited");

    let kept = read_allowlist(&file, &key).expect("still read");
    assert_eq!(kept.entries[0].args["kind"], "qerson");
    let voided = kept.voided.expect("voided");
    assert_eq!(voided.problem, "allowlist/bad-signature");
    assert!(
        voided.message.contains("so it allows nothing"),
        "{}",
        voided.message
    );
    let AppError::Work(refused) = open_allowlist(&file, &key).unwrap_err() else {
        panic!("refused in words");
    };
    assert_eq!(refused.problem, "allowlist/bad-signature");
    let AppError::Work(not_added) =
        add_to_allowlist(&file, &key, entry("web_search", json!({}))).unwrap_err()
    else {
        panic!("refused in words");
    };
    assert_eq!(not_added.problem, "allowlist/bad-signature");
    assert_eq!(
        std::fs::read(&file).expect("as edited"),
        bytes,
        "left as it was"
    );

    // A list signed under another computer's key does not hold here.
    let elsewhere = t.path().join("elsewhere.json");
    add_to_allowlist(&elsewhere, &a_key(), entry(TOOL, json!({}))).expect("added");
    assert!(
        read_allowlist(&elsewhere, &key)
            .expect("read")
            .voided
            .is_some()
    );
}

/// S069: no class (c) entry can be added: refused in words, and no file is made.
#[test]
fn no_class_c_entry_can_be_added() {
    let t = TempDir::new("app-allowlist-c").expect("temp");
    let key = a_key();
    let file = t.path().join("list.json");
    let AppError::Work(refused) = add_as(
        &file,
        &key,
        entry("delete_file", json!({"path": "{p}"})),
        Some(ApprovalClass::C),
    )
    .unwrap_err() else {
        panic!("refused in words");
    };
    assert_eq!(refused.problem, "allowlist/never-listed");
    assert_eq!(
        refused.message,
        "delete_file was not added: a step that cannot be undone is never agreed in advance, so no allowlist covers it."
    );
    assert!(!file.exists());

    // Through the way a list is made: a tool that is not one of the app's own, whose class cannot be
    // checked, is refused too, so one that cannot be undone is never signed as another class.
    assert_eq!(crate::tool_class("delete_file"), None);
    assert_eq!(crate::tool_class("resolve"), Some(ApprovalClass::A));
    let AppError::Work(unknown) =
        add_to_allowlist(&file, &key, entry("delete_file", json!({"path": "{p}"}))).unwrap_err()
    else {
        panic!("refused in words");
    };
    assert_eq!(unknown.problem, "allowlist/unknown-tool");
    assert_eq!(
        unknown.message,
        "delete_file was not added: it is not one of the app's own tools, so whether it can be undone cannot be checked, and no allowlist covers it."
    );
    assert!(!file.exists());
    let AppError::Work(missing) = open_allowlist(&file, &key).unwrap_err() else {
        panic!("refused in words");
    };
    assert_eq!(missing.problem, "allowlist/missing");
    std::fs::write(&file, "not json").expect("written");
    let AppError::Work(unreadable) = open_allowlist(&file, &key).unwrap_err() else {
        panic!("refused in words");
    };
    assert_eq!(unreadable.problem, "allowlist/unreadable");
}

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

/// What a run on the list did: its outcome, its frames, the model's chats after the first, and its
/// approval and action nodes.
struct Ran {
    outcome: Outcome,
    frames: Vec<cc_core::Frame>,
    told: Vec<String>,
    approvals: Vec<WorkNode>,
    actions: Vec<WorkNode>,
}

/// A question whose model asks for `TOOL` with `{"name": "Ada Lovelace"}`, offered as class (b), then
/// answers from what it was shown, in a run with nobody present on `list` at the turn's `level`.
async fn run_on(t: &TempDir, list: cc_approvals::Allowlist, level: TurnLevel) -> Ran {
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
    let app = app.with_allowlist(list);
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
            o.class = ToolClass::B;
            o
        })
        .collect();
    let before = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .count();
    stub.script_chat(ChatScript::answer(
        r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"Ada Lovelace"},"why":"find who wrote it"}]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[{"text":"The notice was signed on Monday.","cites":["ev_1"]}],"caveats":[]}"#,
    ));
    let asking: std::collections::BTreeSet<String> = [TOOL.to_string()].into_iter().collect();
    let p = crate::work::AppPerformer {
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
        asking,
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: Default::default(),
        lost: Default::default(),
        work: Default::default(),
        dialog: Dialog::new(None, Default::default()).unattended(app.allowlist(), level),
    };
    let mut frames = Vec::new();
    let outcome = Host::new()
        .run(input, &p, |f| frames.push(f), &cc_host::Cancel::new())
        .await;
    let nodes = |kind: WorkKind| -> Vec<WorkNode> {
        let store = p.store.lock().expect("store");
        WorkGraph::new(&store)
            .and_then(|w| w.of_run("ask-1"))
            .expect("nodes")
            .into_iter()
            .filter(|n| n.kind == kind)
            .collect()
    };
    let told = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .skip(before)
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .collect();
    Ran {
        approvals: nodes(WorkKind::Approval),
        actions: nodes(WorkKind::Action),
        outcome,
        frames,
        told,
    }
}

/// The list the runs answer from: `resolve` on this computer, its name an open slot.
fn resolving() -> cc_approvals::Allowlist {
    let mut l = cc_approvals::Allowlist::new();
    l.add(entry(TOOL, json!({"name": "{who}"})), ApprovalClass::B)
        .expect("added");
    l
}

/// S069: a call on the list runs once, on the signed approval the list gave for exactly it, and the yes is
/// kept as the allowlist's, not the person's.
#[tokio::test(flavor = "current_thread")]
async fn a_call_on_the_list_runs_once_as_the_allowlists_yes() {
    let t = TempDir::new("app-allowlist-yes").expect("temp");
    let ran = run_on(&t, resolving(), TurnLevel::Public).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { ref verification, .. } if verification.verified),
        "{:?}",
        ran.outcome
    );
    assert_eq!(ran.actions.len(), 1, "ran once");
    assert_eq!(ran.actions[0].props["ran"], true);
    assert_eq!(ran.approvals.len(), 1);
    assert_eq!(ran.approvals[0].props["answer"], "allowed");
    assert_eq!(ran.approvals[0].props["by"], "the allowlist");
    assert_eq!(ran.approvals[0].props["class"], "b");
    assert!(!ran.told[1].contains("You may not run"), "{}", ran.told[1]);
}

/// S069: a call outside the list pauses the run: it ends needing approval, saying why, and nothing ran.
#[tokio::test(flavor = "current_thread")]
async fn a_call_outside_the_list_pauses_the_run() {
    let t = TempDir::new("app-allowlist-off").expect("temp");
    let mut other = cc_approvals::Allowlist::new();
    other
        .add(
            entry(TOOL, json!({"name": "Grace Hopper"})),
            ApprovalClass::B,
        )
        .expect("added");
    let ran = run_on(&t, other, TurnLevel::Public).await;
    let Outcome::NeedsApproval {
        ref tool,
        paused: Some(ref why),
        ..
    } = ran.outcome
    else {
        panic!("paused: {:?}", ran.outcome);
    };
    assert_eq!(tool, TOOL);
    assert_eq!(
        why,
        r#"resolve({"name":"Ada Lovelace"}), reaching this computer, is not on this run's allowlist."#
    );
    assert!(ran.actions.is_empty(), "nothing ran");
    assert_eq!(ran.approvals[0].props["answer"], "paused");
    assert_eq!(ran.told.len(), 1, "the model was not asked again");
    assert!(matches!(
        ran.frames.last(),
        Some(cc_core::Frame::Ended { words, .. }) if words.starts_with("Paused for you: resolve(")
    ));
}

/// S069: a call that fills the list's open slot from a Confidential turn pauses the run.
#[tokio::test(flavor = "current_thread")]
async fn a_slot_filled_from_a_confidential_turn_pauses_the_run() {
    let t = TempDir::new("app-allowlist-conf").expect("temp");
    let ran = run_on(&t, resolving(), TurnLevel::Confidential).await;
    let Outcome::NeedsApproval {
        paused: Some(ref why),
        ..
    } = ran.outcome
    else {
        panic!("paused: {:?}", ran.outcome);
    };
    assert!(why.contains("from Confidential material"), "{why}");
    assert!(ran.actions.is_empty());
    assert_eq!(ran.approvals[0].props["answer"], "paused");
}

/// S069: from a Private turn the call is blocked: it does not run, the block is said on the step list and
/// kept on the step, and the model is told and answers another way.
#[tokio::test(flavor = "current_thread")]
async fn a_slot_filled_from_a_private_turn_is_blocked_said_and_kept() {
    let t = TempDir::new("app-allowlist-private").expect("temp");
    let ran = run_on(&t, resolving(), TurnLevel::Private).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { ref verification, .. } if verification.verified),
        "{:?}",
        ran.outcome
    );
    assert!(ran.actions.is_empty(), "nothing ran");
    assert_eq!(ran.approvals[0].props["answer"], "blocked");
    assert_eq!(ran.approvals[0].props["by"], "the allowlist");
    assert!(ran.frames.iter().any(|f| matches!(
        f,
        cc_core::Frame::Noted { words } if words.starts_with("Blocked: resolve(") && words.contains("Private material")
    )));
    assert!(
        ran.told[1].contains("You may not run resolve"),
        "{}",
        ran.told[1]
    );
    let asked = ran
        .frames
        .iter()
        .filter(|f| matches!(f, cc_core::Frame::ApprovalNeeded { .. }))
        .count();
    assert_eq!(asked, 1, "asked once");
}

/// S069: a list never gives a class (c) call its yes, even one the list fixes in full.
#[tokio::test(flavor = "current_thread")]
async fn a_class_c_call_is_never_allowed_from_the_list() {
    let t = TempDir::new("app-allowlist-class-c").expect("temp");
    let (app, _) = app_and_project(&t);
    let mut list = cc_approvals::Allowlist::new();
    list.add(
        entry(TOOL, json!({"name": "Ada Lovelace"})),
        ApprovalClass::B,
    )
    .expect("added");
    let app = app.with_allowlist(list);
    let call = cc_tools::ToolCall {
        id: cc_core::EffectId(4),
        name: TOOL.into(),
        args: json!({"name": "Ada Lovelace"}),
    };
    let request = |class| cc_host::AskRequest {
        id: call.id,
        tool: call.name.clone(),
        args: call.args.clone(),
        class,
        words: "Use resolve.".into(),
        receiver: call.receiver(),
        call: call.hash(),
    };
    let dialog =
        Dialog::new(None, Default::default()).unattended(app.allowlist(), TurnLevel::Public);
    let approvals = app.approvals();
    assert!(matches!(
        dialog
            .ask(&request(ApprovalClass::B), "ask-1", &approvals)
            .await,
        cc_host::Asked::Listed(_)
    ));
    let cc_host::Asked::Paused(why) = dialog
        .ask(&request(ApprovalClass::C), "ask-1", &approvals)
        .await
    else {
        panic!("class (c) pauses");
    };
    assert!(
        why.contains("only you can allow it, in the app's own dialog"),
        "{why}"
    );
}

/// What the app's own ask did on a list: its outcome, its frames and its approval nodes.
struct AppRan {
    outcome: Outcome,
    frames: Vec<cc_core::Frame>,
    approvals: Vec<WorkNode>,
}

/// The app's own ask, as `harness ask --allowlist` makes it: an app given `list`, its project Shared (a
/// Confidential turn) or Private, mapped from the demo folder, with `resolve` offered as class (b). The
/// model plans, then asks for `resolve` with `{"name": "Helen Okafor"}`, then answers.
async fn ask_on(t: &TempDir, list: cc_approvals::Allowlist, private: bool) -> AppRan {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), true, |_| {}).await.expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    if private {
        app.set_sharing(&made.id, crate::Sharing::Private)
            .expect("private");
    }
    let project = app.projects().expect("list").remove(0);
    let app = app.with_allowlist(list).offering_as(TOOL, ToolClass::B);
    let routes = app.routes(app.ask_level(&project)).await.expect("routes");
    for reply in [
        r#"{"approach":"Find who decided.","look_for":["the decision"],"lookups":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find her"}]}"#,
        r#"{"step":"final_answer","claims":[],"caveats":["Nothing in the folder says who decided."]}"#,
    ] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let from = crate::now_millis() / 1000;
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &project,
            "Who decided?",
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let to = crate::now_millis() / 1000;
    let store = app.open_project(&project.id).expect("open");
    let graph = WorkGraph::new(&store).expect("graph");
    let approvals = (from..=to)
        .flat_map(|s| graph.of_run(&format!("ask-{s}")).expect("nodes"))
        .filter(|n| n.kind == WorkKind::Approval)
        .collect();
    AppRan {
        outcome: asked.outcome,
        frames,
        approvals,
    }
}

/// S069: the app's own ask reaches the list it was given, at the level the project's sharing gives: from
/// a Shared project (a Confidential turn) a call the list fixes in full runs, kept as the allowlist's yes.
#[tokio::test(flavor = "current_thread")]
async fn the_apps_own_ask_runs_a_call_its_list_fixes_in_full() {
    let t = TempDir::new("app-allowlist-ask-yes").expect("temp");
    let mut list = cc_approvals::Allowlist::new();
    list.add(
        entry(TOOL, json!({"name": "Helen Okafor"})),
        ApprovalClass::B,
    )
    .expect("added");
    let ran = ask_on(&t, list, false).await;
    assert!(
        !matches!(ran.outcome, Outcome::NeedsApproval { .. }),
        "{:?}",
        ran.outcome
    );
    assert!(
        ran.frames
            .iter()
            .any(|f| matches!(f, cc_core::Frame::ToolCalled { name, .. } if name == TOOL)),
        "resolve ran"
    );
    assert_eq!(ran.approvals.len(), 1, "{:?}", ran.approvals);
    assert_eq!(ran.approvals[0].props["answer"], "allowed");
    assert_eq!(ran.approvals[0].props["by"], "the allowlist");
}

/// S069: through the app's own ask, a call that fills its entry's open slot from a Shared project, whose
/// turns are Confidential, pauses the run: it ends needing approval, saying why, and nothing ran.
#[tokio::test(flavor = "current_thread")]
async fn the_apps_own_ask_pauses_on_a_slot_filled_from_a_shared_project() {
    let t = TempDir::new("app-allowlist-ask-pause").expect("temp");
    let ran = ask_on(&t, resolving(), false).await;
    let Outcome::NeedsApproval {
        ref tool,
        paused: Some(ref why),
        ..
    } = ran.outcome
    else {
        panic!("paused: {:?}", ran.outcome);
    };
    assert_eq!(tool, TOOL);
    assert!(why.contains("from Confidential material"), "{why}");
    assert!(matches!(
        ran.frames.last(),
        Some(cc_core::Frame::Ended { words, .. }) if words.starts_with("Paused for you: resolve(")
    ));
    assert!(
        !ran.frames
            .iter()
            .any(|f| matches!(f, cc_core::Frame::ToolCalled { name, .. } if name == TOOL)),
        "nothing ran"
    );
    assert_eq!(ran.approvals[0].props["answer"], "paused");
}

/// S069: through the app's own ask, from a Private project the same call is blocked: it does not run, the
/// block is said on the step list and kept on its step, and the run goes on to answer another way.
#[tokio::test(flavor = "current_thread")]
async fn the_apps_own_ask_blocks_a_slot_filled_from_a_private_project() {
    let t = TempDir::new("app-allowlist-ask-private").expect("temp");
    let ran = ask_on(&t, resolving(), true).await;
    assert!(
        !matches!(ran.outcome, Outcome::NeedsApproval { .. }),
        "{:?}",
        ran.outcome
    );
    assert!(ran.frames.iter().any(|f| matches!(
        f,
        cc_core::Frame::Noted { words } if words.starts_with("Blocked: resolve(") && words.contains("Private material")
    )));
    assert_eq!(ran.approvals[0].props["answer"], "blocked");
    assert_eq!(ran.approvals[0].props["by"], "the allowlist");
}
