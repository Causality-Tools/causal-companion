// Spike S173: how eigenpal's open core takes an answer at the cursor with each claim in its anchor, in the
// spike window (the app's Tauri, WebKit view and CSP). Not the app: each probe mounts the editor afresh on an
// invented sample, runs one candidate way through the public `Editor` contract, and notes what the engine
// answered to the core's report; some probes save, and the core compares the save with the original.
// Run it with `CC_SPIKE_PAGE=caret.html node scripts/editor-spike.mjs <out> <structured.docx> <drafted-answer.docx>`.
import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { DocxEditor, useFonts, type DocxEditorRef } from "@docx-editor.dev/react";
import { packagedFonts } from "@docx-editor.dev/fonts";
import type { Editor } from "@docx-editor.dev/core";
import "@docx-editor.dev/core/styles/editor.css";
import "@docx-editor.dev/react/styles.css";

import { note } from "./probe";
import { insertAnswer, sectionAt, bookmarkNames, type InsertEngine } from "../src/views/insertAnswer";
import { ClaimsMargin } from "../src/views/ClaimsMargin";

async function ipcFetch(input: RequestInfo | URL): Promise<Response> {
  const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  const file = decodeURIComponent(url.split("/").pop() ?? "");
  try {
    const bytes = await invoke<ArrayBuffer>("spike_font", { file });
    return new Response(bytes, { status: 200, headers: { "content-type": "font/ttf" } });
  } catch {
    return new Response(null, { status: 404 });
  }
}

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
// The probes speak the engine's command and query shapes as data; the contract's unions are checked by the
// engine at run time, which is what the spike records.
type Any = any; // eslint-disable-line @typescript-eslint/no-explicit-any

/** What one probe records: each step's name and what the engine answered, or what it threw. */
class Log {
  steps: { step: string; result: unknown }[] = [];
  changes: { revision: number; source?: string; created?: readonly string[]; dirty?: readonly string[] }[] = [];
  selectionChanges = 0;
  private stops: (() => void)[] = [];
  constructor(readonly ed: Editor) {
    const e = ed as Any;
    this.stops.push(e.on("change", (c: Any) => this.changes.push({ revision: c.revision, source: c.source, created: c.created, dirty: c.dirty })));
    this.stops.push(e.on("selectionChange", () => (this.selectionChanges += 1)));
  }
  stop() {
    this.stops.forEach((f) => f());
  }
  revision(): number {
    return (this.ed as Any).getDocumentHandle().revision;
  }
  run(step: string, fn: () => unknown): Any {
    try {
      const result = fn();
      this.steps.push({ step, result: plain(result) });
      return result;
    } catch (e) {
      this.steps.push({ step, result: { threw: String((e as Error)?.message ?? e) } });
      return undefined;
    }
  }
  exec(step: string, command: Any, options?: Any): Any {
    return this.run(step, () => (this.ed as Any).exec(command, options));
  }
  paragraphs(): { paraId?: string; text: string; styleId?: string }[] {
    return [...((this.ed as Any).query({ type: "paragraphs" }) ?? [])];
  }
  state(step: string) {
    const ed = this.ed as Any;
    this.run(step, () => ({
      paragraphs: this.paragraphs().map((p) => `${p.styleId ?? "-"} | ${p.paraId ?? ""} | ${p.text}`),
      bookmarks: (ed.query({ type: "bookmarks" }) ?? []).map((b: Any) => `${b.name}${b.hidden ? " (hidden)" : ""}${b.empty ? " (point)" : ""}`),
      selection: ed.snapshot().selection,
      collapsed: ed.snapshot().selectionCollapsed,
    }));
  }
  /** The match of `text` in the body: the first, or the one in a paragraph in `among`. */
  match(text: string, among?: Set<string>): Any {
    const all = ((this.ed as Any).findMatches(text, { matchCase: true }) ?? []) as Any[];
    return among ? all.find((m) => among.has(m.blockId)) : all[0];
  }
  paraOf(prefix: string) {
    return this.paragraphs().find((p) => p.text.startsWith(prefix));
  }
  /** A caret at a character of the paragraph that holds `text`, by the semantic form setSelection takes. */
  caretAt(step: string, text: string, at: "start" | "end") {
    const m = this.match(text);
    if (!m) return this.run(step, () => ({ none: `no match for ${text}` }));
    const offset = at === "start" ? m.start : m.start + m.length;
    const pos = { paragraphId: m.blockId, offset };
    return this.exec(step, { type: "setSelection", range: { anchor: pos, head: pos } });
  }
}

function plain(v: unknown): unknown {
  try {
    return JSON.parse(JSON.stringify(v ?? null, (_k, x) => (typeof x === "symbol" ? String(x) : typeof x === "function" ? "fn" : x)));
  } catch {
    return String(v);
  }
}

/** Takes focus from the editor as a click in the Companion pane does. */
function focusAway() {
  const b = document.getElementById("away") as HTMLButtonElement;
  b.focus();
  return { active: document.activeElement?.id ?? document.activeElement?.tagName };
}

const ANSWER = "\nFirst inserted paragraph, with claim alpha in it.\nSecond inserted paragraph, where claim beta stands, and claim gamma.";
const CLAIMS = ["claim alpha", "claim beta", "claim gamma"];
const NORMAL = "Answer every requirement in order.";

/** Bookmarks each claim among the paragraphs that were not there before, as `cc_<n>`. */
function anchorClaims(log: Log, before: Set<string>, opts?: Any) {
  const fresh = new Set(
    log
      .paragraphs()
      .map((p) => p.paraId)
      .filter((id): id is string => !!id && !before.has(id)),
  );
  // The matches' ids are the editor's block ids; the paragraphs query's are w14:paraIds. Where they differ,
  // the match is taken in any paragraph whose text is new.
  CLAIMS.forEach((c, i) => {
    const m = log.match(c, fresh) ?? log.match(c);
    log.run(`match ${c}`, () => m);
    if (!m) return;
    log.run(`selectMatch ${c}`, () => (log.ed as Any).selectMatch(m));
    log.exec(`insertBookmark cc_${i + 1}`, { type: "insertBookmark", name: `cc_${i + 1}` }, opts);
  });
}

function undoUntilBack(log: Log, before: string) {
  for (let i = 1; i <= 6; i++) {
    log.exec(`undo ${i}`, { type: "undo" });
    log.state(`after undo ${i}`);
    const now = log.paragraphs().map((p) => p.text).join("\n");
    const marks = ((log.ed as Any).query({ type: "bookmarks" }) ?? []).filter((b: Any) => !b.hidden).length;
    if (now === before && marks === 0) {
      log.run("undos to take it all out", () => i);
      return;
    }
  }
  log.run("undos to take it all out", () => "more than 6");
}

type Probe = { name: string; file: number; save?: boolean; run: (log: Log) => Promise<void> };

const ALL: Probe[] = [
  {
    name: "addressing",
    file: 0,
    run: async (log) => {
      const ed = log.ed as Any;
      log.state("at load");
      log.run("focus inside the editor at load", () => !!document.activeElement?.closest(".docx-editor, [class*='docx']"));
      log.run("outline", () => ed.getOutline());
      const m = log.match("Backups are kept");
      log.run("findMatches Backups are kept", () => m);
      const p = log.paraOf("Backups are kept");
      log.run("blockId is the paraId", () => ({ blockId: m?.blockId, paraId: p?.paraId, same: m?.blockId === p?.paraId }));
      log.exec("setSelection anchor paraId+search", { type: "setSelection", anchor: { paraId: p?.paraId, search: "30 days" } });
      log.run("selectedText", () => ed.query({ type: "selectedText" }));
      log.state("after anchor caret");
      log.caretAt("setSelection semantic caret at end of Backups", "Backups are kept for 30 days.", "end");
      log.state("after semantic caret");
      log.run("can insertText with no target", () => ed.can({ type: "insertText", text: "x" }));
      log.run("focus away", focusAway);
      log.state("selection after focus away");
      log.exec("insertText at the caret, no target", { type: "insertText", text: " [at the caret]" });
      log.state("after insertText");
      log.run("retainSelection", () => {
        const pin = ed.retainSelection();
        if (pin) ed.releaseSelection(pin);
        return { pin: pin ? "a pin" : null };
      });
      // A person's click: pointer events on the painted text of a sentence.
      log.run("highlight Logs are kept", () => ed.setHighlights("probe", [log.match("Logs are kept")], { className: "cc-probe" }));
      await wait(400);
      const mark = document.querySelector(".cc-probe") as HTMLElement | null;
      const r = mark?.getBoundingClientRect();
      log.run("painted mark", () => (r ? { x: r.x, y: r.y, w: r.width, h: r.height, tag: mark?.tagName, cls: mark?.className } : null));
      if (r) {
        const x = r.right - 2;
        const y = r.top + r.height / 2;
        const target = document.elementFromPoint(x, y) as HTMLElement | null;
        log.run("element under the point", () => target?.className ?? target?.tagName ?? null);
        for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup", "click"]) {
          const E = type.startsWith("pointer") ? PointerEvent : MouseEvent;
          target?.dispatchEvent(new E(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, buttons: type.endsWith("down") ? 1 : 0, pointerId: 1, isPrimary: true } as Any));
        }
        await wait(200);
        log.state("after a click at the end of Logs are kept");
      }
      log.run("clear", () => ed.clearHighlights());
    },
  },
  {
    name: "paste",
    file: 0,
    run: async (log) => {
      const before = log.paragraphs().map((p) => p.text).join("\n");
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      log.run("focus away", focusAway);
      log.exec("paste the answer", { type: "paste", text: ANSWER });
      await wait(200);
      log.state("after paste");
      undoUntilBack(log, before);
    },
  },
  {
    name: "pasteWithoutFormatting",
    file: 0,
    run: async (log) => {
      const before = log.paragraphs().map((p) => p.text).join("\n");
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      log.exec("pasteWithoutFormatting the answer", { type: "pasteWithoutFormatting", text: ANSWER });
      await wait(200);
      log.state("after pasteWithoutFormatting");
      undoUntilBack(log, before);
    },
  },
  {
    name: "insertText-newlines",
    file: 0,
    run: async (log) => {
      const before = log.paragraphs().map((p) => p.text).join("\n");
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      log.exec("insertText with newlines", { type: "insertText", text: ANSWER });
      await wait(200);
      log.state("after insertText");
      undoUntilBack(log, before);
    },
  },
  {
    name: "insertText-split",
    file: 0,
    run: async (log) => {
      const before = log.paragraphs().map((p) => p.text).join("\n");
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      for (const [i, line] of ANSWER.split("\n").entries()) {
        if (i > 0) log.exec(`splitParagraph ${i}`, { type: "splitParagraph" });
        if (line) log.exec(`insertText ${i}`, { type: "insertText", text: line });
      }
      await wait(200);
      log.state("after insertText and splitParagraph");
      undoUntilBack(log, before);
    },
  },
  {
    name: "styles",
    file: 0,
    run: async (log) => {
      log.caretAt("caret mid-sentence in a list item", "Restores are tested monthly.", "end");
      log.exec("paste two lines in a list item", { type: "paste", text: "\nList line one.\nList line two." });
      log.caretAt("caret at end of a heading", "Hosting", "end");
      log.exec("paste two lines after a heading", { type: "paste", text: "\nAfter heading one.\nAfter heading two." });
      log.caretAt("caret mid-sentence in Normal", "every requirement", "end");
      log.exec("paste one line mid-sentence", { type: "paste", text: " (mid-sentence insert)" });
      await wait(200);
      log.state("styles after pastes");
    },
  },
  {
    name: "anchors",
    file: 0,
    run: async (log) => {
      const before = log.paragraphs().map((p) => p.text).join("\n");
      const ids = new Set(log.paragraphs().map((p) => p.paraId).filter((x): x is string => !!x));
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      log.run("focus away", focusAway);
      log.exec("paste the answer", { type: "paste", text: ANSWER });
      anchorClaims(log, ids);
      log.exec("insertBookmark _cc_9 (underscore)", { type: "insertBookmark", name: "_cc_9" });
      log.exec("insertBookmark cc-9 (hyphen)", { type: "insertBookmark", name: "cc-9" });
      log.exec("insertBookmark Claim_A1b2C3d4E5f6", { type: "insertBookmark", name: "Claim_A1b2C3d4E5f6" });
      log.exec("deleteBookmark Claim_A1b2C3d4E5f6", { type: "deleteBookmark", name: "Claim_A1b2C3d4E5f6" });
      await wait(200);
      log.state("after anchoring");
      undoUntilBack(log, before);
    },
  },
  {
    name: "history-group",
    file: 0,
    run: async (log) => {
      const ed = log.ed as Any;
      const before = log.paragraphs().map((p) => p.text).join("\n");
      const ids = new Set(log.paragraphs().map((p) => p.paraId).filter((x): x is string => !!x));
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      const g = log.run("beginHistoryGroup", () => ed.beginHistoryGroup());
      const r = log.exec("paste with the group", { type: "paste", text: ANSWER }, { historyGroup: g });
      if (!r?.ok) log.exec("paste without the group", { type: "paste", text: ANSWER });
      anchorClaims(log, ids, { historyGroup: g });
      log.run("group outcome", () => ({ state: g?.state, last: g?.lastOutcome }));
      log.run("end the group", () => g?.end());
      log.state("after the grouped insertion");
      undoUntilBack(log, before);
    },
  },
  {
    name: "html-bookmarks",
    file: 0,
    run: async (log) => {
      const before = log.paragraphs().map((p) => p.text).join("\n");
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      const html =
        '<p>First inserted paragraph, with <a name="cc_1">claim alpha</a> in it.</p>' +
        '<p>Second, where <a id="cc_2">claim beta</a> stands, and <span style="mso-bookmark:cc_3">claim gamma</span>.</p>';
      log.exec("paste html with bookmarks", { type: "paste", text: ANSWER, html });
      await wait(200);
      log.state("after the html paste");
      undoUntilBack(log, before);
    },
  },
  {
    name: "margin",
    file: 1,
    run: async (log) => {
      const ed = log.ed as Any;
      log.state("at load");
      log.exec("goToBookmark _cc_1", { type: "goToBookmark", name: "_cc_1" });
      const text = log.run("selectedText", () => ed.query({ type: "selectedText" })) as string | undefined;
      log.run("selection placement", () => ed.getSelectionPlacement());
      log.run("bookmarks at the selection", () => (ed.query({ type: "bookmarks" }) ?? []).filter((b: Any) => b.atSelection).map((b: Any) => b.name));
      log.run("page geometry", () => ed.getPageGeometry());
      log.run("render scale and zoom", () => ({ scale: ed.getRenderScale(), zoom: ed.getZoom() }));
      const ranges = [1, 2, 3].map((n) => {
        ed.exec({ type: "goToBookmark", name: `_cc_${n}` });
        const t = ed.query({ type: "selectedText" }) as string;
        const placement = ed.getSelectionPlacement();
        const m = (ed.findMatches(t, { matchCase: true }) ?? [])[0];
        return { n, t, placement, m };
      });
      log.run("claims by their bookmarks", () => ranges.map(({ n, t, placement, m }) => ({ n, text: t, placement, match: m && { blockId: m.blockId, start: m.start, length: m.length, paragraphIndex: m.paragraphIndex } })));
      log.run(
        "setHighlights claims",
        () => ed.setHighlights("claims", ranges.filter((r) => r.m).map((r) => r.m), { className: "cc-claim", color: "rgba(80,140,255,0.18)" }),
      );
      await wait(500);
      const marks = [...document.querySelectorAll(".cc-claim")].map((e) => e.getBoundingClientRect());
      log.run("painted claim marks", () => ({ count: marks.length, first: marks.slice(0, 4).map((r) => ({ x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height) })) }));
      const r = marks[0];
      if (r) log.run("getHighlightsAt the first mark", () => ed.getHighlightsAt(r.x + r.width / 2, r.y + r.height / 2).map((h: Any) => ({ name: h.name, index: h.index, start: h.start, length: h.length, rect: h.rect })));
      const page = document.querySelector(".docx-page")?.getBoundingClientRect();
      log.run("first page rect", () => page && { x: page.x, y: page.y, w: page.width, h: page.height });
      void text;
    },
  },
  {
    name: "replace-section",
    file: 0,
    save: true,
    run: async (log) => {
      const ed = log.ed as Any;
      const outline = ed.getOutline() as { text: string; level: number; blockId: string }[];
      log.run("outline", () => outline);
      const at = outline.findIndex((h) => h.text === "Hosting");
      const heading = outline[at];
      const next = outline.slice(at + 1).find((h) => h.level <= heading.level);
      log.run("the section", () => ({ heading, next }));
      // The section's paragraphs are those after its heading and before the next heading of its level or above.
      const ps = log.paragraphs();
      const hi = ps.findIndex((p) => p.text === heading.text);
      const ni = next ? ps.findIndex((p, i) => i > hi && p.text === next.text) : ps.length;
      const body = ps.slice(hi + 1, ni);
      log.run("its paragraphs", () => body.map((p) => p.text));
      const first = log.match(body[0].text);
      const last = log.match(body[body.length - 1].text);
      log.exec("setSelection the section's body (semantic)", {
        type: "setSelection",
        range: { anchor: { paragraphId: first.blockId, offset: 0 }, head: { paragraphId: last.blockId, offset: last.start + last.length } },
      });
      log.run("selectedText", () => ed.query({ type: "selectedText" }));
      log.exec("setSelection the section's body (paraId anchors)", {
        type: "setSelection",
        range: { from: { paraId: body[0].paraId }, to: { paraId: body[body.length - 1].paraId, search: body[body.length - 1].text } },
      });
      log.run("selectedText by paraId anchors", () => ed.query({ type: "selectedText" }));
      log.exec("setSelection the section's body (semantic) again", {
        type: "setSelection",
        range: { anchor: { paragraphId: first.blockId, offset: 0 }, head: { paragraphId: last.blockId, offset: last.start + last.length } },
      });
      const before = log.paragraphs().map((p) => p.text).join("\n");
      log.exec("paste over the section", { type: "paste", text: "Replacement one, with claim alpha.\nReplacement two, where claim beta stands, and claim gamma." });
      const ids = new Set(ps.map((p) => p.paraId).filter((x): x is string => !!x));
      anchorClaims(log, ids);
      await wait(200);
      log.state("after replacing the section");
      log.run("undo, then redo", () => {
        const u = ed.exec({ type: "undo" });
        const back = log.paragraphs().map((p) => p.text).join("\n") === before;
        const rd = ed.exec({ type: "redo" });
        return { undo: u, backToBeforeAfterOneUndo: back, redo: rd };
      });
      log.state("after redo");
      void before;
    },
  },
  {
    name: "flow",
    file: 0,
    save: true,
    run: async (log) => {
      const ids = new Set(log.paragraphs().map((p) => p.paraId).filter((x): x is string => !!x));
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      log.run("focus away", focusAway);
      log.exec("paste the answer", { type: "paste", text: ANSWER });
      anchorClaims(log, ids);
      log.exec("caret back where it was", { type: "setSelection", range: { anchor: { paragraphId: log.match("claim gamma").blockId, offset: 0 }, head: { paragraphId: log.match("claim gamma").blockId, offset: 0 } } });
      await wait(200);
      log.state("after the insertion");
    },
  },
  {
    name: "undo-as-one",
    file: 0,
    run: async (log) => {
      const ed = log.ed as Any;
      const before = log.paragraphs().map((p) => p.text).join("\n");
      log.run("toolbar undo controls", () =>
        [...document.querySelectorAll("button,[role=button]")]
          .map((b) => (b as HTMLElement).getAttribute("aria-label") ?? (b as HTMLElement).title ?? (b as HTMLElement).textContent)
          .filter((t) => t && /undo|redo/i.test(t)),
      );
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      const r0 = log.revision();
      const c0 = log.changes.length;
      log.exec("paste the answer", { type: "paste", text: ANSWER });
      log.run("the paste's change", () => log.changes.slice(c0));
      const created = new Set(log.changes.slice(c0).flatMap((c) => c.created ?? []));
      CLAIMS.forEach((c, i) => {
        const m = log.match(c, created);
        log.run(`match ${c} among created`, () => m && { blockId: m.blockId, start: m.start });
        if (m) {
          ed.selectMatch(m);
          ed.exec({ type: "insertBookmark", name: `cc_${i + 1}` });
        }
      });
      const steps = 1 + CLAIMS.length;
      const done = log.revision();
      log.run("revisions", () => ({ before: r0, after: done, changes: log.changes.length - c0 }));
      // The app's gesture: Cmd+Z right after the insertion, with nothing changed since, undoes all its steps.
      const shell = document.querySelector(".probe-editor") as HTMLElement;
      let caught = 0;
      const onKey = (e: KeyboardEvent) => {
        if ((e.metaKey || e.ctrlKey) && !e.shiftKey && e.key.toLowerCase() === "z" && log.revision() === done) {
          e.preventDefault();
          e.stopPropagation();
          caught += 1;
          for (let i = 0; i < steps; i++) ed.exec({ type: "undo" });
        }
      };
      shell.addEventListener("keydown", onKey, true);
      log.run("focus the editor", () => ed.focus());
      const target = document.activeElement as HTMLElement;
      log.run("focused element", () => ({ tag: target?.tagName, cls: target?.className, inShell: shell.contains(target) }));
      target.dispatchEvent(new KeyboardEvent("keydown", { key: "z", code: "KeyZ", metaKey: true, bubbles: true, cancelable: true }));
      await wait(200);
      log.run("Cmd+Z caught by the app", () => caught);
      log.state("after one Cmd+Z");
      log.run("back as before", () => log.paragraphs().map((p) => p.text).join("\n") === before && (ed.query({ type: "bookmarks" }) ?? []).length === 0);
      shell.removeEventListener("keydown", onKey, true);
      // Without the app's gesture: does the editor take a dispatched Cmd+Z itself?
      log.exec("paste again", { type: "paste", text: ANSWER });
      const r1 = log.revision();
      (document.activeElement as HTMLElement).dispatchEvent(new KeyboardEvent("keydown", { key: "z", code: "KeyZ", metaKey: true, bubbles: true, cancelable: true }));
      await wait(200);
      log.run("the editor's own Cmd+Z", () => ({ revisionBefore: r1, revisionAfter: log.revision(), back: log.paragraphs().map((p) => p.text).join("\n") === before }));
    },
  },
  {
    name: "heading-next-style",
    file: 0,
    run: async (log) => {
      const ed = log.ed as Any;
      log.run("document styles", () => ed.getDocumentStyles().map((s: Any) => `${s.styleId}:${s.type}`));
      log.caretAt("caret at end of a heading", "Hosting", "end");
      const c0 = log.changes.length;
      log.exec("paste after the heading", { type: "paste", text: "\nAfter heading one.\nAfter heading two." });
      const created = log.changes.slice(c0).flatMap((c) => c.created ?? []);
      log.run("created", () => created);
      const one = log.match("After heading one.");
      const two = log.match("After heading two.");
      log.exec("select the new paragraphs", { type: "setSelection", range: { anchor: { paragraphId: one.blockId, offset: 0 }, head: { paragraphId: two.blockId, offset: two.length } } });
      log.exec("setParagraphStyle Normal, no target", { type: "setParagraphStyle", styleId: "Normal" });
      log.state("after setParagraphStyle");
      const p = log.paraOf("After heading two.");
      log.exec("setParagraphStyle ListParagraph by paraId", { type: "setParagraphStyle", styleId: "ListParagraph", target: { paraId: p?.paraId } });
      log.state("after the targeted setParagraphStyle");
    },
  },
  {
    name: "long-claims-live",
    file: 1,
    run: async (log) => {
      const ed = log.ed as Any;
      log.run("selection changes at load", () => log.selectionChanges);
      const claims = [1, 2, 3, 4, 5, 6, 7].map((n) => {
        ed.exec({ type: "goToBookmark", name: `_cc_${n}` });
        const text = ed.query({ type: "selectedText" }) as string;
        return { n, text, placement: ed.getSelectionPlacement() };
      });
      log.exec("caret back at the start", { type: "setSelection", anchor: { paraId: log.paragraphs()[0].paraId } });
      const ranges = claims.map((c) => {
        const whole = (ed.findMatches(c.text, { matchCase: true }) ?? [])[0];
        const prefix = (ed.findMatches(c.text.slice(0, 200), { matchCase: true }) ?? [])[0];
        return { n: c.n, len: c.text.length, whole: !!whole, prefix: prefix && { blockId: prefix.blockId, start: prefix.start, paragraphIndex: prefix.paragraphIndex }, range: prefix && { blockId: prefix.blockId, start: prefix.start, length: c.text.length, expectedText: c.text } };
      });
      log.run("claims found whole and by a 200-character prefix", () => ranges.map(({ range, ...r }) => r));
      const set = ranges.map((r) => r.range).filter(Boolean);
      log.run("setHighlights with expectedText", () => ed.setHighlights("claims", set, { className: "cc-claim" }));
      await wait(400);
      log.run("painted marks", () => document.querySelectorAll(".cc-claim").length);
      // The person edits inside claim 2: its range stops painting, the live sign it no longer stands as written.
      const inside = log.match("explicitly confirmed");
      log.exec("caret inside claim 2", { type: "setSelection", range: { anchor: { paragraphId: inside.blockId, offset: inside.start }, head: { paragraphId: inside.blockId, offset: inside.start } } });
      log.exec("type inside claim 2", { type: "insertText", text: "also " });
      await wait(300);
      log.run("setHighlights again", () => ed.setHighlights("claims", set, { className: "cc-claim" }));
      log.run("hit test each painted mark", () => {
        const seen = new Set<number>();
        for (const el of document.querySelectorAll(".cc-claim")) {
          const r = el.getBoundingClientRect();
          for (const h of ed.getHighlightsAt(r.x + r.width / 2, r.y + r.height / 2)) if (h.name === "claims") seen.add(h.index);
        }
        return [...seen].sort();
      });
      log.run("the bookmark of the edited claim", () => {
        const b = (ed.query({ type: "bookmarks" }) ?? []).find((x: Any) => x.name === "_cc_2");
        return b && { name: b.name, empty: b.empty };
      });
      log.run("selection changes in all", () => log.selectionChanges);
    },
  },
  {
    name: "mixed-anchors",
    file: 1,
    save: true,
    run: async (log) => {
      const ed = log.ed as Any;
      log.caretAt("caret at end of the last body paragraph", "the decision; he did not make it.", "end");
      const c0 = log.changes.length;
      log.exec("paste a new answer", { type: "paste", text: "\nA new paragraph with claim alpha, put in by the app." });
      const created = new Set(log.changes.slice(c0).flatMap((c) => c.created ?? []));
      const m = log.match("claim alpha", created);
      log.run("match among created", () => m && { blockId: m.blockId, start: m.start });
      ed.selectMatch(m);
      log.exec("insertBookmark cc_8, past the file's _cc_7", { type: "insertBookmark", name: "cc_8" });
      log.state("bookmarks before the save");
    },
  },
  {
    name: "redo-and-button",
    file: 0,
    run: async (log) => {
      const ed = log.ed as Any;
      const before = log.paragraphs().map((p) => p.text).join("\n");
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      const c0 = log.changes.length;
      log.exec("paste the answer", { type: "paste", text: ANSWER });
      const created = new Set(log.changes.slice(c0).flatMap((c) => c.created ?? []));
      CLAIMS.forEach((c, i) => {
        const m = log.match(c, created);
        ed.selectMatch(m);
        ed.exec({ type: "insertBookmark", name: `cc_${i + 1}` });
      });
      const after = log.paragraphs().map((p) => p.text).join("\n");
      const steps = 1 + CLAIMS.length;
      // Undo and redo raise the revision too, so the app takes it again after each of its own gestures.
      let inserted = log.revision();
      let undone = -1;
      const shell = document.querySelector(".probe-editor") as HTMLElement;
      const undoAll = () => {
        for (let i = 0; i < steps; i++) ed.exec({ type: "undo" });
        undone = log.revision();
      };
      const redoAll = () => {
        for (let i = 0; i < steps; i++) ed.exec({ type: "redo" });
        inserted = log.revision();
      };
      const isUndo = (e: KeyboardEvent) => (e.metaKey || e.ctrlKey) && !e.shiftKey && e.key.toLowerCase() === "z";
      const isRedo = (e: KeyboardEvent) => (e.metaKey || e.ctrlKey) && ((e.shiftKey && e.key.toLowerCase() === "z") || e.key.toLowerCase() === "y");
      const onKey = (e: KeyboardEvent) => {
        if (isUndo(e) && log.revision() === inserted) {
          e.preventDefault(); e.stopPropagation(); undoAll();
        } else if (isRedo(e) && log.revision() === undone) {
          e.preventDefault(); e.stopPropagation(); redoAll();
        }
      };
      // The editor's own Undo button, caught the same way before it acts.
      const onClick = (e: MouseEvent) => {
        const b = (e.target as HTMLElement).closest("button");
        const label = b?.getAttribute("aria-label") ?? b?.title ?? "";
        if (/^undo/i.test(label) && log.revision() === inserted) {
          e.preventDefault(); e.stopPropagation(); undoAll();
        }
      };
      shell.addEventListener("keydown", onKey, true);
      shell.addEventListener("click", onClick, true);
      ed.focus();
      const key = (k: string, shift = false) =>
        (document.activeElement as HTMLElement).dispatchEvent(new KeyboardEvent("keydown", { key: k, code: `Key${k.toUpperCase()}`, metaKey: true, shiftKey: shift, bubbles: true, cancelable: true }));
      key("z");
      await wait(150);
      log.run("one Cmd+Z: back as before", () => log.paragraphs().map((p) => p.text).join("\n") === before && (ed.query({ type: "bookmarks" }) ?? []).length === 0);
      key("z", true);
      await wait(150);
      log.run("one Cmd+Shift+Z: the answer and its anchors back", () => ({ text: log.paragraphs().map((p) => p.text).join("\n") === after, bookmarks: (ed.query({ type: "bookmarks" }) ?? []).map((b: Any) => b.name) }));
      log.run("revision after redo is the inserted one", () => ({ now: log.revision(), inserted }));
      const button = [...document.querySelectorAll("button")].find((b) => /^undo/i.test(b.getAttribute("aria-label") ?? b.title ?? ""));
      log.run("the toolbar's Undo button", () => button && { label: button.getAttribute("aria-label") ?? button.title, disabled: button.disabled });
      log.run("revision now", () => log.revision());
      button?.click();
      await wait(150);
      log.run("after clicking Undo once", () => ({ back: log.paragraphs().map((p) => p.text).join("\n") === before, bookmarks: (ed.query({ type: "bookmarks" }) ?? []).length, revision: log.revision() }));
      shell.removeEventListener("keydown", onKey, true);
      shell.removeEventListener("click", onClick, true);
    },
  },
  {
    // The core's candidate save step (cc_<n> renamed _cc_<n>), read back in the editor: each anchor hidden, around its claim.
    name: "reopen-renamed",
    file: 0,
    run: async (log) => {
      const ed = log.ed as Any;
      log.state("at load");
      for (const n of [1, 2, 3]) {
        log.exec(`goToBookmark _cc_${n}`, { type: "goToBookmark", name: `_cc_${n}` });
        log.run(`text of _cc_${n}`, () => ed.query({ type: "selectedText" }));
      }
    },
  },
  {
    // S176, on our fork: the paste and the hidden anchors in one history group, one Undo and one Redo.
    name: "grouped-hidden",
    file: 0,
    run: async (log) => {
      const ed = log.ed as Any;
      const before = log.paragraphs().map((p) => p.text).join("\n");
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      log.run("focus away", focusAway);
      const g = ed.beginHistoryGroup();
      const c0 = log.changes.length;
      log.exec("paste with the group", { type: "paste", text: ANSWER }, { historyGroup: g });
      const created = new Set(log.changes.slice(c0).flatMap((c) => c.created ?? []));
      CLAIMS.forEach((c, i) => {
        const m = log.match(c, created);
        ed.selectMatch(m);
        log.exec(`insertBookmark _cc_${i + 1} hidden, with the group`, { type: "insertBookmark", name: `_cc_${i + 1}`, hidden: true }, { historyGroup: g });
      });
      g.end();
      const after = log.paragraphs().map((p) => p.text).join("\n");
      log.state("after the grouped insertion");
      log.exec("one undo", { type: "undo" });
      log.run("back as before, anchors gone", () => log.paragraphs().map((p) => p.text).join("\n") === before && (ed.query({ type: "bookmarks" }) ?? []).length === 0);
      log.exec("one redo", { type: "redo" });
      log.run("answer and anchors back", () => ({ text: log.paragraphs().map((p) => p.text).join("\n") === after, bookmarks: (ed.query({ type: "bookmarks" }) ?? []).map((b: Any) => `${b.name}${b.hidden ? " (hidden)" : ""}`) }));
    },
  },
  {
    name: "long-claims-whole",
    file: 1,
    run: async (log) => {
      const ed = log.ed as Any;
      const found = [1, 2, 3, 4, 5, 6, 7].map((n) => {
        ed.exec({ type: "goToBookmark", name: `_cc_${n}` });
        const text = ed.query({ type: "selectedText" }) as string;
        return { n, len: text.length, whole: (ed.findMatches(text, { matchCase: true }) ?? []).length };
      });
      log.run("each claim found by its whole text", () => found);
    },
  },
  {
    // S166: the window's own insertion code (views/insertAnswer.ts) on the real engine, in each of its ways.
    name: "app-insert",
    file: 0,
    run: async (log) => {
      const ed = log.ed as Any as InsertEngine;
      const plan = {
        text: "Claim alpha stands. Claim beta stands.\nClaim gamma again.",
        anchors: [
          { name: "_cc_1", text: "Claim alpha stands." },
          { name: "_cc_2", text: "Claim beta stands." },
          { name: "_cc_3", text: "Claim gamma again." },
        ],
        leftOut: [],
        bodyStyle: "Normal",
      };
      const before = log.paragraphs().map((p) => p.text).join("\n");
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      log.run("not placed", () => insertAnswer(ed, plan, "cursor", false));
      log.run("insert at the cursor", () => insertAnswer(ed, plan, "cursor", true));
      log.state("after insert at the cursor");
      log.run("bookmark names", () => bookmarkNames(ed));
      log.exec("one undo", { type: "undo" });
      log.run("back as before", () => log.paragraphs().map((p) => p.text).join("\n") === before && bookmarkNames(ed).length === 0);
      log.caretAt("caret at end of the heading Hosting", "Hosting", "end");
      log.run("insert in a heading", () => insertAnswer(ed, plan, "cursor", true));
      log.state("after insert in a heading");
      log.exec("one undo", { type: "undo" });
      log.caretAt("caret in Backups", "Backups are kept", "start");
      log.run("the section under the cursor", () => { const s = sectionAt(ed); return s && { heading: s.heading, body: s.body.map((p) => p.text) }; });
      log.run("replace the section", () => insertAnswer(ed, plan, "section", true));
      log.state("after replacing the section");
      log.exec("one undo", { type: "undo" });
      log.run("back as before", () => log.paragraphs().map((p) => p.text).join("\n") === before && bookmarkNames(ed).length === 0);
    },
  },
  {
    // S166: the margin component beside the real pages: each claim found, marked and placed by its painted text.
    name: "app-margin",
    file: 1,
    run: async (log) => {
      const ed = log.ed as Any;
      const claims = [1, 2, 3].map((n) => {
        ed.exec({ type: "goToBookmark", name: `_cc_${n}` });
        return { key: `_cc_${n}`, text: ed.query({ type: "selectedText" }) as string, state: "standing", sources: [] };
      });
      ed.exec({ type: "setSelection", anchor: { paraId: log.paragraphs()[0].paraId } });
      const host = document.createElement("div");
      host.style.cssText = "position:fixed;right:0;top:0;width:220px;height:100vh;overflow:hidden";
      document.body.append(host);
      const root = createRoot(host);
      const page = document.querySelector(".probe-editor") as HTMLElement;
      root.render(<ClaimsMargin engine={ed} claims={claims} tick={0} page={page} />);
      await wait(800);
      log.run("cards placed beside their text", () => [...host.querySelectorAll(".margin-claim")].map((e) => ({ top: Math.round(parseFloat((e as HTMLElement).style.top)), text: (e.textContent ?? "").slice(0, 40) })));
      log.run("cards not on screen", () => host.querySelectorAll(".margin-rest li").length);
      log.run("painted marks", () => document.querySelectorAll(".cc-claim").length);
      log.run("hits by hand", () => [...document.querySelectorAll(".cc-claim")].slice(0, 4).map((m) => { const r = m.getBoundingClientRect(); return { r: [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)], in: page.contains(m), hits: ed.getHighlightsAt(r.x + r.width / 2, r.y + r.height / 2).map((h: Any) => `${h.name}#${h.index}`) }; }));
      log.run("margin html", () => host.innerHTML.slice(0, 600));
      root.unmount();
      host.remove();
    },
  },
  {
    name: "ids",
    file: 0,
    run: async (log) => {
      const ed = log.ed as Any;
      log.run("paragraphs blockIds", () => log.paragraphs().slice(0, 9).map((p: Any) => `${p.paraId} ${p.blockId} ${p.text.slice(0, 16)}`));
      log.run("outline blockIds", () => ed.getOutline().map((h: Any) => `${h.blockId} ${h.text}`));
      log.run("match blockId", () => ed.findMatches("Backups are kept")[0]?.blockId);
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      log.exec("paste", { type: "paste", text: "X one.\nX two." });
      log.run("paragraphs after", () => log.paragraphs().slice(0, 6).map((p: Any) => `${p.paraId} ${p.blockId} ${p.text.slice(0, 40)}`));
      log.run("matches after", () => [ed.findMatches("X one.")[0]?.blockId, ed.findMatches("X two.")[0]?.blockId]);
      ed.setHighlights("cc-claims", [ed.findMatches("X two.")[0]], { className: "cc-claim" });
      await wait(500);
      const m = document.querySelector(".cc-claim") as HTMLElement | null;
      const r = m?.getBoundingClientRect();
      log.run("mark and hit", () => r && { r: [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)], hits: ed.getHighlightsAt(r.x + r.width / 2, r.y + r.height / 2) });
    },
  },
  {
    // S177: the person's own Cmd+V of formatted text, as a paste event carrying HTML, in the window's Trusted Types.
    name: "rich-paste",
    file: 0,
    run: async (log) => {
      const ed = log.ed as Any;
      log.caretAt("caret at end of the Normal paragraph", NORMAL, "end");
      ed.focus();
      const target = document.activeElement as HTMLElement;
      log.run("focused", () => ({ tag: target?.tagName, cls: target?.className }));
      const csp: string[] = [];
      const onCsp = (e: SecurityPolicyViolationEvent) => csp.push(`${e.effectiveDirective} ${e.blockedURI} ${e.sample.slice(0, 60)}`);
      document.addEventListener("securitypolicyviolation", onCsp);
      const dt = new DataTransfer();
      dt.setData("text/plain", " Pasted bold words.");
      dt.setData("text/html", "<p><b>Pasted bold words.</b></p>");
      const pasted = target.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
      await wait(400);
      document.removeEventListener("securitypolicyviolation", onCsp);
      log.run("dispatched", () => ({ notCancelled: pasted, hasData: dt.getData("text/html").length }));
      log.run("CSP refusals while pasting", () => csp);
      const m = ed.findMatches("Pasted bold words.")[0];
      log.run("pasted text found", () => m && { blockId: m.blockId, start: m.start });
      if (m) {
        ed.selectMatch(m);
        log.run("its formatting", () => ed.query({ type: "selectionFormatting" }));
      }
    },
  },
];

// The probes this run takes: CC_SPIKE_PAGE=caret.html runs every probe; caret.html?only=<name> runs one.
const only = new URLSearchParams(location.search).get("only");
const PROBES = only ? ALL.filter((p) => p.name === only) : ALL;

function Spike() {
  const ref = useRef<DocxEditorRef>(null);
  const fonts = useFonts(packagedFonts({ fetcher: ipcFetch as typeof fetch }));
  const [job, setJob] = useState<{ i: number; bytes: Uint8Array; name: string } | null>(null);
  const files = useRef<Map<number, { bytes: Uint8Array; name: string }>>(new Map());
  const done = useRef<Set<number>>(new Set());

  async function file(index: number) {
    let f = files.current.get(index);
    if (!f) {
      const name = (await invoke<string | null>("spike_name", { index })) ?? "?";
      const buf = await invoke<ArrayBuffer>("spike_file", { index });
      f = { bytes: new Uint8Array(buf), name };
      files.current.set(index, f);
    }
    return f;
  }

  async function start(i: number) {
    if (i >= PROBES.length) {
      setJob(null);
      await invoke("spike_done");
      return;
    }
    const f = await file(PROBES[i].file);
    setJob({ i, bytes: f.bytes.slice(), name: f.name });
  }

  async function ready(i: number) {
    if (done.current.has(i)) return;
    done.current.add(i);
    await wait(2000);
    const probe = PROBES[i];
    const ed = ref.current?.getEditor();
    if (!ed) {
      note("probe", { name: probe.name, failed: "no editor" });
      return start(i + 1);
    }
    const log = new Log(ed);
    try {
      await probe.run(log);
    } catch (e) {
      log.steps.push({ step: "probe threw", result: String((e as Error)?.stack ?? e) });
    }
    log.stop();
    note("probe", { name: probe.name, steps: log.steps });
    if (probe.save) {
      try {
        const bytes = await ref.current?.save();
        if (bytes)
          await invoke("spike_saved", new Uint8Array(bytes), {
            headers: { "x-index": String(probe.file), "x-round": probe.name, "x-detail": encodeURIComponent("{}") },
          });
      } catch (e) {
        note("save_failed", { probe: probe.name, why: String(e) });
      }
    }
    await start(i + 1);
  }

  useEffect(() => {
    void start(0);
  }, []);

  return (
    <div style={{ height: "100vh", display: "flex", flexDirection: "column" }}>
      <p style={{ margin: 4, font: "12px system-ui" }}>
        {job ? `Probe ${PROBES[job.i].name} on ${job.name}` : "Starting"} <button id="away">Insert at the cursor</button>
      </p>
      {job ? (
        <div className="probe-editor" style={{ flex: 1, minHeight: 0 }}>
          <DocxEditor key={job.i} ref={ref} document={job.bytes} mode="edit" author="You" fonts={fonts} onReady={() => void ready(job.i)} />
        </div>
      ) : null}
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<Spike />);
