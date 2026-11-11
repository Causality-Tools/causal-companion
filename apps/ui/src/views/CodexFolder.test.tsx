import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { WorkspaceFolderView_Serialize } from "../bindings";

vi.mock("../bindings", () => ({
  commands: { codexFolder: vi.fn(), setCodexFolder: vi.fn(), dismissCodexFolderNotice: vi.fn() },
}));

import { commands } from "../bindings";
import { CodexFolderQuestion, CodexFolderSettings } from "./CodexFolder";

const notAsked: WorkspaceFolderView_Serialize = {
  state: "notAsked",
  folder: null,
  words: "No folder is chosen for the Codex yet.",
  notice: null,
  edited: [],
};
const chosen: WorkspaceFolderView_Serialize = {
  state: "chosen",
  folder: "/Users/someone/Codex",
  words: "The Codex is mirrored into /Users/someone/Codex, one way.",
  notice: null,
  edited: [],
};
const ok = (data: WorkspaceFolderView_Serialize) => ({ status: "ok" as const, data });

beforeEach(() => {
  vi.clearAllMocks();
});

describe("The first launch's question (S058)", () => {
  it("asks while the core says it is not asked, and hands Choose to the core's dialog", async () => {
    vi.mocked(commands.codexFolder).mockResolvedValue(ok(notAsked));
    vi.mocked(commands.setCodexFolder).mockResolvedValue(ok(chosen));
    render(<CodexFolderQuestion />);
    const question = await screen.findByRole("region", { name: "The Codex's folder" });
    fireEvent.click(within(question).getByRole("button", { name: "Choose a folder…" }));
    await waitFor(() => expect(commands.setCodexFolder).toHaveBeenCalledWith(true));
    await waitFor(() => expect(screen.queryByRole("region", { name: "The Codex's folder" })).toBeNull());
  });

  it("keeps Not now, and is not asked again once answered", async () => {
    vi.mocked(commands.codexFolder).mockResolvedValue(ok(notAsked));
    vi.mocked(commands.setCodexFolder).mockResolvedValue(ok({ ...notAsked, state: "declined" }));
    render(<CodexFolderQuestion />);
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    await waitFor(() => expect(commands.setCodexFolder).toHaveBeenCalledWith(false));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Not now" })).toBeNull());
  });

  it("is not asked when a folder is chosen, and says a failed mirror with Dismiss", async () => {
    const failed = { ...chosen, notice: "The Codex's folder /Users/someone/Codex could not be written (it is not there)." };
    vi.mocked(commands.codexFolder).mockResolvedValue(ok(failed));
    vi.mocked(commands.dismissCodexFolderNotice).mockResolvedValue(ok(chosen));
    render(<CodexFolderQuestion />);
    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText(failed.notice)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Not now" })).toBeNull();
    fireEvent.click(within(alert).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(commands.dismissCodexFolderNotice).toHaveBeenCalled());
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });

  it("shows a refused folder in the core's words", async () => {
    vi.mocked(commands.codexFolder).mockResolvedValue(ok(notAsked));
    vi.mocked(commands.setCodexFolder).mockResolvedValue({
      status: "error",
      error: {
        problem: "app/codex-folder-unwritable",
        message: "The Codex was not mirrored into /Volumes/shut: a file could not be written there.",
        nextStep: "Choose a folder you can write to.",
      },
    });
    render(<CodexFolderQuestion />);
    fireEvent.click(await screen.findByRole("button", { name: "Choose a folder…" }));
    expect(await screen.findByText("The Codex was not mirrored into /Volumes/shut: a file could not be written there.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Not now" })).toBeTruthy();
  });
});

describe("Settings › Codex folder (S058)", () => {
  it("says where the Codex is mirrored, offers a change, and names the files edited by hand", async () => {
    vi.mocked(commands.codexFolder).mockResolvedValue(ok({ ...chosen, edited: ["Memo (p1)/overview.md"] }));
    vi.mocked(commands.setCodexFolder).mockResolvedValue(ok(chosen));
    render(<CodexFolderSettings />);
    const section = await screen.findByRole("region", { name: "Codex folder" });
    expect(await within(section).findByText(chosen.words)).toBeTruthy();
    const edited = within(section).getByLabelText("Edited in the folder");
    expect(within(edited).getByText("Memo (p1)/overview.md")).toBeTruthy();
    expect(within(edited).getByText(/never read back/)).toBeTruthy();
    fireEvent.click(within(section).getByRole("button", { name: "Change folder…" }));
    await waitFor(() => expect(commands.setCodexFolder).toHaveBeenCalledWith(true));
  });

  it("offers a folder after Not now", async () => {
    vi.mocked(commands.codexFolder).mockResolvedValue(ok({ ...notAsked, state: "declined", words: "Not mirrored." }));
    render(<CodexFolderSettings />);
    const section = await screen.findByRole("region", { name: "Codex folder" });
    expect(await within(section).findByRole("button", { name: "Choose a folder…" })).toBeTruthy();
  });
});
