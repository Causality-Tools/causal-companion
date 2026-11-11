import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { commands } from "../bindings";
import { ProjectModules } from "./ProjectModules";

vi.mock("../bindings", () => ({
  commands: {
    projectModules: vi.fn(),
    setProjectModule: vi.fn(),
    setMainModule: vi.fn(),
  },
}));

const pack = (name: string, on: boolean, primary: boolean) => ({
  name,
  title: `Invented ${name}`,
  about: `For ${name}.`,
  kinds: [],
  on,
  primary,
});

describe("a project's packs (S118)", () => {
  it("shows the Main pack and those Also used, and makes another the Main pack", async () => {
    vi.mocked(commands.projectModules).mockResolvedValue({
      status: "ok",
      data: [pack("jots", true, true), pack("tallies", true, false), pack("marks", false, false)],
    });
    vi.mocked(commands.setMainModule).mockResolvedValue({
      status: "ok",
      data: [pack("jots", true, false), pack("tallies", true, true), pack("marks", false, false)],
    });
    render(<ProjectModules project="p1" mapping={false} />);
    expect(await screen.findByText("Main pack: Invented jots.")).toBeTruthy();
    const items = screen.getAllByRole("listitem");
    expect(within(items[0]).getByText("Main pack")).toBeTruthy();
    expect(within(items[1]).getByText("Also used")).toBeTruthy();
    expect(within(items[2]).queryByText(/Main pack|Also used/)).toBeNull();
    expect(screen.getAllByRole("button", { name: "Make it the Main pack" })).toHaveLength(1);
    fireEvent.click(within(items[1]).getByRole("button", { name: "Make it the Main pack" }));
    await waitFor(() => expect(commands.setMainModule).toHaveBeenCalledWith("p1", "tallies"));
    expect(await screen.findByText("Main pack: Invented tallies.")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("Invented tallies is the Main pack.");
  });
});
