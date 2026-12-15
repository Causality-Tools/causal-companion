import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: {
    readiness: vi.fn(() => Promise.resolve({ status: "ok", data: { ready: true, lines: [] } })),
    savedHosts: vi.fn(() => Promise.resolve({ status: "ok", data: [] })), listHosts: vi.fn(),
    addHost: vi.fn(),
    setHostTrust: vi.fn(),
    hostStates: vi.fn().mockResolvedValue({ status: "ok", data: [] }),
    tailnetStatus: vi.fn().mockResolvedValue({ status: "ok", data: { available: false, joined: false, state: "off", words: "" } }),
    joinTailnet: vi.fn(),
    leaveTailnet: vi.fn(),
    cacheSettings: vi.fn().mockResolvedValue({ status: "ok", data: { lifeDays: 60, replies: 0, words: "0 replies · 0.0 MB" } }),
  },
}));

import { commands, type HostView_Serialize as HostView } from "../bindings";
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
    expect(commands.setHostTrust).toHaveBeenCalledWith("studio-local-31434", true, false);
    await vi.waitFor(() => expect(toggle.checked).toBe(true));
    expect(screen.queryByRole("button", { name: /through this connection/ })).toBeNull();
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

// S132: a host reached over plain HTTP through the app's own Tailscale connection is trusted with Private
// projects only after the core's warning, once. The words are the core's; the window shows them with a Yes.
describe("trusting a host reached through the app's own Tailscale connection", () => {
  const spark: HostView = { ...remote, id: "spark-1-31434", baseUrl: "http://spark-1:31434" };
  const message =
    "spark-1:31434 is reached over plain HTTP through the app's own Tailscale connection. The library that makes that connection is a preview whose encryption has not been independently checked, so what a Private project sends to this host may not be protected on the way.";
  const nextStep =
    "Say yes only if you accept that for your Private projects. A host behind HTTPS, or one reached through the Tailscale app on this computer, is not asked about.";
  const yes = "Yes, trust it with Private projects through this connection";

  it("shows the core's warning when trust is ticked, and trusts only with the yes", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [spark] });
    vi.mocked(commands.setHostTrust).mockReset();
    vi.mocked(commands.setHostTrust).mockResolvedValueOnce({
      status: "error",
      error: { problem: "models/preview-connection-risk", message, nextStep },
    });
    render(<Hosts />);
    const toggle = (await screen.findByRole("checkbox", { name: "Trust with Private projects" })) as HTMLInputElement;
    expect(screen.queryByRole("button", { name: yes })).toBeNull();
    fireEvent.click(toggle);
    expect(commands.setHostTrust).toHaveBeenLastCalledWith("spark-1-31434", true, false);
    // The warning, on the host, in the core's words; nothing is trusted yet and it is not a failure.
    const ask = await screen.findByRole("group", { name: "Private projects through the app's own Tailscale connection to http://spark-1:31434" });
    expect(ask.textContent).toContain(`${message} ${nextStep}`);
    expect(ask.textContent).toContain("a preview whose encryption has not been independently checked");
    expect(toggle.checked).toBe(false);
    expect(screen.queryByRole("alert")).toBeNull();

    vi.mocked(commands.setHostTrust).mockResolvedValueOnce({ status: "ok", data: [{ ...spark, trustedForPrivate: true }] });
    fireEvent.click(screen.getByRole("button", { name: yes }));
    expect(commands.setHostTrust).toHaveBeenLastCalledWith("spark-1-31434", true, true);
    await vi.waitFor(() => expect(toggle.checked).toBe(true));
    expect(screen.queryByRole("button", { name: yes })).toBeNull();
  });

  it("says on a trusted host that Private projects wait for the yes, and takes it", async () => {
    const waits: HostView = { ...spark, trustedForPrivate: true, previewWarning: `${message} ${nextStep}` };
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [waits] });
    vi.mocked(commands.setHostTrust).mockReset();
    vi.mocked(commands.setHostTrust).mockResolvedValue({ status: "ok", data: [{ ...spark, trustedForPrivate: true }] });
    render(<Hosts />);
    const ask = await screen.findByRole("group", { name: /Private projects through the app's own Tailscale connection/ });
    expect(ask.textContent).toBe(`Private projects are not sent to it yet. ${message} ${nextStep}${yes}`);
    fireEvent.click(screen.getByRole("button", { name: yes }));
    expect(commands.setHostTrust).toHaveBeenCalledWith("spark-1-31434", true, true);
    await vi.waitFor(() => expect(screen.queryByRole("button", { name: yes })).toBeNull());
  });

  it("asks the core again, dropping the question, when trust is ticked again", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [spark] });
    vi.mocked(commands.setHostTrust).mockReset();
    vi.mocked(commands.setHostTrust).mockResolvedValueOnce({
      status: "error",
      error: { problem: "models/preview-connection-risk", message, nextStep },
    });
    render(<Hosts />);
    const toggle = (await screen.findByRole("checkbox", { name: "Trust with Private projects" })) as HTMLInputElement;
    fireEvent.click(toggle);
    await screen.findByRole("button", { name: yes });
    // Ticking again asks the core again, which answers as it then finds the host: here, reached directly.
    vi.mocked(commands.setHostTrust).mockResolvedValueOnce({ status: "ok", data: [{ ...spark, trustedForPrivate: true }] });
    fireEvent.click(toggle);
    expect(commands.setHostTrust).toHaveBeenLastCalledWith("spark-1-31434", true, false);
    await vi.waitFor(() => expect(toggle.checked).toBe(true));
    expect(screen.queryByRole("button", { name: yes })).toBeNull();
  });
});
