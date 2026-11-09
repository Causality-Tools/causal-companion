import { describe, expect, it } from "vitest";
import type { Editor } from "@docx-editor.dev/core";
import type { DocxEditorRef } from "@docx-editor.dev/react";

// S179: the editor's declarations, built without a copyleft tool, are real types, not `any`.
describe("the editor's types", () => {
  it("are checked", () => {
    const run = (e: Editor, r: DocxEditorRef) => {
      // @ts-expect-error: an unknown command is refused by the types
      e.exec({ type: "noSuchCommand" });
      // @ts-expect-error: save gives a promise, not a string
      const s: string = r.save();
      return s;
    };
    expect(typeof run).toBe("function");
  });
});
