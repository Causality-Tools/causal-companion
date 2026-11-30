import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: {
    wikiFolder: vi.fn(() => Promise.resolve({ status: "ok", data: { words: "" } })),
    codexTree: vi.fn(() =>
      Promise.resolve({ status: "ok", data: { folders: [{ name: "Documents", pages: [{ path: "documents/d1/source.md", title: "plan.md", stale: null }] }] } }),
    ),
    codexSearch: vi.fn(() =>
      Promise.resolve({ status: "ok", data: [{ path: "entities/helen.md", title: "Helen Okafor", snippet: "decided to postpone" }] }),
    ),
    codexPage: vi.fn(() =>
      Promise.resolve({
        status: "ok",
        data: {
          path: "entities/helen.md",
          title: "Helen Okafor",
          bodyMd: "",
          asOf: "2026-11-09T10:00:00Z",
          blocks: [{ kind: "diagram", language: "mermaid", source: "graph TD\n  A --> B" }],
        },
      }),
    ),
    annotateCodexPage: vi.fn(() =>
      Promise.resolve({
        status: "ok",
        data: {
          path: "entities/helen.md",
          title: "Helen Okafor",
          bodyMd: "",
          asOf: "2026-11-09T10:00:00Z",
          annotations: [{ act: "explain", author: "You", text: "She was away in March.", at: "2026-11-10T08:00:00Z" }],
        },
      }),
    ),
  },
}));

import { commands } from "../bindings";
import { ProjectCodex } from "./ProjectCodex";

describe("the Wiki view's search and diagrams (S062)", () => {
  it("finds pages by their words and opens one; a diagram it cannot draw shows its source, saying so", async () => {
    render(<ProjectCodex project="p1" />);
    expect(await screen.findByText("plan.md")).toBeTruthy();
    fireEvent.change(screen.getByRole("textbox", { name: "Search the Wiki" }), { target: { value: "postpone" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Search" })));
    expect(commands.codexSearch).toHaveBeenCalledWith("p1", "postpone");
    const found = screen.getByRole("list", { name: "Pages found" });
    expect(within(found).getByText("decided to postpone")).toBeTruthy();
    await act(async () => fireEvent.click(within(found).getByRole("button", { name: "Helen Okafor" })));
    expect(screen.getByRole("note").textContent).toBe("This mermaid diagram could not be drawn here; its source:");
    expect(screen.getByText(/A --> B/)).toBeTruthy();
  });

  it("keeps the person's typed act beside the open page through the core, and shows the page it hands back (S057)", async () => {
    render(<ProjectCodex project="p1" />);
    const entry = await screen.findByRole("button", { name: "plan.md" });
    await act(async () => fireEvent.click(entry));
    fireEvent.change(screen.getByRole("textbox", { name: "Your note" }), { target: { value: "She was away in March." } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Explain" })));
    expect(commands.annotateCodexPage).toHaveBeenCalledWith("p1", "entities/helen.md", "explain", "She was away in March.");
    const notes = within(screen.getByRole("list", { name: "Notes on this page" })).getAllByRole("listitem");
    expect(notes[0].textContent).toBe("Explained She was away in March. · You, 2026-11-10 08:00");
  });
});

describe("the Wiki's folder (ADR 0121, S336)", () => {
  it("says where the pages are kept and what to know of their files, and reads the list again when the folder changed it", async () => {
    vi.mocked(commands.codexTree).mockClear();
    vi.mocked(commands.wikiFolder).mockImplementationOnce(() =>
      Promise.resolve({
        status: "ok",
        data: {
          folder: "/work/wiki",
          words: "The Wiki is the folder /work/wiki: each page is a Markdown file there, yours to read and change in any editor.",
          notes: ["This page's file is yours, so what a run wrote for it since was not written. Remove the file to have it written again."],
          changed: true,
        },
      }),
    );
    render(<ProjectCodex project="p1" />);
    const folder = await screen.findByRole("region", { name: "The Wiki's folder" });
    expect(commands.wikiFolder).toHaveBeenCalledWith("p1");
    expect(folder.textContent).toContain("The Wiki is the folder /work/wiki");
    const about = within(folder).getByRole("list", { name: "About its files" });
    expect(within(about).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      "This page's file is yours, so what a run wrote for it since was not written. Remove the file to have it written again.",
    ]);
    // Once as the view opened, and once more because the folder's reading changed the list.
    await waitFor(() => expect(vi.mocked(commands.codexTree).mock.calls.length).toBe(2));
  });

  it("is not asked for while a map runs, and a reading that fails says so", async () => {
    vi.mocked(commands.wikiFolder).mockClear();
    const { rerender } = render(<ProjectCodex project="p1" mapping />);
    expect(await screen.findByText("plan.md")).toBeTruthy();
    expect(commands.wikiFolder).not.toHaveBeenCalled();
    vi.mocked(commands.wikiFolder).mockImplementationOnce(() =>
      Promise.resolve({
        status: "error",
        error: { problem: "store/locked", message: "The project's file could not be read.", nextStep: "Try again." },
      }),
    );
    await act(async () => rerender(<ProjectCodex project="p1" />));
    expect(commands.wikiFolder).toHaveBeenCalledWith("p1");
    expect(await screen.findByText("The project's file could not be read.")).toBeTruthy();
  });
});
