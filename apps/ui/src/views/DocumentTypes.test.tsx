import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { commands } from "../bindings";
import { DocumentTypes } from "./DocumentTypes";

vi.mock("../bindings", () => ({
  commands: {
    documentTypes: vi.fn(),
    takeDocumentType: vi.fn(),
  },
}));

const type = (id: string, name: string, extra: Record<string, unknown> = {}) => ({
  id,
  name,
  module: null,
  recognise: `How a ${name} looks.`,
  fields: [],
  summary: "",
  sensitivity: null,
  sources: "comments",
  marking: "none",
  template: null,
  writes: null,
  update: false,
  ...extra,
});

describe("a project's document types (S120)", () => {
  it("lists those held with an update to review, and takes one in from the library", async () => {
    vi.mocked(commands.documentTypes).mockResolvedValue({
      status: "ok",
      data: {
        held: [type("own.meeting-note", "Meeting note", { template: "House.dotx", writes: "word", update: true })],
        library: [type("jots.jotting", "Jotting", { module: "jots" })],
        documents: [
          { document: "a.md", suggested: "own.meeting-note", chosen: null, typeId: null, tooLong: false },
          { document: "b.md", suggested: null, chosen: "own.meeting-note", typeId: "own.meeting-note", tooLong: false },
        ],
      },
    } as never);
    vi.mocked(commands.takeDocumentType).mockResolvedValue({
      status: "ok",
      data: {
        held: [type("jots.jotting", "Jotting", { module: "jots" }), type("own.meeting-note", "Meeting note")],
        library: [],
        documents: [],
      },
    } as never);
    render(<DocumentTypes project="p1" />);
    expect(await screen.findByText("Document types: 1 held")).toBeTruthy();
    const held = screen.getByRole("list", { name: "Held in this project" });
    expect(within(held).getByText("Written in House.dotx.")).toBeTruthy();
    expect(within(held).getByText("1 update available")).toBeTruthy();
    expect(within(held).getByRole("button", { name: "Review the changes" })).toBeTruthy();
    expect(screen.getByText("1 document has a type you chose; 1 has a suggested type only.")).toBeTruthy();
    const library = screen.getByRole("list", { name: "In your library" });
    expect(within(library).getByText("From packs.")).toBeTruthy();
    fireEvent.click(within(library).getByRole("button", { name: "Take into this project" }));
    expect(await screen.findByText("Document types: 2 held")).toBeTruthy();
    expect(commands.takeDocumentType).toHaveBeenCalledWith("p1", "jots.jotting");
  });

  it("shows nothing when there is no type in the library or the project", async () => {
    vi.mocked(commands.documentTypes).mockResolvedValue({
      status: "ok",
      data: { held: [], library: [], documents: [] },
    } as never);
    const { container } = render(<DocumentTypes project="p1" />);
    await new Promise((r) => setTimeout(r, 0));
    expect(container.textContent).toBe("");
  });
});
