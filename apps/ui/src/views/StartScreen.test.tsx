import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({ commands: {}, events: {} }));

import { StartScreen } from "./StartScreen";

const skill = {
  name: "write-from-a-folder",
  words: "Write from a folder",
  description: "Drafts a document from what a folder holds.",
  kind: { key: "draft", words: "Draft", checked: false },
  asks: "What should it write?",
};

describe("Start something on the Start screen (S224)", () => {
  it("offers each skill in the box beside the recent projects, saying its kind, and starts the one chosen", () => {
    const onStart = vi.fn();
    render(
      <StartScreen projects={[]} failure={null} onOpen={() => undefined} onNew={() => undefined} onSettings={() => undefined} starts={[skill]} onStart={onStart} />,
    );
    const start = screen.getByRole("region", { name: "Start something" });
    const card = within(start).getByRole("button", { name: /Write from a folder/ });
    expect(card.textContent).toContain("Draft, not source-checked · choose its folder");
    fireEvent.click(card);
    expect(onStart).toHaveBeenCalledWith(skill);
    expect(screen.getByRole("heading", { name: "Recent projects" })).toBeTruthy();
    // The first launch asks nothing about a folder for the Wiki: it is always one (ADR 0121).
    expect(screen.queryByText("Keep the Wiki in a folder too?")).toBeNull();
  });

  it("says an Edit's skill asks for its folder, then the document it works on", () => {
    const review = { ...skill, name: "review-a-document", words: "Review a document", kind: { key: "edit", words: "Edit", checked: false } };
    render(
      <StartScreen projects={[]} failure={null} onOpen={() => undefined} onNew={() => undefined} onSettings={() => undefined} starts={[review]} onStart={() => undefined} />,
    );
    const card = screen.getByRole("button", { name: /Review a document/ });
    expect(card.textContent).toContain("Edit, not source-checked · choose its folder, then the document");
  });

  it("offers nothing to start when there is no skill in the box", () => {
    render(<StartScreen projects={[]} failure={null} onOpen={() => undefined} onNew={() => undefined} onSettings={() => undefined} />);
    expect(screen.queryByRole("region", { name: "Start something" })).toBeNull();
  });
});
