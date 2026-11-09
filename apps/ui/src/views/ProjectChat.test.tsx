import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

let dropped: ((e: { payload: { id: number; names: string[]; x: number; y: number } }) => void) | null = null;

vi.mock("../bindings", () => ({
  Channel: class {
    onmessage: ((f: unknown) => void) | null = null;
  },
  commands: {
    chat: vi.fn(),
    ask: vi.fn(),
    lastAnswer: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    cancelAsk: vi.fn(),
    createDocument: vi.fn(() =>
      Promise.resolve({ status: "ok", data: "Written to outputs/What are A and B.docx: 2 claims, each anchored to its sources." }),
    ),
    addDroppedDocuments: vi.fn(() =>
      Promise.resolve({ status: "ok", data: ["notes.md is now one of Demo's documents: ask about it, and the answer can cite it."] }),
    ),
  },
  events: {
    foldersDropped: {
      listen: vi.fn((f: typeof dropped) => {
        dropped = f;
        return Promise.resolve(() => undefined);
      }),
    },
  },
}));

import { commands } from "../bindings";
import { ProjectChat } from "./ProjectChat";

const line = [
  { id: 1, question: "Who decided the opening date?", siblings: [1] },
  { id: 2, parent: 1, question: "And why was it moved?", siblings: [2, 3] },
];

const chat = () =>
  render(<ProjectChat project="p1" name="Demo" lastQuestion={null} onAsked={() => undefined} onOpenCitation={() => undefined} />);

describe("a project's chat with branches (S028)", () => {
  beforeEach(() => {
    vi.mocked(commands.chat).mockReset();
    vi.mocked(commands.ask).mockReset();
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: line });
    vi.mocked(commands.ask).mockResolvedValue({ status: "ok", data: { turn: 4, ending: "delivered", words: "Answered.", answer: null } });
  });

  it("reopens the line of its newest turn and asks the next question after it", async () => {
    chat();
    expect(await screen.findByText("And why was it moved?")).toBeTruthy();
    expect(commands.chat).toHaveBeenCalledWith("p1", null);
    expect(commands.lastAnswer).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("Your question"), { target: { value: "Who signed it off?" } });
    fireEvent.click(screen.getByRole("button", { name: "Ask" }));
    await waitFor(() => expect(commands.ask).toHaveBeenCalledWith("p1", "Who signed it off?", 2, expect.anything()));
  });

  it("sends an edited question after its turn's parent, as a branch, the line cut there", async () => {
    vi.mocked(commands.chat).mockImplementation((_, through) =>
      Promise.resolve({
        status: "ok",
        data: through === 4 ? [line[0], { id: 4, parent: 1, question: "And who moved it?", siblings: [2, 4] }] : line,
      }),
    );
    chat();
    const second = await screen.findByRole("article", { name: "Turn: And why was it moved?" });
    fireEvent.click(within(second).getByRole("button", { name: "Edit" }));
    fireEvent.change(screen.getByLabelText("Your question, edited"), { target: { value: "And who moved it?" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Send" })));
    expect(commands.ask).toHaveBeenCalledWith("p1", "And who moved it?", 1, expect.anything());
    expect(screen.queryByText("And why was it moved?")).toBeNull();
    expect(screen.getByText("And who moved it?")).toBeTruthy();
    expect(screen.getByText("Who decided the opening date?")).toBeTruthy();
    expect(await screen.findByText("2 of 2")).toBeTruthy();
  });

  it("moves between a turn's branches, both lines kept", async () => {
    chat();
    const second = await screen.findByRole("article", { name: "Turn: And why was it moved?" });
    const branches = within(second).getByRole("navigation", { name: "Branches" });
    expect(within(branches).getByText("1 of 2")).toBeTruthy();
    expect((within(branches).getByRole("button", { name: "Earlier branch" }) as HTMLButtonElement).disabled).toBe(true);
    vi.mocked(commands.chat).mockResolvedValue({
      status: "ok",
      data: [line[0], { id: 3, parent: 1, question: "And who signed it off?", siblings: [2, 3] }],
    });
    await act(async () => fireEvent.click(within(branches).getByRole("button", { name: "Later branch" })));
    expect(commands.chat).toHaveBeenLastCalledWith("p1", 3);
    expect(await screen.findByText("And who signed it off?")).toBeTruthy();
    expect(screen.getByText("2 of 2")).toBeTruthy();
  });

  it("makes a file dropped onto the composer one of the project's documents, and leaves a drop elsewhere alone", async () => {
    chat();
    await screen.findByText("And why was it moved?");
    const composer = screen.getByRole("form", { name: "Ask" });
    const at = vi.fn<(x: number, y: number) => Element | null>(() => document.body);
    Object.defineProperty(document, "elementFromPoint", { value: at, configurable: true, writable: true });
    await act(async () => dropped?.({ payload: { id: 5, names: ["notes.md"], x: 10, y: 10 } }));
    expect(commands.addDroppedDocuments).not.toHaveBeenCalled();
    at.mockReturnValue(composer.querySelector("textarea"));
    await act(async () => dropped?.({ payload: { id: 6, names: ["notes.md"], x: 300, y: 700 } }));
    expect(commands.addDroppedDocuments).toHaveBeenCalledWith("p1", 6);
    expect(
      within(screen.getByRole("status", { name: "Documents added" })).getByText(
        "notes.md is now one of Demo's documents: ask about it, and the answer can cite it.",
      ),
    ).toBeTruthy();
  });

  it("writes an answer as a Word document into the outputs folder and says where (S086)", async () => {
    vi.mocked(commands.chat).mockResolvedValue({
      status: "ok",
      data: [
        {
          id: 1,
          question: "What are A and B?",
          siblings: [1],
          answer: {
            run: "ask-1",
            claims: [],
            caveats: [],
            verification: { verified: true, supported: 0, unsupported: 0 },
          },
        },
      ],
    } as never);
    chat();
    await screen.findByText("What are A and B?");
    await act(async () => fireEvent.click(await screen.findByRole("button", { name: "Create a Word document" })));
    expect(commands.createDocument).toHaveBeenCalledWith("p1", "ask-1");
    expect(screen.getByText("Written to outputs/What are A and B.docx: 2 claims, each anchored to its sources.")).toBeTruthy();
  });
});
