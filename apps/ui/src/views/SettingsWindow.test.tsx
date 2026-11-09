import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: {
    theme: vi.fn(() => Promise.resolve({ status: "ok", data: false })),
    setTheme: vi.fn((d: boolean) => Promise.resolve({ status: "ok", data: d })),
    editorSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { pictures: true, harfbuzz: false } })),
    setEditorSettings: vi.fn(),
    listHosts: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    hostStates: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    cacheSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { lifeDays: 60, replies: 0, words: "0 replies · 0.0 MB" } })),
    modelsOffered: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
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
    // S090: About names each font the editor ships with its licence, its text one click away.
    const about = await screen.findByRole("region", { name: "About" });
    expect(await within(about).findByText("Carlito: SIL Open Font Licence 1.1")).toBeTruthy();
    expect(within(about).getByText("SIL OPEN FONT LICENSE Version 1.1")).toBeTruthy();
    expect(within(about).getByText("Causal Companion 0.1.0, Apache-2.0.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Dark" }));
    await waitFor(() => expect(commands.setTheme).toHaveBeenCalledWith(true));
    expect(container.querySelector(".window")?.getAttribute("data-theme")).toBe("dark");
  });
});
