import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ChangeView, LessonView, MemoryView_Serialize as MemoryView } from "../bindings";

vi.mock("../bindings", () => ({
  commands: {
    lessons: vi.fn(),
    reviewLesson: vi.fn(),
    goBack: vi.fn(),
    pinLesson: vi.fn(),
    startFresh: vi.fn(),
    undoChange: vi.fn(),
    earlierChanges: vi.fn(),
    profile: vi.fn(() =>
      Promise.resolve({ status: "ok", data: { learning: true, fields: [], notes: [], note: "", room: "" } }),
    ),
    setPreference: vi.fn(),
    forgetPreference: vi.fn(),
    keepLearning: vi.fn(),
    undoRemembered: vi.fn(),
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
  pinned: false,
};
const own: LessonView = {
  id: "bbbbbbbbbbbb",
  cue: "a question about a date",
  lesson: "plan the lookups before reading, because it saves a round",
  confidence: "medium",
  quarantined: false,
  source: "Drawn only from your own words.",
  standing: "Kept.",
  pinned: false,
};
/** What a project with no archived lesson and no change in its ledger adds to its lessons (S103). */
const BARE = { archived: [], changes: [], earlierChanges: 0, canStartFresh: false };
const listed: MemoryView = {
  note: NOTE,
  projects: [
    { project: "p1", name: "Harbour reply", lessons: [waiting, own], usage: "9 %: 198 of 2,200 characters", unavailable: null, ...BARE },
    { project: "p2", name: "Lamp Room", lessons: [], usage: "", unavailable: "Open in the harness command.", ...BARE },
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
    { project: "p3", name: "Quay works", lessons: [], usage: "0 %: 0 of 2,200 characters", unavailable: null, ...BARE, adopted: { words: "This project works by version 1 of its harness.", back: "Go back returns this project to the harness it inherits." } },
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
    expect(within(items[1]).queryByRole("button", { name: "Keep" })).toBeNull();
    expect(within(items[1]).queryByRole("button", { name: "Discard" })).toBeNull();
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

describe("Memory: pin, Start fresh and the ledger's changes (S103)", () => {
  const PINNED: LessonView = { ...own, pinned: true, standing: "Kept. Pinned: it is never retired for want of use." };
  const ARCHIVED: LessonView = {
    id: "cccccccccccc",
    cue: "a question about a deadline",
    lesson: "read the newest file first, because it supersedes the rest",
    confidence: "low",
    quarantined: false,
    source: "Drawn only from your own words.",
    standing: "Archived: no run reads it. Pin it to bring it back.",
    pinned: false,
  };
  const FRESH: ChangeView = {
    id: "f".repeat(64),
    words: "You started this project fresh: 2 lessons archived, and its adopted harness set aside.",
    day: "2026-11-10",
    canUndo: true,
  };
  const WRITTEN: ChangeView = {
    id: "e".repeat(64),
    words: "The review wrote a lesson: when a question about a date: plan the lookups before reading, because it saves a round",
    day: "2026-11-09",
    canUndo: false,
  };
  const learning: MemoryView = {
    note: NOTE,
    projects: [
      {
        ...listed.projects[0],
        lessons: [waiting, own],
        archived: [ARCHIVED],
        changes: [WRITTEN],
        earlierChanges: 0,
        canStartFresh: true,
        adopted: ADOPTED,
      },
    ],
    shared: [],
  };
  const started: MemoryView = {
    note: NOTE,
    projects: [
      { ...listed.projects[0], lessons: [], usage: "0 %: 0 of 2,200 characters", archived: [ARCHIVED, own], changes: [FRESH, WRITTEN], earlierChanges: 3, canStartFresh: false },
    ],
    shared: [],
  };

  it("pins and unpins a lesson through the core, and shows the list it hands back", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: learning });
    vi.mocked(commands.pinLesson).mockResolvedValueOnce({
      status: "ok",
      data: { ...learning, projects: [{ ...learning.projects[0], lessons: [waiting, PINNED] }] },
    });
    render(<Memory />);
    const lessons = await screen.findByRole("list", { name: "Lessons" });
    const items = within(lessons).getAllByRole("listitem");
    // Every lesson can be pinned, one waiting for review among them, beside its Keep and Discard.
    expect(within(items[0]).getByRole("button", { name: "Pin" })).toBeTruthy();
    expect(within(items[0]).getByRole("button", { name: "Keep" })).toBeTruthy();
    fireEvent.click(within(items[1]).getByRole("button", { name: "Pin" }));
    await waitFor(() => expect(commands.pinLesson).toHaveBeenCalledWith("p1", "bbbbbbbbbbbb", true));
    expect(await screen.findByText("Pinned. It is never retired for want of use.")).toBeTruthy();
    expect(screen.getByText("Kept. Pinned: it is never retired for want of use. Drawn only from your own words. Confidence: medium.")).toBeTruthy();

    vi.mocked(commands.pinLesson).mockResolvedValueOnce({ status: "ok", data: learning });
    fireEvent.click(screen.getByRole("button", { name: "Unpin" }));
    await waitFor(() => expect(commands.pinLesson).toHaveBeenLastCalledWith("p1", "bbbbbbbbbbbb", false));
    expect(await screen.findByText("Unpinned.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Unpin" })).toBeNull();
  });

  it("lists the archived lessons apart, and Pin brings one back", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: learning });
    vi.mocked(commands.pinLesson).mockResolvedValueOnce({
      status: "ok",
      data: { ...learning, projects: [{ ...learning.projects[0], lessons: [waiting, own, { ...ARCHIVED, pinned: true, standing: "Kept. Pinned: it is never retired for want of use." }], archived: [] }] },
    });
    render(<Memory />);
    const archived = await screen.findByRole("list", { name: "Archived lessons" });
    const items = within(archived).getAllByRole("listitem");
    expect(items).toHaveLength(1);
    expect(within(items[0]).getByText(`When ${ARCHIVED.cue}: ${ARCHIVED.lesson}`)).toBeTruthy();
    expect(
      within(items[0]).getByText("Archived: no run reads it. Pin it to bring it back. Drawn only from your own words. Confidence: low."),
    ).toBeTruthy();
    expect(screen.getByText("Archived. No run reads these, and nothing is deleted.")).toBeTruthy();
    fireEvent.click(within(items[0]).getByRole("button", { name: "Pin" }));
    await waitFor(() => expect(commands.pinLesson).toHaveBeenCalledWith("p1", "cccccccccccc", true));
    await waitFor(() => expect(screen.queryByRole("list", { name: "Archived lessons" })).toBeNull());
    expect(within(screen.getByRole("list", { name: "Lessons" })).getAllByRole("listitem")).toHaveLength(3);
  });

  it("starts a project fresh through the core, in one change that is then listed with Undo", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: learning });
    vi.mocked(commands.startFresh).mockResolvedValueOnce({ status: "ok", data: started });
    render(<Memory />);
    const section = await screen.findByRole("region", { name: "Harbour reply" });
    fireEvent.click(within(section).getByRole("button", { name: "Start fresh" }));
    await waitFor(() => expect(commands.startFresh).toHaveBeenCalledWith("p1"));
    expect(
      await screen.findByText(
        "Started fresh. This project's next question is planned as if it had learned nothing. Undo it under Changes.",
      ),
    ).toBeTruthy();
    // Nothing is left to start fresh from, so the button goes; nothing was deleted.
    expect(screen.queryByRole("button", { name: "Start fresh" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Go back" })).toBeNull();
    expect(within(screen.getByRole("list", { name: "Lessons" })).queryAllByRole("listitem")).toHaveLength(0);
    expect(within(screen.getByRole("list", { name: "Archived lessons" })).getAllByRole("listitem")).toHaveLength(2);
    const changes = within(screen.getByRole("list", { name: "Changes" })).getAllByRole("listitem");
    expect(changes).toHaveLength(2);
    expect(within(changes[0]).getByText(`2026-11-10: ${FRESH.words}`)).toBeTruthy();
    expect(within(changes[0]).getByRole("button", { name: "Undo" })).toBeTruthy();
    // A change that no longer stands as it was left offers no Undo.
    expect(within(changes[1]).getByText(`2026-11-09: ${WRITTEN.words}`)).toBeTruthy();
    expect(within(changes[1]).queryByRole("button")).toBeNull();
    expect(screen.getByText("And 3 earlier changes.")).toBeTruthy();
  });

  it("undoes one change through the core, and says a refusal in the core's words", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: started });
    vi.mocked(commands.undoChange).mockResolvedValueOnce({
      status: "error",
      error: {
        problem: "learning/changed-since",
        message: "That change cannot be undone on its own: what it changed has been changed again since.",
        nextStep: "Nothing was changed. Undo the later change to it first, under Changes in Memory.",
      },
    });
    render(<Memory />);
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    await waitFor(() => expect(commands.undoChange).toHaveBeenCalledWith("p1", "f".repeat(64)));
    expect(
      await screen.findByText("That change cannot be undone on its own: what it changed has been changed again since."),
    ).toBeTruthy();
    expect(within(screen.getByRole("list", { name: "Archived lessons" })).getAllByRole("listitem")).toHaveLength(2);

    vi.mocked(commands.undoChange).mockResolvedValueOnce({ status: "ok", data: learning });
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Undone. What it changed is as it was before.")).toBeTruthy();
    expect(within(screen.getByRole("list", { name: "Lessons" })).getAllByRole("listitem")).toHaveLength(2);
    expect(screen.getByRole("button", { name: "Go back" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Start fresh" })).toBeTruthy();
  });

  it("lists the earlier changes when asked, each with its Undo, so none is out of reach", async () => {
    const EARLIER: ChangeView[] = [
      { id: "1".repeat(64), words: "You pinned a lesson: when a question about a date: plan the lookups before reading, because it saves a round", day: "2026-11-08", canUndo: true },
      { id: "2".repeat(64), words: "The curator marked a lesson stale: when a question about a date: plan the lookups before reading, because it saves a round", day: "2026-11-07", canUndo: false },
      { id: "3".repeat(64), words: "An improve pass's win was adopted as version 1 of this project's harness.", day: "2026-11-06", canUndo: false },
    ];
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: started });
    vi.mocked(commands.earlierChanges).mockResolvedValueOnce({ status: "ok", data: EARLIER });
    render(<Memory />);
    expect(await screen.findByText("And 3 earlier changes.")).toBeTruthy();
    expect(within(screen.getByRole("list", { name: "Changes" })).getAllByRole("listitem")).toHaveLength(2);
    fireEvent.click(screen.getByRole("button", { name: "Show earlier changes" }));
    await waitFor(() => expect(commands.earlierChanges).toHaveBeenCalledWith("p1"));
    await waitFor(() => expect(within(screen.getByRole("list", { name: "Changes" })).getAllByRole("listitem")).toHaveLength(5));
    // They follow the newest, in the core's order, and the count and its button go.
    const changes = within(screen.getByRole("list", { name: "Changes" })).getAllByRole("listitem");
    expect(within(changes[2]).getByText(`2026-11-08: ${EARLIER[0].words}`)).toBeTruthy();
    expect(within(changes[3]).queryByRole("button")).toBeNull();
    expect(screen.queryByText("And 3 earlier changes.")).toBeNull();
    expect(screen.queryByRole("button", { name: "Show earlier changes" })).toBeNull();

    // An earlier change is undone like any other; the list the core hands back takes their place.
    vi.mocked(commands.undoChange).mockResolvedValueOnce({ status: "ok", data: started });
    fireEvent.click(within(changes[2]).getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(commands.undoChange).toHaveBeenCalledWith("p1", "1".repeat(64)));
    expect(await screen.findByText("Undone. What it changed is as it was before.")).toBeTruthy();
    expect(within(screen.getByRole("list", { name: "Changes" })).getAllByRole("listitem")).toHaveLength(2);
    expect(screen.getByRole("button", { name: "Show earlier changes" })).toBeTruthy();
  });

  it("says why when the earlier changes cannot be listed, and keeps what is shown", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({ status: "ok", data: started });
    vi.mocked(commands.earlierChanges).mockResolvedValueOnce({
      status: "error",
      error: { problem: "desktop/no-such-project", message: "That project is not in your list any more.", nextStep: "Open Memory again." },
    });
    render(<Memory />);
    fireEvent.click(await screen.findByRole("button", { name: "Show earlier changes" }));
    expect(await screen.findByText("That project is not in your list any more.")).toBeTruthy();
    expect(within(screen.getByRole("list", { name: "Changes" })).getAllByRole("listitem")).toHaveLength(2);
    expect(screen.getByRole("button", { name: "Show earlier changes" })).toBeTruthy();
  });

  it("offers no Start fresh and lists no change for a project that has neither", async () => {
    render(<Memory />);
    await screen.findByRole("region", { name: "Harbour reply" });
    expect(screen.queryByRole("button", { name: "Start fresh" })).toBeNull();
    expect(screen.queryByRole("list", { name: "Changes" })).toBeNull();
    expect(screen.queryByRole("list", { name: "Archived lessons" })).toBeNull();
  });
});
