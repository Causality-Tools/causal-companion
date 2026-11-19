// S304: a Working Document chosen or made is marked in the Working Folder's list at once.
import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({ commands: { workingFiles: vi.fn() } }));

import { commands } from "../bindings";
import { WorkingFiles } from "./WorkingFiles";

const listed = (working: boolean) => ({
  status: "ok" as const,
  data: {
    folder: "v4-folder",
    files: [{ name: "09-steering-group-minutes.docx", path: "09-steering-group-minutes.docx", depth: 0, folder: false, working }],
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
