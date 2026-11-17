import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../bindings";
import { Organisation } from "./Organisation";

vi.mock("../bindings", () => ({
  commands: { organisation: vi.fn(), setOrganisation: vi.fn() },
}));

const none = { name: null, words: "No folder is chosen. Choose your organisation's folder once, and every project draws on it." };
const chosen = { name: "Our company", words: "Shared · 53 documents · mapped 5 Nov 2026. Every project draws on it." };

describe("the organisation's folder, in the app's settings (S288)", () => {
  beforeEach(() => {
    vi.mocked(commands.organisation).mockReset();
    vi.mocked(commands.setOrganisation).mockReset();
  });

  it("says none is chosen, and chooses one in the system's dialog through the core", async () => {
    vi.mocked(commands.organisation).mockResolvedValue({ status: "ok", data: none });
    vi.mocked(commands.setOrganisation).mockResolvedValue({ status: "ok", data: chosen });
    render(<Organisation />);
    expect(await screen.findByText(none.words)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Remove" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Choose a folder…" }));
    await waitFor(() => expect(commands.setOrganisation).toHaveBeenCalledWith(true));
    expect(await screen.findByText("Our company")).toBeTruthy();
    expect(screen.getByText(chosen.words)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Change…" })).toBeTruthy();
  });

  it("removes the choice, so no project draws on it", async () => {
    vi.mocked(commands.organisation).mockResolvedValue({ status: "ok", data: chosen });
    vi.mocked(commands.setOrganisation).mockResolvedValue({ status: "ok", data: none });
    render(<Organisation />);
    fireEvent.click(await screen.findByRole("button", { name: "Remove" }));
    await waitFor(() => expect(commands.setOrganisation).toHaveBeenCalledWith(false));
    expect(await screen.findByText(none.words)).toBeTruthy();
    expect(screen.queryByText("Our company")).toBeNull();
  });

  it("says in the core's words why a folder could not be chosen, and keeps what was shown", async () => {
    vi.mocked(commands.organisation).mockResolvedValue({ status: "ok", data: chosen });
    vi.mocked(commands.setOrganisation).mockResolvedValue({
      status: "error",
      error: { problem: "app/no-such-folder", message: "That folder is not there any more.", nextStep: "Choose another folder." },
    });
    render(<Organisation />);
    fireEvent.click(await screen.findByRole("button", { name: "Change…" }));
    expect(await screen.findByText(/That folder is not there any more\./)).toBeTruthy();
    expect(screen.getByText("Our company")).toBeTruthy();
  });
});
