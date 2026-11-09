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
const three = vi.hoisted(() => ({ fail: false }));
vi.mock("./Graph3D", () => ({
  default: () => {
    if (three.fail) throw new Error("WebGL is not available");
    return <p>The 3D stand-in</p>;
  },
}));

afterEach(() => {
  three.fail = false;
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

  it("says so when the 3D view cannot be drawn, and the 2D view still works", async () => {
    three.fail = true;
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    panel();
    fireEvent.click(screen.getByRole("button", { name: "3D" }));
    expect((await screen.findByRole("alert")).textContent).toBe(
      "The 3D view could not be drawn on this computer (WebGL is not available). The 2D view still works.",
    );
    fireEvent.click(screen.getByRole("button", { name: "2D" }));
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
