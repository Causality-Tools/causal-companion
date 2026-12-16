import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { TurnFrame } from "../bindings";
import { slice, work } from "../fixtures/graph";
import { isCause } from "./stageGraph";

const kept = vi.hoisted(() => ({ choice: { mode: "2d", layout: "gravity" } }));
vi.mock("../bindings", async () => {
  const { work } = await import("../fixtures/graph");
  return {
    commands: {
      graphView: vi.fn(() => Promise.resolve({ status: "ok", data: kept.choice })),
      setGraphView: vi.fn((_: string, choice: { mode: string; layout: string }) => {
        kept.choice = choice;
        return Promise.resolve({ status: "ok", data: null });
      }),
      workGraph: vi.fn(() => Promise.resolve({ status: "ok", data: work })),
    },
  };
});
import { commands } from "../bindings";
import { GraphPanel } from "./GraphPanel";
import { GraphView, placeNames } from "./GraphView";
import { StepList } from "./StepList";
import { Thread, type TurnView } from "./Thread";

function motion(reduce: boolean) {
  vi.stubGlobal("matchMedia", (q: string) => ({ matches: reduce && q.includes("reduce"), media: q }));
}

afterEach(() => vi.unstubAllGlobals());

describe("the 2D graph", () => {
  it("says there is no graph yet when the slice is empty", () => {
    render(<GraphView slice={{ nodes: [], edges: [] }} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(screen.getByText("No graph yet")).toBeTruthy();
  });

  it("labels the nodes and names their kinds", () => {
    motion(true);
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(screen.getByText("The Director")).toBeTruthy();
    expect(screen.getByRole("button", { name: "The Director, person" })).toBeTruthy();
    const kinds = screen.getByRole("list", { name: "Kinds" });
    expect(kinds.textContent).toBe("DocumentEventPersonCause");
  });

  it("draws a cause apart from a link that only says who, when or where (S428)", () => {
    motion(true);
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    const drawn = (name: string) => screen.getByRole("button", { name }).getAttribute("class");
    expect(drawn("Cover not confirmed caused Opening postponed")).toBe("edge cause");
    expect(drawn("The Director decided Opening postponed")).toBe("edge");
    expect(["CAUSED", "CONTRIBUTED_TO", "contributed to"].every(isCause)).toBe(true);
    expect(["ON_DATE", "DECIDED", "PRECEDED", "SAME_AS"].some(isCause)).toBe(false);
  });

  it("shows a connection's reason when it is selected, and sends the choice back", () => {
    motion(true);
    const onSelectEdge = vi.fn();
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={onSelectEdge} onOpenEvidence={vi.fn()} />);
    expect(screen.queryByText("Why: her email of 14 March says she decided to move the opening")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "The Director decided Opening postponed" }));
    expect(screen.getByText("Why: her email of 14 March says she decided to move the opening")).toBeTruthy();
    expect(onSelectEdge).toHaveBeenCalledWith("e1");
  });

  it("gives each connection its reason on hover", () => {
    motion(true);
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    const edge = screen.getByRole("button", { name: "Cover not confirmed caused Opening postponed" });
    expect(edge.querySelector("title")?.textContent).toBe(
      "Cover not confirmed caused Opening postponed: the minutes give the missing cover as the reason for the delay",
    );
  });

  it("shows a node's connections with their reasons when it is chosen, by mouse or keyboard", () => {
    motion(true);
    const onSelectNode = vi.fn();
    render(<GraphView slice={slice} onSelectNode={onSelectNode} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    fireEvent.keyDown(screen.getByRole("button", { name: "Opening postponed, event" }), { key: "Enter" });
    expect(onSelectNode).toHaveBeenCalledWith("n2");
    const detail = screen.getByRole("heading", { name: "Opening postponed" }).parentElement as HTMLElement;
    expect(within(detail).getByText("Why: the board voted to accept the new date")).toBeTruthy();
    expect(within(detail).getByText("The Director decided Opening postponed")).toBeTruthy();
    expect(within(detail).queryByText(/the minutes are the record/)).toBeNull();
  });

  it("settles without moving under reduced motion", async () => {
    motion(true);
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    const node = screen.getByRole("button", { name: "The Director, person" });
    const first = node.getAttribute("transform");
    expect(first).not.toBe("translate(0.0 0.0)");
    await new Promise((r) => setTimeout(r, 80));
    expect(node.getAttribute("transform")).toBe(first);
  });

  it("grows into place when motion is allowed", async () => {
    motion(false);
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    const node = screen.getByRole("button", { name: "The Director, person" });
    const first = node.getAttribute("transform");
    await act(() => new Promise((r) => setTimeout(r, 120)));
    expect(node.getAttribute("transform")).not.toBe(first);
  });
});

describe("the 2D graph's names", () => {
  const room = { w: 300, h: 200 };
  it("keeps every name inside the room, clear of the others and of other circles, the chosen one first", () => {
    const circles = [
      { id: "a", x: 140, y: 0, r: 8 },
      { id: "b", x: 0, y: 0, r: 10 },
      { id: "c", x: 30, y: 0, r: 10 },
      { id: "d", x: 0, y: 20, r: 6 },
    ];
    const got = placeNames(
      [
        { id: "b", label: "Chosen thing", must: true },
        { id: "a", label: "Edge name" },
        { id: "c", label: "Its neighbour" },
        { id: "d", label: "Another neighbour below" },
      ],
      circles,
      room,
    );
    expect(got[0].id).toBe("b");
    // At the right edge the name goes to the left of its circle, never off the room.
    expect(got.find((n) => n.id === "a")?.anchor).toBe("end");
    for (const n of got) {
      const w = n.words.length * 12 * 0.56 + 4;
      const left = n.anchor === "start" ? n.x : n.anchor === "end" ? n.x - w : n.x - w / 2;
      expect(left).toBeGreaterThanOrEqual(-room.w / 2);
      expect(left + w).toBeLessThanOrEqual(room.w / 2);
    }
  });

  it("leaves out a name with no clear place rather than draw it over another", () => {
    const circles = [
      { id: "a", x: -10, y: 0, r: 4 },
      { id: "b", x: 10, y: 0, r: 4 },
    ];
    const names = (must: boolean) => [{ id: "a", label: "Abcdefgh", must }, { id: "b", label: "Abcdefgh" }];
    expect(placeNames(names(false), circles, { w: 120, h: 40 })).toEqual([]);
    expect(placeNames(names(true), circles, { w: 120, h: 40 }).map((n) => n.id)).toEqual(["a"]);
  });

  it("shortens a long name", () => {
    const got = placeNames([{ id: "a", label: "x".repeat(60), must: true }], [{ id: "a", x: -100, y: 0, r: 5 }], { w: 400, h: 100 });
    expect(got[0].words.endsWith("…")).toBe(true);
    expect(got[0].words.length).toBeLessThanOrEqual(34);
  });
});

describe("a connection's evidence", () => {
  it("lists the spans of a selected connection, each opening its document", () => {
    motion(true);
    const onOpenEvidence = vi.fn();
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={onOpenEvidence} />);
    fireEvent.click(screen.getByRole("button", { name: "The Director decided Opening postponed" }));
    expect(screen.getByText("I have decided we will move the opening to June")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Email from the Director, 14 March.eml, the cited passage" }));
    expect(onOpenEvidence).toHaveBeenCalledWith(slice.edges[0].evidence?.[0]);
  });

  it("says when a connection has no evidence span", () => {
    motion(true);
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Board meeting, 14 March agreed Opening postponed" }));
    expect(screen.getByText("No evidence span: drawn from its reason only.")).toBeTruthy();
  });

  it("shows evidence under a chosen node's connections too", () => {
    motion(true);
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "The Director, person" }));
    expect(screen.getByRole("button", { name: "Email from the Director, 14 March.eml, the cited passage" })).toBeTruthy();
  });
});

describe("the work view (S061)", () => {
  const draw = (onOpenStep = vi.fn()) =>
    render(
      <GraphView slice={slice} work={work} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} onOpenStep={onOpenStep} />,
    );

  it("draws the agent's steps and decisions in their own style over the map, with what they used", () => {
    motion(true);
    draw();
    const step = screen.getByRole("button", { name: "Look up (step 2), step" });
    expect(step.getAttribute("class")).toBe("work-node work-step");
    expect(step.querySelector("rect")).toBeTruthy();
    expect(screen.getByRole("button", { name: "System One chose answer, decision" }).getAttribute("class")).toBe(
      "work-node work-decision",
    );
    // A thing a step used that the map's own slice left out is drawn too.
    expect(screen.getByRole("button", { name: "The Registrar, person" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "The Director, person" })).toBeTruthy();
    const legend = screen.getByRole("list", { name: "Kinds" });
    expect(legend.textContent).toBe("DocumentEventPersonCauseStepDecision");
    expect(screen.getByText("The work of the newest runs is drawn; 2 older runs are not.")).toBeTruthy();
  });

  it("draws each USED edge into the map, to a thing or a link, and a quoted source nowhere", () => {
    motion(true);
    draw();
    expect(screen.getByRole("button", { name: "Look up (step 2) used The Director" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Look up (step 2) used The Registrar" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Look up (step 2) used The Director decided Opening postponed" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Look up (step 2) used a quoted source" })).toBeNull();
  });

  it("shows an edge's reason when it is chosen, and on hover", () => {
    motion(true);
    draw();
    const edge = screen.getByRole("button", { name: "Look up (step 2) used The Director" });
    expect(edge.querySelector("title")?.textContent).toBe("Look up (step 2) used The Director: the lookup showed her");
    fireEvent.click(edge);
    expect(screen.getByRole("heading", { name: "Look up (step 2) used The Director" })).toBeTruthy();
    expect(screen.getByText("Why: the lookup showed her")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Plan (step 1) came from System One chose answer" }));
    expect(screen.getByText("Why: the route came from it")).toBeTruthy();
  });

  it("shows a chosen step's reason and every edge with its reason, the quoted source among them", () => {
    motion(true);
    draw();
    fireEvent.keyDown(screen.getByRole("button", { name: "Look up (step 2), step" }), { key: "Enter" });
    const detail = screen.getByRole("heading", { name: "Look up (step 2)" }).parentElement as HTMLElement;
    expect(within(detail).getByText("Why: check who decided")).toBeTruthy();
    expect(within(detail).getByText("Plan (step 1) led to Look up (step 2)")).toBeTruthy();
    expect(within(detail).getByText("Look up (step 2) used a quoted source")).toBeTruthy();
    expect(within(detail).getByText("Why: the answer quotes it")).toBeTruthy();
  });

  it("opens a step at its place in its turn's step list; a decision has no place there", () => {
    motion(true);
    const onOpenStep = vi.fn();
    draw(onOpenStep);
    fireEvent.click(screen.getByRole("button", { name: "Look up (step 2), step" }));
    fireEvent.click(screen.getByRole("button", { name: "Show in the step list" }));
    expect(onOpenStep).toHaveBeenCalledWith("ask-1", 2);
    fireEvent.click(screen.getByRole("button", { name: "System One chose answer, decision" }));
    expect(screen.queryByRole("button", { name: "Show in the step list" })).toBeNull();
  });

  it("says when no work is recorded yet", () => {
    motion(true);
    render(
      <GraphView
        slice={slice}
        work={{ nodes: [], edges: [], used: { nodes: [], edges: [] }, runsLeftOut: 0 }}
        onSelectNode={vi.fn()}
        onSelectEdge={vi.fn()}
        onOpenEvidence={vi.fn()}
      />,
    );
    expect(screen.getByText("No work recorded yet: ask a question and its steps are drawn here.")).toBeTruthy();
  });
});

describe("the Work toggle (S061)", () => {
  it("switches to the work view from the core, keeps it for the project, and opens on it", async () => {
    motion(true);
    kept.choice = { mode: "2d", layout: "gravity" };
    const first = render(
      <GraphPanel slice={slice} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />,
    );
    expect(screen.queryByRole("button", { name: "Look up (step 2), step" })).toBeNull();
    // The kept choice is read first, as the panel opens.
    await act(() => Promise.resolve());
    fireEvent.click(screen.getByRole("button", { name: "Work" }));
    expect(await screen.findByRole("button", { name: "Look up (step 2), step" })).toBeTruthy();
    expect(commands.workGraph).toHaveBeenCalledWith("p1");
    expect(screen.getByRole("button", { name: "Work" }).getAttribute("aria-pressed")).toBe("true");
    expect(kept.choice).toEqual({ mode: "work", layout: "gravity" });
    first.unmount();
    render(<GraphPanel slice={slice} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(await screen.findByRole("button", { name: "Look up (step 2), step" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "2D" }));
    expect(screen.queryByRole("button", { name: "Look up (step 2), step" })).toBeNull();
    await waitFor(() => expect(kept.choice).toEqual({ mode: "2d", layout: "gravity" }));
  });

  it("shows the work view's failure in place", async () => {
    motion(true);
    kept.choice = { mode: "work", layout: "gravity" };
    vi.mocked(commands.workGraph).mockResolvedValueOnce({
      status: "error",
      error: { problem: "graph/unreadable", message: "The agent's work could not be read.", nextStep: "Try again." },
    });
    render(<GraphPanel slice={slice} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect((await screen.findByRole("alert")).textContent).toContain("The agent's work could not be read.");
    kept.choice = { mode: "2d", layout: "gravity" };
  });
});

describe("a step opened from the work view (S061)", () => {
  const frames: TurnFrame[] = [
    { kind: "stepStarted", step: 1, words: "Planning", role: "planner" },
    { kind: "stepStarted", step: 2, words: "Looking up who decided", role: null },
    { kind: "outcome", ending: "delivered", words: "Answered." },
  ] as TurnFrame[];

  it("opens the folded step list and marks the step", () => {
    const { container } = render(<StepList frames={frames} openAt={{ step: 2, n: 1 }} />);
    expect((container.querySelector("details.steps") as HTMLDetailsElement).open).toBe(true);
    const marked = container.querySelector('[aria-current="step"]') as HTMLElement;
    expect(marked.textContent).toContain("Looking up who decided");
    expect(marked.className).toBe("step opened");
    const closed = render(<StepList frames={frames} />);
    expect((closed.container.querySelector("details.steps") as HTMLDetailsElement).open).toBe(false);
  });

  it("says when the step is not in the list, as for a turn reopened with the chat", () => {
    render(<StepList frames={[]} openAt={{ step: 2, n: 1 }} />);
    expect(screen.getByRole("status").textContent).toBe(
      "Step 2 is not in this list: a turn's steps are listed as it runs, and not kept once the chat is reopened.",
    );
  });

  it("opens it in the turn whose answer is of that run, and in no other", () => {
    const answer = (run: string) => ({
      run,
      claims: [],
      caveats: [],
      verification: { verified: true, supported: 0, unsupported: 0 },
    });
    const turns: TurnView[] = [
      { question: "Who decided?", frames, answer: answer("ask-0") },
      { question: "Why did it move?", frames, answer: answer("ask-1") },
    ];
    const { container } = render(
      <Thread
        turns={turns}
        onOpenCitation={vi.fn()}
        onAskAgainInFull={vi.fn()}
        onApprove={vi.fn()}
        onDeny={vi.fn()}
        openStep={{ run: "ask-1", step: 2, n: 1 }}
      />,
    );
    const marked = container.querySelectorAll('[aria-current="step"]');
    expect(marked.length).toBe(1);
    expect(marked[0].closest("article")?.getAttribute("aria-label")).toBe("Turn: Why did it move?");
  });
});
