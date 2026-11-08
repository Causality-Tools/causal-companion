import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands, type ProjectSummary_Serialize as ProjectSummary, type SourceView } from "../bindings";
import { NewProject } from "./NewProject";
import { Sources } from "./Sources";

vi.mock("../bindings", () => ({
  commands: { projectSources: vi.fn(), drawOn: vi.fn(), drawOnWarning: vi.fn(), newProject: vi.fn() },
}));

const reply: ProjectSummary = { id: "t", name: "Harbour reply", folder: "/replys/harbour", documents: 34, mapped: true, private: false };
const company: ProjectSummary = { id: "c", name: "Company project", folder: "/company", documents: 412, mapped: true, private: true, mappedOn: "3 Nov 2026" };
const other: ProjectSummary = { id: "o", name: "Exhibition review", folder: "/exhibition", documents: 13, mapped: true, private: false };
const companySource: SourceView = { id: "c", name: "Company project", private: true, documents: 412, gone: false, words: "Private · 412 documents · mapped 3 Nov 2026" };
const warning =
  "Company project is Private. Answers in Harbour reply that use it become Private too: only this computer and hosts you trust with Private will read them.";

describe("a project's sources", () => {
  beforeEach(() => {
    vi.mocked(commands.projectSources).mockResolvedValue({ status: "ok", data: [] });
    vi.mocked(commands.drawOn).mockReset();
    vi.mocked(commands.drawOnWarning).mockReset();
  });

  it("lists its folder and the projects it draws on, each with Remove", async () => {
    vi.mocked(commands.projectSources).mockResolvedValue({ status: "ok", data: [companySource] });
    vi.mocked(commands.drawOn).mockResolvedValue({ status: "ok", data: [] });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    expect(screen.getByText("/replys/harbour")).toBeTruthy();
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
    fireEvent.change(within(form).getByLabelText("Folder"), { target: { value: "/replys/harbour" } });
    expect(within(form).getByText("Private · 412 documents · mapped 3 Nov 2026")).toBeTruthy();
    fireEvent.click(within(form).getByLabelText(/^Company project/));
    expect(within(form).getByText(/^Company project is Private\. Answers in Harbour reply that use it become Private too/)).toBeTruthy();
    fireEvent.click(within(form).getByRole("button", { name: "Add it anyway" }));
    fireEvent.click(within(form).getByLabelText(/^Exhibition review/));
    fireEvent.submit(form);
    expect(commands.newProject).toHaveBeenCalledWith("Harbour reply", "/replys/harbour", false, ["c", "o"]);
    await waitFor(() => expect(onCreated).toHaveBeenCalledWith(reply));
  });
});
