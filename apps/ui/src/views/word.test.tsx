import { forwardRef, useImperativeHandle } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

// eigenpal's editor cannot run in jsdom: a stand-in that saves three bytes.
vi.mock("@docx-editor.dev/react", () => ({
  DocxEditor: forwardRef(function Stub(_props: object, ref) {
    useImperativeHandle(ref, () => ({ save: async () => new Uint8Array([1, 2, 3]).buffer }));
    return <div data-testid="editor" />;
  }),
  useFonts: (f: unknown) => f,
}));
vi.mock("@docx-editor.dev/fonts", () => ({ packagedFonts: () => () => Promise.resolve({}) }));
vi.mock("../bindings", () => ({
  commands: {
    wordDocument: vi.fn(),
    saveWordVersion: vi.fn(),
    editorSettings: vi.fn(),
    setEditorSettings: vi.fn(),
    openInWord: vi.fn(),
    editorFont: vi.fn(),
    documentText: vi.fn(),
  },
}));

import { commands } from "../bindings";
import WordEditor, { claimWords } from "./WordEditor";
import { ProjectDocument } from "./ProjectDocument";
import { EditorSettings } from "./EditorSettings";

const c = commands as unknown as Record<string, ReturnType<typeof vi.fn>>;

beforeEach(() => {
  vi.clearAllMocks();
  c.wordDocument.mockResolvedValue({
    status: "ok",
    data: {
      name: "answer.docx",
      bytes: [80, 75],
      claims: [
        { id: "claim-1", state: "standing", text: "The opening moved to May." },
        { id: "claim-2", state: "edited", text: "The cases arrived late." },
      ],
    },
  });
  c.editorSettings.mockResolvedValue({ status: "ok", data: { pictures: true, harfbuzz: false } });
});

describe("the Word editor in the side panel (S090)", () => {
  it("opens the document beside its claims, each said as it stands", async () => {
    render(<WordEditor project="p1" doc="d1" title="answer.docx" onClose={() => {}} />);
    expect(await screen.findByTestId("editor")).toBeTruthy();
    expect(screen.getByText("The opening moved to May.")).toBeTruthy();
    expect(screen.getByText("Stands on its sources")).toBeTruthy();
    expect(screen.getByText("Edited by you; check the source")).toBeTruthy();
    expect(claimWords("gone")).toBe("No longer tracked");
  });

  it("saves through the core as a new version and reads the claims again", async () => {
    c.saveWordVersion.mockResolvedValue({
      status: "ok",
      data: { file: "/folder/answer (edited).docx", claims: [{ id: "claim-1", state: "edited", text: "The opening moved." }] },
    });
    render(<WordEditor project="p1" doc="d1" title="answer.docx" onClose={() => {}} />);
    await screen.findByTestId("editor");
    fireEvent.click(screen.getByText("Save as a new version"));
    await waitFor(() => expect(c.saveWordVersion).toHaveBeenCalledWith("p1", "d1", [1, 2, 3]));
    expect(await screen.findByText("Saved as /folder/answer (edited).docx")).toBeTruthy();
    expect(screen.getByText("The opening moved.")).toBeTruthy();
  });

  it("says why a save was refused, with Word one click away", async () => {
    c.saveWordVersion.mockResolvedValue({
      status: "error",
      error: {
        code: "desktop/edit-in-their-change",
        message: "Not saved: an edit falls inside Other Side's tracked change, and the editor would write it as theirs.",
        nextStep: "Undo that edit here and make it in Word, which tracks it under your name.",
      },
    });
    c.openInWord.mockResolvedValue({ status: "ok", data: null });
    render(<WordEditor project="p1" doc="d1" title="answer.docx" onClose={() => {}} />);
    await screen.findByTestId("editor");
    fireEvent.click(screen.getByText("Save as a new version"));
    expect(await screen.findByText(/an edit falls inside Other Side's tracked change/)).toBeTruthy();
    fireEvent.click(screen.getByText("Open in Word"));
    await waitFor(() => expect(c.openInWord).toHaveBeenCalledWith("p1", "d1"));
  });

  it("changes a setting through the core, in Settings, which reloads the window", async () => {
    c.setEditorSettings.mockResolvedValue({ status: "ok", data: { pictures: true, harfbuzz: true } });
    render(<EditorSettings />);
    const shaping = await screen.findByLabelText(/Shape text with HarfBuzz/);
    expect((screen.getByLabelText(/Show pictures/) as HTMLInputElement).checked).toBe(true);
    expect((shaping as HTMLInputElement).checked).toBe(false);
    fireEvent.click(shaping);
    await waitFor(() => expect(c.setEditorSettings).toHaveBeenCalledWith({ pictures: true, harfbuzz: true }));
  });

  it("offers the editor for a Word document's citation, and not for another", async () => {
    c.documentText.mockResolvedValue({ status: "ok", data: { title: "notes/answer.docx", text: "Some words here.", pages: [] } });
    const citation = { n: 1, doc: "d1", title: "notes/answer.docx", start: 0, end: 4, snippet: "Some", place: null };
    const { unmount } = render(<ProjectDocument project="p1" citation={citation as never} onClose={() => {}} />);
    fireEvent.click(await screen.findByText("Edit in the app"));
    expect(await screen.findByTestId("editor")).toBeTruthy();
    unmount();
    c.documentText.mockResolvedValue({ status: "ok", data: { title: "notes/minutes.md", text: "Some words here.", pages: [] } });
    render(<ProjectDocument project="p1" citation={{ ...citation, title: "notes/minutes.md" } as never} onClose={() => {}} />);
    await screen.findByText("Some");
    expect(screen.queryByText("Edit in the app")).toBeNull();
  });
});
