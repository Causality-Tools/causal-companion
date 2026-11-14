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
// The words the editor has selected, and its own pin on a selection kept while focus is away (S255).
let selected = "";
const PIN = Symbol("pin");
const retained = vi.fn((): unknown => PIN);
const released = vi.fn();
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
        query: (q: { type: string }) => (q.type === "selectedText" ? selected : undefined),
        retainSelection: retained,
        releaseSelection: released,
        on: (event: string, handler: (e: unknown) => void) => {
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
  selected = "";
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

describe("a selection stays shown while focus is away from the page (S255)", () => {
  type Seen = { selection?: string; selectionChanged?: boolean };
  const shown = async () => {
    const states: Seen[] = [];
    const view = render(
      <>
        <WorkingEditor project="p1" onState={(st) => states.push(st)} />
        <textarea aria-label="Your question" />
      </>,
    );
    const page = (await screen.findByTestId("editor")).parentElement!;
    await waitFor(() => expect(fire.selectionChange).toBeTruthy());
    return { states, page, composer: view.getByLabelText("Your question") };
  };

  it("pins the selection in the editor when focus leaves the page for the composer, and lets it go when focus comes back", async () => {
    const { page, composer } = await shown();
    selected = "The opening moved to May.";
    act(() => fire.selectionChange!(undefined));
    expect(retained).not.toHaveBeenCalled();
    fireEvent.focusOut(page, { relatedTarget: composer });
    expect(retained).toHaveBeenCalledTimes(1);
    expect(released).not.toHaveBeenCalled();
    fireEvent.focusIn(page);
    expect(released).toHaveBeenCalledWith(PIN);
  });

  it("pins nothing when nothing is selected, or when focus only moves inside the page", async () => {
    const { page, composer } = await shown();
    fireEvent.focusOut(page, { relatedTarget: composer });
    selected = "The opening moved to May.";
    fireEvent.focusOut(page, { relatedTarget: screen.getByTestId("editor") });
    expect(retained).not.toHaveBeenCalled();
  });

  it("pins the same words again where they now are after a change elsewhere in the document", async () => {
    const { page, composer, states } = await shown();
    selected = "The opening moved to May.";
    fireEvent.focusOut(page, { relatedTarget: composer });
    act(() => edit!());
    expect(released).toHaveBeenCalledTimes(1);
    expect(retained).toHaveBeenCalledTimes(2);
    expect(states.at(-1)?.selectionChanged).toBeFalsy();
  });

  it("drops the selection when its words change while it is kept, says so, and reads one again once the person selects in the page", async () => {
    const { page, composer, states } = await shown();
    selected = "The opening moved to May.";
    act(() => fire.selectionChange!(undefined));
    fireEvent.focusOut(page, { relatedTarget: composer });
    selected = "The opening moved to June.";
    act(() => edit!());
    expect(released).toHaveBeenCalledWith(PIN);
    await waitFor(() => expect(states.at(-1)?.selectionChanged).toBe(true));
    expect(states.at(-1)?.selection).toBe("");
    // Still away from the page, a further change pins nothing and reads nothing.
    act(() => edit!());
    act(() => fire.selectionChange!(undefined));
    expect(retained).toHaveBeenCalledTimes(1);
    expect(states.at(-1)?.selection).toBe("");
    fireEvent.focusIn(page);
    await waitFor(() => expect(states.at(-1)?.selectionChanged).toBe(false));
  });
});

describe("another party's tracked text is not editable (S090)", () => {
  it("names the person's own author to the editor, and says a refused edit with Open in Word until the next edit", async () => {
    c.openWorkingInWord.mockResolvedValue({ status: "ok", data: null });
    render(<WorkingEditor project="p1" />);
    await waitFor(() => expect(fire.theirTrackedText).toBeTruthy());
    expect(given.contentLockPolicy).toEqual({ ownTrackedAuthors: ["You"] });
    expect(screen.queryByRole("status", { name: "Another author's tracked change" })).toBeNull();

    act(() => fire.theirTrackedText!(undefined));
    const said = screen.getByRole("status", { name: "Another author's tracked change" });
    expect(said.textContent).toContain("is not edited here");
    expect(screen.getAllByRole("status")[0]!.textContent).toBe("Saved");
    fireEvent.click(within(said).getByRole("button", { name: "Open in Word" }));
    await waitFor(() => expect(c.openWorkingInWord).toHaveBeenCalledWith("p1"));

    act(() => edit!());
    expect(screen.queryByRole("status", { name: "Another author's tracked change" })).toBeNull();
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

describe("another party's tracked changes are reviewed in the margin (S178)", () => {
  it("gives the editor our review module and the margin its cards; while a change of theirs is pending, edits are tracked as the person's own", async () => {
    render(<WorkingEditor project="p1" />);
    await screen.findByTestId("editor");
    expect((given.modules as { id: string }[]).map((m) => m.id)).toEqual(["review"]);
    expect(given.mode).toBe("edit");
    await waitFor(() => expect(rail?.editor).toBeTruthy());
    expect(rail!.own).toEqual(["You"]);
    expect(screen.queryByRole("status", { name: "Under review" })).toBeNull();

    // The rail found two changes by another party: the editor goes into suggesting mode, and the view says so,
    // naming whose they are.
    act(() => rail!.onPending!({ theirs: 2, undecidable: 0, authors: ["Other Side"], own: 0, comments: 1 }));
    expect(given.mode).toBe("suggesting");
    expect(given.author).toBe("You");
    expect(screen.getByRole("status", { name: "Under review" }).textContent).toBe(
      "2 tracked changes by Other Side are in this document. Accept or reject each in the margin; until then your edits are tracked as yours.",
    );
    act(() => rail!.onPending!({ theirs: 1, undecidable: 0, authors: ["Other Side"], own: 1, comments: 1 }));
    expect(given.mode).toBe("suggesting");
    expect(screen.getByRole("status", { name: "Under review" }).textContent).toContain(
      "1 tracked change by Other Side is in this document. Accept or reject it in the margin",
    );

    // The last of theirs decided: the person edits plainly again, their own pending changes or not.
    act(() => rail!.onPending!({ theirs: 0, undecidable: 0, authors: [], own: 1, comments: 1 }));
    expect(given.mode).toBe("edit");
    expect(screen.queryByRole("status", { name: "Under review" })).toBeNull();
  });

  it("names the app's own tracked changes as its own, not another party's, and reviews them the same way", async () => {
    render(<WorkingEditor project="p1" />);
    await waitFor(() => expect(rail?.editor).toBeTruthy());
    act(() => rail!.onPending!({ theirs: 3, undecidable: 0, authors: ["Causal Companion", "Other Side"], own: 0, comments: 2 }));
    expect(given.mode).toBe("suggesting");
    const said = screen.getByRole("status", { name: "Under review" }).textContent ?? "";
    expect(said).toContain("3 tracked changes by Causal Companion and Other Side are in this document.");
    expect(said).not.toContain("another party");
    // A change with no author, and more names than the notice holds.
    act(() => rail!.onPending!({ theirs: 5, undecidable: 0, authors: ["A", "", "B", "C"], own: 0, comments: 0 }));
    expect(screen.getByRole("status", { name: "Under review" }).textContent).toContain(
      "5 tracked changes by A, an unnamed author, B and others are in this document.",
    );
  });

  it("holds the person's edits tracked only while a change can be decided here: one that waits for Word does not", async () => {
    render(<WorkingEditor project="p1" />);
    await waitFor(() => expect(rail?.editor).toBeTruthy());
    // Two of theirs, one with no author: the one that can be decided holds the tracking, and the view says the other waits.
    act(() => rail!.onPending!({ theirs: 2, undecidable: 1, authors: ["", "Other Side"], own: 0, comments: 0 }));
    expect(given.mode).toBe("suggesting");
    expect(screen.getByRole("status", { name: "Under review" }).textContent).toContain(
      "until then your edits are tracked as yours. 1 of them cannot be decided here: its card says why, with Open in Word.",
    );
    // Only the one that cannot be decided here is left: the person edits plainly, and is told so.
    act(() => rail!.onPending!({ theirs: 1, undecidable: 1, authors: [""], own: 1, comments: 0 }));
    expect(given.mode).toBe("edit");
    expect(screen.getByRole("status", { name: "Under review" }).textContent).toBe(
      "1 tracked change by an unnamed author cannot be accepted or rejected here: its card says why, with Open in Word. It is kept as it is, and your edits are not tracked.",
    );
    act(() => rail!.onPending!({ theirs: 2, undecidable: 2, authors: ["Other Side"], own: 0, comments: 0 }));
    expect(given.mode).toBe("edit");
    expect(screen.getByRole("status", { name: "Under review" }).textContent).toContain(
      "2 tracked changes by Other Side cannot be accepted or rejected here: their cards say why, with Open in Word. They are kept as they are",
    );
  });

  it("says a change the editor could not decide, with why and Open in Word, until the next edit", async () => {
    c.openWorkingInWord.mockResolvedValue({ status: "ok", data: null });
    render(<WorkingEditor project="p1" />);
    await waitFor(() => expect(rail?.editor).toBeTruthy());
    expect(screen.queryByRole("status", { name: "A change that could not be decided" })).toBeNull();

    act(() =>
      rail!.onUnresolved!({ key: "k1", action: "reject", words: "This change is locked: a content control holds it.", reason: "x" }),
    );
    const said = screen.getByRole("status", { name: "A change that could not be decided" });
    expect(said.textContent).toContain("This change is locked: a content control holds it. It can be decided in Word.");
    fireEvent.click(within(said).getByRole("button", { name: "Open in Word" }));
    await waitFor(() => expect(c.openWorkingInWord).toHaveBeenCalledTimes(1));
    // The way out the rail puts on a card it cannot decide is the same click.
    const card = render(<>{rail!.unresolvedAction}</>);
    fireEvent.click(within(card.container).getByRole("button", { name: "Open in Word" }));
    await waitFor(() => expect(c.openWorkingInWord).toHaveBeenCalledTimes(2));
    expect(c.openWorkingInWord).toHaveBeenLastCalledWith("p1");

    act(() => edit!());
    expect(screen.queryByRole("status", { name: "A change that could not be decided" })).toBeNull();
  });

  it("starts each document read from disk with nothing pending", async () => {
    render(<WorkingEditor project="p1" />);
    await waitFor(() => expect(rail?.editor).toBeTruthy());
    act(() => rail!.onPending!({ theirs: 1, undecidable: 0, authors: ["Other Side"], own: 0, comments: 0 }));
    expect(given.mode).toBe("suggesting");
    // The file changed outside the app with nothing unsaved: it is read again.
    c.workingDocumentStamp.mockResolvedValue({ status: "ok", data: "s2" });
    c.openWorkingDocument.mockResolvedValue(opened("s2"));
    await waitFor(() => expect(given.mode).toBe("edit"), { timeout: STAMP_EVERY_MS + 2000 });
  }, STAMP_EVERY_MS + 5000);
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
