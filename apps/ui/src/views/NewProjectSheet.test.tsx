import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { DraftCheckView_Serialize as DraftCheckView, NewProjectDraft, ProjectSummary_Serialize as ProjectSummary } from "../bindings";

let drop: ((e: { payload: { id: number; names: string[] } }) => void) | null = null;
vi.mock("../bindings", () => ({
  commands: {
    checkNewProject: vi.fn(),
    makeNewProject: vi.fn(),
    pickFolder: vi.fn(),
    pickWordFile: vi.fn(),
    askBackup: vi.fn(),
    droppedFolders: vi.fn(),
  },
  events: {
    foldersDropped: {
      listen: vi.fn((cb) => {
        drop = cb;
        return Promise.resolve(() => undefined);
      }),
    },
  },
}));

import { commands } from "../bindings";
import { NewProjectSheet } from "./NewProjectSheet";

const company: ProjectSummary = { id: "c", name: "Company project", folder: "/company", documents: 412, mapped: true, private: true, mappedOn: "3 Nov 2026" };
const warning = "Company project is Private. Answers in Harbour reply that use it become Private too: only this computer and hosts you trust with Private will read them.";

/** The core's check, worked out here as the core would for these tests. */
function checked(d: NewProjectDraft): { status: "ok"; data: DraftCheckView } {
  const one =
    d.folders.length === 0
      ? "Add a folder: the first is the Working Folder."
      : d.name.trim() === ""
        ? "Give the project a name."
        : d.folders.some((f) => f.path === "/company" && !f.keep)
          ? "company is already the project Company project's folder: use the project or keep the folder."
          : undefined;
  const two = d.document.kind === "undecided" ? "Choose a Word file, create a new one, or skip." : undefined;
  return {
    status: "ok",
    data: {
      steps: [
        { complete: !one, missing: one },
        { complete: !two, missing: two },
        { complete: true },
      ],
      folders: d.folders.map((f) =>
        f.path === "/company" && !f.keep
          ? { path: f.path, name: "company", project: "c", projectName: "Company project" }
          : { path: f.path, name: f.path.split("/").pop() ?? f.path },
      ),
      gone: [],
      sharingWords: d.private ? `${d.name} will be Private: only this computer…` : `${d.name} will be Shared: hosts on this computer…`,
      privateWarnings: !d.private && d.drawOn.includes("c") ? [warning] : [],
    },
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  drop = null;
  vi.mocked(commands.checkNewProject).mockImplementation((d: NewProjectDraft) => Promise.resolve(checked(d)));
});

describe("a new project on one sheet (S165, S425)", () => {
  it("is made from a folder alone, which names it, once nothing is missing", async () => {
    const reply: ProjectSummary = { id: "t", name: "Harbour reply", folder: "/replys/harbour", documents: 0, mapped: false, private: false };
    vi.mocked(commands.makeNewProject).mockResolvedValue({ status: "ok", data: { project: reply } });
    vi.mocked(commands.pickFolder).mockResolvedValue({ status: "ok", data: { path: "/replys/harbour", name: "harbour" } });
    vi.mocked(commands.pickWordFile).mockResolvedValue({ status: "ok", data: { path: "/replys/harbour/Response.docx", name: "Response.docx" } });
    vi.mocked(commands.askBackup).mockResolvedValue({ status: "ok", data: "make" });
    const onCreated = vi.fn();
    render(<NewProjectSheet projects={[company]} onCreated={onCreated} onCancel={vi.fn()} />);
    const makeIt = () => screen.getByRole("button", { name: "Make the project" }) as HTMLButtonElement;
    expect(await screen.findByText("Add a folder: the first is the Working Folder.")).toBeTruthy();
    expect(makeIt().disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Add a folder…" }));
    expect(await screen.findByText("Working Folder")).toBeTruthy();
    expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("harbour");
    await waitFor(() => expect(makeIt().disabled).toBe(false));
    fireEvent.click(makeIt());
    await waitFor(() => expect(onCreated).toHaveBeenCalledWith(reply));
    expect(commands.makeNewProject).toHaveBeenCalledWith({
      name: "harbour",
      folders: [{ path: "/replys/harbour", keep: false }],
      working: 0,
      drawOn: [],
      document: { kind: "skip" },
      private: false,
    });
  });

  it("takes a name of the person's, a project to draw on and a Word document, all in one go", async () => {
    const reply: ProjectSummary = { id: "t", name: "Harbour reply", folder: "/replys/harbour", documents: 0, mapped: false, private: false };
    vi.mocked(commands.makeNewProject).mockResolvedValue({ status: "ok", data: { project: reply } });
    vi.mocked(commands.pickFolder).mockResolvedValue({ status: "ok", data: { path: "/replys/harbour", name: "harbour" } });
    vi.mocked(commands.pickWordFile).mockResolvedValue({ status: "ok", data: { path: "/replys/harbour/Response.docx", name: "Response.docx" } });
    vi.mocked(commands.askBackup).mockResolvedValue({ status: "ok", data: "make" });
    const onCreated = vi.fn();
    render(<NewProjectSheet projects={[company]} onCreated={onCreated} onCancel={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Harbour reply" } });
    fireEvent.click(screen.getByRole("button", { name: "Add a folder…" }));
    expect(await screen.findByText("Working Folder")).toBeTruthy();
    expect((screen.getByLabelText("Name") as HTMLInputElement).value, "the person's name stays").toBe("Harbour reply");
    fireEvent.change(screen.getByLabelText("Add a project…"), { target: { value: "c" } });
    expect(await screen.findByText("Project · Private · 412 documents · mapped 3 Nov 2026")).toBeTruthy();
    fireEvent.click(screen.getByText("A Word document to write in"));
    const step2 = await screen.findByRole("region", { name: "Working Document" });
    expect(within(step2).getByText("harbour")).toBeTruthy();
    fireEvent.click(within(step2).getByRole("button", { name: "Choose a Word file…" }));
    await waitFor(() => expect(commands.pickWordFile).toHaveBeenCalledWith("/replys/harbour", "Choose the Word file you are writing"));
    expect(commands.askBackup).toHaveBeenCalledWith("Response.docx");
    expect(await within(step2).findByText("Chosen: Response.docx, after a backup copy is made")).toBeTruthy();
    expect(await screen.findByText(warning)).toBeTruthy();
    expect(screen.getByText(/^Harbour reply will be Shared/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Make the project" }));
    await waitFor(() => expect(onCreated).toHaveBeenCalledWith(reply));
    expect(commands.makeNewProject).toHaveBeenCalledWith({
      name: "Harbour reply",
      folders: [{ path: "/replys/harbour", keep: false }],
      working: 0,
      drawOn: ["c"],
      document: { kind: "choose", path: "/replys/harbour/Response.docx", backup: true },
      private: false,
    });
  });

  it("offers another project's folder as that project, or keeps the folder, and takes folders dragged in", async () => {
    vi.mocked(commands.droppedFolders).mockResolvedValue({
      status: "ok",
      data: {
        folders: [{ path: "/company", name: "company" }],
        refused: [{ problem: "app/not-a-folder", message: "/notes.md is a file, not a folder.", nextStep: "Choose the folder that holds it instead." }],
      },
    });
    render(<NewProjectSheet projects={[company]} onCreated={vi.fn()} onCancel={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Harbour reply" } });
    await waitFor(() => expect(drop).not.toBeNull());
    drop?.({ payload: { id: 2, names: ["company", "notes.md"] } });
    expect(await screen.findByText("/notes.md is a file, not a folder.")).toBeTruthy();
    expect(await screen.findByText(/folder\. Draw on that project, so nothing is mapped twice/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Use the project" }));
    expect(await screen.findByText("Project · Private · 412 documents · mapped 3 Nov 2026")).toBeTruthy();
    expect(screen.queryByText(/Draw on that project/)).toBeNull();
  });

  it("says a failure in place, and Cancel makes nothing", async () => {
    vi.mocked(commands.pickFolder).mockResolvedValue({ status: "ok", data: { path: "/replys/harbour", name: "harbour" } });
    vi.mocked(commands.makeNewProject).mockResolvedValue({
      status: "ok",
      data: { step: 0, failure: { problem: "app/project-exists", message: "There is already a project called Harbour reply.", nextStep: "Choose another name, or open that project." } },
    });
    const onCancel = vi.fn();
    render(<NewProjectSheet projects={[]} onCreated={vi.fn()} onCancel={onCancel} />);
    fireEvent.click(screen.getByRole("button", { name: "Add a folder…" }));
    await screen.findByText("Working Folder");
    await waitFor(() => expect(screen.getByRole("button", { name: "Make the project" })).toHaveProperty("disabled", false));
    fireEvent.click(screen.getByRole("button", { name: "Make the project" }));
    expect(await screen.findByText("There is already a project called Harbour reply.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onCancel).toHaveBeenCalled();
  });

  it("opens the Word document's part where the failure is there", async () => {
    vi.mocked(commands.pickFolder).mockResolvedValue({ status: "ok", data: { path: "/replys/harbour", name: "harbour" } });
    vi.mocked(commands.makeNewProject).mockResolvedValue({
      status: "ok",
      data: { step: 1, failure: { problem: "app/no-such-file", message: "Response.docx is not there any more.", nextStep: "Choose another." } },
    });
    const { container } = render(<NewProjectSheet projects={[]} onCreated={vi.fn()} onCancel={vi.fn()} />);
    const part = container.querySelector(".sheet-document") as HTMLDetailsElement;
    expect(part.open).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Add a folder…" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Make the project" })).toHaveProperty("disabled", false));
    fireEvent.click(screen.getByRole("button", { name: "Make the project" }));
    expect(await screen.findByText("Response.docx is not there any more.")).toBeTruthy();
    expect(part.open).toBe(true);
  });

  it("says what the app lacks for the level chosen, before the project is made (S422)", async () => {
    const ready = { ready: true, lines: [], private: "Private projects need a host you trust." };
    const { rerender } = render(<NewProjectSheet projects={[]} ready={ready} onCreated={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.queryByText(ready.private)).toBeNull();
    fireEvent.click(screen.getByRole("radio", { name: "Private" }));
    expect(screen.getByText(ready.private)).toBeTruthy();
    const missing = { ready: false, lines: [{ name: "Decides", ready: false, optional: false, words: "Add its host." }] };
    rerender(<NewProjectSheet projects={[]} ready={missing} onCreated={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.getByText("Add its host.")).toBeTruthy();
    await waitFor(() => expect(commands.checkNewProject).toHaveBeenCalled());
  });
});
