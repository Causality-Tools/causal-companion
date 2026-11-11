import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../bindings";
import { ModuleSuggestion } from "./ModuleSuggestion";

vi.mock("../bindings", () => ({
  commands: {
    suggestModules: vi.fn(),
    acceptModules: vi.fn(),
    declineModules: vi.fn(),
  },
}));

const jots = { name: "jots", title: "Invented jots", about: "For a folder of jotted notes." };
const tallies = { name: "tallies", title: "Invented tallies", about: "For counts kept by hand." };
const nothing = { kind: "nothing", words: "", modules: [] };
const view = (m: typeof jots, on: boolean, primary: boolean) => ({ ...m, kinds: [], on, primary });

describe("the suggestion card (S118)", () => {
  beforeEach(() => vi.clearAllMocks());

  it("offers the packs that fit, all ticked, and accepts those still ticked", async () => {
    vi.mocked(commands.suggestModules).mockResolvedValue({
      status: "ok",
      data: { kind: "offer", words: "These packs fit the files you added.", modules: [jots, tallies] },
    });
    vi.mocked(commands.acceptModules).mockResolvedValue({ status: "ok", data: [view(jots, true, true)] });
    render(<ModuleSuggestion project="p1" />);
    const card = await screen.findByRole("region", { name: "Suggested packs" });
    expect(commands.suggestModules).toHaveBeenCalledWith("p1");
    expect(card.textContent).toContain("These packs fit the files you added.");
    const second = screen.getByRole("checkbox", { name: "Invented tallies" }) as HTMLInputElement;
    expect(second.checked).toBe(true);
    fireEvent.click(second);
    fireEvent.click(screen.getByRole("button", { name: "Use these" }));
    await waitFor(() => expect(commands.acceptModules).toHaveBeenCalledWith("p1", ["jots"]));
    expect((await screen.findByRole("status")).textContent).toBe(
      "Invented jots is the Main pack. The next map reads every document again with it.",
    );
    expect(screen.queryByRole("region", { name: "Suggested packs" })).toBeNull();
  });

  it("offers a better fit once, as Also used, and No thanks declines it", async () => {
    vi.mocked(commands.suggestModules).mockResolvedValue({
      status: "ok",
      data: { kind: "adds", words: "Invented tallies fits these files better. Add it as Also used? You are asked once.", modules: [tallies] },
    });
    vi.mocked(commands.declineModules).mockResolvedValue({ status: "ok", data: nothing });
    render(<ModuleSuggestion project="p1" />);
    expect(await screen.findByText(/You are asked once/)).toBeTruthy();
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.getByRole("button", { name: "Add it" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "No thanks" }));
    await waitFor(() => expect(commands.declineModules).toHaveBeenCalledWith("p1"));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Suggested packs" })).toBeNull());
    expect(commands.acceptModules).not.toHaveBeenCalled();
  });

  it("says when no suggestion can be made, and asks again when files arrive", async () => {
    vi.mocked(commands.suggestModules).mockResolvedValue({
      status: "ok",
      data: { kind: "cannot", words: "Choose a pack yourself: the suggestion needs the System One decision model.", modules: [] },
    });
    vi.mocked(commands.declineModules).mockResolvedValue({ status: "ok", data: nothing });
    const { rerender } = render(<ModuleSuggestion project="p1" refresh={0} />);
    expect(await screen.findByText(/^Choose a pack yourself/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "OK" }));
    await waitFor(() => expect(screen.queryByText(/^Choose a pack yourself/)).toBeNull());
    vi.mocked(commands.suggestModules).mockResolvedValue({ status: "ok", data: nothing });
    rerender(<ModuleSuggestion project="p1" refresh={1} />);
    await waitFor(() => expect(commands.suggestModules).toHaveBeenCalledTimes(2));
  });
});
