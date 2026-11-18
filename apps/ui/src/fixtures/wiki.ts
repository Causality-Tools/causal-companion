// Test-only data, shaped by the bindings' types. Invented content; never imported by a production path.
import type { CodexPageView_Serialize as CodexPageView } from "../bindings";
import type { WikiPageTold, WikiPlan } from "../views/wikiBuild";

/** A map's plan for a small Wiki: six pages, laid out as the tree will stand, numbered in the order of writing. */
export const plan: WikiPlan = {
  kind: "wikiPlan",
  total: 6,
  growing: false,
  folders: [
    {
      name: "Pages",
      pages: [
        { path: "overview.md", title: "What this project knows", number: 5, waits: true },
        { path: "index.md", title: "Case index", number: 6, waits: false },
      ],
    },
    { name: "chapters", pages: [{ path: "chapters/c1.md", title: "Chapter 1: The opening", number: 3, waits: true }] },
    {
      name: "documents",
      pages: [
        { path: "documents/d1/extraction.md", title: "Extraction of plan.md", number: 2, waits: false },
        { path: "documents/d1/source.md", title: "plan.md", number: 1, waits: false },
      ],
    },
    { name: "themes", pages: [{ path: "themes/timeline.md", title: "Timeline", number: 4, waits: false }] },
  ],
};
const titles = Object.fromEntries(plan.folders.flatMap((f) => f.pages.map((p) => [p.path, p])));
/** One telling of a page of that plan. */
export const told = (path: string, state: WikiPageTold["state"], done: number, why?: string, written = done): WikiPageTold => ({
  kind: "wikiPage",
  path,
  title: titles[path].title,
  state,
  why,
  number: titles[path].number,
  done,
  written,
  total: plan.total,
});

/** A page of that Wiki as the core keeps it. */
export const wikiPage = (path: string, text = `What the Wiki keeps of ${titles[path].title}, in a sentence of its own.`): CodexPageView => ({
  path,
  title: titles[path].title,
  writtenByRun: null,
  asOf: "2026-11-17T22:10:00Z",
  bodyMd: text,
  blocks: [
    { kind: "heading", level: 2, text: "Summary" },
    { kind: "paragraph", text },
    { kind: "listItem", text: "The opening moved to June." },
    { kind: "listItem", text: "The board agreed it on 14 March." },
  ],
});
