import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { LessonView, MemoryView_Serialize as MemoryView } from "../bindings";

vi.mock("../bindings", () => ({
  commands: {
    lessons: vi.fn(),
    reviewLesson: vi.fn(),
    goBack: vi.fn(),
  },
}));

import { commands } from "../bindings";
import { Memory } from "./Memory";

const NOTE = "Lesson writing is off until it is measured to help, so the app's questions write no lesson and read none yet.";
const waiting: LessonView = {
  id: "aaaaaaaaaaaa",
  cue: "a question about who decided something",
  lesson: "look the person up in the map before reading, because the link carries the decision",
  confidence: "high",
  quarantined: true,
  source: "Learned with a project document in view.",
  standing: "Waiting for your review. It steers nothing until you keep it.",
};
const own: LessonView = {
  id: "bbbbbbbbbbbb",
  cue: "a question about a date",
  lesson: "plan the lookups before reading, because it saves a round",
  confidence: "medium",
  quarantined: false,
  source: "Drawn only from your own words.",
  standing: "Kept.",
};
const listed: MemoryView = {
  note: NOTE,
  projects: [
    { project: "p1", name: "Harbour reply", lessons: [waiting, own], usage: "9 %: 198 of 2,200 characters", unavailable: null },
    { project: "p2", name: "Lamp Room", lessons: [], usage: "", unavailable: "Open in the harness command." },
  ],
  shared: [],
};
const ADOPTED = {
  words:
    "This project works by version 2 of its harness, adopted on 2026-11-10: the procedure editor's change to approach.md, chosen blind among 3 answers with the first answer in the pool.",
  back: "Go back restores version 1.",
};
const SHARED = {
  id: "2",
  state: "promoted",
  words:
    "Shared with every project since 2026-11-10: how an answer task starts from resolve, then neighbourhood, measured in 3 wins across 2 projects (Harbour reply, Lamp Room).",
};
const REVERTED = {
  id: "1",
  state: "reverted",
  words:
    "No longer shared: how an answer task starts from timeline, measured in 3 wins across 2 projects (Harbour reply, Lamp Room).",
  why: "A later answer that worked by it had 1 claim its sources do not support. The run that showed it: ask-1700000000 in Lamp Room.",
};
const adopting: MemoryView = {
  note: NOTE,
  projects: [
    { ...listed.projects[0], adopted: ADOPTED },
    { project: "p3", name: "Quay works", lessons: [], usage: "0 %: 0 of 2,200 characters", unavailable: null, adopted: { words: "This project works by version 1 of its harness.", back: "Go back returns this project to the harness it inherits." } },
  ],
  shared: [SHARED, REVERTED],
};

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: listed });
});

describe("Memory: From your projects (S100)", () => {
  it("lists each project's lessons as the core orders them, the one waiting for review first with Keep and Discard", async () => {
    render(<Memory />);
    const section = await screen.findByRole("region", { name: "Harbour reply" });
    expect(screen.getByText(NOTE)).toBeTruthy();
    expect(within(section).getByText("9 %: 198 of 2,200 characters")).toBeTruthy();
    const items = within(section).getAllByRole("listitem");
    expect(items).toHaveLength(2);
    expect(within(items[0]).getByText(`When ${waiting.cue}: ${waiting.lesson}`)).toBeTruthy();
    expect(
      within(items[0]).getByText(
        "Waiting for your review. It steers nothing until you keep it. Learned with a project document in view. Confidence: high.",
      ),
    ).toBeTruthy();
    expect(within(items[0]).getByRole("button", { name: "Keep" })).toBeTruthy();
    expect(within(items[0]).getByRole("button", { name: "Discard" })).toBeTruthy();
    // One drawn only from the person's own words is not waiting: nothing to keep or discard.
    expect(within(items[1]).getByText("Kept. Drawn only from your own words. Confidence: medium.")).toBeTruthy();
    expect(within(items[1]).queryByRole("button")).toBeNull();
    // A project whose lessons cannot be read says why.
    const other = screen.getByRole("region", { name: "Lamp Room" });
    expect(within(other).getByText("Its lessons can't be read just now. Open in the harness command.")).toBeTruthy();
  });

  it("keeps a waiting lesson through the core and shows the list it hands back", async () => {
    const after: MemoryView = {
      note: NOTE,
      projects: [{ ...listed.projects[0], lessons: [own, { ...waiting, quarantined: false, standing: "Kept." }] }],
      shared: [],
    };
    vi.mocked(commands.reviewLesson).mockResolvedValue({ status: "ok", data: after });
    render(<Memory />);
    fireEvent.click(await screen.findByRole("button", { name: "Keep" }));
    await waitFor(() => expect(commands.reviewLesson).toHaveBeenCalledWith("p1", "aaaaaaaaaaaa", true));
    expect(await screen.findByText("Kept. It is out of quarantine.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Keep" })).toBeNull();
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
  });

  it("discards a waiting lesson, and says a refusal in the core's words", async () => {
    vi.mocked(commands.reviewLesson).mockResolvedValueOnce({
      status: "error",
      error: { problem: "learning/not-in-quarantine", message: "That lesson is not waiting for your review.", nextStep: "Nothing was changed. Open Memory again to see the lessons that wait." },
    });
    render(<Memory />);
    fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
    expect(await screen.findByText("That lesson is not waiting for your review.")).toBeTruthy();
    expect(commands.reviewLesson).toHaveBeenCalledWith("p1", "aaaaaaaaaaaa", false);
    vi.mocked(commands.reviewLesson).mockResolvedValueOnce({
      status: "ok",
      data: { note: NOTE, projects: [{ ...listed.projects[0], lessons: [own] }], shared: [] },
    });
    fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    expect(await screen.findByText("Discarded. No run reads it, and it is not written again.")).toBeTruthy();
    expect(screen.getAllByRole("listitem")).toHaveLength(1);
  });

  it("says so when no project holds a lesson", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: { note: NOTE, projects: [], shared: [] } });
    render(<Memory />);
    expect(await screen.findByText("No lessons yet, and no project has adopted a harness.")).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Across your projects" })).toBeNull();
  });
});

describe("Memory: the adopted harness and what is shared across projects (S102)", () => {
  it("says the version a project works by and what Go back restores, a project with no lesson among them", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: adopting });
    render(<Memory />);
    const section = await screen.findByRole("region", { name: "Harbour reply" });
    expect(within(section).getByText(ADOPTED.words)).toBeTruthy();
    expect(within(section).getByText("Go back restores version 1.")).toBeTruthy();
    expect(within(section).getByRole("button", { name: "Go back" })).toBeTruthy();
    const bare = screen.getByRole("region", { name: "Quay works" });
    expect(within(bare).getByText("Go back returns this project to the harness it inherits.")).toBeTruthy();
    expect(within(bare).queryAllByRole("listitem")).toHaveLength(0);
    // A project with no lesson shows no use of the cap.
    expect(within(bare).queryByText("0 %: 0 of 2,200 characters")).toBeNull();
  });

  it("goes back through the core and shows the list it hands back, a refusal in the core's words", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: adopting });
    vi.mocked(commands.goBack).mockResolvedValueOnce({
      status: "ok",
      data: { ...adopting, projects: [{ ...listed.projects[0], adopted: { words: "This project works by version 1 of its harness.", back: "Go back returns this project to the harness it inherits." } }] },
    });
    render(<Memory />);
    const section = await screen.findByRole("region", { name: "Harbour reply" });
    fireEvent.click(within(section).getByRole("button", { name: "Go back" }));
    await waitFor(() => expect(commands.goBack).toHaveBeenCalledWith("p1"));
    expect(await screen.findByText("Gone back. This project's next question runs on the harness before.")).toBeTruthy();
    expect(screen.getByText("This project works by version 1 of its harness.")).toBeTruthy();
    expect(screen.queryByText(ADOPTED.words)).toBeNull();
    expect(screen.queryByRole("region", { name: "Quay works" })).toBeNull();

    vi.mocked(commands.goBack).mockResolvedValueOnce({
      status: "error",
      error: { problem: "learning/nothing-adopted", message: "This project has adopted no harness to go back from.", nextStep: "Nothing was changed. It runs on what it inherits." },
    });
    fireEvent.click(screen.getByRole("button", { name: "Go back" }));
    expect(await screen.findByText("This project has adopted no harness to go back from.")).toBeTruthy();
    expect(screen.getByText("This project works by version 1 of its harness.")).toBeTruthy();
  });

  it("lists what is shared across projects, and says which win was taken back, why, and the run that showed harm", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: adopting });
    render(<Memory />);
    const across = await screen.findByRole("region", { name: "Across your projects" });
    const items = within(across).getAllByRole("listitem");
    expect(items).toHaveLength(2);
    expect(within(items[0]).getByText(SHARED.words)).toBeTruthy();
    expect(within(items[1]).getByText(REVERTED.words)).toBeTruthy();
    expect(within(items[1]).getByText(REVERTED.why)).toBeTruthy();
    expect(items[1].className).toContain("taken-back");
    expect(items[0].className).not.toContain("taken-back");
  });

  it("offers no Go back for a project that adopted nothing, and no section when nothing is shared", async () => {
    render(<Memory />);
    await screen.findByRole("region", { name: "Harbour reply" });
    expect(screen.queryByRole("button", { name: "Go back" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Across your projects" })).toBeNull();
  });
});
