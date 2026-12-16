// S428: the causes that wait for the person, over a stand-in for the core.
import { fireEvent, render, screen, within } from "@testing-library/react";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({ commands: { causesToCheck: vi.fn(), checkCause: vi.fn() } }));

import { commands } from "../bindings";
import { CausesToCheck } from "./CausesToCheck";

const cause = (n: number, over: object = {}) => ({
  from: `a${n}`,
  to: `b${n}`,
  cause: `Cause ${n}`,
  effect: `Effect ${n}`,
  why: "Someone the document reports says so.",
  quote: { doc: "d1", start: 3, end: 9, snippet: `words ${n}`, title: "minutes.docx" },
  ...over,
});
const ok = (data: object[]) => ({ status: "ok" as const, data }) as never;

beforeEach(() => vi.resetAllMocks());

describe("causes to check (S428)", () => {
  it("is nothing where nothing waits, and is not read while a map runs", async () => {
    vi.mocked(commands.causesToCheck).mockResolvedValue(ok([]));
    const { container, rerender } = render(<CausesToCheck project="p1" mapping onOpenEvidence={vi.fn()} onAnswered={vi.fn()} />);
    expect(commands.causesToCheck).not.toHaveBeenCalled();
    rerender(<CausesToCheck project="p1" mapping={false} onOpenEvidence={vi.fn()} onAnswered={vi.fn()} />);
    await vi.waitFor(() => expect(commands.causesToCheck).toHaveBeenCalledWith("p1"));
    expect(container.textContent).toBe("");
  });

  it("says how many wait, shows each with its reason and quote, and keeps an answer in its place with Undo", async () => {
    vi.mocked(commands.causesToCheck).mockResolvedValue(ok([cause(1), cause(2)]));
    const opened = vi.fn();
    const answered = vi.fn();
    // As the window runs it: an update that spoils what it is given loses the whole list.
    render(
      <StrictMode>
        <CausesToCheck project="p1" mapping={false} onOpenEvidence={opened} onAnswered={answered} />
      </StrictMode>,
    );
    const line = await screen.findByRole("button", { name: /2 causes to check/ });
    expect(screen.queryByText(/Cause 1/)).toBeNull();
    fireEvent.click(line);
    const [first] = screen.getAllByRole("listitem");
    expect(first!.textContent).toContain("Someone the document reports says so.");
    fireEvent.click(within(first!).getByRole("button", { name: /words 1/ }));
    expect(opened).toHaveBeenCalledWith(cause(1).quote);

    // The core lists the answered last; here it stays where it was pressed.
    vi.mocked(commands.checkCause).mockResolvedValue(ok([cause(2), cause(1, { answer: true })]));
    fireEvent.click(within(first!).getByRole("button", { name: "It is a cause" }));
    expect(await screen.findByText("On the graph, as your answer.")).toBeTruthy();
    expect(commands.checkCause).toHaveBeenCalledWith("p1", "a1", "b1", true);
    expect(answered).toHaveBeenCalledTimes(1);
    expect(screen.getAllByRole("listitem")[0]!.textContent).toContain("Cause 1");
    expect(screen.getByRole("button", { name: /1 cause to check/ })).toBeTruthy();

    vi.mocked(commands.checkCause).mockResolvedValue(ok([cause(1), cause(2)]));
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("button", { name: /2 causes to check/ })).toBeTruthy();
    expect(commands.checkCause).toHaveBeenLastCalledWith("p1", "a1", "b1", null);
  });

  it("says when an answer could not be kept, and changes nothing", async () => {
    vi.mocked(commands.causesToCheck).mockResolvedValue(ok([cause(1)]));
    vi.mocked(commands.checkCause).mockRejectedValue(new Error("gone"));
    const answered = vi.fn();
    render(<CausesToCheck project="p1" mapping={false} onOpenEvidence={vi.fn()} onAnswered={answered} />);
    fireEvent.click(await screen.findByRole("button", { name: /1 cause to check/ }));
    fireEvent.click(screen.getByRole("button", { name: "It is not" }));
    expect(await screen.findByText(/could not be kept; nothing changed/)).toBeTruthy();
    expect(answered).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "It is not" })).toBeTruthy();
  });
});
