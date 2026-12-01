// S216: the person writes a page of their own in the Wiki's view, and changes one.
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mine = {
  path: "House-style.md",
  title: "House style",
  bodyMd: "# House style\n\nWrite dates as 14 March 2026.",
  writtenByRun: "the person",
  asOf: "2026-12-01T01:30:00Z",
  blocks: [{ kind: "paragraph", text: "Write dates as 14 March 2026." }],
  yours: true,
};
const theirs = { path: "entities/helen.md", title: "Helen Okafor", bodyMd: "", writtenByRun: "map-1", asOf: "2026-12-01T01:00:00Z", blocks: [{ kind: "paragraph", text: "The director." }] };

vi.mock("../bindings", () => ({
  commands: {
    wikiFolder: vi.fn(() => Promise.resolve({ status: "ok", data: { words: "" } })),
    codexTree: vi.fn(() =>
      Promise.resolve({
        status: "ok",
        data: {
          folders: [
            { name: "Pages", pages: [{ path: "House-style.md", title: "House style", stale: null }] },
            { name: "Entities", pages: [{ path: "entities/helen.md", title: "Helen Okafor", stale: null }] },
          ],
        },
      }),
    ),
    codexSearch: vi.fn(),
    codexPage: vi.fn((_: string, path: string) => Promise.resolve({ status: "ok", data: path === "entities/helen.md" ? theirs : mine })),
    annotateCodexPage: vi.fn(),
    wikiPageSource: vi.fn(() => Promise.resolve({ status: "ok", data: { path: "House-style.md", text: "# House style\n\nWrite dates as 14 March 2026.\n" } })),
    writeWikiPage: vi.fn(),
    saveWikiPage: vi.fn(),
  },
}));

import { commands } from "../bindings";
import { ProjectCodex } from "./ProjectCodex";

const type = (name: string, value: string) => fireEvent.change(screen.getByRole("textbox", { name }), { target: { value } });

describe("writing a page in the Wiki's view (S216)", () => {
  beforeEach(() => {
    vi.mocked(commands.writeWikiPage).mockReset();
    vi.mocked(commands.saveWikiPage).mockReset();
    vi.mocked(commands.codexTree).mockClear();
  });

  it("New page takes a title and text, saves through the core, opens the page it hands back and reads the tree again", async () => {
    vi.mocked(commands.writeWikiPage).mockResolvedValueOnce({ status: "ok", data: mine } as never);
    render(<ProjectCodex project="p1" />);
    await screen.findByRole("button", { name: "House style" });
    const trees = vi.mocked(commands.codexTree).mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: "New page" }));
    const save = screen.getByRole("button", { name: "Save" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    type("Page title", "House style");
    expect(save.disabled).toBe(true);
    type("Page text", "Write dates as 14 March 2026.");
    expect(save.disabled).toBe(false);
    await act(async () => fireEvent.click(save));
    expect(commands.writeWikiPage).toHaveBeenCalledWith("p1", "House style", "Write dates as 14 March 2026.");
    expect(await screen.findByRole("article", { name: "Wiki page: House style" })).toBeTruthy();
    expect(screen.getByText(/Your page, as of 2026-12-01 01:30/)).toBeTruthy();
    await waitFor(() => expect(vi.mocked(commands.codexTree).mock.calls.length).toBeGreaterThan(trees));
  });

  it("a save the core refuses says why beside the fields and keeps what was typed", async () => {
    vi.mocked(commands.writeWikiPage).mockResolvedValueOnce({
      status: "error",
      error: { problem: "wiki/page-exists", message: "The Wiki already has a page named House-style.md.", nextStep: "Give this page another title, or open that page and change it." },
    } as never);
    render(<ProjectCodex project="p1" />);
    await screen.findByRole("button", { name: "House style" });
    fireEvent.click(screen.getByRole("button", { name: "New page" }));
    type("Page title", "House style");
    type("Page text", "Never say going forward.");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save" })));
    expect(await screen.findByText("The Wiki already has a page named House-style.md.")).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Page text" }) as HTMLTextAreaElement).value).toBe("Never say going forward.");
    expect((screen.getByRole("textbox", { name: "Page title" }) as HTMLInputElement).value).toBe("House style");
  });

  it("Edit is offered on a page of the person's alone, opens it as its file holds it, and saves it", async () => {
    vi.mocked(commands.saveWikiPage).mockResolvedValueOnce({ status: "ok", data: { ...mine, bodyMd: "changed" } } as never);
    render(<ProjectCodex project="p1" />);
    const map = await screen.findByRole("button", { name: "Helen Okafor" });
    await act(async () => fireEvent.click(map));
    expect(screen.getByText(/Written by a map/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
    // A new page can be started from an open page too: the view opens on one.
    expect(screen.getByRole("button", { name: "New page" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Back to the Wiki" }));
    const own = await screen.findByRole("button", { name: "House style" });
    await act(async () => fireEvent.click(own));
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Edit" })));
    expect(commands.wikiPageSource).toHaveBeenCalledWith("p1", "House-style.md");
    const text = screen.getByRole("textbox", { name: "Page text" }) as HTMLTextAreaElement;
    expect(text.value).toBe("# House style\n\nWrite dates as 14 March 2026.\n");
    expect(screen.queryByRole("textbox", { name: "Page title" })).toBeNull();
    type("Page text", "# House style\n\nWrite dates as 14 March 2026. No jargon.\n");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save" })));
    expect(commands.saveWikiPage).toHaveBeenCalledWith("p1", "House-style.md", "# House style\n\nWrite dates as 14 March 2026. No jargon.\n");
    expect(await screen.findByRole("article", { name: "Wiki page: House style" })).toBeTruthy();
  });

  it("leaving with unsaved text asks first; with nothing typed it leaves at once", async () => {
    render(<ProjectCodex project="p1" />);
    await screen.findByRole("button", { name: "House style" });
    fireEvent.click(screen.getByRole("button", { name: "New page" }));
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("form", { name: "New Wiki page" })).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "New page" }));
    type("Page text", "Half a thought.");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("group", { name: "Leave without saving?" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    expect((screen.getByRole("textbox", { name: "Page text" }) as HTMLTextAreaElement).value).toBe("Half a thought.");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    fireEvent.click(screen.getByRole("button", { name: "Leave without saving" }));
    expect(screen.queryByRole("form", { name: "New Wiki page" })).toBeNull();
    expect(commands.writeWikiPage).not.toHaveBeenCalled();
  });
});
