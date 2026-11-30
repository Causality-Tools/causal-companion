// S299: the Wiki view outside the build view while a map writes the Wiki, over a stand-in for the core.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CodexTree_Serialize as CodexTree } from "../bindings";
import { plan, told, wikiPage } from "../fixtures/wiki";

vi.mock("../bindings", () => ({
  commands: {
    codexTree: vi.fn(),
    codexPage: vi.fn(),
    wikiFolder: vi.fn(() => Promise.resolve({ status: "ok", data: { words: "" } })),
  },
}));

import { commands } from "../bindings";
import { ProjectCodex } from "./ProjectCodex";
import { wikiTelling, type WikiPageTold, type WikiPlan, type WikiTelling } from "./wikiBuild";

const SOURCE = "documents/d1/source.md";
const lost = { problem: "core/not-answering", message: "The Wiki could not be read.", nextStep: "Try again in a moment." };
let kept: CodexTree;
let telling: WikiTelling;
const tell = (...frames: (WikiPlan | WikiPageTold | null)[]) =>
  act(async () => {
    for (const f of frames) telling.tell("p1", f);
  });
const opened = () => vi.mocked(commands.codexPage).mock.calls.map((c) => c[1]);

beforeEach(() => {
  kept = { folders: [{ name: "documents", pages: [{ path: SOURCE, title: "plan.md", stale: true }] }] };
  telling = wikiTelling();
  vi.mocked(commands.codexTree).mockImplementation(() => Promise.resolve({ status: "ok", data: kept }));
  vi.mocked(commands.codexPage).mockImplementation((_project, path) => Promise.resolve({ status: "ok", data: wikiPage(path) }));
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("the Wiki view while a map writes the Wiki (criterion 3)", () => {
  it("grows as the build view's tree does: what is being written, pages to come faint, each page as the map gets to it", async () => {
    render(<ProjectCodex project="p1" telling={telling} mapping />);
    expect(await screen.findByRole("button", { name: "plan.md" })).toBeTruthy();
    expect(screen.queryByRole("status", { name: "The Wiki now" })).toBeNull();

    await tell(null, plan, told(SOURCE, "writing", 0));
    expect(screen.getByRole("status", { name: "The Wiki now" }).textContent).toBe("Writing page 1 of 6plan.md");
    const tree = screen.getByRole("navigation", { name: "Wiki" });
    expect(within(tree).getAllByRole("heading").map((h) => h.textContent)).toEqual(["Pages", "chapters", "documents", "themes"]);
    expect(screen.getByText("Timeline").closest("li")?.className).toBe("wiki-row to-come");
    expect(screen.getByText("plan.md", { selector: ".codex-entry" }).closest("li")?.className).toBe("wiki-row writing");

    // Written in this run, it is not out of date; the tree is read again from the core.
    const reads = vi.mocked(commands.codexTree).mock.calls.length;
    await tell(told(SOURCE, "written", 1));
    const row = screen.getByRole("button", { name: "plan.md" }).closest("li");
    expect(row?.className).toBe("wiki-row written fresh");
    expect(row?.textContent).toBe("plan.md");
    expect(vi.mocked(commands.codexTree).mock.calls.length).toBe(reads + 1);
  });

  it("keeps the page that is open while the map writes and when it ends, and never returns to the front page", async () => {
    const { rerender } = render(<ProjectCodex project="p1" telling={telling} mapping refresh={0} />);
    const entry = await screen.findByRole("button", { name: "plan.md" });
    await act(async () => fireEvent.click(entry));
    expect(screen.getByRole("article", { name: "Wiki page: plan.md" })).toBeTruthy();
    fireEvent.change(screen.getByRole("textbox", { name: "Your note" }), { target: { value: "Half a thought" } });

    // The map writes pages, the open one among them: it stays open, read again as it now stands.
    await tell(null, plan, told(SOURCE, "writing", 0), told(SOURCE, "written", 1));
    await tell(told("overview.md", "written", 5), told("index.md", "written", 6));
    expect(screen.getByRole("article", { name: "Wiki page: plan.md" })).toBeTruthy();
    expect(opened()).toEqual([SOURCE, SOURCE]);

    // The map ends: the Wiki now has a front page. The view is not built again and the page stays, with the
    // note half typed beside it.
    kept = { front: "overview.md", folders: [{ name: "Pages", pages: [{ path: "overview.md", title: "What this project knows" }] }, ...kept.folders] };
    rerender(<ProjectCodex project="p1" telling={telling} mapping={false} refresh={1} />);
    await act(async () => undefined);
    expect(screen.getByRole("article", { name: "Wiki page: plan.md" })).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Your note" }) as HTMLTextAreaElement).value).toBe("Half a thought");
    expect(opened()).not.toContain("overview.md");

    // Back at the tree, it is the Wiki as it now stands.
    fireEvent.click(screen.getByRole("button", { name: "Back to the Wiki" }));
    expect(screen.getByRole("button", { name: "What this project knows" })).toBeTruthy();
  });

  it("opens the front page once, as it first appears, as before", async () => {
    kept = { front: "overview.md", folders: [{ name: "Pages", pages: [{ path: "overview.md", title: "What this project knows" }] }] };
    render(<ProjectCodex project="p1" telling={telling} />);
    expect(await screen.findByRole("article", { name: "Wiki page: What this project knows" })).toBeTruthy();
  });

  it("shows a read that fails and leaves the tree as it was (criterion 5)", async () => {
    render(<ProjectCodex project="p1" telling={telling} mapping />);
    await screen.findByRole("button", { name: "plan.md" });
    vi.mocked(commands.codexTree).mockImplementation(() => Promise.resolve({ status: "error", error: lost }));
    await tell(null, plan, told("index.md", "notWritten", 1, "The map was stopped before it was written."));
    expect(screen.getByRole("alert").textContent).toBe("The Wiki could not be read.Try again in a moment.");
    expect(screen.getByRole("button", { name: "plan.md" })).toBeTruthy();
    expect(screen.getByText("Case index").closest("li")?.textContent).toBe("Case indexnot writtenThe map was stopped before it was written.");
  });
});
