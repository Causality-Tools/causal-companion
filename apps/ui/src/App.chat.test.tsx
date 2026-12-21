import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AnswerView_Serialize, AskResult_Serialize, Failure, JobFrame, ProjectSummary_Serialize, TurnFrame } from "./bindings";

const channels: { onmessage: (f: TurnFrame & JobFrame) => void }[] = [];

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

  Channel: class {
    onmessage: (f: unknown) => void = () => {};
    constructor() {
      channels.push(this);
    }
  },
}));

import { commands } from "./bindings";
import { App } from "./App";

type Asked = { status: "ok"; data: AskResult_Serialize } | { status: "error"; error: Failure };

const demo: ProjectSummary_Serialize = { id: "p1", name: "Demo", folder: "/Users/someone/demo-folder", documents: 13, mapped: true, private: false };
const question = "What led to the delay, and who decided it?";
const answer: AnswerView_Serialize = {
  run: "ask-1",
  claims: [
    {
      text: "Cover for the loaned works was not confirmed in time.",
      citations: [{ doc: "d41c", start: 412, end: 530, snippet: "could not confirm cover", title: "board/minutes-14-march.md", number: 1 }],
      supported: true,
    },
    {
      text: "The Director decided to move the opening.",
      citations: [
        { doc: "9e07", start: 88, end: 135, snippet: "I have decided", title: "mail/director.eml", number: 2 },
        { doc: "d41c", start: 412, end: 530, snippet: "could not confirm cover", title: "board/minutes-14-march.md", number: 1 },
      ],
      supported: true,
    },
  ],
  caveats: [],
  verification: { verified: true, supported: 2, unsupported: 0 },
  made: {
    checks: [{ name: "Sources", passed: true, words: "Every claim cites what the run was shown." }],
    reading: { words: "Read in full: 2 documents.", inFull: ["board/minutes-14-march.md", "mail/director.eml"], inParts: [], searchedOnly: [], notRead: [] },
    answeredBy: [{ role: "planner", model: "qwen3.8:27b", host: "studio.local:31434" }],
    harness: "not yet recorded",
  },
};

/** An ask the test settles when it chooses, so the stream can be watched mid-way. */
function held() {
  let settle: (r: Asked) => void = () => undefined;
  vi.mocked(commands.ask).mockReturnValue(new Promise<Asked>((r) => (settle = r)));
  return (r: Asked) => act(async () => settle(r));
}

const lastChannel = () => channels[channels.length - 1];
const send = (f: TurnFrame | JobFrame) => act(() => lastChannel().onmessage(f as TurnFrame & JobFrame));

beforeEach(() => {
  vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
  vi.mocked(commands.checkDataFolder).mockResolvedValue({ status: "ok", data: { what: "The data folder can be written to: /data" } });
  vi.mocked(commands.listProjects).mockResolvedValue({ status: "ok", data: [demo] });
  vi.mocked(commands.graphSlice).mockResolvedValue({ status: "ok", data: { nodes: [], edges: [] } });
  vi.mocked(commands.graphGrowth).mockResolvedValue({ status: "ok", data: { nodes: [], edges: [], goneNodes: [], goneEdges: [], newest: 0, more: false, restart: false, hidden: 0 } });
  vi.mocked(commands.codexTree).mockResolvedValue({ status: "ok", data: { folders: [] } });
  vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [] });
  vi.mocked(commands.lastAnswer).mockResolvedValue({ status: "ok", data: null });
  vi.mocked(commands.cancelAsk).mockResolvedValue(true);
});

async function chooseAndAsk() {
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
  const chat = screen.getByRole("complementary", { name: "Companion" });
  expect(await within(chat).findByText("Ask a question about Demo.")).toBeTruthy();
  const form = within(chat).getByRole("form", { name: "Ask" });
  fireEvent.change(within(form).getByLabelText("Your question"), { target: { value: question } });
  fireEvent.submit(form);
  return { chat, form };
}

describe("asking in the window", () => {
  it("streams the turn's steps, then delivers the answer with its numbered, titled sources", async () => {
    const settle = held();
    const { chat, form } = await chooseAndAsk();
    expect(commands.ask).toHaveBeenCalledWith("p1", question, null, null, null, expect.anything());
    expect(within(chat).getByText(question)).toBeTruthy();
    expect(within(form).getByRole("button", { name: "Ask" })).toHaveProperty("disabled", true);
    send({ kind: "stepStarted", step: 1, words: "Reading 2 documents in full", role: "part reader", model: "qwen3.8:27b", host: "studio.local:31434" });
    send({ kind: "token", effect: 1, text: "The minutes of 14 March", tokens: 1 });
    expect(within(chat).getByText("Working: Reading 2 documents in full")).toBeTruthy();
    expect(within(chat).getByText("By the part reader · qwen3.8:27b on studio.local:31434 · 1 token streamed")).toBeTruthy();
    expect(within(chat).getByText("working…")).toBeTruthy();
    // What the model writes is seen as it comes, said to be unchecked, and gone once the answer is here (S430).
    expect(within(chat).getByRole("region", { name: "Writing, not checked yet" }).textContent).toBe("The minutes of 14 March");
    send({ kind: "verified", verification: answer.verification });
    send({ kind: "outcome", ending: "delivered", words: "answered with 2 sources" });
    await settle({ status: "ok", data: { turn: 1, ending: "delivered", words: "Answered.", answer } });

    const delivered = within(chat).getByRole("region", { name: "Answer" });
    expect(within(chat).queryByText(/The minutes of 14 March/)).toBeNull();
    expect(within(delivered).getByText(/The Director decided to move the opening\./)).toBeTruthy();
    expect(within(delivered).getAllByRole("button", { name: "Source 1: board/minutes-14-march.md" })).toHaveLength(2);
    expect(within(delivered).getByRole("button", { name: "Source 2: mail/director.eml" }).textContent).toBe("[2]");
    expect(within(delivered).getByText("Sources checked: 2 of 2 backed")).toBeTruthy();
    expect(within(chat).getByText("planner · qwen3.8:27b on studio.local:31434")).toBeTruthy();
    expect(within(chat).getByText("Harness not yet recorded")).toBeTruthy();
    expect(within(within(chat).getByRole("article", { name: `Turn: ${question}` })).queryByRole("status")).toBeNull();
    expect(within(form).queryByRole("button", { name: "Stop" })).toBeNull();
  });

  it("lists the Working Folder's files again once a turn is answered, since the run may have changed one (S352)", async () => {
    const settle = held();
    await chooseAndAsk();
    await waitFor(() => expect(commands.workingFiles).toHaveBeenCalled());
    const before = vi.mocked(commands.workingFiles).mock.calls.length;
    send({ kind: "outcome", ending: "delivered", words: "answered with 2 sources" });
    await settle({ status: "ok", data: { turn: 1, ending: "delivered", words: "Answered.", answer } });
    await waitFor(() => expect(vi.mocked(commands.workingFiles).mock.calls.length).toBeGreaterThan(before));
  });

  it("stops on the person's word and says what came of it", async () => {
    const settle = held();
    const { chat, form } = await chooseAndAsk();
    send({ kind: "stepStarted", step: 1, words: "Reading 2 documents in full", role: "part reader" });
    fireEvent.click(within(form).getByRole("button", { name: "Stop" }));
    expect(commands.cancelAsk).toHaveBeenCalledWith("p1");
    send({ kind: "outcome", ending: "stopped", words: "Stopped, with what was done so far kept." });
    await settle({ status: "ok", data: { turn: 2, ending: "stopped", words: "Stopped, with what was done so far kept.", answer: null } });
    const turn = within(chat).getByRole("article", { name: `Turn: ${question}` });
    expect(within(turn).getByRole("status").textContent).toBe("Stopped, with what was done so far kept.");
    expect(within(chat).getByText("1 step · Stopped")).toBeTruthy();
    expect(within(chat).queryByRole("region", { name: "Answer" })).toBeNull();
    expect(within(form).queryByRole("button", { name: "Stop" })).toBeNull();
  });

  it("says when the run needs an approval nobody was there to give", async () => {
    const settle = held();
    const { chat } = await chooseAndAsk();
    const words = "Stopped: web_search needs your approval, and nobody was there to give it. Run the task where you can approve it.";
    await settle({ status: "ok", data: { turn: 3, ending: "needsApproval", words, answer: null } });
    expect(within(within(chat).getByRole("article", { name: `Turn: ${question}` })).getByRole("status").textContent).toBe(words);
  });

  it("shows a failed ask in place, under its question", async () => {
    const settle = held();
    const { chat } = await chooseAndAsk();
    await settle({
      status: "error",
      error: { problem: "app/no-chat-model", message: "No chat model is set up to answer.", nextStep: "Add a host with a chat model." },
    });
    const turn = within(chat).getByRole("article", { name: `Turn: ${question}` });
    expect(within(turn).getByRole("alert").textContent).toBe("No chat model is set up to answer.Add a host with a chat model.");
  });

  it("reopens the project's last answer under 'Your last question'", async () => {
    vi.mocked(commands.lastAnswer).mockResolvedValue({ status: "ok", data: answer });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    const chat = screen.getByRole("complementary", { name: "Companion" });
    await waitFor(() => expect(commands.lastAnswer).toHaveBeenCalledWith("p1"));
    expect(commands.chat).toHaveBeenCalledWith("p1", null);
    expect(await within(chat).findByText("Your last question")).toBeTruthy();
    expect(within(chat).getByRole("region", { name: "Answer" }).textContent).toContain("Cover for the loaned works was not confirmed in time.");
  });

  it("remembers this session's question when the project is chosen again", async () => {
    const settle = held();
    await chooseAndAsk();
    await settle({ status: "ok", data: { turn: 4, ending: "delivered", words: "Answered.", answer } });
    vi.mocked(commands.listProjects).mockResolvedValue({
      status: "ok",
      data: [demo, { id: "p2", name: "Other", folder: null, documents: 0, mapped: false, private: false }],
    });
    vi.mocked(commands.lastAnswer).mockResolvedValue({ status: "ok", data: answer });
    vi.mocked(commands.mapProject).mockResolvedValue(3);
    fireEvent.click(screen.getByRole("button", { name: "Update map" }));
    send({ kind: "finished", words: "Mapped Demo.", notes: [] });
    // Switch to the other project through the switcher, then back.
    fireEvent.click(screen.getByRole("button", { name: "Demo ▾" }));
    fireEvent.click(await screen.findByRole("menuitemradio", { name: /Other/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Other ▾" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: /Demo/ }));
    expect(await screen.findByText(question)).toBeTruthy();
    expect(screen.queryByText("Your last question")).toBeNull();
  });
});

describe("mapping in two stages", () => {
  it("shows the reading stage, then the extraction with its estimate, then the counts", async () => {
    vi.mocked(commands.mapProject).mockResolvedValue(5);
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    fireEvent.click(screen.getByRole("button", { name: "Update map" }));
    const head = screen.getByRole("contentinfo", { name: "Status" });
    send({ kind: "started", job: 5, words: "mapping Demo", total: 13 });
    send({ kind: "progress", done: 13, total: 13 });
    expect(within(head).getByText("mapping Demo: 13 of 13")).toBeTruthy();
    send({ kind: "started", job: 5, words: "extracting the map: 13 documents to read, 40 model calls on qwen3.8:27b at studio.local:31434", total: 13 });
    send({ kind: "progress", done: 2, total: 13 });
    expect(within(head).getByText("extracting the map: 13 documents to read, 40 model calls on qwen3.8:27b at studio.local:31434: 2 of 13")).toBeTruthy();
    send({
      kind: "finished",
      words: "Mapped Demo: 13 files seen, 13 read. Extracted 26 parts (0 unchanged): 41 things and 37 links added, 2 links merged, 3 dropped.",
      notes: ["Dropped 3: the quote was not found in the text."],
    });
    expect(within(head).getByRole("status").textContent).toContain("41 things and 37 links added");
    expect(within(head).getByText("Dropped 3: the quote was not found in the text.")).toBeTruthy();
  });
});

describe("search across chats", () => {
  const quay = { id: "p2", name: "Quay", folder: null, documents: 0, mapped: false, private: false };
  const lineTo4 = [
    { id: 1, question: "Who decided the opening date?", siblings: [1] },
    { id: 4, parent: 1, question: "And who signed it off?", siblings: [2, 4] },
  ];

  async function search(words: string) {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    const pane = screen.getByRole("region", { name: "Search chats" });
    const form = within(pane).getByRole("search", { name: "Search your chats" });
    fireEvent.change(within(form).getByLabelText("Words to find"), { target: { value: words } });
    fireEvent.submit(form);
    return pane;
  }

  it("searches this project or all, and opens a hit in its project's chat at its turn, highlighted", async () => {
    vi.mocked(commands.listProjects).mockResolvedValue({ status: "ok", data: [demo, quay] });
    vi.mocked(commands.chat).mockImplementation((_p: string, through: number | null) =>
      Promise.resolve({ status: "ok", data: through === 4 ? lineTo4 : [] }),
    );
    vi.mocked(commands.searchChats).mockResolvedValue({
      status: "ok",
      data: {
        hits: [
          {
            project: "p2",
            name: "Quay",
            private: false,
            title: "Who decided the opening date?",
            titleOnly: false,
            turn: 4,
            question: "And who signed it off?",
            snippet: [
              { text: "The ", hit: false },
              { text: "harbour", hit: true },
              { text: " master signed it off.", hit: false },
            ],
          },
        ],
        unsearched: [{ project: "p3", name: "Held", why: "It is open in another app." }],
      },
    });
    const pane = await search("harbour");
    expect(commands.searchChats).toHaveBeenCalledWith("harbour", false, "p1");
    fireEvent.click(within(pane).getByRole("button", { name: "All" }));
    expect(commands.searchChats).toHaveBeenLastCalledWith("harbour", true, "p1");
    const hit = await within(pane).findByRole("button", { name: /Who decided the opening date\?/ });
    expect(hit.textContent).toContain("Quay");
    expect(hit.textContent).toContain("And who signed it off?");
    expect(within(hit).getByText("harbour").tagName).toBe("MARK");
    expect(within(pane).getByRole("note").textContent).toBe("Held could not be searched: It is open in another app.");

    fireEvent.click(hit);
    expect(await screen.findByRole("button", { name: "Quay ▾" })).toBeTruthy();
    await waitFor(() => expect(commands.chat).toHaveBeenCalledWith("p2", 4));
    const chat = screen.getByRole("complementary", { name: "Companion" });
    const turn = await within(chat).findByRole("article", { name: "Turn: And who signed it off?" });
    expect(turn.getAttribute("aria-current")).toBe("true");
    expect(within(chat).getByRole("article", { name: "Turn: Who decided the opening date?" }).getAttribute("aria-current")).toBeNull();
  });

  it("shows a Private project's hit by its title only, and opens that project with no turn", async () => {
    vi.mocked(commands.listProjects).mockResolvedValue({ status: "ok", data: [demo, { ...quay, private: true }] });
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: [] });
    vi.mocked(commands.searchChats).mockResolvedValue({
      status: "ok",
      data: {
        hits: [{ project: "p2", name: "Quay", private: true, title: "Who decided the opening date?", titleOnly: true }],
        unsearched: [],
      },
    });
    const pane = await search("harbour");
    const hit = await within(pane).findByRole("button", { name: /Who decided the opening date\?/ });
    expect(hit.textContent).toBe("Who decided the opening date? · QuayPrivate: open the project to see what matched.");
    expect(within(hit).queryByRole("mark")).toBeNull();

    fireEvent.click(hit);
    expect(await screen.findByRole("button", { name: "Quay ▾" })).toBeTruthy();
    // Open now, its hits are searched again with it as the open project.
    await waitFor(() => expect(commands.searchChats).toHaveBeenLastCalledWith("harbour", false, "p2"));
    expect(commands.chat).toHaveBeenCalledWith("p2", null);
    expect(vi.mocked(commands.chat).mock.calls.every(([, through]) => through === null)).toBe(true);
  });
});
