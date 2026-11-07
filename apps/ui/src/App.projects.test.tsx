import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { JobFrame, ProjectSummary_Serialize } from "./bindings";

const channels: { onmessage: (f: JobFrame) => void }[] = [];

vi.mock("./bindings", () => ({
  commands: {
    appInfo: vi.fn(),
    checkDataFolder: vi.fn(),
    listProjects: vi.fn(),
    newProject: vi.fn(),
    mapProject: vi.fn(),
    cancelJob: vi.fn(),
    startCount: vi.fn(),
    graphSlice: vi.fn(),
    codexTree: vi.fn(),
    codexPage: vi.fn(),
    documentText: vi.fn(),
    listHosts: vi.fn(),
    hostStates: vi.fn().mockResolvedValue({ status: "ok", data: [] }),
    addHost: vi.fn(),
    ask: vi.fn(),
    cancelAsk: vi.fn(),
    lastAnswer: vi.fn(),
  },
  Channel: class {
    onmessage: (f: JobFrame) => void = () => {};
    constructor() {
      channels.push(this);
    }
  },
}));

import { commands } from "./bindings";
import { App } from "./App";

const demo: ProjectSummary_Serialize = { id: "p1", name: "Demo", folder: "/Users/someone/demo-folder", documents: 0, mapped: false };

beforeEach(() => {
  vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
  vi.mocked(commands.checkDataFolder).mockResolvedValue({ status: "ok", data: { what: "The data folder can be written to: /data" } });
  vi.mocked(commands.listProjects).mockResolvedValue({ status: "ok", data: [demo] });
  vi.mocked(commands.graphSlice).mockResolvedValue({ status: "ok", data: { nodes: [], edges: [] } });
  vi.mocked(commands.codexTree).mockResolvedValue({ status: "ok", data: { folders: [] } });
  vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [] });
  vi.mocked(commands.lastAnswer).mockResolvedValue({ status: "ok", data: null });
});

describe("projects in the window", () => {
  it("lists the projects the core holds", async () => {
    render(<App />);
    expect(await screen.findByRole("button", { name: /Demo/ })).toBeTruthy();
    expect(screen.getByText("0 documents · not mapped yet")).toBeTruthy();
  });

  it("shows a failure to list the projects in place", async () => {
    vi.mocked(commands.listProjects).mockResolvedValue({
      status: "error",
      error: { problem: "store/locked", message: "Another app holds this project.", nextStep: "Close it and try again." },
    });
    render(<App />);
    const rail = screen.getByRole("navigation", { name: "Projects and chats" });
    expect((await within(rail).findByRole("alert")).textContent).toBe("Another app holds this project.Close it and try again.");
  });

  it("makes a new project from a name and a folder, selects it and starts mapping it at once", async () => {
    vi.mocked(commands.listProjects).mockResolvedValueOnce({ status: "ok", data: [] }).mockResolvedValue({ status: "ok", data: [demo] });
    vi.mocked(commands.newProject).mockResolvedValue({ status: "ok", data: demo });
    vi.mocked(commands.mapProject).mockResolvedValue(3);
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "New project" }));
    const form = screen.getByRole("form", { name: "New project" });
    expect(within(form).getByText("Type the folder's full path. Choosing it in a dialog comes later.")).toBeTruthy();
    fireEvent.change(within(form).getByLabelText("Name"), { target: { value: "Demo" } });
    fireEvent.change(within(form).getByLabelText("Folder"), { target: { value: "/Users/someone/demo-folder" } });
    fireEvent.submit(form);
    expect(commands.newProject).toHaveBeenCalledWith("Demo", "/Users/someone/demo-folder");
    const head = await screen.findByRole("banner", { name: "Project" });
    expect(within(head).getByRole("heading", { name: "Demo" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Demo/ }).getAttribute("aria-current")).toBe("true");
    expect(screen.queryByRole("form", { name: "New project" })).toBeNull();
    // The map starts in an effect once the project's view is drawn: wait for it, never assume it ran.
    await waitFor(() => expect(commands.mapProject).toHaveBeenCalledTimes(1));
    expect(commands.mapProject).toHaveBeenCalledWith("p1", expect.anything());
    const channel = channels[channels.length - 1];
    act(() => channel.onmessage({ kind: "started", job: 3, words: "mapping Demo", total: 13 }));
    expect(within(head).getByText("mapping Demo: 0 of 13")).toBeTruthy();
  });

  it("does not map a project that was only selected until asked to", async () => {
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    expect(screen.getByRole("button", { name: "Map this folder" })).toBeTruthy();
    expect(commands.mapProject).not.toHaveBeenCalled();
  });

  it("says in place why a project could not be made", async () => {
    vi.mocked(commands.newProject).mockResolvedValue({
      status: "error",
      error: { problem: "app/no-folder", message: "There is no folder at /nowhere.", nextStep: "Check the path and try again." },
    });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "New project" }));
    const form = screen.getByRole("form", { name: "New project" });
    fireEvent.change(within(form).getByLabelText("Name"), { target: { value: "Lost" } });
    fireEvent.change(within(form).getByLabelText("Folder"), { target: { value: "/nowhere" } });
    fireEvent.submit(form);
    expect((await within(form).findByRole("alert")).textContent).toContain("There is no folder at /nowhere.");
  });

  it("maps the selected project's folder: progress, then what it did and a note per file", async () => {
    vi.mocked(commands.mapProject).mockResolvedValue(9);
    vi.mocked(commands.cancelJob).mockResolvedValue(true);
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /Demo/ }));
    fireEvent.click(screen.getByRole("button", { name: "Map this folder" }));
    expect(commands.mapProject).toHaveBeenCalledWith("p1", expect.anything());
    const channel = channels[channels.length - 1];
    act(() => channel.onmessage({ kind: "started", job: 9, words: "mapping Demo", total: 13 }));
    act(() => channel.onmessage({ kind: "progress", done: 4, total: 13 }));
    expect(screen.getByText("mapping Demo: 4 of 13")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(commands.cancelJob).toHaveBeenCalledWith(9);
    act(() =>
      channel.onmessage({
        kind: "finished",
        words: "Mapped Demo: 13 files seen, 12 read. It finished before it could be stopped.",
        notes: ["scan.pdf: no text could be read; it may be a scan."],
      }),
    );
    const head = screen.getByRole("banner", { name: "Project" });
    expect(within(head).getByRole("status").textContent).toBe("Mapped Demo: 13 files seen, 12 read. It finished before it could be stopped.");
    expect(within(screen.getByRole("list", { name: "Notes" })).getByText("scan.pdf: no text could be read; it may be a scan.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Map it again" })).toBeTruthy();
  });
});
