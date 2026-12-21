import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { JobProgress } from "./JobProgress";

const noop = () => {};

describe("a long job's progress", () => {
  it("draws each frame as how far it has gone, with a way to stop", () => {
    const onCancel = vi.fn();
    render(
      <JobProgress words="counting to 30" frame={{ kind: "progress", done: 7, total: 30 }} onStart={noop} onCancel={onCancel} />,
    );
    expect(screen.getByText("counting to 30: 7 of 30")).toBeTruthy();
    expect(screen.getByRole("progressbar")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(onCancel).toHaveBeenCalledOnce();
  });

  it("says what a step with nothing to count does, with no count and a bar that only moves", () => {
    const words = "finishing the map: summaries, the same events and the Wiki";
    render(<JobProgress words={words} frame={{ kind: "started", job: 1, words, total: 0 }} onStart={noop} onCancel={noop} />);
    expect(screen.getByText(words)).toBeTruthy();
    expect(screen.queryByText(/ of 0/)).toBeNull();
    expect(screen.getByRole("progressbar").hasAttribute("value")).toBe(false);
    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
  });

  it("says Stopped once cancelled", () => {
    render(<JobProgress words="counting to 30" frame={{ kind: "stopped", done: 7, total: 30 }} onStart={noop} onCancel={noop} />);
    expect(screen.getByRole("status").textContent).toBe("Stopped after 7 of 30 steps.");
    expect(screen.queryByRole("progressbar")).toBeNull();
  });

  it("says what a stopped job did, in its own words", () => {
    render(
      <JobProgress
        words="mapping Demo"
        frame={{ kind: "stopped", done: 1, total: 13, words: "Stopped after mapping 1 of 13 files. What was mapped is kept; update the map to go on." }}
        onStart={noop}
        onCancel={noop}
      />,
    );
    expect(screen.getByRole("status").textContent).toBe("Stopped after mapping 1 of 13 files. What was mapped is kept; update the map to go on.");
  });

  it("says when it is done", () => {
    render(<JobProgress words="counting to 30" frame={{ kind: "finished", words: "Done: counting to 30, 30 steps." }} onStart={noop} onCancel={noop} />);
    expect(screen.getByRole("status").textContent).toBe("Done: counting to 30, 30 steps.");
  });

  it("shows a failed job's catalogue entry in place of its progress", () => {
    render(
      <JobProgress
        words="counting to 30"
        frame={{
          kind: "failed",
          failure: {
            problem: "job/window-gone",
            message: "The job stopped because the window stopped listening to it.",
            nextStep: "Start the job again.",
          },
        }}
        onStart={noop}
        onCancel={noop}
      />,
    );
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toBe("The job stopped because the window stopped listening to it.Start the job again.");
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.queryByText(/of 30/)).toBeNull();
  });

  it("offers to start before any frame has come", () => {
    const onStart = vi.fn();
    render(<JobProgress words={null} frame={null} onStart={onStart} onCancel={noop} />);
    fireEvent.click(screen.getByRole("button", { name: "Run a test job" }));
    expect(onStart).toHaveBeenCalledOnce();
  });
  it("ends a long job with its short line, the account and the notes behind Details (S254)", () => {
    render(
      <JobProgress
        words="mapping Demo"
        frame={{
          kind: "finished",
          short: "Mapped Demo: 15 documents, 184 things, 189 links; some left out.",
          words: "Mapped Demo: 15 files seen, 15 read, 0 unchanged, 212 passages indexed. Extracted 31 parts (0 unchanged): 184 things and 189 links added, 5 links merged, 37 dropped.",
          notes: ["A quote not found in the document: 20 left out."],
        }}
        onStart={noop}
        onCancel={noop}
      />,
    );
    const status = screen.getByRole("status");
    expect(status.textContent).toBe("Mapped Demo: 15 documents, 184 things, 189 links; some left out.");
    expect(status.className).toBe("job-short");
    const details = screen.getByText("Details").closest("details");
    expect(details?.open).toBe(false);
    expect(details?.textContent).toContain("5 links merged, 37 dropped");
    expect(details?.textContent).toContain("A quote not found in the document: 20 left out.");
  });

  it("draws the lead job's start as the primary button and its again as outlined; other jobs stay plain", () => {
    const { unmount } = render(<JobProgress words={null} frame={null} onStart={noop} onCancel={noop} startWords="Map this folder" lead />);
    expect(screen.getByRole("button", { name: "Map this folder" }).className).toBe("job-lead");
    unmount();
    render(<JobProgress words="mapping" frame={{ kind: "stopped", done: 2, total: 9 }} onStart={noop} onCancel={noop} againWords="Map it again" lead />);
    expect(screen.getByRole("button", { name: "Map it again" }).className).toBe("job-lead-again");
  });

  it("leaves a job that is not the lead with a plain start", () => {
    render(<JobProgress words={null} frame={null} onStart={noop} onCancel={noop} startWords="Embed the passages" />);
    expect(screen.getByRole("button", { name: "Embed the passages" }).className).toBe("");
  });
});
