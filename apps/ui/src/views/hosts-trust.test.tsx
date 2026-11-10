import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: {
    listHosts: vi.fn(),
    addHost: vi.fn(),
    setHostTrust: vi.fn(),
    hostStates: vi.fn().mockResolvedValue({ status: "ok", data: [] }),
    tailnetStatus: vi.fn().mockResolvedValue({ status: "ok", data: { available: false, joined: false, state: "off", words: "" } }),
    joinTailnet: vi.fn(),
    leaveTailnet: vi.fn(),
    cacheSettings: vi.fn().mockResolvedValue({ status: "ok", data: { lifeDays: 60, replies: 0, words: "0 replies · 0.0 MB" } }),
  },
}));

import { commands, type HostView } from "../bindings";
import { Hosts } from "./Hosts";

const remote: HostView = {
  id: "studio-local-31434",
  baseUrl: "http://studio.local:31434",
  server: "Ollama 0.40.13",
  reachable: true,
  trustedForPrivate: false,
  hasApiKey: false,
  models: [],
};

describe("trusting a model host with Private projects", () => {
  it("shows the stored choice and changes it through the core", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    vi.mocked(commands.setHostTrust).mockResolvedValue({ status: "ok", data: [{ ...remote, trustedForPrivate: true }] });
    render(<Hosts />);
    const toggle = (await screen.findByRole("checkbox", { name: "Trust with Private projects" })) as HTMLInputElement;
    expect(toggle.checked).toBe(false);
    fireEvent.click(toggle);
    expect(commands.setHostTrust).toHaveBeenCalledWith("studio-local-31434", true);
    await vi.waitFor(() => expect(toggle.checked).toBe(true));
  });

  it("says why when the choice could not be kept", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    vi.mocked(commands.setHostTrust).mockResolvedValue({
      status: "error",
      error: { problem: "models/no-such-host", message: "There is no model host studio-local-31434.", nextStep: "Add it again." },
    });
    render(<Hosts />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Trust with Private projects" }));
    expect((await screen.findByRole("alert")).textContent).toContain("There is no model host studio-local-31434.");
  });
});
