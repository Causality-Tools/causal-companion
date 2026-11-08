import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HostStateView_Serialize, HostView } from "../bindings";

vi.mock("../bindings", () => ({ commands: { hostStates: vi.fn(), stopAllOnHost: vi.fn(), listHosts: vi.fn(), addHost: vi.fn(), setHostTrust: vi.fn(), remeasureHost: vi.fn(), setHostKey: vi.fn(), setRolePin: vi.fn(), clearRolePin: vi.fn(), setModelEffort: vi.fn(), cacheSettings: vi.fn(), setCacheLife: vi.fn(), clearCache: vi.fn() } }));

import { commands } from "../bindings";
import { forgetLastRead, Hosts } from "./Hosts";

const remote: HostView = {
  id: "h1",
  baseUrl: "http://studio.local:31434",
  server: "Ollama 0.40.13",
  reachable: true,
  trustedForPrivate: false,
  hasApiKey: false,
  models: [{ name: "qwen3.8:27b", roles: ["planner", "checker"], abilities: ["structured output", "32k context"] }],
};

beforeEach(() => {
  forgetLastRead();
  vi.mocked(commands.cacheSettings).mockResolvedValue({ status: "ok", data: { lifeDays: 60, replies: 0, words: "0 replies · 0.0 MB" } });
  vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [] });
  vi.mocked(commands.hostStates).mockResolvedValue({ status: "ok", data: [] });
});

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
    expect(commands.addHost).toHaveBeenLastCalledWith("http://studio.local:31434", false, null);
    expect((await within(form).findByRole("alert")).textContent).toContain("is plain HTTP off a private network.");
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    fireEvent.click(within(form).getByRole("checkbox", { name: /Yes, use plain HTTP with this host/ }));
    fireEvent.submit(form);
    expect(commands.addHost).toHaveBeenLastCalledWith("http://studio.local:31434", true, null);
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

  it("sends a pasted API key with the address in a hidden field, and clears it once added", async () => {
    vi.mocked(commands.addHost).mockResolvedValue({ status: "ok", data: { ...remote, hasApiKey: true } });
    render(<Hosts />);
    const form = screen.getByRole("form", { name: "Add a model host" });
    const field = within(form).getByLabelText(/^API key/) as HTMLInputElement;
    expect(field.type).toBe("password");
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "http://spark-a798:8888/v1" } });
    fireEvent.change(field, { target: { value: "sk-window-1" } });
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [{ ...remote, hasApiKey: true }] });
    fireEvent.submit(form);
    expect(commands.addHost).toHaveBeenLastCalledWith("http://spark-a798:8888/v1", false, "sk-window-1");
    expect(await screen.findByText("API key set")).toBeTruthy();
    expect(field.value).toBe("");
    expect(document.body.textContent).not.toContain("sk-window-1");
  });

  it("says in place when a server needs an API key", async () => {
    vi.mocked(commands.addHost).mockResolvedValue({
      status: "error",
      error: {
        problem: "models/needs-api-key",
        message: "The model server at http://spark-a798:8888 needs an API key.",
        nextStep: "Paste the server's key in the host's API key field.",
      },
    });
    render(<Hosts />);
    const form = screen.getByRole("form", { name: "Add a model host" });
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "http://spark-a798:8888" } });
    fireEvent.submit(form);
    expect((await within(form).findByRole("alert")).textContent).toContain("needs an API key.");
    expect(within(form).queryByRole("checkbox")).toBeNull();
  });

  it("changes or removes a host's API key, showing only that one is set", async () => {
    const keyed = { ...remote, hasApiKey: true };
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [keyed] });
    vi.mocked(commands.setHostKey).mockResolvedValue({ status: "ok", data: [keyed] });
    render(<Hosts />);
    const host = (await screen.findByText("http://studio.local:31434")).closest("li") as HTMLElement;
    expect(within(host).getByText("API key set")).toBeTruthy();
    fireEvent.click(within(host).getByRole("button", { name: "Change API key" }));
    const keyForm = within(host).getByRole("form", { name: "API key for http://studio.local:31434" });
    const field = within(keyForm).getByLabelText("API key") as HTMLInputElement;
    expect(field.type).toBe("password");
    fireEvent.change(field, { target: { value: "sk-new-2" } });
    fireEvent.submit(keyForm);
    expect(commands.setHostKey).toHaveBeenLastCalledWith("h1", "sk-new-2");
    expect(await within(host).findByRole("button", { name: "Change API key" })).toBeTruthy();
    expect(document.body.textContent).not.toContain("sk-new-2");
    vi.mocked(commands.setHostKey).mockResolvedValue({ status: "ok", data: [remote] });
    fireEvent.click(within(host).getByRole("button", { name: "Remove API key" }));
    expect(commands.setHostKey).toHaveBeenLastCalledWith("h1", null);
    expect(await within(host).findByRole("button", { name: "Set API key" })).toBeTruthy();
    expect(within(host).queryByText("API key set")).toBeNull();
  });

  it("pins a role to a measured model and unpins it, showing where each role is pinned", async () => {
    const choices = (pinned: string[]) =>
      [
        ["planner", "planner and answerer"],
        ["extractor", "extractor"],
      ].map(([role, words]) => ({ role, words, pinned: pinned.includes(role) }));
    const spark: HostView = {
      ...remote,
      id: "spark",
      baseUrl: "http://spark-a798:8888",
      server: "SGLang",
      models: [{ name: "qwen3.8-flash-next", roles: ["planner and answerer"], abilities: ["chat"], pins: choices([]) }],
    };
    const pinnedSpark = { ...spark, models: [{ ...spark.models[0], pins: choices(["planner"]) }] };
    const group = "Roles pinned to qwen3.8-flash-next on http://spark-a798:8888";
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [spark, remote] });
    vi.mocked(commands.setRolePin).mockResolvedValue({ status: "ok", data: [pinnedSpark, remote] });
    vi.mocked(commands.clearRolePin).mockResolvedValue({ status: "ok", data: [spark, remote] });
    render(<Hosts />);
    const roles = await screen.findByRole("group", { name: group });
    expect(within(roles).getByRole("checkbox", { name: "planner and answerer" })).toHaveProperty("checked", false);
    fireEvent.click(within(roles).getByRole("checkbox", { name: "planner and answerer" }));
    expect(commands.setRolePin).toHaveBeenLastCalledWith("planner", "spark", "qwen3.8-flash-next");
    expect(await screen.findByText(/pinned: planner and answerer/)).toBeTruthy();
    fireEvent.click(within(screen.getByRole("group", { name: group })).getByRole("checkbox", { name: "planner and answerer" }));
    expect(commands.clearRolePin).toHaveBeenLastCalledWith("planner");
    await screen.findByRole("group", { name: group });
    expect(screen.queryByText(/pinned: planner and answerer/)).toBeNull();
  });

  it("offers no pins for a model that cannot be pinned", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    render(<Hosts />);
    await screen.findByText("qwen3.8:27b");
    expect(screen.queryByText("Pin roles")).toBeNull();
  });

  it("asks a model to think at another effort, showing the one it thinks at", async () => {
    const efforts = (chosen: string) =>
      [
        ["low", "low"],
        ["medium", "medium"],
        ["xhigh", "extra high"],
        ["model", "the model's own"],
      ].map(([effort, words]) => ({ effort, words, chosen: effort === chosen }));
    const spark: HostView = {
      ...remote,
      id: "spark",
      baseUrl: "http://spark-a798:8888",
      server: "SGLang",
      models: [{ name: "qwen3.8-flash-next", roles: [], abilities: ["chat"], efforts: efforts("medium") }],
    };
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [spark] });
    vi.mocked(commands.setModelEffort).mockResolvedValue({
      status: "ok",
      data: [{ ...spark, models: [{ ...spark.models[0], efforts: efforts("xhigh") }] }],
    });
    render(<Hosts />);
    const select = (await screen.findByLabelText(/Thinking effort/)) as HTMLSelectElement;
    expect(select.value).toBe("medium");
    fireEvent.change(select, { target: { value: "xhigh" } });
    expect(commands.setModelEffort).toHaveBeenLastCalledWith("spark", "qwen3.8-flash-next", "xhigh");
    await act(async () => undefined);
    expect((screen.getByLabelText(/Thinking effort/) as HTMLSelectElement).value).toBe("xhigh");
  });

  it("offers no thinking effort where the host takes none", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    render(<Hosts />);
    await screen.findByText("qwen3.8:27b");
    expect(screen.queryByLabelText(/Thinking effort/)).toBeNull();
  });

  it("says what each host is doing, and stops everything on one that can, after asking", async () => {
    const spark = { ...remote, id: "h2", baseUrl: "http://spark-1:8888", server: "SGLang 0.5.23", models: [] };
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote, spark] });
    vi.mocked(commands.hostStates).mockResolvedValue({
      status: "ok",
      data: [
        { id: "h1", answering: true, unread: false, words: "answering; holds qwen3.8:27b", canStopAll: false, stopAllWhyNot: "Ollama stops a request when the app stops waiting for it" },
        { id: "h2", answering: true, unread: false, words: "answering; 2 running", running: 2, canStopAll: true },
      ],
    });
    vi.mocked(commands.stopAllOnHost).mockResolvedValue({ status: "ok", data: "Asked the host to stop everything it runs: 2 requests were running just before." });
    render(<Hosts />);
    const first = (await screen.findByText("answering; holds qwen3.8:27b")).closest("li") as HTMLElement;
    expect(within(first).queryByText("Stop all")).toBeNull();
    expect(first.textContent).toContain("cannot stop all: Ollama stops a request");
    const second = screen.getByText("answering; 2 running").closest("li") as HTMLElement;
    fireEvent.click(within(second).getByText("Stop all"));
    expect(vi.mocked(commands.stopAllOnHost)).not.toHaveBeenCalled();
    await act(async () => {
      fireEvent.click(within(second).getByText("Yes, stop all"));
    });
    expect(vi.mocked(commands.stopAllOnHost)).toHaveBeenCalledWith("h2");
    expect(second.textContent).toContain("2 requests were running just before");
  });
});

describe("each host's state, read gently (S172)", () => {
  const spark = { ...remote, id: "h2", baseUrl: "http://spark-1:8888", server: "SGLang 0.5.23", models: [] };
  const busy: HostStateView_Serialize = { id: "h2", answering: true, unread: false, words: "answering; 2 running", running: 2, canStopAll: true };
  const unread: HostStateView_Serialize = { id: "h2", answering: false, unread: true, words: "not read just now (the connection dropped)", canStopAll: false };
  const ok = (s: HostStateView_Serialize) => ({ status: "ok" as const, data: [s] });
  const hide = (hidden: boolean) => {
    Object.defineProperty(document, "visibilityState", { value: hidden ? "hidden" : "visible", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
  };
  const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));

  beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [spark] });
    vi.mocked(commands.hostStates).mockReset().mockResolvedValue(ok(busy));
  });
  afterEach(() => {
    hide(false);
    vi.useRealTimers();
  });

  it("reads when seen and every 10 s, and nothing while covered or the window is hidden", async () => {
    const { rerender } = render(<Hosts seen />);
    await wait(0);
    expect(commands.hostStates).toHaveBeenCalledTimes(1);
    await wait(9_000);
    expect(commands.hostStates).toHaveBeenCalledTimes(1);
    await wait(1_000);
    expect(commands.hostStates).toHaveBeenCalledTimes(2);

    rerender(<Hosts seen={false} />);
    await wait(60_000);
    expect(commands.hostStates).toHaveBeenCalledTimes(2);
    rerender(<Hosts seen />);
    await wait(0);
    expect(commands.hostStates).toHaveBeenCalledTimes(3);

    await act(async () => hide(true));
    await wait(60_000);
    expect(commands.hostStates).toHaveBeenCalledTimes(3);
    await act(async () => hide(false));
    await wait(0);
    expect(commands.hostStates).toHaveBeenCalledTimes(4);
  });

  it("checks again only after the last check answers", async () => {
    vi.mocked(commands.hostStates).mockReturnValue(new Promise(() => undefined));
    render(<Hosts />);
    await wait(60_000);
    expect(commands.hostStates).toHaveBeenCalledTimes(1);
  });

  it("keeps a host's last state through two failed reads, so Stop all stays, and says what is wrong at the third", async () => {
    vi.mocked(commands.hostStates)
      .mockResolvedValueOnce(ok(busy))
      .mockResolvedValueOnce(ok(unread))
      .mockResolvedValueOnce(ok(unread))
      .mockResolvedValueOnce(ok(unread))
      .mockResolvedValue(ok(busy));
    render(<Hosts />);
    await wait(0);
    expect(screen.getByText("answering; 2 running")).toBeTruthy();
    for (const _ of [1, 2]) {
      await wait(10_000);
      expect(screen.getByText("answering; 2 running")).toBeTruthy();
      expect(screen.getByText("Stop all")).toBeTruthy();
    }
    await wait(10_000);
    expect(screen.getByText("not read just now (the connection dropped)")).toBeTruthy();
    expect(screen.queryByText(/cannot stop all/)).toBeNull();
    await wait(10_000);
    expect(screen.getByText("answering; 2 running")).toBeTruthy();
  });

  it("shows the last state read on reopening, until the first check answers", async () => {
    const first = render(<Hosts />);
    await wait(0);
    first.unmount();
    vi.mocked(commands.hostStates).mockReturnValue(new Promise(() => undefined));
    render(<Hosts />);
    await wait(0);
    expect(screen.getByText("answering; 2 running")).toBeTruthy();
    expect(screen.getByText("Stop all")).toBeTruthy();
  });
});
