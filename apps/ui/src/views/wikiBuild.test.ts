// S299: what a map tells of the Wiki, kept as told, and the tree drawn from it. Invented pages.
import { describe, expect, it, vi } from "vitest";
import type { CodexEntryView, CodexTree } from "../bindings";
import { plan, told } from "../fixtures/wiki";
import { NO_WIKI_BUILD, wikiRows, wikiTelling, wikiTold, type WikiBuild, type WikiPageTold, type WikiPlan, type WikiRow } from "./wikiBuild";

const after = (...frames: (WikiPlan | WikiPageTold | null)[]): WikiBuild => frames.reduce(wikiTold, NO_WIKI_BUILD);

describe("what a map tells of the Wiki, kept as told", () => {
  it("keeps the plan, the newest telling of each page, the page being written and how far the map has got", () => {
    const source = "documents/d1/source.md";
    let build = after(plan, told(source, "writing", 0));
    expect(build.plan).toBe(plan);
    expect(build.writing?.number).toBe(1);
    expect(build.writing?.total).toBe(6);
    build = wikiTold(build, told(source, "written", 1));
    expect(build.writing).toBeNull();
    expect(build.pages[source]?.state).toBe("written");
    expect(build.last?.done).toBe(1);
    // A map starting has told nothing, whatever the one before it said.
    expect(wikiTold(build, null)).toBe(NO_WIKI_BUILD);
  });

  it("keeps what was told of each page as the plan grows (S300): a document's pages first, the rest at the Wiki's step", () => {
    const source = "documents/d1/source.md";
    const first: WikiPlan = {
      kind: "wikiPlan",
      total: 2,
      growing: true,
      folders: plan.folders.filter((f) => f.name === "documents"),
    };
    let build = after(first, told(source, "writing", 0), told(source, "written", 1), told("documents/d1/extraction.md", "writing", 1));
    expect(build.writing?.path).toBe("documents/d1/extraction.md");
    build = wikiTold(build, plan);
    expect(build.plan).toBe(plan);
    expect(build.pages[source]?.state).toBe("written");
    expect(build.writing?.path).toBe("documents/d1/extraction.md");
    expect(build.line).toEqual([source]);
    expect(build.last?.done).toBe(1);
    // The tree takes the fuller plan, the page told before it kept as told.
    const rows = wikiRows({ folders: [] }, build, true).flatMap((f) => f.rows.map((r) => [r.path, r.state]));
    expect(rows).toContainEqual([source, "written"]);
    expect(rows).toContainEqual(["chapters/c1.md", "toCome"]);
    expect(rows).toHaveLength(6);
  });

  it("lines up the finished pages to show: the newest, behind the page a model last wrote for; a burst of the others leaves its newest", () => {
    const build = after(
      plan,
      told("documents/d1/source.md", "written", 1),
      told("documents/d1/extraction.md", "written", 2),
      told("chapters/c1.md", "writing", 2),
      told("chapters/c1.md", "written", 3),
      told("themes/timeline.md", "written", 4),
    );
    // A page with no new writing never takes the newest place from one a model wrote for.
    expect(build.line).toEqual(["chapters/c1.md"]);
    const ended = [told("overview.md", "written", 5), told("index.md", "written", 6)].reduce(wikiTold, build);
    // Never more than two, however fast pages a model wrote for are written: what is shown is one page behind at most.
    expect(wikiTold(build, told("overview.md", "written", 5)).line).toEqual(["chapters/c1.md", "overview.md"]);
    // The view ends on the front page, not on the index behind it.
    expect(ended.line).toEqual(["chapters/c1.md", "overview.md"]);
    // Before any page a model wrote for, a burst of the others leaves its newest.
    expect(after(plan, told("documents/d1/source.md", "written", 1), told("documents/d1/extraction.md", "written", 2)).line).toEqual(["documents/d1/extraction.md"]);
    // A page not written is never in the line.
    expect(wikiTold(after(plan), told("chapters/c1.md", "notWritten", 1, "Its digest was not written: the host did not answer.")).line).toEqual([]);
  });

  it("is kept for one project at a time: another project's frames are let go, and those who listen are told", () => {
    const telling = wikiTelling();
    const heard = vi.fn();
    telling.subscribe(heard);
    telling.tell("p1", null);
    telling.tell("p1", plan);
    telling.tell("p2", told("index.md", "written", 1));
    expect(telling.get("p1").plan).toBe(plan);
    expect(telling.get("p1").last).toBeNull();
    expect(telling.get("p2")).toBe(NO_WIKI_BUILD);
    expect(heard).toHaveBeenCalledTimes(1);
    telling.tell("p2", null);
    expect(telling.get("p1")).toBe(NO_WIKI_BUILD);
  });
});

describe("the tree drawn from the Wiki as kept and the map's telling", () => {
  const kept: CodexTree = {
    folders: [
      { name: "Reference: Trial", pages: [{ path: "reference/trial/guide.md", title: "Guide" }] },
      { name: "chapters", pages: [{ path: "chapters/c0.md", title: "Chapter 0: Before" }, { path: "chapters/c1.md", title: "Chapter 1: The opening", stale: true }] },
      { name: "harness", pages: [{ path: "harness/notes.md", title: "Notes" }] },
    ],
  };

  it("draws the Wiki as kept where no map has told anything", () => {
    const rows = wikiRows(kept, NO_WIKI_BUILD, false);
    expect(rows.map((f) => f.name)).toEqual(["Reference: Trial", "chapters", "harness"]);
    expect(rows[1].rows.map((r) => [r.title, r.state, r.stale, r.opens])).toEqual([
      ["Chapter 0: Before", "kept", false, true],
      ["Chapter 1: The opening", "kept", true, true],
    ]);
  });

  it("leads with the plan as the core laid it out, each page as the map has got to it, then what else the Wiki keeps", () => {
    const build = after(plan, told("documents/d1/source.md", "written", 1), told("documents/d1/extraction.md", "writing", 1));
    const rows = wikiRows(kept, build, true);
    expect(rows.map((f) => f.name)).toEqual(["Pages", "chapters", "documents", "themes", "Reference: Trial", "harness"]);
    expect(rows[0].rows.map((r) => [r.title, r.state, r.opens])).toEqual([
      ["What this project knows", "toCome", false],
      ["Case index", "toCome", false],
    ]);
    // A planned page the Wiki already keeps is there to open, and is not called out of date while the map runs (no
    // wall of out of date as a later map begins); a page the plan does not hold follows the plan's.
    expect(rows[1].rows.map((r) => [r.title, r.state, r.stale, r.opens])).toEqual([
      ["Chapter 1: The opening", "kept", false, true],
      ["Chapter 0: Before", "kept", false, true],
    ]);
    // Once the map has ended the tree is the Wiki's own again, and a page it left out of date says so.
    expect(wikiRows(kept, build, false).find((f) => f.name === "chapters")?.rows.map((r) => [r.title, r.stale])).toEqual([
      ["Chapter 0: Before", false],
      ["Chapter 1: The opening", true],
    ]);
    expect(rows[2].rows.map((r) => [r.title, r.state, r.opens])).toEqual([
      ["Extraction of plan.md", "writing", false],
      ["plan.md", "written", true],
    ]);
  });

  it("keeps pages in their folders, but for those a running map lists in its own order (S439)", () => {
    const page = (path: string, title: string, pages: CodexEntryView[] = []): CodexEntryView => ({ path, title, pages });
    const source = page("documents/d1/source.md", "plan.md", [page("documents/d1/extraction.md", "Extraction")]);
    const nested: CodexTree = {
      folders: [{ name: "documents", pages: [{ path: "documents/spring", title: "spring", folder: true, pages: [source] }, { path: "documents/autumn", title: "autumn", folder: true, pages: [page("documents/d9/source.md", "notes.md")] }] }],
    };
    const build = after(plan, told("documents/d1/source.md", "written", 1), told("documents/d1/extraction.md", "written", 2));
    const shape = (rows: WikiRow[]): unknown[] => rows.map((r) => (r.rows ? [r.title, shape(r.rows)] : r.title));
    const documents = (running: boolean) => shape(wikiRows(nested, build, running).find((f) => f.name === "documents")?.rows ?? []);
    // No page twice: what the plan lists leaves its folder, which is not drawn once it holds nothing.
    expect(documents(true)).toEqual(["Extraction of plan.md", "plan.md", ["autumn", ["notes.md"]]]);
    expect(documents(false)).toEqual([["spring", [["plan.md", ["Extraction"]]]], ["autumn", ["notes.md"]]]);
    const spring = wikiRows(nested, build, false).find((f) => f.name === "documents")?.rows[0];
    expect([spring?.opens, spring?.rows?.[0].opens, spring?.rows?.[0].state]).toEqual([false, true, "written"]);
  });

  it("says why a page was not written, and drops a page still to come once the map has ended", () => {
    const why = "Its digest was not written: the host did not answer.";
    const build = after(plan, told("chapters/c1.md", "notWritten", 1, why));
    const running = wikiRows(null, build, true);
    expect(running.find((f) => f.name === "chapters")?.rows[0]).toEqual({
      path: "chapters/c1.md",
      title: "Chapter 1: The opening",
      state: "notWritten",
      why,
      stale: false,
      opens: false,
    });
    const ended = wikiRows(null, build, false);
    expect(ended.map((f) => f.name)).toEqual(["chapters"]);
  });
});
