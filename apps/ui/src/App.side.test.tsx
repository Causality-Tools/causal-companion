import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { GraphSlice_Serialize, ProjectSummary_Serialize } from "./bindings";

// The app's own settings are tested with their sections; here the page shows a line in their place.
vi.mock("./views/SettingsWindow", () => ({ SettingsSections: () => <p>The app's settings</p> }));
// The app's questions are tested on their own (views/Question.test.tsx).
vi.mock("./views/Question", () => ({ QuestionTakeover: () => null }));

vi.mock("./bindings", () => ({
  commands: {
    readiness: vi.fn(() => Promise.resolve({ status: "ok", data: { ready: true, lines: [] } })),
    addons: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    inspectAddon: vi.fn(),
    installAddon: vi.fn(),
    searchEngines: vi.fn(() => Promise.resolve({ status: "ok", data: { engines: [], hasBraveKey: false, searxng: null, keyNote: null } })),
    codexFolder: vi.fn(() => Promise.resolve({ status: "ok", data: { state: "declined", folder: null, words: "", notice: null, edited: [] } })),
    setCodexFolder: vi.fn(),
    dismissCodexFolderNotice: vi.fn(),
    setSearchEngine: vi.fn(),
    setSearxng: vi.fn(),
    setSearchKey: vi.fn(),
    webPages: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    unreadPages: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    readAgain: vi.fn(),
    addWebAddress: vi.fn(),
    removeWebPage: vi.fn(),
    theme: vi.fn(() => Promise.resolve({ status: "ok", data: false })),
    openSettings: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    renameProject: vi.fn(),
    deleteProject: vi.fn(),
    exportProject: vi.fn(),
    clearWorkingDocument: vi.fn(),
    openDocumentFile: vi.fn(),
    deckSlides: vi.fn(),
    // The document-first window's commands (S160 to S164).
    workingDocument: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    workingFiles: vi.fn(() => Promise.resolve({ status: "ok", data: { folder: "demo-folder", files: [], backups: 0 } })),
    windowLayout: vi.fn(() => Promise.resolve({ status: "ok", data: { projectOpen: true, companionOpen: true, projectWidth: 268, companionWidth: 372 } })),
    setWindowLayout: vi.fn((l: unknown) => Promise.resolve({ status: "ok", data: l })),
    projectFolders: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    projectSources: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    changeFolder: vi.fn(),
    addFolder: vi.fn(),
    addDropped: vi.fn(),
    pickFolder: vi.fn(() => Promise.resolve({ status: "ok", data: { path: "/Users/someone/demo-folder", name: "demo-folder" } })),
    drawOn: vi.fn(),
    drawOnWarning: vi.fn(),
    chooseWorkingDocument: vi.fn(),
    createWorkingDocument: vi.fn(),
    openWorkingDocument: vi.fn(),
    workingDocumentStamp: vi.fn(),
    saveWorkingDocument: vi.fn(),
    openWorkingInWord: vi.fn(),
    setUnsaved: vi.fn(() => Promise.resolve(null)),
    askUnsaved: vi.fn(),
    closeAfterSave: vi.fn(),
    appInfo: vi.fn(),
    updates: vi.fn(() => Promise.resolve({ status: "ok", data: { setUp: false, automatic: false, running: "0.1.0", lastChecked: null, state: { kind: "notChecked" } } })),
    setUpdateChecks: vi.fn(),
    checkForUpdate: vi.fn(),
    scheduledTasks: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    saveTask: vi.fn(),
    askToSchedule: vi.fn(),
    deleteTask: vi.fn(),
    downloadUpdate: vi.fn(),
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
    mapNewFiles: vi.fn(() => Promise.resolve(0)),
    mapAgain: vi.fn(() => Promise.resolve(0)),
    mapDeep: vi.fn(() => Promise.resolve({ status: "ok", data: false })),
    setMapDeep: vi.fn((_: string, deep: boolean) => Promise.resolve({ status: "ok", data: deep })),
    extractionBudget: vi.fn(() => Promise.resolve({ status: "ok", data: { tokens: 2000000, words: "", waiting: [] } })),
    setExtractionBudget: vi.fn(),
    meaningBehind: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    inAppModelsNotice: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    addOnModules: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    sandboxOff: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    recovery: vi.fn(() => Promise.resolve({ status: "ok", data: { code: null, entry: false, replacesKey: false } })),
    recover: vi.fn(),
    restartApp: vi.fn(() => Promise.resolve()),
    keyProtection: vi.fn(() =>
      Promise.resolve({
        status: "ok",
        data: {
          hardware: false,
          words:
            "Your data is encrypted, and its key is kept in this computer's keychain, which opens when you log in. No secure hardware key wraps it, so the keychain alone protects it.",
        },
      }),
    ),
    chat: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    searchChats: vi.fn(() => Promise.resolve({ status: "ok", data: { hits: [], unsearched: [] } })),
    graphView: vi.fn(() => Promise.resolve({ status: "ok", data: { mode: "2d", layout: "gravity" } })),
    causesToCheck: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    checkCause: vi.fn(),
    workGraph: vi.fn(() => Promise.resolve({ status: "ok", data: { nodes: [], edges: [], used: { nodes: [], edges: [] }, runsLeftOut: 0 } })),
    setGraphView: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    embedProject: vi.fn(),
    cancelJob: vi.fn(),
    startCount: vi.fn(),
    graphSlice: vi.fn(),
    graphGrowth: vi.fn(),
    wikiFolder: vi.fn(() => Promise.resolve({ status: "ok", data: { words: "" } })),
    codexTree: vi.fn(),
    codexPage: vi.fn(),
    codexNodePage: vi.fn(),
    annotateCodexPage: vi.fn(),
    documentText: vi.fn(),
    savedHosts: vi.fn(() => Promise.resolve({ status: "ok", data: [] })), listHosts: vi.fn(),
    pullOffer: vi.fn(),
    pullModel: vi.fn(),
    hostStates: vi.fn().mockResolvedValue({ status: "ok", data: [] }),
    tailnetStatus: vi.fn().mockResolvedValue({ status: "ok", data: { available: false, joined: false, state: "off", words: "" } }),
    joinTailnet: vi.fn(),
    leaveTailnet: vi.fn(),
    projectModules: vi.fn().mockResolvedValue({ status: "ok", data: [] }),
    setProjectModule: vi.fn(),
    setMainModule: vi.fn(),
    moduleSuggestion: vi.fn(() => Promise.resolve({ status: "ok", data: { kind: "nothing", words: "", modules: [] } })),
    suggestModules: vi.fn(() => Promise.resolve({ status: "ok", data: { kind: "nothing", words: "", modules: [] } })),
    acceptModules: vi.fn(),
    declineModules: vi.fn(),
    projectAngles: vi.fn(() => Promise.resolve({ status: "ok", data: { held: [], library: [], cap: 4 } })),
    documentTypes: vi.fn(() => Promise.resolve({ status: "ok", data: { held: [], library: [], documents: [] } })),
    takeDocumentType: vi.fn(),
    chooseDocumentType: vi.fn(),
    swapAngle: vi.fn(),
    lessons: vi.fn().mockResolvedValue({ status: "ok", data: { note: "", projects: [], shared: [] } }),
    reviewLesson: vi.fn(),
    goBack: vi.fn(),
    pinLesson: vi.fn(),
    startFresh: vi.fn(),
    undoChange: vi.fn(),
    earlierChanges: vi.fn(),
    profile: vi.fn(() =>
      Promise.resolve({ status: "ok", data: { learning: true, fields: [], notes: [], note: "", room: "" } }),
    ),
    setPreference: vi.fn(),
    forgetPreference: vi.fn(),
    keepLearning: vi.fn(),
    undoRemembered: vi.fn(),
    harnessSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { settings: [], note: "", changes: [] } })),
    setHarnessSetting: vi.fn(),
    improveEstimate: vi.fn(() => Promise.resolve({ status: "ok", data: { words: "", over: false } })),
    improve: vi.fn(),
    cancelImprove: vi.fn(),
    addHost: vi.fn(),
    ask: vi.fn(),
    cancelAsk: vi.fn(),
    undoFileChange: vi.fn(),
    lastAnswer: vi.fn(),
  },  events: {
    foldersDropped: { listen: vi.fn(() => Promise.resolve(() => undefined)) },
    saveThenClose: { listen: vi.fn(() => Promise.resolve(() => undefined)) },
    themeChanged: { listen: vi.fn(() => Promise.resolve(() => undefined)) },
    taskPaused: { listen: vi.fn(() => Promise.resolve(() => undefined)) },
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
  // The graph is read from the core's feed (S295), which carries no evidence: here the feed replays whatever the
  // stored slice holds, and fails as it does, so each test below still says what the graph is in one place.
  vi.mocked(commands.graphGrowth).mockImplementation(async (project) => {
    const stored = await commands.graphSlice(project, null, 500);
    if (stored.status !== "ok") return stored;
    const edges = stored.data.edges.map((e) => ({ id: e.id, from: e.from, to: e.to, kind: e.kind, reason: e.reason }));
    return { status: "ok", data: { nodes: stored.data.nodes, edges, goneNodes: [], goneEdges: [], newest: 1, more: false, restart: false, hidden: 0 } };
  });
  vi.mocked(commands.codexTree).mockResolvedValue({ status: "ok", data: { folders: [] } });
  vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [] });
  vi.mocked(commands.lastAnswer).mockResolvedValue({ status: "ok", data: null });
});

/** Opens Demo, which has no Working Document, so its graph shows in the centre; what opens from it opens over
 * the Companion pane. Both are searched as one. */
async function choose() {
  const { container } = render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
  await screen.findByRole("main", { name: "Document" });
  return container.querySelector(".panes") as HTMLElement;
}

describe("the side panel over the core", () => {
  it("opens on the start screen until a project is chosen", async () => {
    render(<App />);
    expect(await screen.findByRole("main", { name: "Recent projects" })).toBeTruthy();
  });

  it("loads the project's graph and opens a connection's evidence at its span", async () => {
    vi.mocked(commands.documentText).mockResolvedValue({
      status: "ok",
      data: { title: "mail/director-14-march.eml", text: `From the Director. ${snippet}. Regards.`, pages: [] },
    });
    const side = await choose();
    await waitFor(() => expect(commands.graphGrowth).toHaveBeenCalledWith("p1", 0));
    await waitFor(() => expect(commands.graphSlice).toHaveBeenCalledWith("p1", null, 500));
    fireEvent.click(await within(side).findByRole("button", { name: "The Director decided Opening postponed" }));
    fireEvent.click(within(side).getByRole("button", { name: "doc-7, the cited passage" }));
    expect(commands.documentText).toHaveBeenCalledWith("p1", "doc-7");
    expect(await within(side).findByText("mail/director-14-march.eml")).toBeTruthy();
    expect(within(side).getByText("The cited passage, highlighted")).toBeTruthy();
    expect(side.querySelector("mark")?.textContent).toBe(snippet);
    fireEvent.click(within(side).getByRole("button", { name: "← Back to the chat" }));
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
    fireEvent.click(within(side).getByRole("button", { name: "doc-7, the cited passage" }));
    expect((await within(side).findByRole("alert")).textContent).toContain("That document is no longer in the project.");
    fireEvent.click(within(side).getByRole("button", { name: "← Back to the chat" }));
    expect(within(side).queryByRole("alert")).toBeNull();
  });
});

describe("a Wiki page opened from a citation's source or a graph node (S062)", () => {
  const page = (path: string, title: string) => ({
    status: "ok" as const,
    data: { path, title, bodyMd: "", writtenByRun: null, asOf: "2026-11-05T00:10:00Z", blocks: [{ kind: "paragraph" as const, text: `About ${title}.` }] },
  });

  it("opens a cited document's source page in the Wiki", async () => {
    vi.mocked(commands.documentText).mockResolvedValue({
      status: "ok",
      data: { title: "mail/director-14-march.eml", text: `From the Director. ${snippet}. Regards.`, pages: [] },
    });
    vi.mocked(commands.codexPage).mockResolvedValue(page("documents/doc-7/source.md", "mail/director-14-march.eml"));
    const side = await choose();
    fireEvent.click(await within(side).findByRole("button", { name: "The Director decided Opening postponed" }));
    fireEvent.click(within(side).getByRole("button", { name: "doc-7, the cited passage" }));
    fireEvent.click(within(side).getByRole("button", { name: "Its Wiki page" }));
    expect(commands.codexPage).toHaveBeenCalledWith("p1", "documents/doc-7/source.md");
    expect(await within(side).findByRole("article", { name: "Wiki page: mail/director-14-march.eml" })).toBeTruthy();
    expect(within(side).getByRole("button", { name: "Close the Wiki" })).toBeTruthy();
  });

  it("says a document of a project this one draws on has its page in that project's Wiki", async () => {
    vi.mocked(commands.listProjects).mockResolvedValue({
      status: "ok",
      data: [demo, { ...demo, id: "p2", name: "Archive", folder: "/Users/someone/archive" }],
    });
    vi.mocked(commands.graphSlice).mockResolvedValue({
      status: "ok",
      data: { ...slice, edges: [{ ...slice.edges[0], evidence: [{ doc: "p2/doc-9", start: 0, end: 4, snippet, title: "Archive › old.md" }] }] },
    });
    vi.mocked(commands.documentText).mockReturnValue(new Promise(() => undefined));
    vi.mocked(commands.codexPage).mockClear();
    const side = await choose();
    fireEvent.click(await within(side).findByRole("button", { name: "The Director decided Opening postponed" }));
    fireEvent.click(within(side).getByRole("button", { name: "Archive › old.md, the cited passage" }));
    fireEvent.click(within(side).getByRole("button", { name: "Its Wiki page" }));
    expect(within(side).getByText("This document is of Archive: its source page is in that project's Wiki.")).toBeTruthy();
    expect(commands.codexPage).not.toHaveBeenCalled();
  });

  it("opens a graph node's page, or says its thing has none of its own", async () => {
    vi.mocked(commands.codexNodePage).mockResolvedValue(page("entities/the-director.md", "The Director"));
    const side = await choose();
    fireEvent.click(await within(side).findByRole("button", { name: /^The Director, person/ }));
    fireEvent.click(within(side).getByRole("button", { name: "Its Wiki page" }));
    expect(commands.codexNodePage).toHaveBeenCalledWith("p1", "n1");
    expect(await within(side).findByRole("article", { name: "Wiki page: The Director" })).toBeTruthy();

    vi.mocked(commands.codexNodePage).mockResolvedValue({ status: "ok", data: null });
    fireEvent.click(within(side).getByRole("button", { name: "Graph" }));
    fireEvent.click(await within(side).findByRole("button", { name: /^Opening postponed, event/ }));
    fireEvent.click(within(side).getByRole("button", { name: "Its Wiki page" }));
    expect(
      await within(side).findByText(
        "Opening postponed has no Wiki page of its own: the wiki gives one only to the best-connected things on the map.",
      ),
    ).toBeTruthy();
  });

  it("ends the project pane with What it knows: the Wiki and the map, and no checklist where there is none (S226)", async () => {
    const side = await choose();
    const knows = within(side).getByRole("region", { name: "What it knows" });
    expect(within(knows).getByRole("button", { name: "Wiki" })).toBeTruthy();
    expect(within(knows).getByRole("button", { name: "Graph" })).toBeTruthy();
    expect(within(side).queryByRole("region", { name: "Checklist" })).toBeNull();
  });

  it("opens on the project's front page when the core names one", async () => {
    vi.mocked(commands.codexTree).mockResolvedValue({
      status: "ok",
      data: { folders: [{ name: "Pages", pages: [{ path: "overview.md", title: "Overview" }] }], front: "overview.md" },
    });
    vi.mocked(commands.codexPage).mockResolvedValue(page("overview.md", "Overview"));
    const side = await choose();
    fireEvent.click(within(side).getByRole("button", { name: "Wiki" }));
    expect(await within(side).findByRole("article", { name: "Wiki page: Overview" })).toBeTruthy();
    expect(commands.codexPage).toHaveBeenCalledWith("p1", "overview.md");
    fireEvent.click(within(side).getByRole("button", { name: "Back to the Wiki" }));
    expect(within(side).getByRole("button", { name: "Overview" })).toBeTruthy();
  });

  it("opens a Wiki page's file, chosen in the Working Folder, in the Wiki (S438)", async () => {
    vi.mocked(commands.codexTree).mockResolvedValue({ status: "ok", data: { folders: [{ name: "Pages", pages: [{ path: "Tours.md", title: "Tours" }] }] } });
    vi.mocked(commands.codexPage).mockResolvedValue(page("Tours.md", "Tours"));
    const file = { depth: 0, folder: false, working: false, wiki: false };
    vi.mocked(commands.workingFiles).mockResolvedValueOnce({
      status: "ok",
      data: { folder: "demo-folder", backups: 0, files: [{ ...file, name: "wiki", path: "wiki", folder: true, wiki: true }, { ...file, name: "Tours.md", path: "wiki/Tours.md", depth: 1, inside: "wiki", page: "Tours.md" }] },
    });
    const side = await choose();
    fireEvent.click(await within(side).findByRole("button", { name: /^wiki/ }));
    fireEvent.click(within(side).getByRole("button", { name: "Tours.md" }));
    expect(await within(side).findByRole("article", { name: "Wiki page: Tours" })).toBeTruthy();
    expect(commands.codexPage).toHaveBeenCalledWith("p1", "Tours.md");
  });

  afterEach(() => {
    vi.mocked(commands.listProjects).mockResolvedValue({ status: "ok", data: [demo] });
  });
});

describe("a step opened from the graph's work view (S061)", () => {
  const work = {
    nodes: [{ id: "w2", run: "ask-1", kind: "step", words: "Look up (step 2)", reason: "check who decided", step: 2 }],
    edges: [{ id: "w2-0", from: "w2", to: "n1", link: "USED", far: "The Director", reason: "the lookup showed her" }],
    used: { nodes: [], edges: [] },
    runsLeftOut: 0,
  };
  const answer = (run: string) => ({ run, claims: [], caveats: [], verification: { verified: true, supported: 0, unsupported: 0 } });

  it("goes to the chat's turn of that run, which opens its step list there", async () => {
    vi.mocked(commands.graphView).mockResolvedValue({ status: "ok", data: { mode: "work", layout: "gravity" } });
    vi.mocked(commands.workGraph).mockResolvedValue({ status: "ok", data: work });
    vi.mocked(commands.chat).mockResolvedValue({
      status: "ok",
      data: [{ id: 1, question: "Who moved the opening?", answer: answer("ask-1"), siblings: [1] }],
    });
    const side = await choose();
    fireEvent.click(await within(side).findByRole("button", { name: "Look up (step 2), step" }));
    fireEvent.click(within(side).getByRole("button", { name: "Show in the step list" }));
    const turn = within(side).getByRole("article", { name: "Turn: Who moved the opening?" });
    // Reopened with the chat, the turn's steps are not listed, and it says so where they would be.
    expect(within(turn).getByRole("status").textContent).toContain("Step 2 is not in this list");
  });

  it("says so when that run's turn is not in the chat shown", async () => {
    vi.mocked(commands.graphView).mockResolvedValue({ status: "ok", data: { mode: "work", layout: "gravity" } });
    vi.mocked(commands.workGraph).mockResolvedValue({ status: "ok", data: work });
    const side = await choose();
    fireEvent.click(await within(side).findByRole("button", { name: "Look up (step 2), step" }));
    fireEvent.click(within(side).getByRole("button", { name: "Show in the step list" }));
    expect(
      await within(side).findByText(
        "Step 2 is of a question not in the chat shown: it may be on another branch, or asked before the chat was kept.",
      ),
    ).toBeTruthy();
  });

  afterEach(() => {
    vi.mocked(commands.graphView).mockResolvedValue({ status: "ok", data: { mode: "2d", layout: "gravity" } });
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: [] });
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
    fireEvent.click(within(side).getByRole("button", { name: "mail/director-14-march.eml, the cited passage" }));
    expect(within(side).getByRole("heading", { name: "mail/director-14-march.eml" })).toBeTruthy();
    expect(within(side).getByText("Opening the document…")).toBeTruthy();
  });
});

describe("the Wiki over the core", () => {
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
    fireEvent.click(within(side).getByRole("button", { name: "Wiki" }));
    const entry = await within(side).findByRole("button", { name: "The Director" });
    expect(entry.closest("li")?.textContent).toContain("out of date");
    fireEvent.click(entry);
    expect(commands.codexPage).toHaveBeenCalledWith("p1", "reference/director");
    expect(await within(side).findByText("She moved the opening to June.")).toBeTruthy();
    expect(within(side).getByRole("heading", { level: 4, name: "Decisions" })).toBeTruthy();
    expect(within(side).getByText("Out of date: A document it was written from has changed since.")).toBeTruthy();
    fireEvent.click(within(side).getByRole("button", { name: "Back to the Wiki" }));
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
    fireEvent.click(within(side).getByRole("button", { name: "Wiki" }));
    fireEvent.click(await within(side).findByRole("button", { name: "Gone" }));
    expect((await within(side).findByRole("alert")).textContent).toContain("There is no page at reference/gone.");
    expect(within(side).getByRole("button", { name: "Gone" })).toBeTruthy();
  });
});
