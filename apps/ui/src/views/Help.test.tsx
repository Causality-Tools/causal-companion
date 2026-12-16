import { render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: {
    help: vi.fn(() =>
      Promise.resolve([
        { heading: "What you need", lines: ["Two machines of yours.", "One decides, one writes."] },
        { heading: "When something fails", lines: ["The message says what to do next."] },
      ]),
    ),
  },
}));

import { Help } from "./Help";

describe("Help (S429)", () => {
  it("draws the core's parts in the core's order, each line as given", async () => {
    render(<Help />);
    const need = await screen.findByRole("region", { name: "What you need" });
    expect([...need.querySelectorAll("p")].map((p) => p.textContent)).toEqual(["Two machines of yours.", "One decides, one writes."]);
    expect(screen.getAllByRole("heading").map((h) => h.textContent)).toEqual(["What you need", "When something fails"]);
    expect(within(need).queryByRole("link")).toBeNull();
  });
});
