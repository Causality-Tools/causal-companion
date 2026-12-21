import { forwardRef, StrictMode, useEffect, useImperativeHandle } from "react";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProjectSummary_Serialize } from "./bindings";

// The app's own settings are tested with their sections; here the page shows a line in their place.
vi.mock("./views/SettingsWindow", () => ({ SettingsSections: () => <p>The app's settings</p> }));
// The app's questions are tested on their own (views/Question.test.tsx).
vi.mock("./views/Question", () => ({ QuestionTakeover: () => null }));
// A project's settings are tested with the projects (App.projects.test.tsx).
vi.mock("./views/ProjectSettingsSheet", () => ({ ProjectSettingsSheet: () => <p>The project's settings</p> }));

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
    startCount: vi.fn(),
    cancelJob: vi.fn(),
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
    workingDocument: vi.fn(),
    workingFiles: vi.fn(),
    windowLayout: vi.fn(),
    setWindowLayout: vi.fn((l: unknown) => Promise.resolve({ status: "ok", data: l })),
    projectFolders: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    projectSources: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    graphSlice: vi.fn(() => Promise.resolve({ status: "ok", data: { nodes: [], edges: [] } })),
    graphGrowth: vi.fn(() => Promise.resolve({ status: "ok", data: { nodes: [], edges: [], goneNodes: [], goneEdges: [], newest: 0, more: false, restart: false, hidden: 0 } })),
    wikiFolder: vi.fn(() => Promise.resolve({ status: "ok", data: { words: "" } })),
    codexTree: vi.fn(() => Promise.resolve({ status: "ok", data: { folders: [] } })),
    codexPage: vi.fn(),
    codexNodePage: vi.fn(),
    annotateCodexPage: vi.fn(),
    lastAnswer: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    undoFileChange: vi.fn(),
    documentText: vi.fn(),
    listHosts: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    pullOffer: vi.fn(),
    pullModel: vi.fn(),
    hostStates: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    tailnetStatus: vi.fn(() => Promise.resolve({ status: "ok", data: { available: false, joined: false, state: "off", words: "" } })),
    joinTailnet: vi.fn(),
    leaveTailnet: vi.fn(),
    cacheSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { lifeDays: 60, replies: 0, words: "0 replies · 0.0 MB" } })),
    editorSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { pictures: true, harfbuzz: false } })),
    setEditorSettings: vi.fn(),
    chooseWorkingDocument: vi.fn(),
    createWorkingDocument: vi.fn(),
    openWorkingInWord: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    askUnsaved: vi.fn(),
    openDocumentFile: vi.fn(),
    deckSlides: vi.fn(),
    setUnsaved: vi.fn(() => Promise.resolve(null)),
    lessons: vi.fn(() => Promise.resolve({ status: "ok", data: { note: "", projects: [], shared: [] } })),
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
  },
  events: {
    foldersDropped: { listen: vi.fn(() => Promise.resolve(() => undefined)) },
    saveThenClose: { listen: vi.fn(() => Promise.resolve(() => undefined)) },
    themeChanged: { listen: vi.fn(() => Promise.resolve(() => undefined)) },
    taskPaused: { listen: vi.fn(() => Promise.resolve(() => undefined)) },
  },
  Channel: class {},
}));

// eigenpal's editor cannot run in jsdom: a stand-in Working Document with an outline, unsaved on demand.
const scrolled: string[] = [];
let dirty: (() => void) | null = null;
const saves = vi.fn(() => Promise.resolve(true));
vi.mock("./views/WorkingEditor", () => ({
  default: forwardRef(function Stub(
    props: { project?: string; onState?: (s: unknown) => void; onCannotOpen?: (f: unknown) => void },
    ref: React.Ref<{ save: () => Promise<boolean>; scrollTo: (id: string) => void }>,
  ) {
    useImperativeHandle(ref, () => ({ save: saves, scrollTo: (id: string) => void scrolled.push(id) }));
    const outline = [
      { text: "2 Requirements", level: 1, blockId: "b2" },
      { text: "2.1 Security", level: 2, blockId: "b21" },
    ];
    useEffect(() => {
      // As the real editor does, asked for a project with no Working Document it hears the core's failure.
      if (props.project !== undefined && props.project !== "p1") {
        const failure = { code: "app/no-working-document", message: "The project has no Working Document.", nextStep: "Choose a Word file in the Working Folder, or create one." };
        void Promise.resolve().then(() => props.onCannotOpen?.(failure));
        return;
      }
      props.onState?.({ name: "Harbour response.docx", unsaved: false, outline });
      dirty = () => props.onState?.({ name: "Harbour response.docx", unsaved: true, outline });
    }, []);
    return <section aria-label="Working Document: Harbour response.docx">the document</section>;
  }),
}));

import { commands, events } from "./bindings";
import { App } from "./App";

const demo: ProjectSummary_Serialize = {
  id: "p1",
  name: "Demo",
  folder: "/samples/demo-folder",
  documents: 13,
  mapped: true,
  private: false,
  workingDocument: "Harbour response.docx",
  edited: "today",
};
const other: ProjectSummary_Serialize = { id: "p2", name: "Company", folder: "/company", documents: 412, mapped: true, private: true, mappedOn: "2 Nov 2026" };

beforeEach(() => {
  vi.clearAllMocks();
  scrolled.length = 0;
  dirty = null;
  vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
  vi.mocked(commands.inAppModelsNotice).mockResolvedValue({ status: "ok", data: null });
  vi.mocked(commands.listProjects).mockResolvedValue({ status: "ok", data: [demo, other] });
  vi.mocked(commands.checkDataFolder).mockResolvedValue({ status: "ok", data: { what: "The data folder can be written to: /data" } });
  vi.mocked(commands.windowLayout).mockResolvedValue({
    status: "ok",
    data: { projectOpen: true, companionOpen: true, projectWidth: 300, companionWidth: 360 },
  });
  vi.mocked(commands.workingDocument).mockImplementation((p: string) =>
    Promise.resolve({ status: "ok", data: p === "p1" ? { path: "/samples/demo-folder/Harbour response.docx", name: "Harbour response.docx" } : null }),
  );
  vi.mocked(commands.workingFiles).mockResolvedValue({
    status: "ok",
    data: {
      folder: "demo-folder",
      files: [
        { name: "01-exhibition-plan.md", path: "01-exhibition-plan.md", depth: 0, folder: false, doc: "d1", working: false, wiki: false },
        { name: "Harbour response.docx", path: "Harbour response.docx", depth: 0, folder: false, working: true, wiki: false },
      ],
      backups: 1,
    },
  });
});

async function openDemo() {
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /^Demo/ }));
  return await screen.findByRole("banner", { name: "Toolbar" });
}

describe("the start screen (S164)", () => {
  it("shows the recent projects, each with its Working Document and when it was edited, and New project", async () => {
    render(<App />);
    const recent = await screen.findByRole("main", { name: "Recent projects" });
    const card = await within(recent).findByRole("button", { name: /^Demo/ });
    expect(card.textContent).toContain("Working Document: Harbour response.docx");
    expect(card.textContent).toContain("edited today");
    expect(within(recent).getByRole("button", { name: /^Company/ }).textContent).toContain("No Working Document");
    expect(within(recent).getByRole("button", { name: "+ New project…" })).toBeTruthy();
    expect(screen.queryByRole("banner", { name: "Toolbar" })).toBeNull();
  });

  it("says there are none yet, and why the projects could not be listed", async () => {
    vi.mocked(commands.listProjects).mockResolvedValue({
      status: "error",
      error: { problem: "keychain/missing", message: "This computer can't unlock your data: its key is missing from the keychain.", nextStep: "Use your recovery code." },
    });
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("This computer can't unlock your data");
    expect(alert.textContent).toContain("Use your recovery code.");
  });

  it("shows the data folder's check only when it fails", async () => {
    const { unmount } = render(<App />);
    await screen.findByRole("button", { name: /^Demo/ });
    expect(screen.queryByText(/The data folder can be written to/)).toBeNull();
    unmount();
    vi.mocked(commands.checkDataFolder).mockResolvedValue({
      status: "error",
      error: {
        problem: "desktop/data-folder-not-writable",
        message: "The app can't write to its data folder, /data (permission denied).",
        nextStep: "Check the disk has space and that you can write to that folder, then restart the app.",
      },
    });
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("The app can't write to its data folder, /data (permission denied).");
    expect(alert.textContent).not.toContain("desktop/data-folder-not-writable");
  });

  it("says so when the core cannot describe the app", async () => {
    vi.mocked(commands.appInfo).mockRejectedValue("the core is not answering");
    render(<App />);
    expect((await screen.findByRole("alert")).textContent).toContain("The app could not describe itself: the core is not answering");
  });
});

describe("the recovery code (S107)", () => {
  const shut = {
    status: "error" as const,
    error: { problem: "keychain/missing", message: "This computer can't unlock your data: its key is missing from the keychain.", nextStep: "Use your recovery code." },
  };

  it("shows a code the core just made once, in 7 groups of 5, and asks for nothing to be typed back", async () => {
    vi.mocked(commands.recovery).mockResolvedValueOnce({ status: "ok", data: { code: "0A1B2-C3D4E-5F6G7-H8J9K-MNPQR-STVWX-YZ012", entry: false, replacesKey: false } });
    render(<App />);
    const sheet = await screen.findByRole("dialog", { name: "Your recovery code" });
    const code = within(sheet).getByLabelText("Recovery code");
    expect(code.textContent).toBe("0A1B2-C3D4E-5F6G7-H8J9K-MNPQR-STVWX-YZ012");
    expect(code.textContent?.split("-").map((g) => g.length)).toEqual([5, 5, 5, 5, 5, 5, 5]);
    expect(sheet.textContent).toContain("It is shown only this once");
    // Nothing is typed back: the sheet has no field, only the button that puts it away.
    expect(within(sheet).queryByRole("textbox")).toBeNull();
    fireEvent.click(within(sheet).getByRole("button", { name: "I've kept it" }));
    expect(screen.queryByRole("dialog", { name: "Your recovery code" })).toBeNull();
    expect(document.body.textContent).not.toContain("0A1B2-C3D4E");
    // The window asked the core once, and nothing starts again: this is a first run, not a recovery.
    expect(commands.recovery).toHaveBeenCalledTimes(1);
    expect(commands.restartApp).not.toHaveBeenCalled();
  });

  it("shows no code and no entry in everyday use, nor an entry the core did not offer", async () => {
    const { unmount } = render(<App />);
    await screen.findByRole("button", { name: /^Demo/ });
    expect(screen.queryByRole("dialog", { name: "Your recovery code" })).toBeNull();
    expect(screen.queryByRole("form", { name: "Use your recovery code" })).toBeNull();
    unmount();
    // The data cannot be unlocked, and the core does not offer the code's entry (a locked keychain, say).
    vi.mocked(commands.listProjects).mockResolvedValue(shut);
    render(<App />);
    await screen.findByRole("alert");
    expect(screen.queryByRole("form", { name: "Use your recovery code" })).toBeNull();
  });

  it("offers the code's entry where the core says to, says when a code doesn't match, and shows the new code once before the app starts again", async () => {
    vi.mocked(commands.listProjects).mockResolvedValue(shut);
    vi.mocked(commands.recovery).mockResolvedValueOnce({ status: "ok", data: { code: null, entry: true, replacesKey: false } });
    render(<App />);
    const form = await screen.findByRole("form", { name: "Use your recovery code" });
    const field = within(form).getByLabelText("Recovery code");
    const restore = within(form).getByRole("button", { name: "Restore my data" });
    expect((restore as HTMLButtonElement).disabled).toBe(true);

    // A wrong code: the core's words, shown where it was typed.
    vi.mocked(commands.recover).mockResolvedValueOnce({
      status: "error",
      error: { problem: "recovery/wrong-code", message: "That code doesn't match.", nextStep: "Check it against the code you kept, group by group, and type it again." },
    });
    fireEvent.change(field, { target: { value: "wrong wrong wrong" } });
    fireEvent.click(restore);
    await waitFor(() => expect(within(form).getByRole("alert").textContent).toContain("That code doesn't match."));
    expect(commands.recover).toHaveBeenLastCalledWith("wrong wrong wrong");
    expect(screen.queryByRole("dialog", { name: "Your recovery code" })).toBeNull();

    // The right code: the core restores the data and hands over the code that replaces it, shown once.
    vi.mocked(commands.recover).mockResolvedValueOnce({ status: "ok", data: "ZZZZZ-YYYYY-XXXXX-WWWWW-VVVVV-TTTTT-SSSSS" });
    fireEvent.change(field, { target: { value: "0a1b2 c3d4e 5f6g7 h8j9k mnpqr stvwx yz012" } });
    fireEvent.click(restore);
    const sheet = await screen.findByRole("dialog", { name: "Your recovery code" });
    expect(commands.recover).toHaveBeenLastCalledWith("0a1b2 c3d4e 5f6g7 h8j9k mnpqr stvwx yz012");
    expect(within(sheet).getByLabelText("Recovery code").textContent).toBe("ZZZZZ-YYYYY-XXXXX-WWWWW-VVVVV-TTTTT-SSSSS");
    expect(sheet.textContent).toContain("the one you typed no longer works");
    expect(screen.queryByRole("form", { name: "Use your recovery code" })).toBeNull();
    expect(commands.restartApp).not.toHaveBeenCalled();
    // Kept: the app starts again, to open the restored data.
    fireEvent.click(within(sheet).getByRole("button", { name: "I've kept it: open my data" }));
    expect(commands.restartApp).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog", { name: "Your recovery code" })).toBeNull();
  });

  it("puts the code away only by its own button: Escape does nothing and the sheet has no Close, at first run and after a recovery", async () => {
    // First run: the only time this code is shown.
    vi.mocked(commands.recovery).mockResolvedValueOnce({ status: "ok", data: { code: "0A1B2-C3D4E-5F6G7-H8J9K-MNPQR-STVWX-YZ012", entry: false, replacesKey: false } });
    const { unmount } = render(<App />);
    let sheet = await screen.findByRole("dialog", { name: "Your recovery code" });
    expect(within(sheet).queryByRole("button", { name: /Close/ })).toBeNull();
    expect(within(sheet).getAllByRole("button").map((b) => b.textContent)).toEqual(["I've kept it"]);
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.keyDown(sheet, { key: "Escape" });
    sheet = screen.getByRole("dialog", { name: "Your recovery code" });
    expect(within(sheet).getByLabelText("Recovery code").textContent).toBe("0A1B2-C3D4E-5F6G7-H8J9K-MNPQR-STVWX-YZ012");
    unmount();

    // After a recovery the typed code no longer works, so the new one stays up and the app does not start again.
    vi.mocked(commands.listProjects).mockResolvedValue(shut);
    vi.mocked(commands.recovery).mockResolvedValueOnce({ status: "ok", data: { code: null, entry: true, replacesKey: false } });
    vi.mocked(commands.recover).mockResolvedValueOnce({ status: "ok", data: "ZZZZZ-YYYYY-XXXXX-WWWWW-VVVVV-TTTTT-SSSSS" });
    render(<App />);
    const form = await screen.findByRole("form", { name: "Use your recovery code" });
    fireEvent.change(within(form).getByLabelText("Recovery code"), { target: { value: "0a1b2 c3d4e 5f6g7 h8j9k mnpqr stvwx yz012" } });
    fireEvent.click(within(form).getByRole("button", { name: "Restore my data" }));
    sheet = await screen.findByRole("dialog", { name: "Your recovery code" });
    expect(within(sheet).queryByRole("button", { name: /Close/ })).toBeNull();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(within(screen.getByRole("dialog", { name: "Your recovery code" })).getByLabelText("Recovery code").textContent).toBe(
      "ZZZZZ-YYYYY-XXXXX-WWWWW-VVVVV-TTTTT-SSSSS",
    );
    expect(commands.restartApp).not.toHaveBeenCalled();
  });

  it("says beside the code's entry that this computer's key will be replaced, only where the core says it holds one to other data", async () => {
    const wrongKey = {
      status: "error" as const,
      error: { problem: "store/wrong-key", message: "This computer's key does not open this data.", nextStep: "Use your recovery code." },
    };
    vi.mocked(commands.listProjects).mockResolvedValue(wrongKey);
    vi.mocked(commands.recovery).mockResolvedValueOnce({ status: "ok", data: { code: null, entry: true, replacesKey: true } });
    const { unmount } = render(<App />);
    let form = await screen.findByRole("form", { name: "Use your recovery code" });
    const note = within(form).getByRole("note");
    expect(note.textContent).toContain("This computer already holds a key, and it opens other data");
    expect(note.textContent).toContain("Restoring replaces it");
    // Said before anything is restored: the core has not been asked to recover.
    expect(commands.recover).not.toHaveBeenCalled();
    unmount();

    // A computer with no key of its own has nothing to replace, and is told nothing of it.
    vi.mocked(commands.listProjects).mockResolvedValue(shut);
    vi.mocked(commands.recovery).mockResolvedValueOnce({ status: "ok", data: { code: null, entry: true, replacesKey: false } });
    render(<App />);
    form = await screen.findByRole("form", { name: "Use your recovery code" });
    expect(within(form).queryByRole("note")).toBeNull();
  });

  it("keeps the code on show when the window asks twice, as a development build does, and only the first is handed it", async () => {
    vi.mocked(commands.recovery).mockResolvedValueOnce({ status: "ok", data: { code: "0A1B2-C3D4E-5F6G7-H8J9K-MNPQR-STVWX-YZ012", entry: false, replacesKey: false } });
    render(
      <StrictMode>
        <App />
      </StrictMode>,
    );
    const sheet = await screen.findByRole("dialog", { name: "Your recovery code" });
    await waitFor(() => expect(commands.recovery).toHaveBeenCalledTimes(2));
    await screen.findByRole("button", { name: /^Demo/ });
    expect(within(sheet).getByLabelText("Recovery code").textContent).toBe("0A1B2-C3D4E-5F6G7-H8J9K-MNPQR-STVWX-YZ012");
  });

  it("says so when a new code could not be kept", async () => {
    vi.mocked(commands.recovery).mockResolvedValueOnce({
      status: "error",
      error: { problem: "recovery/not-kept", message: "A new recovery code could not be kept (the disk is full).", nextStep: "Check the data folder can be written to and the disk is not full, then quit the app and open it again." },
    });
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("A new recovery code could not be kept (the disk is full).");
  });
});

describe("in-app models (S017)", () => {
  it("says in the status bar when in-app models are off for this session, as the core tells it", async () => {
    const off = "In-app models are off for this session: their worker stopped twice within a minute.";
    vi.mocked(commands.inAppModelsNotice).mockResolvedValue({ status: "ok", data: off });
    await openDemo();
    const status = screen.getByRole("contentinfo", { name: "Status" });
    expect((await within(status).findByRole("status")).textContent).toBe(off);
    expect(commands.inAppModelsNotice).toHaveBeenCalled();
  });

  it("shows no notice while all is well", async () => {
    await openDemo();
    const status = screen.getByRole("contentinfo", { name: "Status" });
    await waitFor(() => expect(commands.inAppModelsNotice).toHaveBeenCalled());
    expect(within(status).queryByRole("status")).toBeNull();
  });
});

describe("the document-first window (S164)", () => {
  it("puts the Working Document in the centre, the project pane on the left and the Companion pane on the right", async () => {
    const toolbar = await openDemo();
    expect(within(toolbar).getByRole("button", { name: "Demo ▾" })).toBeTruthy();
    expect(await within(toolbar).findByText("Harbour response.docx")).toBeTruthy();
    expect(within(toolbar).getByText("Saved")).toBeTruthy();
    expect(within(toolbar).getByRole("button", { name: "Open in Word" })).toBeTruthy();
    const centre = screen.getByRole("main", { name: "Document" });
    expect(await within(centre).findByRole("region", { name: "Working Document: Harbour response.docx" })).toBeTruthy();
    const project = screen.getByRole("complementary", { name: "Project" });
    expect(within(project).getByRole("region", { name: "Sources" })).toBeTruthy();
    expect(await within(project).findByText("01-exhibition-plan.md")).toBeTruthy();
    expect(within(project).getByText("Backups (1)")).toBeTruthy();
    expect(within(project).getByRole("button", { name: "Graph" })).toBeTruthy();
    expect(screen.getByRole("complementary", { name: "Companion" })).toBeTruthy();
    const status = screen.getByRole("contentinfo", { name: "Status" });
    expect(within(status).getByText("Shared")).toBeTruthy();
    expect(within(status).getByRole("button", { name: "Update map" })).toBeTruthy();
    expect(screen.queryByRole("tab")).toBeNull();
  });

  it("says Unsaved changes in the toolbar, and choosing a heading in the outline scrolls the editor to it", async () => {
    const toolbar = await openDemo();
    await screen.findByRole("region", { name: "Working Document: Harbour response.docx" });
    act(() => dirty?.());
    expect(within(toolbar).getByText("Unsaved changes")).toBeTruthy();
    const outline = screen.getByRole("region", { name: "Outline" });
    fireEvent.click(within(outline).getByRole("button", { name: "2.1 Security" }));
    expect(scrolled).toEqual(["b21"]);
  });

  it("collapses each pane from the toolbar and keeps the layout through the core", async () => {
    const toolbar = await openDemo();
    await waitFor(() => expect((screen.getByRole("complementary", { name: "Project" }) as HTMLElement).style.width).toBe("300px"));
    fireEvent.click(within(toolbar).getByRole("button", { name: "Project" }));
    expect(screen.queryByRole("complementary", { name: "Project" })).toBeNull();
    expect(commands.setWindowLayout).toHaveBeenLastCalledWith({ projectOpen: false, companionOpen: true, projectWidth: 300, companionWidth: 360 });
    fireEvent.click(within(toolbar).getByRole("button", { name: "Companion" }));
    expect(screen.queryByRole("complementary", { name: "Companion" })).toBeNull();
    fireEvent.click(within(toolbar).getByRole("button", { name: "Project" }));
    const pane = await screen.findByRole("complementary", { name: "Project" });
    fireEvent.keyDown(within(pane).getByRole("separator", { name: "Resize the project pane" }), { key: "ArrowRight" });
    await waitFor(() => expect(commands.setWindowLayout).toHaveBeenLastCalledWith(expect.objectContaining({ projectWidth: 316 })));
  });

  it("folds the project pane by itself in a narrow window, brings it back with the room, and leaves one the person opened (S270)", async () => {
    const wide = (px: number) =>
      act(() => {
        window.innerWidth = px;
        window.dispatchEvent(new Event("resize"));
      });
    try {
      await openDemo();
      await screen.findByRole("complementary", { name: "Project" });
      const kept = vi.mocked(commands.setWindowLayout).mock.calls.length;
      wide(1100);
      expect(screen.queryByRole("complementary", { name: "Project" })).toBeNull();
      // The fold is the window's, not the person's: nothing of it is kept.
      expect(vi.mocked(commands.setWindowLayout).mock.calls.length).toBe(kept);
      wide(1280);
      expect(await screen.findByRole("complementary", { name: "Project" })).toBeTruthy();
      // Unfolded by the person from its edge, it stays open however narrow the window, until they fold it.
      wide(1100);
      fireEvent.click(screen.getByRole("separator", { name: "Unfold the project pane" }));
      expect(await screen.findByRole("complementary", { name: "Project" })).toBeTruthy();
      wide(1000);
      expect(screen.getByRole("complementary", { name: "Project" })).toBeTruthy();
    } finally {
      wide(1280);
    }
  });

  it("resizes and folds each pane from its own divider, and unfolds it from the edge it leaves (S258)", async () => {
    await openDemo();
    const project = await screen.findByRole("complementary", { name: "Project" });
    await waitFor(() => expect(project.style.width).toBe("300px"));
    // Dragged, the divider resizes its pane and the width is kept.
    const divider = within(project).getByRole("separator", { name: "Resize the project pane" });
    fireEvent.pointerDown(divider, { clientX: 300 });
    fireEvent(window, new MouseEvent("pointermove", { clientX: 340 }));
    fireEvent(window, new MouseEvent("pointerup", { clientX: 340 }));
    await waitFor(() => expect(commands.setWindowLayout).toHaveBeenLastCalledWith(expect.objectContaining({ projectOpen: true, projectWidth: 340 })));
    // Dragged under the pane's least width, it folds, keeping the width it had.
    fireEvent.pointerDown(within(screen.getByRole("complementary", { name: "Project" })).getByRole("separator", { name: "Resize the project pane" }), { clientX: 340 });
    fireEvent(window, new MouseEvent("pointermove", { clientX: 120 }));
    fireEvent(window, new MouseEvent("pointerup", { clientX: 120 }));
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Project" })).toBeNull());
    expect(commands.setWindowLayout).toHaveBeenLastCalledWith(expect.objectContaining({ projectOpen: false, projectWidth: 340 }));
    // Folded, it leaves its edge at the window's side: clicked, the pane is back at the width it had.
    fireEvent.click(screen.getByRole("separator", { name: "Unfold the project pane" }));
    const back = await screen.findByRole("complementary", { name: "Project" });
    expect(back.style.width).toBe("340px");
    expect(screen.queryByRole("separator", { name: "Unfold the project pane" })).toBeNull();
    // The Companion's divider folds it on a double-click, and its edge unfolds it when dragged.
    const companion = screen.getByRole("complementary", { name: "Companion" });
    fireEvent.doubleClick(within(companion).getByRole("separator", { name: "Resize the Companion pane" }));
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Companion" })).toBeNull());
    expect(commands.setWindowLayout).toHaveBeenLastCalledWith(expect.objectContaining({ companionOpen: false, companionWidth: 360 }));
    fireEvent.pointerMove(screen.getByRole("separator", { name: "Unfold the Companion pane" }), { buttons: 1 });
    expect((await screen.findByRole("complementary", { name: "Companion" })).style.width).toBe("360px");
    // From the keyboard: Enter on a divider folds its pane.
    fireEvent.keyDown(within(screen.getByRole("complementary", { name: "Companion" })).getByRole("separator", { name: "Resize the Companion pane" }), { key: "Enter" });
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Companion" })).toBeNull());
  });

  it("opens a file chosen in the project pane read only over the Companion pane, and comes back to the chat", async () => {
    vi.mocked(commands.documentText).mockResolvedValue({ status: "ok", data: { title: "01-exhibition-plan.md", text: "Lanterns of the Estuary.", pages: [] } });
    await openDemo();
    fireEvent.click(await screen.findByRole("button", { name: "01-exhibition-plan.md" }));
    const companion = screen.getByRole("complementary", { name: "Companion" });
    expect(await within(companion).findByText("Read only")).toBeTruthy();
    expect(within(companion).getByText("Lanterns of the Estuary.")).toBeTruthy();
    expect(screen.getByRole("region", { name: "Working Document: Harbour response.docx" })).toBeTruthy();
    vi.mocked(commands.openDocumentFile).mockResolvedValue({
      status: "error",
      error: { problem: "app/document-gone", message: "01-exhibition-plan.md could not be found.", nextStep: "Check it has not been moved or renamed, then choose it again." },
    });
    fireEvent.click(within(companion).getByRole("button", { name: "Open the file" }));
    await waitFor(() => expect(commands.openDocumentFile).toHaveBeenCalledWith("p1", "d1"));
    expect(await within(companion).findByText("01-exhibition-plan.md could not be found.")).toBeTruthy();
    fireEvent.click(within(companion).getByRole("button", { name: "← Back to the chat" }));
    expect(within(companion).queryByText("Read only")).toBeNull();
  });

  it("shows the map with Choose or create a Working Document when the project has none", async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /^Company/ }));
    const centre = await screen.findByRole("main", { name: "Document" });
    expect(await within(centre).findByRole("heading", { name: "Choose or create a Working Document" })).toBeTruthy();
    expect(within(centre).getByRole("button", { name: "Choose a Word file…" })).toBeTruthy();
    expect(within(screen.getByRole("contentinfo", { name: "Status" })).getByText("Private")).toBeTruthy();
    vi.mocked(commands.chooseWorkingDocument).mockResolvedValue({ status: "ok", data: { path: "/company/Pack.docx", name: "Pack.docx" } });
    fireEvent.click(within(centre).getByRole("button", { name: "Choose a Word file…" }));
    expect(await within(centre).findByRole("region", { name: "Working Document: Harbour response.docx" })).toBeTruthy();
  });

  it("asks Save, Don't save or Cancel before switching project with unsaved changes", async () => {
    const toolbar = await openDemo();
    await screen.findByRole("region", { name: "Working Document: Harbour response.docx" });
    act(() => dirty?.());
    vi.mocked(commands.askUnsaved).mockResolvedValue({ status: "ok", data: "cancel" });
    fireEvent.click(within(toolbar).getByRole("button", { name: "Demo ▾" }));
    fireEvent.click(within(toolbar).getByRole("menuitemradio", { name: /^Company/ }));
    await waitFor(() => expect(commands.askUnsaved).toHaveBeenCalledWith("Harbour response.docx"));
    expect(within(toolbar).getByRole("button", { name: "Demo ▾" })).toBeTruthy();
    vi.mocked(commands.askUnsaved).mockResolvedValue({ status: "ok", data: "save" });
    fireEvent.click(within(toolbar).getByRole("button", { name: "Demo ▾" }));
    fireEvent.click(within(toolbar).getByRole("menuitemradio", { name: /^Company/ }));
    expect(await screen.findByRole("button", { name: "Company ▾" })).toBeTruthy();
    expect(saves).toHaveBeenCalled();
  });

  it("opens a project with no Working Document on its chooser after one with a document, never on a failure (S304)", async () => {
    const toolbar = await openDemo();
    await screen.findByRole("region", { name: "Working Document: Harbour response.docx" });
    fireEvent.click(within(toolbar).getByRole("button", { name: "Demo ▾" }));
    fireEvent.click(within(toolbar).getByRole("menuitemradio", { name: /^Company/ }));
    expect(await screen.findByRole("button", { name: "Company ▾" })).toBeTruthy();
    expect(await screen.findByRole("heading", { name: "Choose or create a Working Document" })).toBeTruthy();
    expect(screen.queryByText("The Working Document can't be opened")).toBeNull();
    expect(screen.queryByText("The project has no Working Document.")).toBeNull();
  });

  it("opens Settings as a page over the window from the cog and on ⌘,, follows the theme chosen there, and closes the project to the start screen (S277)", async () => {
    let themed: ((e: { payload: { dark: boolean } }) => void) | null = null;
    vi.mocked(events.themeChanged.listen).mockImplementation((cb) => {
      themed = cb as unknown as typeof themed;
      return Promise.resolve(() => undefined);
    });
    const toolbar = await openDemo();
    // No Settings button in the toolbar: the cog is at the bottom left, in the status bar.
    expect(within(toolbar).queryByRole("button", { name: "Settings" })).toBeNull();
    fireEvent.click(within(screen.getByRole("contentinfo", { name: "Status" })).getByRole("button", { name: "Settings" }));
    const page = screen.getByRole("region", { name: "Settings" });
    // The open project's settings first, then the app's a tab away; the project stays behind the page.
    expect(within(within(page).getByRole("tabpanel", { name: "This project" })).getByText("The project's settings")).toBeTruthy();
    fireEvent.click(within(page).getByRole("tab", { name: "General" }));
    expect(within(within(page).getByRole("tabpanel", { name: "General" })).getByText("The app's settings")).toBeTruthy();
    expect(screen.getByRole("main", { name: "Document" })).toBeTruthy();
    expect(commands.openSettings).not.toHaveBeenCalled();
    fireEvent.click(within(page).getByRole("button", { name: "← Back" }));
    expect(screen.queryByRole("region", { name: "Settings" })).toBeNull();
    fireEvent.keyDown(window, { key: ",", metaKey: true });
    expect(screen.getByRole("region", { name: "Settings" })).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("region", { name: "Settings" })).toBeNull();
    expect(document.querySelector(".window")?.getAttribute("data-theme")).toBe("light");
    await waitFor(() => expect(themed).not.toBeNull());
    act(() => themed?.({ payload: { dark: true } }));
    expect(document.querySelector(".window")?.getAttribute("data-theme")).toBe("dark");
    fireEvent.click(within(toolbar).getByRole("button", { name: "Demo ▾" }));
    fireEvent.click(within(toolbar).getByRole("menuitem", { name: "Close project" }));
    expect(await screen.findByRole("main", { name: "Recent projects" })).toBeTruthy();
    expect(screen.getByText("Version 0.1.0")).toBeTruthy();
  });

  it("keeps the rest of the window working when a pane's content fails", async () => {
    vi.mocked(commands.workingFiles).mockResolvedValue({ status: "ok", data: { folder: "x", files: 5, backups: 0 } as never });
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    await openDemo();
    const project = screen.getByRole("complementary", { name: "Project" });
    expect(await within(project).findByText(/^The project pane could not be shown/)).toBeTruthy();
    expect(within(project).getByRole("button", { name: "Try again" })).toBeTruthy();
    expect(screen.getByRole("complementary", { name: "Companion" })).toBeTruthy();
    expect(await screen.findByRole("region", { name: "Working Document: Harbour response.docx" })).toBeTruthy();
  });
});
