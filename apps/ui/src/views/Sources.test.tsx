import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands, events, type FolderView, type ProjectSummary_Serialize as ProjectSummary, type SourceView } from "../bindings";
import { Sources } from "./Sources";

vi.mock("../bindings", () => ({
  commands: {
    webPages: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    unreadPages: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    extractionBudget: vi.fn(() => Promise.resolve({ status: "ok", data: { tokens: 2000000, words: "", waiting: [] } })),
    setExtractionBudget: vi.fn(),
    readAgain: vi.fn(),
    addWebAddress: vi.fn(),
    removeWebPage: vi.fn(),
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
const companySource: SourceView = { id: "c", name: "Company project", private: true, documents: 412, gone: false, organisation: false, words: "Private · 412 documents · mapped 3 Nov 2026" };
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

  it("names the organisation's folder among what it draws on, with no Remove: it is set in Settings (S288)", async () => {
    const ours: SourceView = { ...companySource, id: "o", name: "Our company", private: false, organisation: true, words: "Shared · 53 documents · mapped 5 Nov 2026" };
    vi.mocked(commands.projectSources).mockResolvedValue({ status: "ok", data: [ours] });
    render(<Sources project={reply} projects={[reply, company, { ...other, name: "Our company" }]} />);
    expect(await screen.findByText("Our company")).toBeTruthy();
    expect(screen.getByText("Your organisation's folder, set in Settings.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Remove Our company" })).toBeNull();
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

  it("lists its folders, the Working Folder marked and a folder gone said, and changes them through the core", async () => {
    vi.mocked(commands.projectFolders).mockResolvedValue({ status: "ok", data: [replyFolder, companyFolder, goneFolder] });
    vi.mocked(commands.changeFolder).mockResolvedValue({ status: "ok", data: [{ ...replyFolder, working: false, words: "read" }, { ...companyFolder, working: true, words: "Working Folder" }] });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    expect(await screen.findByText("can't be read: The folder /usb/archive could not be found.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Remove harbour" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Make company the Working Folder" }));
    await waitFor(() => expect(commands.changeFolder).toHaveBeenCalledWith("t", "/company", true, false));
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

  it("asks before making a folder the Working Folder when the Working Document would be left behind", async () => {
    vi.mocked(commands.projectFolders).mockResolvedValue({ status: "ok", data: [replyFolder, companyFolder] });
    vi.mocked(commands.changeFolder)
      .mockResolvedValueOnce({
        status: "error",
        error: {
          problem: "app/working-document-left",
          message: "The Working Document, /replys/harbour/Response.docx, is not in /company: it would stay where it is and stop being the Working Document.",
          nextStep: "Say yes to change the Working Folder anyway, then choose or create a Working Document there.",
        },
      })
      .mockResolvedValueOnce({ status: "ok", data: [{ ...replyFolder, working: false, words: "read" }, { ...companyFolder, working: true, words: "Working Folder" }] });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    fireEvent.click(await screen.findByRole("button", { name: "Make company the Working Folder" }));
    expect(await screen.findByText(/it would stay where it is and stop being the Working Document/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Change it anyway" }));
    await waitFor(() => expect(commands.changeFolder).toHaveBeenLastCalledWith("t", "/company", true, true));
  });

  it("saves a web address into the Working Folder through the core, and says why when it cannot", async () => {
    const saved = { url: "https://buyer.example/notices/42", file: "Harbour lighting.html", saved: "8 Nov 2026" };
    vi.mocked(commands.addWebAddress)
      .mockResolvedValueOnce({
        status: "error",
        error: { problem: "app/web-offline", message: "https://buyer.example/notices/42 was not fetched: Internet access is set to Offline, so nothing leaves this computer.", nextStep: "Change it in Settings › Internet access, then add the address again." },
      })
      .mockResolvedValueOnce({ status: "ok", data: [saved] });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    fireEvent.change(await screen.findByLabelText("Web address"), { target: { value: "https://buyer.example/notices/42" } });
    fireEvent.click(screen.getByRole("button", { name: "Add a web address…" }));
    expect(await screen.findByText(/Internet access is set to Offline/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Add a web address…" }));
    expect(await screen.findByText("Harbour lighting.html")).toBeTruthy();
    expect(screen.getByText("from https://buyer.example/notices/42 · saved 8 Nov 2026")).toBeTruthy();
    vi.mocked(commands.addWebAddress).mockResolvedValueOnce({ status: "ok", data: [saved] });
    fireEvent.click(screen.getByRole("button", { name: "Fetch https://buyer.example/notices/42 again" }));
    await waitFor(() => expect(commands.addWebAddress).toHaveBeenLastCalledWith("t", "https://buyer.example/notices/42", true));
  });

  it("lists the pages the app couldn't read with why, and Try again has the core read the file once more", async () => {
    const part = {
      path: "letters/survey.pdf",
      name: "survey.pdf",
      pages: "page 3",
      why: "Read in part: couldn't read page 3, which has no text the app can read, and OCR found no words on it.",
    };
    const whole = {
      path: "plan.pdf",
      name: "plan.pdf",
      pages: "all 2 pages",
      why: "Couldn't read this file: none of its 2 pages has text the app can read, and they hold no picture OCR can read (it may be a scan).",
    };
    vi.mocked(commands.unreadPages).mockResolvedValueOnce({ status: "ok", data: [part, whole] });
    vi.mocked(commands.readAgain)
      .mockResolvedValueOnce({
        status: "error",
        error: { problem: "ingest/no-such-document", message: "plan.pdf is not a document in this project's folders.", nextStep: "Map the folder again, then try once more." },
      })
      .mockResolvedValueOnce({ status: "ok", data: { unread: [whole], words: "Read: every page of it is in the project now. The next map adds it to the graph." } });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    const list = await screen.findByRole("list", { name: "Couldn't read" });
    expect(within(list).getByText("page 3")).toBeTruthy();
    expect(within(list).getByText(part.why)).toBeTruthy();
    expect(within(list).getByText("all 2 pages")).toBeTruthy();
    expect(within(list).getByText(whole.why)).toBeTruthy();
    // A failure is said in the core's words, and nothing leaves the list.
    fireEvent.click(within(list).getByRole("button", { name: "Try again on plan.pdf" }));
    await waitFor(() => expect(commands.readAgain).toHaveBeenLastCalledWith("t", "plan.pdf"));
    expect(await screen.findByText("plan.pdf is not a document in this project's folders.")).toBeTruthy();
    expect(within(list).getByText("page 3")).toBeTruthy();
    // A file that reads now leaves the list, and the core's words say what became of it.
    fireEvent.click(within(list).getByRole("button", { name: "Try again on survey.pdf" }));
    await waitFor(() => expect(commands.readAgain).toHaveBeenLastCalledWith("t", "letters/survey.pdf"));
    expect(await screen.findByText("Read: every page of it is in the project now. The next map adds it to the graph.")).toBeTruthy();
    expect(screen.queryByText("page 3")).toBeNull();
    expect(screen.getByText("all 2 pages")).toBeTruthy();
  });

  it("says which files wait for the month's budget, and Map them now asks for the person's map (S047)", async () => {
    const waiting = {
      tokens: 500,
      words: "",
      waiting: ["letters/tide-tables.md", "signage-proof.md"],
      waitingWords: "2 files wait: this month's extraction budget of 500 tokens is reached.",
    };
    vi.mocked(commands.extractionBudget)
      .mockResolvedValueOnce({ status: "ok", data: waiting })
      .mockResolvedValueOnce({ status: "ok", data: { tokens: 500, words: "", waiting: [] } });
    const onMapNow = vi.fn();
    const view = render(<Sources project={reply} projects={[reply, company, other]} onMapNow={onMapNow} />);
    const notice = await screen.findByRole("group", { name: "Waiting for the budget" });
    expect(within(notice).getByRole("status").textContent).toBe(waiting.waitingWords);
    const list = within(notice).getByRole("list", { name: "Waiting" });
    expect(within(list).getByText("tide-tables.md").getAttribute("title")).toBe("letters/tide-tables.md");
    expect(within(list).getByText("signage-proof.md")).toBeTruthy();
    expect(commands.extractionBudget).toHaveBeenCalledWith("t");
    fireEvent.click(within(notice).getByRole("button", { name: "Map them now" }));
    expect(onMapNow).toHaveBeenCalledTimes(1);
    // Once a map has finished the core is asked again, and files that no longer wait are no longer said.
    view.rerender(<Sources project={reply} projects={[reply, company, other]} onMapNow={onMapNow} refresh={1} />);
    await waitFor(() => expect(screen.queryByRole("group", { name: "Waiting for the budget" })).toBeNull());
    expect(commands.extractionBudget).toHaveBeenCalledTimes(2);
  });

  it("names the files that wait without the button where no map can be started", async () => {
    vi.mocked(commands.extractionBudget).mockResolvedValueOnce({
      status: "ok",
      data: { tokens: 0, words: "", waiting: ["signage-proof.md"], waitingWords: "1 file waits: this month's extraction budget of 0 tokens is reached." },
    });
    render(<Sources project={reply} projects={[reply, company, other]} />);
    expect(await screen.findByText("1 file waits: this month's extraction budget of 0 tokens is reached.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Map them now" })).toBeNull();
  });

  it("shows no list when every page was read", async () => {
    render(<Sources project={reply} projects={[reply, company, other]} />);
    expect(await screen.findByText("Working Folder")).toBeTruthy();
    expect(screen.queryByText("Couldn't read:")).toBeNull();
    expect(screen.queryByRole("group", { name: "Waiting for the budget" })).toBeNull();
  });
});
