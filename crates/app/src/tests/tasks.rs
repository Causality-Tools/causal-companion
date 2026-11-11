//! Story S114: scheduled tasks (E19-Scheduled-Tasks-and-Search.md). A task is saved with its words,
//! project, allowlist and budget, approved under the keychain's key with the egress mode it runs under,
//! and run on its schedule as a question in the project's chat. The runs here use `resolve`, a read tool,
//! offered as class (b) to stand in for one that acts, as S069's tests do.

use super::*;
use cc_approvals::AllowEntry;
use cc_core::{Budget, ToolClass};
use serde_json::json;

const TOOL: &str = "resolve";
const HOUR: u64 = 60 * 60 * 1000;
const DAY: u64 = 24 * HOUR;
/// Monday 2 November 2026, 00:00 UTC.
const MONDAY: u64 = 1_793_577_600_000;

fn a_key() -> ApprovalKey {
    ApprovalKey::new(*Key::generate().as_bytes())
}

fn resolving(args: serde_json::Value) -> AllowEntry {
    AllowEntry {
        tool: TOOL.into(),
        host: cc_approvals::LOCAL_HOST.into(),
        args,
    }
}

fn daily_at(minute: u16) -> Schedule {
    Schedule {
        weekday: None,
        minute,
        offset: 0,
    }
}

fn draft(project: &str, allowlist: Vec<AllowEntry>, budget: Budget) -> TaskDraft {
    TaskDraft {
        words: "Who decided?".into(),
        project: project.into(),
        allowlist,
        budget,
        schedule: daily_at(7 * 60),
    }
}

/// S114: a schedule falls every day, or on one day of the week, at a time of the person's day, read
/// through the offset from UTC the window gave.
#[test]
fn a_schedule_falls_daily_or_weekly_at_the_persons_time() {
    // 1 January 1970, the epoch, was a Thursday: Monday 2 November 2026 is a Monday.
    assert_eq!((MONDAY / DAY + 3) % 7, 0);
    let daily = daily_at(7 * 60 + 30);
    let at = MONDAY + 7 * HOUR + 30 * 60 * 1000;
    assert_eq!(daily.last_at(at), at, "at its time it falls then");
    assert_eq!(daily.last_at(at - 1), at - DAY, "before it, the day before");
    assert_eq!(daily.next_after(at), at + DAY);
    assert_eq!(daily.words(), "Every day at 07:30");

    // Wednesdays at 09:00, in a time zone two hours east of UTC: 07:00 UTC.
    let weekly = Schedule {
        weekday: Some(2),
        minute: 9 * 60,
        offset: 120,
    };
    let wednesday = MONDAY + 2 * DAY + 7 * HOUR;
    assert_eq!(weekly.last_at(MONDAY + 4 * DAY), wednesday);
    assert_eq!(weekly.last_at(wednesday - 1), wednesday - 7 * DAY);
    assert_eq!(weekly.next_after(wednesday), wednesday + 7 * DAY);
    assert_eq!(weekly.words(), "Every Wednesday at 09:00");
    assert_eq!(at_words(wednesday, 120), "2026-11-04 09:00");
}

fn approved_task(approved_at: u64, last_due: Option<u64>) -> ScheduledTask {
    ScheduledTask {
        id: 1,
        draft: draft("p", Vec::new(), Budget::default()),
        egress: Some(cc_egress::Mode::Standard),
        approved_at: Some(approved_at),
        approved: true,
        last: last_due.map(|due_at| TaskRun {
            due_at,
            ran_at: due_at,
            late: false,
            outcome: TaskOutcome::Done,
            words: String::new(),
            turn: None,
        }),
    }
}

/// S114: the runs missed while the app was closed are one run at the next launch, said as late, never a
/// stack of them; a run at its time is not late; a time before the task's approval, or one already run,
/// is not due; and a task whose approval does not hold never is.
#[test]
fn a_missed_run_happens_once_and_late_and_only_after_approval() {
    let seven = MONDAY + 7 * HOUR;
    // Approved on Monday at 06:00, the app closed until Thursday at 10:00: Thursday's 07:00 runs, once, late.
    let task = approved_task(MONDAY + 6 * HOUR, None);
    let thursday = seven + 3 * DAY;
    let d = due(std::slice::from_ref(&task), thursday + 3 * HOUR);
    assert_eq!(
        d,
        vec![Due {
            task: 1,
            at: thursday,
            late: true
        }]
    );
    // Once it ran, nothing more is due until Friday's time, which runs on time.
    let ran = approved_task(MONDAY + 6 * HOUR, Some(thursday));
    assert!(due(std::slice::from_ref(&ran), thursday + 3 * HOUR).is_empty());
    let friday = due(std::slice::from_ref(&ran), thursday + DAY + 60 * 1000);
    assert_eq!(friday.len(), 1);
    assert!(!friday[0].late, "{friday:?}");

    // Approved after today's time: nothing is due until tomorrow's.
    let late_approval = approved_task(seven + HOUR, None);
    assert!(due(std::slice::from_ref(&late_approval), seven + 2 * HOUR).is_empty());
    assert_eq!(
        due(std::slice::from_ref(&late_approval), seven + DAY)[0].at,
        seven + DAY
    );

    // A task whose approval does not hold is never due, and says when it would run only once approved.
    let mut voided = approved_task(MONDAY, None);
    voided.approved = false;
    assert!(due(std::slice::from_ref(&voided), thursday).is_empty());
    assert_eq!(voided.next_at(thursday), None);
    assert_eq!(task.next_at(thursday + HOUR), Some(thursday + DAY));
}

fn opened(t: &TempDir, keys: &Keys) -> App {
    App::open(t.path().join("data"), keys, IfMissing::Create, HOLDER).expect("open")
}

/// S114: a task saves its words, project, allowlist and budget, and needs approval; approved, it keeps the
/// egress mode it was approved under; saving it again voids the approval, so it shows "Needs approval
/// again", is not due and does not run, until it is approved again. Under another computer's key its
/// approval does not hold.
#[tokio::test(flavor = "current_thread")]
async fn a_task_saves_its_fields_and_an_edit_voids_its_approval() {
    let t = TempDir::new("app-tasks-save").expect("temp");
    let keys = Keys::generate();
    let key = a_key();
    let app = opened(&t, &keys).with_task_key(key.clone());
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    let p = app.new_project("Demo", &folder).expect("made");
    let budget = Budget {
        calls: 12,
        tokens: 50_000,
        millis: 10 * 60 * 1000,
    };
    let saved = app
        .save_task(
            None,
            draft(&p.id, vec![resolving(json!({"name": "{who}"}))], budget),
        )
        .expect("saved");
    assert!(!saved.approved, "a new task needs approval");
    assert_eq!(saved.status_words(), "Needs approval");
    assert_eq!(saved.egress, None);
    let kept = app.scheduled_task(saved.id).expect("kept");
    assert_eq!(kept.draft.words, "Who decided?");
    assert_eq!(kept.draft.project, p.id);
    assert_eq!(kept.draft.allowlist[0].args, json!({"name": "{who}"}));
    assert_eq!(kept.draft.budget, budget);
    assert_eq!(kept.draft.schedule, daily_at(7 * 60));

    app.gateway().set_mode(cc_egress::Mode::Offline);
    let approved = app.approve_task(saved.id, &saved.draft).expect("approved");
    assert!(approved.approved);
    assert_eq!(approved.egress, Some(cc_egress::Mode::Offline));
    assert_eq!(approved.status_words(), "Approved under Offline");
    let after = approved.approved_at.expect("when") + DAY;
    assert_eq!(due(&app.scheduled_tasks().expect("tasks"), after).len(), 1);

    // An edit voids the approval: not due, and refused if run.
    let mut edited = kept.draft.clone();
    edited.words = "Who decided, and when?".into();
    let voided = app.save_task(Some(saved.id), edited).expect("edited");
    assert!(!voided.approved);
    assert_eq!(voided.status_words(), NEEDS_APPROVAL);
    assert_eq!(voided.egress, None);
    assert!(due(&app.scheduled_tasks().expect("tasks"), after).is_empty());
    let AppError::Work(refused) = app
        .run_task(Due {
            task: saved.id,
            at: after,
            late: false,
        })
        .await
        .unwrap_err()
    else {
        panic!("refused in words");
    };
    assert_eq!(refused.problem, "tasks/needs-approval");
    assert!(
        refused.message.starts_with(NEEDS_APPROVAL),
        "{}",
        refused.message
    );
    assert!(
        app.scheduled_task(saved.id).expect("kept").last.is_none(),
        "nothing ran"
    );
    let changed = app.approve_task(saved.id, &kept.draft).unwrap_err();
    let AppError::Work(changed) = changed else {
        panic!("refused in words");
    };
    assert_eq!(
        changed.problem, "tasks/changed",
        "the yes covers only what was shown"
    );
    assert!(!app.scheduled_task(saved.id).expect("kept").approved);
    assert!(
        app.approve_task(saved.id, &voided.draft)
            .expect("again")
            .approved
    );

    // Another computer's key: the same row's approval does not hold, and approving needs a key.
    let elsewhere = app.with_task_key(a_key());
    assert!(!elsewhere.scheduled_task(saved.id).expect("kept").approved);
    let keyless = opened(
        &TempDir::new("app-tasks-keyless").expect("temp"),
        &Keys::generate(),
    );
    let AppError::Work(no_key) = keyless.approve_task(saved.id, &saved.draft).unwrap_err() else {
        panic!("refused in words");
    };
    assert_eq!(no_key.problem, "tasks/no-key");

    // A tool whose class cannot be checked, empty words or another project are refused.
    for (bad, problem) in [
        (
            draft(
                &p.id,
                vec![AllowEntry {
                    tool: "send_mail".into(),
                    ..resolving(json!({}))
                }],
                budget,
            ),
            "tasks/unknown-tool",
        ),
        (
            TaskDraft {
                words: "  ".into(),
                ..draft(&p.id, Vec::new(), budget)
            },
            "tasks/no-words",
        ),
    ] {
        let AppError::Work(e) = elsewhere.save_task(None, bad).unwrap_err() else {
            panic!("refused in words");
        };
        assert_eq!(e.problem, problem);
    }
    assert!(
        elsewhere
            .save_task(None, draft("nope", Vec::new(), budget))
            .is_err()
    );
    assert!(elsewhere.delete_task(saved.id).expect("deleted"));
    assert!(elsewhere.scheduled_tasks().expect("tasks").is_empty());
}

/// What a task's run did: the run, the task as kept after it, the chat, and the model calls it made.
struct TaskRan {
    run: TaskRun,
    task: ScheduledTask,
    chat: crate::ProjectChat,
    chats: usize,
}

/// A task over the demo folder, a Shared project, its model planning, asking for `resolve` with
/// `{"name": "Helen Okafor"}` (offered at `class`), then answering; approved, then run once as `due`
/// says, after `before` has set the app up.
async fn run_task_on(
    t: &TempDir,
    allowlist: Vec<AllowEntry>,
    budget: Budget,
    class: ToolClass,
    late: bool,
    before: impl FnOnce(&App),
) -> TaskRan {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = opened(t, &Keys::generate());
    app.add_host(&stub.url(), true, |_| {}).await.expect("host");
    app.new_project("Demo", &demo_folder()).expect("made");
    let p = app.projects().expect("list").remove(0);
    app.map(&p, |_| {}).expect("mapped");
    let app = app.with_task_key(a_key()).offering_as(TOOL, class);
    for reply in [
        r#"{"approach":"Find who decided.","look_for":["the decision"],"tools":["resolve"]}"#,
        r#"{"step":"call_tools","calls":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find her"}]}"#,
        r#"{"step":"final_answer","claims":[],"caveats":["Nothing in the folder says who decided."]}"#,
    ] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let task = app
        .save_task(None, draft(&p.id, allowlist, budget))
        .expect("saved");
    let task = app.approve_task(task.id, &task.draft).expect("approved");
    before(&app);
    let chats_before = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .count();
    let at = task.approved_at.expect("approved") + DAY;
    let run = app
        .run_task(Due {
            task: task.id,
            at: task.draft.schedule.last_at(at),
            late,
        })
        .await
        .expect("ran");
    TaskRan {
        run,
        task: app.scheduled_task(task.id).expect("kept"),
        chat: app.chat(&p).expect("chat"),
        chats: stub
            .requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .count()
            - chats_before,
    }
}

/// S114: a run whose call its list fixes in full answers, as an ordinary question in the project's chat:
/// its turn is marked as a scheduled task's, and the run is kept as the task's last, with its outcome.
#[tokio::test(flavor = "current_thread")]
async fn a_run_on_its_list_answers_in_the_chat_marked_scheduled() {
    let t = TempDir::new("app-tasks-run").expect("temp");
    let ran = run_task_on(
        &t,
        vec![resolving(json!({"name": "Helen Okafor"}))],
        Budget::default(),
        ToolClass::B,
        false,
        |_| {},
    )
    .await;
    assert_eq!(ran.run.outcome, TaskOutcome::Done, "{}", ran.run.words);
    assert_eq!(ran.run.words, "Answered in the project's chat.");
    let turn = ran.run.turn.expect("a turn");
    assert_eq!(ran.chat.scheduled(turn), Some(false));
    assert_eq!(
        ran.chat.chat.turn(turn).expect("kept").turn.task,
        "Who decided?"
    );
    assert_eq!(ran.task.last, Some(ran.run.clone()));
}

/// S114: a missed run happens once at the next launch and says it ran late, on its last run and its turn.
#[tokio::test(flavor = "current_thread")]
async fn a_late_run_says_it_ran_late() {
    let t = TempDir::new("app-tasks-late").expect("temp");
    let ran = run_task_on(
        &t,
        vec![resolving(json!({"name": "Helen Okafor"}))],
        Budget::default(),
        ToolClass::B,
        true,
        |_| {},
    )
    .await;
    assert!(ran.run.late);
    assert!(ran.run.words.starts_with(RAN_LATE), "{}", ran.run.words);
    assert_eq!(ran.chat.scheduled(ran.run.turn.expect("turn")), Some(true));
    assert!(ran.task.last.expect("kept").late);
}

/// S114: a call outside the task's list pauses the run, saying why.
#[tokio::test(flavor = "current_thread")]
async fn a_call_outside_its_list_pauses_the_run() {
    let t = TempDir::new("app-tasks-outside").expect("temp");
    let ran = run_task_on(
        &t,
        Vec::new(),
        Budget::default(),
        ToolClass::B,
        false,
        |_| {},
    )
    .await;
    assert_eq!(ran.run.outcome, TaskOutcome::Paused);
    assert!(
        ran.run.words.starts_with("Paused for you: resolve("),
        "{}",
        ran.run.words
    );
    assert!(
        ran.run.words.contains("is not on this run's allowlist"),
        "{}",
        ran.run.words
    );
    assert_eq!(ran.task.last.expect("kept").outcome, TaskOutcome::Paused);
}

/// S114: a call filling its entry's open slot from a Shared project's material, which is Confidential,
/// pauses the run, saying so.
#[tokio::test(flavor = "current_thread")]
async fn confidential_arguments_pause_the_run() {
    let t = TempDir::new("app-tasks-confidential").expect("temp");
    let ran = run_task_on(
        &t,
        vec![resolving(json!({"name": "{who}"}))],
        Budget::default(),
        ToolClass::B,
        false,
        |_| {},
    )
    .await;
    assert_eq!(ran.run.outcome, TaskOutcome::Paused);
    assert!(
        ran.run.words.contains("from Confidential material"),
        "{}",
        ran.run.words
    );
}

/// S114: a call only the person could allow, one that cannot be undone, pauses the run.
#[tokio::test(flavor = "current_thread")]
async fn a_needed_approval_pauses_the_run() {
    let t = TempDir::new("app-tasks-approval").expect("temp");
    let ran = run_task_on(
        &t,
        vec![resolving(json!({"name": "Helen Okafor"}))],
        Budget::default(),
        ToolClass::C,
        false,
        |_| {},
    )
    .await;
    assert_eq!(ran.run.outcome, TaskOutcome::Paused);
    assert!(
        ran.run.words.contains("only you can allow it"),
        "{}",
        ran.run.words
    );
}

/// S114: the run is asked under the task's own budget, and reaching it pauses the run, saying which.
#[tokio::test(flavor = "current_thread")]
async fn its_budget_reached_pauses_the_run() {
    let t = TempDir::new("app-tasks-budget").expect("temp");
    let ran = run_task_on(
        &t,
        vec![resolving(json!({"name": "Helen Okafor"}))],
        Budget {
            calls: 1,
            ..Budget::default()
        },
        ToolClass::B,
        false,
        |_| {},
    )
    .await;
    assert_eq!(ran.run.outcome, TaskOutcome::Paused, "{}", ran.run.words);
    assert!(
        ran.run
            .words
            .contains("reached its budget of 1 model calls"),
        "{}",
        ran.run.words
    );
    assert_eq!(ran.chats, 1, "one model call, then the budget");
}

/// S114: the run pins the egress mode it was approved under: in a wider one it pauses before asking any
/// model, saying both modes.
#[tokio::test(flavor = "current_thread")]
async fn a_wider_egress_mode_than_approved_pauses_before_asking() {
    let t = TempDir::new("app-tasks-egress").expect("temp");
    let ran = run_task_on(
        &t,
        vec![resolving(json!({"name": "Helen Okafor"}))],
        Budget::default(),
        ToolClass::B,
        false,
        |app| app.gateway().set_mode(cc_egress::Mode::WebOn),
    )
    .await;
    assert_eq!(ran.run.outcome, TaskOutcome::Paused);
    assert!(
        ran.run
            .words
            .contains("approved under the egress mode Standard")
            && ran.run.words.contains("now in Web search on"),
        "{}",
        ran.run.words
    );
    assert_eq!(ran.chats, 0, "no model was asked");
    assert_eq!(ran.run.turn, None);
}
