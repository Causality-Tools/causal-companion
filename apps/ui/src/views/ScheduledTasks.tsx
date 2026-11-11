import { useEffect, useState } from "react";
import {
  commands,
  events,
  type Failure,
  type ProjectSummary,
  type ScheduledTaskView,
  type TaskDraftView,
  type TaskEntryView,
} from "../bindings";
import { FailureNotice } from "./FailureNotice";
import { notAnswering } from "./failures";

const WEEKDAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/** The time of day an input of type "time" holds, as minutes after midnight. */
const minuteOf = (time: string) => {
  const [h, m] = time.split(":").map((n) => Number.parseInt(n, 10) || 0);
  return h * 60 + m;
};
const timeOf = (minute: number) =>
  `${String(Math.floor(minute / 60)).padStart(2, "0")}:${String(minute % 60).padStart(2, "0")}`;

/** A new task's form: the person's time zone as the window reads it, minutes east of UTC. */
const blank = (project: string): TaskDraftView => ({
  words: "",
  project,
  allowlist: [],
  calls: 40,
  tokens: 400000,
  minutes: 30,
  schedule: { weekday: null, minute: 7 * 60, offset: -new Date().getTimezoneOffset() },
});

/**
 * Settings › Scheduled tasks (S114): each task with its schedule, whether its approval holds, its next and last
 * run, the last run's outcome, and what it may do on its own; a run that paused shows why. A task is written
 * here (its words, project, the calls it may make with nobody present, its budget and schedule), then approved in
 * the system's own dialog, which the core opens: the window cannot approve a task itself. Saving it again voids
 * the approval until it is approved again. The core keeps, signs and runs the tasks.
 */
export function ScheduledTasks() {
  const [tasks, setTasks] = useState<ScheduledTaskView[]>([]);
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [editing, setEditing] = useState<{ id: number | null; draft: TaskDraftView } | null>(null);
  const [busy, setBusy] = useState(false);
  const take = (what: string, call: () => ReturnType<typeof commands.scheduledTasks>, then?: () => void) => {
    setBusy(true);
    call()
      .then((r) => {
        if (r.status === "ok") {
          setTasks(r.data);
          setFailure(null);
          then?.();
        } else {
          setFailure(r.error);
        }
      })
      .catch((e: unknown) => setFailure(notAnswering(what, e)))
      .finally(() => setBusy(false));
  };
  useEffect(() => {
    take("Scheduled tasks could not be read", () => commands.scheduledTasks());
    commands
      .listProjects()
      .then((r) => r.status === "ok" && setProjects(r.data))
      .catch(() => undefined);
    // A run that paused, or could not run, is read again as it happens.
    let gone = false;
    const stop = events.taskPaused.listen(() => {
      if (!gone) take("Scheduled tasks could not be read", () => commands.scheduledTasks());
    });
    return () => {
      gone = true;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, []);

  const edit = editing?.draft;
  const change = (next: Partial<TaskDraftView>) => editing && setEditing({ ...editing, draft: { ...editing.draft, ...next } });
  const changeEntry = (i: number, next: Partial<TaskEntryView>) =>
    edit && change({ allowlist: edit.allowlist.map((e, j) => (j === i ? { ...e, ...next } : e)) });
  const number = (v: string) => Math.max(0, Number.parseInt(v, 10) || 0);

  return (
    <section className="settings-section scheduled-tasks" aria-label="Scheduled tasks">
      <h3>Scheduled tasks</h3>
      <p className="muted small">
        A task asks its question on its schedule while the app is open, or in the tray with the window closed. It does
        only the calls approved here, under the egress mode it was approved in, and pauses for you rather than guess.
      </p>
      {tasks.length === 0 ? <p className="muted">No scheduled tasks.</p> : null}
      <ul className="task-list">
        {tasks.map((t) => (
          <li key={t.id} className="task" aria-label={t.draft.words}>
            <p className="task-words">{t.draft.words}</p>
            <p className="muted small">
              {t.projectName} · {t.scheduleWords}
            </p>
            <p className={t.approved ? "task-status" : "task-status needs-approval"} role="status">
              {t.status}
            </p>
            {t.nextRun ? <p className="small">Next run {t.nextRun}</p> : null}
            {t.last ? (
              <div
                className={t.last.outcome === "done" ? "task-last" : "task-last task-paused-notice"}
                role={t.last.outcome === "done" ? undefined : "alert"}
              >
                <p className="small">
                  Last run {t.last.at}
                  {t.last.late ? " (ran late)" : ""}: {t.last.words}
                </p>
              </div>
            ) : null}
            {t.mayDo.length > 0 ? (
              <ul className="task-may-do small" aria-label="What it may do on its own">
                {t.mayDo.map((m) => (
                  <li key={m}>{m}</li>
                ))}
              </ul>
            ) : (
              <p className="muted small">It may make no call that asks: one would pause it.</p>
            )}
            <div className="form-buttons">
              {!t.approved ? (
                <button type="button" disabled={busy} onClick={() => take("The task could not be approved", () => commands.askToSchedule(t.id))}>
                  Approve…
                </button>
              ) : null}
              <button type="button" disabled={busy} onClick={() => setEditing({ id: t.id, draft: t.draft })}>
                Edit
              </button>
              <button type="button" disabled={busy} onClick={() => take("The task could not be deleted", () => commands.deleteTask(t.id))}>
                Delete
              </button>
            </div>
          </li>
        ))}
      </ul>
      {edit ? (
        <form
          className="task-form"
          aria-label={editing?.id === null ? "New scheduled task" : "Edit scheduled task"}
          onSubmit={(e) => {
            e.preventDefault();
            const id = editing?.id ?? null;
            take("The task could not be saved", () => commands.saveTask(id, edit), () => setEditing(null));
          }}
        >
          <label>
            What it asks
            <textarea value={edit.words} onChange={(e) => change({ words: e.target.value })} />
          </label>
          <label>
            Project
            <select value={edit.project} onChange={(e) => change({ project: e.target.value })}>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Runs
            <select
              value={edit.schedule.weekday === null || edit.schedule.weekday === undefined ? "day" : String(edit.schedule.weekday)}
              onChange={(e) =>
                change({ schedule: { ...edit.schedule, weekday: e.target.value === "day" ? null : Number(e.target.value) } })
              }
            >
              <option value="day">Every day</option>
              {WEEKDAYS.map((d, i) => (
                <option key={d} value={String(i)}>
                  Every {d}
                </option>
              ))}
            </select>
          </label>
          <label>
            At
            <input
              type="time"
              value={timeOf(edit.schedule.minute)}
              onChange={(e) => change({ schedule: { ...edit.schedule, minute: minuteOf(e.target.value) } })}
            />
          </label>
          <fieldset>
            <legend>Budget for each run</legend>
            <label>
              Model calls
              <input type="number" min={1} value={edit.calls} onChange={(e) => change({ calls: number(e.target.value) })} />
            </label>
            <label>
              Tokens
              <input type="number" min={1} value={edit.tokens} onChange={(e) => change({ tokens: number(e.target.value) })} />
            </label>
            <label>
              Minutes
              <input type="number" min={1} value={edit.minutes} onChange={(e) => change({ minutes: number(e.target.value) })} />
            </label>
          </fieldset>
          <fieldset>
            <legend>Calls it may make with nobody present</legend>
            {edit.allowlist.map((entry, i) => (
              <div key={i} className="task-entry" role="group" aria-label={`Allowed call ${i + 1}`}>
                <label>
                  Tool
                  <input value={entry.tool} onChange={(e) => changeEntry(i, { tool: e.target.value })} />
                </label>
                <label>
                  Host
                  <input value={entry.host} onChange={(e) => changeEntry(i, { host: e.target.value })} />
                </label>
                <label>
                  Arguments
                  <input value={entry.args} onChange={(e) => changeEntry(i, { args: e.target.value })} />
                </label>
                <button type="button" onClick={() => change({ allowlist: edit.allowlist.filter((_, j) => j !== i) })}>
                  Remove
                </button>
              </div>
            ))}
            <button
              type="button"
              onClick={() => change({ allowlist: [...edit.allowlist, { tool: "", host: "local", args: "{}" }] })}
            >
              Add a call
            </button>
          </fieldset>
          <p className="muted small">Saved, the task waits for your approval; saving a change voids its approval until you approve it again.</p>
          <div className="form-buttons">
            <button type="submit" disabled={busy}>
              Save
            </button>
            <button type="button" onClick={() => setEditing(null)}>
              Cancel
            </button>
          </div>
        </form>
      ) : (
        <button type="button" disabled={projects.length === 0} onClick={() => setEditing({ id: null, draft: blank(projects[0]?.id ?? "") })}>
          New scheduled task
        </button>
      )}
      {failure ? <FailureNotice failure={failure} /> : null}
    </section>
  );
}

/**
 * The notice a scheduled run that paused, or could not run, leaves in the main window (S114): the task, its
 * project and why, with "Review", which opens the project, and "Dismiss".
 */
export function TaskPausedNotice({ onReview }: { onReview: (project: string) => void }) {
  const [paused, setPaused] = useState<{ words: string; project: string; projectId: string; why: string } | null>(null);
  useEffect(() => {
    let gone = false;
    const stop = events.taskPaused.listen((e) => !gone && setPaused(e.payload.paused));
    return () => {
      gone = true;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, []);
  if (!paused) return null;
  return (
    <div className="task-paused" role="alert" aria-label="Scheduled task paused">
      <p>
        The scheduled task “{paused.words}” in {paused.project} did not finish. {paused.why}
      </p>
      <div className="form-buttons">
        <button
          type="button"
          onClick={() => {
            onReview(paused.projectId);
            setPaused(null);
          }}
        >
          Review
        </button>
        <button type="button" onClick={() => setPaused(null)}>
          Dismiss
        </button>
      </div>
    </div>
  );
}
