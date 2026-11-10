import { forwardRef, useImperativeHandle } from "react";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

// eigenpal's editor cannot run in jsdom: a stand-in that saves three bytes, takes what it is given and lets a
// test fire the editor's events and an edit (S090).
const fire: Record<string, () => void> = {};
let given: Record<string, unknown> = {};
let edit: (() => void) | null = null;
// What the review rail was given (S178): the editor, the person's own authors, and what it tells the view.
type RailProps = {
  editor: unknown;
  own?: readonly string[];
  onPending?: (p: { theirs: number; undecidable: number; authors: readonly string[]; own: number; comments: number }) => void;
  onUnresolved?: (u: { key: string; action: string; words: string; reason: string }) => void;
  unresolvedAction?: React.ReactNode;
};
let rail: RailProps | null = null;
vi.mock("@docx-editor.dev/core", () => ({ createCausalReviewModule: () => ({ id: "review", review: {} }) }));
vi.mock("@docx-editor.dev/react", async () => {
  const { useEffect } = await import("react");
  return {
    DocxEditor: forwardRef(function Stub(
      props: { onReady?: (e: unknown) => void; onChange?: (c: { revision: number; source?: string }) => void },
      ref,
    ) {
      useImperativeHandle(ref, () => ({ save: async () => new Uint8Array([1, 2, 3]).buffer }));
      given = props as Record<string, unknown>;
      edit = () => props.onChange?.({ revision: 2 });
      useEffect(() => {
        props.onReady?.({
          on: (event: string, handler: () => void) => {
            fire[event] = handler;
            return () => delete fire[event];
          },
        });
      }, []);
      return <div data-testid="editor" />;
    }),
    useFonts: (f: unknown) => f,
    // Our fork's review rail (S178): a stand-in that keeps what it was given.
    ReviewRail: (props: RailProps) => {
      rail = props;
      return <div data-testid="review-rail" />;
    },
  };
});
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
    deckSlides: vi.fn(),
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
        nextStep: "Undo that edit here, then accept or reject their change in the margin first, or make the edit in Word.",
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

  it("names the person's own author to the editor, and says an edit refused in another party's tracked text, with Word one click away", async () => {
    c.openInWord.mockResolvedValue({ status: "ok", data: null });
    render(<WordEditor project="p1" doc="d1" title="answer.docx" onClose={() => {}} />);
    await waitFor(() => expect(fire.theirTrackedText).toBeTruthy());
    expect(given.contentLockPolicy).toEqual({ ownTrackedAuthors: ["You"] });
    expect(screen.queryByRole("status")).toBeNull();
    act(() => fire.theirTrackedText!());
    const said = screen.getByRole("status", { name: "Another author's tracked change" });
    expect(said.textContent).toContain("is not edited here");
    fireEvent.click(within(said).getByRole("button", { name: "Open in Word" }));
    await waitFor(() => expect(c.openInWord).toHaveBeenCalledWith("p1", "d1"));
    act(() => edit!());
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("reviews another party's tracked changes in the margin: our module, suggesting mode while one is pending, a refused decision said with Word one click away (S178)", async () => {
    c.openInWord.mockResolvedValue({ status: "ok", data: null });
    render(<WordEditor project="p1" doc="d1" title="answer.docx" onClose={() => {}} />);
    await waitFor(() => expect(rail?.editor).toBeTruthy());
    expect((given.modules as { id: string }[]).map((m) => m.id)).toEqual(["review"]);
    expect(given.mode).toBe("edit");
    expect(rail!.own).toEqual(["You"]);
    act(() => rail!.onPending!({ theirs: 1, undecidable: 0, authors: ["Other Side"], own: 0, comments: 0 }));
    expect(given.mode).toBe("suggesting");
    expect(given.author).toBe("You");
    expect(screen.getByRole("status", { name: "Under review" }).textContent).toContain("your edits are tracked as yours");
    act(() => rail!.onUnresolved!({ key: "k", action: "accept", words: "That change is no longer in the document.", reason: "x" }));
    const said = screen.getByRole("status", { name: "A change that could not be decided" });
    expect(said.textContent).toContain("That change is no longer in the document.");
    fireEvent.click(within(said).getByRole("button", { name: "Open in Word" }));
    await waitFor(() => expect(c.openInWord).toHaveBeenCalledWith("p1", "d1"));
    act(() => rail!.onPending!({ theirs: 0, undecidable: 0, authors: [], own: 0, comments: 0 }));
    expect(given.mode).toBe("edit");
    act(() => edit!());
    expect(screen.queryByRole("status", { name: "A change that could not be decided" })).toBeNull();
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
