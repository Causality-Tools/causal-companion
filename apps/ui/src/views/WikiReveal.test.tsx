// S299: a finished page revealed at reading pace, with the page's clock in the test's hands.
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { wikiPage } from "../fixtures/wiki";
import { HEAD_AFTER_MS, WikiReveal } from "./WikiReveal";

const page = wikiPage("chapters/c1.md", "The opening was postponed in March, after the furnace failed, and the board agreed a new date in June.");
const WHOLE = "SummaryThe opening was postponed in March, after the furnace failed, and the board agreed a new date in June.The opening moved to June.The board agreed it on 14 March.";
// What the reveal reads out: the page's section of prose, not the lists after it (round 2's look).
const READ = "SummaryThe opening was postponed in March, after the furnace failed, and the board agreed a new date in June.";
const body = () => document.querySelector(".codex-body")?.textContent ?? "";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

/** A page that allows motion, whose frames run only when the test says, at the time it says. */
function clock() {
  let waiting: FrameRequestCallback[] = [];
  vi.stubGlobal("matchMedia", () => ({ matches: false }));
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => waiting.push(cb));
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
  return (now: number) =>
    act(() => {
      const run = waiting;
      waiting = [];
      for (const cb of run) cb(now);
    });
}

describe("a finished page revealed at reading pace (criterion 2)", () => {
  it("shows the page's own text word by word, block by block, never more than the page keeps, and says when it is whole", () => {
    const frame = clock();
    const revealed = vi.fn();
    render(<WikiReveal page={page} onRevealed={revealed} />);
    const article = screen.getByRole("article", { name: "Wiki page: Chapter 1: The opening" });
    expect(body()).toBe("");
    expect(article.getAttribute("aria-busy")).toBe("true");

    frame(0);
    expect(body()).toBe("Summary");
    // Half a second on, at reading pace: some of the first paragraph, and nothing after it yet.
    frame(500);
    expect(body()).toBe("SummaryThe opening was postponed in March, after");
    expect(document.querySelectorAll(".codex-body p")).toHaveLength(1);
    expect(document.querySelector(".codex-body ul")).toBeNull();
    expect(revealed).not.toHaveBeenCalled();

    // Every frame on the way shows a beginning of the page's text, and each word arrives as a word of its own.
    for (let now = 600; now <= 3000; now += 100) {
      frame(now);
      expect(READ.startsWith(body())).toBe(true);
    }
    expect(body()).toBe(READ);
    expect(document.querySelectorAll(".codex-body li")).toHaveLength(0);
    expect(document.querySelector(".codex-body h4 .wiki-word")?.textContent).toBe("Summary");
    expect(article.getAttribute("aria-busy")).toBe("false");
    expect(revealed).toHaveBeenCalledTimes(1);
    expect(revealed).toHaveBeenCalledWith("chapters/c1.md");
  });

  it("reveals a long page at the same pace, never racing through it, then stands the rest whole beneath", () => {
    const frame = clock();
    const revealed = vi.fn();
    const text = Array.from({ length: 600 }, (_, i) => `w${i}`).join(" ");
    render(<WikiReveal page={{ ...page, bodyMd: text, blocks: [{ kind: "paragraph", text }] }} onRevealed={revealed} />);
    frame(0);
    // Ten seconds in: a hundred and forty words or so, however long the page is.
    frame(10_000);
    expect(body().split(" ").length).toBeGreaterThan(130);
    expect(body().split(" ").length).toBeLessThan(150);
    expect(revealed).not.toHaveBeenCalled();
    // Half a minute of words revealed, the whole page is there to read.
    frame(31_000);
    expect(body()).toBe(text);
    expect(revealed).toHaveBeenCalledTimes(1);
  });

  it("goes faster while another page waits its turn", () => {
    const frame = clock();
    render(<WikiReveal page={page} hurried />);
    frame(0);
    frame(300);
    // At reading pace 300 ms shows five words; hurried, four times as many.
    expect(body().split(" ").length).toBeGreaterThan(15);
  });

  it("appears whole, at once, under reduced motion or when it is the person's own page (criterion 4)", () => {
    const revealed = vi.fn();
    // A page that cannot be asked counts as reduced motion.
    render(<WikiReveal page={page} onRevealed={revealed} />);
    expect(body()).toBe(READ);
    expect(revealed).toHaveBeenCalledWith("chapters/c1.md");
    cleanup();

    const frame = clock();
    render(<WikiReveal page={page} whole />);
    expect(body()).toBe(WHOLE);
    frame(0);
    expect(body()).toBe(WHOLE);
  });
});

describe("what the panel reads of a page (round 2's look)", () => {
  const front = {
    ...page,
    title: "What this project knows",
    description: "The front page [c1.1], with 26 things [e2, e5] worth checking.",
    blocks: [
      { kind: "heading" as const, level: 1, text: "What this project knows" },
      { kind: "paragraph" as const, text: "The same note that opens every page." },
      { kind: "heading" as const, level: 2, text: "Overview" },
      { kind: "paragraph" as const, text: "The exhibition opens in June [e2], after the storm [c1.1, c2.7]." },
      { kind: "listItem" as const, text: "[e2] plan.md, characters 1-20: a quote" },
      { kind: "heading" as const, level: 2, text: "Key entities" },
    ],
  };
  it("reads the prose alone: no title twice, no opening note, no evidence list, no citation marks", () => {
    render(<WikiReveal page={front} />);
    expect(body()).toBe("OverviewThe exhibition opens in June, after the storm.");
    expect(screen.getAllByText("What this project knows")).toHaveLength(1);
    expect(document.querySelector(".wiki-reveal-description")?.textContent).toBe("The front page, with 26 things worth checking.");
  });
  it("shows the person's own page whole but for its title heading", () => {
    render(<WikiReveal page={front} whole />);
    expect(body()).toContain("The same note that opens every page.");
    expect(body()).toContain("plan.md, characters 1-20");
    expect(screen.getAllByText("What this project knows")).toHaveLength(1);
  });
});

describe("a page revealed whole (S304)", () => {
  it("returns to its head a moment after the reveal carried it down, unless the person scrolled it", () => {
    const frame = clock();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      render(<WikiReveal page={page} />);
      const box = document.querySelector<HTMLDivElement>(".codex-body")!;
      const scrollTo = vi.fn();
      box.scrollTo = scrollTo as unknown as typeof box.scrollTo;
      // jsdom lays nothing out: the box says it was carried 120 px down, as the reveal does with a long page.
      Object.defineProperty(box, "scrollTop", { configurable: true, get: () => 120, set: () => undefined });
      frame(0);
      for (let now = 100; now <= 4000; now += 100) frame(now);
      expect(body()).toBe(READ);
      act(() => void vi.advanceTimersByTime(HEAD_AFTER_MS - 100));
      expect(scrollTo).not.toHaveBeenCalled();
      act(() => void vi.advanceTimersByTime(200));
      expect(scrollTo).toHaveBeenCalledWith({ top: 0, behavior: "smooth" });
      // A page the person scrolled away from its foot is left where they put it.
      cleanup();
      render(<WikiReveal page={wikiPage("chapters/c1.md", "A second page, scrolled by the person before its reveal ended.")} />);
      const second = document.querySelector<HTMLDivElement>(".codex-body")!;
      const kept = vi.fn();
      second.scrollTo = kept as unknown as typeof second.scrollTo;
      Object.defineProperty(second, "scrollTop", { configurable: true, get: () => 0, set: () => undefined });
      Object.defineProperty(second, "scrollHeight", { configurable: true, get: () => 900 });
      Object.defineProperty(second, "clientHeight", { configurable: true, get: () => 300 });
      frame(5000);
      act(() => void second.dispatchEvent(new Event("scroll")));
      Object.defineProperty(second, "scrollTop", { configurable: true, get: () => 40, set: () => undefined });
      for (let now = 5100; now <= 9000; now += 100) frame(now);
      act(() => void vi.advanceTimersByTime(HEAD_AFTER_MS * 2));
      expect(kept).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });
});

