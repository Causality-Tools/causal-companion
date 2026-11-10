import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: {
    theme: vi.fn(() => Promise.resolve({ status: "ok", data: false })),
    setTheme: vi.fn((d: boolean) => Promise.resolve({ status: "ok", data: d })),
    editorSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { pictures: true, harfbuzz: false } })),
    setEditorSettings: vi.fn(),
    harnessSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { settings: [], note: "", changes: [] } })),
    setHarnessSetting: vi.fn(),
    listHosts: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    searchEngines: vi.fn(() => Promise.resolve({ status: "ok", data: { engines: [], hasBraveKey: false, searxng: null, keyNote: null } })),
    setSearchEngine: vi.fn(),
    setSearxng: vi.fn(),
    setSearchKey: vi.fn(),
    hostStates: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    tailnetStatus: vi.fn(() => Promise.resolve({ status: "ok", data: { available: false, joined: false, state: "off", words: "" } })),
    joinTailnet: vi.fn(),
    leaveTailnet: vi.fn(),
    cacheSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { lifeDays: 60, replies: 0, words: "0 replies · 0.0 MB" } })),
    modelsOffered: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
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
    fontLicences: vi.fn(() =>
      Promise.resolve([{ font: "Carlito", licence: "SIL Open Font Licence 1.1", text: "SIL OPEN FONT LICENSE Version 1.1" }]),
    ),
  },
  events: { themeChanged: { listen: vi.fn(() => Promise.resolve(() => undefined)) } },
}));

import { commands } from "../bindings";
import { SettingsWindow } from "./SettingsWindow";

describe("Settings, a window of its own (S167)", () => {
  it("holds the theme, the editor's settings and the model hosts, and keeps the theme through the core", async () => {
    const { container } = render(<SettingsWindow />);
    expect(screen.getByRole("region", { name: "Appearance" })).toBeTruthy();
    expect(await screen.findByRole("region", { name: "Editor" })).toBeTruthy();
    expect(await screen.findByLabelText(/Show pictures/)).toBeTruthy();
    expect(await screen.findByRole("region", { name: "On this computer" })).toBeTruthy();
    // S079: the search engines the web is researched on.
    expect(await screen.findByRole("region", { name: "Search engines" })).toBeTruthy();
    // S105: the harness's settings, the person's own.
    expect(await screen.findByRole("region", { name: "Harness" })).toBeTruthy();
    expect(commands.harnessSettings).toHaveBeenCalledWith(null);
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
