import { createRef, forwardRef, useImperativeHandle } from "react";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// eigenpal's editor cannot run in jsdom: a stand-in that saves three bytes and reports an edit on demand.
let edit: (() => void) | null = null;
// The editor's events a test fires: "pastedPlain" (S180), "theirTrackedText" (S090).
const fire: Record<string, (e: unknown) => void> = {};
// What the editor was given, the words its document holds, and where it was scrolled to (S090).
let given: Record<string, unknown> = {};
let holds: string[] = [];
const scrolled = vi.fn(() => true);
vi.mock("@docx-editor.dev/react", async () => {
  const { useEffect } = await import("react");
  return {
  DocxEditor: forwardRef(function Stub(
    props: { onChange?: (c: { revision: number; source?: string }) => void; onReady?: (e: unknown) => void },
    ref,
  ) {
    useImperativeHandle(ref, () => ({
      save: async () => new Uint8Array([1, 2, 3]).buffer,
    }));
    edit = () => props.onChange?.({ revision: 2 });
    given = props as Record<string, unknown>;
    useEffect(() => {
      props.onReady?.({
        findMatches: (q: string) => (holds.includes(q) ? [{ blockId: "#7", start: 0, length: q.length }] : []),
        scrollToBlock: scrolled,
        on: (event: string, handler: (e: unknown) => void) => {
          fire[event] = handler;
          return () => delete fire[event];
        },
      });
    }, []);
    return <div data-testid="editor" />;
  }),
  useFonts: (f: unknown) => f,
  };
});
vi.mock("@docx-editor.dev/fonts", () => ({
  packagedFonts: () => () => Promise.resolve({}),
}));
let saveThenClose: ((e: { payload: { quit: boolean } }) => void) | null = null;
vi.mock("../bindings", () => ({
  commands: {
    openWorkingDocument: vi.fn(),
    saveWorkingDocument: vi.fn(),
    workingDocumentStamp: vi.fn(),
    openWorkingInWord: vi.fn(),
    setUnsaved: vi.fn(() => Promise.resolve(null)),
    closeAfterSave: vi.fn(() => Promise.resolve(null)),
    editorFont: vi.fn(),
  },
  events: {
    saveThenClose: {
      listen: vi.fn((cb) => {
        saveThenClose = cb;
        return Promise.resolve(() => undefined);
      }),
    },
  },
}));

import { commands } from "../bindings";
import WorkingEditor, {
  STAMP_EVERY_MS,
  type WorkingEditorHandle,
} from "./WorkingEditor";

const c = commands as unknown as Record<string, ReturnType<typeof vi.fn>>;
const opened = (stamp: string) => ({
  status: "ok",
  data: {
    name: "Response.docx",
    bytes: [80, 75],
    stamp,
    claims: [
      { id: "claim-1", state: "standing", text: "The opening moved to May." },
    ],
  },
});

beforeEach(() => {
  vi.clearAllMocks();
  edit = null;
  holds = [];
  c.openWorkingDocument.mockResolvedValue(opened("s1"));
  c.workingDocumentStamp.mockResolvedValue({ status: "ok", data: "s1" });
});
afterEach(() => vi.useRealTimers());

describe("the Working Document saved into itself (S163)", () => {
  it("shows Saved, then Unsaved changes after an edit, and Save hands the bytes and the stamp to the core", async () => {
    c.saveWorkingDocument.mockResolvedValue({
      status: "ok",
      data: { stamp: "s2", claims: [] },
    });
    render(<WorkingEditor project="p1" />);
    expect(await screen.findByTestId("editor")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("Saved");
    act(() => edit?.());
    expect(screen.getByRole("status").textContent).toBe("Unsaved changes");
    await waitFor(() =>
      expect(c.setUnsaved).toHaveBeenLastCalledWith("Response.docx"),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(c.saveWorkingDocument).toHaveBeenCalledWith(
        "p1",
        [1, 2, 3],
        "s1",
        null,
      ),
    );
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toBe("Saved"),
    );
    expect(c.setUnsaved).toHaveBeenLastCalledWith(null);
  });

  it("saves on ⌘S, and a refused save says why and keeps the edits", async () => {
    c.saveWorkingDocument.mockResolvedValue({
      status: "error",
      error: {
        problem: "app/open-in-word",
        message:
          "Response.docx is open in Word, so the app can't safely edit it.",
        nextStep: "Close it in Word, then choose it again.",
      },
    });
    render(<WorkingEditor project="p1" />);
    await screen.findByTestId("editor");
    act(() => edit?.());
    fireEvent.keyDown(window, { key: "s", metaKey: true });
    expect(
      await screen.findByText(
        "Response.docx is open in Word, so the app can't safely edit it.",
      ),
    ).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("Unsaved changes");
  });

  it("reads a file changed outside again when nothing is unsaved, and says so", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    render(<WorkingEditor project="p1" />);
    await screen.findByTestId("editor");
    c.workingDocumentStamp.mockResolvedValue({ status: "ok", data: "s9" });
    c.openWorkingDocument.mockResolvedValue(opened("s9"));
    await act(async () => {
      vi.advanceTimersByTime(STAMP_EVERY_MS + 10);
    });
    expect(
      await screen.findByText(
        "Response.docx was changed outside the app, and read again.",
      ),
    ).toBeTruthy();
    expect(c.openWorkingDocument).toHaveBeenCalledTimes(2);
  });

  it("asks whose edits to keep when the file changed outside with edits unsaved", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    c.saveWorkingDocument.mockResolvedValue({
      status: "ok",
      data: {
        stamp: "s3",
        claims: [],
        kept: "Response (changed outside 2026-11-08 22.10.00).docx",
      },
    });
    render(<WorkingEditor project="p1" />);
    await screen.findByTestId("editor");
    act(() => edit?.());
    c.workingDocumentStamp.mockResolvedValue({ status: "ok", data: "s9" });
    await act(async () => {
      vi.advanceTimersByTime(STAMP_EVERY_MS + 10);
    });
    fireEvent.click(
      await screen.findByRole("button", { name: "Keep my edits" }),
    );
    await waitFor(() =>
      expect(c.saveWorkingDocument).toHaveBeenCalledWith(
        "p1",
        [1, 2, 3],
        "s1",
        "mine",
      ),
    );
    expect(
      await screen.findByText(
        "Saved. The file as it was changed is kept as Response (changed outside 2026-11-08 22.10.00).docx.",
      ),
    ).toBeTruthy();
  });

  it("saves and then closes when the person chose Save as the window closed", async () => {
    c.saveWorkingDocument.mockResolvedValue({
      status: "ok",
      data: { stamp: "s2", claims: [] },
    });
    const handle = createRef<WorkingEditorHandle>();
    render(<WorkingEditor ref={handle} project="p1" />);
    await screen.findByTestId("editor");
    act(() => edit?.());
    await waitFor(() => expect(saveThenClose).not.toBeNull());
    act(() => saveThenClose?.({ payload: { quit: true } }));
    await waitFor(() => expect(c.closeAfterSave).toHaveBeenCalledWith(true));
    expect(await handle.current?.save()).toBe(true);
  });
});

describe("a formatted paste that came in plain is said (S180)", () => {
  it("says why in the state the status bar shows, past the paste's own change, until the next edit", async () => {
    const states: { notice?: string | null }[] = [];
    render(<WorkingEditor project="p1" onState={(st) => states.push(st)} />);
    await waitFor(() => expect(fire.pastedPlain).toBeTruthy());
    act(() => fire.pastedPlain!({ reason: "too-large" }));
    await waitFor(() => expect(states.at(-1)?.notice).toBe("Pasted as plain text: its formatting was too large to read."));
    act(() => edit!());
    expect(states.at(-1)?.notice).toBe("Pasted as plain text: its formatting was too large to read.");
    act(() => edit!());
    await waitFor(() => expect(states.at(-1)?.notice).toBeNull());
  });
});

describe("another party's tracked text is not editable (S090)", () => {
  it("names the person's own author to the editor, and says a refused edit with Open in Word until the next edit", async () => {
    c.openWorkingInWord.mockResolvedValue({ status: "ok", data: null });
    render(<WorkingEditor project="p1" />);
    await waitFor(() => expect(fire.theirTrackedText).toBeTruthy());
    expect(given.contentLockPolicy).toEqual({ ownTrackedAuthors: ["You"] });
    expect(screen.queryByRole("status", { name: "Another party's tracked change" })).toBeNull();

    act(() => fire.theirTrackedText!(undefined));
    const said = screen.getByRole("status", { name: "Another party's tracked change" });
    expect(said.textContent).toContain("is not edited here");
    expect(screen.getAllByRole("status")[0]!.textContent).toBe("Saved");
    fireEvent.click(within(said).getByRole("button", { name: "Open in Word" }));
    await waitFor(() => expect(c.openWorkingInWord).toHaveBeenCalledWith("p1"));

    act(() => edit!());
    expect(screen.queryByRole("status", { name: "Another party's tracked change" })).toBeNull();
  });

  it("says why when Word cannot be opened for it", async () => {
    c.openWorkingInWord.mockResolvedValue({
      status: "error",
      error: { code: "desktop/no-word", problem: "app/no-word", message: "Word is not installed.", nextStep: "Install Word." },
    });
    render(<WorkingEditor project="p1" />);
    await waitFor(() => expect(fire.theirTrackedText).toBeTruthy());
    act(() => fire.theirTrackedText!(undefined));
    fireEvent.click(screen.getByRole("button", { name: "Open in Word" }));
    expect(await screen.findByText(/Word is not installed\./)).toBeTruthy();
  });
});

describe("a claim in the margin scrolls the editor to it (S090)", () => {
  it("finds the claim's words in the document and scrolls the editor to their block", async () => {
    holds = ["The opening moved to May."];
    render(<WorkingEditor project="p1" />);
    const show = await screen.findByTitle("Show in the document");
    expect(show.textContent).toContain("The opening moved to May.");
    fireEvent.click(show);
    expect(scrolled).toHaveBeenCalledWith("#7", { block: "center" });
  });
});
