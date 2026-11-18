import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { slice } from "../fixtures/graph";

// What the core gives for a project with no choice kept: 3D (S294, ADR 0115).
const kept = vi.hoisted(() => ({ choice: { mode: "3d", layout: "gravity" } }));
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

// WebGL does not run under jsdom, so the 3D view is a stand-in here, with the stage's own controls; the toggle and
// its failure are what is tested.
const three = vi.hoisted(() => ({ fail: null as string | null }));
vi.mock("./Graph3D", async () => {
  const { StageControls } = await import("./StagePanels");
  const nothing = () => undefined;
  return {
    default: ({ onMode, project }: { onMode?: (mode: "2d" | "work") => void; project?: string }) => {
      if (three.fail !== null) throw new Error(three.fail);
      return (
        <>
          <StageControls layout="gravity" onMode={onMode} work={Boolean(project)} onFit={nothing} onNearer={nothing} onFurther={nothing} />
          <p>The 3D stand-in</p>
        </>
      );
    },
  };
});

afterEach(() => {
  three.fail = null;
  vi.restoreAllMocks();
});

function panel() {
  return render(<GraphPanel slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
}

describe("the 3D toggle", () => {
  it("opens in 3D, with 2D a toggle away, and comes back (S294)", async () => {
    panel();
    expect(await screen.findByText("The 3D stand-in")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "The Director, person" })).toBeNull();
    expect(screen.getByRole("button", { name: "3D" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: "2D" }).getAttribute("aria-pressed")).toBe("false");
    // With no project there is no work to show.
    expect(screen.queryByRole("button", { name: "Work" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "2D" }));
    expect(screen.getByRole("button", { name: "The Director, person" })).toBeTruthy();
    expect(screen.queryByText("The 3D stand-in")).toBeNull();
    expect(screen.getByRole("button", { name: "2D" }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "3D" }));
    expect(await screen.findByText("The 3D stand-in")).toBeTruthy();
  });

  it("has Work a toggle away for a project (S294)", async () => {
    render(<GraphPanel slice={slice} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(await screen.findByText("The 3D stand-in")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Work" }).getAttribute("aria-pressed")).toBe("false");
  });

  it("says so in a line where there is no WebGL, and shows the 2D view in its place (S291)", async () => {
    // What three.js throws when the computer gives it no WebGL.
    three.fail = "THREE.WebGLRenderer: Error creating WebGL context.";
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    panel();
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
    expect((await screen.findByRole("alert")).textContent).toBe(
      "The 3D view cannot be drawn on this computer (The scene could not be made). The graph is shown in 2D instead.",
    );
    expect(screen.getByRole("button", { name: "The Director, person" })).toBeTruthy();
  });

  it("has the core keep the view a project was left in, 2D as well as 3D (S294)", async () => {
    const first = render(<GraphPanel slice={slice} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(await screen.findByText("The 3D stand-in")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "2D" }));
    expect(kept.choice).toEqual({ mode: "2d", layout: "gravity" });
    first.unmount();
    const second = render(<GraphPanel slice={slice} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(await screen.findByRole("button", { name: "The Director, person" })).toBeTruthy();
    expect(screen.queryByText("The 3D stand-in")).toBeNull();
    expect(screen.getByRole("button", { name: "2D" }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "3D" }));
    expect(await screen.findByText("The 3D stand-in")).toBeTruthy();
    expect(kept.choice).toEqual({ mode: "3d", layout: "gravity" });
    second.unmount();
    render(<GraphPanel slice={slice} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(await screen.findByText("The 3D stand-in")).toBeTruthy();
  });

  it("offers no toggle while there is no graph", () => {
    render(<GraphPanel slice={{ nodes: [], edges: [] }} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(screen.getByText("No graph yet")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "3D" })).toBeNull();
  });
});
