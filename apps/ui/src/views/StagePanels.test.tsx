// S294: the glass panels over the 3D graph's stage, as words a person reads and reaches.
import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { slice } from "../fixtures/graph";
import { StageCard, StageControls, StageCounts, StageKinds } from "./StagePanels";
import { kindCounts } from "./stageGraph";

describe("the stage's panels (S294)", () => {
  it("hold the controls: the view, the layout, and fit, nearer and further", () => {
    const [onLayout, onMode, onFit, onNearer, onFurther] = [vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn()];
    render(<StageControls layout="sphere" onLayout={onLayout} onMode={onMode} work onFit={onFit} onNearer={onNearer} onFurther={onFurther} />);
    const view = within(screen.getByRole("group", { name: "Graph view" }));
    expect(view.getByRole("button", { name: "3D" }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(view.getByRole("button", { name: "2D" }));
    fireEvent.click(view.getByRole("button", { name: "Work" }));
    expect(onMode.mock.calls).toEqual([["2d"], ["work"]]);
    const layouts = within(screen.getByRole("group", { name: "Layout" }));
    expect(layouts.getByRole("button", { name: "Card sphere" }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(layouts.getByRole("button", { name: "Time" }));
    fireEvent.click(layouts.getByRole("button", { name: "Gravity" }));
    expect(onLayout.mock.calls).toEqual([["time"], ["gravity"]]);
    const camera = within(screen.getByRole("group", { name: "Camera" }));
    fireEvent.click(camera.getByRole("button", { name: "Fit" }));
    fireEvent.click(camera.getByRole("button", { name: "Nearer" }));
    fireEvent.click(camera.getByRole("button", { name: "Further" }));
    expect([onFit, onNearer, onFurther].map((f) => f.mock.calls.length)).toEqual([1, 1, 1]);
  });

  it("hold the counts of things and links", () => {
    render(<StageCounts things={5} links={4} />);
    const drawn = within(screen.getByRole("group", { name: "Drawn" }));
    expect(drawn.getByText("5 things")).toBeTruthy();
    expect(drawn.getByText("4 links")).toBeTruthy();
  });

  it("hold the kinds, each in words beside its colour, with how many it has", () => {
    render(<StageKinds kinds={kindCounts(slice.nodes)} />);
    const rows = within(screen.getByRole("list", { name: "Kinds" })).getAllByRole("listitem");
    expect(rows.map((r) => r.textContent)).toEqual(["Document1", "Person1", "Event3"]);
    // The colour is the kind's own token, so it follows the theme and never changes when another kind arrives.
    const dots = rows.map((r) => (r.querySelector(".stage-dot") as HTMLElement).style.background);
    expect(dots).toEqual(["var(--ds-kind-document)", "var(--ds-kind-person)", "var(--ds-kind-event)"]);
  });

  it("hold the chosen thing's card: its connections out and in, each with its reason and its evidence", () => {
    const [onChoose, onLetGo, onOpenEvidence, onOpenNodePage] = [vi.fn(), vi.fn(), vi.fn(), vi.fn()];
    render(<StageCard slice={slice} chosen={{ node: "n2" }} onChoose={onChoose} onLetGo={onLetGo} onOpenEvidence={onOpenEvidence} onOpenNodePage={onOpenNodePage} />);
    const card = within(screen.getByRole("article", { name: "The chosen thing" }));
    expect(card.getByRole("heading", { name: "Opening postponed" })).toBeTruthy();
    expect(card.getByText("Event")).toBeTruthy();
    // Three links come in, none goes out.
    expect(card.queryByRole("region", { name: "Out" })).toBeNull();
    const into = within(card.getByRole("region", { name: "In" }));
    expect(into.getByText("In (3)")).toBeTruthy();
    expect(into.getAllByRole("listitem").filter((li) => li.parentElement?.className === "graph-stage-connections").length).toBe(3);
    expect(into.getByText("Why: her email of 14 March says she decided to move the opening")).toBeTruthy();
    expect(into.getByText("decided")).toBeTruthy();
    // Evidence opens the document; a link without a span says so.
    fireEvent.click(into.getByRole("button", { name: /Email from the Director, 14 March\.eml/ }));
    expect(onOpenEvidence).toHaveBeenCalledWith(slice.edges[0].evidence?.[0]);
    expect(into.getByText("I have decided we will move the opening to June")).toBeTruthy();
    expect(into.getAllByText("No evidence span: drawn from its reason only.").length).toBe(2);
    // The thing at the other end is chosen from the card; the card opens the thing's Wiki page and lets go.
    fireEvent.click(into.getByRole("button", { name: "The Director" }));
    expect(onChoose).toHaveBeenCalledWith("n1");
    fireEvent.click(card.getByRole("button", { name: "Its Wiki page" }));
    expect(onOpenNodePage).toHaveBeenCalledWith("n2", "Opening postponed");
    fireEvent.click(card.getByRole("button", { name: "Let go" }));
    expect(onLetGo).toHaveBeenCalled();
  });

  it("show a connection going out under Out, its relationship before the thing it reaches", () => {
    render(<StageCard slice={slice} chosen={{ node: "n4" }} onChoose={vi.fn()} onLetGo={vi.fn()} onOpenEvidence={vi.fn()} />);
    const out = within(screen.getByRole("region", { name: "Out" }));
    expect(out.getByText("Out (1)")).toBeTruthy();
    expect(out.getByRole("listitem").textContent).toContain("agreedOpening postponed");
    expect(within(screen.getByRole("region", { name: "In" })).getByRole("listitem").textContent).toContain("Board minutes, 14 March.mdrecords");
    expect(screen.queryByRole("button", { name: "Its Wiki page" })).toBeNull();
  });

  it("say a chosen link in words, with its reason and evidence", () => {
    render(<StageCard slice={slice} chosen={{ edge: "e2" }} onChoose={vi.fn()} onLetGo={vi.fn()} onOpenEvidence={vi.fn()} />);
    const card = within(screen.getByRole("article", { name: "The chosen link" }));
    expect(card.getByRole("heading", { name: "Cover not confirmed caused Opening postponed" })).toBeTruthy();
    expect(card.getByText("Why: the minutes give the missing cover as the reason for the delay")).toBeTruthy();
  });

  it("show no card while nothing is chosen, or when what was chosen is no longer drawn", () => {
    const { container, rerender } = render(<StageCard slice={slice} chosen={null} onChoose={vi.fn()} onLetGo={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(container.textContent).toBe("");
    rerender(<StageCard slice={slice} chosen={{ node: "gone" }} onChoose={vi.fn()} onLetGo={vi.fn()} onOpenEvidence={vi.fn()} />);
    expect(container.textContent).toBe("");
  });

  it("fold the kinds to a button on a small stage, open them over it when asked and fold them again (S304)", () => {
    render(<StageKinds kinds={kindCounts(slice.nodes)} folded />);
    expect(screen.queryByRole("list", { name: "Kinds" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Kinds", expanded: false }));
    expect(screen.getByRole("list", { name: "Kinds" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Kinds", expanded: true }));
    expect(screen.queryByRole("list", { name: "Kinds" })).toBeNull();
  });
});
