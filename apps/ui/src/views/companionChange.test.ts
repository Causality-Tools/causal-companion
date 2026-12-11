import { describe, expect, it, vi } from "vitest";
import { AGENT, proposeEdit, proposeReview, proposeSection, readOpenFile, type ChangeEngine } from "./companionChange";
import type { WrittenView } from "../bindings";

type Para = { text: string; blockId: string; paraId: string };

/** A stand-in for the editor: paragraphs, an outline, a cursor, review items, and a log of what was asked. */
function engine(paras: Para[], opts: { selected?: string; cursor?: string; refusePaste?: string } = {}) {
  const items: { key: string; author: string }[] = [{ key: "theirs-1", author: "Other Side" }];
  const pasted: string[] = [];
  const calls: string[] = [];
  let mode: "editing" | "suggesting" | "viewing" = "editing";
  const group = { end: vi.fn(() => calls.push("end")) };
  const e = {
    exec: vi.fn((c: Record<string, unknown>) => {
      calls.push(String(c.type));
      if (c.type === "paste") {
        if (opts.refusePaste) return { ok: false, code: "invalidArgs", reason: opts.refusePaste };
        items.push({ key: `you-${items.length}`, author: "You" });
        pasted.push(String(c.text));
      }
      return { ok: true, changed: true };
    }),
    findMatches: vi.fn((q: string) => {
      const p = paras.find((x) => x.text.includes(q));
      if (p) return [{ blockId: p.blockId, start: 0, length: q.length }];
      return pasted.some((t) => t.includes(q)) ? [{ blockId: "new", start: 0, length: q.length }] : [];
    }),
    selectMatch: vi.fn(() => ({ ok: true, changed: false })),
    query: vi.fn((q: { type: string }) => (q.type === "selectedText" ? (opts.selected ?? "") : paras)),
    snapshot: () => ({ selection: { from: { paraId: opts.cursor ?? paras[0]!.paraId } } }),
    getOutline: () => paras.filter((p) => p.text === "Summary" || p.text === "Causes").map((p) => ({ text: p.text, level: 1, blockId: p.blockId })),
    beginHistoryGroup: vi.fn(() => group),
    getReviewItems: () => items,
    addComment: vi.fn((text: string, author: string) => {
      calls.push(`comment ${author}: ${text}`);
      return { ok: true, changed: true };
    }),
    setEditingMode: vi.fn((m: typeof mode) => {
      calls.push(`mode ${m}`);
      mode = m;
      return { ok: true, changed: false };
    }),
    getEditingMode: () => mode,
  };
  return { e: e as unknown as ChangeEngine & typeof e, calls, group };
}

const doc: Para[] = [
  { text: "Summary", blockId: "b1", paraId: "p1" },
  { text: "The opening moved to May.", blockId: "b2", paraId: "p2" },
  { text: "Causes", blockId: "b3", paraId: "p3" },
  { text: "The storm let water into the gallery and soaked the lighting circuit.", blockId: "b4", paraId: "p4" },
];

const edited = (paragraphs: string[]): WrittenView => ({
  title: "",
  sections: [{ heading: "", paragraphs, runs: [] }],
  done: "",
  files: [],
  changes: [],
  acted: false,
  label: "Not source-checked",
});

describe("the open file as a turn reads it (S194)", () => {
  it("gives its name, outline, selection, the section at the cursor and its text", () => {
    const { e } = engine(doc, { selected: "soaked the lighting circuit", cursor: "p4" });
    expect(readOpenFile(e, "Opening delay report.docx")).toEqual({
      file: "Opening delay report.docx",
      outline: ["Summary", "Causes"],
      selection: "soaked the lighting circuit",
      section: "Causes",
      text: doc.map((p) => p.text).join("\n"),
      sectionText: "Causes\nThe storm let water into the gallery and soaked the lighting circuit.",
    });
  });
});

describe("the Companion edits the open document as tracked changes (S195)", () => {
  it("replaces the selection as its own tracked change, with a comment saying why and not source-checked", () => {
    const { e, calls, group } = engine(doc);
    const out = proposeEdit(e, "The storm let water into the gallery", edited(["A storm flooded the gallery."]), 'Asked: "Rewrite this". Not source-checked.');
    expect(out).toEqual({ ok: true, words: "Put in as a tracked change for you to accept or reject. Save to keep it." });
    expect(e.exec).toHaveBeenCalledWith({ type: "paste", text: "A storm flooded the gallery." }, { historyGroup: group });
    // The change the paste made, and only it, is handed to the Companion; their change is left alone.
    expect(e.exec).toHaveBeenCalledWith({ type: "setReviewChangesAuthor", keys: ["you-1"], author: AGENT, unsupported: "fail" }, { historyGroup: group });
    expect(calls).toContain(`comment ${AGENT}: Asked: "Rewrite this". Not source-checked.`);
    expect(calls[0]).toBe("mode suggesting");
    expect(calls[calls.length - 1]).toBe("mode editing");
    expect(group.end).toHaveBeenCalledOnce();
  });

  it("changes nothing when the selected text has changed since the turn was asked", () => {
    const { e } = engine(doc);
    const out = proposeEdit(e, "words no longer there", edited(["New."]), "why");
    expect(out).toEqual({ ok: false, words: "The text you selected has changed since you asked, so the change was not made." });
    expect(e.exec).not.toHaveBeenCalled();
  });

  it("changes nothing when the edit comes back far longer than what was selected (S265)", () => {
    const { e } = engine(doc);
    // A whole document written again where a phrase was selected: over three times as long, and 400 characters more.
    const whole = ["Why the opening was postponed", "The opening moved to May. ".repeat(12).trim(), "The storm let water in. ".repeat(8).trim()];
    const out = proposeEdit(e, "The storm let water into the gallery", edited(whole), "why");
    expect(out).toEqual({ ok: false, words: "The rewrite was much longer than what you selected, so nothing was changed." });
    expect(e.exec).not.toHaveBeenCalled();
    expect(e.findMatches).not.toHaveBeenCalled();
    // Longer, but an edit still: a phrase made a sentence, and a paragraph grown by half.
    const fuller = "A violent storm on 9 February drove rainwater through the roof light and into the gallery, soaking the circuit.";
    expect(proposeEdit(engine(doc).e, "The storm let water into the gallery", edited([fuller]), "why").ok).toBe(true);
    const long = "The storm let water into the gallery and soaked the lighting circuit.";
    const para = [{ text: long.repeat(10), blockId: "b9", paraId: "p9" }];
    expect(proposeEdit(engine(para).e, long.repeat(10), edited([long.repeat(15)]), "why").ok).toBe(true);
  });

  it("changes nothing when nothing was selected", () => {
    const { e } = engine(doc);
    expect(proposeEdit(e, "  ", edited(["New."]), "why").ok).toBe(false);
    expect(e.exec).not.toHaveBeenCalled();
  });

  it("says why when the editor refuses it, inside another party's tracked change, and leaves editing as it was", () => {
    const { e, calls } = engine(doc, { refusePaste: "the text is inside another author's tracked change" });
    const out = proposeEdit(e, "The opening moved to May.", edited(["The opening is in May."]), "why");
    expect(out).toEqual({ ok: false, words: "The change could not be made: the text is inside another author's tracked change." });
    expect(calls[calls.length - 1]).toBe("mode editing");
    expect(e.addComment).not.toHaveBeenCalled();
  });
});

describe("a section drafted into the open document, its gaps marked (S196)", () => {
  it("goes in after the cursor's section as tracked changes, each gap with a comment saying what is missing", () => {
    const { e, calls, group } = engine(doc, { cursor: "p2" });
    const draft: WrittenView = {
      title: "Delivery risks",
      sections: [{ heading: "Delivery risks", paragraphs: ["The cases arrive in [missing: the cases' delivery date]."], runs: [] }],
      done: "",
      files: [],
      changes: [],
      acted: false,
      label: "Not source-checked",
    };
    const out = proposeSection(e, draft, 'Asked: "Add a section on delivery risks". Not source-checked.');
    expect(out).toEqual({
      ok: true,
      words: "Put in after Summary as tracked changes for you to accept or reject. One gap is marked with a comment. Save to keep it.",
    });
    expect(e.exec).toHaveBeenCalledWith({
      type: "setSelection",
      range: { anchor: { paragraphId: "b2", offset: 25 }, head: { paragraphId: "b2", offset: 25 } },
    });
    expect(e.exec).toHaveBeenCalledWith(
      { type: "paste", text: "\nDelivery risks\nThe cases arrive in [missing: the cases' delivery date]." },
      { historyGroup: group },
    );
    expect(calls).toContain(`comment ${AGENT}: Missing: the cases' delivery date. Nothing the project holds says this; fill it in or ask again.`);
  });
});

describe("a review of the open document (S223)", () => {
  it("puts each change in as its own tracked change with a comment saying why, and says what it left", () => {
    const { e, calls } = engine(doc);
    const review: WrittenView = {
      title: "",
      sections: [],
      done: "",
      files: [],
      changes: [
        { find: "The opening moved to May.", replace: "The opening is now in May.", why: "Present tense." },
        { find: "words no longer there", replace: "x", why: "y" },
      ],
      acted: false,
      label: "Not source-checked",
    };
    const out = proposeReview(e, review);
    expect(out).toEqual({
      ok: true,
      words: "1 change put in as tracked changes, each with a comment saying why. Left as they were: “words no longer there” is no longer in the document. Save to keep them.",
    });
    expect(calls).toContain(`comment ${AGENT}: Present tense. Not source-checked.`);
    expect(e.exec).toHaveBeenCalledWith({ type: "paste", text: "The opening is now in May." }, expect.anything());
  });
});

