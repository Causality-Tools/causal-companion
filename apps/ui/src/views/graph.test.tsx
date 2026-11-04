import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { slice } from "../fixtures/graph";
import { GraphView } from "./GraphView";
import { SideTabs } from "./SideTabs";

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
    expect(kinds.textContent).toBe("documenteventperson");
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

describe("a connection's evidence", () => {
  it("lists the spans of a selected connection, each opening its document", () => {
    motion(true);
    const onOpenEvidence = vi.fn();
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={onOpenEvidence} />);
    fireEvent.click(screen.getByRole("button", { name: "The Director decided Opening postponed" }));
    expect(screen.getByText("I have decided we will move the opening to June")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Email from the Director, 14 March.eml, characters 88 to 141" }));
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
    expect(screen.getByRole("button", { name: "Email from the Director, 14 March.eml, characters 88 to 141" })).toBeTruthy();
  });
});

describe("the side panel's tabs", () => {
  it("offers the graph and the Codex, marking the open one", () => {
    const onTab = vi.fn();
    render(<SideTabs tab="graph" onTab={onTab} />);
    expect(screen.getByRole("tab", { name: "Graph" }).getAttribute("aria-selected")).toBe("true");
    fireEvent.click(screen.getByRole("tab", { name: "Codex" }));
    expect(onTab).toHaveBeenCalledWith("codex");
  });
});
