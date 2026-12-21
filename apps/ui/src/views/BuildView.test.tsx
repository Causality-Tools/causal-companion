// S297: the build view over stand-ins for the core's feed and the 3D scene. What the map says comes in as the
// status bar's own `MapRun`; the view draws it and the project's graph, and takes the window.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { JobFrame, QuestionAsked } from "../bindings";
import { slice } from "../fixtures/graph";

// The core's way of asking the person something: kept so a test can ask while the view is open.
const ask = vi.hoisted(() => ({ tell: null as ((e: { payload: unknown }) => void) | null }));
vi.mock("../bindings", () => ({
  commands: {
    causesToCheck: vi.fn(() => Promise.resolve({ status: "ok", data: [] })), graphGrowth: vi.fn(),
    graphSlice: vi.fn(),
    graphView: vi.fn(() => Promise.resolve({ status: "ok", data: { mode: "3d", layout: "gravity" } })),
    setGraphView: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    questionsWaiting: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    answerQuestion: vi.fn(() => Promise.resolve({ status: "ok", data: true })),
  },
  events: {
    questionAsked: {
      listen: vi.fn((cb: (e: { payload: unknown }) => void) => {
        ask.tell = cb;
        return Promise.resolve(() => undefined);
      }),
    },
  },
}));

// WebGL does not run under jsdom: the 3D view is a stand-in that says what it was handed, or cannot be drawn.
const three = vi.hoisted(() => ({ fail: null as string | null }));
vi.mock("./Graph3D", () => ({
  default: ({ slice: drawn, growing }: { slice: { nodes: unknown[]; edges: unknown[] }; growing?: boolean }) => {
    if (three.fail !== null) throw new Error(three.fail);
    return <p>{`The 3D stage: ${drawn.nodes.length} things, ${drawn.edges.length} links, ${growing ? "growing" : "still"}`}</p>;
  },
}));

import { commands } from "../bindings";
import { BuildView } from "./BuildView";
import type { MapDoing } from "./MapStatus";
import type { MapRun } from "./MapJob";
import { QuestionTakeover } from "./Question";

const started: JobFrame = { kind: "started", job: 7, words: "mapping Demo", total: 13 };
const reading: MapDoing = {
  kind: "doing",
  step: "reading",
  words: "Reading the documents",
  reading: ["07-fire-safety-inspection.pdf", "08-display-cases-furnace-failure.eml"],
  things: 1204,
  links: 1,
  counted: { done: 3, total: 13 },
};
const joining: MapDoing = { kind: "doing", step: "joining", words: "Joining the same events", reading: [], things: 40, links: 31 };

const stop = vi.fn();
const close = vi.fn();
const nothing = () => undefined;
function view(run: Partial<MapRun>, mapping = true) {
  return (
    <BuildView project="p1" name="Demo" run={{ frame: started, doing: null, stop, ...run }} mapping={mapping} onClose={close} onOpenEvidence={nothing} />
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  three.fail = null;
  ask.tell = null;
  vi.mocked(commands.graphGrowth).mockResolvedValue({
    status: "ok",
    data: { nodes: slice.nodes, edges: slice.edges.map(({ evidence: _, ...e }) => e), goneNodes: [], goneEdges: [], newest: 9, more: false, restart: false, hidden: 0 },
  } as never);
  vi.mocked(commands.graphSlice).mockResolvedValue({ status: "ok", data: slice } as never);
});
afterEach(cleanup);

describe("the build view (S297)", () => {
  it("shows the graph growing on its stage under a strip with the step, the document being read and the counts (criterion 1)", async () => {
    const { rerender } = render(view({ doing: reading }));
    const dialog = screen.getByRole("dialog", { name: "The map of Demo" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(within(dialog).getByRole("heading", { name: "Demo" })).toBeTruthy();
    expect(within(dialog).getByText("Mapping the folder")).toBeTruthy();
    // The step in the core's words, and how far it has got, as a count and as a bar.
    expect(within(dialog).getByText("Reading the documents")).toBeTruthy();
    expect(within(dialog).getByText("3 of 13")).toBeTruthy();
    const bar = within(dialog).getByRole("progressbar", { name: "Reading the documents" });
    expect([bar.getAttribute("aria-valuenow"), bar.getAttribute("aria-valuemax")]).toEqual(["3", "13"]);
    // The document begun last, the others counted, all of them in its title: the first begun can stand for a
    // minute and more while others come and go (round 2's look).
    const name = within(dialog).getByText("08-display-cases-furnace-failure.eml and 1 more");
    expect(name.getAttribute("title")).toBe("07-fire-safety-inspection.pdf, 08-display-cases-furnace-failure.eml");
    // The counts are the core's, said as it counts them.
    const counts = within(dialog).getByRole("group", { name: "So far" });
    expect([...counts.querySelectorAll("p")].map((p) => p.textContent)).toEqual(["1,204 things", "1 link"]);
    // The graph is the project's, read from the core's feed and growing while the map runs.
    expect(await within(dialog).findByText("The 3D stage: 5 things, 4 links, growing")).toBeTruthy();
    expect(commands.graphGrowth).toHaveBeenCalledWith("p1", 0);

    // A step that cannot be counted has a bar that only moves, and no document.
    rerender(view({ doing: joining }));
    expect(within(dialog).getByText("Joining the same events")).toBeTruthy();
    expect(within(dialog).getByRole("progressbar", { name: "Joining the same events" }).hasAttribute("aria-valuenow")).toBe(false);
    expect(within(dialog).queryByText(/and 1 more/)).toBeNull();
    // The feed was read on, never from nothing again: the view was not built again.
    expect(vi.mocked(commands.graphGrowth).mock.calls.filter(([, since]) => since === 0)).toHaveLength(1);
  });

  it("says a map that has not yet said what it is doing is starting", () => {
    render(view({ frame: null }, false));
    expect(screen.getByText("Starting the map")).toBeTruthy();
    expect(screen.queryByRole("group", { name: "So far" })).toBeNull();
  });

  it("has Stop, which stops the map and says so, and Carry on working, which closes the view; Escape is Carry on working (criterion 1)", () => {
    render(view({ doing: reading }));
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(stop).toHaveBeenCalledTimes(1);
    // The map stops at its next step: until it has, Stop cannot be pressed twice.
    expect((screen.getByRole("button", { name: "Stopping…" }) as HTMLButtonElement).disabled).toBe(true);
    expect(close).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Carry on working" }));
    expect(close).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(close).toHaveBeenCalledTimes(2);
    // Closing the view never stops the map.
    expect(stop).toHaveBeenCalledTimes(1);
  });

  it("lets nothing behind it be clicked or typed into, and gives the window back when it closes (criterion 1)", () => {
    const window_ = (open: boolean) => (
      <div>
        <header data-testid="behind">
          <input aria-label="Behind" />
        </header>
        <footer data-testid="status" />
        {open ? view({ doing: reading }) : null}
      </div>
    );
    const { rerender } = render(window_(true));
    const dialog = screen.getByRole("dialog", { name: "The map of Demo" });
    // What is behind is inert: the browser gives it no click, no key and no place in the tab order.
    expect(screen.getByTestId("behind").hasAttribute("inert")).toBe(true);
    expect(screen.getByTestId("status").hasAttribute("inert")).toBe(true);
    // The keyboard starts in the view, and is brought back should it ever land behind it.
    expect(document.activeElement).toBe(dialog);
    act(() => screen.getByLabelText("Behind").focus());
    expect(document.activeElement).toBe(dialog);

    rerender(window_(false));
    expect(screen.getByTestId("behind").hasAttribute("inert")).toBe(false);
    expect(screen.getByTestId("status").hasAttribute("inert")).toBe(false);
    act(() => screen.getByLabelText("Behind").focus());
    expect(document.activeElement).toBe(screen.getByLabelText("Behind"));
  });

  it("has an ask of the app show above it and still wait: the ask keeps the keyboard and Escape, and the view stays (criterion 4)", async () => {
    // As the window lays them out: the ask comes after the view, so it is drawn over it.
    render(
      <div>
        <footer data-testid="status" />
        {view({ doing: reading })}
        <QuestionTakeover />
      </div>,
    );
    await waitFor(() => expect(ask.tell).not.toBeNull());
    const dialog = screen.getByRole("dialog", { name: "The map of Demo" });
    const deletion: QuestionAsked = {
      id: 7,
      title: "Delete Demo?",
      words: "Its file and everything mapped from it go.",
      choices: [
        { key: "Cancel", words: "Cancel", kind: "plain" },
        { key: "Delete", words: "Delete", kind: "danger" },
      ],
      cancel: "Cancel",
    };
    act(() => ask.tell?.({ payload: deletion }));
    const asked = screen.getByRole("alertdialog", { name: "Delete Demo?" });
    expect(dialog.compareDocumentPosition(asked) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // The ask is not made inert with what is behind the view, and its safe choice has the keyboard.
    expect(asked.closest("[inert]")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Cancel" }));
    // It waits: the map's frames go on arriving and nothing answers it.
    expect(commands.answerQuestion).not.toHaveBeenCalled();
    // Escape is the ask's, the choice that changes nothing; the view is still there behind it.
    fireEvent.keyDown(screen.getByRole("button", { name: "Cancel" }), { key: "Escape" });
    expect(commands.answerQuestion).toHaveBeenCalledWith(7, "Cancel");
    expect(close).not.toHaveBeenCalled();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByRole("dialog", { name: "The map of Demo" })).toBeTruthy();
    // With the ask answered, Escape is Carry on working again.
    fireEvent.keyDown(window, { key: "Escape" });
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("leaves Escape and the keyboard to what is laid over it (criterion 4)", () => {
    render(
      <div>
        {view({ doing: reading })}
        <div role="alertdialog" aria-label="An ask of the app">
          <button type="button">Cancel</button>
        </div>
      </div>,
    );
    act(() => screen.getByRole("button", { name: "Cancel" }).focus());
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("alertdialog").hasAttribute("inert")).toBe(false);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(close).not.toHaveBeenCalled();
  });

  it("says what was built in one short line when the map ends, and stays with the finished graph until closed (criterion 3)", async () => {
    const { rerender } = render(view({ doing: reading }));
    expect(await screen.findByText("The 3D stage: 5 things, 4 links, growing")).toBeTruthy();
    const finished: JobFrame = {
      kind: "finished",
      short: "Mapped Demo: 13 documents, 1,204 things, 1 link.",
      words: "Mapped Demo: 13 files seen, 13 read, and a long account of each part that was extracted.",
      notes: ["scan.pdf: no text could be read; it may be a scan."],
    };
    rerender(view({ frame: finished, doing: reading }, false));
    const dialog = screen.getByRole("dialog", { name: "The map of Demo" });
    expect(within(dialog).getByText("The map is built")).toBeTruthy();
    expect(within(dialog).getByRole("status").textContent).toBe("Mapped Demo: 13 documents, 1,204 things, 1 link.");
    expect(within(dialog).queryByText(/a long account/)).toBeNull();
    // The line is the map's account of what was built: the running counts do not stand beside it.
    expect(within(dialog).queryByRole("group", { name: "So far" })).toBeNull();
    // The graph stays as it stands, settled; the step, its bar, Stop and Carry on working are gone.
    expect(await within(dialog).findByText("The 3D stage: 5 things, 4 links, still")).toBeTruthy();
    expect(within(dialog).queryByRole("progressbar")).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Stop" })).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Carry on working" })).toBeNull();
    expect(close).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(close).toHaveBeenCalledTimes(1);

    // A map with no short line says its own words.
    rerender(view({ frame: { kind: "finished", words: "Mapped Demo: 13 files seen, 13 read." } }, false));
    expect(within(dialog).getByRole("status").textContent).toBe("Mapped Demo: 13 files seen, 13 read.");
  });

  it("says what a stopped map kept (criterion 5)", () => {
    const words = "Stopped: 4 of 13 documents read. What was extracted is kept; update the map to go on.";
    const { rerender } = render(view({ frame: { kind: "stopped", done: 4, total: 13, words }, doing: reading }, false));
    expect(screen.getByText("The map was stopped")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe(words);
    expect(screen.getByRole("button", { name: "Close" })).toBeTruthy();
    // A map started again is running, whatever the last one said.
    rerender(view({ frame: { kind: "stopped", done: 4, total: 13, words }, doing: null }, true));
    expect(screen.getByText("Starting the map")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
  });

  it("shows a failed map's failure with what to do next (criterion 5)", () => {
    const failure = {
      problem: "models/none-for-extraction",
      message: "The map failed while choosing what to read: no model is set up to read documents.",
      nextStep: "Add a host in Settings under Models, then map the folder again.",
    };
    render(view({ frame: { kind: "failed", failure }, doing: null }, false));
    const dialog = screen.getByRole("dialog", { name: "The map of Demo" });
    expect(within(dialog).getByText("The map failed")).toBeTruthy();
    const alert = within(dialog).getByRole("alert");
    expect(alert.textContent).toBe(`${failure.message}${failure.nextStep}`);
    expect(within(dialog).getByRole("button", { name: "Close" })).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: "Stop" })).toBeNull();
  });

  it("says Map again was not started, not that the map failed, where it was refused before anything went (S486)", () => {
    for (const problem of ["app/no-deep-mapper", "app/question-running"]) {
      const failure = {
        problem,
        message: "Map again was not started while a question is being answered. What the map made is kept.",
        nextStep: "Map again once the answer has ended.",
      };
      const { unmount } = render(view({ frame: { kind: "failed", failure }, doing: null }, false));
      const dialog = screen.getByRole("dialog", { name: "The map of Demo" });
      expect(within(dialog).getByText("Map again was not started")).toBeTruthy();
      expect(within(dialog).queryByText("The map failed")).toBeNull();
      expect(within(dialog).getByRole("alert").textContent).toBe(`${failure.message}${failure.nextStep}`);
      unmount();
    }
  });

  it("shows the 2D graph where 3D cannot be drawn (criterion 5)", async () => {
    three.fail = "Error creating WebGL context";
    const errors = vi.spyOn(console, "error").mockImplementation(nothing);
    render(view({ doing: reading }));
    const dialog = screen.getByRole("dialog", { name: "The map of Demo" });
    expect((await within(dialog).findByText(/The 3D view cannot be drawn on this computer/)).textContent).toContain("The graph is shown in 2D instead.");
    expect(within(dialog).getByRole("button", { name: "The Director, person" })).toBeTruthy();
    // The strip is as it was: the map is still told.
    expect(within(dialog).getByText("Reading the documents")).toBeTruthy();
    errors.mockRestore();
  });

  it("has room beside the graph for the Wiki as it is written", () => {
    render(
      <BuildView project="p1" name="Demo" run={{ frame: started, doing: reading, stop }} mapping onClose={close} onOpenEvidence={nothing} wiki={<p>Writing page 4 of 19</p>} />,
    );
    expect(within(screen.getByRole("complementary", { name: "Wiki" })).getByText("Writing page 4 of 19")).toBeTruthy();
  });
});

describe("a map that had no model to read with (S422)", () => {
  const waits: JobFrame = { kind: "finished", words: "Mapped Demo: 13 files seen. No model is set up that may read it.", needsModels: true };
  const shown = (ready: boolean, setUp = vi.fn(), mapNow = vi.fn()) => (
    <BuildView project="p1" name="Demo" run={{ frame: waits, doing: null, stop }} mapping={false} onClose={close} onOpenEvidence={nothing} models={{ ready, setUp, mapNow }} />
  );

  it("never says the map is built: it offers the models, then the map once they are there", async () => {
    const [setUp, mapNow] = [vi.fn(), vi.fn()];
    const { rerender } = render(shown(false, setUp, mapNow));
    expect(await screen.findByText("Waiting for a model")).toBeTruthy();
    expect(screen.queryByText("The map is built")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Set up models…" }));
    expect(setUp).toHaveBeenCalled();
    rerender(shown(true, setUp, mapNow));
    fireEvent.click(screen.getByRole("button", { name: "Map it now" }));
    expect(mapNow).toHaveBeenCalled();
  });
});
