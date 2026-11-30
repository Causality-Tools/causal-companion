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

// S342: the folder the project keeps its Wiki in is one closed row, opened and closed by the person.
describe("the Wiki's folder in the Working Folder's files (S342)", () => {
  const withWiki = {
    status: "ok" as const,
    data: {
      folder: "v4-folder",
      files: [
        { name: "notes", path: "notes", depth: 0, folder: true, working: false, wiki: false },
        { name: "plan.md", path: "notes/plan.md", depth: 1, folder: false, working: false, wiki: false },
        { name: "wiki", path: "wiki", depth: 0, folder: true, working: false, wiki: true },
        { name: "People", path: "wiki/People", depth: 1, folder: true, working: false, wiki: false, inside: "wiki" },
        { name: "index.md", path: "wiki/index.md", depth: 1, folder: false, working: false, wiki: false, inside: "wiki" },
      ],
      backups: 0,
    },
  };

  it("is listed closed, shows its files on a click, and closes again", async () => {
    vi.mocked(commands.workingFiles).mockResolvedValue(withWiki);
    render(<WorkingFiles project="p2" refresh={0} onOpen={() => undefined} />);
    const row = await screen.findByTitle("Show the Wiki's files");
    expect(row.textContent).toContain("wiki · the Wiki's pages");
    expect(row.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText("index.md")).toBeNull();
    expect(screen.queryByText("People")).toBeNull();
    // Any other folder is listed as before.
    expect(screen.getByText("plan.md")).toBeTruthy();

    fireEvent.click(row);
    expect(row.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("index.md")).toBeTruthy();
    expect(screen.getByText("People")).toBeTruthy();

    fireEvent.click(row);
    expect(screen.queryByText("index.md")).toBeNull();
  });
});
