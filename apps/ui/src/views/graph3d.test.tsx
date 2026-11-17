import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { slice } from "../fixtures/graph";

const kept = vi.hoisted(() => ({ choice: { mode: "2d", layout: "gravity" } }));
vi.mock("../bindings", () => ({
  commands: {
    graphView: vi.fn(() => Promise.resolve({ status: "ok", data: kept.choice })),
    setGraphView: vi.fn((_: string, choice: { mode: string; layout: string }) => {
      kept.choice = choice;
      return Promise.resolve({ status: "ok", data: null });
    }),
  },
}));
import { GraphPanel } from "./GraphPanel";

// WebGL does not run under jsdom, so the 3D view is a stand-in here; the toggle and its failure are what is tested.
const three = vi.hoisted(() => ({ fail: null as string | null }));
vi.mock("./Graph3D", () => ({
  default: () => {
    if (three.fail !== null) throw new Error(three.fail);
    return <p>The 3D stand-in</p>;
  },
}));

afterEach(() => {
  three.fail = null;
  vi.restoreAllMocks();
});

function panel() {
  return render(<GraphPanel slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
}

describe("the 3D toggle", () => {
  it("opens in 2D, switches to 3D and comes back", async () => {
    panel();
    expect(screen.getByRole("button", { name: "2D" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "The Director, person" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "3D" }));
    expect(await screen.findByText("The 3D stand-in")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "The Director, person" })).toBeNull();
    expect(screen.getByRole("button", { name: "3D" }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "2D" }));
    expect(screen.getByRole("button", { name: "The Director, person" })).toBeTruthy();
  });

  it("says so in a line where there is no WebGL, and shows the 2D view in its place (S291)", async () => {
    // What three.js throws when the computer gives it no WebGL.
    three.fail = "THREE.WebGLRenderer: Error creating WebGL context.";
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    panel();
    fireEvent.click(screen.getByRole("button", { name: "3D" }));
    expect((await screen.findByRole("alert")).textContent).toBe(
      "The 3D view cannot be drawn on this computer (WebGL is not available). The graph is shown in 2D instead.",
    );
    // The 2D view, every node a control with words, under the line; 3D stays the view that was chosen.
    expect(screen.getByRole("button", { name: "The Director, person" })).toBeTruthy();
    expect(screen.queryByText("The 3D stand-in")).toBeNull();
    expect(screen.getByRole("button", { name: "3D" }).getAttribute("aria-pressed")).toBe("true");
    // Choosing 2D takes the line away, and choosing 3D again tries afresh.
    fireEvent.click(screen.getByRole("button", { name: "2D" }));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("button", { name: "The Director, person" })).toBeTruthy();
    three.fail = null;
    fireEvent.click(screen.getByRole("button", { name: "3D" }));
    expect(await screen.findByText("The 3D stand-in")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says so in a line when the 3D view throws, with what it said, and shows the 2D view in its place (S291)", async () => {
    three.fail = "The scene could not be made.";
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    panel();
    fireEvent.click(screen.getByRole("button", { name: "3D" }));
    expect((await screen.findByRole("alert")).textContent).toBe(
      "The 3D view cannot be drawn on this computer (The scene could not be made). The graph is shown in 2D instead.",
    );
    expect(screen.getByRole("button", { name: "The Director, person" })).toBeTruthy();
  });

  it("has the core keep the choice of 3D for the project", async () => {
    const first = render(<GraphPanel slice={slice} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "3D" }));
    expect(await screen.findByText("The 3D stand-in")).toBeTruthy();
    first.unmount();
    render(<GraphPanel slice={slice} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(await screen.findByText("The 3D stand-in")).toBeTruthy();
    expect(kept.choice).toEqual({ mode: "3d", layout: "gravity" });
    kept.choice = { mode: "2d", layout: "gravity" };
  });

  it("offers no toggle while there is no graph", () => {
    render(<GraphPanel slice={{ nodes: [], edges: [] }} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(screen.getByText("No graph yet")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "3D" })).toBeNull();
  });
});
