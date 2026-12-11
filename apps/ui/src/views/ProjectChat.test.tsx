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
    improveEstimate: vi.fn(),
    improve: vi.fn(),
    cancelImprove: vi.fn(),
    undoRemembered: vi.fn(),
    createDocument: vi.fn(() =>
      Promise.resolve({ status: "ok", data: "Written to outputs/What are A and B.docx: 2 claims, each anchored to its sources." }),
    ),
    undoFileChange: vi.fn(),
    answerApproval: vi.fn(() => Promise.resolve({ status: "ok", data: true })),
    projectAngles: vi.fn(() => Promise.resolve({ status: "ok", data: { held: [], library: [], cap: 4 } })),
    documentTypes: vi.fn(() => Promise.resolve({ status: "ok", data: { held: [], library: [], documents: [] } })),
    takeDocumentType: vi.fn(),
    chooseDocumentType: vi.fn(),
    swapAngle: vi.fn(),
    startSkills: vi.fn(() =>
      Promise.resolve({
        status: "ok",
        data: [{ name: "write-from-a-folder", words: "Write from a folder", description: "Drafts a document from what a folder holds.", kind: { key: "draft", words: "Draft", checked: false }, asks: "What should it write?" }],
      }),
    ),
    taskKinds: vi.fn(() =>
      Promise.resolve([
        { key: "answer", words: "Answer", checked: true },
        { key: "draft", words: "Draft", checked: false },
        { key: "edit", words: "Edit", checked: false },
        { key: "chat", words: "Chat", checked: false },
      ]),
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

const TIP =
  "About 10 model calls, 534 tokens and under a minute more, if this answer costs what the last one did (5 model calls, 267 tokens and under a minute): a run for each of 2 candidates. The pass gives its own estimate, from this answer's meter, as it starts. The pass has its own budget and stops at 160 model calls, 1,600,000 tokens or about 120 minutes.";

/** The pass's own estimate, from the meter of the answer it started from, in the core's words. */
const ESTIMATE =
  "This pass is estimated at 12 model calls, 640 tokens and under a minute from this answer's own meter: a run like it for each of 2 candidates. It has its own budget and stops at 160 model calls, 1,600,000 tokens or about 120 minutes.";

const answerOf = (run: string, claim: string) => ({
  run,
  claims: [{ text: claim, citations: [], supported: true }],
  caveats: [],
  verification: { verified: true, supported: 1, unsupported: 0 },
});

const passOf = (over: object = {}) => ({
  run: "ask-4",
  ending: "chosen",
  words:
    "The answer made on the procedure editor's candidate was chosen, blind, with the first answer in the pool. It is shown beside the first, which stands as it was given.",
  estimate: ESTIMATE,
  spent: "7 model calls, 367 tokens and under a minute",
  lanes: [
    { editor: "The procedure editor", words: "Its run answered: Verified: each of the 1 claims cites a source the run was shown." },
    { editor: "The practice editor", words: "It proposed no change." },
  ],
  out: ["The practice editor's candidate: its editor proposed no change, so there was nothing to run."],
  reasons: ["Its lookup found the link. (B:1)"],
  chosen: answerOf("ask-4-improve-procedure", "Helen Okafor set the opening date herself."),
  ...over,
});

const chat = () =>
  render(<ProjectChat project="p1" name="Demo" lastQuestion={null} onAsked={() => undefined} onOpenCitation={() => undefined} />);

describe("a project's chat with branches (S028)", () => {
  beforeEach(() => {
    vi.mocked(commands.chat).mockReset();
    vi.mocked(commands.ask).mockReset();
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: line });
    vi.mocked(commands.ask).mockResolvedValue({ status: "ok", data: { turn: 4, ending: "delivered", words: "Answered.", answer: null } });
    vi.mocked(commands.improveEstimate).mockReset();
    vi.mocked(commands.improveEstimate).mockResolvedValue({ status: "ok", data: { words: TIP, over: false } });
    vi.mocked(commands.improve).mockReset();
    vi.mocked(commands.cancelImprove).mockReset();
    vi.mocked(commands.cancelAsk).mockReset();
  });

  it("reopens the line of its newest turn and asks the next question after it", async () => {
    chat();
    expect(await screen.findByText("And why was it moved?")).toBeTruthy();
    expect(commands.chat).toHaveBeenCalledWith("p1", null);
    expect(commands.lastAnswer).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("Your question"), { target: { value: "Who signed it off?" } });
    fireEvent.click(screen.getByRole("button", { name: "Ask" }));
    await waitFor(() => expect(commands.ask).toHaveBeenCalledWith("p1", "Who signed it off?", 2, null, null, expect.anything()));
  });

  it("marks a turn a scheduled task asked, and one that ran late (S114)", async () => {
    vi.mocked(commands.chat).mockResolvedValue({
      status: "ok",
      data: [...line, { id: 3, parent: 2, question: "Any new notices?", siblings: [3], scheduled: "Scheduled, ran late" }],
    });
    chat();
    const turn = await screen.findByRole("article", { name: "Turn: Any new notices?" });
    expect(within(turn).getByText("Scheduled, ran late")).toBeTruthy();
    expect(within(turn).getByText("Scheduled task")).toBeTruthy();
    const mine = screen.getByRole("article", { name: "Turn: And why was it moved?" });
    expect(within(mine).queryByText(/Scheduled/)).toBeNull();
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
    fireEvent.click(within(second).getByRole("button", { name: "Change question" }));
    fireEvent.change(screen.getByLabelText("Your question, edited"), { target: { value: "And who moved it?" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Send" })));
    expect(commands.ask).toHaveBeenCalledWith("p1", "And who moved it?", 1, null, null, expect.anything());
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
    expect(commands.createDocument).toHaveBeenCalledWith("p1", "ask-1", null);
    expect(screen.getByText("Written to outputs/What are A and B.docx: 2 claims, each anchored to its sources.")).toBeTruthy();
  });

  it("writes it in the project's document type chosen beside the chat, never a PowerPoint one (S120)", async () => {
    const type = (id: string, name: string, writes: string | null) => ({
      id,
      name,
      module: null,
      recognise: "",
      fields: [],
      summary: "",
      sensitivity: null,
      sources: "comments",
      marking: "none",
      template: writes ? `${name}.x` : null,
      writes,
      update: false,
    });
    vi.mocked(commands.documentTypes).mockResolvedValueOnce({
      status: "ok",
      data: {
        held: [type("own.meeting-note", "Meeting note", "word"), type("own.briefing", "Briefing", "powerpoint")],
        library: [],
        documents: [],
      },
    } as never);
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
    const picker = await screen.findByRole("combobox", { name: /Write Word documents as/ });
    expect(within(picker).queryByRole("option", { name: "Briefing" })).toBeNull();
    fireEvent.change(picker, { target: { value: "own.meeting-note" } });
    await act(async () => fireEvent.click(await screen.findByRole("button", { name: "Create a Word document" })));
    expect(commands.createDocument).toHaveBeenLastCalledWith("p1", "ask-1", "own.meeting-note");
  });
});

describe("a file the agent changed (S070)", () => {
  beforeEach(() => {
    vi.mocked(commands.chat).mockReset();
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: line });
    vi.mocked(commands.ask).mockReset();
    vi.mocked(commands.improveEstimate).mockReset();
    vi.mocked(commands.improveEstimate).mockResolvedValue({ status: "ok", data: { words: TIP, over: false } });
    vi.mocked(commands.undoFileChange).mockReset();
  });

  it("is undone through the core, which says what it did", async () => {
    vi.mocked(commands.undoFileChange).mockResolvedValue({
      status: "ok",
      data: { restored: true, words: "Undone: notes/plan.md, which the agent created, was removed." },
    });
    // The run sends the change on the turn's channel and has not ended yet.
    vi.mocked(commands.ask).mockImplementation((_p, _q, _after, _kind, _open, channel) => {
      const send = (channel as { onmessage: ((f: unknown) => void) | null }).onmessage;
      send?.({ kind: "changed", effect: 3, change: { id: 9, path: "notes/plan.md", after: "aabbccdd", diff: "+plan\n" } });
      return new Promise(() => undefined);
    });
    chat();
    await screen.findByText("And why was it moved?");
    fireEvent.change(screen.getByLabelText("Your question"), { target: { value: "Write the plan." } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    await act(async () => fireEvent.click(await screen.findByRole("button", { name: "Undo the change to notes/plan.md" })));
    expect(commands.undoFileChange).toHaveBeenCalledWith("p1", 9);
    expect(await screen.findByText("Undone: notes/plan.md, which the agent created, was removed.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Undo the change to notes/plan.md" })).toBeNull();
  });

  it("sends the answer on an approval card to the core, for this project's ask (S190)", async () => {
    // The run asks before a call and waits: its card is in the turn's step list.
    vi.mocked(commands.ask).mockImplementation((_p, _q, _after, _kind, _open, channel) => {
      const send = (channel as { onmessage: ((f: unknown) => void) | null }).onmessage;
      send?.({ kind: "approvalNeeded", effect: 7, tool: "write_file", class: "B", words: "Use write_file with notes.md." });
      return new Promise(() => undefined);
    });
    chat();
    await screen.findByText("And why was it moved?");
    fireEvent.change(screen.getByLabelText("Your question"), { target: { value: "Write the plan." } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    await act(async () => fireEvent.click(await screen.findByRole("button", { name: "Allow once" })));
    expect(commands.answerApproval).toHaveBeenCalledWith("p1", 7, true);
    expect(screen.queryByRole("button", { name: "Don't allow" })).toBeNull();
  });

  it("shows the core's failure in its words when Undo cannot be done", async () => {
    vi.mocked(commands.undoFileChange).mockResolvedValue({
      status: "error",
      error: { problem: "changes/no-such-change", message: "This project keeps no change numbered 9.", nextStep: "Undo a change from the step that made it." },
    });
    vi.mocked(commands.ask).mockImplementation((_p, _q, _after, _kind, _open, channel) => {
      const send = (channel as { onmessage: ((f: unknown) => void) | null }).onmessage;
      send?.({ kind: "changed", effect: 3, change: { id: 9, path: "notes/plan.md", after: "aabbccdd", diff: "+plan\n" } });
      return new Promise(() => undefined);
    });
    chat();
    await screen.findByText("And why was it moved?");
    fireEvent.change(screen.getByLabelText("Your question"), { target: { value: "Write the plan." } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    await act(async () => fireEvent.click(await screen.findByRole("button", { name: "Undo the change to notes/plan.md" })));
    expect(await screen.findByText("This project keeps no change numbered 9. Undo a change from the step that made it.")).toBeTruthy();
  });
});

describe("the improve box (S101)", () => {
  beforeEach(() => {
    vi.mocked(commands.chat).mockReset();
    // The line through a turn just asked ends in that turn, as the core hands it back.
    vi.mocked(commands.chat).mockImplementation((_, through) =>
      Promise.resolve({
        status: "ok",
        data: through ? [...line, { id: through, parent: 2, question: "Who decided it?", siblings: [through] }] : line,
      }),
    );
    vi.mocked(commands.ask).mockReset();
    vi.mocked(commands.ask).mockResolvedValue({
      status: "ok",
      data: { turn: 4, ending: "delivered", words: "Done.", answer: answerOf("ask-4", "Helen Okafor decided the opening date.") },
    } as never);
    vi.mocked(commands.improveEstimate).mockReset();
    vi.mocked(commands.improveEstimate).mockResolvedValue({ status: "ok", data: { words: TIP, over: false } });
    vi.mocked(commands.improve).mockReset();
    vi.mocked(commands.cancelImprove).mockReset();
    vi.mocked(commands.cancelAsk).mockReset();
  });

  const box = () => screen.getByRole("checkbox", { name: "Improve the harness with this task" }) as HTMLInputElement;
  const ask = async (q: string) => {
    fireEvent.change(screen.getByLabelText("Your question"), { target: { value: q } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
  };

  it("shows the estimated cost, from the core, once the box is ticked", async () => {
    chat();
    await screen.findByText("And why was it moved?");
    expect(commands.improveEstimate).toHaveBeenCalledWith("p1");
    expect(box().checked).toBe(false);
    expect(screen.queryByRole("note", { name: "What improving would cost" })).toBeNull();
    await act(async () => fireEvent.click(box()));
    expect(screen.getByRole("note", { name: "What improving would cost" }).textContent).toBe(TIP);
    // The tip rides on the box too, so it is read before ticking.
    expect(box().closest("label")?.getAttribute("title")).toBe(TIP);
    await act(async () => fireEvent.click(box()));
    expect(screen.queryByRole("note", { name: "What improving would cost" })).toBeNull();
  });

  it("answers as usual, then runs the pass with its own Stop and shows the chosen output beside the first", async () => {
    let finish: (r: unknown) => void = () => undefined;
    let stage: ((f: { words: string; estimate?: string }) => void) | null = null;
    vi.mocked(commands.improve).mockImplementation((_p, _r, channel) => {
      stage = (f) => (channel as unknown as { onmessage: (f: { words: string; estimate?: string }) => void }).onmessage(f);
      return new Promise((resolve) => {
        finish = resolve as (r: unknown) => void;
      }) as never;
    });
    chat();
    await screen.findByText("And why was it moved?");
    await act(async () => fireEvent.click(box()));
    await ask("Who decided it?");

    // The answer is there first; the pass started on its run, and only after the ask came back.
    const turn = await screen.findByRole("article", { name: "Turn: Who decided it?" });
    await waitFor(() => expect(commands.improve).toHaveBeenCalledWith("p1", "ask-4", expect.anything()));
    expect(within(within(turn).getByRole("region", { name: "Answer" })).getByText("Helen Okafor decided the opening date.")).toBeTruthy();
    expect(vi.mocked(commands.ask).mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(commands.improve).mock.invocationCallOrder[0]);
    // The box was for that question: it is unticked for the next.
    expect(box().checked).toBe(false);

    // The pass's stages, with a Stop of its own: it stops the pass, not a question. With each comes the
    // pass's estimate from this answer's own meter, which is not the tip's forecast from the last answer.
    expect(within(turn).queryByRole("note", { name: "What this pass is expected to cost" })).toBeNull();
    await act(async () => stage?.({ words: "Running the task on the procedure editor's candidate", estimate: ESTIMATE }));
    const status = within(turn).getByRole("status", { name: "Improving the harness" });
    expect(status.textContent).toContain("Running the task on the procedure editor's candidate.");
    expect(within(turn).getByRole("note", { name: "What this pass is expected to cost" }).textContent).toBe(ESTIMATE);
    fireEvent.click(within(status).getByRole("button", { name: "Stop improving" }));
    expect(commands.cancelImprove).toHaveBeenCalledWith("p1");
    expect(commands.cancelAsk).not.toHaveBeenCalled();

    // What it chose is beside the first answer, which is still there as it was given.
    await act(async () => finish({ status: "ok", data: passOf() }));
    expect(within(turn).queryByRole("status", { name: "Improving the harness" })).toBeNull();
    const pass = within(turn).getByRole("region", { name: "Improve pass" });
    expect(within(pass).getByText(/was chosen, blind, with the first answer in the pool/)).toBeTruthy();
    expect(
      within(within(pass).getByRole("region", { name: "Answer after improving" })).getByText("Helen Okafor set the opening date herself."),
    ).toBeTruthy();
    const first = within(turn).getByRole("region", { name: "Answer" });
    expect(within(first).getByText("Helen Okafor decided the opening date.")).toBeTruthy();
    expect(within(first).queryByText("Helen Okafor set the opening date herself.")).toBeNull();
    expect(within(pass).getByText("The practice editor: It proposed no change.")).toBeTruthy();
    expect(within(pass).getByText("Its lookup found the link. (B:1)")).toBeTruthy();
    // Its estimate stays beside what it spent.
    expect(within(turn).queryByRole("note", { name: "What this pass is expected to cost" })).toBeNull();
    expect(within(pass).getByText(`${ESTIMATE} It spent 7 model calls, 367 tokens and under a minute.`)).toBeTruthy();
  });

  it("starts no pass when the box is not ticked, or when no answer was delivered", async () => {
    chat();
    await screen.findByText("And why was it moved?");
    await ask("Who decided it?");
    const turn = await screen.findByRole("article", { name: "Turn: Who decided it?" });
    expect(within(await within(turn).findByRole("region", { name: "Answer" })).getByText("Helen Okafor decided the opening date.")).toBeTruthy();
    await waitFor(() => expect(commands.chat).toHaveBeenLastCalledWith("p1", 4));
    expect(commands.improve).not.toHaveBeenCalled();

    vi.mocked(commands.ask).mockResolvedValue({
      status: "ok",
      data: { turn: 5, ending: "stopped", words: "Stopped.", answer: null },
    } as never);
    await act(async () => fireEvent.click(box()));
    await ask("And then?");
    await waitFor(() => expect(commands.ask).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(commands.chat).toHaveBeenLastCalledWith("p1", 5));
    expect(commands.improve).not.toHaveBeenCalled();
    expect(box().checked).toBe(false);
  });

  it("shows a pass that kept the first answer with nothing beside it, and a kept pass when the chat reopens", async () => {
    vi.mocked(commands.chat).mockResolvedValue({
      status: "ok",
      data: [
        {
          id: 1,
          question: "Who decided it?",
          siblings: [1],
          answer: answerOf("ask-4", "Helen Okafor decided the opening date."),
          improved: passOf({
            ending: "kept_first",
            words: "The first answer was chosen, blind, over the candidates: the harness as it is did best, and the first result stands.",
            chosen: undefined,
          }),
        },
      ],
    } as never);
    chat();
    const turn = await screen.findByRole("article", { name: "Turn: Who decided it?" });
    const pass = within(turn).getByRole("region", { name: "Improve pass" });
    expect(within(pass).getByText(/the harness as it is did best, and the first result stands/)).toBeTruthy();
    expect(within(pass).queryByRole("region", { name: "Answer after improving" })).toBeNull();
    expect(within(within(turn).getByRole("region", { name: "Answer" })).getByText("Helen Okafor decided the opening date.")).toBeTruthy();
  });
  it("draws a pass the chat hands back as running with its stage, its estimate and its Stop, and reads it again until it ends", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const turnOf = (improved: object) => ({
        id: 1,
        question: "Who decided it?",
        siblings: [1],
        answer: answerOf("ask-4", "Helen Okafor decided the opening date."),
        improved,
      });
      const running = passOf({
        ending: "running",
        words: "Asking the practice editor what it would change.",
        spent: "1 model call, 60 tokens and under a minute",
        lanes: [
          { editor: "The procedure editor", words: "It proposed a change to approach.md." },
          { editor: "The practice editor", words: "Its editor has not answered yet." },
        ],
        out: [],
        reasons: [],
        chosen: undefined,
      });
      vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: [turnOf(running)] } as never);
      chat();
      const turn = await screen.findByRole("article", { name: "Turn: Who decided it?" });

      // Running, not a finished pass with nothing in it: its stage, its estimate, and its own Stop.
      const status = within(turn).getByRole("status", { name: "Improving the harness" });
      expect(status.textContent).toContain("Asking the practice editor what it would change.");
      expect(within(turn).getByRole("note", { name: "What this pass is expected to cost" }).textContent).toBe(ESTIMATE);
      expect(within(turn).queryByRole("region", { name: "Improve pass" })).toBeNull();
      fireEvent.click(within(status).getByRole("button", { name: "Stop improving" }));
      expect(commands.cancelImprove).toHaveBeenCalledWith("p1");
      expect(commands.improve).not.toHaveBeenCalled();

      // Read again: a stage further on, then stopped. Once it has ended it is drawn as it ended and read no more.
      const reads = vi.mocked(commands.chat).mock.calls.length;
      vi.mocked(commands.chat).mockResolvedValue({
        status: "ok",
        data: [turnOf({ ...running, words: "Running the task on the procedure editor's candidate." })],
      } as never);
      await act(async () => vi.advanceTimersByTimeAsync(2000));
      expect(commands.chat).toHaveBeenLastCalledWith("p1", 1);
      expect(within(turn).getByRole("status", { name: "Improving the harness" }).textContent).toContain(
        "Running the task on the procedure editor's candidate.",
      );
      vi.mocked(commands.chat).mockResolvedValue({
        status: "ok",
        data: [turnOf({ ...running, ending: "stopped", words: "The pass was stopped. The first result stands." })],
      } as never);
      await act(async () => vi.advanceTimersByTimeAsync(2000));
      expect(within(turn).queryByRole("status", { name: "Improving the harness" })).toBeNull();
      const pass = within(turn).getByRole("region", { name: "Improve pass" });
      expect(within(pass).getByText("The pass was stopped. The first result stands.")).toBeTruthy();
      const ended = vi.mocked(commands.chat).mock.calls.length;
      expect(ended).toBe(reads + 2);
      await act(async () => vi.advanceTimersByTimeAsync(6000));
      expect(vi.mocked(commands.chat).mock.calls.length).toBe(ended);
      // The answer is as it was given throughout.
      expect(within(within(turn).getByRole("region", { name: "Answer" })).getByText("Helen Okafor decided the opening date.")).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it("drops a reply that comes back for a project no longer shown", async () => {
    let late: (r: unknown) => void = () => undefined;
    vi.mocked(commands.improveEstimate).mockImplementation((p) =>
      p === "p1"
        ? (new Promise((resolve) => {
            late = resolve as (r: unknown) => void;
          }) as never)
        : (Promise.resolve({ status: "ok", data: { words: "The other project's tip.", over: false } }) as never),
    );
    const view = chat();
    await screen.findByText("And why was it moved?");
    view.rerender(<ProjectChat project="p2" name="Other" lastQuestion={null} onAsked={() => undefined} onOpenCitation={() => undefined} />);
    await waitFor(() => expect(box().closest("label")?.getAttribute("title")).toBe("The other project's tip."));
    // The first project's estimate arrives late: the tip stays the shown project's.
    await act(async () => late({ status: "ok", data: { words: TIP, over: false } }));
    expect(box().closest("label")?.getAttribute("title")).toBe("The other project's tip.");
  });
});

describe("what a question taught the person's profile (S104)", () => {
  const PROFILE = { learning: true, fields: [], notes: [], note: "", room: "" };
  beforeEach(() => {
    vi.mocked(commands.chat).mockReset();
    vi.mocked(commands.ask).mockReset();
    vi.mocked(commands.undoRemembered).mockReset();
    vi.mocked(commands.improveEstimate).mockReset();
    vi.mocked(commands.improveEstimate).mockResolvedValue({ status: "ok", data: { words: TIP, over: false } });
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: [] });
  });

  it("shows Remembered with Undo under the turn just asked, and undoes that change through the core", async () => {
    vi.mocked(commands.ask).mockResolvedValue({
      status: "ok",
      data: {
        turn: 1,
        ending: "delivered",
        words: "Answered.",
        answer: null,
        remembered: [
          { id: 7, words: "you like short answers" },
          { id: 8, words: '"Always name the page."' },
        ],
        notRemembered: "Not remembered: a preference kept in your own words is at most 300 characters, and that sentence is longer.",
      },
    });
    vi.mocked(commands.chat).mockImplementation((_, through) =>
      Promise.resolve({
        status: "ok",
        data: through === 1 ? [{ id: 1, question: "Keep answers short. Who decided?", siblings: [1] }] : [],
      }),
    );
    vi.mocked(commands.undoRemembered).mockResolvedValue({ status: "ok", data: PROFILE });
    chat();
    fireEvent.change(await screen.findByLabelText("Your question"), { target: { value: "Keep answers short. Who decided?" } });
    fireEvent.click(screen.getByRole("button", { name: "Ask" }));
    const turn = await screen.findByRole("article", { name: "Turn: Keep answers short. Who decided?" });
    const said = await within(turn).findByLabelText("Remembered about you");
    const lines = within(said).getAllByRole("status");
    expect(lines.map((l) => l.textContent)).toEqual([
      "Remembered: you like short answers.Undo",
      'Remembered: "Always name the page.".Undo',
    ]);
    expect(within(said).getByRole("note").textContent).toContain("Not remembered: a preference kept in your own words");
    // Undo is the core's, for that change alone; the other line stays as it was.
    fireEvent.click(within(lines[0]).getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(commands.undoRemembered).toHaveBeenCalledWith(7));
    expect(await within(said).findByText("Undone. It is not remembered: you like short answers.")).toBeTruthy();
    expect(within(said).getAllByRole("button", { name: "Undo" })).toHaveLength(1);
    expect(commands.undoRemembered).toHaveBeenCalledTimes(1);
  });

  it("shows what a reopened chat's turn taught, and says why an undo was refused, the line left as it was", async () => {
    vi.mocked(commands.chat).mockResolvedValue({
      status: "ok",
      data: [
        { id: 1, question: "Keep answers short. Who decided?", siblings: [1], remembered: [{ id: 7, words: "you like short answers" }] },
        { id: 2, parent: 1, question: "And why?", siblings: [2] },
      ],
    });
    vi.mocked(commands.undoRemembered).mockResolvedValue({
      status: "error",
      error: {
        problem: "learning/profile-changed-since",
        message: "That cannot be undone on its own: your preference for length has been changed again since.",
        nextStep: "Nothing was changed. Set it as you like under Memory, About you.",
      },
    });
    chat();
    const first = await screen.findByRole("article", { name: "Turn: Keep answers short. Who decided?" });
    expect(within(first).getByText(/Remembered: you like short answers\./)).toBeTruthy();
    // A turn that taught nothing shows no such line.
    const second = screen.getByRole("article", { name: "Turn: And why?" });
    expect(within(second).queryByLabelText("Remembered about you")).toBeNull();
    fireEvent.click(within(first).getByRole("button", { name: "Undo" }));
    expect(
      await within(first).findByText(/your preference for length has been changed again since/),
    ).toBeTruthy();
    expect(within(first).getByRole("button", { name: "Undo" })).toBeTruthy();
  });
});

describe("the kind of task (S181, S182, S184)", () => {
  beforeEach(() => {
    vi.mocked(commands.chat).mockReset();
    vi.mocked(commands.ask).mockReset();
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: [] });
    vi.mocked(commands.improveEstimate).mockResolvedValue({ status: "ok", data: { words: TIP, over: false } });
  });

  it("lets the Companion decide unless a kind is chosen, and sends the one chosen", async () => {
    vi.mocked(commands.ask).mockResolvedValue({ status: "ok", data: { turn: 1, ending: "delivered", words: "Answered.", answer: null } });
    chat();
    const picker = (await screen.findByLabelText("Kind of task")) as HTMLSelectElement;
    expect(picker.value).toBe("");
    expect(within(picker).getByRole("option", { name: "Edit (not source-checked)" })).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Your question"), { target: { value: "How would I lay out a risk register?" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    expect(commands.ask).toHaveBeenLastCalledWith("p1", "How would I lay out a risk register?", null, null, null, expect.anything());
    fireEvent.change(picker, { target: { value: "chat" } });
    fireEvent.change(screen.getByLabelText("Your question"), { target: { value: "And for a small project?" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    expect(commands.ask).toHaveBeenLastCalledWith("p1", "And for a small project?", 1, "chat", null, expect.anything());
  });

  it("shows an unchecked result as written, its kind, Not source-checked and its gaps, with no verdict", async () => {
    vi.mocked(commands.ask).mockResolvedValue({
      status: "ok",
      data: {
        turn: 1,
        ending: "delivered",
        words: "Delivered.",
        answer: {
          run: "ask-1",
          claims: [],
          caveats: ["Missing: the cases' delivery date"],
          verification: { verified: false, supported: 0, unsupported: 0 },
          kind: { key: "draft", words: "Draft", checked: false },
          written: {
            title: "Delivery risks",
            sections: [{ heading: "Delivery risks", paragraphs: ["The cases arrive in [missing: the cases' delivery date]."], runs: [] }],
            done: "",
            files: [],
            changes: [],
            acted: false,
            label: "Not source-checked",
          },
        },
      },
    });
    chat();
    fireEvent.change(await screen.findByLabelText("Your question"), { target: { value: "Add a section on delivery risks." } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    const result = await screen.findByRole("region", { name: "Answer" });
    expect(within(result).getByText("Draft")).toBeTruthy();
    expect(within(result).getByText("Not source-checked")).toBeTruthy();
    expect(within(result).getByText("missing: the cases' delivery date").tagName).toBe("MARK");
    expect(within(result).getByText("Missing: the cases' delivery date")).toBeTruthy();
    expect(within(result).queryByText(/✓|✗/)).toBeNull();
    // Written as a Word file, with no sources (S204).
    vi.mocked(commands.createDocument).mockResolvedValueOnce({ status: "ok", data: "Written to outputs/Delivery risks.docx. Not source-checked: it carries no sources." });
    await act(async () => fireEvent.click(within(result).getByRole("button", { name: "Create a Word document" })));
    expect(commands.createDocument).toHaveBeenLastCalledWith("p1", "ask-1", null);
    expect(await within(result).findByText("Written to outputs/Delivery risks.docx. Not source-checked: it carries no sources.")).toBeTruthy();
  });

  it("asks a turn's question again as the kind picked", async () => {
    vi.mocked(commands.ask).mockResolvedValue({
      status: "ok",
      data: {
        turn: 1,
        ending: "delivered",
        words: "Delivered.",
        answer: {
          run: "ask-1",
          claims: [],
          caveats: [],
          verification: { verified: false, supported: 0, unsupported: 0 },
          kind: { key: "chat", words: "Chat", checked: false },
          written: { title: "", sections: [], done: "Each risk with its owner.", files: [], changes: [], acted: false, label: "Not source-checked" },
          drewOn: {
            words: "1 document.",
            documents: [{ passages: 2, opens: { doc: "d1", start: 0, end: 20, snippet: "The plan lists risks.", title: "plan.md" } }],
            pages: [],
          },
        },
      },
    });
    chat();
    fireEvent.change(await screen.findByLabelText("Your question"), { target: { value: "What does the plan say about risks?" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    // What it drew on, from the run's record, each document opening at its passage (S186).
    expect(await screen.findByText("What it drew on: 1 document.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "plan.md" })).toBeTruthy();
    expect(screen.getByText("2 passages")).toBeTruthy();
    const again = (await screen.findByLabelText("Ask again as")) as HTMLSelectElement;
    expect(within(again).queryByRole("option", { name: "Chat" })).toBeNull();
    await act(async () => fireEvent.change(again, { target: { value: "answer" } }));
    expect(commands.ask).toHaveBeenLastCalledWith("p1", "What does the plan say about risks?", null, "answer", null, expect.anything());
  });
});

describe("the open document (S194, S195)", () => {
  beforeEach(() => {
    vi.mocked(commands.chat).mockReset();
    vi.mocked(commands.ask).mockReset();
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: [] });
    vi.mocked(commands.improveEstimate).mockResolvedValue({ status: "ok", data: { words: TIP, over: false } });
  });

  it("says so when the selected words changed while the person was away from the page, and reads no selection (S255)", async () => {
    render(
      <ProjectChat
        project="p1"
        name="Demo"
        lastQuestion={null}
        onAsked={() => undefined}
        onOpenCitation={() => undefined}
        document={{ name: "Opening delay report.docx", selection: "", selectionChanged: true, read: () => null, apply: vi.fn() }}
      />,
    );
    expect((await screen.findByLabelText("What the turn reads")).textContent).toBe(
      "Reads Opening delay report.docx · the words you selected have changed, so no selection is read",
    );
  });

  it("says what the turn reads, sends the open file, and puts an edit back into it as tracked changes", async () => {
    const open = {
      file: "Opening delay report.docx",
      outline: ["Causes"],
      selection: "The storm let water in.",
      section: "Causes",
      text: "Causes\nThe storm let water in.",
      sectionText: "Causes\nThe storm let water in.",
    };
    const apply = vi.fn(() => Promise.resolve("Put in as a tracked change for you to accept or reject. Save to keep it."));
    const written = { title: "", sections: [{ heading: "", paragraphs: ["Water got in during the storm."], runs: [] }], done: "", files: [], changes: [], acted: false, label: "Not source-checked" };
    vi.mocked(commands.ask).mockResolvedValue({
      status: "ok",
      data: {
        turn: 1,
        ending: "delivered",
        words: "Delivered.",
        answer: { run: "ask-1", claims: [], caveats: [], verification: { verified: false, supported: 0, unsupported: 0 }, kind: { key: "edit", words: "Edit", checked: false }, written },
      },
    });
    render(
      <ProjectChat
        project="p1"
        name="Demo"
        lastQuestion={null}
        onAsked={() => undefined}
        onOpenCitation={() => undefined}
        document={{ name: "Opening delay report.docx", selection: "The storm let water in.", read: () => open, apply }}
      />,
    );
    expect((await screen.findByLabelText("What the turn reads")).textContent).toBe("Reads Opening delay report.docx · the selection “The storm let water in.”");
    fireEvent.change(screen.getByLabelText("Your question"), { target: { value: "Rewrite this more plainly." } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    expect(commands.ask).toHaveBeenLastCalledWith("p1", "Rewrite this more plainly.", null, null, open, expect.anything());
    expect(apply).toHaveBeenCalledWith(written, { edit: "The storm let water in." }, 'Asked: "Rewrite this more plainly.". Not source-checked.');
    expect(await screen.findByText("Put in as a tracked change for you to accept or reject. Save to keep it.")).toBeTruthy();
  });

  it("puts nothing into the open document when the run asked to change something with a tool (S350)", async () => {
    const open = { file: "Opening delay report.docx", outline: [], selection: "", section: null, text: "The storm let water in.", sectionText: "" };
    const apply = vi.fn(() => Promise.resolve("No change was made."));
    const written = {
      title: "A row for the log",
      sections: [{ heading: "", paragraphs: ["The row was added to notes/log.md."], runs: [] }],
      done: "",
      files: [],
      changes: [],
      acted: true,
      label: "Not source-checked",
    };
    vi.mocked(commands.ask).mockResolvedValue({
      status: "ok",
      data: {
        turn: 1,
        ending: "delivered",
        words: "Delivered.",
        answer: { run: "ask-1", claims: [], caveats: [], verification: { verified: false, supported: 0, unsupported: 0 }, kind: { key: "edit", words: "Edit", checked: false }, written },
      },
    });
    render(<ProjectChat project="p1" name="Demo" lastQuestion={null} onAsked={() => undefined} onOpenCitation={() => undefined} document={{ name: "Opening delay report.docx", selection: "", read: () => open, apply }} />);
    fireEvent.change(await screen.findByLabelText("Your question"), { target: { value: "Add a row to notes/log.md." } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    expect(await screen.findByText("The row was added to notes/log.md.")).toBeTruthy();
    expect(apply).not.toHaveBeenCalled();
    expect(screen.queryByText(/No change was made/)).toBeNull();
  });
});

describe("starting a skill in the box (S220)", () => {
  beforeEach(() => {
    vi.mocked(commands.chat).mockReset();
    vi.mocked(commands.ask).mockReset();
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: [] });
    vi.mocked(commands.improveEstimate).mockResolvedValue({ status: "ok", data: { words: TIP, over: false } });
    vi.mocked(commands.ask).mockResolvedValue({ status: "ok", data: { turn: 1, ending: "delivered", words: "Answered.", answer: null } });
  });

  it("uses the skill by name and chooses its kind, which the person can change", async () => {
    chat();
    const group = await screen.findByRole("group", { name: "Start something" });
    await act(async () => fireEvent.click(within(group).getByRole("button", { name: "Write from a folder" })));
    // Started in words, never as a command the person did not type (S253): a tag, and what to give it.
    const box = screen.getByLabelText("Your question") as HTMLTextAreaElement;
    expect(box.value).toBe("");
    expect(within(screen.getByLabelText("Started")).getByText("Write from a folder")).toBeTruthy();
    expect(box.placeholder).toBe("What should it write?");
    expect((screen.getByLabelText("Kind of task") as HTMLSelectElement).value).toBe("draft");
    fireEvent.change(box, { target: { value: "a one-page summary" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    // Sent using the skill by name; the turn shows the skill in words and what was asked of it.
    expect(commands.ask).toHaveBeenLastCalledWith("p1", "/write-from-a-folder a one-page summary", null, "draft", null, expect.anything());
    const turn = screen.getByLabelText("Turn: Write from a folder a one-page summary");
    expect(within(turn).getByText("Write from a folder", { selector: ".tag.skill" })).toBeTruthy();
    expect(turn.querySelector(".question")?.textContent).not.toContain("/write-from-a-folder");
    expect(screen.queryByLabelText("Started")).toBeNull();
  });

  it("can be asked with nothing more, and taken off again (S253)", async () => {
    vi.mocked(commands.startSkills).mockResolvedValue({
      status: "ok",
      data: [{ name: "review-a-document", words: "Review a document", description: "Reviews.", kind: { key: "edit", words: "Edit", checked: false }, asks: "What should it change? Leave this empty to review the whole document." }],
    });
    chat();
    const group = await screen.findByRole("group", { name: "Start something" });
    await act(async () => fireEvent.click(within(group).getByRole("button", { name: "Review a document" })));
    expect((screen.getByLabelText("Your question") as HTMLTextAreaElement).placeholder).toBe("What should it change? Leave this empty to review the whole document.");
    // Taken off: nothing is started, and nothing can be asked of an empty box.
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Do not start Review a document" })));
    expect(screen.queryByLabelText("Started")).toBeNull();
    expect((screen.getByRole("button", { name: "Ask" }) as HTMLButtonElement).disabled).toBe(true);
    // Started again and asked with nothing typed: the skill alone is the ask.
    await act(async () => fireEvent.click(within(screen.getByRole("group", { name: "Start something" })).getByRole("button", { name: "Review a document" })));
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    expect(commands.ask).toHaveBeenLastCalledWith("p1", "/review-a-document", null, "edit", null, expect.anything());
  });

  it("shows a reopened turn's skill in words, and says when it is no longer installed (S253)", async () => {
    vi.mocked(commands.chat).mockResolvedValue({
      status: "ok",
      data: [
        { id: 1, question: "/review-a-document", siblings: [1], skill: { name: "review-a-document", words: "Review a document", asked: "", installed: true } },
        { id: 2, parent: 1, question: "/old-skill the minutes", siblings: [2], skill: { name: "old-skill", words: "Old skill", asked: "the minutes", installed: false } },
      ],
    });
    chat();
    const first = await screen.findByLabelText("Turn: Review a document");
    expect(first.querySelector(".question")?.textContent).not.toContain("/review-a-document");
    const second = screen.getByLabelText("Turn: Old skill the minutes");
    expect(within(second).getByText("Old skill (no longer installed)")).toBeTruthy();
    expect(second.querySelector(".question")?.textContent).toContain("the minutes");
  });
});

describe("a project made to start a skill (S224)", () => {
  it("opens with the skill started: its name in words, what to give it, and its kind chosen", async () => {
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: [] });
    const skill = { name: "write-from-a-folder", words: "Write from a folder", description: "Drafts.", kind: { key: "draft", words: "Draft", checked: false }, asks: "What should it write?" };
    const { rerender } = render(
      <ProjectChat project="p9" name="Bids" lastQuestion={null} onAsked={() => undefined} onOpenCitation={() => undefined} startWith={skill} />,
    );
    await waitFor(() => expect(within(screen.getByLabelText("Started")).getByText("Write from a folder")).toBeTruthy());
    expect((screen.getByLabelText("Your question") as HTMLTextAreaElement).value).toBe("");
    expect((screen.getByLabelText("Your question") as HTMLTextAreaElement).placeholder).toBe("What should it write?");
    await waitFor(() => expect((screen.getByLabelText("Kind of task") as HTMLSelectElement).value).toBe("draft"));
    // The project opened again before anything is asked: the core names the skill a moment after the chat
    // opens, and it is started with its kind, as before (S253).
    rerender(<ProjectChat key="again" project="p9" name="Bids" lastQuestion={null} onAsked={() => undefined} onOpenCitation={() => undefined} />);
    await waitFor(() => expect(screen.queryByLabelText("Started")).toBeNull());
    rerender(<ProjectChat key="again" project="p9" name="Bids" lastQuestion={null} onAsked={() => undefined} onOpenCitation={() => undefined} startWith={skill} />);
    await waitFor(() => expect(within(screen.getByLabelText("Started")).getByText("Write from a folder")).toBeTruthy());
    expect((screen.getByLabelText("Kind of task") as HTMLSelectElement).value).toBe("draft");
  });
});

describe("a draft with no document open (S222)", () => {
  it("is written as a new Working Document and opened, and the turn says so", async () => {
    vi.mocked(commands.chat).mockResolvedValue({ status: "ok", data: [] });
    const written = { title: "Opening plan", sections: [{ heading: "Summary", paragraphs: ["The opening is in May."], runs: [] }], done: "", files: [], changes: [], acted: false, label: "Not source-checked" };
    vi.mocked(commands.ask).mockResolvedValue({
      status: "ok",
      data: {
        turn: 1,
        ending: "delivered",
        words: "Delivered.",
        answer: { run: "ask-7", claims: [], caveats: [], verification: { verified: false, supported: 0, unsupported: 0 }, kind: { key: "draft", words: "Draft", checked: false }, written },
      },
    });
    const draft = vi.fn(() => Promise.resolve("Written as Opening plan.docx in the Working Folder and opened. Not source-checked."));
    render(<ProjectChat project="p1" name="Demo" lastQuestion={null} onAsked={() => undefined} onOpenCitation={() => undefined} onDraftDocument={draft} />);
    fireEvent.change(await screen.findByLabelText("Your question"), { target: { value: "/write-from-a-folder an opening plan" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Ask" })));
    expect(draft).toHaveBeenCalledWith("ask-7", null);
    expect(await screen.findByText("Written as Opening plan.docx in the Working Folder and opened. Not source-checked.")).toBeTruthy();
  });
});

