import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

type Paused = { payload: { paused: { task: number; words: string; project: string; projectId: string; why: string; turn: number | null } } };
let told: ((e: Paused) => void) | null = null;

vi.mock("../bindings", () => ({
  commands: {
    scheduledTasks: vi.fn(),
    saveTask: vi.fn(),
    askToSchedule: vi.fn(),
    deleteTask: vi.fn(),
    listProjects: vi.fn(() =>
      Promise.resolve({ status: "ok", data: [{ id: "p1", name: "Demo", folder: "/demo", documents: 3, private: false }] }),
    ),
  },
  events: {
    taskPaused: {
      listen: vi.fn((f: typeof told) => {
        told = f;
        return Promise.resolve(() => undefined);
      }),
    },
  },
}));

import { commands } from "../bindings";
import { ScheduledTasks, TaskPausedNotice } from "./ScheduledTasks";

const draft = {
  words: "Any new notices?",
  project: "p1",
  allowlist: [{ tool: "search_project", host: "local", args: '{"query":"{q}"}' }],
  calls: 12,
  tokens: 50000,
  minutes: 10,
  schedule: { weekday: 0, minute: 420, offset: 60 },
};

const task = (over: object = {}) => ({
  id: 7,
  draft,
  projectName: "Demo",
  scheduleWords: "Every Monday at 07:00",
  approved: true,
  status: "Approved under Standard",
  nextRun: "2026-11-16 07:00",
  last: {
    at: "2026-11-09 07:02",
    late: true,
    outcome: "paused",
    words: "Ran late: the app was closed at the scheduled time. Paused for you: resolve(...) is not on this run's allowlist.",
    turn: 4,
  },
  mayDo: ['search_project on this computer with {"query":"{q}"}'],
  ...over,
});

describe("Scheduled tasks (S114)", () => {
  beforeEach(() => {
    vi.mocked(commands.scheduledTasks).mockReset();
    vi.mocked(commands.saveTask).mockReset();
    vi.mocked(commands.askToSchedule).mockReset();
    vi.mocked(commands.deleteTask).mockReset();
  });

  it("lists each task with its schedule, approval, next and last run, and what it may do; a paused run says why", async () => {
    vi.mocked(commands.scheduledTasks).mockResolvedValue({ status: "ok", data: [task()] });
    render(<ScheduledTasks />);
    const item = await screen.findByRole("listitem", { name: "Any new notices?" });
    expect(within(item).getByText("Demo · Every Monday at 07:00")).toBeTruthy();
    expect(within(item).getByRole("status").textContent).toBe("Approved under Standard");
    expect(within(item).getByText("Next run 2026-11-16 07:00")).toBeTruthy();
    const notice = within(item).getByRole("alert");
    expect(notice.textContent).toContain("(ran late)");
    expect(notice.textContent).toContain("is not on this run's allowlist");
    expect(within(item).getByRole("list", { name: "What it may do on its own" }).textContent).toContain("search_project on this computer");
    expect(within(item).queryByRole("button", { name: "Approve…" })).toBeNull();
  });

  it("offers Approve for a task that needs approval again, which the core asks in the system's dialog", async () => {
    vi.mocked(commands.scheduledTasks).mockResolvedValue({
      status: "ok",
      data: [task({ approved: false, status: "Needs approval again", nextRun: null, last: null })],
    });
    vi.mocked(commands.askToSchedule).mockResolvedValue({ status: "ok", data: [task({ last: null })] });
    render(<ScheduledTasks />);
    const item = await screen.findByRole("listitem", { name: "Any new notices?" });
    expect(within(item).getByRole("status").textContent).toBe("Needs approval again");
    expect(within(item).queryByText(/Next run/)).toBeNull();
    await act(async () => fireEvent.click(within(item).getByRole("button", { name: "Approve…" })));
    expect(commands.askToSchedule).toHaveBeenCalledWith(7);
    expect((await screen.findByRole("status")).textContent).toBe("Approved under Standard");
  });

  it("saves a new task from its form: words, project, schedule, budget and the calls it may make", async () => {
    vi.mocked(commands.scheduledTasks).mockResolvedValue({ status: "ok", data: [] });
    vi.mocked(commands.saveTask).mockResolvedValue({ status: "ok", data: [task({ approved: false, status: "Needs approval" })] });
    render(<ScheduledTasks />);
    expect(await screen.findByText("No scheduled tasks.")).toBeTruthy();
    const make = screen.getByRole("button", { name: "New scheduled task" });
    await waitFor(() => expect((make as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(make);
    const form = screen.getByRole("form", { name: "New scheduled task" });
    fireEvent.change(within(form).getByLabelText("What it asks"), { target: { value: "Any new notices?" } });
    fireEvent.change(within(form).getByLabelText("Runs"), { target: { value: "0" } });
    fireEvent.change(within(form).getByLabelText("At"), { target: { value: "07:00" } });
    fireEvent.change(within(form).getByLabelText("Model calls"), { target: { value: "12" } });
    fireEvent.change(within(form).getByLabelText("Tokens"), { target: { value: "50000" } });
    fireEvent.change(within(form).getByLabelText("Minutes"), { target: { value: "10" } });
    fireEvent.click(within(form).getByRole("button", { name: "Add a call" }));
    const call = within(form).getByRole("group", { name: "Allowed call 1" });
    fireEvent.change(within(call).getByLabelText("Tool"), { target: { value: "search_project" } });
    fireEvent.change(within(call).getByLabelText("Arguments"), { target: { value: '{"query":"{q}"}' } });
    await act(async () => fireEvent.click(within(form).getByRole("button", { name: "Save" })));
    expect(commands.saveTask).toHaveBeenCalledWith(null, {
      ...draft,
      schedule: { weekday: 0, minute: 420, offset: -new Date().getTimezoneOffset() },
    });
    expect(screen.queryByRole("form")).toBeNull();
    expect((await screen.findByRole("status")).textContent).toBe("Needs approval");
  });

  it("saves an edit over its task, and a refusal is said in place", async () => {
    vi.mocked(commands.scheduledTasks).mockResolvedValue({ status: "ok", data: [task()] });
    vi.mocked(commands.saveTask).mockResolvedValue({
      status: "error",
      error: { problem: "tasks/bad-args", message: "The arguments for search_project are not a JSON object.", nextStep: "Give them as a JSON object." },
    });
    render(<ScheduledTasks />);
    const item = await screen.findByRole("listitem", { name: "Any new notices?" });
    fireEvent.click(within(item).getByRole("button", { name: "Edit" }));
    const form = screen.getByRole("form", { name: "Edit scheduled task" });
    fireEvent.change(within(form).getByLabelText("What it asks"), { target: { value: "Any notices this week?" } });
    await act(async () => fireEvent.click(within(form).getByRole("button", { name: "Save" })));
    expect(commands.saveTask).toHaveBeenCalledWith(7, { ...draft, words: "Any notices this week?" });
    expect((await screen.findAllByRole("alert")).some((a) => a.textContent?.includes("not a JSON object"))).toBe(true);
    expect(screen.getByRole("form", { name: "Edit scheduled task" })).toBeTruthy();
  });
});

describe("the notice a paused scheduled run leaves (S114)", () => {
  it("names the task, its project and why, and Review opens the project", async () => {
    const onReview = vi.fn();
    render(<TaskPausedNotice onReview={onReview} />);
    expect(screen.queryByRole("alert")).toBeNull();
    await waitFor(() => expect(told).not.toBeNull());
    act(() =>
      told?.({
        payload: {
          paused: { task: 7, words: "Any new notices?", project: "Demo", projectId: "p1", why: "Paused for you: it reached its budget of 12 model calls before it had an answer.", turn: 4 },
        },
      }),
    );
    const notice = screen.getByRole("alert", { name: "Scheduled task paused" });
    expect(notice.textContent).toContain("“Any new notices?” in Demo");
    expect(notice.textContent).toContain("reached its budget of 12 model calls");
    fireEvent.click(within(notice).getByRole("button", { name: "Review" }));
    expect(onReview).toHaveBeenCalledWith("p1");
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
