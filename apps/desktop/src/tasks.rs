//! Scheduled tasks in the app (S114, Chats, tasks and search, "Scheduled tasks"): the Scheduled tasks
//! screen's commands, and the loop that runs due tasks while the app is open, its window shown or closed
//! to the tray. A run that pauses is told to the window, which shows a notice naming the task and why,
//! with "Review". The tasks themselves, their approval and their runs are `cc_app`'s.

use crate::commands::fail;
use crate::core::Core;
use cc_app::{App, Schedule, ScheduledTask, TaskDraft, TaskOutcome};
use cc_catalogue::Entry;
use cc_ipc::{
    Failure, ScheduleView, ScheduledTaskView, TaskDraftView, TaskEntryView, TaskPausedView,
    TaskRunView,
};
use std::collections::BTreeMap;
use std::time::Duration;

/// How often the loop looks for due tasks while the app is open.
pub const EVERY: Duration = Duration::from_secs(60);

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn id_of(id: i64) -> u32 {
    u32::try_from(id).unwrap_or(u32::MAX)
}

fn draft_view(d: &TaskDraft) -> TaskDraftView {
    TaskDraftView {
        words: d.words.clone(),
        project: d.project.clone(),
        allowlist: d
            .allowlist
            .iter()
            .map(|e| TaskEntryView {
                tool: e.tool.clone(),
                host: e.host.clone(),
                args: e.args.to_string(),
            })
            .collect(),
        calls: d.budget.calls,
        tokens: u32::try_from(d.budget.tokens).unwrap_or(u32::MAX),
        minutes: u32::try_from(d.budget.millis.div_ceil(60_000)).unwrap_or(u32::MAX),
        schedule: ScheduleView {
            weekday: d.schedule.weekday,
            minute: d.schedule.minute,
            offset: d.schedule.offset,
        },
    }
}

/// The task as the screen shows it, at `now`.
pub fn view(t: &ScheduledTask, names: &BTreeMap<String, String>, now: u64) -> ScheduledTaskView {
    let offset = t.draft.schedule.offset;
    ScheduledTaskView {
        id: id_of(t.id),
        draft: draft_view(&t.draft),
        project_name: names
            .get(&t.draft.project)
            .cloned()
            .unwrap_or_else(|| "a project that is gone".into()),
        schedule_words: t.draft.schedule.words(),
        approved: t.approved,
        status: t.status_words(),
        next_run: t.next_at(now).map(|at| cc_app::at_words(at, offset)),
        last: t.last.as_ref().map(|r| TaskRunView {
            at: cc_app::at_words(r.ran_at, offset),
            late: r.late,
            outcome: match r.outcome {
                TaskOutcome::Done => "done",
                TaskOutcome::Paused => "paused",
                TaskOutcome::Failed => "failed",
            }
            .into(),
            words: r.words.clone(),
            turn: r.turn,
        }),
        may_do: t.may_do(),
    }
}

fn bad_args(tool: &str, why: &str) -> Failure {
    Failure::from(Entry::new(
        "tasks/bad-args",
        format!("The arguments for {tool} are not a JSON object ({why})."),
        "Give them as a JSON object of fixed values and open slots, such as {\"topic\": \"{topic}\"}.",
    ))
}

/// The task the screen's form gave, its arguments' templates read from their JSON text.
pub fn draft_of(v: TaskDraftView) -> Result<TaskDraft, Failure> {
    let mut allowlist = Vec::new();
    for e in v.allowlist {
        let text = if e.args.trim().is_empty() {
            "{}"
        } else {
            e.args.as_str()
        };
        let args: serde_json::Value =
            serde_json::from_str(text).map_err(|why| bad_args(&e.tool, &why.to_string()))?;
        if !args.is_object() {
            return Err(bad_args(&e.tool, "it is not an object"));
        }
        allowlist.push(cc_app::AllowEntry {
            tool: e.tool,
            host: e.host,
            args,
        });
    }
    Ok(TaskDraft {
        words: v.words,
        project: v.project,
        allowlist,
        budget: cc_core::Budget {
            calls: v.calls,
            tokens: u64::from(v.tokens),
            millis: u64::from(v.minutes) * 60_000,
        },
        schedule: Schedule {
            weekday: v.schedule.weekday,
            minute: v.schedule.minute,
            offset: v.schedule.offset,
        },
    })
}

fn views(app: &App) -> Result<Vec<ScheduledTaskView>, Failure> {
    let names: BTreeMap<String, String> = app
        .projects()
        .map_err(fail)?
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();
    let now = now_millis();
    Ok(app
        .scheduled_tasks()
        .map_err(fail)?
        .iter()
        .map(|t| view(t, &names, now))
        .collect())
}

/// Every scheduled task, for the Scheduled tasks screen.
pub async fn scheduled_tasks(core: &Core) -> Result<Vec<ScheduledTaskView>, Failure> {
    core.call(|app, _| views(app)).await
}

/// Saves a task as new, or over task `id`, which voids its approval; gives every task.
pub async fn save_task(
    core: &Core,
    id: Option<u32>,
    draft: TaskDraftView,
) -> Result<Vec<ScheduledTaskView>, Failure> {
    let draft = draft_of(draft)?;
    core.call(move |app, _| {
        app.save_task(id.map(i64::from), draft).map_err(fail)?;
        views(app)
    })
    .await
}

/// The question the shell's own dialog asks before a task runs on its own: what it asks and where, when,
/// its budget, the egress mode it would be approved under, and every call it may make with nobody present.
pub fn approval_words(t: &ScheduledTask, project: &str, mode: &str) -> (String, String) {
    let b = &t.draft.budget;
    let calls = match t.may_do() {
        none if none.is_empty() => "none that asks".to_string(),
        some => some.join("; "),
    };
    (
        "Let this task run on its own?".to_string(),
        format!(
            "\u{201c}{}\u{201d} in {project}, {}. Each run may use up to {}, {} and {}, under the egress mode {mode}. With nobody present it may make only these calls: {calls}. Any other call pauses it for you.",
            t.draft.words,
            t.draft.schedule.words().to_lowercase(),
            cc_core::counted(u64::from(b.calls), "model call", "model calls"),
            cc_core::counted(b.tokens, "token", "tokens"),
            cc_core::counted(b.millis.div_ceil(60_000), "minute", "minutes"),
        ),
    )
}

/// The yes that lets the button's task `id` run on its own, asked in the shell's own dialog, never the
/// window's: the core shows the task as it stands and approves only what it showed, under the egress
/// mode the app is in, on the person's "Let it run". Cancel leaves it as it was. Gives every task.
pub async fn ask_to_schedule(
    core: &Core,
    pickers: std::sync::Arc<dyn crate::pickers::Pickers>,
    id: u32,
) -> Result<Vec<ScheduledTaskView>, Failure> {
    let (task, title, words) = core
        .call(move |app, _| {
            let task = app.scheduled_task(i64::from(id)).map_err(fail)?;
            let project = app
                .projects()
                .map_err(fail)?
                .into_iter()
                .find(|p| p.id == task.draft.project)
                .map(|p| p.name)
                .unwrap_or_else(|| "a project that is gone".into());
            let (title, words) =
                approval_words(&task, &project, app.gateway().config().mode.words());
            Ok((task, title, words))
        })
        .await?;
    let yes = tokio::task::spawn_blocking(move || pickers.ask(&title, &words, "Let it run"))
        .await
        .unwrap_or(false);
    core.call(move |app, _| {
        if yes {
            app.approve_task(task.id, &task.draft).map_err(fail)?;
        }
        views(app)
    })
    .await
}

/// Deletes task `id`; gives every task left.
pub async fn delete_task(core: &Core, id: u32) -> Result<Vec<ScheduledTaskView>, Failure> {
    core.call(move |app, _| {
        app.delete_task(i64::from(id)).map_err(fail)?;
        views(app)
    })
    .await
}

/// Runs every task due at `now`, on the asker's thread beside the person's own questions, and gives the
/// runs that paused, for the window's notice.
pub async fn run_due(core: &Core, now: u64) -> Result<Vec<TaskPausedView>, Failure> {
    core.ask_call(move |app, rt| {
        let ran = rt.block_on(app.run_due_tasks(now)).map_err(fail)?;
        let names: BTreeMap<String, String> = app
            .projects()
            .map_err(fail)?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect();
        Ok(ran
            .into_iter()
            .filter(|(_, run)| run.outcome != TaskOutcome::Done)
            .map(|(task, run)| TaskPausedView {
                task: id_of(task.id),
                words: task.draft.words.clone(),
                project: names.get(&task.draft.project).cloned().unwrap_or_default(),
                project_id: task.draft.project.clone(),
                why: run.words,
                turn: run.turn,
            })
            .collect())
    })
    .await
}

/// Looks for due tasks now and every [`EVERY`] while the app runs, telling `paused` each run that
/// paused or failed. A first look at launch runs, once and late, what was missed while it was closed.
pub fn start(core: Core, paused: impl Fn(TaskPausedView) + Send + 'static) {
    tauri::async_runtime::spawn(async move {
        loop {
            if let Ok(runs) = run_due(&core, now_millis()).await {
                runs.into_iter().for_each(&paused);
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pickers::testing::FakePickers;
    use std::sync::Arc;

    /// The shell's dialog, answered "Let it run".
    fn yes() -> Arc<FakePickers> {
        Arc::new(FakePickers {
            yes: true,
            ..FakePickers::default()
        })
    }

    fn a_draft(project: &str) -> TaskDraftView {
        TaskDraftView {
            words: "Who decided?".into(),
            project: project.into(),
            allowlist: vec![TaskEntryView {
                tool: "search_project".into(),
                host: "local".into(),
                args: r#"{"query":"{q}"}"#.into(),
            }],
            calls: 12,
            tokens: 50_000,
            minutes: 10,
            schedule: ScheduleView {
                weekday: Some(0),
                minute: 7 * 60,
                offset: 60,
            },
        }
    }

    fn opened(t: &cc_store::testing::TempDir) -> Core {
        let root = t.path().join("data");
        let folder = t.path().join("folder");
        std::fs::create_dir_all(&folder).expect("folder");
        Core::start(move || {
            let app = cc_app::App::open(
                root,
                &cc_app::Keys::generate(),
                cc_app::IfMissing::Create,
                crate::core::HOLDER,
            )
            .map_err(crate::commands::open_failure)?
            .with_task_key(cc_app::ApprovalKey::new([9; 32]));
            app.new_project("Demo", &folder)
                .map_err(crate::commands::open_failure)?;
            Ok(app)
        })
    }

    /// S114: the screen's form is saved as a task, with its budget, schedule and allowlist read from the
    /// form; listed, it needs approval and says when it would run only once approved; approved, it says
    /// under which egress mode and when it next runs; saved again, it needs approval again.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_screen_saves_approves_and_voids_a_task() {
        let t = cc_store::testing::TempDir::new("window-tasks").expect("temp");
        let core = opened(&t);
        let project = crate::commands::list_projects(&core).await.expect("list")[0]
            .id
            .clone();
        let saved = save_task(&core, None, a_draft(&project))
            .await
            .expect("saved");
        assert_eq!(saved.len(), 1);
        let task = &saved[0];
        assert_eq!(task.project_name, "Demo");
        assert_eq!(task.schedule_words, "Every Monday at 07:00");
        assert_eq!(task.draft, a_draft(&project), "kept as the form gave it");
        assert!(!task.approved);
        assert_eq!(task.status, "Needs approval");
        assert_eq!(task.next_run, None);
        assert_eq!(
            task.may_do,
            ["search_project on this computer with {\"query\":\"{q}\"}"]
        );

        // Cancel in the shell's dialog leaves it as it was.
        let no = Arc::new(FakePickers::default());
        let kept = ask_to_schedule(&core, no.clone(), task.id)
            .await
            .expect("asked");
        assert!(!kept[0].approved);
        let asked = no.asked.lock().expect("asked")[0].clone();
        assert!(
            asked.starts_with("Let this task run on its own? | \u{201c}Who decided?\u{201d} in Demo, every monday at 07:00.")
                && asked.contains("up to 12 model calls, 50000 tokens and 10 minutes, under the egress mode Standard")
                && asked.contains("only these calls: search_project on this computer with {\"query\":\"{q}\"}.")
                && asked.ends_with("| Let it run"),
            "{asked}"
        );
        let approved = ask_to_schedule(&core, yes(), task.id)
            .await
            .expect("approved");
        assert!(approved[0].approved);
        assert_eq!(approved[0].status, "Approved under Standard");
        let next = approved[0].next_run.clone().expect("next");
        assert!(next.ends_with(" 07:00"), "{next}");

        let edited = save_task(
            &core,
            Some(task.id),
            TaskDraftView {
                words: "Who decided, and when?".into(),
                ..a_draft(&project)
            },
        )
        .await
        .expect("edited");
        assert!(!edited[0].approved);
        assert_eq!(edited[0].status, cc_app::NEEDS_APPROVAL);
        assert_eq!(edited[0].next_run, None);
        // Nothing runs while it needs approval.
        assert!(
            run_due(&core, now_millis() + 8 * 24 * 60 * 60 * 1000)
                .await
                .expect("looked")
                .is_empty()
        );
        assert!(
            scheduled_tasks(&core).await.expect("tasks")[0]
                .last
                .is_none()
        );

        assert!(
            delete_task(&core, task.id)
                .await
                .expect("deleted")
                .is_empty()
        );
    }

    /// S114: arguments that are not a JSON object are refused in words before anything is saved.
    #[tokio::test(flavor = "multi_thread")]
    async fn arguments_that_are_not_an_object_are_refused() {
        let t = cc_store::testing::TempDir::new("window-tasks-args").expect("temp");
        let core = opened(&t);
        let project = crate::commands::list_projects(&core).await.expect("list")[0]
            .id
            .clone();
        let mut bad = a_draft(&project);
        bad.allowlist[0].args = "[1, 2]".into();
        let refused = save_task(&core, None, bad).await.unwrap_err();
        assert_eq!(refused.problem, "tasks/bad-args");
        assert!(scheduled_tasks(&core).await.expect("tasks").is_empty());
    }

    /// S114: a run that paused is told to the window with the task, its project and why.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_paused_run_is_told_to_the_window() {
        let t = cc_store::testing::TempDir::new("window-tasks-paused").expect("temp");
        let core = opened(&t);
        let project = crate::commands::list_projects(&core).await.expect("list")[0]
            .id
            .clone();
        let saved = save_task(&core, None, a_draft(&project))
            .await
            .expect("saved");
        ask_to_schedule(&core, yes(), saved[0].id)
            .await
            .expect("approved");
        // An hour after its next time, the task is due and late; its project holds nothing mapped, and
        // the app no model host, so the run cannot answer.
        let schedule = draft_of(a_draft(&project)).expect("draft").schedule;
        let told = run_due(&core, schedule.next_after(now_millis()) + 60 * 60 * 1000)
            .await
            .expect("ran");
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0].task, saved[0].id);
        assert_eq!(told[0].project, "Demo");
        assert_eq!(told[0].project_id, project);
        assert_eq!(told[0].words, "Who decided?");
        assert!(told[0].why.starts_with(cc_app::RAN_LATE), "{}", told[0].why);
        let last = scheduled_tasks(&core).await.expect("tasks")[0]
            .last
            .clone()
            .expect("ran");
        assert_eq!(last.outcome, "failed");
        assert!(last.late);
    }
}
