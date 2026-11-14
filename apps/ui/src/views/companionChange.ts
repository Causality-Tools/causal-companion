// What the open Word document says to a turn (S194), and the Companion's own changes to it as tracked changes
// under its name, each with a comment saying why (S195, S196, ADR 0103). The core writes the words; this drives
// the editor's public commands in one history group, so one Undo takes a change and its comment out, and a
// change that cannot be made leaves the document as it was.
import type { OpenFileView, WrittenView } from "../bindings";
import { sectionAt, type InsertEngine } from "./insertAnswer";

/** The name the Companion's tracked changes and comments are made under. */
export const AGENT = "Causal Companion";

type Para = { text: string; blockId?: string };
type Result = { ok: true; changed: boolean } | { ok: false; code: string; reason: string };
type Group = { end: () => void };
type Item = { key: string; author: string };

/** The editor's commands this uses, as `getEditor()` gives them. */
export type ChangeEngine = InsertEngine & {
  getReviewItems: () => readonly Item[];
  addComment: (text: string, author: string, options?: { historyGroup?: Group }) => Result;
  setEditingMode: (mode: "editing" | "suggesting" | "viewing") => Result;
  getEditingMode?: () => "editing" | "suggesting" | "viewing";
};

const paragraphs = (e: InsertEngine) => e.query({ type: "paragraphs" }) as readonly Para[];

/** The open file as a turn is told it (S194): name, outline, selection, the section at the cursor, the text. */
export function readOpenFile(e: InsertEngine, file: string): OpenFileView {
  let selection = "";
  try {
    const s = e.query({ type: "selectedText" } as never) as unknown;
    selection = typeof s === "string" ? s : "";
  } catch {
    selection = "";
  }
  const section = sectionAt(e);
  return {
    file,
    outline: e.getOutline().map((h) => h.text),
    selection,
    section: section?.heading ?? null,
    text: paragraphs(e)
      .map((p) => p.text)
      .join("\n"),
    sectionText: section ? [section.heading, ...section.body.map((p) => p.text)].join("\n") : "",
  };
}

export type ChangeOutcome = { ok: true; words: string } | { ok: false; words: string };

const MISSING = /\[missing: ([^\]]*)\]/g;

/** The paragraphs of what the core wrote, in order, each section's heading first when it has one. */
function linesOf(w: WrittenView, withHeadings: boolean): string[] {
  return w.sections.flatMap((s) => [...(withHeadings && s.heading.trim() ? [s.heading.trim()] : []), ...s.paragraphs.map((p) => p.trim())]).filter((l) => l !== "");
}

/**
 * Puts text in as tracked changes under the Companion's name: in suggesting mode, so the editor tracks the
 * paste, then each new change handed to the Companion, with a comment on its first words saying why and that
 * it is not source-checked, and each gap marked with a comment of its own (S196). Nothing is left half done.
 */
function putTracked(e: ChangeEngine, text: string, why: string, gaps: string[]): ChangeOutcome {
  const before = new Set(e.getReviewItems().map((i) => i.key));
  const mode = e.getEditingMode?.() ?? "editing";
  const group = e.beginHistoryGroup();
  const inGroup = { historyGroup: group };
  const back = (words: string): ChangeOutcome => {
    group.end();
    e.exec({ type: "undo" });
    e.setEditingMode(mode);
    return { ok: false, words };
  };
  const tracking = e.setEditingMode("suggesting");
  if (!tracking.ok) {
    group.end();
    return { ok: false, words: `The change could not be made: ${tracking.reason}.` };
  }
  const pasted = e.exec({ type: "paste", text }, inGroup);
  if (!pasted.ok) {
    group.end();
    e.setEditingMode(mode);
    return { ok: false, words: `The change could not be made: ${pasted.reason}.` };
  }
  const made = e.getReviewItems().filter((i) => !before.has(i.key) && i.author !== AGENT);
  if (made.length > 0) {
    const handed = e.exec({ type: "setReviewChangesAuthor", keys: made.map((i) => i.key), author: AGENT, unsupported: "fail" }, inGroup);
    if (!handed.ok) return back("The change could not be put under the Companion's name, so nothing was changed.");
  }
  // The comment on the first words of the change, saying why.
  const first = text.split("\n").find((l) => l.trim() !== "")?.trim().slice(0, 60) ?? "";
  const firstWords = first.split("[missing:")[0]!.trim() || first;
  const at = first ? e.findMatches(firstWords, { matchCase: true }) : [];
  if (at.length === 0) return back("The change's comment could not be placed on it, so nothing was changed.");
  const chosen = e.selectMatch(at[at.length - 1]!);
  const said = chosen.ok ? e.addComment(why, AGENT, inGroup) : chosen;
  if (!said.ok) return back("The change's comment could not be added, so nothing was changed.");
  // Each gap, its place marked with what is missing.
  for (const gap of gaps) {
    const mark = e.findMatches(`[missing: ${gap}]`, { matchCase: true });
    if (mark.length === 0) continue;
    const chosen = e.selectMatch(mark[mark.length - 1]!);
    const said = chosen.ok ? e.addComment(`Missing: ${gap}. Nothing the project holds says this; fill it in or ask again.`, AGENT, inGroup) : chosen;
    if (!said.ok) return back("A gap's comment could not be added, so nothing was changed.");
  }
  group.end();
  e.setEditingMode(mode);
  return { ok: true, words: "" };
}

/**
 * How much longer than the selection an edit of it may come back (S265, an assumption): over three times its
 * length and more than 400 characters longer, it is the text around the selection written again, not an edit
 * of it, and is not put in.
 */
export const EDIT_MOST_TIMES = 3;
export const EDIT_MOST_MORE = 400;

/**
 * An edit of the selection the turn was asked with (S195): it must still be in the document, word for word,
 * or nothing is changed. Its new text replaces it as the Companion's tracked change, with a comment saying why.
 * An edit far longer than what was selected changes nothing (S265); the chat still shows what was written.
 */
export function proposeEdit(e: ChangeEngine, selection: string, written: WrittenView, why: string): ChangeOutcome {
  if (selection.trim() === "") return { ok: false, words: "Nothing was selected when you asked, so nothing was changed. Select the text and ask again." };
  const lines = linesOf(written, false);
  if (lines.length === 0) return { ok: false, words: "The edit came back empty, so nothing was changed." };
  const asked = selection.trim().length;
  const came = lines.join("\n").length;
  if (came > asked * EDIT_MOST_TIMES && came - asked > EDIT_MOST_MORE)
    return { ok: false, words: "The rewrite was much longer than what you selected, so nothing was changed." };
  const found = e.findMatches(selection, { matchCase: true });
  if (found.length === 0) return { ok: false, words: "The text you selected has changed since you asked, so the change was not made." };
  const chosen = e.selectMatch(found[0]!);
  if (!chosen.ok) return { ok: false, words: "The text you selected could not be found again, so the change was not made." };
  const gaps = [...lines.join("\n").matchAll(MISSING)].map((m) => m[1]!);
  const out = putTracked(e, lines.join("\n"), why, gaps);
  return out.ok ? { ok: true, words: "Put in as a tracked change for you to accept or reject. Save to keep it." } : out;
}

/**
 * A section drafted into the document (S196): after the section the cursor is in, or at the end of the
 * document, its heading and paragraphs as the Companion's tracked changes, each gap marked with a comment.
 */
export function proposeSection(e: ChangeEngine, written: WrittenView, why: string): ChangeOutcome {
  const lines = linesOf(written, true);
  if (lines.length === 0) return { ok: false, words: "The draft came back empty, so nothing was changed." };
  const all = paragraphs(e);
  const section = sectionAt(e);
  const last = section ? (section.body[section.body.length - 1] ?? all.find((p) => p.blockId === section.headingBlock)) : all[all.length - 1];
  if (!last?.blockId) return { ok: false, words: "There is nowhere in the document to put the draft yet, so nothing was changed." };
  const placed = e.exec({
    type: "setSelection",
    range: { anchor: { paragraphId: last.blockId, offset: last.text.length }, head: { paragraphId: last.blockId, offset: last.text.length } },
  });
  if (!placed.ok) return { ok: false, words: "The end of the section could not be found, so nothing was changed." };
  const gaps = [...lines.join("\n").matchAll(MISSING)].map((m) => m[1]!);
  const out = putTracked(e, `\n${lines.join("\n")}`, why, gaps);
  if (!out.ok) return out;
  const g = gaps.length === 0 ? "" : gaps.length === 1 ? " One gap is marked with a comment." : ` ${gaps.length} gaps are marked with comments.`;
  return { ok: true, words: `Put in after ${section?.heading ?? "the end of the document"} as tracked changes for you to accept or reject.${g} Save to keep it.` };
}

/**
 * A review of the open document (S223): each change put in as the Companion's tracked change over the
 * document's words as they stand, with its own comment saying why and that it is not source-checked. A change
 * whose words are no longer there, or fall inside another party's tracked change, is left, and said.
 */
export function proposeReview(e: ChangeEngine, written: WrittenView): ChangeOutcome {
  let made = 0;
  const left: string[] = [];
  for (const c of written.changes) {
    const found = e.findMatches(c.find, { matchCase: true });
    if (found.length === 0) {
      left.push(`“${c.find.slice(0, 40)}” is no longer in the document`);
      continue;
    }
    const chosen = e.selectMatch(found[0]!);
    if (!chosen.ok) {
      left.push(`“${c.find.slice(0, 40)}” could not be selected`);
      continue;
    }
    const out = putTracked(e, c.replace, `${c.why.trim()} ${written.label}.`.trim(), []);
    if (out.ok) made += 1;
    else left.push(`“${c.find.slice(0, 40)}”: ${out.words}`);
  }
  if (made === 0 && left.length > 0) return { ok: false, words: `No change was made. ${left.join("; ")}.` };
  const changes = made === 1 ? "1 change" : `${made} changes`;
  const leftWords = left.length > 0 ? ` Left as they were: ${left.join("; ")}.` : "";
  return { ok: true, words: `${changes} put in as tracked changes, each with a comment saying why.${leftWords} Save to keep them.` };
}

