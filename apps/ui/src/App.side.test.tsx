import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { GraphSlice_Serialize, ProjectSummary_Serialize } from "./bindings";

vi.mock("./bindings", () => ({
  commands: {
    appInfo: vi.fn(),
    checkDataFolder: vi.fn(),
    listProjects: vi.fn(),
    newProject: vi.fn(),
    cacheSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { lifeDays: 60, replies: 0, words: "0 replies · 0.0 MB" } })),
    projectCache: vi.fn(() => Promise.resolve({ status: "ok", data: { replies: 0, words: "0 replies · 0.0 MB" } })),
    clearCache: vi.fn(),
    setCacheLife: vi.fn(),
    sharingWords: vi.fn(),
    setSharing: vi.fn(),
    mapProject: vi.fn(),
    cancelJob: vi.fn(),
    startCount: vi.fn(),
    graphSlice: vi.fn(),
    codexTree: vi.fn(),
    codexPage: vi.fn(),
    documentText: vi.fn(),
    listHosts: vi.fn(),
    hostStates: vi.fn().mockResolvedValue({ status: "ok", data: [] }),
    projectModules: vi.fn().mockResolvedValue({ status: "ok", data: [] }),
    setProjectModule: vi.fn(),
    addHost: vi.fn(),
    ask: vi.fn(),
    cancelAsk: vi.fn(),
    lastAnswer: vi.fn(),
  },
  Channel: class {},
}));

import { commands } from "./bindings";
import { App } from "./App";

const demo: ProjectSummary_Serialize = { id: "p1", name: "Demo", folder: "/Users/someone/demo-folder", documents: 13, mapped: true, private: false };
const snippet = "I have decided we will move the opening to June";
const slice: GraphSlice_Serialize = {
  nodes: [
    { id: "n1", label: "The Director", kind: "person" },
    { id: "n2", label: "Opening postponed", kind: "event" },
  ],
  edges: [
    {
      id: "e1",
      from: "n1",
      to: "n2",
      kind: "decided",
      reason: "her email says she decided to move the opening",
      evidence: [{ doc: "doc-7", start: 19, end: 66, snippet }],
    },
  ],
};

beforeEach(() => {
  vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
  vi.mocked(commands.checkDataFolder).mockResolvedValue({ status: "ok", data: { what: "The data folder can be written to: /data" } });
  vi.mocked(commands.listProjects).mockResolvedValue({ status: "ok", data: [demo] });
  vi.mocked(commands.graphSlice).mockResolvedValue({ status: "ok", data: slice });
  vi.mocked(commands.codexTree).mockResolvedValue({ status: "ok", data: { folders: [] } });
  vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [] });
  vi.mocked(commands.lastAnswer).mockResolvedValue({ status: "ok", data: null });
});

async function choose() {
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
  return screen.getByRole("complementary", { name: "Side panel" });
}

describe("the side panel over the core", () => {
  it("asks the project to be chosen first", async () => {
    render(<App />);
    expect(await screen.findByText("Choose a project to see its graph, Codex and settings.")).toBeTruthy();
  });

  it("loads the project's graph and opens a connection's evidence at its span", async () => {
    vi.mocked(commands.documentText).mockResolvedValue({
      status: "ok",
      data: { title: "mail/director-14-march.eml", text: `From the Director. ${snippet}. Regards.`, pages: [] },
    });
    const side = await choose();
    expect(commands.graphSlice).toHaveBeenCalledWith("p1", null, 200);
    fireEvent.click(await within(side).findByRole("button", { name: "The Director decided Opening postponed" }));
    fireEvent.click(within(side).getByRole("button", { name: "doc-7, characters 19 to 66" }));
    expect(commands.documentText).toHaveBeenCalledWith("p1", "doc-7");
    expect(await within(side).findByText("mail/director-14-march.eml")).toBeTruthy();
    expect(within(side).getByText("Characters 19–66")).toBeTruthy();
    expect(side.querySelector("mark")?.textContent).toBe(snippet);
    fireEvent.click(within(side).getByRole("button", { name: "Close" }));
    expect(within(side).getByRole("button", { name: "The Director decided Opening postponed" })).toBeTruthy();
  });

  it("shows a graph that could not load as a failure in place", async () => {
    vi.mocked(commands.graphSlice).mockResolvedValue({
      status: "error",
      error: { problem: "graph/not-mapped", message: "This project has not been mapped yet.", nextStep: "Map its folder first." },
    });
    const side = await choose();
    expect((await within(side).findByRole("alert")).textContent).toBe("This project has not been mapped yet.Map its folder first.");
  });

  it("says so when a document cannot be opened, and closes", async () => {
    vi.mocked(commands.documentText).mockResolvedValue({
      status: "error",
      error: { problem: "app/no-document", message: "That document is no longer in the project.", nextStep: "Map the folder again." },
    });
    const side = await choose();
    fireEvent.click(await within(side).findByRole("button", { name: "The Director decided Opening postponed" }));
    fireEvent.click(within(side).getByRole("button", { name: "doc-7, characters 19 to 66" }));
    expect((await within(side).findByRole("alert")).textContent).toContain("That document is no longer in the project.");
    fireEvent.click(within(side).getByRole("button", { name: "Close" }));
    expect(within(side).queryByRole("alert")).toBeNull();
  });
});

describe("a document opening", () => {
  it("heads the document with its title while its text is on the way", async () => {
    vi.mocked(commands.graphSlice).mockResolvedValue({
      status: "ok",
      data: { ...slice, edges: [{ ...slice.edges[0], evidence: [{ doc: "doc-7", start: 19, end: 66, snippet, title: "mail/director-14-march.eml" }] }] },
    });
    vi.mocked(commands.documentText).mockReturnValue(new Promise(() => undefined));
    const side = await choose();
    fireEvent.click(await within(side).findByRole("button", { name: "The Director decided Opening postponed" }));
    fireEvent.click(within(side).getByRole("button", { name: "mail/director-14-march.eml, characters 19 to 66" }));
    expect(within(side).getByRole("heading", { name: "mail/director-14-march.eml" })).toBeTruthy();
    expect(within(side).getByText("Opening the document…")).toBeTruthy();
  });
});

describe("the Codex over the core", () => {
  it("lists the project's pages and opens one drawn from its blocks", async () => {
    vi.mocked(commands.codexTree).mockResolvedValue({
      status: "ok",
      data: { folders: [{ name: "Reference", pages: [{ path: "reference/director", title: "The Director", stale: true }] }] },
    });
    vi.mocked(commands.codexPage).mockResolvedValue({
      status: "ok",
      data: {
        path: "reference/director",
        title: "The Director",
        bodyMd: "## Decisions",
        writtenByRun: null,
        asOf: "2026-11-05T00:10:00Z",
        blocks: [
          { kind: "heading", level: 2, text: "Decisions" },
          { kind: "paragraph", text: "She moved the opening to June." },
        ],
        stale: "A document it was written from has changed since.",
      },
    });
    const side = await choose();
    fireEvent.click(within(side).getByRole("tab", { name: "Codex" }));
    const entry = await within(side).findByRole("button", { name: "The Director" });
    expect(entry.closest("li")?.textContent).toContain("out of date");
    fireEvent.click(entry);
    expect(commands.codexPage).toHaveBeenCalledWith("p1", "reference/director");
    expect(await within(side).findByText("She moved the opening to June.")).toBeTruthy();
    expect(within(side).getByRole("heading", { level: 4, name: "Decisions" })).toBeTruthy();
    expect(within(side).getByText("Out of date: A document it was written from has changed since.")).toBeTruthy();
    fireEvent.click(within(side).getByRole("button", { name: "Back to the Codex" }));
    expect(within(side).getByRole("button", { name: "The Director" })).toBeTruthy();
  });

  it("shows a page that could not open as a failure in place, keeping the tree", async () => {
    vi.mocked(commands.codexTree).mockResolvedValue({
      status: "ok",
      data: { folders: [{ name: "Reference", pages: [{ path: "reference/gone", title: "Gone" }] }] },
    });
    vi.mocked(commands.codexPage).mockResolvedValue({
      status: "error",
      error: { problem: "codex/no-page", message: "There is no page at reference/gone.", nextStep: "Map the folder again." },
    });
    const side = await choose();
    fireEvent.click(within(side).getByRole("tab", { name: "Codex" }));
    fireEvent.click(await within(side).findByRole("button", { name: "Gone" }));
    expect((await within(side).findByRole("alert")).textContent).toContain("There is no page at reference/gone.");
    expect(within(side).getByRole("button", { name: "Gone" })).toBeTruthy();
  });
});
