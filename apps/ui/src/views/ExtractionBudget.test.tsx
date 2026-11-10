import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { commands } from "../bindings";
import { ExtractionBudget } from "./ExtractionBudget";

vi.mock("../bindings", () => ({
  commands: {
    extractionBudget: vi.fn(),
    setExtractionBudget: vi.fn(),
  },
}));

const words = "New and changed files are read on their own up to 2,000,000 tokens a month; this month 1,250 are used.";

describe("a project's extraction budget (S047)", () => {
  it("shows the budget in the core's words and saves a new figure through the core", async () => {
    vi.mocked(commands.extractionBudget).mockResolvedValue({ status: "ok", data: { tokens: 2000000, words, waiting: [] } });
    vi.mocked(commands.setExtractionBudget).mockResolvedValue({
      status: "ok",
      data: { tokens: 500000, words: "New and changed files are read on their own up to 500,000 tokens a month; this month 1,250 are used.", waiting: [] },
    });
    const onSaved = vi.fn();
    render(<ExtractionBudget project="p1" onSaved={onSaved} />);
    expect(await screen.findByText(words)).toBeTruthy();
    const field = screen.getByLabelText("Tokens a month") as HTMLInputElement;
    expect(field.value).toBe("2000000");
    const save = screen.getByRole("button", { name: "Save" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    // Only a whole number is handed over.
    fireEvent.change(field, { target: { value: "" } });
    expect(save.disabled).toBe(true);
    fireEvent.change(field, { target: { value: "500000" } });
    expect(save.disabled).toBe(false);
    fireEvent.click(save);
    await waitFor(() => expect(commands.setExtractionBudget).toHaveBeenCalledWith("p1", 500000));
    expect(await screen.findByText("New and changed files are read on their own up to 500,000 tokens a month; this month 1,250 are used.")).toBeTruthy();
    expect(onSaved).toHaveBeenCalledTimes(1);
    expect(save.disabled).toBe(true);
  });

  it("says in the core's words when the budget could not be saved, and keeps what was shown", async () => {
    vi.mocked(commands.extractionBudget).mockResolvedValue({ status: "ok", data: { tokens: 2000000, words, waiting: [] } });
    vi.mocked(commands.setExtractionBudget).mockResolvedValue({
      status: "error",
      error: { problem: "desktop/no-such-project", message: "That project is not in your list any more.", nextStep: "Choose another project, or make a new one." },
    });
    render(<ExtractionBudget project="p1" />);
    fireEvent.change(await screen.findByLabelText("Tokens a month"), { target: { value: "0" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("That project is not in your list any more.")).toBeTruthy();
    expect(screen.getByText(words)).toBeTruthy();
  });
});
