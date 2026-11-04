import { act, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { JobFrame } from "../bindings";

const channels: { onmessage: (f: JobFrame) => void }[] = [];

vi.mock("../bindings", () => ({
  commands: { startCount: vi.fn(), cancelJob: vi.fn() },
  Channel: class {
    onmessage: (f: JobFrame) => void = () => {};
    constructor() {
      channels.push(this);
    }
  },
}));

import { commands } from "../bindings";
import { CountJob } from "./CountJob";

describe("the test job", () => {
  it("draws the frames the core streams, and Stop cancels that job until it says Stopped", async () => {
    vi.mocked(commands.startCount).mockResolvedValue(4);
    vi.mocked(commands.cancelJob).mockResolvedValue(true);
    render(<CountJob />);
    fireEvent.click(screen.getByRole("button", { name: "Run a test job" }));
    const channel = channels[channels.length - 1];
    act(() => channel.onmessage({ kind: "started", job: 4, words: "counting to 30", total: 30 }));
    act(() => channel.onmessage({ kind: "progress", done: 3, total: 30 }));
    expect(screen.getByText("counting to 30: 3 of 30")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(commands.cancelJob).toHaveBeenCalledWith(4);
    act(() => channel.onmessage({ kind: "stopped", done: 3, total: 30 }));
    expect(screen.getByRole("status").textContent).toBe("Stopped after 3 of 30 steps.");
  });

  it("says so when the job cannot start", async () => {
    vi.mocked(commands.startCount).mockRejectedValue("the core is not answering");
    render(<CountJob />);
    fireEvent.click(screen.getByRole("button", { name: "Run a test job" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("The job could not start: the core is not answering");
  });
});
