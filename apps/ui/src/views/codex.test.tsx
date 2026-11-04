import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { page, tree } from "../fixtures/codex";
import { CodexView } from "./CodexView";

describe("the Codex view", () => {
  it("says there are no pages yet when the tree is empty", () => {
    render(<CodexView tree={{ folders: [{ name: "Reference", pages: [] }] }} page={null} onOpenPage={vi.fn()} onBack={vi.fn()} />);
    expect(screen.getByText("No Codex pages yet")).toBeTruthy();
  });

  it("lists its folders and pages, marks a stale page out of date and opens a page", () => {
    const onOpenPage = vi.fn();
    render(<CodexView tree={tree} page={null} onOpenPage={onOpenPage} onBack={vi.fn()} />);
    expect(screen.getByRole("heading", { name: "Reference" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Casebook: the postponed opening" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Practice" })).toBeNull();
    const stale = screen.getByRole("button", { name: "The Director" }).closest("li");
    expect(stale?.textContent).toContain("out of date");
    expect(screen.getByRole("button", { name: "Timeline" }).closest("li")?.textContent).not.toContain("out of date");
    fireEvent.click(screen.getByRole("button", { name: "The Director" }));
    expect(onOpenPage).toHaveBeenCalledWith("reference/people/director");
  });

  it("shows a page's title, description, who wrote it and when, and why it is out of date", () => {
    render(<CodexView tree={tree} page={page} onOpenPage={vi.fn()} onBack={vi.fn()} />);
    expect(screen.getByRole("heading", { level: 2, name: "The Director" })).toBeTruthy();
    expect(screen.getByText("Who the Director is and what she decided.")).toBeTruthy();
    expect(screen.getByText("Written by run run-0042 · as of 2026-11-04 23:10")).toBeTruthy();
    expect(screen.getByText("Out of date: Two documents it was written from have changed since.")).toBeTruthy();
  });

  it("draws the body from its blocks, as text only", () => {
    const { container } = render(<CodexView tree={tree} page={page} onOpenPage={vi.fn()} onBack={vi.fn()} />);
    expect(screen.getByRole("heading", { level: 4, name: "Decisions" })).toBeTruthy();
    const items = within(screen.getByRole("list")).getAllByRole("listitem");
    expect(items.map((li) => li.textContent)).toEqual(["Moved the opening to June.", "Asked the board to agree it on 14 March."]);
    expect(container.querySelector("blockquote")?.textContent).toBe("I have decided we will move the opening to June");
    expect(screen.getByText("<b>Not bold</b>: words are drawn as text, never as markup.")).toBeTruthy();
    expect(container.querySelector(".codex-body b")).toBeNull();
    expect(container.querySelector("pre code")?.textContent).toBe("N3 -> E12");
    expect(screen.queryByText(/## Decisions/)).toBeNull();
  });

  it("shows the page's text as it is when it has no blocks", () => {
    const { container } = render(
      <CodexView tree={tree} page={{ ...page, blocks: [], writtenByRun: null, stale: null }} onOpenPage={vi.fn()} onBack={vi.fn()} />,
    );
    expect(container.querySelector("pre.codex-raw")?.textContent).toBe("## Decisions\n\n- Moved the opening to June\n");
    expect(screen.getByText("As of 2026-11-04 23:10")).toBeTruthy();
    expect(screen.queryByText(/Out of date/)).toBeNull();
  });

  it("goes back to the tree on the person's word", () => {
    const onBack = vi.fn();
    render(<CodexView tree={tree} page={page} onOpenPage={vi.fn()} onBack={onBack} />);
    fireEvent.click(screen.getByRole("button", { name: "Back to the Codex" }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });
});
