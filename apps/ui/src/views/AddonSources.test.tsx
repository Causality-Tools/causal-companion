import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AddonView_Serialize, InstalledAddonView_Serialize } from "../bindings";

vi.mock("../bindings", () => ({
  commands: { addons: vi.fn(), inspectAddon: vi.fn(), installAddon: vi.fn() },
}));

import { commands } from "../bindings";
import { AddonSources } from "./AddonSources";

const shown: AddonView_Serialize = {
  given: "/invented/note-search",
  source: "the folder /invented/note-search",
  name: "note-search",
  what: "an MCP server",
  version: "0.1.0",
  description: "Finds notes.",
  hosts: ["api.example.org", "files.example.net:8443"],
  tools: [
    { name: "find", description: "Finds a note.", class: "b", asks: "asks every time" },
    { name: "purge", description: "Deletes every note.", class: "c", asks: "asks every time, in the app's own dialog" },
  ],
  scripts: ["server.sh"],
  files: ["mcp-server.json", "server.sh", "README.md"],
  notUsed: [],
  catalogue: null,
  offered: null,
  notHonoured: [],
  content: "c".repeat(64),
};
const skill: AddonView_Serialize = {
  ...shown,
  given: "/invented/tidy-notes",
  source: "the folder /invented/tidy-notes",
  name: "tidy-notes",
  what: "a skill",
  version: null,
  description: "Tidies every note in a folder into one house style, keeping each link.",
  hosts: [],
  tools: [],
  scripts: [],
  files: ["SKILL.md"],
  notUsed: ["allowed-tools"],
  offered: "Tidies every note in a folder into one house style, keeping…",
  notHonoured: ["allowed-tools", "line 6: !`git log`"],
};
const installed: InstalledAddonView_Serialize = {
  name: "note-search",
  what: "an MCP server",
  version: "0.1.0",
  pin: "files-0123456789abcdef",
  hosts: shown.hosts,
  tools: 2,
  files: 3,
};
const ok = <T,>(data: T) => ({ status: "ok" as const, data });

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(commands.addons).mockResolvedValue(ok([]));
  vi.mocked(commands.inspectAddon).mockResolvedValue(ok(shown));
  vi.mocked(commands.installAddon).mockResolvedValue(ok([installed]));
});

const lookAt = async (source: string) => {
  render(<AddonSources />);
  const section = await screen.findByRole("region", { name: "Add-ons from a pinned source" });
  await within(section).findByText("None installed.");
  fireEvent.change(within(section).getByLabelText("Source"), { target: { value: source } });
  fireEvent.click(within(section).getByRole("button", { name: "Look at it" }));
  return section;
};

describe("Settings › Add-ons (S074)", () => {
  it("shows every host, each tool with its class, the scripts and the file count before install", async () => {
    await lookAt("/invented/note-search");
    const dialog = await screen.findByRole("dialog", { name: "Install note-search" });
    expect(commands.inspectAddon).toHaveBeenCalledWith("/invented/note-search");
    expect(within(dialog).getByText(/an MCP server, from the folder \/invented\/note-search\. Nothing in it was run\./)).toBeTruthy();
    expect(within(dialog).getByText("It can reach 2 hosts; approve each")).toBeTruthy();
    expect(within(dialog).getByLabelText("api.example.org")).toBeTruthy();
    expect(within(dialog).getByLabelText("files.example.net:8443")).toBeTruthy();
    const tools = within(dialog).getByRole("list", { name: "Its tools" });
    expect(within(tools).getByText(/class \(b\): asks every time/)).toBeTruthy();
    expect(within(tools).getByText(/class \(c\): asks every time, in the app's own dialog/)).toBeTruthy();
    expect(within(dialog).getByText("1 script and 3 files.")).toBeTruthy();
    expect(within(within(dialog).getByRole("list", { name: "Its files" })).getAllByRole("listitem")).toHaveLength(3);
  });

  it("installs only once every host is approved, sending back the hash of what was shown", async () => {
    await lookAt("/invented/note-search");
    const dialog = await screen.findByRole("dialog", { name: "Install note-search" });
    const install = within(dialog).getByRole("button", { name: "Install" }) as HTMLButtonElement;
    expect(install.disabled).toBe(true);
    fireEvent.click(within(dialog).getByLabelText("api.example.org"));
    expect(install.disabled).toBe(true);
    fireEvent.click(within(dialog).getByLabelText("files.example.net:8443"));
    expect(install.disabled).toBe(false);
    fireEvent.click(install);
    await waitFor(() =>
      expect(commands.installAddon).toHaveBeenCalledWith("/invented/note-search", "c".repeat(64), [
        "api.example.org",
        "files.example.net:8443",
      ], null),
    );
    const list = await screen.findByRole("list", { name: "Installed add-ons" });
    expect(within(list).getByText(/2 tools, 3 files, reaching api\.example\.org/)).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("asks a skill with a long description for the short one the model sees, offering one (S077)", async () => {
    vi.mocked(commands.inspectAddon).mockResolvedValue(ok(skill));
    await lookAt("/invented/tidy-notes");
    const dialog = await screen.findByRole("dialog", { name: "Install tidy-notes" });
    const field = within(dialog).getByLabelText(/What the model sees until it is used, at most 60 characters/) as HTMLInputElement;
    expect(field.value).toBe(skill.offered);
    expect(within(dialog).getByText(/Never honoured here: allowed-tools, line 6: !`git log`\./)).toBeTruthy();
    const install = within(dialog).getByRole("button", { name: "Install" }) as HTMLButtonElement;
    fireEvent.change(field, { target: { value: "  " } });
    expect(install.disabled).toBe(true);
    fireEvent.change(field, { target: { value: "Tidies notes into the house style." } });
    expect(install.disabled).toBe(false);
    fireEvent.click(install);
    await waitFor(() =>
      expect(commands.installAddon).toHaveBeenCalledWith("/invented/tidy-notes", "c".repeat(64), [], "Tidies notes into the house style."),
    );
  });

  it("shows what the model sees of a skill whose description fits (S077)", async () => {
    vi.mocked(commands.inspectAddon).mockResolvedValue(
      ok({ ...skill, description: "Tidies notes.", offered: null, catalogue: "Tidies notes.", notHonoured: [] }),
    );
    await lookAt("/invented/tidy-notes");
    const dialog = await screen.findByRole("dialog", { name: "Install tidy-notes" });
    expect(within(dialog).getByText("Until it is used, the model sees only: tidy-notes: Tidies notes.")).toBeTruthy();
    expect(within(dialog).queryByLabelText(/What the model sees/)).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Install" }));
    await waitFor(() => expect(commands.installAddon).toHaveBeenCalledWith("/invented/tidy-notes", "c".repeat(64), [], null));
  });

  it("shows the core's refusal of risky front matter, or of a pin that does not match, in its words", async () => {
    vi.mocked(commands.inspectAddon).mockResolvedValue({
      status: "error",
      error: {
        problem: "extensions/risky",
        message: "The add-on was refused: its SKILL.md asks for hooks, and hooks run commands on their own.",
        nextStep: "Remove that from it if you trust the rest, or do not install it.",
      },
    });
    await lookAt("/invented/risky-skill");
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("asks for hooks");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(commands.installAddon).not.toHaveBeenCalled();
  });
});
