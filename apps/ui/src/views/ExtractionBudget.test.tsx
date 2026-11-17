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

const words = "New and changed files are read on their own up to 2,000,000 tokens a month in each project.";

describe("the extraction budget every project follows (S047, S287)", () => {
  it("shows the budget in the core's words and saves a new figure through the core", async () => {
    vi.mocked(commands.extractionBudget).mockResolvedValue({ status: "ok", data: { tokens: 2000000, words, waiting: [] } });
    vi.mocked(commands.setExtractionBudget).mockResolvedValue({
      status: "ok",
      data: { tokens: 500000, words: "New and changed files are read on their own up to 500,000 tokens a month in each project.", waiting: [] },
    });
    render(<ExtractionBudget />);
    expect(await screen.findByText(words)).toBeTruthy();
    expect(commands.extractionBudget).toHaveBeenCalledWith(null);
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
    await waitFor(() => expect(commands.setExtractionBudget).toHaveBeenCalledWith(500000));
    expect(await screen.findByText("New and changed files are read on their own up to 500,000 tokens a month in each project.")).toBeTruthy();
    expect(save.disabled).toBe(true);
  });

  it("says in the core's words when the budget could not be saved, and keeps what was shown", async () => {
    vi.mocked(commands.extractionBudget).mockResolvedValue({ status: "ok", data: { tokens: 2000000, words, waiting: [] } });
    vi.mocked(commands.setExtractionBudget).mockResolvedValue({
      status: "error",
      error: { problem: "store/unavailable", message: "Your settings could not be written, so the budget is as it was.", nextStep: "Try again." },
    });
    render(<ExtractionBudget />);
    fireEvent.change(await screen.findByLabelText("Tokens a month"), { target: { value: "0" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Your settings could not be written, so the budget is as it was.")).toBeTruthy();
    expect(screen.getByText(words)).toBeTruthy();
  });
});
