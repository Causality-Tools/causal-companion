import { act, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

let channel: { onmessage: ((f: unknown) => void) | null } | null = null;

vi.mock("../bindings", () => ({
  Channel: class {
    onmessage: ((f: unknown) => void) | null = null;
    constructor() {
      channel = this;
    }
  },
  commands: {
    meaningBehind: vi.fn(),
    embedProject: vi.fn(() => Promise.resolve(3)),
    cancelJob: vi.fn(() => Promise.resolve(true)),
  },
}));

import { commands } from "../bindings";
import { EmbedJob } from "./EmbedJob";

const behind =
  "Search by meaning reaches 120 of 400 passages: the meaning model changed to Qwen3-Embedding-0.6B (fp32), and the rest are being embedded with it. Until then they are found by words alone.";

describe("a project's passages embedded again when its meaning model changes (S019)", () => {
  beforeEach(() => {
    vi.mocked(commands.embedProject).mockClear();
    channel = null;
  });

  it("starts on its own when search by meaning is behind, and says so until it finishes", async () => {
    vi.mocked(commands.meaningBehind).mockResolvedValue({ status: "ok", data: behind });
    render(<EmbedJob project="p1" />);
    expect(await screen.findByText(behind)).toBeTruthy();
    await waitFor(() => expect(commands.embedProject).toHaveBeenCalledWith("p1", expect.anything()));
    act(() => channel?.onmessage?.({ kind: "started", job: 3, words: "Embedding Demo's passages by meaning", total: 280 }));
    act(() => channel?.onmessage?.({ kind: "progress", done: 40, total: 280 }));
    expect(screen.getByText("Embedding Demo's passages by meaning: 40 of 280")).toBeTruthy();
    act(() => channel?.onmessage?.({ kind: "finished", words: "Search by meaning reaches every passage of Demo: 280 embedded now." }));
    expect(screen.queryByText(behind)).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("Search by meaning reaches every passage of Demo: 280 embedded now.");
  });

  it("shows nothing and starts nothing when search by meaning reaches every passage", async () => {
    vi.mocked(commands.meaningBehind).mockResolvedValue({ status: "ok", data: null });
    const { container } = render(<EmbedJob project="p1" />);
    await waitFor(() => expect(commands.meaningBehind).toHaveBeenCalled());
    expect(container.textContent).toBe("");
    expect(commands.embedProject).not.toHaveBeenCalled();
  });
});
