import { describe, expect, it } from "vitest";
import type { AnswerInsertView } from "../bindings";
import { insertAnswer, sectionAt, type InsertEngine } from "./insertAnswer";

type P = { paraId: string; blockId: string; text: string; styleId?: string };

/**
 * A stand-in for our editor (eigenpal's cannot run in jsdom), keeping to what spike S173 found the real one
 * does: a paste at the selection puts each line in as a paragraph in the selection's paragraph style, the
 * text after the caret going on the last; a group's writes come out with one Undo.
 */
function fakeEditor(paras: P[], outline: { text: string; level: number; blockId: string }[] = []) {
  let doc = paras.map((p) => ({ ...p }));
  let sel = { block: doc[0]!.blockId, start: 0, end: 0, endBlock: doc[0]!.blockId };
  let n = 0;
  const bookmarks: { name: string; hidden: boolean; block: string; start: number; length: number }[] = [];
  const log: { type: string; grouped: boolean; [k: string]: unknown }[] = [];
  const history: { doc: P[]; marks: number }[] = [];
  let groupOpen: { start: { doc: P[]; marks: number } } | null = null;
  const snapshot = () => ({ doc: doc.map((p) => ({ ...p })), marks: bookmarks.length });
  const engine: InsertEngine = {
    exec(command, options) {
      const grouped = options?.historyGroup !== undefined;
      log.push({ ...command, type: String(command.type), grouped });
      const c = command as Record<string, never>;
      switch (command.type) {
        case "setSelection": {
          const r = c.range as { anchor: { paragraphId: string; offset: number }; head: { paragraphId: string; offset: number } };
          sel = { block: r.anchor.paragraphId, start: r.anchor.offset, endBlock: r.head.paragraphId, end: r.head.offset };
          return { ok: true, changed: false };
        }
        case "paste": {
          if (!groupOpen) history.push(snapshot());
          const i = doc.findIndex((p) => p.blockId === sel.block);
          const j = doc.findIndex((p) => p.blockId === sel.endBlock);
          const head = doc[i]!.text.slice(0, sel.start);
          const tail = doc[j]!.text.slice(sel.end);
          const lines = String(c.text).split("\n");
          const style = doc[i]!.styleId;
          const made: P[] = lines.map((line, k) =>
            k === 0
              ? { ...doc[i]!, text: head + line + (lines.length === 1 ? tail : "") }
              : { paraId: `new${++n}`, blockId: `#new:${n}`, styleId: style, text: line + (k === lines.length - 1 ? tail : "") },
          );
          doc = [...doc.slice(0, i), ...made, ...doc.slice(j + 1)];
          return { ok: true, changed: true };
        }
        case "setParagraphStyle": {
          const i = doc.findIndex((p) => p.blockId === sel.block);
          const j = doc.findIndex((p) => p.blockId === sel.endBlock);
          for (let k = i; k <= j; k++) doc[k] = { ...doc[k]!, styleId: String(c.styleId) };
          return { ok: true, changed: true };
        }
        case "insertBookmark":
          if (!groupOpen) history.push(snapshot());
          if (String(c.name).startsWith("_") && c.hidden !== true) return { ok: false, code: "invalidArgs", reason: "a bookmark name starts with a letter" };
          bookmarks.push({ name: String(c.name), hidden: c.hidden === true, block: sel.block, start: sel.start, length: sel.end - sel.start });
          return { ok: true, changed: true };
        case "undo": {
          const back = history.pop();
          if (!back) return { ok: false, code: "unsupported", reason: "nothing to undo" };
          doc = back.doc;
          bookmarks.length = back.marks;
          return { ok: true, changed: true };
        }
      }
      return { ok: false, code: "unsupported", reason: "unknown" };
    },
    findMatches(query) {
      const out: { blockId: string; start: number; length: number }[] = [];
      for (const p of doc) {
        let at = p.text.indexOf(query);
        while (at >= 0) {
          out.push({ blockId: p.blockId, start: at, length: query.length });
          at = p.text.indexOf(query, at + query.length);
        }
      }
      return out;
    },
    selectMatch(m) {
      sel = { block: m.blockId, start: m.start, endBlock: m.blockId, end: m.start + m.length };
      return { ok: true, changed: false };
    },
    query(q) {
      return q.type === "paragraphs" ? doc.map((p) => ({ ...p })) : bookmarks.map((b) => ({ name: b.name }));
    },
    snapshot: () => ({ selection: { from: { paraId: doc.find((p) => p.blockId === sel.block)?.paraId } } }),
    getOutline: () => outline,
    beginHistoryGroup() {
      groupOpen = { start: snapshot() };
      history.push(groupOpen.start);
      return { end: () => (groupOpen = null) };
    },
  };
  const caretAt = (blockId: string, offset: number) =>
    engine.exec({ type: "setSelection", range: { anchor: { paragraphId: blockId, offset }, head: { paragraphId: blockId, offset } } });
  return { engine, log, bookmarks, text: () => doc.map((p) => p.text), styles: () => doc.map((p) => p.styleId ?? "-"), caretAt };
}

const DOC: P[] = [
  { paraId: "A1", blockId: "#0", text: "Introduction", styleId: "Heading1" },
  { paraId: "A2", blockId: "#1", text: "Answer every requirement.", styleId: "Normal" },
  { paraId: "A3", blockId: "#2", text: "Hosting", styleId: "Heading2" },
  { paraId: "A4", blockId: "#3", text: "The service is hosted here.", styleId: "ListParagraph" },
  { paraId: "A5", blockId: "#4", text: "Backups are kept.", styleId: "ListParagraph" },
  { paraId: "A6", blockId: "#5", text: "Access", styleId: "Heading2" },
];
const OUTLINE = [
  { text: "Introduction", level: 0, blockId: "#0" },
  { text: "Hosting", level: 1, blockId: "#2" },
  { text: "Access", level: 1, blockId: "#5" },
];
const PLAN: AnswerInsertView = {
  text: "Claim alpha stands. Claim beta stands.\nClaim alpha again.",
  anchors: [
    { name: "_cc_4", text: "Claim alpha stands." },
    { name: "_cc_5", text: "Claim beta stands." },
    { name: "_cc_6", text: "Claim alpha again." },
  ],
  leftOut: [],
  bodyStyle: "Normal",
};

describe("an answer put in at the cursor, each claim in its anchor (S166)", () => {
  it("pastes the answer at the cursor in the paragraph's style and bookmarks each claim hidden, all in one group", () => {
    const f = fakeEditor(DOC, OUTLINE);
    f.caretAt("#1", "Answer every requirement.".length);
    const out = insertAnswer(f.engine, PLAN, "cursor", true);
    expect(out).toEqual({ ok: true, anchored: 3 });
    expect(f.text()).toEqual([
      "Introduction",
      "Answer every requirement.Claim alpha stands. Claim beta stands.",
      "Claim alpha again.",
      "Hosting",
      "The service is hosted here.",
      "Backups are kept.",
      "Access",
    ]);
    expect(f.styles().slice(1, 3)).toEqual(["Normal", "Normal"]);
    expect(f.bookmarks.map((b) => [b.name, b.hidden, b.block, b.start])).toEqual([
      ["_cc_4", true, "#1", 25],
      ["_cc_5", true, "#1", 45],
      ["_cc_6", true, "#new:1", 0],
    ]);
    expect(f.log.filter((l) => l.type === "paste" || l.type === "insertBookmark").every((l) => l.grouped)).toBe(true);
    // One Undo takes the answer and its anchors out.
    f.engine.exec({ type: "undo" });
    expect(f.text()).toEqual(DOC.map((p) => p.text));
    expect(f.bookmarks).toEqual([]);
  });

  it("says Click in the document first when the person has not placed the cursor, and puts nothing in", () => {
    const f = fakeEditor(DOC, OUTLINE);
    expect(insertAnswer(f.engine, PLAN, "cursor", false)).toEqual({ ok: false, words: "Click in the document first." });
    expect(f.log).toEqual([]);
  });

  it("in a heading, starts the answer on its own paragraph in the body style", () => {
    const f = fakeEditor(DOC, OUTLINE);
    f.caretAt("#2", "Hosting".length);
    expect(insertAnswer(f.engine, PLAN, "cursor", true).ok).toBe(true);
    expect(f.text().slice(2, 5)).toEqual(["Hosting", "Claim alpha stands. Claim beta stands.", "Claim alpha again."]);
    expect(f.styles().slice(2, 5)).toEqual(["Heading2", "Normal", "Normal"]);
    expect(f.log.find((l) => l.type === "setParagraphStyle")).toMatchObject({ styleId: "Normal", grouped: true });
  });

  it("replaces the body of the section the cursor is in, down to the next heading of its level", () => {
    const f = fakeEditor(DOC, OUTLINE);
    f.caretAt("#4", 3);
    expect(sectionAt(f.engine)).toMatchObject({ heading: "Hosting", headingBlock: "#2" });
    expect(sectionAt(f.engine)?.body.map((p) => p.text)).toEqual(["The service is hosted here.", "Backups are kept."]);
    expect(insertAnswer(f.engine, PLAN, "section", true).ok).toBe(true);
    expect(f.text()).toEqual([
      "Introduction",
      "Answer every requirement.",
      "Hosting",
      "Claim alpha stands. Claim beta stands.",
      "Claim alpha again.",
      "Access",
    ]);
    expect(f.styles().slice(3, 5)).toEqual(["ListParagraph", "ListParagraph"]);
  });

  it("asks for the cursor under a heading when Replace has no section", () => {
    const f = fakeEditor([{ paraId: "B1", blockId: "#0", text: "No headings here." }], []);
    expect(sectionAt(f.engine)).toBeNull();
    expect(insertAnswer(f.engine, PLAN, "section", true)).toEqual({ ok: false, words: "Put the cursor in a section under a heading first." });
  });

  it("puts nothing in half: a claim it cannot find is undone with the rest, and said", () => {
    const f = fakeEditor(DOC, OUTLINE);
    f.caretAt("#1", 0);
    const broken = { ...PLAN, anchors: [...PLAN.anchors, { name: "_cc_7", text: "Never written." }] };
    expect(insertAnswer(f.engine, broken, "cursor", true)).toEqual({ ok: false, words: "A claim could not be anchored, so nothing was put in." });
    expect(f.text()).toEqual(DOC.map((p) => p.text));
    expect(f.bookmarks).toEqual([]);
  });

  it("puts in nothing when no claim is backed", () => {
    const f = fakeEditor(DOC, OUTLINE);
    expect(insertAnswer(f.engine, { ...PLAN, text: "", anchors: [] }, "cursor", true).ok).toBe(false);
    expect(f.log).toEqual([]);
  });
});
