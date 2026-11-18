// S299: the Wiki in the build view, over a stand-in for the core. What the map tells comes in through the
// telling the window keeps; the tree and each page are read from the core's commands.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CodexTree_Serialize as CodexTree } from "../bindings";
import { plan, told, wikiPage } from "../fixtures/wiki";

vi.mock("../bindings", () => ({ commands: { codexTree: vi.fn(), codexPage: vi.fn() } }));

import { commands } from "../bindings";
import { WikiBuildPanel } from "./WikiBuildPanel";
import { WikiWriting } from "./WikiTree";
import { NO_WIKI_BUILD, wikiTelling, type WikiPageTold, type WikiPlan, type WikiTelling } from "./wikiBuild";

const SOURCE = "documents/d1/source.md";
const EXTRACTION = "documents/d1/extraction.md";
const CHAPTER = "chapters/c1.md";
const lost = { problem: "core/not-answering", message: "The Wiki could not be read.", nextStep: "Try again in a moment." };

let kept: CodexTree;
let telling: WikiTelling;
const tell = (...frames: (WikiPlan | WikiPageTold | null)[]) =>
  act(async () => {
    for (const f of frames) telling.tell("p1", f);
  });
const row = (title: string) => screen.getByText(title, { selector: ".codex-entry" }).closest("li") as HTMLElement;
const onShow = () => within(screen.getByRole("region", { name: "The page on show" })).getByRole("article");

beforeEach(() => {
  kept = { folders: [] };
  telling = wikiTelling();
  vi.mocked(commands.codexTree).mockImplementation(() => Promise.resolve({ status: "ok", data: kept }));
  vi.mocked(commands.codexPage).mockImplementation((_project, path) => Promise.resolve({ status: "ok", data: wikiPage(path) }));
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("the Wiki's panel in the build view (criterion 1)", () => {
  it("says what is being written, as page n of m with its title, and fills the tree in: pages to come faint, written ones to open", async () => {
    render(<WikiBuildPanel project="p1" telling={telling} mapping />);
    await tell(null);
    expect(screen.getByText("A document's pages are written as soon as it is read, and appear here one by one.")).toBeTruthy();
    expect(screen.queryByRole("navigation", { name: "Wiki" })).toBeNull();

    await tell(plan);
    const now = screen.getByRole("status", { name: "The Wiki now" });
    expect(now.textContent).toContain("6 Wiki pages to write");
    // The plan is the faint tree, in the core's order: nothing to open yet.
    const tree = screen.getByRole("navigation", { name: "Wiki" });
    expect(within(tree).getAllByRole("heading").map((h) => h.textContent)).toEqual(["Pages", "chapters", "documents", "themes"]);
    expect([...tree.querySelectorAll("li")].map((li) => li.className)).toEqual(Array(6).fill("wiki-row to-come"));
    expect(within(tree).queryByRole("button")).toBeNull();
    expect(row("What this project knows").textContent).toBe("What this project knowsto come");

    await tell(told(CHAPTER, "writing", 2));
    expect(now.textContent).toBe("Writing page 3 of 6Chapter 1: The opening");
    expect(row("Chapter 1: The opening").className).toBe("wiki-row writing");
    expect(row("Chapter 1: The opening").textContent).toContain("being written");

    kept = { folders: [{ name: "chapters", pages: [{ path: CHAPTER, title: "Chapter 1: The opening" }] }] };
    await tell(told(CHAPTER, "written", 3));
    expect(now.textContent).toContain("Wiki pages written: 3 of 6");
    // The row just written is lit as it eases in, and opens its page; the tree is read again from the core.
    // It is also the newest page, so it is the one on show.
    expect(row("Chapter 1: The opening").className).toBe("wiki-row written fresh chosen");
    expect(within(tree).getByRole("button", { name: "Chapter 1: The opening" })).toBeTruthy();
    expect(row("Case index").className).toBe("wiki-row to-come");
    expect(vi.mocked(commands.codexTree).mock.calls.length).toBeGreaterThan(1);
  });

  it("eases the rows of one burst in one after another, and shows them all at once under reduced motion (criterion 4)", async () => {
    // Under reduced motion, which a page that cannot be asked counts as, no row waits.
    render(<WikiBuildPanel project="p1" telling={telling} mapping />);
    await tell(null, plan, told(SOURCE, "written", 1), told(EXTRACTION, "written", 2));
    expect(row("plan.md").style.transitionDelay).toBe("");
    expect(row("Extraction of plan.md").style.transitionDelay).toBe("");
    cleanup();

    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    vi.stubGlobal("requestAnimationFrame", () => 0);
    vi.stubGlobal("cancelAnimationFrame", () => undefined);
    telling = wikiTelling();
    render(<WikiBuildPanel project="p1" telling={telling} mapping />);
    await tell(null, plan);
    await tell(told(SOURCE, "written", 1), told(EXTRACTION, "written", 2));
    expect(row("Extraction of plan.md").style.transitionDelay).toBe("");
    expect(row("plan.md").style.transitionDelay).toBe("22ms");
  });
});

describe("the newest finished page, and the person's own (criterion 2)", () => {
  it("shows the newest page written as the text the page keeps, and a page the person opens stays while newer ones are written", async () => {
    render(<WikiBuildPanel project="p1" telling={telling} mapping />);
    await tell(null, plan, told(SOURCE, "written", 1));
    expect(onShow().getAttribute("aria-label")).toBe("Wiki page: plan.md");
    // Whole under reduced motion, and only what the core's page holds: its prose, the lists after it left in the Wiki.
    expect(onShow().getAttribute("aria-busy")).toBe("false");
    expect(onShow().querySelector(".codex-body")?.textContent).toBe("SummaryWhat the Wiki keeps of plan.md, in a sentence of its own.");
    expect(within(onShow()).queryAllByRole("listitem")).toHaveLength(0);
    expect(screen.getByText("Newest page")).toBeTruthy();

    await tell(told(EXTRACTION, "written", 2));
    expect(onShow().getAttribute("aria-label")).toBe("Wiki page: Extraction of plan.md");

    // The person opens one from the tree: theirs stays, however many more are written.
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "plan.md" })));
    expect(onShow().getAttribute("aria-label")).toBe("Wiki page: plan.md");
    expect(screen.getByText("The page you opened")).toBeTruthy();
    await tell(told(CHAPTER, "writing", 2), told(CHAPTER, "written", 3), told("themes/timeline.md", "written", 4));
    expect(onShow().getAttribute("aria-label")).toBe("Wiki page: plan.md");
    expect(vi.mocked(commands.codexPage).mock.calls.map((c) => c[1])).not.toContain(CHAPTER);

    // Back to the newest: the last page a model wrote for, which a list written after it does not displace.
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Back to the newest page" })));
    expect(onShow().getAttribute("aria-label")).toBe("Wiki page: Chapter 1: The opening");
    expect(screen.queryByRole("button", { name: "Back to the newest page" })).toBeNull();
  });

  it("shows a page a model wrote for through before a newer one takes its place", async () => {
    vi.useFakeTimers();
    render(<WikiBuildPanel project="p1" telling={telling} mapping />);
    await tell(null, plan, told(SOURCE, "written", 1));
    // The front page is written after its call and the index at once behind it: the front page is not passed
    // over, and it stays: the view ends on what was written, not on the index's list.
    await tell(told("overview.md", "writing", 4), told("overview.md", "written", 5), told("index.md", "written", 6));
    expect(onShow().getAttribute("aria-label")).toBe("Wiki page: What this project knows");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(4100);
    });
    expect(onShow().getAttribute("aria-label")).toBe("Wiki page: What this project knows");
  });
});

describe("failures (criterion 5)", () => {
  it("shows a page that was not written in the tree, with why", async () => {
    const why = "Its digest was not written: the host did not answer.";
    render(<WikiBuildPanel project="p1" telling={telling} mapping />);
    await tell(null, plan, told(CHAPTER, "writing", 2), told(CHAPTER, "notWritten", 3, why, 2));
    expect(row("Chapter 1: The opening").className).toBe("wiki-row not-written");
    // The line counts the pages written, never those the map got to and left: a stopped map does not read as whole.
    expect(screen.getByRole("status", { name: "The Wiki now" }).textContent).toContain("Wiki pages written: 2 of 6");
    expect(row("Chapter 1: The opening").textContent).toBe(`Chapter 1: The openingnot written${why}`);
    // No page was written, so there is none to open; and it is not the page on show.
    expect(screen.queryByRole("button", { name: "Chapter 1: The opening" })).toBeNull();
    expect(screen.queryByRole("region", { name: "The page on show" })).toBeNull();
  });

  it("shows a read that fails and leaves the tree and the page on show as they were", async () => {
    kept = { folders: [{ name: "documents", pages: [{ path: SOURCE, title: "plan.md" }] }] };
    render(<WikiBuildPanel project="p1" telling={telling} mapping />);
    await tell(null, plan, told(SOURCE, "written", 1));
    expect(onShow().getAttribute("aria-label")).toBe("Wiki page: plan.md");
    const before = within(screen.getByRole("navigation", { name: "Wiki" })).getAllByRole("heading").map((h) => h.textContent);

    // The tree cannot be read, nor the next page.
    vi.mocked(commands.codexTree).mockImplementation(() => Promise.resolve({ status: "error", error: lost }));
    vi.mocked(commands.codexPage).mockImplementation(() => Promise.reject(new Error("gone")));
    await tell(told(EXTRACTION, "written", 2));
    const alerts = screen.getAllByRole("alert").map((a) => a.textContent);
    expect(alerts[0]).toBe("The Wiki could not be read.Try again in a moment.");
    expect(alerts[1]).toContain("The page could not be opened");
    expect(onShow().getAttribute("aria-label")).toBe("Wiki page: plan.md");
    // The tree still stands, with what the map has told since drawn over it.
    expect(screen.getByRole("button", { name: "plan.md" })).toBeTruthy();
    expect(within(screen.getByRole("navigation", { name: "Wiki" })).getAllByRole("heading").map((h) => h.textContent)).toEqual(before);
    expect(row("Extraction of plan.md").className).toBe("wiki-row written fresh");

    // The next read that answers takes the failure away.
    vi.mocked(commands.codexTree).mockImplementation(() => Promise.resolve({ status: "ok", data: kept }));
    vi.mocked(commands.codexPage).mockImplementation((_project, path) => Promise.resolve({ status: "ok", data: wikiPage(path) }));
    await tell(told(CHAPTER, "written", 3));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(onShow().getAttribute("aria-label")).toBe("Wiki page: Chapter 1: The opening");
  });
});

describe("the Wiki's line once every page is written (round 2's look)", () => {
  it("keeps no empty line under it at the end, and keeps one between pages so the line never jumps", () => {
    const between = { ...NO_WIKI_BUILD, plan, last: told("index.md", "written", 1) };
    const { container, rerender } = render(<WikiWriting build={between} />);
    expect(container.querySelector(".wiki-writing-title")).toBeTruthy();
    const all = told("index.md", "written", plan.total);
    rerender(<WikiWriting build={{ ...between, last: { ...all, written: all.total } }} />);
    expect(container.querySelector(".wiki-writing-title")).toBeNull();
    expect(screen.getByText(`Wiki pages written: ${all.total} of ${all.total}`)).toBeTruthy();
  });
});

describe("the Wiki's line while documents are read (arc V3's look)", () => {
  it("never reads as a finished Wiki while the core says the plan is still growing", () => {
    const growing = { ...plan, total: 4, growing: true };
    const read = { ...told(SOURCE, "written", 4), total: 4 };
    const { container, rerender } = render(<WikiWriting build={{ ...NO_WIKI_BUILD, plan: growing, last: read }} />);
    const now = screen.getByRole("status", { name: "The Wiki now" });
    expect(now.textContent).toBe("Wiki pages written so far: 4More as each document is read");
    expect(now.textContent).not.toContain("4 of 4");
    rerender(<WikiWriting build={{ ...NO_WIKI_BUILD, plan: growing, last: read, writing: { ...told(EXTRACTION, "writing", 4), total: 4 } }} />);
    expect(now.textContent).toBe("Writing page 2Extraction of plan.md");
    // A map stopped while reading says nothing of more to come.
    rerender(<WikiWriting build={{ ...NO_WIKI_BUILD, plan: growing, last: read }} mapping={false} />);
    expect(now.textContent).toBe("Wiki pages written so far: 4");
    expect(container.querySelector(".wiki-writing-title")).toBeNull();
  });
});
