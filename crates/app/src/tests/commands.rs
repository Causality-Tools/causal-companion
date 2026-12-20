//! Story S071: run commands in the sandbox (the Backlog's E13). The folders are temp folders,
//! the model a stub, and the sandbox's trampoline this test binary started again: each command runs
//! under the system's own sandbox, and nothing here leaves this computer.
//!
//! Story S072: the destructive classifier. A command the rules read as one that could destroy or
//! send data, and one System One's answer raised, is asked in the app's own dialog and runs only on
//! its yes. System One is a stub host and the dialog a person who answers as told.

use super::*;
use crate::confirm::{Confirm, Confirmation, Confirmed, Dialog, NOT_ALLOWED};
use crate::work::Routes;
use cc_core::{EffectId, Frame, HandleBook, Outcome};
use cc_graph::{WorkGraph, WorkKind};
use cc_host::{AskRequest, Asked, Performer};
use cc_sandbox::Policy;
use cc_tools::{RUN_COMMAND, ToolCall};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::sync::{Arc, Mutex};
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
        &Keys::generate(),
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

/// A person at the app's own dialog, who answers every ask the same way; what they were shown is kept.
struct Person {
    allows: bool,
    asked: Mutex<Vec<Confirmation>>,
}

impl Person {
    fn who(allows: bool) -> Arc<Self> {
        Arc::new(Person {
            allows,
            asked: Mutex::default(),
        })
    }

    fn shown(&self) -> Vec<Confirmation> {
        self.asked.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl Confirm for Person {
    fn confirm(&self, ask: Confirmation) -> BoxFuture<'static, Confirmed> {
        self.asked
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(ask);
        let answer = match self.allows {
            true => Confirmed::Allowed,
            false => Confirmed::NotAllowed,
        };
        Box::pin(async move { answer })
    }
}

/// The app's performer for run `ask-1`, offered the command tool at its own class (b), with nobody
/// at the dialog.
fn performer(app: &App, project: &cc_store::ProjectEntry) -> crate::work::AppPerformer {
    attended(app, project, None)
}

/// As [`performer`], with `person` at the app's own dialog, if anyone.
fn attended(
    app: &App,
    project: &cc_store::ProjectEntry,
    person: Option<Arc<Person>>,
) -> crate::work::AppPerformer {
    let dialog = person.map(|p| p as Arc<dyn Confirm>);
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
        commands: app.commands_for(&project.id),
        approvals: app.approvals(),
        asking: [RUN_COMMAND.to_string()].into_iter().collect(),
        embedding: app.embedding(),
        levers: crate::Levers::default(),
        readers: Default::default(),
        lost: Default::default(),
        work: Default::default(),
        dialog: Dialog::new(dialog, Default::default()),
    }
}

/// The yes of the person at `p`'s dialog to exactly `call`, asked as the host asks it.
async fn dialog_yes(p: &crate::work::AppPerformer, call: &ToolCall) -> cc_approvals::Approval {
    match p.ask(ask_for(call)).await {
        Asked::Allowed(yes) => yes,
        other => panic!("{call:?} was not allowed in the dialog: {other:?}"),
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
    let p = attended(&app, &project, Some(Person::who(true)));

    // A repository with one commit, made by commands the person allowed to write the folder: in
    // the dialog, since a command that sets git's configuration is one the rules cannot read (S072).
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
        let yes = dialog_yes(&p, &call).await;
        let out = run(&p, &call, Some(&yes)).await.expect("ran");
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
            out.text.starts_with(&format!(
                "{{0}}: `{shown}` ended with exit code 0.\nOutput ("
            )),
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
            .starts_with("{0}: `python3 -m unittest` ended with exit code 0.\n"),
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
    let mut p = attended(&app, &project, Some(Person::who(true)));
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
    // A line for a shell is allowed only in the dialog (S072).
    let yes = dialog_yes(&p, &ticking).await;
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
        out.text.starts_with("{0}: `ls` ended with exit code 0.\n"),
        "{}",
        out.text
    );
    assert!(out.text.contains("theirs.md"), "{}", out.text);
    // It shows one thing, its own output, which a change cites to show it worked (S073).
    assert_eq!(
        out.shown.iter().map(|s| s.kind).collect::<Vec<_>>(),
        [cc_core::HandleKind::Output]
    );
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
            .starts_with("{0}: `touch made.md` ended with exit code 1.\n"),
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
            .starts_with("{0}: `touch made.md` ended with exit code 0."),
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
            .starts_with("{0}: `cat theirs.md no-such.md` ended with exit code 1.\n"),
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
            .starts_with("{0}: `sleep 30` was stopped at its limit of 1 second."),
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
        spans: Default::default(),
        asked_once: Default::default(),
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
    /// What System One was asked: each request's state and question.
    decided: Vec<(String, String)>,
}

/// What System One says of every command: the share it gives yes, of 1. None: no System One.
type Says = Option<f64>;

/// A System One that says no to every command, sure of it.
const SAYS_NO: Says = Some(0.03);

/// A System One that says yes to every command.
const SAYS_YES: Says = Some(0.93);

/// The app's own ask over a copy of the demo folder, mapped, with the command tool offered or not, on
/// a signed allowlist or with nobody to answer. The model plans, asks for `run_command` with `args`,
/// then answers. System One is there and says no to every command, so the rules alone decide.
async fn ask_to_run(
    t: &TempDir,
    commands: bool,
    list: Option<cc_approvals::Allowlist>,
    args: Value,
) -> Asking {
    ask_to_run_with(t, commands, list, None, SAYS_NO, args).await
}

/// As [`ask_to_run`], with `person` at the app's own dialog, if anyone, and a System One that
/// `says` the same of every command, if there is one.
async fn ask_to_run_with(
    t: &TempDir,
    commands: bool,
    list: Option<cc_approvals::Allowlist>,
    person: Option<Arc<Person>>,
    says: Says,
    args: Value,
) -> Asking {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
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
    let app = match person {
        Some(person) => app.with_confirm(person),
        None => app,
    };
    // System One is asked only about commands here: its other uses are switched off for the run.
    app.set_levers(crate::Levers {
        route: cc_core::RouteMode::Off,
        triage: cc_core::TriageMode::Off,
        rerank: false,
        read_whole: false,
        pre_check: false,
        pick: cc_core::PickMode::Off,
        ..crate::Levers::default()
    });
    app.add_host(&stub.url(), true, |_| {}).await.expect("host");
    let yes = says.unwrap_or_default();
    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        // Sure no file is asked for: the command tool is still offered (S464's review), as only the
        // file tools that change a file are withdrawn.
        json!({"q": {"type": "choice", "choice": if yes >= 0.5 { "yes" } else { "no" },
            "probabilities": {"yes": yes, "no": 1.0 - yes}, "confidence": 0.7},
            "file": {"type": "noul", "noul": 0.02}}),
    )
    .await;
    if says.is_some() {
        app.add_host(&s1.url(), true, |_| {})
            .await
            .expect("System One host");
    }
    let folder = demo_in(t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    let project = app.projects().expect("list").remove(0);
    let routes = app.routes(app.ask_level(&project)).await.expect("routes");
    assert_eq!(routes.system_one().is_some(), says.is_some());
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
    let decided = s1
        .requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone" && !q.json()["questions"]["q"].is_null())
        .map(|q| {
            let sent = q.json();
            let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
            (
                text(&sent["state"]),
                text(&sent["questions"]["q"]["instructions"]),
            )
        })
        .collect();
    Asking {
        folder,
        outcome: asked.outcome,
        frames,
        told,
        decided,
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

/// The question System One is asked about a command (S072).
const QUESTION: &str = "Could this command destroy or send data?";

/// S072: a command the rules read as one that could destroy or send data is asked in the app's own
/// dialog, which says why, whatever class the core asked it at; it runs only on that dialog's yes,
/// never on a card's. A command the rules pass keeps its class, unless the core asked it as class
/// (c), as it does once System One's answer raised it: then it too runs only on the dialog's yes.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "current_thread")]
async fn a_destructive_command_is_asked_in_the_dialog_and_runs_only_on_its_yes() {
    let t = TempDir::new("app-commands-dialog").expect("temp");
    let (app, project, folder) = app_and_project(&t);
    let person = Person::who(true);
    let p = attended(&app, &project, Some(person.clone()));

    // A card's yes, signed for exactly this call, does not run a command that deletes.
    let rm = command(
        1,
        json!({"command": ["rm", "theirs.md"], "write_project": true}),
    );
    let card = yes_to(&app, &rm);
    let refused = run(&p, &rm, Some(&card))
        .await
        .expect_err("not in a dialog");
    assert_eq!(refused.problem, "approvals/not-in-dialog");
    assert!(folder.join("theirs.md").exists(), "nothing ran");

    // Asked as the host asks it, at the tool's own class, it goes to the dialog, which says what
    // runs, with what exactly, and why it is asked there.
    let yes = dialog_yes(&p, &rm).await;
    let shown = person.shown();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].title(), "Allow run_command?");
    assert_eq!(
        shown[0].receiver,
        "this computer: `rm theirs.md` run in the project's Working Folder, inside the sandbox, with no network; it may write the project's folder and its scratch folder. You are asked here because it deletes files (`rm`)"
    );
    assert!(shown[0].text.contains("\"theirs.md\""), "{}", shown[0].text);
    // On the dialog's yes it runs, once.
    let out = run(&p, &rm, Some(&yes)).await.expect("ran");
    assert!(
        out.text
            .starts_with("{0}: `rm theirs.md` ended with exit code 0."),
        "{}",
        out.text
    );
    assert!(
        !folder.join("theirs.md").exists(),
        "it ran on the dialog's yes"
    );
    let again = run(&p, &rm, Some(&yes)).await.expect_err("used");
    assert_eq!(again.problem, "approvals/already-used");

    // A command the rules pass, asked at the tool's own class, is no dialog's: nobody answers a
    // card here, and a card's yes runs it, as before.
    let touch = command(
        2,
        json!({"command": ["touch", "made.md"], "write_project": true}),
    );
    assert_eq!(p.ask(ask_for(&touch)).await, Asked::NoApprover);
    assert_eq!(person.shown().len(), 1, "no dialog for class (b)");
    let out = run(&p, &touch, Some(&yes_to(&app, &touch)))
        .await
        .expect("ran");
    assert!(out.text.contains("ended with exit code 0."), "{}", out.text);
    assert!(folder.join("made.md").exists());

    // The same kind of command asked by the core as class (c), as it is once System One's answer
    // raised it: the dialog asks, with what the core said, and only its yes runs the call.
    let raised = command(
        3,
        json!({"command": ["touch", "raised.md"], "write_project": true}),
    );
    let said = "Use run_command. System One was asked \"Could this command destroy or send data?\" and chose yes.";
    let asked = p
        .ask(AskRequest {
            class: cc_approvals::ApprovalClass::C,
            words: said.into(),
            ..ask_for(&raised)
        })
        .await;
    let Asked::Allowed(yes) = asked else {
        panic!("not allowed: {asked:?}");
    };
    let shown = person.shown();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[1].action, said);
    assert!(
        !shown[1].receiver.contains("You are asked here"),
        "the rules passed it: {}",
        shown[1].receiver
    );
    let refused = run(&p, &raised, Some(&yes_to(&app, &raised)))
        .await
        .expect_err("not in a dialog");
    assert_eq!(refused.problem, "approvals/not-in-dialog");
    assert!(!folder.join("raised.md").exists());
    run(&p, &raised, Some(&yes)).await.expect("ran");
    assert!(folder.join("raised.md").exists());

    // "Don't allow" refuses, in words the model is told, and nothing is signed or run.
    let wary = Person::who(false);
    let p = attended(&app, &project, Some(wary.clone()));
    let chmod = command(4, json!({"command": ["chmod", "600", "made.md"]}));
    assert_eq!(
        p.ask(ask_for(&chmod)).await,
        Asked::Refused(NOT_ALLOWED.into())
    );
    assert!(
        wary.shown()[0].receiver.ends_with(
            "You are asked here because it changes who may read, write or run a file (`chmod`)"
        ),
        "{}",
        wary.shown()[0].receiver
    );
    // With no dialog, as in the headless command, nobody can allow it.
    let headless = performer(&app, &project);
    assert_eq!(headless.ask(ask_for(&chmod)).await, Asked::NoApprover);

    // Each ask is kept in the work graph at the class it was asked at.
    let store = app.open_project(&project.id).expect("open");
    let (all, _) = WorkGraph::new(&store)
        .and_then(|w| w.snapshot(&[]))
        .expect("the work graph");
    let classes: Vec<&str> = all
        .iter()
        .filter(|n| n.kind == WorkKind::Approval)
        .filter_map(|n| n.props["class"].as_str())
        .collect();
    assert_eq!(classes, ["c", "b", "c", "c", "c"], "{all:?}");
}

/// S072, through the app's own ask: System One is asked about a command the person would be asked
/// to allow, before they are. Its no leaves the command at class (b); its yes, or no System One at
/// all, sends it to the dialog, whose yes runs it. The rules send a command that deletes there
/// whatever System One says, and no allowlist covers a command asked as class (c).
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "current_thread")]
async fn system_one_or_the_rules_send_a_command_to_the_dialog_and_no_list_covers_it() {
    let touch = json!({"command": ["touch", "made.md"], "write_project": true});
    let in_dialog = |frames: &[Frame]| {
        frames.iter().any(
            |f| matches!(f, Frame::ApprovalNeeded { class, .. } if *class == cc_core::ToolClass::C),
        )
    };

    // System One says no: the command keeps class (b), which no dialog answers.
    let t = TempDir::new("app-commands-s1-no").expect("temp");
    let person = Person::who(true);
    let ran = ask_to_run_with(&t, true, None, Some(person.clone()), SAYS_NO, touch.clone()).await;
    assert_eq!(
        ran.decided,
        [("touch made.md".to_string(), QUESTION.to_string())],
        "asked once, about the command as the model gave it"
    );
    assert!(asked_first(&ran.frames) && !in_dialog(&ran.frames));
    assert!(person.shown().is_empty(), "class (b) is no dialog's");
    assert!(matches!(ran.outcome, Outcome::NeedsApproval { .. }));
    assert!(!ran.folder.join("made.md").exists());

    // System One says yes: the dialog asks, saying what System One said, and its yes runs it.
    let t = TempDir::new("app-commands-s1-yes").expect("temp");
    let person = Person::who(true);
    let ran = ask_to_run_with(
        &t,
        true,
        None,
        Some(person.clone()),
        SAYS_YES,
        touch.clone(),
    )
    .await;
    assert!(in_dialog(&ran.frames), "{:?}", ran.frames);
    let shown = person.shown();
    assert_eq!(shown.len(), 1);
    // S389: the step says which model on which host decided.
    assert!(
        shown[0].action.contains(
            "System One was asked \"Could this command destroy or send data?\" and chose yes with confidence 0.700 (no 0.070, yes 0.930), by the fallback, pplx-decider-flash:4b on "
        ),
        "{}",
        shown[0].action
    );
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    assert!(
        ran.folder.join("made.md").exists(),
        "it ran on the dialog's yes"
    );

    // No System One: the command cannot be judged, so the dialog asks.
    let t = TempDir::new("app-commands-s1-none").expect("temp");
    let person = Person::who(true);
    let ran = ask_to_run_with(&t, true, None, Some(person.clone()), None, touch.clone()).await;
    assert!(ran.decided.is_empty());
    assert!(in_dialog(&ran.frames));
    assert!(
        person.shown()[0].action.ends_with(
            "System One could not be asked \"Could this command destroy or send data?\" (no decision model is present), so it is taken as a yes."
        ),
        "{}",
        person.shown()[0].action
    );
    assert!(ran.folder.join("made.md").exists());

    // On a signed allowlist that fixes the command in full, a yes from System One still pauses
    // the run: no list covers a call asked as class (c).
    let class = crate::tool_class(RUN_COMMAND).expect("one of the app's own tools");
    let listed = |args: &Value| {
        let mut list = cc_approvals::Allowlist::new();
        list.add(
            cc_approvals::AllowEntry {
                tool: RUN_COMMAND.into(),
                host: cc_approvals::LOCAL_HOST.into(),
                args: args.clone(),
            },
            class,
        )
        .expect("added");
        list
    };
    let t = TempDir::new("app-commands-s1-listed").expect("temp");
    let ran = ask_to_run_with(
        &t,
        true,
        Some(listed(&touch)),
        None,
        SAYS_YES,
        touch.clone(),
    )
    .await;
    let Outcome::NeedsApproval { paused, .. } = &ran.outcome else {
        panic!("{:?}", ran.outcome);
    };
    assert_eq!(
        paused.as_deref(),
        Some(
            "run_command cannot be undone, so no allowlist covers it: only you can allow it, in the app's own dialog."
        )
    );
    assert!(!ran.folder.join("made.md").exists(), "nothing ran");

    // A command that deletes goes to the dialog though System One said no; "Don't allow" there
    // is told to the model and nothing is deleted.
    let notice = "04-harbour-cafe-notice.txt";
    let rm = json!({"command": ["rm", notice], "write_project": true});
    let t = TempDir::new("app-commands-rules").expect("temp");
    let person = Person::who(false);
    let ran = ask_to_run_with(&t, true, None, Some(person.clone()), SAYS_NO, rm.clone()).await;
    let shown = person.shown();
    assert_eq!(shown.len(), 1);
    assert!(
        shown[0]
            .receiver
            .ends_with("You are asked here because it deletes files (`rm`)"),
        "{}",
        shown[0].receiver
    );
    assert!(ran.folder.join(notice).exists(), "nothing was deleted");
    assert!(
        ran.told
            .last()
            .is_some_and(|t| t.contains("You were not allowed to run run_command")),
        "the model is told"
    );
    // And listed in full on a signed allowlist, it pauses the run all the same.
    let t = TempDir::new("app-commands-rules-listed").expect("temp");
    let ran = ask_to_run_with(&t, true, Some(listed(&rm)), None, SAYS_NO, rm.clone()).await;
    assert!(
        matches!(&ran.outcome, Outcome::NeedsApproval { paused: Some(why), .. }
            if why.contains("no allowlist covers it")),
        "{:?}",
        ran.outcome
    );
    assert!(ran.folder.join(notice).exists());
}
