import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { HostView } from "../bindings";

vi.mock("../bindings", () => ({ commands: { listHosts: vi.fn(), addHost: vi.fn(), setHostTrust: vi.fn(), remeasureHost: vi.fn() } }));

import { commands } from "../bindings";
import { Hosts } from "./Hosts";

const remote: HostView = {
  id: "h1",
  baseUrl: "http://studio.local:31434",
  server: "Ollama 0.40.13",
  reachable: true,
  trustedForPrivate: false,
  models: [{ name: "qwen3.8:27b", roles: ["planner", "checker"], abilities: ["structured output", "32k context"] }],
};

beforeEach(() => vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [] }));

describe("the model hosts", () => {
  it("says there are none yet", async () => {
    render(<Hosts />);
    expect(await screen.findByText("No model hosts yet")).toBeTruthy();
  });

  it("lists each host with its models, their roles and measured abilities", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    render(<Hosts />);
    const host = (await screen.findByText("http://studio.local:31434")).closest("li") as HTMLElement;
    expect(within(host).getByText("Answering")).toBeTruthy();
    expect(within(host).getByText("qwen3.8:27b")).toBeTruthy();
    expect(host.textContent).toContain("planner, checker");
    expect(host.textContent).toContain("structured output, 32k context");
  });

  it("says what serves at each host, Ollama or an OpenAI-compatible server", async () => {
    const spark = { ...remote, id: "h2", baseUrl: "http://spark-1:30000", server: "SGLang 0.5.14", models: [] };
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote, spark] });
    render(<Hosts />);
    const first = (await screen.findByText("http://studio.local:31434")).closest("li") as HTMLElement;
    expect(within(first).getByText("Ollama 0.40.13")).toBeTruthy();
    const second = screen.getByText("http://spark-1:30000").closest("li") as HTMLElement;
    expect(within(second).getByText("SGLang 0.5.14")).toBeTruthy();
  });

  it("asks the person's yes for plain HTTP when the core refuses it, then adds the host", async () => {
    vi.mocked(commands.addHost)
      .mockResolvedValueOnce({
        status: "error",
        error: {
          problem: "models/plain-http-risk",
          message: "http://studio.local:31434 is plain HTTP off a private network.",
          nextStep: "Say yes to plain HTTP for this host, or use HTTPS.",
        },
      })
      .mockResolvedValueOnce({ status: "ok", data: remote });
    render(<Hosts />);
    const form = screen.getByRole("form", { name: "Add a model host" });
    expect(within(form).queryByRole("checkbox")).toBeNull();
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "http://studio.local:31434" } });
    fireEvent.submit(form);
    expect(commands.addHost).toHaveBeenLastCalledWith("http://studio.local:31434", false);
    expect((await within(form).findByRole("alert")).textContent).toContain("is plain HTTP off a private network.");
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    fireEvent.click(within(form).getByRole("checkbox", { name: /Yes, use plain HTTP with this host/ }));
    fireEvent.submit(form);
    expect(commands.addHost).toHaveBeenLastCalledWith("http://studio.local:31434", true);
    expect(await screen.findByText("qwen3.8:27b")).toBeTruthy();
    expect(within(form).queryByRole("alert")).toBeNull();
  });

  it("shows any other refusal in place without asking about plain HTTP", async () => {
    vi.mocked(commands.addHost).mockResolvedValue({
      status: "error",
      error: { problem: "models/host-unreachable", message: "Nothing answered at http://nowhere:11434.", nextStep: "Check the address." },
    });
    render(<Hosts />);
    const form = screen.getByRole("form", { name: "Add a model host" });
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "http://nowhere:11434" } });
    fireEvent.submit(form);
    expect((await within(form).findByRole("alert")).textContent).toContain("Nothing answered at http://nowhere:11434.");
    expect(within(form).queryByRole("checkbox")).toBeNull();
  });

  it("measures a host again when a model's measurement failed, then shows what it measured", async () => {
    const unmeasured: HostView = {
      ...remote,
      models: [{ name: "qwen3.8:27b", roles: [], abilities: ["chat", "not measured: the host took too long to answer; measure it again"], needsMeasuring: true }],
    };
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [unmeasured] });
    let settle: (r: { status: "ok"; data: HostView }) => void = () => undefined;
    vi.mocked(commands.remeasureHost).mockReturnValue(new Promise((r) => (settle = r)));
    render(<Hosts />);
    const again = await screen.findByRole("button", { name: "Measure again" });
    fireEvent.click(again);
    expect(commands.remeasureHost).toHaveBeenCalledWith("h1");
    expect(screen.getByRole("button", { name: "Measuring…" })).toHaveProperty("disabled", true);
    await act(async () => settle({ status: "ok", data: remote }));
    const host = screen.getByText("http://studio.local:31434").closest("li") as HTMLElement;
    expect(host.textContent).toContain("planner, checker");
    expect(host.textContent).toContain("structured output, 32k context");
    expect(within(host).queryByRole("button", { name: /Measure again|Measuring/ })).toBeNull();
  });

  it("shows a failed measurement in place, under its host", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({
      status: "ok",
      data: [{ ...remote, models: [{ name: "qwen3.8:27b", roles: [], abilities: ["not measured: no answer; measure it again"], needsMeasuring: true }] }],
    });
    vi.mocked(commands.remeasureHost).mockResolvedValue({
      status: "error",
      error: { problem: "models/timed-out", message: "studio.local took longer than 300 seconds to answer.", nextStep: "Try again when it is less busy." },
    });
    render(<Hosts />);
    fireEvent.click(await screen.findByRole("button", { name: "Measure again" }));
    const host = screen.getByText("http://studio.local:31434").closest("li") as HTMLElement;
    expect((await within(host).findByRole("alert")).textContent).toContain("took longer than 300 seconds to answer.");
    expect(within(host).getByRole("button", { name: "Measure again" })).toBeTruthy();
  });

  it("offers no Measure again for a host whose models are all measured", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    render(<Hosts />);
    await screen.findByText("qwen3.8:27b");
    expect(screen.queryByRole("button", { name: "Measure again" })).toBeNull();
  });
});
