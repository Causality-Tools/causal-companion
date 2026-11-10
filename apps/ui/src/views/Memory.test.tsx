import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { LessonView, MemoryView_Serialize as MemoryView } from "../bindings";

vi.mock("../bindings", () => ({
  commands: {
    lessons: vi.fn(),
    reviewLesson: vi.fn(),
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
      data: { note: NOTE, projects: [{ ...listed.projects[0], lessons: [own] }] },
    });
    fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    expect(await screen.findByText("Discarded. No run reads it, and it is not written again.")).toBeTruthy();
    expect(screen.getAllByRole("listitem")).toHaveLength(1);
  });

  it("says so when no project holds a lesson", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: { note: NOTE, projects: [] } });
    render(<Memory />);
    expect(await screen.findByText("No lessons yet.")).toBeTruthy();
  });
});
