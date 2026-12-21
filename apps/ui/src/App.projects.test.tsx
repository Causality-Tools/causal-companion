import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { JobFrame, ProjectSummary_Serialize } from "./bindings";

const channels: { onmessage: (f: JobFrame) => void }[] = [];

// The app's own settings are tested with their sections; here the page shows a line in their place.
vi.mock("./views/SettingsWindow", () => ({ SettingsSections: () => <p>The app's settings</p> }));
// The app's questions are tested on their own (views/Question.test.tsx).
vi.mock("./views/Question", () => ({ QuestionTakeover: () => <div data-testid="ask" /> }));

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
    checkNewProject: vi.fn(),
    makeNewProject: vi.fn(),
    pickWordFile: vi.fn(),
    askBackup: vi.fn(),
    droppedFolders: vi.fn(),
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
    pickFolder: vi.fn(() => Promise.resolve({ status: "ok", data: { path: "/Users/someone/demo-folder", name: "demo-folder" } })),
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

  Channel: class {
    onmessage: (f: JobFrame) => void = () => {};
    constructor() {
      channels.push(this);
    }
  },
}));

import { commands } from "./bindings";
import { App } from "./App";

const demo: ProjectSummary_Serialize = { id: "p1", name: "Demo", folder: "/Users/someone/demo-folder", documents: 0, mapped: false, private: false };

beforeEach(() => {
  vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
  vi.mocked(commands.checkDataFolder).mockResolvedValue({ status: "ok", data: { what: "The data folder can be written to: /data" } });
  vi.mocked(commands.listProjects).mockResolvedValue({ status: "ok", data: [demo] });
  vi.mocked(commands.graphSlice).mockResolvedValue({ status: "ok", data: { nodes: [], edges: [] } });
  vi.mocked(commands.graphGrowth).mockResolvedValue({ status: "ok", data: { nodes: [], edges: [], goneNodes: [], goneEdges: [], newest: 0, more: false, restart: false, hidden: 0 } });
  vi.mocked(commands.codexTree).mockResolvedValue({ status: "ok", data: { folders: [] } });
  vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [] });
  vi.mocked(commands.lastAnswer).mockResolvedValue({ status: "ok", data: null });
  vi.mocked(commands.mapNewFiles).mockResolvedValue(0);
  vi.mocked(commands.extractionBudget).mockResolvedValue({ status: "ok", data: { tokens: 2000000, words: "", waiting: [] } });
});

describe("projects in the window", () => {
  it("lists the projects the core holds", async () => {
    render(<App />);
    expect(await screen.findByRole("button", { name: /Demo/ })).toBeTruthy();
    expect(screen.getByText("0 documents · not mapped yet")).toBeTruthy();
  });

  it("shows a failure to list the projects in place", async () => {
    vi.mocked(commands.listProjects).mockResolvedValue({
      status: "error",
      error: { problem: "store/locked", message: "Another app holds this project.", nextStep: "Close it and try again." },
    });
    render(<App />);
    const rail = screen.getByRole("main", { name: "Recent projects" });
    expect((await within(rail).findByRole("alert")).textContent).toBe("Another app holds this project.Close it and try again.");
  });

  it("makes a new project in the sheet, opens it with its Working Document and starts mapping it at once", async () => {
    vi.mocked(commands.listProjects).mockResolvedValueOnce({ status: "ok", data: [] }).mockResolvedValue({ status: "ok", data: [demo] });
    vi.mocked(commands.checkNewProject).mockResolvedValue({
      status: "ok",
      data: { steps: [{ complete: true }, { complete: true }, { complete: true }], folders: [], gone: [], sharingWords: "Demo will be Shared.", privateWarnings: [] },
    });
    vi.mocked(commands.makeNewProject).mockResolvedValue({ status: "ok", data: { project: demo } });
    vi.mocked(commands.workingDocument).mockResolvedValue({ status: "ok", data: null });
    vi.mocked(commands.mapProject).mockResolvedValue(3);
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "New project…" }));
    const sheet = screen.getByRole("dialog", { name: "New project" });
    expect(within(sheet).queryByRole("textbox", { name: /folder/i })).toBeNull();
    fireEvent.change(within(sheet).getByLabelText("Name"), { target: { value: "Demo" } });
    await waitFor(() => expect(within(sheet).getByRole("button", { name: "Make the project" })).toHaveProperty("disabled", false));
    fireEvent.click(within(sheet).getByRole("button", { name: "Make the project" }));
    const toolbar = await screen.findByRole("banner", { name: "Toolbar" });
    expect(within(toolbar).getByRole("button", { name: "Demo ▾" })).toBeTruthy();
    expect(screen.queryByRole("dialog", { name: "New project" })).toBeNull();
    const head = screen.getByRole("contentinfo", { name: "Status" });
    // The map starts in an effect once the project's view is drawn: wait for it, never assume it ran.
    await waitFor(() => expect(commands.mapProject).toHaveBeenCalledTimes(1));
    expect(commands.mapProject).toHaveBeenCalledWith("p1", expect.anything(), expect.anything());
    const channel = channels[channels.length - 1];
    act(() => channel.onmessage({ kind: "started", job: 3, words: "mapping Demo", total: 13 }));
    expect(within(head).getByText("mapping Demo: 0 of 13")).toBeTruthy();

    // A first map takes over the window (S297): the build view opens by itself, over everything behind it and
    // under an ask of the app, which comes after it.
    const build = await screen.findByRole("dialog", { name: "The map of Demo" });
    expect(toolbar.hasAttribute("inert")).toBe(true);
    expect(head.hasAttribute("inert")).toBe(true);
    expect(build.compareDocumentPosition(screen.getByTestId("ask")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // It says what the status bar says, from the same two channels.
    const told = channels[channels.length - 2] as unknown as { onmessage: (f: unknown) => void };
    act(() => told.onmessage({ kind: "doing", step: "reading", words: "Reading the documents", reading: ["01-brief.docx"], things: 12, links: 7, counted: { done: 3, total: 13 } }));
    expect(within(build).getByText("Reading the documents")).toBeTruthy();
    expect(within(build).getByText("01-brief.docx")).toBeTruthy();
    expect(within(head).getByText("Reading the documents: 3 of 13")).toBeTruthy();
    // Stop in the view stops the map the status bar shows.
    vi.mocked(commands.cancelJob).mockResolvedValue(true);
    fireEvent.click(within(build).getByRole("button", { name: "Stop" }));
    expect(commands.cancelJob).toHaveBeenCalledWith(3);
    // Carry on working closes the view; the map goes on in the status bar, which gives the window back.
    fireEvent.click(within(build).getByRole("button", { name: "Carry on working" }));
    expect(screen.queryByRole("dialog", { name: "The map of Demo" })).toBeNull();
    expect(toolbar.hasAttribute("inert")).toBe(false);
    expect(within(head).getByText("Reading the documents: 3 of 13")).toBeTruthy();
    expect(within(head).getByRole("button", { name: "Stop" })).toBeTruthy();
    // When the map ends the view does not come back by itself.
    act(() => channel.onmessage({ kind: "finished", words: "Mapped Demo: 13 files seen, 13 read." }));
    expect(screen.queryByRole("dialog", { name: "The map of Demo" })).toBeNull();
  });

  it("never opens the build view for a later map: the status bar offers Watch, which opens it (S297)", async () => {
    vi.mocked(commands.mapProject).mockResolvedValue(9);
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    const head = screen.getByRole("contentinfo", { name: "Status" });
    // No map runs: nothing to watch.
    expect(within(head).queryByRole("button", { name: "Watch" })).toBeNull();
    fireEvent.click(within(head).getByRole("button", { name: "Map this folder" }));
    const channel = channels[channels.length - 1];
    const told = channels[channels.length - 2] as unknown as { onmessage: (f: unknown) => void };
    act(() => channel.onmessage({ kind: "started", job: 9, words: "mapping Demo", total: 13 }));
    expect(screen.queryByRole("dialog", { name: "The map of Demo" })).toBeNull();
    expect(within(head).getByRole("button", { name: "Watch" })).toBeTruthy();
    act(() => told.onmessage({ kind: "doing", step: "reading", words: "Reading the documents", reading: ["01-brief.docx"], things: 12, links: 7, counted: { done: 3, total: 13 } }));
    expect(screen.queryByRole("dialog", { name: "The map of Demo" })).toBeNull();

    fireEvent.click(within(head).getByRole("button", { name: "Watch" }));
    const build = screen.getByRole("dialog", { name: "The map of Demo" });
    expect(within(build).getByText("Reading the documents")).toBeTruthy();
    expect(within(build).getByRole("group", { name: "So far" }).textContent).toBe("12 things7 links");
    // The view stays when the map ends, saying how, until it is closed; then no map runs and Watch is gone.
    act(() => channel.onmessage({ kind: "finished", words: "Mapped Demo: 13 files seen, 13 read." }));
    expect(within(build).getByRole("status").textContent).toBe("Mapped Demo: 13 files seen, 13 read.");
    fireEvent.click(within(build).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog", { name: "The map of Demo" })).toBeNull();
    expect(within(head).queryByRole("button", { name: "Watch" })).toBeNull();
  });

  it("draws the Wiki a map is writing in the build view and in the Wiki view, which keeps its page when the map ends (S299)", async () => {
    vi.mocked(commands.mapProject).mockResolvedValue(9);
    const page = (path: string, title: string) => ({ path, title, bodyMd: "", writtenByRun: null, asOf: "2026-11-17T22:10:00Z", blocks: [{ kind: "paragraph" as const, text: `What the Wiki keeps of ${title}.` }] });
    vi.mocked(commands.codexPage).mockImplementation((_project, path) => Promise.resolve({ status: "ok", data: page(path, path === "index.md" ? "Case index" : "plan.md") }));
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    const head = screen.getByRole("contentinfo", { name: "Status" });
    fireEvent.click(within(head).getByRole("button", { name: "Map this folder" }));
    const channel = channels[channels.length - 1];
    const told = channels[channels.length - 2] as unknown as { onmessage: (f: unknown) => void };
    act(() => channel.onmessage({ kind: "started", job: 9, words: "mapping Demo", total: 13 }));
    // The map's own channel tells the plan and each page; the window keeps them whether or not a view is open.
    const plan = { kind: "wikiPlan", total: 2, growing: false, folders: [{ name: "Pages", pages: [{ path: "index.md", title: "Case index", number: 2, waits: false }] }, { name: "documents", pages: [{ path: "documents/d1/source.md", title: "plan.md", number: 1, waits: false }] }] };
    const source = { kind: "wikiPage", path: "documents/d1/source.md", title: "plan.md", number: 1, total: 2 };
    act(() => told.onmessage(plan));
    act(() => told.onmessage({ ...source, state: "writing", done: 0 }));

    fireEvent.click(within(head).getByRole("button", { name: "Watch" }));
    const wiki = within(screen.getByRole("dialog", { name: "The map of Demo" })).getByRole("complementary", { name: "Wiki" });
    expect(within(wiki).getByRole("status", { name: "The Wiki now" }).textContent).toBe("Writing page 1 of 2plan.md");
    expect(within(wiki).getByText("Case index").closest("li")?.className).toBe("wiki-row to-come");
    await act(async () => told.onmessage({ ...source, state: "written", done: 1, written: 1 }));
    expect(within(wiki).getByRole("article", { name: "Wiki page: plan.md" }).textContent).toContain("What the Wiki keeps of plan.md.");
    fireEvent.click(screen.getByRole("button", { name: "Carry on working" }));

    // The Wiki view at the centre draws the same map, and the page opened there stays when the map ends.
    fireEvent.click(within(screen.getByRole("region", { name: "What it knows" })).getByRole("button", { name: "Wiki" }));
    const centre = screen.getByRole("main", { name: "Document" });
    expect((await within(centre).findByRole("status", { name: "The Wiki now" })).textContent).toContain("Wiki pages written: 1 of 2");
    await act(async () => fireEvent.click(within(centre).getByRole("button", { name: "plan.md" })));
    const open = within(centre).getByRole("article", { name: "Wiki page: plan.md" });
    await act(async () => told.onmessage({ kind: "wikiPage", path: "index.md", title: "Case index", number: 2, total: 2, state: "written", done: 2 }));
    vi.mocked(commands.codexTree).mockResolvedValue({ status: "ok", data: { front: "index.md", folders: [{ name: "Pages", pages: [{ path: "index.md", title: "Case index" }] }] } });
    await act(async () => channel.onmessage({ kind: "finished", words: "Mapped Demo: 13 files seen, 13 read." }));
    expect(within(centre).getByRole("article", { name: "Wiki page: plan.md" })).toBe(open);
    expect(vi.mocked(commands.codexPage).mock.calls.map((c) => c[1])).not.toContain("index.md");
  });

  it("opens Settings at Models from what the Start screen says is missing (S422)", async () => {
    vi.mocked(commands.listProjects).mockResolvedValue({ status: "ok", data: [] });
    vi.mocked(commands.readiness).mockResolvedValue({ status: "ok", data: { ready: false, lines: [{ name: "A model for decisions", ready: false, optional: false, words: "Add its host." }] } });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Set up models…" }));
    expect(screen.getByRole("tab", { name: "Models" }).getAttribute("aria-selected")).toBe("true");
    vi.mocked(commands.readiness).mockResolvedValue({ status: "ok", data: { ready: true, lines: [] } });
    fireEvent.click(screen.getByRole("button", { name: /Back/ }));
    // Read again on leaving Settings: once the models are there, nothing is asked for.
    await waitFor(() => expect(screen.queryByRole("region", { name: "Get ready" })).toBeNull());
  });

  it("makes nothing when the sheet is cancelled", async () => {
    vi.mocked(commands.checkNewProject).mockResolvedValue({
      status: "ok",
      data: { steps: [{ complete: false, missing: "Give the project a name." }, { complete: false }, { complete: true }], folders: [], gone: [], sharingWords: "", privateWarnings: [] },
    });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "New project…" }));
    const sheet = screen.getByRole("dialog", { name: "New project" });
    expect(await within(sheet).findByText("Give the project a name.")).toBeTruthy();
    fireEvent.click(within(sheet).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog", { name: "New project" })).toBeNull();
    expect(commands.makeNewProject).not.toHaveBeenCalled();
  });

  it("does not map a project that was only selected until asked to", async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    expect(screen.getByRole("button", { name: "Map this folder" })).toBeTruthy();
    expect(commands.mapProject).not.toHaveBeenCalled();
  });

  it("hands an opened project to the core to map on its own, and Map them now starts the person's map (S047)", async () => {
    vi.mocked(commands.mapNewFiles).mockResolvedValue(4);
    vi.mocked(commands.mapProject).mockResolvedValue(5);
    vi.mocked(commands.extractionBudget).mockResolvedValue({
      status: "ok",
      data: {
        tokens: 500,
        words: "",
        waiting: ["notes/signage-proof.md"],
        waitingWords: "1 file waits: this month's extraction budget of 500 tokens is reached.",
      },
    });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    // The core is asked as the project opens; the person's map is not started.
    await waitFor(() => expect(commands.mapNewFiles).toHaveBeenCalledTimes(1));
    expect(commands.mapNewFiles).toHaveBeenCalledWith("p1", expect.anything(), expect.anything());
    expect(commands.mapProject).not.toHaveBeenCalled();
    // Nothing is shown until the core sends a frame; then its progress and what it did are.
    const head = screen.getByRole("contentinfo", { name: "Status" });
    expect(within(head).getByRole("button", { name: "Map this folder" })).toBeTruthy();
    const own = channels[channels.length - 1];
    act(() => own.onmessage({ kind: "started", job: 4, words: "mapping Demo", total: 14 }));
    expect(within(head).getByText("mapping Demo: 0 of 14")).toBeTruthy();
    const pane = screen.getByRole("complementary", { name: "Project" });
    expect(within(pane).queryByRole("button", { name: "Map them now" })).toBeNull();
    act(() =>
      own.onmessage({
        kind: "finished",
        words: "Mapped Demo: 14 files seen, 1 read. 1 file waits: this month's extraction budget of 500 tokens is reached.",
      }),
    );
    // The files that wait are said in Sources, read again once the map has finished.
    await waitFor(() => expect(commands.extractionBudget).toHaveBeenCalledTimes(2));
    expect(await within(pane).findByText("1 file waits: this month's extraction budget of 500 tokens is reached.")).toBeTruthy();
    fireEvent.click(await within(pane).findByRole("button", { name: "Map them now" }));
    await waitFor(() => expect(commands.mapProject).toHaveBeenCalledTimes(1));
    expect(commands.mapProject).toHaveBeenCalledWith("p1", expect.anything(), expect.anything());
    expect(commands.mapNewFiles).toHaveBeenCalledTimes(1);
  });

  it("maps the selected project's folder: progress, then what it did and a note per file", async () => {
    vi.mocked(commands.mapProject).mockResolvedValue(9);
    vi.mocked(commands.cancelJob).mockResolvedValue(true);
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    fireEvent.click(screen.getByRole("button", { name: "Map this folder" }));
    expect(commands.mapProject).toHaveBeenCalledWith("p1", expect.anything(), expect.anything());
    const channel = channels[channels.length - 1];
    act(() => channel.onmessage({ kind: "started", job: 9, words: "mapping Demo", total: 13 }));
    act(() => channel.onmessage({ kind: "progress", done: 4, total: 13 }));
    expect(screen.getByText("mapping Demo: 4 of 13")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(commands.cancelJob).toHaveBeenCalledWith(9);
    act(() =>
      channel.onmessage({
        kind: "finished",
        words: "Mapped Demo: 13 files seen, 12 read. It finished before it could be stopped.",
        notes: ["scan.pdf: no text could be read; it may be a scan."],
      }),
    );
    const head = screen.getByRole("contentinfo", { name: "Status" });
    expect(within(head).getByRole("status").textContent).toBe("Mapped Demo: 13 files seen, 12 read. It finished before it could be stopped.");
    expect(within(screen.getByRole("list", { name: "Notes" })).getByText("scan.pdf: no text could be read; it may be a scan.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Update map" })).toBeTruthy();
  });

  it("opens Memory from the project switcher's menu, with the lessons waiting for review (S100)", async () => {
    vi.mocked(commands.lessons).mockResolvedValue({
      status: "ok",
      data: {
        note: "Lesson writing is off until it is measured to help.",
        projects: [
          {
            project: "p1",
            name: "Demo",
            usage: "5 %: 110 of 2,200 characters",
            unavailable: null,
            archived: [],
            changes: [],
            earlierChanges: 0,
            canStartFresh: true,
            lessons: [
              {
                id: "aaaaaaaaaaaa",
                cue: "a question about who decided something",
                lesson: "look the person up in the map before reading, because the link carries the decision",
                confidence: "high",
                quarantined: true,
                source: "Learned with a project document in view.",
                standing: "Waiting for your review. It steers nothing until you keep it.",
                pinned: false,
              },
            ],
          },
        ],
        shared: [],
      },
    });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Demo ▾" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Memory…" }));
    const sheet = screen.getByRole("dialog", { name: "Memory" });
    const list = await within(sheet).findByRole("region", { name: "From your projects" });
    expect(within(list).getByText("Lesson writing is off until it is measured to help.")).toBeTruthy();
    expect(within(list).getByRole("button", { name: "Keep" })).toBeTruthy();
    expect(within(list).getByRole("button", { name: "Discard" })).toBeTruthy();
    fireEvent.click(within(sheet).getByRole("button", { name: "Close Memory" }));
    expect(screen.queryByRole("dialog", { name: "Memory" })).toBeNull();
  });

  it("holds no modules in a project's settings: the organisation's folder is chosen once, in the app's (S288)", async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Demo ▾" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Project settings…" }));
    const head = screen.getByRole("tabpanel", { name: "This project" });
    expect(await within(head).findByRole("form", { name: "Name" })).toBeTruthy();
    expect(within(head).queryByText(/^Modules:/)).toBeNull();
    expect(commands.projectModules).not.toHaveBeenCalled();
  });
});
