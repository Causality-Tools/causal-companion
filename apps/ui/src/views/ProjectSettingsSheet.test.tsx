import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProjectSummary_Serialize as ProjectSummary } from "../bindings";

vi.mock("../bindings", () => ({
  commands: {
    webPages: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    unreadPages: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    extractionBudget: vi.fn(() => Promise.resolve({ status: "ok", data: { tokens: 2000000, words: "", waiting: [] } })),
    setExtractionBudget: vi.fn(),
    readAgain: vi.fn(),
    addWebAddress: vi.fn(),
    removeWebPage: vi.fn(),
    workingDocument: vi.fn(),
    renameProject: vi.fn(),
    clearWorkingDocument: vi.fn(),
    deleteProject: vi.fn(),
    exportProject: vi.fn(),
    chooseWorkingDocument: vi.fn(),
    createWorkingDocument: vi.fn(),
    sharingWords: vi.fn(),
    setSharing: vi.fn(),
    projectCache: vi.fn(() => Promise.resolve({ status: "ok", data: { replies: 0, words: "0 replies · 0.0 MB" } })),
    clearCache: vi.fn(),
    projectSources: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    projectFolders: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    projectModules: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    documentTypes: vi.fn(() => Promise.resolve({ status: "ok", data: { held: [], library: [], documents: [] } })),
    takeDocumentType: vi.fn(),
    setProjectModule: vi.fn(),
    setMainModule: vi.fn(),
    harnessSettings: vi.fn(() => Promise.resolve({ status: "ok", data: { settings: [], note: "", changes: [] } })),
    setHarnessSetting: vi.fn(),
  },
  events: { foldersDropped: { listen: vi.fn(() => Promise.resolve(() => undefined)) } },
}));

import { commands } from "../bindings";
import { ProjectSettingsSheet } from "./ProjectSettingsSheet";

const reply: ProjectSummary = { id: "t", name: "Harbour reply", folder: "/reply", documents: 3, mapped: true, private: false };

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(commands.workingDocument).mockResolvedValue({ status: "ok", data: { path: "/reply/Response.docx", name: "Response.docx" } });
});

function sheet(extra: Partial<Parameters<typeof ProjectSettingsSheet>[0]> = {}) {
  const props = { project: reply, projects: [reply], mapping: false, onSaved: vi.fn(), onDocument: vi.fn(), onDeleted: vi.fn(), ...extra };
  render(<ProjectSettingsSheet {...props} />);
  return props;
}

describe("a project's settings sheet (S167)", () => {
  it("holds no harness settings of its own: they are the app's, set once for every project (S287)", async () => {
    sheet();
    expect(await screen.findByRole("form", { name: "Name" })).toBeTruthy();
    expect(screen.queryByRole("region", { name: /^Harness/ })).toBeNull();
    expect(commands.harnessSettings).not.toHaveBeenCalled();
  });

  it("renames the project, refusing a name taken in the core's words", async () => {
    vi.mocked(commands.renameProject).mockResolvedValueOnce({
      status: "error",
      error: { problem: "app/project-exists", message: "There is already a project called Company.", nextStep: "Choose another name, or open that project." },
    });
    const props = sheet();
    const name = screen.getByLabelText("The project's name");
    fireEvent.change(name, { target: { value: "Company" } });
    fireEvent.click(screen.getByRole("button", { name: "Rename" }));
    expect(await screen.findByText("There is already a project called Company.")).toBeTruthy();
    vi.mocked(commands.renameProject).mockResolvedValueOnce({ status: "ok", data: { ...reply, name: "Lamp Room reply" } });
    fireEvent.change(name, { target: { value: "Lamp Room reply" } });
    fireEvent.click(screen.getByRole("button", { name: "Rename" }));
    await waitFor(() => expect(props.onSaved).toHaveBeenCalledWith({ ...reply, name: "Lamp Room reply" }));
  });

  it("changes or clears the Working Document", async () => {
    vi.mocked(commands.clearWorkingDocument).mockResolvedValue({ status: "ok", data: null });
    const props = sheet();
    const section = screen.getByRole("region", { name: "Working Document" });
    expect(await within(section).findByText("Response.docx")).toBeTruthy();
    fireEvent.click(within(section).getByRole("button", { name: "Clear it" }));
    await waitFor(() => expect(props.onDocument).toHaveBeenCalledWith(null));
    expect(await within(section).findByRole("button", { name: "Choose a Word file…" })).toBeTruthy();
  });

  it("deletes the project only when the core's dialog says so", async () => {
    vi.mocked(commands.deleteProject).mockResolvedValueOnce({ status: "ok", data: false });
    const props = sheet();
    fireEvent.click(screen.getByRole("button", { name: "Delete project…" }));
    await waitFor(() => expect(commands.deleteProject).toHaveBeenCalledWith("t"));
    expect(props.onDeleted).not.toHaveBeenCalled();
    vi.mocked(commands.deleteProject).mockResolvedValueOnce({ status: "ok", data: true });
    fireEvent.click(screen.getByRole("button", { name: "Delete project…" }));
    await waitFor(() => expect(props.onDeleted).toHaveBeenCalled());
  });

  it("exports under a passphrase typed twice, saying the core's words, and nothing on Cancel (S108)", async () => {
    sheet();
    const section = screen.getByRole("form", { name: "Export" });
    const button = within(section).getByRole("button", { name: "Export…" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
    const pass = within(section).getByLabelText("Passphrase") as HTMLInputElement;
    const again = within(section).getByLabelText("The passphrase again") as HTMLInputElement;
    expect(pass.type).toBe("password");
    expect(again.type).toBe("password");
    fireEvent.change(pass, { target: { value: "nine lamps over the quay" } });
    fireEvent.change(again, { target: { value: "nine lamps over the quai" } });
    vi.mocked(commands.exportProject).mockResolvedValueOnce({
      status: "error",
      error: {
        problem: "app/passphrases-differ",
        message: "The two passphrases are not the same.",
        nextStep: "Nothing was written. Type the passphrase again in both boxes, then export again.",
      },
    });
    fireEvent.click(button);
    expect(await screen.findByText("The two passphrases are not the same.")).toBeTruthy();
    expect(commands.exportProject).toHaveBeenCalledWith("t", "nine lamps over the quay", "nine lamps over the quai");

    // Cancel in the system's dialog: nothing said, and the passphrase is kept to try again.
    fireEvent.change(again, { target: { value: "nine lamps over the quay" } });
    vi.mocked(commands.exportProject).mockResolvedValueOnce({ status: "ok", data: null });
    fireEvent.click(button);
    await waitFor(() => expect(commands.exportProject).toHaveBeenCalledTimes(2));
    expect(screen.queryByText("The two passphrases are not the same.")).toBeNull();
    expect(pass.value).toBe("nine lamps over the quay");

    const words = "Harbour reply was exported to /away/Harbour reply export 2026-11-11. It opens only with the passphrase you chose, which is kept nowhere: keep it with the export.";
    vi.mocked(commands.exportProject).mockResolvedValueOnce({ status: "ok", data: { folder: "/away/Harbour reply export 2026-11-11", words } });
    fireEvent.click(button);
    expect(await within(section).findByText(words)).toBeTruthy();
    expect(pass.value).toBe("");
    expect(again.value).toBe("");
  });
});
