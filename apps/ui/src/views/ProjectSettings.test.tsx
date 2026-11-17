import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  commands,
  type ProjectSummary_Serialize as ProjectSummary,
} from "../bindings";
import { ProjectSettings } from "./ProjectSettings";

vi.mock("../bindings", () => ({
  commands: {
    webPages: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    unreadPages: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    extractionBudget: vi.fn(() => Promise.resolve({ status: "ok", data: { tokens: 2000000, words: "", waiting: [] } })),
    setExtractionBudget: vi.fn(),
    readAgain: vi.fn(),
    addWebAddress: vi.fn(),
    removeWebPage: vi.fn(),
    sharingWords: vi.fn(),
    setSharing: vi.fn(),
    projectCache: vi.fn(),
    clearCache: vi.fn(),
    projectSources: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    projectFolders: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    drawOn: vi.fn(),
    drawOnWarning: vi.fn(),
  },
  events: { foldersDropped: { listen: vi.fn(() => Promise.resolve(() => undefined)) } },
}));

const open: ProjectSummary = {
  id: "p1",
  name: "Open",
  folder: "/open",
  documents: 3,
  mapped: true,
  private: false,
};
const words =
  "Open will be Private: only this computer and the hosts you trust with Private will read it, its saved model replies will stay in its own file and go when it is deleted, and nothing it learns will leave it.";

describe("a project's settings", () => {
  beforeEach(() => {
    vi.mocked(commands.sharingWords).mockReset();
    vi.mocked(commands.setSharing).mockReset();
    vi.mocked(commands.projectCache).mockResolvedValue({
      status: "ok",
      data: { replies: 3, words: "3 replies · under 0.1 MB, in your shared saved replies: a call another project already made is never made again." },
    });
  });

  it("holds only what is the project's own: no extraction budget and no saved replies, which are the app's (S287)", async () => {
    render(<ProjectSettings project={open} projects={[open]} onSaved={vi.fn()} />);
    expect(await screen.findByRole("group", { name: "Sharing" })).toBeTruthy();
    expect(screen.queryByLabelText("Tokens a month")).toBeNull();
    expect(screen.queryByRole("region", { name: "Saved replies" })).toBeNull();
    expect(commands.projectCache).not.toHaveBeenCalled();
  });

  it("says what making it Private changes before saving, and saves only on a yes", async () => {
    vi.mocked(commands.sharingWords).mockResolvedValue({
      status: "ok",
      data: words,
    });
    vi.mocked(commands.setSharing).mockResolvedValue({
      status: "ok",
      data: { ...open, private: true },
    });
    const onSaved = vi.fn();
    render(<ProjectSettings project={open} projects={[open]} onSaved={onSaved} />);
    expect((screen.getByLabelText(/^Shared/) as HTMLInputElement).checked).toBe(
      true,
    );
    fireEvent.click(screen.getByLabelText(/^Private/));
    expect(await screen.findByText(words)).toBeTruthy();
    expect(commands.sharingWords).toHaveBeenCalledWith("p1", true);
    expect(commands.setSharing).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Make it Private" }));
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith({ ...open, private: true }),
    );
    expect(commands.setSharing).toHaveBeenCalledWith("p1", true);
  });

  it("changes nothing when the person cancels", async () => {
    vi.mocked(commands.sharingWords).mockResolvedValue({
      status: "ok",
      data: words,
    });
    render(<ProjectSettings project={open} projects={[open]} onSaved={vi.fn()} />);
    fireEvent.click(screen.getByLabelText(/^Private/));
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(screen.queryByText(words)).toBeNull();
    expect((screen.getByLabelText(/^Shared/) as HTMLInputElement).checked).toBe(
      true,
    );
    expect(commands.setSharing).not.toHaveBeenCalled();
  });

  it("says why when the change cannot be saved, and leaves the project as it was", async () => {
    vi.mocked(commands.sharingWords).mockResolvedValue({
      status: "ok",
      data: words,
    });
    vi.mocked(commands.setSharing).mockResolvedValue({
      status: "error",
      error: {
        problem: "store/database",
        message: "The project's file refused the change (disk full).",
        nextStep: "Try again.",
      },
    });
    const onSaved = vi.fn();
    render(<ProjectSettings project={open} projects={[open]} onSaved={onSaved} />);
    fireEvent.click(screen.getByLabelText(/^Private/));
    fireEvent.click(
      await screen.findByRole("button", { name: "Make it Private" }),
    );
    expect(
      await screen.findByText(
        /The project's file refused the change \(disk full\)\./,
      ),
    ).toBeTruthy();
    expect(onSaved).not.toHaveBeenCalled();
  });
});
