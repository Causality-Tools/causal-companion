import { render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({ commands: { checklist: vi.fn() } }));

import { commands } from "../bindings";
import { Checklist } from "./Checklist";

describe("the project pane's checklist (S226)", () => {
  it("shows each item, done or not, with its weight and the progress, as the core gives them", async () => {
    vi.mocked(commands.checklist).mockResolvedValue({
      status: "ok",
      data: {
        skill: "answer-a-form",
        progress: "1 of 2",
        items: [
          { title: "When is the opening?", weight: "20%", done: true },
          { title: "Who decides?", done: false },
        ],
      },
    });
    render(<Checklist project="p1" refresh={0} />);
    const list = await screen.findByRole("region", { name: "Checklist" });
    expect(within(list).getByText("1 of 2")).toBeTruthy();
    expect(within(list).getByText("When is the opening?").closest("li")?.className).toBe("done");
    expect(within(list).getByText(/20%/)).toBeTruthy();
    expect(within(list).getByText("Who decides?")).toBeTruthy();
  });

  it("shows nothing for a project with no checklist", async () => {
    vi.mocked(commands.checklist).mockResolvedValue({ status: "ok", data: null });
    render(<Checklist project="p1" refresh={0} />);
    await waitFor(() => expect(commands.checklist).toHaveBeenCalled());
    expect(screen.queryByRole("region", { name: "Checklist" })).toBeNull();
  });

  it("says why when the core cannot read it, in its own section", async () => {
    vi.mocked(commands.checklist).mockResolvedValue({
      status: "error",
      error: { problem: "store/unreadable", message: "The project's file could not be read.", nextStep: "Open it again." },
    });
    render(<Checklist project="p1" refresh={0} />);
    const list = await screen.findByRole("region", { name: "Checklist" });
    expect(within(list).getByText("The project's file could not be read.")).toBeTruthy();
  });
});
