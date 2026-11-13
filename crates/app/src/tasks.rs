//! Scheduled tasks (S114, Chats, tasks and search, "Scheduled tasks"): a saved question with a schedule,
//! run with nobody present. A task holds its words, its project, the allowlist its runs answer their asks
//! from (S069), the egress mode it was approved under and its budget, kept in the person's file. It is
//! approved once, as a whole: a seal under the keychain's approval key over every field. Saving it again
//! voids the seal, and a task whose seal does not hold shows "Needs approval again" and never runs.
//!
//! When a task is due is a pure function of its schedule, its approval and its last run ([`due`]): only
//! the newest time it fell due is ever run, so runs missed while the app was closed happen once at the
//! next launch, said as late, and never stack up. A run is an ordinary question in the project's chat, on
//! its allowlist and budget, its turn marked as scheduled. It pauses, saying why, on a call outside the
//! list, an open slot filled from Confidential material, its budget, an approval only the person could
//! give, or an egress mode wider than the one it was approved under.
//!
//! `assumption`: a schedule is daily or weekly at a time of day, in the person's time as the window gave
//! its offset from UTC when the task was saved, so a clock change moves it by the hour until it is saved
//! again; a run more than [`LATE_AFTER_MILLIS`] after its time ran late.

use cc_approvals::{AllowEntry, Allowlist, SigningKey};
use cc_catalogue::{Catalogued, Entry};
use cc_core::{Budget, Ceiling, Outcome};
use cc_egress::Mode;
use cc_store::{Migrations, PersonStore, Row, Val};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{App, AppError, Result};

/// The tables this module owns in the person's file. Append a step; never edit one.
pub const TASK_MIGRATIONS: Migrations = (
    "tasks",
    &["CREATE TABLE scheduled_task (
            id INTEGER PRIMARY KEY,
            words TEXT NOT NULL CHECK (length(trim(words)) > 0),
            project TEXT NOT NULL CHECK (length(trim(project)) > 0),
            allowlist TEXT NOT NULL CHECK (json_valid(allowlist)),
            budget TEXT NOT NULL CHECK (json_valid(budget)),
            schedule TEXT NOT NULL CHECK (json_valid(schedule)),
            egress TEXT,
            approved_at INTEGER,
            seal TEXT
        );
        CREATE TABLE scheduled_run (
            task INTEGER NOT NULL REFERENCES scheduled_task(id) ON DELETE CASCADE,
            due_at INTEGER NOT NULL,
            ran_at INTEGER NOT NULL,
            late INTEGER NOT NULL CHECK (late IN (0, 1)),
            outcome TEXT NOT NULL CHECK (outcome IN ('done', 'paused', 'failed')),
            words TEXT NOT NULL,
            turn INTEGER,
            PRIMARY KEY (task, due_at)
        );"],
);

/// How long after its time a run counts as late (`assumption`): the app looks for due tasks each minute
/// while it is open, so one run later than this was missed while it was closed.
pub const LATE_AFTER_MILLIS: u64 = 5 * 60 * 1000;

const MINUTE: i64 = 60 * 1000;
const DAY: i64 = 24 * 60 * MINUTE;
const WEEK: i64 = 7 * DAY;

/// When a task runs: every day, or once a week, at a time of the person's day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    /// The day of the week, Monday 0 to Sunday 6, for a weekly task; none for a daily one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekday: Option<u8>,
    /// Minutes after midnight, in the person's time.
    pub minute: u16,
    /// The person's time as minutes east of UTC when the task was saved.
    pub offset: i16,
}

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

impl Schedule {
    fn period(&self) -> i64 {
        match self.weekday {
            Some(_) => WEEK,
            None => DAY,
        }
    }

    /// Why it is not a schedule, if it is not one.
    fn fault(&self) -> Option<String> {
        if self.minute >= 24 * 60 {
            return Some("its time is not a time of day".into());
        }
        if self.weekday.is_some_and(|d| d > 6) {
            return Some("its day is not a day of the week".into());
        }
        if !(-14 * 60..=14 * 60).contains(&self.offset) {
            return Some("its time zone is not one".into());
        }
        None
    }

    /// The newest time at or before `now` (milliseconds since 1970) the schedule fell at.
    pub fn last_at(&self, now: u64) -> u64 {
        let offset = i64::from(self.offset) * MINUTE;
        let local = i64::try_from(now).unwrap_or(i64::MAX) + offset;
        let day = local.div_euclid(DAY);
        // 1 January 1970 was a Thursday, Monday 0's day 3.
        let today = (day + 3).rem_euclid(7);
        let back = match self.weekday {
            Some(w) => (today - i64::from(w)).rem_euclid(7),
            None => 0,
        };
        let mut at = (day - back) * DAY + i64::from(self.minute) * MINUTE;
        if at > local {
            at -= self.period();
        }
        u64::try_from(at - offset).unwrap_or(0)
    }

    /// The next time after `now` the schedule falls at.
    pub fn next_after(&self, now: u64) -> u64 {
        self.last_at(now)
            .saturating_add(u64::try_from(self.period()).unwrap_or(0))
    }

    /// The schedule in words: "Every day at 07:30", "Every Monday at 07:30".
    pub fn words(&self) -> String {
        let at = format!("{:02}:{:02}", self.minute / 60, self.minute % 60);
        match self.weekday {
            Some(w) => format!(
                "Every {} at {at}",
                WEEKDAYS.get(usize::from(w)).unwrap_or(&"week")
            ),
            None => format!("Every day at {at}"),
        }
    }
}

/// A task as the person writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDraft {
    /// What the run asks.
    pub words: String,
    /// The project it asks in, by id.
    pub project: String,
    /// The calls its runs may make with nobody present (S069).
    pub allowlist: Vec<AllowEntry>,
    pub budget: Budget,
    pub schedule: Schedule,
}

/// How a scheduled run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskOutcome {
    /// It answered, in the project's chat.
    Done,
    /// It stopped for the person, saying why.
    Paused,
    /// It could not run or failed, saying why.
    Failed,
}

impl TaskOutcome {
    fn key(self) -> &'static str {
        match self {
            TaskOutcome::Done => "done",
            TaskOutcome::Paused => "paused",
            TaskOutcome::Failed => "failed",
        }
    }

    fn of(key: &str) -> Self {
        match key {
            "done" => TaskOutcome::Done,
            "paused" => TaskOutcome::Paused,
            _ => TaskOutcome::Failed,
        }
    }
}

/// A run of a task: when it was due and ran, whether late, how it ended in words, and its chat turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRun {
    pub due_at: u64,
    pub ran_at: u64,
    pub late: bool,
    pub outcome: TaskOutcome,
    pub words: String,
    pub turn: Option<u32>,
}

/// A task as it is kept, whether its approval holds, and its last run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledTask {
    pub id: i64,
    pub draft: TaskDraft,
    /// The egress mode it was approved under; none until it is approved.
    pub egress: Option<Mode>,
    /// When it was approved, in milliseconds since 1970.
    pub approved_at: Option<u64>,
    /// Whether its seal holds under this computer's approval key: only then does it run.
    pub approved: bool,
    pub last: Option<TaskRun>,
}

impl ScheduledTask {
    /// When it next runs, if it runs: never while it needs approval.
    pub fn next_at(&self, now: u64) -> Option<u64> {
        self.approved.then(|| self.draft.schedule.next_after(now))
    }

    /// Whether it runs, in words: "Approved under Standard", "Needs approval" for a task never approved,
    /// or [`NEEDS_APPROVAL`] for one changed after it was approved, or approved on another computer.
    pub fn status_words(&self) -> String {
        match (self.approved, self.egress, self.approved_at) {
            (true, Some(mode), _) => format!("Approved under {}", mode.words()),
            (_, _, Some(_)) => NEEDS_APPROVAL.to_string(),
            _ => "Needs approval".to_string(),
        }
    }

    /// What it may do on its own, in words.
    pub fn may_do(&self) -> Vec<String> {
        self.draft
            .allowlist
            .iter()
            .map(|e| {
                format!(
                    "{} on {} with {}",
                    e.tool,
                    cc_approvals::place(&e.host),
                    e.args
                )
            })
            .collect()
    }
}

/// A time in the person's day, `offset` minutes east of UTC, as `2026-11-12 07:00`.
pub fn at_words(at: u64, offset: i16) -> String {
    let secs = (i64::try_from(at / 1000).unwrap_or(0) + i64::from(offset) * 60).max(0);
    let iso = crate::iso_8601_utc(u64::try_from(secs).unwrap_or(0));
    format!("{} {}", &iso[..10], &iso[11..16])
}

/// "Needs approval again": what a task whose seal does not hold shows.
pub const NEEDS_APPROVAL: &str = "Needs approval again";

/// What a run missed while the app was closed says first.
pub const RAN_LATE: &str = "Ran late: the app was closed at the scheduled time.";

/// A task due now: its id, the time it fell due, and whether it runs late.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub task: i64,
    pub at: u64,
    pub late: bool,
}

/// The tasks due at `now`: each approved task whose newest time at or before now came after its
/// approval and after the time its last run was due. Only that newest time is run, so the runs missed
/// while the app was closed are one run, late, never a stack of them.
pub fn due(tasks: &[ScheduledTask], now: u64) -> Vec<Due> {
    tasks
        .iter()
        .filter(|t| t.approved)
        .filter_map(|t| {
            let at = t.draft.schedule.last_at(now);
            let after_approval = t.approved_at.is_some_and(|a| at >= a);
            let not_yet_run = t.last.as_ref().is_none_or(|l| l.due_at < at);
            (after_approval && not_yet_run).then(|| Due {
                task: t.id,
                at,
                late: now.saturating_sub(at) > LATE_AFTER_MILLIS,
            })
        })
        .collect()
}

fn work(problem: &'static str, message: String, next: &str) -> AppError {
    AppError::Work(Entry::new(problem, message, next))
}

fn no_key() -> AppError {
    work(
        "tasks/no-key",
        "The task could not be approved: this app holds no approval key from the keychain.".into(),
        "Quit the app and open it again; if it happens again, check the keychain lets the app in.",
    )
}

fn no_task(id: i64) -> AppError {
    work(
        "tasks/no-such-task",
        format!("There is no scheduled task {id}."),
        "Open Scheduled tasks again to see the tasks there are.",
    )
}

fn unreadable(why: &str) -> AppError {
    work(
        "tasks/unreadable",
        format!("A scheduled task could not be read ({why}), so it does not run."),
        "Delete the task and make it again.",
    )
}

/// The record a task's seal covers: every field the person approved, the time and mode it was approved
/// under, and its id, so a seal is never moved to another task.
fn record(id: i64, draft: &TaskDraft, egress: Mode, approved_at: u64) -> serde_json::Value {
    json!({
        "task": id,
        "words": draft.words,
        "project": draft.project,
        "allowlist": draft.allowlist,
        "budget": draft.budget,
        "schedule": draft.schedule,
        "egress": egress,
        "approvedAt": approved_at,
    })
}

/// The list a run of the task answers from, each entry added as its tool's class, so a class (c) entry, or
/// one for a tool whose class cannot be checked, is refused in words.
fn list_of(entries: &[AllowEntry]) -> Result<Allowlist> {
    let mut list = Allowlist::new();
    for e in entries {
        let e = e.clone().normalised();
        let class = crate::tool_class(&e.tool).ok_or_else(|| {
            work(
                "tasks/unknown-tool",
                format!(
                    "{} cannot be on a task's allowlist: it is not one of the app's own tools, so whether it can be undone cannot be checked.",
                    e.tool
                ),
                "Name one of the app's own tools, such as search_project.",
            )
        })?;
        list.add(e, class).map_err(|e| AppError::Work(e.entry()))?;
    }
    Ok(list)
}

fn json_of<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| unreadable(&e.to_string()))
}

fn ms(v: Option<i64>) -> Option<u64> {
    v.and_then(|v| u64::try_from(v).ok())
}

fn int(v: u64) -> Val {
    Val::Int(i64::try_from(v).unwrap_or(i64::MAX))
}

const TASK_COLUMNS: &str =
    "t.id, t.words, t.project, t.allowlist, t.budget, t.schedule, t.egress, t.approved_at, t.seal,
     r.due_at, r.ran_at, r.late, r.outcome, r.words, r.turn";

fn task_of(r: &Row, key: Option<&SigningKey>) -> Result<ScheduledTask> {
    let id = r.int(0)?;
    let draft = TaskDraft {
        words: r.text(1)?.to_string(),
        project: r.text(2)?.to_string(),
        allowlist: json_of(r.text(3)?)?,
        budget: json_of(r.text(4)?)?,
        schedule: json_of(r.text(5)?)?,
    };
    let egress: Option<Mode> = match r.opt_text(6)? {
        Some(m) => Some(json_of(&format!("\"{m}\""))?),
        None => None,
    };
    let approved_at = ms(r.opt_int(7)?);
    let approved = match (key, egress, approved_at, r.opt_text(8)?) {
        (Some(key), Some(mode), Some(at), Some(seal)) => {
            cc_approvals::sealed(key, &record(id, &draft, mode, at), seal)
        }
        _ => false,
    };
    let last = match ms(r.opt_int(9)?) {
        Some(due_at) => Some(TaskRun {
            due_at,
            ran_at: ms(r.opt_int(10)?).unwrap_or(due_at),
            late: r.opt_int(11)? == Some(1),
            outcome: TaskOutcome::of(r.opt_text(12)?.unwrap_or("failed")),
            words: r.opt_text(13)?.unwrap_or_default().to_string(),
            turn: r.opt_int(14)?.and_then(|t| u32::try_from(t).ok()),
        }),
        None => None,
    };
    Ok(ScheduledTask {
        id,
        draft,
        egress,
        approved_at,
        approved,
        last,
    })
}

/// The tasks in `person`, each with whether its seal holds under `key` and its last run.
pub fn tasks_in(person: &PersonStore, key: Option<&SigningKey>) -> Result<Vec<ScheduledTask>> {
    person.migrate(TASK_MIGRATIONS)?;
    let rows = person.db().rows(
        &format!(
            "SELECT {TASK_COLUMNS} FROM scheduled_task t
             LEFT JOIN scheduled_run r ON r.task = t.id
               AND r.due_at = (SELECT max(due_at) FROM scheduled_run WHERE task = t.id)
             ORDER BY t.id"
        ),
        &[],
    )?;
    rows.iter().map(|r| task_of(r, key)).collect()
}

fn mode_key(mode: Mode) -> String {
    serde_json::to_value(mode)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

impl App {
    /// The key this app's tasks are approved under: the keychain's approval key, which the composition
    /// root hands over in memory, so an approval holds from one launch to the next. With none, no task
    /// can be approved and none runs.
    pub fn with_task_key(mut self, key: SigningKey) -> Self {
        self.task_key = Some(key);
        self
    }

    /// Every scheduled task, each with whether its approval holds and its last run.
    pub fn scheduled_tasks(&self) -> Result<Vec<ScheduledTask>> {
        tasks_in(self.person(), self.task_key.as_ref())
    }

    /// One scheduled task.
    pub fn scheduled_task(&self, id: i64) -> Result<ScheduledTask> {
        self.scheduled_tasks()?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| no_task(id))
    }

    /// Saves a task as new, or over task `id`: refused for empty words, a project there is not, a
    /// schedule that is not one, or an allowlist entry a run could never be allowed. Saved, it needs
    /// approval: saving over a task voids its approval until it is approved again.
    pub fn save_task(&self, id: Option<i64>, draft: TaskDraft) -> Result<ScheduledTask> {
        let mut draft = draft;
        draft.words = draft.words.trim().to_string();
        if draft.words.is_empty() {
            return Err(work(
                "tasks/no-words",
                "A scheduled task needs words: what it asks.".into(),
                "Write the question the task asks each time it runs.",
            ));
        }
        if !self.projects()?.iter().any(|p| p.id == draft.project) {
            return Err(AppError::Store(cc_store::StoreError::NoSuchProject(
                draft.project.clone(),
            )));
        }
        if let Some(why) = draft.schedule.fault() {
            return Err(work(
                "tasks/bad-schedule",
                format!("The task's schedule was not saved: {why}."),
                "Choose every day or a day of the week, and a time.",
            ));
        }
        if draft.budget.calls == 0 || draft.budget.tokens == 0 || draft.budget.millis == 0 {
            return Err(work(
                "tasks/no-budget",
                "A scheduled task needs a budget above nothing: its model calls, tokens and minutes."
                    .into(),
                "Give it at least one model call, one token and one minute.",
            ));
        }
        let list = list_of(&draft.allowlist)?;
        draft.allowlist = list.entries().to_vec();
        let person = self.person();
        person.migrate(TASK_MIGRATIONS)?;
        let text = |v: serde_json::Value| Val::Text(v.to_string());
        let fields = [
            Val::Text(draft.words.clone()),
            Val::Text(draft.project.clone()),
            text(json!(draft.allowlist)),
            text(json!(draft.budget)),
            text(json!(draft.schedule)),
        ];
        let id = match id {
            Some(id) => {
                let mut params = fields.to_vec();
                params.push(Val::Int(id));
                // Every field is replaced and the seal with it: an edit is never approved by the last yes. When
                // it was approved is kept, so it says it needs approval again.
                let changed = person.db().exec(
                    "UPDATE scheduled_task SET words = ?1, project = ?2, allowlist = ?3, budget = ?4,
                       schedule = ?5, egress = NULL, seal = NULL WHERE id = ?6",
                    &params,
                )?;
                if changed == 0 {
                    return Err(no_task(id));
                }
                id
            }
            None => {
                person.db().exec(
                    "INSERT INTO scheduled_task (words, project, allowlist, budget, schedule)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    &fields,
                )?;
                person
                    .db()
                    .rows("SELECT max(id) FROM scheduled_task", &[])?
                    .first()
                    .map(|r| r.int(0))
                    .transpose()?
                    .unwrap_or(0)
            }
        };
        self.scheduled_task(id)
    }

    /// Approves task `id` as `shown` to the person, under the egress mode the app is in: a seal over every
    /// field under the keychain's approval key. From then it runs on its schedule. A task changed since it
    /// was shown is refused, so the person's yes never covers what they were not shown. The composition
    /// root asks for that yes in the shell's own dialog: no window command approves.
    pub fn approve_task(&self, id: i64, shown: &TaskDraft) -> Result<ScheduledTask> {
        let key = self.task_key.as_ref().ok_or_else(no_key)?;
        let task = self.scheduled_task(id)?;
        if task.draft != *shown {
            return Err(work(
                "tasks/changed",
                "The task was not approved: it changed after you were asked about it.".into(),
                "Open Scheduled tasks again, check the task, and approve it again.",
            ));
        }
        // A list a run could never be allowed is refused here too, as it was when saved.
        list_of(&task.draft.allowlist)?;
        let mode = self.gateway().config().mode;
        let at = crate::now_millis();
        let seal = cc_approvals::seal(key, &record(id, &task.draft, mode, at));
        self.person().db().exec(
            "UPDATE scheduled_task SET egress = ?1, approved_at = ?2, seal = ?3 WHERE id = ?4",
            &[mode_key(mode).into(), int(at), seal.into(), Val::Int(id)],
        )?;
        self.scheduled_task(id)
    }

    /// Deletes task `id` and its runs. False when there was none.
    pub fn delete_task(&self, id: i64) -> Result<bool> {
        self.person().migrate(TASK_MIGRATIONS)?;
        self.person()
            .db()
            .exec("DELETE FROM scheduled_run WHERE task = ?1", &[Val::Int(id)])?;
        Ok(self
            .person()
            .db()
            .exec("DELETE FROM scheduled_task WHERE id = ?1", &[Val::Int(id)])?
            > 0)
    }

    /// Runs every task due at `now` ([`due`]), one after another, and gives each task with its run.
    pub async fn run_due_tasks(&self, now: u64) -> Result<Vec<(ScheduledTask, TaskRun)>> {
        let tasks = self.scheduled_tasks()?;
        let mut out = Vec::new();
        for d in due(&tasks, now) {
            let ran = self.run_task(d).await?;
            out.push((self.scheduled_task(d.task)?, ran));
        }
        Ok(out)
    }

    /// Runs the task `due` names, once, and keeps how it went as its last run: an ordinary question in its
    /// project's chat, its turn marked as scheduled, asked with nobody present on the task's allowlist and
    /// budget. A task whose approval does not hold is refused, and runs nothing.
    pub async fn run_task(&self, due: Due) -> Result<TaskRun> {
        let task = self.scheduled_task(due.task)?;
        if !task.approved {
            return Err(work(
                "tasks/needs-approval",
                format!(
                    "{NEEDS_APPROVAL}: the task was changed after it was approved, or approved on another computer, so it did not run."
                ),
                "Open Scheduled tasks, check the task, and approve it again.",
            ));
        }
        let (outcome, words, turn) = self.ask_as_task(&task, due).await;
        let words = match due.late {
            true => format!("{RAN_LATE} {words}"),
            false => words,
        };
        let run = TaskRun {
            due_at: due.at,
            ran_at: crate::now_millis(),
            late: due.late,
            outcome,
            words,
            turn,
        };
        self.person().db().exec(
            "INSERT OR REPLACE INTO scheduled_run (task, due_at, ran_at, late, outcome, words, turn)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            &[
                Val::Int(task.id),
                int(run.due_at),
                int(run.ran_at),
                run.late.into(),
                run.outcome.key().into(),
                run.words.clone().into(),
                run.turn.map(i64::from).into(),
            ],
        )?;
        Ok(run)
    }

    /// The task's question asked, and how it ended in words, with its chat turn when it was asked.
    async fn ask_as_task(
        &self,
        task: &ScheduledTask,
        due: Due,
    ) -> (TaskOutcome, String, Option<u32>) {
        let failed = |e: AppError| {
            let e = e.entry();
            (
                TaskOutcome::Failed,
                format!("Failed: {} {}", e.message, e.next_step),
                None,
            )
        };
        let Some(project) = self
            .projects()
            .ok()
            .and_then(|ps| ps.into_iter().find(|p| p.id == task.draft.project))
        else {
            return (
                TaskOutcome::Failed,
                "Failed: its project is gone. Delete the task, or make it again in another project."
                    .into(),
                None,
            );
        };
        // The run pins the egress mode it was approved under: one now wider would let it reach what was
        // never agreed, so it waits for the person.
        let now = self.gateway().config().mode;
        let pinned = task.egress.unwrap_or_default();
        if now > pinned {
            return (
                TaskOutcome::Paused,
                format!(
                    "Paused for you: it was approved under the egress mode {}, and the app is now in {}. Approve it again to run it under {}, or set the mode back.",
                    pinned.words(),
                    now.words(),
                    now.words()
                ),
                None,
            );
        }
        let list = match list_of(&task.draft.allowlist) {
            Ok(list) => list,
            Err(e) => return failed(e),
        };
        let runner = match self.twin() {
            Ok(twin) => twin.with_allowlist(list).with_run_budget(task.draft.budget),
            Err(e) => return failed(e),
        };
        let routes = match runner.routes(runner.ask_level(&project)).await {
            Ok(r) => r,
            Err(e) => return failed(e),
        };
        let after = match runner.chat(&project) {
            Ok(chat) => chat.latest(),
            Err(e) => return failed(e),
        };
        let asked = runner
            .ask_in_chat(
                &project,
                &task.draft.words,
                &routes,
                after,
                |_| {},
                &cc_host::Cancel::new(),
            )
            .await;
        let (asked, turn) = match asked {
            Ok(a) => a,
            Err(e) => return failed(e),
        };
        let turn = (turn > 0).then_some(turn);
        if let Some(t) = turn
            && let Ok(store) = self.open_project(&project.id)
        {
            let _ = crate::chat::mark_scheduled(&store, t, task.id, due.late);
        }
        let (outcome, words) = match &asked.outcome {
            Outcome::Delivered { .. } => (
                TaskOutcome::Done,
                "Answered in the project's chat.".to_string(),
            ),
            Outcome::OverBudget { ceiling, .. } => (
                TaskOutcome::Paused,
                format!(
                    "Paused for you: it reached its budget of {} before it had an answer. Give it a bigger budget, or ask in the chat.",
                    match ceiling {
                        // One is worded as one (S246).
                        Ceiling::Calls => cc_core::counted(
                            u64::from(task.draft.budget.calls),
                            "model call",
                            "model calls"
                        ),
                        Ceiling::Tokens =>
                            cc_core::counted(task.draft.budget.tokens, "token", "tokens"),
                        Ceiling::Minutes => cc_core::counted(
                            task.draft.budget.millis.div_ceil(60_000),
                            "minute",
                            "minutes"
                        ),
                    }
                ),
            ),
            Outcome::NeedsApproval {
                paused: Some(_), ..
            } => (TaskOutcome::Paused, asked.outcome.words()),
            Outcome::NeedsApproval { tool, .. } => (
                TaskOutcome::Paused,
                format!(
                    "Paused for you: {tool} needs an approval only you can give, and nobody was there to give it. Ask the task's question in the project's chat to approve it yourself."
                ),
            ),
            Outcome::Stopped { .. } | Outcome::Failed { .. } => (
                TaskOutcome::Failed,
                format!("Failed: {}", asked.outcome.words()),
            ),
        };
        (outcome, words, turn)
    }
}
