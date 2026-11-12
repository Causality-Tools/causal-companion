import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands, type AngleView_Serialize as AngleView } from "../bindings";
import { Perspectives, addressing, completions, typingHandle } from "./Perspectives";
import { ProjectChat } from "./ProjectChat";

vi.mock("../bindings", () => ({
  commands: {
    projectAngles: vi.fn(),
    swapAngle: vi.fn(),
    documentTypes: vi.fn(() => Promise.resolve({ status: "ok", data: { held: [], library: [], documents: [] } })),
    chat: vi.fn(() => Promise.resolve({ status: "ok", data: [] })),
    lastAnswer: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    improveEstimate: vi.fn(() => Promise.resolve({ status: "ok", data: null })),
    ask: vi.fn(),
  },
  events: { foldersDropped: { listen: vi.fn(() => Promise.resolve(() => undefined)) } },
  Channel: class {},
}));

const angle = (id: string, name: string, handle: string, more: Partial<AngleView> = {}): AngleView => ({
  id,
  name,
  handle,
  module: "jots",
  default: false,
  off: null,
  ...more,
});
const review = angle("jots.review", "Review", "@review", { default: true });
const tidy = angle("jots.tidy", "Tidy", "@tidy");
const gone = angle("tallies.count", "Count", "@count", { off: "Its pack is off in this project" });
const general = angle("general", "General", "@general", { module: null });
const extra = angle("marks.edit", "Edit", "@edit");

function Composer() {
  const [q, setQ] = useState("who decided?");
  return (
    <>
      <p aria-label="Question">{q}</p>
      <Perspectives project="p1" question={q} onQuestion={setQ} />
    </>
  );
}

describe("the perspective picker (S119)", () => {
  beforeEach(() => vi.clearAllMocks());

  it("lists the project's perspectives, its default first, one whose pack is off greyed", async () => {
    vi.mocked(commands.projectAngles).mockResolvedValue({
      status: "ok",
      data: { held: [review, tidy, gone], library: [], cap: 4 },
    });
    render(<Composer />);
    fireEvent.click(await screen.findByRole("button", { name: "Perspective" }));
    expect(commands.projectAngles).toHaveBeenCalledWith("p1");
    const list = screen.getByRole("list", { name: "This project's perspectives" });
    expect(list.textContent).toContain("Review @review Default perspective");
    const off = screen.getByRole("button", { name: "Count @count" }) as HTMLButtonElement;
    expect(off.disabled).toBe(true);
    expect(off.title).toBe("Its pack is off in this project");
    expect(list.textContent).toContain("Its pack is off in this project");
    // Choosing one addresses it: its handle goes into the question, once.
    fireEvent.click(screen.getByRole("button", { name: "Tidy @tidy" }));
    expect(screen.getByLabelText("Question").textContent).toBe("@tidy who decided?");
    fireEvent.click(screen.getByRole("button", { name: "Tidy @tidy" }));
    expect(screen.getByLabelText("Question").textContent).toBe("@tidy who decided?");
  });

  it("puts the list away on a click elsewhere, and when a question is sent", async () => {
    vi.mocked(commands.projectAngles).mockResolvedValue({ status: "ok", data: { held: [review, tidy], library: [], cap: 4 } });
    const { rerender } = render(
      <>
        <p>elsewhere</p>
        <Perspectives project="p1" question="q" onQuestion={() => undefined} />
      </>,
    );
    fireEvent.click(await screen.findByRole("button", { name: "Perspective" }));
    expect(screen.getByRole("group", { name: "Perspectives" })).toBeTruthy();
    fireEvent.mouseDown(screen.getByText("elsewhere"));
    expect(screen.queryByRole("group", { name: "Perspectives" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Perspective" }));
    rerender(
      <>
        <p>elsewhere</p>
        <Perspectives project="p1" question="q" onQuestion={() => undefined} disabled />
      </>,
    );
    expect(screen.queryByRole("group", { name: "Perspectives" })).toBeNull();
  });

  it("takes a perspective in from the library, asking which one goes when the project holds its cap", async () => {
    const held = [review, tidy, general, angle("jots.check", "Check", "@check")];
    vi.mocked(commands.projectAngles).mockResolvedValue({ status: "ok", data: { held, library: [extra], cap: 4 } });
    vi.mocked(commands.swapAngle)
      .mockResolvedValueOnce({
        status: "error",
        error: { problem: "app/angles-full", message: "This project already holds 4 perspectives: Review, Tidy, General, Check.", nextStep: "Choose which one to swap out for it." },
      })
      .mockResolvedValueOnce({
        status: "ok",
        data: { held: [review, tidy, extra, held[3]], library: [general], cap: 4 },
      });
    render(<Composer />);
    fireEvent.click(await screen.findByRole("button", { name: "Perspective" }));
    fireEvent.click(screen.getByRole("button", { name: "Add Edit" }));
    await waitFor(() => expect(commands.swapAngle).toHaveBeenCalledWith("p1", "marks.edit", null));
    const ask = await screen.findByRole("dialog", { name: "Which one goes?" });
    expect(ask.textContent).toContain("This project holds 4 perspectives. Which one goes for Edit?");
    fireEvent.click(screen.getByRole("button", { name: "Swap out General" }));
    await waitFor(() => expect(commands.swapAngle).toHaveBeenLastCalledWith("p1", "marks.edit", "general"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByRole("button", { name: "Edit @edit" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add General" })).toBeTruthy();
  });
});

describe("typing @ in the composer (S119)", () => {
  beforeEach(() => vi.clearAllMocks());

  it("reads the handle being typed and what it completes to", () => {
    expect(typingHandle("who decided? @ti", 16)).toEqual({ start: 13, typed: "ti" });
    expect(typingHandle("@", 1)).toEqual({ start: 0, typed: "" });
    expect(typingHandle("mail jo@ex", 10)).toBeNull();
    expect(completions([review, tidy, gone], "")).toEqual([review, tidy]);
    expect(completions([review, tidy, gone], "t")).toEqual([tidy]);
    expect(addressing("", "@tidy")).toBe("@tidy ");
  });

  it("offers the project's perspectives after @ and completes one", async () => {
    vi.mocked(commands.projectAngles).mockResolvedValue({
      status: "ok",
      data: { held: [review, tidy, gone], library: [], cap: 4 },
    });
    render(<ProjectChat project="p1" name="Notes" lastQuestion={null} onAsked={() => undefined} onOpenCitation={() => undefined} />);
    await screen.findByRole("button", { name: "Perspective" });
    const box = screen.getByLabelText("Your question") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "who decided? @", selectionStart: 14 } });
    const offered = screen.getByRole("listbox", { name: "Perspectives to address" });
    expect(offered.textContent).toContain("@review Review");
    expect(offered.textContent).toContain("@tidy Tidy");
    expect(offered.textContent).not.toContain("@count");
    fireEvent.change(box, { target: { value: "who decided? @t", selectionStart: 15 } });
    fireEvent.click(screen.getByRole("button", { name: "@tidy Tidy" }));
    expect(box.value).toBe("who decided? @tidy ");
    expect(screen.queryByRole("listbox", { name: "Perspectives to address" })).toBeNull();
    // Tab completes the first.
    fireEvent.change(box, { target: { value: "@r and more", selectionStart: 2 } });
    fireEvent.keyDown(box, { key: "Tab" });
    expect(box.value).toBe("@review and more");
  });
});
