import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProfileView_Serialize as ProfileView } from "../bindings";

vi.mock("../bindings", () => ({
  commands: {
    profile: vi.fn(),
    setPreference: vi.fn(),
    forgetPreference: vi.fn(),
    keepLearning: vi.fn(),
  },
}));

import { commands } from "../bindings";
import { AboutYou } from "./AboutYou";

const NOTE =
  "How you like work done, remembered from what you say in a chat: never from what your documents say, and nothing from a Private project. Each thing remembered is shown in the thread with Undo, and steers answers from your next question on.";
const PAUSED = "Paused: nothing new is remembered from what you say. What is listed here still steers answers, and is yours to change or remove.";
const held: ProfileView = {
  learning: true,
  fields: [
    {
      key: "length",
      label: "Length",
      value: "length_short",
      options: [
        { key: "length_short", label: "Short" },
        { key: "length_detailed", label: "Detailed" },
      ],
    },
    {
      key: "tone",
      label: "Tone",
      options: [
        { key: "tone_plain", label: "Plain, everyday words" },
        { key: "tone_formal", label: "Formal" },
      ],
    },
  ],
  notes: [{ id: 3, text: "Always name the page a figure is on." }],
  note: NOTE,
  room: "1 of 20 preferences kept in your own words.",
};

beforeEach(() => {
  for (const c of [commands.profile, commands.setPreference, commands.forgetPreference, commands.keepLearning]) vi.mocked(c).mockReset();
  vi.mocked(commands.profile).mockResolvedValue({ status: "ok", data: held });
});

describe("Memory: About you (S104)", () => {
  it("shows the profile as the core hands it: each typed preference with its value, and the person's own sentences", async () => {
    render(<AboutYou />);
    const section = await screen.findByRole("region", { name: "About you" });
    expect(await within(section).findByText(NOTE)).toBeTruthy();
    expect((within(section).getByLabelText("Keep learning") as HTMLInputElement).checked).toBe(true);
    expect((within(section).getByLabelText("Length") as HTMLSelectElement).value).toBe("length_short");
    // A field with no preference shows so, with the values it may hold.
    const tone = within(section).getByLabelText("Tone") as HTMLSelectElement;
    expect(tone.value).toBe("");
    expect(Array.from(tone.options).map((o) => o.textContent)).toEqual(["No preference", "Plain, everyday words", "Formal"]);
    expect(within(section).getByText("1 of 20 preferences kept in your own words.")).toBeTruthy();
    const own = within(section).getByRole("list", { name: "In your own words" });
    expect(within(own).getByText("Always name the page a figure is on.")).toBeTruthy();
  });

  it("pauses learning through the core, which keeps the switch, and shows what it hands back", async () => {
    vi.mocked(commands.keepLearning).mockResolvedValue({ status: "ok", data: { ...held, learning: false, note: PAUSED } });
    render(<AboutYou />);
    fireEvent.click(await screen.findByLabelText("Keep learning"));
    await waitFor(() => expect(commands.keepLearning).toHaveBeenCalledWith(false));
    expect(await screen.findByText(PAUSED)).toBeTruthy();
    expect((screen.getByLabelText("Keep learning") as HTMLInputElement).checked).toBe(false);
    // What is held is still listed, and still the person's to change.
    expect(screen.getByText("Always name the page a figure is on.")).toBeTruthy();
    expect((screen.getByLabelText("Length") as HTMLSelectElement).disabled).toBe(false);
  });

  it("sets and clears a typed preference and removes a sentence, each through the core", async () => {
    vi.mocked(commands.setPreference)
      .mockResolvedValueOnce({ status: "ok", data: { ...held, fields: [held.fields[0], { ...held.fields[1], value: "tone_formal" }] } })
      .mockResolvedValueOnce({ status: "ok", data: { ...held, fields: [{ ...held.fields[0], value: undefined }, held.fields[1]] } });
    vi.mocked(commands.forgetPreference).mockResolvedValue({
      status: "ok",
      data: { ...held, notes: [], room: "0 of 20 preferences kept in your own words." },
    });
    render(<AboutYou />);
    fireEvent.change(await screen.findByLabelText("Tone"), { target: { value: "tone_formal" } });
    await waitFor(() => expect(commands.setPreference).toHaveBeenCalledWith("tone", "tone_formal"));
    await waitFor(() => expect((screen.getByLabelText("Tone") as HTMLSelectElement).value).toBe("tone_formal"));
    fireEvent.change(screen.getByLabelText("Length"), { target: { value: "" } });
    await waitFor(() => expect(commands.setPreference).toHaveBeenLastCalledWith("length", null));
    await waitFor(() => expect((screen.getByLabelText("Length") as HTMLSelectElement).value).toBe(""));
    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(commands.forgetPreference).toHaveBeenCalledWith(3));
    expect(await screen.findByText("0 of 20 preferences kept in your own words.")).toBeTruthy();
    expect(screen.queryByRole("list", { name: "In your own words" })).toBeNull();
  });

  it("says why a change was refused and leaves the profile as it was", async () => {
    vi.mocked(commands.keepLearning).mockResolvedValue({
      status: "error",
      error: { problem: "store/busy", message: "Your settings could not be written just now.", nextStep: "Try again." },
    });
    render(<AboutYou />);
    fireEvent.click(await screen.findByLabelText("Keep learning"));
    expect(await screen.findByText(/Your settings could not be written just now\./)).toBeTruthy();
    expect((screen.getByLabelText("Keep learning") as HTMLInputElement).checked).toBe(true);
  });
});
