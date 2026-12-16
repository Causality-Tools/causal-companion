import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: {
    readiness: vi.fn(() => Promise.resolve({ status: "ok", data: { ready: true, lines: [] } })),
    theme: vi.fn(() => Promise.resolve({ status: "ok", data: false })),
    setTheme: vi.fn((d: boolean) => Promise.resolve({ status: "ok", data: d })),
    editorSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { pictures: true, harfbuzz: false } })),
    setEditorSettings: vi.fn(),
    harnessSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { settings: [], note: "", changes: [] } })),
    setHarnessSetting: vi.fn(),
    extractionBudget: vi.fn(() =>
      Promise.resolve({ status: "ok", data: { tokens: 2000000, words: "New and changed files are read on their own up to 2,000,000 tokens a month in each project.", waiting: [] } }),
    ),
    setExtractionBudget: vi.fn(),
    organisation: vi.fn(() =>
      Promise.resolve({ status: "ok", data: { name: null, words: "No folder is chosen. Choose your organisation's folder once, and every project draws on it." } }),
    ),
    setOrganisation: vi.fn(),
    savedHosts: vi.fn(() => Promise.resolve({ status: "ok", data: [] })), listHosts: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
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
    hostStates: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    tailnetStatus: vi.fn(() => Promise.resolve({ status: "ok", data: { available: false, joined: false, state: "off", words: "" } })),
    joinTailnet: vi.fn(),
    leaveTailnet: vi.fn(),
    cacheSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { lifeDays: 60, replies: 0, words: "0 replies · 0.0 MB" } })),
    modelsOffered: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    addOnModules: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    sandboxOff: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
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
    appInfo: vi.fn(() => Promise.resolve({ name: "Causal Companion", version: "0.1.0" })),
    updates: vi.fn(() => Promise.resolve({ status: "ok", data: { setUp: false, automatic: false, running: "0.1.0", lastChecked: null, state: { kind: "notChecked" } } })),
    setUpdateChecks: vi.fn(),
    checkForUpdate: vi.fn(),
    scheduledTasks: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    saveTask: vi.fn(),
    askToSchedule: vi.fn(),
    deleteTask: vi.fn(),
    listProjects: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    downloadUpdate: vi.fn(),
    help: vi.fn(() => Promise.resolve([{ heading: "What you need", lines: ["Two machines of yours."] }])),
    notices: vi.fn(() =>
      Promise.resolve([
        {
          heading: "The Word editor's fonts, each under its own licence",
          notices: [{ name: "Carlito", licence: "SIL Open Font Licence 1.1", text: "SIL OPEN FONT LICENSE Version 1.1" }],
        },
      ]),
    ),
  },
  events: {
    themeChanged: { listen: vi.fn(() => Promise.resolve(() => undefined)) },
    taskPaused: { listen: vi.fn(() => Promise.resolve(() => undefined)) },
  },
}));

import { commands } from "../bindings";
import { SettingsWindow } from "./SettingsWindow";

describe("Settings, a window of its own (S167)", () => {
  it("holds the theme, the editor's settings and the model hosts, and keeps the theme through the core", async () => {
    const { container } = render(<SettingsWindow />);
    expect(screen.getByRole("region", { name: "Appearance" })).toBeTruthy();
    // S288: the organisation's folder, which every project draws on, is chosen here once.
    expect(await screen.findByRole("region", { name: "Your organisation" })).toBeTruthy();
    expect(await screen.findByRole("region", { name: "Editor" })).toBeTruthy();
    // The Wiki's folder is no setting: it is each project's own, in its Working Folder (ADR 0121).
    expect(screen.queryByRole("region", { name: "Wiki folder" })).toBeNull();
    expect(await screen.findByLabelText(/Show pictures/)).toBeTruthy();
    expect(await screen.findByRole("region", { name: "On this computer" })).toBeTruthy();
    // S079: the search engines the web is researched on.
    expect(await screen.findByRole("region", { name: "Search engines" })).toBeTruthy();
    // S105: the harness's settings, the person's own.
    expect(await screen.findByRole("region", { name: "Harness" })).toBeTruthy();
    expect(commands.harnessSettings).toHaveBeenCalledWith(null);
    // S287: the extraction budget is the app's, one figure every project follows.
    expect(await screen.findByRole("form", { name: "Extraction budget" })).toBeTruthy();
    expect(commands.extractionBudget).toHaveBeenCalledWith(null);
    // S090: About names each font the editor ships with its licence, its text one click away.
    const about = await screen.findByRole("region", { name: "About" });
    expect(await within(about).findByText("Carlito: SIL Open Font Licence 1.1")).toBeTruthy();
    expect(within(about).getByText("SIL OPEN FONT LICENSE Version 1.1")).toBeTruthy();
    expect(within(about).getByText("Causal Companion 0.1.0, Apache-2.0.")).toBeTruthy();
    // S063: the sandbox passed its check, so add-ons and project commands may run in it.
    const sandbox = await screen.findByRole("region", { name: "Sandbox" });
    expect(await within(sandbox).findByText(/run in the macOS sandbox, which passed its check/)).toBeTruthy();
    // S106: with no secure hardware key, Security says what protects the data's key instead, as a notice.
    const security = await screen.findByRole("region", { name: "Security" });
    const said = await within(security).findByRole("status");
    expect(said.textContent).toMatch(/No secure hardware key wraps it, so the keychain alone protects it\.$/);
    fireEvent.click(screen.getByRole("button", { name: "Dark" }));
    await waitFor(() => expect(commands.setTheme).toHaveBeenCalledWith(true));
    expect(container.querySelector(".window")?.getAttribute("data-theme")).toBe("dark");
  });
});

describe("Settings › Sandbox (S063)", () => {
  it("says add-ons and project commands are installed but off, with the core's why, when the check failed", async () => {
    const off = "Add-ons and project commands are installed but off: the sandbox let a child read a file outside its folder.";
    vi.mocked(commands.sandboxOff).mockResolvedValueOnce({ status: "ok", data: off });
    render(<SettingsWindow />);
    const sandbox = await screen.findByRole("region", { name: "Sandbox" });
    expect((await within(sandbox).findByRole("status")).textContent).toBe(off);
  });
});

describe("Settings › Security (S106)", () => {
  it("says the secure hardware wraps the key, with no notice, where it does", async () => {
    const words =
      "Your data is encrypted, and its key is wrapped by this computer's secure hardware: a copy of the disk cannot be opened on another computer.";
    vi.mocked(commands.keyProtection).mockResolvedValueOnce({ status: "ok", data: { hardware: true, words } });
    render(<SettingsWindow />);
    const security = await screen.findByRole("region", { name: "Security" });
    expect(await within(security).findByText(words)).toBeTruthy();
    expect(within(security).queryByRole("status")).toBeNull();
  });

  it("says why, and what to do, when the data's key could not be unlocked", async () => {
    vi.mocked(commands.keyProtection).mockResolvedValueOnce({
      status: "error",
      error: {
        problem: "keychain/hardware-missing",
        message: "This computer can't unlock your data: its key is wrapped by secure hardware that is not here.",
        nextStep: "Use your recovery code.",
      },
    });
    render(<SettingsWindow />);
    const security = await screen.findByRole("region", { name: "Security" });
    expect(await within(security).findByText(/its key is wrapped by secure hardware that is not here\./)).toBeTruthy();
    expect(within(security).getByText(/Use your recovery code\./)).toBeTruthy();
  });
});

describe("Settings › Add-ons (S116, S117)", () => {
  it("lists each module the app carries, and a refused one with every problem the validator found", async () => {
    vi.mocked(commands.addOnModules).mockResolvedValueOnce({
      status: "ok",
      data: [
        {
          name: "notes",
          title: "Notes",
          about: "An invented module.",
          version: "1.0.0",
          tier: "D",
          kinds: ["notes.ITEM"],
          refused: [],
          added: false,
        },
        {
          name: "wrong",
          title: "Wrong",
          about: "",
          version: "0.1.0",
          tier: "D",
          kinds: [],
          refused: [
            "overlays[0].name: PERSON redeclares a base type; a module's own are named wrong.TYPE",
            "extraction.guidance: names gone.md, which the module's folder does not hold",
          ],
          added: false,
        },
      ],
    });
    render(<SettingsWindow />);
    const addOns = await screen.findByRole("region", { name: "Add-ons" });
    const notes = await within(addOns).findByRole("listitem", { name: "Notes" });
    expect(notes.textContent).toContain("Notes 1.0.0, tier D: ready to switch on in a project.");
    expect(within(notes).queryByRole("status")).toBeNull();
    const wrong = within(addOns).getByRole("listitem", { name: "Wrong" });
    const why = within(wrong).getByRole("status");
    expect(why.textContent).toContain("Refused, so it never loads: the manifest has 2 problems.");
    expect(within(why).getByText(/^overlays\[0\]\.name: PERSON redeclares a base type/)).toBeTruthy();
    expect(within(why).getByText(/^extraction\.guidance: names gone\.md/)).toBeTruthy();
    expect(wrong.textContent).not.toContain("ready to switch on");
  });

  it("lists a module added to the data folder, and one installed but off with the core's words for why (S117)", async () => {
    vi.mocked(commands.addOnModules).mockResolvedValueOnce({
      status: "ok",
      data: [
        {
          name: "jots",
          title: "Jots",
          about: "An invented module.",
          version: "1.0.0",
          tier: "D",
          kinds: ["jots.ITEM"],
          refused: [],
          added: true,
        },
        {
          name: "probe",
          title: "Probe",
          about: "",
          version: "0.1.0",
          tier: "X",
          kinds: [],
          refused: [],
          off: "Can't run on this computer yet: its server runs only in the add-on sandbox.",
          added: true,
        },
      ],
    });
    render(<SettingsWindow />);
    const addOns = await screen.findByRole("region", { name: "Add-ons" });
    const jots = await within(addOns).findByRole("listitem", { name: "Jots" });
    expect(jots.textContent).toContain("Jots 1.0.0, tier D, added to the data folder: ready to switch on in a project.");
    const probe = within(addOns).getByRole("listitem", { name: "Probe" });
    const why = within(probe).getByRole("status");
    expect(why.textContent).toBe(
      "Installed but off. Can't run on this computer yet: its server runs only in the add-on sandbox.",
    );
    expect(probe.textContent).not.toContain("ready to switch on");
    expect(probe.textContent).not.toContain("Refused");
  });

  it("says why when the add-ons cannot be listed", async () => {
    vi.mocked(commands.addOnModules).mockResolvedValueOnce({
      status: "error",
      error: { problem: "app/x", message: "The modules could not be read.", nextStep: "Report it." },
    });
    render(<SettingsWindow />);
    const addOns = await screen.findByRole("region", { name: "Add-ons" });
    expect(await within(addOns).findByText(/The modules could not be read\./)).toBeTruthy();
  });
});
