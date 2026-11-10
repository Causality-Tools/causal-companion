import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { HarnessSettingView_Serialize as Setting, HarnessSettingsView_Serialize as View } from "../bindings";

vi.mock("../bindings", () => ({
  commands: {
    harnessSettings: vi.fn(),
    setHarnessSetting: vi.fn(),
  },
}));

import { commands } from "../bindings";
import { HarnessSettings } from "./HarnessSettings";

const ON_OFF = [
  { value: "on", words: "On" },
  { value: "off", words: "Off" },
];
const SHADOW = [
  { value: "until_calibrated", words: "Shadow until calibrated, then acting" },
  { value: "shadow", words: "Shadow only" },
];
const choice = (key: string, label: string, value: string, words: string, choices: Setting["choices"]): Setting => ({
  key,
  label,
  note: `What ${key} holds.`,
  value,
  words,
  defaultWords: words,
  choices,
  own: false,
});
const number = (key: string, label: string, value: number, unit: string, min: number, max: number): Setting => ({
  key,
  label,
  note: `What ${key} holds.`,
  value: String(value),
  words: `${value} ${unit}`,
  defaultWords: `${value} ${unit}`,
  choices: [],
  min,
  max,
  unit,
  own: false,
});

/** Every gate of the Learning page's table, at its default, as the core hands them over. */
const DEFAULTS: Setting[] = [
  choice("promotion", "Promotion to my level", "automatic", "Automatic once measured", [
    { value: "automatic", words: "Automatic once measured" },
    { value: "ask_first", words: "Ask me first" },
    { value: "off", words: "Off" },
  ]),
  number("wins", "Wins a promotion needs", 3, "wins", 1, 50),
  number("projects", "Projects those wins are measured across", 2, "projects", 1, 20),
  choice("revert", "Revert a promoted win on the first unsupported claim", "on", "On", ON_OFF),
  choice("lessons", "Write lessons", "off", "Off until measured to help", [
    { value: "off", words: "Off until measured to help" },
    { value: "on", words: "On" },
  ]),
  choice("quarantine", "Quarantine lessons learned beside untrusted text", "on", "On", ON_OFF),
  number("stale_days", "Curator: a lesson is stale after", 30, "days", 1, 3649),
  number("archive_days", "Curator: a lesson is archived after", 60, "days", 2, 3650),
  number("improve_budget", "The improve pass's budget", 4, "times the run's budget", 1, 10),
  choice("chunk_gate", "System One: the gate on each passage at mapping", "until_calibrated", SHADOW[0].words, SHADOW),
  choice("routing", "System One: routing a question by its kind", "until_calibrated", SHADOW[0].words, SHADOW),
  choice("triage", "System One: triage of what tools return", "until_calibrated", SHADOW[0].words, SHADOW),
];
const NOTE = "Every gate on what the harness learns and shares is yours to set.";
const view = (settings: Setting[], changes: string[] = []): View => ({ settings, note: NOTE, changes });
const withSetting = (key: string, change: Partial<Setting>) => DEFAULTS.map((s) => (s.key === key ? { ...s, ...change } : s));
const RISK =
  "With quarantine off, a lesson learned while a document, a web page or a tool's output was in view steers the next run without your review: an instruction planted in that text can become a habit.";

beforeEach(() => {
  vi.mocked(commands.harnessSettings).mockReset();
  vi.mocked(commands.setHarnessSetting).mockReset();
  vi.mocked(commands.harnessSettings).mockResolvedValue({ status: "ok", data: view(DEFAULTS) });
});

describe("Settings › Harness (S105)", () => {
  it("shows every gate of the Learning page with its default", async () => {
    render(<HarnessSettings />);
    const section = await screen.findByRole("region", { name: "Harness" });
    expect(commands.harnessSettings).toHaveBeenCalledWith(null);
    expect(await within(section).findByText(NOTE)).toBeTruthy();
    const gates = within(within(section).getByRole("list", { name: "The harness's settings" })).getAllByRole("listitem");
    expect(gates).toHaveLength(12);
    const shown = (label: string) => (within(section).getByLabelText(label) as HTMLInputElement | HTMLSelectElement).value;
    expect(shown("Promotion to my level")).toBe("automatic");
    expect(shown("Wins a promotion needs")).toBe("3");
    expect(shown("Projects those wins are measured across")).toBe("2");
    expect(shown("Revert a promoted win on the first unsupported claim")).toBe("on");
    expect(shown("Write lessons")).toBe("off");
    expect(shown("Quarantine lessons learned beside untrusted text")).toBe("on");
    expect(shown("Curator: a lesson is stale after")).toBe("30");
    expect(shown("Curator: a lesson is archived after")).toBe("60");
    expect(shown("The improve pass's budget")).toBe("4");
    expect(shown("System One: the gate on each passage at mapping")).toBe("until_calibrated");
    expect(shown("System One: routing a question by its kind")).toBe("until_calibrated");
    expect(shown("System One: triage of what tools return")).toBe("until_calibrated");
    // Each says its default in words, and the other choices are offered.
    expect(within(gates[0]).getByText(/Default: Automatic once measured\./)).toBeTruthy();
    expect(within(gates[0]).getAllByRole("option").map((o) => o.textContent)).toEqual(["Automatic once measured", "Ask me first", "Off"]);
    expect(within(gates[8]).getByText(/Default: 4 times the run's budget\./)).toBeTruthy();
    // Nothing is a project's own here, and nothing risks anything at the defaults.
    expect(within(section).queryByRole("button", { name: "Follow my settings" })).toBeNull();
    expect(within(section).queryByRole("alert")).toBeNull();
    expect(within(section).queryByRole("list", { name: "Newest changes" })).toBeNull();
  });

  it("sends a choice to the core, shows what it hands back, and says what turning quarantine off risks", async () => {
    vi.mocked(commands.setHarnessSetting).mockResolvedValueOnce({
      status: "ok",
      data: view(withSetting("quarantine", { value: "off", words: "Off", risk: RISK }), [
        '2026-11-10 You set "Quarantine lessons learned beside untrusted text" to Off.',
      ]),
    });
    render(<HarnessSettings />);
    const quarantine = await screen.findByLabelText("Quarantine lessons learned beside untrusted text");
    fireEvent.change(quarantine, { target: { value: "off" } });
    await waitFor(() => expect(commands.setHarnessSetting).toHaveBeenCalledWith(null, "quarantine", "off"));
    expect((await screen.findByRole("alert")).textContent).toBe(RISK);
    expect((screen.getByLabelText("Quarantine lessons learned beside untrusted text") as HTMLSelectElement).value).toBe("off");
    const changes = screen.getByRole("list", { name: "Newest changes" });
    expect(within(changes).getByText('2026-11-10 You set "Quarantine lessons learned beside untrusted text" to Off.')).toBeTruthy();
  });

  it("sends a number only on Set, and shows the core's refusal with nothing changed", async () => {
    render(<HarnessSettings />);
    const wins = (await screen.findByLabelText("Wins a promotion needs")) as HTMLInputElement;
    const gate = wins.closest("li") as HTMLElement;
    const set = within(gate).getByRole("button", { name: "Set" }) as HTMLButtonElement;
    expect(set.disabled).toBe(true);
    fireEvent.change(wins, { target: { value: "1" } });
    expect(commands.setHarnessSetting).not.toHaveBeenCalled();
    vi.mocked(commands.setHarnessSetting).mockResolvedValueOnce({
      status: "error",
      error: {
        problem: "learning/setting-refused",
        message: "Wins cannot be measured across more projects than there are wins: 1 win across 2 projects could never be met, so nothing would be shared. Turn promotion off for that.",
        nextStep: "Nothing was changed.",
      },
    });
    fireEvent.click(set);
    await waitFor(() => expect(commands.setHarnessSetting).toHaveBeenCalledWith(null, "wins", "1"));
    expect(await screen.findByText(/1 win across 2 projects could never be met/)).toBeTruthy();
    vi.mocked(commands.setHarnessSetting).mockResolvedValueOnce({
      status: "ok",
      data: view(withSetting("wins", { value: "5", words: "5 wins" })),
    });
    fireEvent.change(wins, { target: { value: "5" } });
    fireEvent.click(set);
    await waitFor(() => expect(commands.setHarnessSetting).toHaveBeenLastCalledWith(null, "wins", "5"));
    await waitFor(() => expect((screen.getByLabelText("Wins a promotion needs") as HTMLInputElement).value).toBe("5"));
    expect(screen.queryByText(/could never be met/)).toBeNull();
    expect(within(gate).getByText(/Default: 3 wins\./)).toBeTruthy();
  });
});

describe("a project's own harness settings (S105)", () => {
  const TIGHTER: Setting[] = DEFAULTS.map((s) => ({ ...s, inherited: s.words }));
  const forProject = (key: string, change: Partial<Setting>) => TIGHTER.map((s) => (s.key === key ? { ...s, ...change } : s));

  it("offers only what the core says tightens, holds the project's own value and clears it", async () => {
    vi.mocked(commands.harnessSettings).mockResolvedValue({
      status: "ok",
      data: view(
        forProject("promotion", {
          choices: [
            { value: "ask_first", words: "Ask me first" },
            { value: "off", words: "Off" },
          ],
          value: "ask_first",
          words: "Ask me first",
          inherited: "Ask me first",
        }),
      ),
    });
    render(<HarnessSettings project="p1" />);
    const section = await screen.findByRole("region", { name: "Harness, for this project" });
    expect(commands.harnessSettings).toHaveBeenCalledWith("p1");
    const promotion = (await within(section).findByLabelText("Promotion to my level")) as HTMLSelectElement;
    expect(within(promotion).getAllByRole("option").map((o) => o.textContent)).toEqual(["Ask me first", "Off"]);
    expect(within(promotion.closest("li") as HTMLElement).getByText(/In your Settings: Ask me first\./)).toBeTruthy();
    expect(within(section).queryByRole("button", { name: "Follow my settings" })).toBeNull();

    vi.mocked(commands.setHarnessSetting).mockResolvedValueOnce({
      status: "ok",
      data: view(forProject("improve_budget", { value: "2", words: "2 times the run's budget", own: true, max: 4 })),
    });
    const budget = within(section).getByLabelText("The improve pass's budget") as HTMLInputElement;
    fireEvent.change(budget, { target: { value: "2" } });
    fireEvent.click(within(budget.closest("li") as HTMLElement).getByRole("button", { name: "Set" }));
    await waitFor(() => expect(commands.setHarnessSetting).toHaveBeenCalledWith("p1", "improve_budget", "2"));
    const follow = await within(section).findByRole("button", { name: "Follow my settings" });
    expect(within(follow.closest("li") as HTMLElement).getByText(/In your Settings: 4 times the run's budget\./)).toBeTruthy();

    vi.mocked(commands.setHarnessSetting).mockResolvedValueOnce({ status: "ok", data: view(TIGHTER) });
    fireEvent.click(follow);
    await waitFor(() => expect(commands.setHarnessSetting).toHaveBeenLastCalledWith("p1", "improve_budget", null));
    await waitFor(() => expect(within(section).queryByRole("button", { name: "Follow my settings" })).toBeNull());
  });

  it("shows a loosening refused in the core's words", async () => {
    vi.mocked(commands.harnessSettings).mockResolvedValue({ status: "ok", data: view(TIGHTER) });
    vi.mocked(commands.setHarnessSetting).mockResolvedValueOnce({
      status: "error",
      error: {
        problem: "learning/setting-refused",
        message:
          "A project can only tighten a setting. Wins a promotion needs is 3 wins in Settings, for all your projects, and 2 wins would loosen it here.",
        nextStep: "Nothing was changed.",
      },
    });
    render(<HarnessSettings project="p1" />);
    const wins = (await screen.findByLabelText("Wins a promotion needs")) as HTMLInputElement;
    fireEvent.change(wins, { target: { value: "2" } });
    fireEvent.click(within(wins.closest("li") as HTMLElement).getByRole("button", { name: "Set" }));
    expect(await screen.findByText(/A project can only tighten a setting\./)).toBeTruthy();
    expect(screen.getByText("Nothing was changed.")).toBeTruthy();
  });
});
