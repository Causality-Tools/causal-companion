import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../bindings";
import { SavedReplies } from "./SavedReplies";

vi.mock("../bindings", () => ({ commands: { cacheSettings: vi.fn(), setCacheLife: vi.fn(), clearCache: vi.fn() } }));

const kept = { lifeDays: 60, replies: 4812, words: "4,812 replies · 38.4 MB" };

describe("the saved model replies", () => {
  beforeEach(() => {
    vi.mocked(commands.cacheSettings).mockResolvedValue({ status: "ok", data: kept });
  });

  it("shows how many there are and how long each is kept, and keeps a new life", async () => {
    vi.mocked(commands.setCacheLife).mockResolvedValue({ status: "ok", data: { ...kept, lifeDays: 7 } });
    render(<SavedReplies />);
    expect(await screen.findByText("4,812 replies · 38.4 MB")).toBeTruthy();
    const days = screen.getByRole("spinbutton") as HTMLInputElement;
    expect(days.value).toBe("60");
    fireEvent.change(days, { target: { value: "7" } });
    fireEvent.submit(screen.getByRole("form", { name: "How long each reply is kept" }));
    expect(commands.setCacheLife).toHaveBeenCalledWith(7);
  });

  it("clears every reply only after saying what that means", async () => {
    vi.mocked(commands.clearCache).mockResolvedValue({ status: "ok", data: "Removed 4812 saved replies; each call will be asked of its host again." });
    render(<SavedReplies />);
    fireEvent.click(await screen.findByRole("button", { name: "Clear all…" }));
    expect(screen.getByText(/^Clear every saved reply\? Each call will be asked of its host again/)).toBeTruthy();
    expect(commands.clearCache).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Clear all" }));
    expect(await screen.findByText("Removed 4812 saved replies; each call will be asked of its host again.")).toBeTruthy();
    expect(commands.clearCache).toHaveBeenCalledWith(null);
  });

  it("says why a life outside 1 to 365 days is refused", async () => {
    vi.mocked(commands.setCacheLife).mockResolvedValue({
      status: "error",
      error: { problem: "models/cache-life", message: "Saved model replies cannot be kept for 0 days.", nextStep: "Choose from 1 to 365 days." },
    });
    render(<SavedReplies />);
    fireEvent.change(await screen.findByRole("spinbutton"), { target: { value: "0" } });
    fireEvent.submit(screen.getByRole("form", { name: "How long each reply is kept" }));
    expect(await screen.findByText(/Saved model replies cannot be kept for 0 days\./)).toBeTruthy();
  });
});
