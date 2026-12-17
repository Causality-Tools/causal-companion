// S304: a Working Document chosen or made is marked in the Working Folder's list at once.
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({ commands: { workingFiles: vi.fn() } }));

import { commands } from "../bindings";
import { WorkingFiles } from "./WorkingFiles";

const listed = (working: boolean) => ({
  status: "ok" as const,
  data: {
    folder: "v4-folder",
    files: [{ name: "09-steering-group-minutes.docx", path: "09-steering-group-minutes.docx", depth: 0, folder: false, working, wiki: false }],
    backups: 0,
  },
});

describe("the Working Folder's files (S304)", () => {
  it("are listed again when the Working Document changes, so the one chosen is marked at once", async () => {
    vi.mocked(commands.workingFiles).mockResolvedValueOnce(listed(false)).mockResolvedValueOnce(listed(true));
    const { rerender } = render(<WorkingFiles project="p1" refresh={0} working={null} onOpen={() => undefined} />);
    await screen.findByText("09-steering-group-minutes.docx");
    expect(screen.queryByText(/Working Document/)).toBeNull();
    rerender(<WorkingFiles project="p1" refresh={0} working="/f/09-steering-group-minutes.docx" onOpen={() => undefined} />);
    await waitFor(() => expect(commands.workingFiles).toHaveBeenCalledTimes(2));
    expect(await screen.findByText(/Working Document/)).toBeTruthy();
  });
});

// S342, S439: every folder is a row the person opens and closes, the Wiki's among them.
describe("the folders in the Working Folder's files (S342, S439)", () => {
  const row = (path: string, more: object = {}) => ({ name: path.split("/").pop() ?? path, path, depth: path.split("/").length - 1, folder: !path.includes("."), working: false, wiki: false, ...more });
  const withFolders = (...files: object[]) => vi.mocked(commands.workingFiles).mockResolvedValue({ status: "ok", data: { folder: "v4-folder", files, backups: 0 } } as never);
  const all = [
    row("notes"),
    row("notes/spring"),
    row("notes/spring/budget.md"),
    row("notes/plan.md"),
    row("wiki", { wiki: true }),
    row("wiki/People", { inside: "wiki" }),
    row("wiki/index.md", { inside: "wiki", page: "index.md" }),
  ];
  const folder = (name: RegExp) => screen.getByRole("button", { name });

  it("start closed, open a level at a time, and keep what is below as it was left", async () => {
    withFolders(...all);
    render(<WorkingFiles project="p2" refresh={0} onOpen={() => undefined} />);
    await screen.findByText("notes");
    expect(folder(/^notes/).getAttribute("aria-expanded")).toBe("false");
    expect(folder(/^wiki/).textContent).toBe("wiki · the Wiki's pages");
    expect(screen.queryByText("plan.md")).toBeNull();

    fireEvent.click(folder(/^notes/));
    expect(folder(/^notes/).getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("plan.md")).toBeTruthy();
    expect(screen.queryByText("budget.md")).toBeNull();
    fireEvent.keyDown(folder(/^spring/), { key: "ArrowRight" });
    expect(screen.getByText("budget.md")).toBeTruthy();

    fireEvent.click(folder(/^notes/));
    expect(screen.queryByText("spring")).toBeNull();
    expect(screen.queryByText("budget.md")).toBeNull();
    fireEvent.click(folder(/^notes/));
    expect(screen.getByText("budget.md")).toBeTruthy();
  });

  it("are found as they were left when the pane is drawn again, and hand over the file that was clicked", async () => {
    withFolders(...all);
    const onOpen = vi.fn();
    const first = render(<WorkingFiles project="p3" refresh={0} onOpen={onOpen} />);
    fireEvent.click(await screen.findByRole("button", { name: /^wiki/ }));
    first.unmount();
    render(<WorkingFiles project="p3" refresh={0} onOpen={onOpen} />);
    const page = await screen.findByRole("button", { name: "index.md" });
    expect(page.title).toBe("Open the page in the Wiki");
    fireEvent.click(page);
    expect(onOpen).toHaveBeenCalledWith(expect.objectContaining({ page: "index.md" }));
  });

  it("are open where the Working Document is, and a folder whose files are not listed says so", async () => {
    withFolders(row("drafts"), row("drafts/reply.docx", { working: true }), row("archive", { unlisted: true }));
    render(<WorkingFiles project="p4" refresh={0} onOpen={() => undefined} />);
    expect(await screen.findByText("reply.docx")).toBeTruthy();
    expect(screen.getByText("archive").textContent).toBe("archive · not listed here");
    expect(screen.queryByRole("button", { name: /archive/ })).toBeNull();
  });
});
