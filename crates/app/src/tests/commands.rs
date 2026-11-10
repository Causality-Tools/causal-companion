//! Story S071: run commands in the sandbox (E13-Files-Shell-and-Code.md). The folders are temp folders,
//! the model a stub, and the sandbox's trampoline this test binary started again: each command runs
//! under the system's own sandbox, and nothing here leaves this computer.

use super::*;
use crate::confirm::Dialog;
use crate::work::Routes;
use cc_core::{EffectId, Frame, HandleBook, Outcome};
use cc_graph::{WorkGraph, WorkKind};
use cc_host::{AskRequest, Asked, Performer};
use cc_sandbox::Policy;
use cc_tools::{RUN_COMMAND, ToolCall};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::sync::Mutex;
use std::time::Duration;

/// The sandbox's trampoline: this test binary, started with the trampoline's arguments after its mode.
#[test]
fn trampoline() {
    let args: Vec<OsString> = std::env::args_os().collect();
    if let Some(at) = args.iter().position(|a| a == cc_sandbox::MODE) {
        std::process::exit(i32::from(cc_sandbox::sandboxed(&args[at + 1..])));
    }
}

/// The trampoline for these tests: this binary running only [`trampoline`].
fn trampoline_launch() -> cc_sandbox::Launch {
    cc_sandbox::Launch {
        program: std::env::current_exe().expect("this test"),
        args: [
            "--exact",
            "tests::commands::trampoline",
            "--nocapture",
            "--",
        ]
        .map(OsString::from)
        .to_vec(),
    }
}

/// The person's own file in the project's folder, as they wrote it.
const THEIRS: &str = "The quay lights fail in fog.\nThe pilot asked for beacons.\n";

/// An app opened with the command tool, its sandbox started through this test binary, and a project
/// whose Working Folder holds one file of the person's, `theirs.md`.
fn app_and_project(t: &TempDir) -> (App, cc_store::ProjectEntry, PathBuf) {
    let app = App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
    .with_command_tool()
    .with_sandbox(trampoline_launch());
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("theirs.md"), THEIRS).expect("theirs");
    app.new_project("Demo", &folder).expect("made");
    let p = app.projects().expect("list").remove(0);
    (app, p, folder)
}

/// The app's performer for run `ask-1`, offered the command tool at its own class (b).
fn performer(app: &App, project: &cc_store::ProjectEntry) -> crate::work::AppPerformer {
    crate::work::AppPerformer {
        drawn: Mutex::new(Vec::new()),
        store: Mutex::new(app.open_project(&project.id).expect("open")),
        routes: Routes::default(),
        project: project.id.clone(),
        run: "ask-1".into(),
        system_one: None,
        routed: Mutex::new(None),
        web: None,
        pages: None,
        commands: app.commands_for(&project.id),
        approvals: app.approvals(),
        asking: [RUN_COMMAND.to_string()].into_iter().collect(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: Default::default(),
        lost: Default::default(),
        work: Default::default(),
        dialog: Dialog::new(None, Default::default()),
    }
}

fn command(id: u32, args: Value) -> ToolCall {
    ToolCall {
        id: EffectId(id),
        name: RUN_COMMAND.into(),
        args,
    }
}

/// The ask the host makes before `call` runs, at `run_command`'s own class, (b).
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

/// A signed yes to exactly `call` in run `ask-1`, as a card's would be.
fn yes_to(app: &App, call: &ToolCall) -> cc_approvals::Approval {
    app.approvals()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .grant(
            "ask-1",
            &call.hash(),
            crate::now_millis() + cc_approvals::LIFETIME_MILLIS,
        )
}

async fn run(
    p: &crate::work::AppPerformer,
    call: &ToolCall,
    approval: Option<&cc_approvals::Approval>,
) -> std::result::Result<cc_tools::ToolResult, cc_core::Failure> {
    p.tool(call.clone(), &HandleBook::default(), approval).await
}

/// The policy a call runs under is read from the call: the read-only policy for a command known only
/// to read; else the project command policy, which writes the project's folder only when the call says
/// so. No command is given the gateway's proxy, so none reaches the network.
#[test]
fn a_command_runs_under_the_read_only_or_the_project_command_policy_with_no_network() {
    let project = std::env::temp_dir();
    let policy = |args: Value| {
        let planned = cc_tools::plan_command(&project, &command(1, args)).expect("planned");
        crate::commands::policy(&planned, &project)
    };
    assert_eq!(
        policy(json!({"command": ["ls", "-la"]})),
        Policy::ReadOnlyCommand {
            project: project.clone()
        }
    );
    assert_eq!(
        policy(json!({"command": ["touch", "made.md"]})),
        Policy::ProjectCommand {
            project: project.clone(),
            writes_project: false,
            proxy: None,
        }
    );
    assert_eq!(
        policy(json!({"command": ["touch", "made.md"], "write_project": true})),
        Policy::ProjectCommand {
            project: project.clone(),
            writes_project: true,
            proxy: None,
        }
    );
    // A known command asked to write the project's folder is no longer one known only to read.
    assert_eq!(
        policy(json!({"command": ["ls"], "write_project": true})),
        Policy::ProjectCommand {
            project: project.clone(),
            writes_project: true,
            proxy: None,
        }
    );
    // The network cannot be asked for: such a call has no plan, so nothing runs.
    let asked = command(2, json!({"command": ["ls"], "network": true}));
    assert!(cc_tools::plan_command(&project, &asked).is_err());
    // A program is looked for where the child that runs it looks for the tools it starts.
    assert_eq!(cc_tools::PROGRAM_FOLDERS, cc_sandbox::TOOL_FOLDERS);
}

/// Where the Command Line Tools keep the developer tools; false on a Mac without them, where the
/// tests that run one have nothing to run.
#[cfg(target_os = "macos")]
fn developer_tools() -> bool {
    let tools = std::path::Path::new(cc_tools::DEVELOPER_TOOLS);
    tools.join("git").is_file() && tools.join("python3").is_file()
}

/// The developer tools run as commands. The four git commands known only to read run unasked, end
/// well, write nothing to their error output and leave no note: the tool itself runs, not the
/// system's stand-in for it, whose complaint under the policy that writes nothing would read as a
/// refusal. A project's tests run on a yes, through the stand-in, not approved to write the folder.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "current_thread")]
async fn git_known_only_to_read_ends_well_unasked_and_a_projects_tests_run_on_a_yes() {
    if !developer_tools() {
        println!("no Command Line Tools here: nothing to run");
        return;
    }
    let t = TempDir::new("app-commands-tools").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let p = performer(&app, &project);

    // A repository with one commit, made by commands the person allowed to write the folder.
    let setting = ["git", "-c", "gc.auto=0", "-c", "maintenance.auto=false"];
    let who = ["-c", "user.name=A", "-c", "user.email=a@example.invalid"];
    for (id, words) in [
        &["init"][..],
        &["add", "theirs.md"],
        &["commit", "-m", "first"],
    ]
    .into_iter()
    .enumerate()
    {
        let words = [&setting[..], &who[..], words].concat();
        let call = command(
            10 + id as u32,
            json!({"command": words, "write_project": true}),
        );
        assert!(!cc_tools::read_only_command(&call), "{words:?}");
        let out = run(&p, &call, Some(&yes_to(&app, &call)))
            .await
            .expect("ran");
        assert!(
            out.text.contains(" ended with exit code 0."),
            "{}",
            out.text
        );
    }
    std::fs::write(folder.join("theirs.md"), format!("{THEIRS}Lit at dusk.\n")).expect("changed");

    for (id, (words, shows)) in [
        (&["git", "status"][..], "modified:   theirs.md"),
        (&["git", "diff"], "+Lit at dusk."),
        (&["git", "log", "--oneline"], "first"),
        (&["git", "show", "--stat"], "theirs.md | 2 ++"),
    ]
    .into_iter()
    .enumerate()
    {
        let call = command(20 + id as u32, json!({"command": words}));
        let out = run(&p, &call, None).await.expect("ran unasked");
        let shown = words.join(" ");
        assert!(
            out.text
                .starts_with(&format!("`{shown}` ended with exit code 0.\nOutput (")),
            "{}",
            out.text
        );
        assert!(out.text.contains(shows), "{}", out.text);
        assert!(!out.text.contains("Error output"), "{}", out.text);
        assert!(!out.text.contains("sandbox refused"), "{}", out.text);
        assert_eq!(p.noted(call.id), None, "{shown} ended well");
    }

    // The project's own tests, as its README would name them.
    std::fs::write(
        folder.join("tally.py"),
        "def tally(text):\n    return len(text.split())\n",
    )
    .expect("code");
    std::fs::write(
        folder.join("test_tally.py"),
        "import unittest\nfrom tally import tally\n\n\nclass TallyTest(unittest.TestCase):\n    \
         def test_two(self):\n        self.assertEqual(tally('the lamp'), 2)\n",
    )
    .expect("test");
    let tests = command(30, json!({"command": ["python3", "-m", "unittest"]}));
    let refused = run(&p, &tests, None).await.expect_err("it asks");
    assert_eq!(refused.problem, "approvals/check-failed");
    let out = run(&p, &tests, Some(&yes_to(&app, &tests)))
        .await
        .expect("ran");
    assert!(
        out.text
            .starts_with("`python3 -m unittest` ended with exit code 0.\n"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("Ran 1 test") && out.text.contains("\nOK"),
        "{}",
        out.text
    );
    assert_eq!(p.noted(tests.id), None);
    assert!(
        !folder.join("__pycache__").exists(),
        "the folder is not written"
    );
}

/// A run that is stopped stops its command: the call that waits on it is dropped, and the command
/// and what it started are ended there, long before its limit. A command known only to read, which
/// runs unasked, is given a shorter time than one the person allowed.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "current_thread")]
async fn a_stopped_run_stops_its_command_and_an_unasked_command_is_given_less_time() {
    let t = TempDir::new("app-commands-stopped").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let mut p = performer(&app, &project);
    // Given two minutes here, so a command this test failed to stop would not run on for five.
    let given = Duration::from_secs(120);
    if let Some(commands) = p.commands.as_mut() {
        commands.limits.time = given;
    }

    // A command that never ends by itself, writing a line every tenth of a second.
    let ticks = folder.join("ticks.md");
    let ticking = command(
        1,
        json!({
            "command": ["sh", "-c", "while :; do echo tick >> ticks.md; sleep 0.1; done"],
            "write_project": true,
        }),
    );
    let yes = yes_to(&app, &ticking);
    let cancel = cc_host::Cancel::new();
    // The run is stopped once the command has begun, or after twenty seconds if it never does.
    let stops = {
        let (cancel, ticks) = (cancel.clone(), ticks.clone());
        std::thread::spawn(move || {
            let waited = std::time::Instant::now();
            while !ticks.exists() && waited.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(20));
            }
            cancel.cancel();
        })
    };
    let stopped = cancel.until(run(&p, &ticking, Some(&yes))).await;
    stops.join().expect("joined");
    assert!(
        stopped.is_none(),
        "the run was stopped while its command ran"
    );
    assert!(ticks.exists(), "the command had begun");
    // It was ended: what it wrote stops growing, long before the time it was given.
    let size = || std::fs::metadata(&ticks).map(|m| m.len()).unwrap_or(0);
    let waited = std::time::Instant::now();
    let mut last = size();
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let now = size();
        if now == last {
            break;
        }
        last = now;
        assert!(
            waited.elapsed() < Duration::from_secs(20),
            "the command ran on"
        );
    }
    assert_eq!(p.noted(ticking.id), None, "nobody waits for its note");

    // Unasked, a command is given a minute; allowed, what the app gives a command.
    let commands = p.commands.as_ref().expect("offered");
    let planned =
        |args: Value| cc_tools::plan_command(&folder, &command(2, args)).expect("planned");
    let unasked = Duration::from_secs(cc_tools::READ_ONLY_SECONDS);
    assert!(unasked < given && unasked < Duration::from_secs(cc_tools::COMMAND_SECONDS));
    assert_eq!(
        commands
            .limits_of(&planned(json!({"command": ["tail", "-f", "theirs.md"]})))
            .time,
        unasked
    );
    assert_eq!(
        commands
            .limits_of(&planned(json!({"command": ["sh", "check.sh"]})))
            .time,
        given
    );
}

/// A known read-only command runs with no approval, in the project's folder; any other command is
/// refused without the person's signed yes to exactly it, and on that yes it runs under the project
/// command policy: it writes the project's folder only when the call it was allowed as says so.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "current_thread")]
async fn a_read_only_command_runs_unasked_and_any_other_only_on_its_yes() {
    let t = TempDir::new("app-commands-run").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let p = performer(&app, &project);

    // Known only to read: no approval, and it reads the project's folder, where it starts.
    let ls = command(1, json!({"command": ["ls"]}));
    let out = run(&p, &ls, None).await.expect("ran");
    assert!(
        out.text.starts_with("`ls` ended with exit code 0.\n"),
        "{}",
        out.text
    );
    assert!(out.text.contains("theirs.md"), "{}", out.text);
    assert!(out.shown.is_empty());
    let cat = command(2, json!({"command": ["cat", "theirs.md"]}));
    let out = run(&p, &cat, None).await.expect("ran");
    assert!(
        out.text.contains("The pilot asked for beacons."),
        "{}",
        out.text
    );
    assert_eq!(p.noted(cat.id), None, "it ended well");

    // Any other command: refused with no approval, and with the approval of another call.
    let touch = command(3, json!({"command": ["touch", "made.md"]}));
    let refused = run(&p, &touch, None).await.expect_err("refused");
    assert_eq!(refused.problem, "approvals/check-failed");
    let other = yes_to(&app, &ls);
    let refused = run(&p, &touch, Some(&other)).await.expect_err("refused");
    assert!(refused.problem.starts_with("approvals/"), "{refused:?}");
    assert!(!folder.join("made.md").exists());

    // On its own yes it runs, under the project command policy: not approved to write the project's
    // folder, the sandbox refuses the write, and the step is told its exit code and its last lines.
    let yes = yes_to(&app, &touch);
    let out = run(&p, &touch, Some(&yes)).await.expect("ran");
    assert!(
        out.text
            .starts_with("`touch made.md` ended with exit code 1.\n"),
        "{}",
        out.text
    );
    assert!(!folder.join("made.md").exists(), "the sandbox held");
    let note = p.noted(touch.id).expect("a note for the step");
    assert!(
        note.starts_with("`touch made.md` ended with exit code 1. Its last 1 line:\n"),
        "{note}"
    );
    assert!(note.contains("made.md"), "{note}");
    assert_eq!(p.noted(touch.id), None, "said once");

    // Allowed to write the project's folder, it does.
    let writes = command(
        4,
        json!({"command": ["touch", "made.md"], "write_project": true}),
    );
    let yes = yes_to(&app, &writes);
    let out = run(&p, &writes, Some(&yes)).await.expect("ran");
    assert!(
        out.text
            .starts_with("`touch made.md` ended with exit code 0."),
        "{}",
        out.text
    );
    assert!(folder.join("made.md").exists());
    // A yes runs its call once.
    let again = run(&p, &writes, Some(&yes)).await.expect_err("used");
    assert_eq!(again.problem, "approvals/already-used");

    // A known command asked to write the project's folder asks like any other.
    let ls_writes = command(5, json!({"command": ["ls"], "write_project": true}));
    let refused = run(&p, &ls_writes, None).await.expect_err("refused");
    assert_eq!(refused.problem, "approvals/check-failed");

    // The command that ran on a yes is a work-graph action under it; the read-only ones are not.
    let store = app.open_project(&project.id).expect("open");
    let (all, _) = WorkGraph::new(&store)
        .and_then(|w| w.snapshot(&[]))
        .expect("the work graph");
    let actions = all
        .iter()
        .filter(|n| n.kind == WorkKind::Action && n.props["tool"] == RUN_COMMAND)
        .count();
    assert_eq!(actions, 2, "{all:?}");
}

/// A command that ends with another exit code than 0 shows that code and its last lines, to the model
/// and on its step; one that runs past its limit is stopped and says so; a file outside the project's
/// folder is not read.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "current_thread")]
async fn a_failed_command_shows_its_code_and_tail_and_one_past_its_limit_is_stopped() {
    let t = TempDir::new("app-commands-ends").expect("temp");
    let (app, project, _folder) = app_and_project(&t);
    let outside = t.path().join("outside.md");
    std::fs::write(&outside, "Not the project's.\n").expect("outside");
    let mut p = performer(&app, &project);

    let missing = command(1, json!({"command": ["cat", "theirs.md", "no-such.md"]}));
    let out = run(&p, &missing, None).await.expect("ran");
    assert!(
        out.text
            .starts_with("`cat theirs.md no-such.md` ended with exit code 1.\n"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("The pilot asked for beacons."),
        "{}",
        out.text
    );
    assert!(
        out.text
            .contains("\nError output (1 line):\ncat: no-such.md: No such file or directory"),
        "{}",
        out.text
    );
    assert_eq!(
        p.noted(missing.id).as_deref(),
        Some(
            "`cat theirs.md no-such.md` ended with exit code 1. Its last 1 line:\ncat: no-such.md: No such file or directory"
        )
    );

    // A file beside the project's folder: the sandbox refuses the read, and the model is told.
    let reach = command(
        2,
        json!({"command": ["cat", outside.display().to_string()]}),
    );
    let out = run(&p, &reach, None).await.expect("ran");
    assert!(!out.text.contains("Not the project's."), "{}", out.text);
    assert!(
        out.text
            .contains("The sandbox refused it, by its own report: it tried to read or write"),
        "{}",
        out.text
    );
    assert!(p.noted(reach.id).is_some());

    // Past its limit, here a second, it is stopped.
    if let Some(commands) = p.commands.as_mut() {
        commands.limits.time = Duration::from_secs(1);
    }
    let sleeps = command(3, json!({"command": ["sleep", "30"]}));
    let yes = yes_to(&app, &sleeps);
    let out = run(&p, &sleeps, Some(&yes)).await.expect("ran");
    // (The test trampoline's own harness writes a line before it becomes the command.)
    assert!(
        out.text
            .starts_with("`sleep 30` was stopped at its limit of 1 second."),
        "{}",
        out.text
    );
    assert!(
        p.noted(sleeps.id)
            .is_some_and(|n| n.starts_with("`sleep 30` was stopped at its limit of 1 second.")),
    );
}

/// A call the tool cannot take is the model's to correct and runs nothing; a command that cannot be
/// run as asked is never put to the person; a run not offered the tool has none; and where the
/// sandbox fails its check no command runs, with why.
#[tokio::test(flavor = "current_thread")]
async fn a_command_that_cannot_run_says_why_and_is_never_asked_about() {
    let t = TempDir::new("app-commands-refused").expect("temp");
    let (app, project, _folder) = app_and_project(&t);
    let p = performer(&app, &project);

    // A line for a shell is no command: it is not known only to read, so it asks, and allowed it is
    // still not run.
    let shell = command(1, json!({"command": "ls -la | wc -l"}));
    let refused = run(&p, &shell, None).await.expect_err("it asks");
    assert_eq!(refused.problem, "approvals/check-failed");
    let yes = yes_to(&app, &shell);
    let told = run(&p, &shell, Some(&yes)).await.expect_err("corrected");
    assert_eq!(told.message, "run_command: command must be a list.");

    // Asked about, a command with no such program, or one that wants the network, is blocked with
    // why: the person is not asked to allow what would not run.
    for (args, why) in [
        (
            json!({"command": ["no-such-program-here"]}),
            "run_command: there is no program named no-such-program-here among the system's own tools or in /usr/local/bin; name one of those, or a program by its path inside the project's folder",
        ),
        (
            json!({"command": ["ls"], "network": true}),
            "run_command could not run: Commands reach no network yet, so the command was not run",
        ),
    ] {
        let call = command(2, args);
        assert_eq!(p.ask(ask_for(&call)).await, Asked::Blocked(why.into()));
    }
    // One that can run names what it runs and what it may reach; nobody is here to answer a card.
    let call = command(3, json!({"command": ["touch", "made.md"]}));
    assert_eq!(p.ask(ask_for(&call)).await, Asked::NoApprover);

    // A run that was not offered the tool has none.
    let without = crate::work::AppPerformer {
        commands: None,
        ..performer(&app, &project)
    };
    let ls = command(4, json!({"command": ["ls"]}));
    let told = run(&without, &ls, None).await.expect_err("no such tool");
    assert_eq!(told.problem, "tools/unknown-tool");

    // A sandbox that fails its check: commands stay off, saying why, also one known only to read.
    let off = app.with_sandbox(cc_sandbox::Launch {
        program: t.path().join("no-trampoline-here"),
        args: Vec::new(),
    });
    let p = performer(&off, &project);
    let told = run(&p, &ls, None).await.expect_err("off");
    assert_eq!(told.problem, "sandbox/off");
    assert!(
        told.message
            .starts_with("Add-ons and project commands are installed but off: "),
        "{}",
        told.message
    );
}

/// What the app's own ask did with the command tool.
struct Asking {
    folder: PathBuf,
    outcome: Outcome,
    frames: Vec<Frame>,
    /// Each chat request's body from the plan on, as the model was sent it.
    told: Vec<String>,
}

/// The app's own ask over a copy of the demo folder, mapped, with the command tool offered or not, on
/// a signed allowlist or with nobody to answer. The model plans, asks for `run_command` with `args`,
/// then answers.
async fn ask_to_run(
    t: &TempDir,
    commands: bool,
    list: Option<cc_approvals::Allowlist>,
    args: Value,
) -> Asking {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
    .with_sandbox(trampoline_launch());
    let app = if commands {
        app.with_command_tool()
    } else {
        app
    };
    let app = match list {
        Some(list) => app.with_allowlist(list),
        None => app,
    };
    app.add_host(&stub.url(), true, |_| {}).await.expect("host");
    let folder = demo_in(t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    let project = app.projects().expect("list").remove(0);
    let routes = app.routes(app.ask_level(&project)).await.expect("routes");
    let before = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .count();
    let call = json!({"step": "call_tools", "calls": [
        {"name": "run_command", "args": args, "why": "see what the folder holds"}
    ]});
    for reply in [
        r#"{"approach":"Look at the folder.","look_for":["the files"],"tools":["run_command"]}"#
            .to_string(),
        call.to_string(),
        r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#
            .to_string(),
    ] {
        stub.script_chat(ChatScript::answer(&reply));
    }
    let mut frames = Vec::new();
    let asked = app
        .ask(
            &project,
            "What does the folder hold?",
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let told = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .skip(before)
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .collect();
    Asking {
        folder,
        outcome: asked.outcome,
        frames,
        told,
    }
}

fn asked_first(frames: &[Frame]) -> bool {
    frames
        .iter()
        .any(|f| matches!(f, Frame::ApprovalNeeded { .. }))
}

/// Through the app's own ask, opened with the command tool: a known read-only command runs without
/// asking and the model reads what it wrote; a command that fails shows its exit code and tail on
/// its step.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "current_thread")]
async fn a_question_offered_the_command_tool_runs_a_read_only_command_without_asking() {
    let t = TempDir::new("app-commands-ask").expect("temp");
    let ran = ask_to_run(&t, true, None, json!({"command": ["ls"]})).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    assert!(ran.told[0].contains("run_command"), "offered in the plan");
    assert!(!asked_first(&ran.frames), "a read-only command never asks");
    assert!(
        ran.told
            .last()
            .is_some_and(|t| t.contains("04-harbour-cafe-notice.txt")),
        "the model read what the command wrote"
    );

    let t = TempDir::new("app-commands-ask-fails").expect("temp");
    let ran = ask_to_run(&t, true, None, json!({"command": ["cat", "no-such.md"]})).await;
    assert!(
        ran.frames.iter().any(|f| matches!(f, Frame::Noted { words }
            if words == "`cat no-such.md` ended with exit code 1. Its last 1 line:\ncat: no-such.md: No such file or directory")),
        "{:?}",
        ran.frames
    );
    assert!(
        ran.told
            .last()
            .is_some_and(|t| t.contains("`cat no-such.md` ended with exit code 1.")),
        "the model is told the exit code"
    );
}

/// Any other command asks first. With nobody there the run ends needing approval and nothing ran; on a
/// signed allowlist that fixes the command in full it runs on the list's yes; and an app not opened
/// with the command tool offers a question none.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "current_thread")]
async fn any_other_command_asks_first_and_runs_only_when_allowed() {
    let touch = json!({"command": ["touch", "made.md"], "write_project": true});
    let t = TempDir::new("app-commands-ask-b").expect("temp");
    let ran = ask_to_run(&t, true, None, touch.clone()).await;
    assert!(asked_first(&ran.frames), "asked before it runs");
    assert!(
        matches!(ran.outcome, Outcome::NeedsApproval { ref tool, .. } if tool == RUN_COMMAND),
        "{:?}",
        ran.outcome
    );
    assert!(!ran.folder.join("made.md").exists(), "nothing ran");

    let class = crate::tool_class(RUN_COMMAND).expect("one of the app's own tools");
    assert_eq!(class, cc_approvals::ApprovalClass::B);
    let mut list = cc_approvals::Allowlist::new();
    list.add(
        cc_approvals::AllowEntry {
            tool: RUN_COMMAND.into(),
            host: cc_approvals::LOCAL_HOST.into(),
            args: touch.clone(),
        },
        class,
    )
    .expect("added");
    let t = TempDir::new("app-commands-ask-listed").expect("temp");
    let ran = ask_to_run(&t, true, Some(list), touch.clone()).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    assert!(
        ran.folder.join("made.md").exists(),
        "it ran on the list's yes"
    );

    let t = TempDir::new("app-commands-ask-off").expect("temp");
    let ran = ask_to_run(&t, false, None, json!({"command": ["ls"]})).await;
    assert!(!ran.told[0].contains("run_command"), "not offered");
    assert!(!asked_first(&ran.frames));
}
