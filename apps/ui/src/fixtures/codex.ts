// Test-only data, shaped by the bindings' types. Invented content; never imported by a production path.
import type { CodexPageView, CodexTree } from "../bindings";

export const tree: CodexTree = {
  folders: [
    {
      name: "Reference",
      pages: [
        { path: "reference/front", title: "The project at a glance" },
        { path: "reference/people/director", title: "The Director", stale: true },
      ],
    },
    { name: "Practice", pages: [] },
    { name: "Casebook: the postponed opening", pages: [{ path: "casebook/opening/timeline", title: "Timeline" }] },
  ],
};

export const page: CodexPageView = {
  path: "reference/people/director",
  title: "The Director",
  description: "Who the Director is and what she decided.",
  writtenByRun: "run-0042",
  asOf: "2026-11-04T23:10:00Z",
  stale: "Two documents it was written from have changed since.",
  bodyMd: "## Decisions\n\n- Moved the opening to June\n",
  blocks: [
    { kind: "heading", level: 2, text: "Decisions" },
    { kind: "listItem", text: "Moved the opening to June." },
    { kind: "listItem", text: "Asked the board to agree it on 14 March." },
    { kind: "quote", text: "I have decided we will move the opening to June" },
    { kind: "paragraph", text: "<b>Not bold</b>: words are drawn as text, never as markup." },
    { kind: "code", text: "N3 -> E12" },
  ],
};
