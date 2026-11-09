// Putting an answer into the Working Document in our editor (S166, spike S173, ADR 0087): at the person's
// cursor, or over the body of the headed section the cursor is in. The core plans it (the text, each claim's
// hidden bookmark, the body style); this drives the editor's public commands in one history group, so one
// Undo takes the answer and its anchors out. Nothing is put in half: if a claim cannot be anchored, the
// group is undone and the person is told.
import type { AnswerInsertView } from "../bindings";

/** What a paragraph is, as the editor lists it (our fork adds `blockId`). */
type Para = { paraId?: string; text: string; styleId?: string; blockId?: string };
type Match = { blockId: string; start: number; length: number };
type Result = { ok: true; changed: boolean } | { ok: false; code: string; reason: string };
type Group = { end: () => void };

/** The editor's commands this uses, as `getEditor()` gives them. */
export type InsertEngine = {
  exec: (command: Record<string, unknown>, options?: { historyGroup?: Group }) => Result;
  findMatches: (query: string, options?: { matchCase?: boolean }) => readonly Match[];
  selectMatch: (match: Match) => Result;
  query: (q: { type: "paragraphs" } | { type: "bookmarks" }) => readonly unknown[];
  snapshot: () => { selection: { from: { paraId?: string } } | null };
  getOutline: () => readonly { text: string; level: number; blockId: string }[];
  beginHistoryGroup: () => Group;
};

/** The headed section the cursor is in: its heading, and the paragraphs of its body. */
export type Section = { heading: string; headingBlock: string; body: Para[] };

const paragraphs = (e: InsertEngine) => e.query({ type: "paragraphs" }) as readonly Para[];

/** The paragraph the cursor is in, by its place in the document. */
function cursorAt(e: InsertEngine, paras: readonly Para[]): number {
  const paraId = e.snapshot().selection?.from?.paraId;
  return paraId ? paras.findIndex((p) => p.paraId === paraId) : -1;
}

/**
 * The section under the cursor: the last heading at or before it, and the paragraphs after that heading up
 * to the next heading of its level or above. Null when the cursor is above the first heading.
 */
export function sectionAt(e: InsertEngine): Section | null {
  const paras = paragraphs(e);
  const at = cursorAt(e, paras);
  if (at < 0) return null;
  const place = new Map(paras.map((p, i) => [p.blockId, i]));
  const headings = e
    .getOutline()
    .map((h) => ({ ...h, i: place.get(h.blockId) ?? -1 }))
    .filter((h) => h.i >= 0)
    .sort((a, b) => a.i - b.i);
  const head = [...headings].reverse().find((h) => h.i <= at);
  if (!head) return null;
  const next = headings.find((h) => h.i > head.i && h.level <= head.level);
  return { heading: head.text, headingBlock: head.blockId, body: paras.slice(head.i + 1, next ? next.i : paras.length) };
}

/** The bookmarks the document has now, unsaved ones included, so the core numbers past them. */
export function bookmarkNames(e: InsertEngine): string[] {
  return (e.query({ type: "bookmarks" }) as readonly { name: string }[]).map((b) => b.name);
}

export type InsertOutcome = { ok: true; anchored: number } | { ok: false; words: string };

const caret = (paragraphId: string, offset: number) => ({
  type: "setSelection",
  range: { anchor: { paragraphId, offset }, head: { paragraphId, offset } },
});

/**
 * Puts the planned answer in. `placed` is whether the person has clicked or typed in the document since it
 * opened: before that the editor's caret is only where it starts, not a place the person chose.
 */
export function insertAnswer(
  e: InsertEngine,
  plan: AnswerInsertView,
  mode: "cursor" | "section",
  placed: boolean,
): InsertOutcome {
  if (plan.anchors.length === 0 || plan.text.trim() === "")
    return { ok: false, words: "Nothing in this answer is backed by its sources, so there is nothing to put in." };
  if (!placed) return { ok: false, words: "Click in the document first." };
  const paras = paragraphs(e);
  const outlined = new Set(e.getOutline().map((h) => h.blockId));
  let text = plan.text;
  let restyle = false;
  // The paragraph the paste begins in, which the answer's first line joins.
  let startBlock = paras[cursorAt(e, paras)]?.blockId;
  if (mode === "section") {
    const section = sectionAt(e);
    if (!section) return { ok: false, words: "Put the cursor in a section under a heading first." };
    const first = section.body[0];
    const last = section.body[section.body.length - 1];
    const selected =
      first?.blockId && last?.blockId
        ? e.exec({
            type: "setSelection",
            range: {
              anchor: { paragraphId: first.blockId, offset: 0 },
              head: { paragraphId: last.blockId, offset: last.text.length },
            },
          })
        : // A heading with nothing under it: the answer goes on after the heading, in the body style.
          e.exec(caret(section.headingBlock, paras.find((p) => p.blockId === section.headingBlock)?.text.length ?? 0));
    if (!selected.ok) return { ok: false, words: "The section could not be selected, so nothing was put in." };
    startBlock = first?.blockId ?? section.headingBlock;
    if (!first) {
      text = `\n${text}`;
      restyle = true;
    }
  } else {
    const at = paras[cursorAt(e, paras)];
    if (at?.blockId && outlined.has(at.blockId)) {
      // In a heading the answer starts on a paragraph of its own after it, in the body style.
      text = `\n${text}`;
      restyle = true;
    }
  }

  const before = new Set(paras.map((p) => p.blockId));
  const group = e.beginHistoryGroup();
  const inGroup = { historyGroup: group };
  const undo = (words: string): InsertOutcome => {
    group.end();
    e.exec({ type: "undo" });
    return { ok: false, words };
  };
  const pasted = e.exec({ type: "paste", text }, inGroup);
  if (!pasted.ok) {
    group.end();
    return { ok: false, words: `The answer could not be put in: ${pasted.reason}.` };
  }
  const after = paragraphs(e);
  const order = new Map(after.map((p, i) => [p.blockId, i]));
  // The paragraphs the answer is in: those the paste made, and the one it began in.
  const made = after.filter((p) => p.blockId && !before.has(p.blockId));
  const touched = new Set([...made.map((p) => p.blockId), startBlock]);
  if (restyle && plan.bodyStyle && made.length > 0) {
    const a = made[0]!;
    const z = made[made.length - 1]!;
    e.exec({ type: "setSelection", range: { anchor: { paragraphId: a.blockId, offset: 0 }, head: { paragraphId: z.blockId, offset: z.text.length } } });
    const styled = e.exec({ type: "setParagraphStyle", styleId: plan.bodyStyle }, inGroup);
    if (!styled.ok) return undo("The answer could not be given the document's body style, so nothing was put in.");
  }
  // Each claim in order: the first match of its words after the last one, among the answer's paragraphs.
  let from: [number, number] = [-1, -1];
  let last: Match | null = null;
  for (const anchor of plan.anchors) {
    const match = e
      .findMatches(anchor.text, { matchCase: true })
      .filter((m) => touched.has(m.blockId))
      .map((m) => ({ m, at: [order.get(m.blockId) ?? -1, m.start] as [number, number] }))
      .sort((x, y) => x.at[0] - y.at[0] || x.at[1] - y.at[1])
      .find(({ at }) => at[0] > from[0] || (at[0] === from[0] && at[1] >= from[1]));
    if (!match) return undo("A claim could not be anchored, so nothing was put in.");
    const selected = e.selectMatch(match.m);
    const marked = selected.ok ? e.exec({ type: "insertBookmark", name: anchor.name, hidden: true }, inGroup) : selected;
    if (!marked.ok) return undo("A claim could not be anchored, so nothing was put in.");
    from = [match.at[0], match.at[1] + match.m.length];
    last = match.m;
  }
  group.end();
  if (last) e.exec(caret(last.blockId, last.start + last.length));
  return { ok: true, anchored: plan.anchors.length };
}
