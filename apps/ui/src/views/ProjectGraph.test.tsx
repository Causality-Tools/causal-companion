// S295: the project's graph over a stand-in for the core's feed. The panel that draws it is a stand-in too, which
// counts how often it is built: growing, settling and a failed read must never build it again.
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: { graphSlice: vi.fn(), graphGrowth: vi.fn(), causesToCheck: vi.fn(), answerCause: vi.fn() },
}));

const panel = vi.hoisted(() => ({ built: 0 }));
vi.mock("./GraphPanel", async () => {
  const { useEffect } = await import("react");
  type Handed = { slice: { nodes: { id: string }[]; edges: { id: string; evidence?: unknown[] }[] }; hidden: number; growing: boolean; onSelectNode: (id: string) => void };
  return {
    GraphPanel: ({ slice, hidden, growing, onSelectNode }: Handed) => {
      useEffect(() => {
        panel.built += 1;
      }, []);
      return (
        <div>
          <p>{`${slice.nodes.length} things, ${slice.edges.length} links, ${hidden} not shown, ${growing ? "growing" : "still"}`}</p>
          <p>{`evidence: ${slice.edges.map((e) => (e.evidence ? e.evidence.length : "unread")).join(" ")}`}</p>
          <button type="button" onClick={() => onSelectNode("n0")}>
            Choose the first thing
          </button>
        </div>
      );
    },
  };
});

import { commands } from "../bindings";
import { ProjectGraph } from "./ProjectGraph";

const things = (from: number, to: number) => Array.from({ length: to - from }, (_, i) => ({ id: `n${from + i}`, label: `Thing ${from + i}`, kind: "person" }));
const link = (a: number, b: number) => ({ id: `n${a}|KNOWS|n${b}`, from: `n${a}`, to: `n${b}`, kind: "KNOWS", reason: "they wrote to each other" });
const grown = (over: object) => ({ status: "ok" as const, data: { nodes: [], edges: [], goneNodes: [], goneEdges: [], newest: 0, more: false, restart: false, hidden: 0, ...over } });
const stored = (edges: object[]) => ({ status: "ok" as const, data: { nodes: [], edges } });
const nothing = () => undefined;
const long = { timeout: 3000 };

beforeEach(() => {
  vi.resetAllMocks();
  panel.built = 0;
  vi.mocked(commands.graphSlice).mockResolvedValue(stored([]) as never);
  vi.mocked(commands.causesToCheck).mockResolvedValue({ status: "ok", data: [] } as never);
});

describe("the project's graph over the core's feed (S295)", () => {
  it("replays the graph from nothing as it opens, read after read, then reads its evidence from the stored graph", async () => {
    vi.mocked(commands.graphGrowth)
      .mockResolvedValueOnce(grown({ nodes: things(0, 2), newest: 2, more: true }) as never)
      .mockResolvedValueOnce(grown({ nodes: things(2, 3), edges: [link(0, 1)], newest: 4 }) as never);
    vi.mocked(commands.graphSlice).mockResolvedValue(stored([{ ...link(0, 1), evidence: [{ doc: "doc-1", start: 0, end: 4, snippet: "Dear" }] }]) as never);
    render(<ProjectGraph project="p1" onOpenEvidence={nothing} />);
    expect(screen.getByText("Loading the graph…")).toBeTruthy();
    expect(await screen.findByText("3 things, 1 links, 0 not shown, still")).toBeTruthy();
    expect(screen.getByText("evidence: 1")).toBeTruthy();
    expect(vi.mocked(commands.graphGrowth).mock.calls).toEqual([["p1", 0], ["p1", 2]]);
    expect(commands.graphSlice).toHaveBeenCalledWith("p1", null, 500);
    // With no map running the feed is not read again.
    await new Promise((done) => setTimeout(done, 600));
    expect(commands.graphGrowth).toHaveBeenCalledTimes(2);
  });

  it("adds what a running map stores on a short beat, and settles on the stored graph as the map ends, never built again and never Loading", async () => {
    const feed = vi.mocked(commands.graphGrowth);
    feed.mockResolvedValue(grown({ newest: 0 }) as never);
    const { rerender } = render(<ProjectGraph project="p1" onOpenEvidence={nothing} />);
    expect(await screen.findByText("0 things, 0 links, 0 not shown, still")).toBeTruthy();
    // A map starts: each beat asks from the last change it holds.
    feed.mockResolvedValueOnce(grown({ nodes: things(0, 2), edges: [link(0, 1)], newest: 3 }) as never);
    feed.mockResolvedValue(grown({ newest: 3 }) as never);
    rerender(<ProjectGraph project="p1" onOpenEvidence={nothing} mapping />);
    expect(await screen.findByText("2 things, 1 links, 0 not shown, growing")).toBeTruthy();
    expect(screen.getByText("evidence: unread")).toBeTruthy();
    await waitFor(() => expect(feed).toHaveBeenLastCalledWith("p1", 3), long);
    feed.mockResolvedValueOnce(grown({ nodes: things(2, 5), edges: [link(1, 2)], newest: 8 }) as never);
    feed.mockResolvedValue(grown({ newest: 8 }) as never);
    expect(await screen.findByText("5 things, 2 links, 0 not shown, growing", {}, long)).toBeTruthy();
    expect(commands.graphSlice).not.toHaveBeenCalled();
    // The map ends: one more read of the feed, then the stored graph for the evidence the feed does not carry.
    const before = feed.mock.calls.length;
    feed.mockResolvedValueOnce(grown({ nodes: things(5, 6), newest: 9 }) as never);
    feed.mockResolvedValue(grown({ newest: 9 }) as never);
    vi.mocked(commands.graphSlice).mockResolvedValue(stored([{ ...link(0, 1), evidence: [] }, { ...link(1, 2), evidence: [{ doc: "doc-2", start: 1, end: 3, snippet: "ear" }] }]) as never);
    rerender(<ProjectGraph project="p1" onOpenEvidence={nothing} />);
    expect(await screen.findByText("6 things, 2 links, 0 not shown, still")).toBeTruthy();
    expect(await screen.findByText("evidence: 0 1")).toBeTruthy();
    expect(feed.mock.calls.length).toBeGreaterThan(before);
    expect(screen.queryByText("Loading the graph…")).toBeNull();
    expect(panel.built).toBe(1);
  });

  it("shows a read that failed, leaves the graph as it was, tries again, and takes the notice away when a read succeeds", async () => {
    const feed = vi.mocked(commands.graphGrowth);
    feed.mockResolvedValueOnce(grown({ nodes: things(0, 2), newest: 2 }) as never);
    const { rerender } = render(<ProjectGraph project="p1" onOpenEvidence={nothing} />);
    expect(await screen.findByText("2 things, 0 links, 0 not shown, still")).toBeTruthy();
    const failed = { status: "error" as const, error: { problem: "store/busy", message: "The project's file could not be read just now.", nextStep: "It is tried again by itself." } };
    feed.mockResolvedValue(failed as never);
    rerender(<ProjectGraph project="p1" onOpenEvidence={nothing} mapping />);
    expect((await screen.findByRole("alert")).textContent).toContain("The project's file could not be read just now.");
    expect(screen.getByText("2 things, 0 links, 0 not shown, growing")).toBeTruthy();
    const tried = feed.mock.calls.length;
    await waitFor(() => expect(feed.mock.calls.length).toBeGreaterThan(tried), long);
    expect(feed).toHaveBeenLastCalledWith("p1", 2);
    feed.mockResolvedValue(grown({ nodes: things(2, 3), newest: 3 }) as never);
    expect(await screen.findByText("3 things, 0 links, 0 not shown, growing", {}, long)).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(panel.built).toBe(1);
  });

  it("says so in place of the graph when the first read fails", async () => {
    vi.mocked(commands.graphGrowth).mockResolvedValue({ status: "error", error: { problem: "app/no-project", message: "That project is not in your list any more.", nextStep: "Choose another." } } as never);
    render(<ProjectGraph project="gone" onOpenEvidence={nothing} />);
    expect((await screen.findByRole("alert")).textContent).toContain("That project is not in your list any more.");
    expect(screen.queryByText("Loading the graph…")).toBeNull();
    expect(panel.built).toBe(0);
  });

  it("is built once more, from nothing, when the core says to start again", async () => {
    const feed = vi.mocked(commands.graphGrowth);
    feed.mockResolvedValueOnce(grown({ nodes: things(0, 4), newest: 40 }) as never);
    const { rerender } = render(<ProjectGraph project="p1" onOpenEvidence={nothing} />);
    expect(await screen.findByText("4 things, 0 links, 0 not shown, still")).toBeTruthy();
    feed.mockResolvedValueOnce(grown({ restart: true, nodes: things(0, 1), newest: 1 }) as never);
    feed.mockResolvedValue(grown({ newest: 1 }) as never);
    rerender(<ProjectGraph project="p1" onOpenEvidence={nothing} mapping />);
    expect(await screen.findByText("1 things, 0 links, 0 not shown, growing")).toBeTruthy();
    await waitFor(() => expect(feed).toHaveBeenLastCalledWith("p1", 1), long);
    expect(panel.built).toBe(2);
  });

  it("reads a chosen thing's evidence from the stored graph around it when the feed brought none", async () => {
    const feed = vi.mocked(commands.graphGrowth);
    feed.mockResolvedValue(grown({ newest: 0 }) as never);
    const { rerender } = render(<ProjectGraph project="p1" onOpenEvidence={nothing} />);
    await screen.findByText("0 things, 0 links, 0 not shown, still");
    feed.mockResolvedValueOnce(grown({ nodes: things(0, 2), edges: [link(0, 1)], newest: 3 }) as never);
    feed.mockResolvedValue(grown({ newest: 3 }) as never);
    rerender(<ProjectGraph project="p1" onOpenEvidence={nothing} mapping />);
    expect(await screen.findByText("evidence: unread")).toBeTruthy();
    vi.mocked(commands.graphSlice).mockResolvedValue(stored([{ ...link(0, 1), evidence: [{ doc: "doc-1", start: 0, end: 4, snippet: "Dear" }] }]) as never);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Choose the first thing" }));
    });
    expect(commands.graphSlice).toHaveBeenCalledWith("p1", "n0", 200);
    expect(await screen.findByText("evidence: 1")).toBeTruthy();
    // Read once: choosing it again asks for nothing.
    fireEvent.click(screen.getByRole("button", { name: "Choose the first thing" }));
    expect(commands.graphSlice).toHaveBeenCalledTimes(1);
    expect(panel.built).toBe(1);
  });

  it("says how many things are not shown by the core's count, and draws what the core hands it as a map ends (S301)", async () => {
    const feed = vi.mocked(commands.graphGrowth);
    feed.mockResolvedValue(grown({ newest: 0 }) as never);
    const { rerender } = render(<ProjectGraph project="p1" onOpenEvidence={nothing} />);
    expect(await screen.findByText("0 things, 0 links, 0 not shown, still")).toBeTruthy();
    feed.mockResolvedValueOnce(grown({ nodes: things(0, 3), newest: 5, hidden: 4 }) as never);
    feed.mockResolvedValue(grown({ newest: 5, hidden: 4 }) as never);
    rerender(<ProjectGraph project="p1" onOpenEvidence={nothing} mapping />);
    expect(await screen.findByText("3 things, 0 links, 4 not shown, growing")).toBeTruthy();
    // The map ends: the core has chosen afresh, taking one from view and bringing another in.
    feed.mockResolvedValue(grown({ goneNodes: ["n2"], nodes: things(7, 8), edges: [link(7, 0)], newest: 9, hidden: 4 }) as never);
    rerender(<ProjectGraph project="p1" onOpenEvidence={nothing} />);
    expect(await screen.findByText("3 things, 1 links, 4 not shown, still", {}, long)).toBeTruthy();
  });

  it("draws a cause the person says yes to as soon as they answer, with no map running (S428)", async () => {
    vi.mocked(commands.graphGrowth).mockResolvedValue(grown({ nodes: things(0, 2), newest: 2 }) as never);
    const waiting = { from: "n0", to: "n1", cause: "The flood", effect: "The delay", why: "System One is not sure enough of it.", quote: { doc: "d", start: 0, end: 4, snippet: "Dear" } };
    vi.mocked(commands.causesToCheck).mockResolvedValue({ status: "ok", data: [waiting] } as never);
    vi.mocked(commands.answerCause).mockResolvedValue({ status: "ok", data: [{ ...waiting, answer: true }] } as never);
    render(<ProjectGraph project="p1" onOpenEvidence={nothing} />);
    expect(await screen.findByText("2 things, 0 links, 0 not shown, still")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: /1 cause to check/ }));
    vi.mocked(commands.graphGrowth).mockResolvedValue(grown({ edges: [link(0, 1)], newest: 3 }) as never);
    fireEvent.click(screen.getByRole("button", { name: "It is a cause" }));
    expect(await screen.findByText("2 things, 1 links, 0 not shown, still")).toBeTruthy();
    expect(panel.built).toBe(1);
  });
});
