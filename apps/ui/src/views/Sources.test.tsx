import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands, events, type FolderView, type ProjectSummary_Serialize as ProjectSummary, type SourceView } from "../bindings";
import { NewProject } from "./NewProject";
import { Sources } from "./Sources";

vi.mock("../bindings", () => ({
  commands: {
    projectSources: vi.fn(),
    projectFolders: vi.fn(),
    changeFolder: vi.fn(),
    drawOn: vi.fn(),
    drawOnWarning: vi.fn(),
    newProject: vi.fn(),
    pickFolder: vi.fn(),
    addFolder: vi.fn(),
    addDropped: vi.fn(),
  },
  events: { foldersDropped: { listen: vi.fn(() => Promise.resolve(() => undefined)) } },
}));

const reply: ProjectSummary = { id: "t", name: "Harbour reply", folder: "/replys/harbour", documents: 34, mapped: true, private: false };
const company: ProjectSummary = { id: "c", name: "Company project", folder: "/company", documents: 412, mapped: true, private: true, mappedOn: "3 Nov 2026" };
const other: ProjectSummary = { id: "o", name: "Exhibition review", folder: "/exhibition", documents: 13, mapped: true, private: false };
const companySource: SourceView = { id: "c", name: "Company project", private: true, documents: 412, gone: false, words: "Private · 412 documents · mapped 3 Nov 2026" };
const replyFolder: FolderView = { path: "/replys/harbour", name: "harbour", working: true, unreadable: false, words: "Working Folder" };
const companyFolder: FolderView = { path: "/company", name: "company", working: false, unreadable: false, words: "read" };
const goneFolder: FolderView = {
  path: "/usb/archive",
  name: "archive",
  working: false,
  unreadable: true,
  words: "can't be read: The folder /usb/archive could not be found.",
};
const warning =
  "Company project is Private. Answers in Harbour reply that use it become Private too: only this computer and hosts you trust with Private will read them.";

describe("a project's sources", () => {
  beforeEach(() => {
    vi.mocked(commands.projectSources).mockResolvedValue({ status: "ok", data: [] });
    vi.mocked(commands.projectFolders).mockResolvedValue({ status: "ok", data: [replyFolder] });
    vi.mocked(commands.changeFolder).mockReset();
    vi.mocked(commands.drawOn).mockReset();
    vi.mocked(commands.drawOnWarning).mockReset();
  });

  it("lists its folder and the projects it draws on, each with Remove", async () => {
    vi.mocked(commands.projectSources).mockResolvedValue({ status: "ok", data: [companySource] });
    vi.mocked(commands.drawOn).mockResolvedValue({ status: "ok", data: [] });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    expect(await screen.findByText("Working Folder")).toBeTruthy();
    expect(await screen.findByText("Private · 412 documents · mapped 3 Nov 2026")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove Company project" }));
    await waitFor(() => expect(commands.drawOn).toHaveBeenCalledWith("t", "c", false));
    expect(await screen.findByText("None yet.")).toBeTruthy();
  });

  it("adds a Private project only after saying what changes, and Cancel leaves it out", async () => {
    vi.mocked(commands.drawOnWarning).mockResolvedValue({ status: "ok", data: warning });
    vi.mocked(commands.drawOn).mockResolvedValue({ status: "ok", data: [companySource] });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    const select = await screen.findByLabelText("Add a project…");
    expect(within(select).queryByText("Harbour reply")).toBeNull();
    fireEvent.change(select, { target: { value: "c" } });
    expect(await screen.findByText(warning)).toBeTruthy();
    expect(commands.drawOn).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByText(warning)).toBeNull();
    fireEvent.change(screen.getByLabelText("Add a project…"), { target: { value: "c" } });
    fireEvent.click(await screen.findByRole("button", { name: "Add it anyway" }));
    await waitFor(() => expect(commands.drawOn).toHaveBeenCalledWith("t", "c", true));
    expect(await screen.findByText("Private · 412 documents · mapped 3 Nov 2026")).toBeTruthy();
  });

  it("adds a Shared project at once", async () => {
    vi.mocked(commands.drawOnWarning).mockResolvedValue({ status: "ok", data: null });
    vi.mocked(commands.drawOn).mockResolvedValue({ status: "ok", data: [] });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    fireEvent.change(await screen.findByLabelText("Add a project…"), { target: { value: "o" } });
    await waitFor(() => expect(commands.drawOn).toHaveBeenCalledWith("t", "o", true));
  });
});

describe("a new project drawing on others", () => {
  it("offers the other projects, asks first for a Private one, and makes it with those ticked", async () => {
    vi.mocked(commands.newProject).mockResolvedValue({ status: "ok", data: reply });
    const onCreated = vi.fn();
    render(<NewProject projects={[company, other]} onCreated={onCreated} onCancel={vi.fn()} />);
    const form = screen.getByRole("form", { name: "New project" });
    fireEvent.change(within(form).getByLabelText("Name"), { target: { value: "Harbour reply" } });
    vi.mocked(commands.pickFolder).mockResolvedValue({ status: "ok", data: { path: "/replys/harbour", name: "harbour" } });
    fireEvent.click(within(form).getByRole("button", { name: "Choose a folder…" }));
    expect(await within(form).findByText("harbour")).toBeTruthy();
    expect(within(form).getByText("Private · 412 documents · mapped 3 Nov 2026")).toBeTruthy();
    fireEvent.click(within(form).getByLabelText(/^Company project/));
    expect(within(form).getByText(/^Company project is Private\. Answers in Harbour reply that use it become Private too/)).toBeTruthy();
    fireEvent.click(within(form).getByRole("button", { name: "Add it anyway" }));
    fireEvent.click(within(form).getByLabelText(/^Exhibition review/));
    fireEvent.submit(form);
    expect(commands.newProject).toHaveBeenCalledWith("Harbour reply", "/replys/harbour", false, ["c", "o"]);
    await waitFor(() => expect(onCreated).toHaveBeenCalledWith(reply));
  });

  it("lists its folders, the Working Folder marked and a folder gone said, and changes them through the core", async () => {
    vi.mocked(commands.projectFolders).mockResolvedValue({ status: "ok", data: [replyFolder, companyFolder, goneFolder] });
    vi.mocked(commands.changeFolder).mockResolvedValue({ status: "ok", data: [{ ...replyFolder, working: false, words: "read" }, { ...companyFolder, working: true, words: "Working Folder" }] });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    expect(await screen.findByText("can't be read: The folder /usb/archive could not be found.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Remove harbour" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Make company the Working Folder" }));
    await waitFor(() => expect(commands.changeFolder).toHaveBeenCalledWith("t", "/company", true));
    expect(await screen.findByRole("button", { name: "Remove harbour" })).toBeTruthy();
  });

  it("says a refused change in the core's words", async () => {
    vi.mocked(commands.projectFolders).mockResolvedValue({ status: "ok", data: [replyFolder, companyFolder] });
    vi.mocked(commands.changeFolder).mockResolvedValue({
      status: "error",
      error: { problem: "app/not-the-projects-folder", message: "/company is not one of the project's folders.", nextStep: "List them with harness inspect, or in Sources." },
    });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    fireEvent.click(await screen.findByRole("button", { name: "Remove company" }));
    expect(await screen.findByText("/company is not one of the project's folders.")).toBeTruthy();
  });

  it("adds a folder chosen in the system's dialog, and one dragged in, saying what was refused", async () => {
    let drop: ((e: { payload: { id: number; names: string[] } }) => void) | null = null;
    vi.mocked(events.foldersDropped.listen).mockImplementation((cb) => {
      drop = cb as unknown as typeof drop;
      return Promise.resolve(() => undefined);
    });
    vi.mocked(commands.addFolder).mockResolvedValue({ status: "ok", data: [replyFolder, companyFolder] });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    fireEvent.click(await screen.findByRole("button", { name: "Add a folder…" }));
    await waitFor(() => expect(commands.addFolder).toHaveBeenCalledWith("t"));
    expect(await screen.findByText("company")).toBeTruthy();

    vi.mocked(commands.addDropped).mockResolvedValue({
      status: "ok",
      data: {
        folders: [replyFolder, companyFolder, { ...companyFolder, path: "/archive", name: "archive" }],
        refused: [{ problem: "app/not-a-folder", message: "/notes.md is a file, not a folder.", nextStep: "Choose the folder that holds it instead." }],
      },
    });
    await waitFor(() => expect(drop).not.toBeNull());
    act(() => drop?.({ payload: { id: 4, names: ["archive", "notes.md"] } }));
    await waitFor(() => expect(commands.addDropped).toHaveBeenCalledWith("t", 4));
    expect(await screen.findByText("archive")).toBeTruthy();
    expect(await screen.findByText("/notes.md is a file, not a folder.")).toBeTruthy();
  });
});

describe("the new project form", () => {
  it("takes no typed path: its folder is chosen in the system's dialog, and Cancel there changes nothing", async () => {
    vi.mocked(commands.pickFolder).mockResolvedValue({ status: "ok", data: null });
    render(<NewProject projects={[]} onCreated={vi.fn()} onCancel={vi.fn()} />);
    const form = screen.getByRole("form", { name: "New project" });
    expect(within(form).getAllByRole("textbox")).toHaveLength(1);
    fireEvent.click(within(form).getByRole("button", { name: "Choose a folder…" }));
    await waitFor(() => expect(commands.pickFolder).toHaveBeenCalled());
    expect(within(form).getByText("none chosen yet")).toBeTruthy();
    expect((within(form).getByRole("button", { name: "Make the project" }) as HTMLButtonElement).disabled).toBe(true);
  });
});
