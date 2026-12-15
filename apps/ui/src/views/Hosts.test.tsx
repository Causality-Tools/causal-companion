import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HostStateView_Serialize, HostView_Serialize as HostView, JobFrame, NewHostView } from "../bindings";

vi.mock("../bindings", () => ({
  Channel: class {
    onmessage: ((f: unknown) => void) | null = null;
  },
  commands: {
    readiness: vi.fn(() => Promise.resolve({ status: "ok", data: { ready: true, lines: [] } })), tailnetStatus: vi.fn(), joinTailnet: vi.fn(), leaveTailnet: vi.fn(), hostStates: vi.fn(), stopAllOnHost: vi.fn(), savedHosts: vi.fn(() => Promise.resolve({ status: "ok", data: [] })), listHosts: vi.fn(), addHost: vi.fn(), removeHost: vi.fn(), pickKeyFile: vi.fn(), checkModels: vi.fn(), setHostTrust: vi.fn(), remeasureHost: vi.fn(), setHostKey: vi.fn(), setRolePin: vi.fn(), clearRolePin: vi.fn(), setModelEffort: vi.fn(), cacheSettings: vi.fn(), setCacheLife: vi.fn(), clearCache: vi.fn(), pullOffer: vi.fn(), pullModel: vi.fn(), cancelJob: vi.fn() },
}));

import { commands } from "../bindings";
import { forgetAdding } from "./AddHost";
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

/** The host the form gives the core, as it last did. */
const given = (host: Partial<NewHostView>): NewHostView => ({ url: "", acceptPlainHttp: false, apiKey: null, keyFile: null, trust: false, ...host });

/** The form that adds the first host, once the hosts are known. */
const addForm = () => screen.findByRole("form", { name: "Add a model host" });

beforeEach(() => {
  forgetLastRead();
  forgetAdding();
  vi.mocked(commands.cacheSettings).mockResolvedValue({ status: "ok", data: { lifeDays: 60, replies: 0, words: "0 replies · 0.0 MB" } });
  vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [] });
  vi.mocked(commands.hostStates).mockResolvedValue({ status: "ok", data: [] });
  vi.mocked(commands.tailnetStatus).mockResolvedValue({ status: "ok", data: { available: false, joined: false, state: "off", words: "" } });
});

describe("the model hosts", () => {
  it("starts with the form to add one, saying what a host is", async () => {
    render(<Hosts />);
    expect((await addForm()).textContent).toContain("A host is a machine that serves models");
    expect(screen.queryByRole("heading", { name: "Model hosts" })).toBeNull();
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
      .mockResolvedValueOnce({ status: "ok", data: { host: remote } });
    render(<Hosts />);
    const form = await addForm();
    expect(within(form).queryByRole("checkbox", { name: /plain HTTP/ })).toBeNull();
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "http://studio.local:31434" } });
    fireEvent.submit(form);
    expect(commands.addHost).toHaveBeenLastCalledWith(given({ url: "http://studio.local:31434" }), expect.anything());
    expect((await screen.findByRole("alert")).textContent).toContain("is plain HTTP off a private network.");
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    const again = await addForm();
    fireEvent.click(within(again).getByRole("checkbox", { name: /Yes, use plain HTTP with this host/ }));
    fireEvent.submit(again);
    expect(commands.addHost).toHaveBeenLastCalledWith(given({ url: "http://studio.local:31434", acceptPlainHttp: true }), expect.anything());
    expect(await screen.findByText("qwen3.8:27b")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("takes a host's tailnet name and port as typed, with no scheme, and shows a name not found in place", async () => {
    vi.mocked(commands.addHost)
      .mockResolvedValueOnce({
        status: "error",
        error: {
          problem: "models/host-not-found",
          message: "No computer called spark-1 was found.",
          nextStep: "Start Tailscale on this computer, or check the name.",
        },
      })
      .mockResolvedValueOnce({ status: "ok", data: { host: { ...remote, id: "spark-1-31434", baseUrl: "http://spark-1:31434" } } });
    render(<Hosts />);
    const form = await addForm();
    const address = within(form).getByLabelText("Address") as HTMLInputElement;
    // A name or address with no scheme is not a web address to the browser, but is to the core.
    for (const bare of ["4090-box:31434", "100.64.0.7:31434"]) {
      fireEvent.change(address, { target: { value: bare } });
      expect(address.checkValidity(), bare).toBe(true);
    }
    fireEvent.change(address, { target: { value: "spark-1:31434" } });
    await act(async () => fireEvent.submit(form));
    expect(commands.addHost).toHaveBeenLastCalledWith(given({ url: "spark-1:31434" }), expect.anything());
    const again = await addForm();
    const alert = within(again).getByRole("alert");
    expect(alert.textContent).toContain("No computer called spark-1 was found.");
    expect(alert.textContent).toContain("Start Tailscale on this computer, or check the name.");
    expect(within(form).queryByRole("checkbox", { name: /plain HTTP/ })).toBeNull();
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [{ ...remote, id: "spark-1-31434", baseUrl: "http://spark-1:31434" }] });
    expect((within(again).getByLabelText("Address") as HTMLInputElement).value, "what was typed is still there").toBe("spark-1:31434");
    fireEvent.submit(again);
    expect(await screen.findByText("http://spark-1:31434")).toBeTruthy();
  });

  it("shows any other refusal in place without asking about plain HTTP", async () => {
    vi.mocked(commands.addHost).mockResolvedValue({
      status: "error",
      error: { problem: "models/host-unreachable", message: "Nothing answered at http://nowhere:11434.", nextStep: "Check the address." },
    });
    render(<Hosts />);
    const form = await addForm();
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "http://nowhere:11434" } });
    fireEvent.submit(form);
    expect((await screen.findByRole("alert")).textContent).toContain("Nothing answered at http://nowhere:11434.");
    expect(screen.queryByRole("checkbox", { name: /plain HTTP/ })).toBeNull();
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
    expect(commands.remeasureHost).toHaveBeenCalledWith("h1", expect.anything());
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
    vi.mocked(commands.addHost).mockResolvedValue({ status: "ok", data: { host: { ...remote, hasApiKey: true } } });
    render(<Hosts />);
    const form = await addForm();
    const field = within(form).getByLabelText(/^API key/) as HTMLInputElement;
    expect(field.type).toBe("password");
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "http://spark-2:8888/v1" } });
    fireEvent.change(field, { target: { value: "sk-window-1" } });
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [{ ...remote, hasApiKey: true }] });
    fireEvent.submit(form);
    expect(commands.addHost).toHaveBeenLastCalledWith(given({ url: "http://spark-2:8888/v1", apiKey: "sk-window-1" }), expect.anything());
    expect(await screen.findByText("API key set")).toBeTruthy();
    expect(document.body.textContent).not.toContain("sk-window-1");
  });

  it("says in place when a server needs an API key", async () => {
    vi.mocked(commands.addHost).mockResolvedValue({
      status: "error",
      error: {
        problem: "models/needs-api-key",
        message: "The model server at http://spark-2:8888 needs an API key.",
        nextStep: "Paste the server's key in the host's API key field.",
      },
    });
    render(<Hosts />);
    const form = await addForm();
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "http://spark-2:8888" } });
    fireEvent.submit(form);
    expect((await screen.findByRole("alert")).textContent).toContain("needs an API key.");
    expect(screen.queryByRole("checkbox", { name: /plain HTTP/ })).toBeNull();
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
    expect(commands.setHostKey).toHaveBeenLastCalledWith("h1", "sk-new-2", null);
    expect(await within(host).findByRole("button", { name: "Change API key" })).toBeTruthy();
    expect(document.body.textContent).not.toContain("sk-new-2");
    vi.mocked(commands.setHostKey).mockResolvedValue({ status: "ok", data: [remote] });
    fireEvent.click(within(host).getByRole("button", { name: "Remove API key" }));
    expect(commands.setHostKey).toHaveBeenLastCalledWith("h1", null, null);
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
      baseUrl: "http://spark-2:8888",
      server: "SGLang",
      models: [{ name: "qwen3.8-flash-next", roles: ["planner and answerer"], abilities: ["chat"], pins: choices([]) }],
    };
    const pinnedSpark = { ...spark, models: [{ ...spark.models[0], pins: choices(["planner"]) }] };
    const group = "Roles pinned to qwen3.8-flash-next on http://spark-2:8888";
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
      baseUrl: "http://spark-2:8888",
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

describe("pulling a model onto an Ollama host (S015)", () => {
  const ollama: HostView = { ...remote, canPull: true };
  const spark: HostView = { ...remote, id: "h2", baseUrl: "http://spark-1:30000", server: "SGLang 0.5.14", models: [] };
  const offer = {
    model: "tiny:1b",
    size: "3 MB",
    mb: 3,
    licence: "EXAMPLE MODEL LICENCE",
    licenceText: "EXAMPLE MODEL LICENCE\nFor non-commercial research only.",
    licenceLimits: "Its licence limits use: it forbids commercial use. Read it before pulling.",
  };

  /** Opens the host's pull, types the model and asks what it is. */
  const askFor = async (model: string) => {
    const host = (await screen.findByText("http://studio.local:31434")).closest("li") as HTMLElement;
    fireEvent.click(within(host).getByRole("button", { name: "Pull a model…" }));
    const form = within(host).getByRole("form", { name: "Pull a model onto http://studio.local:31434" });
    fireEvent.change(within(form).getByLabelText("Model, as Ollama names it"), { target: { value: model } });
    await act(async () => fireEvent.submit(form));
    return host;
  };

  beforeEach(() => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [ollama, spark] });
    vi.mocked(commands.pullOffer).mockReset();
    vi.mocked(commands.pullModel).mockReset();
    vi.mocked(commands.cancelJob).mockReset();
  });

  it("is offered on an Ollama host only, and says the model's name, size, licence and limits before any pull", async () => {
    vi.mocked(commands.pullOffer).mockResolvedValue({ status: "ok", data: offer });
    render(<Hosts />);
    const sglang = (await screen.findByText("http://spark-1:30000")).closest("li") as HTMLElement;
    expect(within(sglang).queryByRole("button", { name: "Pull a model…" })).toBeNull();
    await askFor("tiny:1b");
    expect(commands.pullOffer).toHaveBeenCalledWith("tiny:1b");
    const ask = await screen.findByRole("alertdialog", { name: "Pull tiny:1b" });
    expect(ask.textContent).toContain("Pull tiny:1b, 3 MB, onto http://studio.local:31434? Licence: EXAMPLE MODEL LICENCE.");
    expect(within(ask).getByText("Its licence limits use: it forbids commercial use. Read it before pulling.")).toBeTruthy();
    expect(within(ask).getByText("Read the licence")).toBeTruthy();
    expect(commands.pullModel).not.toHaveBeenCalled();
    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(commands.pullModel).not.toHaveBeenCalled();
  });

  it("shows a model the registry does not have in place, and pulls nothing", async () => {
    vi.mocked(commands.pullOffer).mockResolvedValue({
      status: "error",
      error: { problem: "models/pull-failed", message: "nope could not be pulled (the registry has no model of that name (status 404)).", nextStep: "Check the model's name on ollama.com." },
    });
    render(<Hosts />);
    const host = await askFor("nope");
    expect((await within(host).findByRole("alert")).textContent).toContain("nope could not be pulled");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(commands.pullModel).not.toHaveBeenCalled();
  });

  it("pulls on the yes against the offer's size with its progress, stops through the job, pulls again, and lists the hosts again once it is there", async () => {
    vi.mocked(commands.pullOffer).mockResolvedValue({ status: "ok", data: offer });
    let channel: { onmessage: ((f: JobFrame) => void) | null } = { onmessage: null };
    vi.mocked(commands.pullModel).mockImplementation((_h, _m, _mb, ch) => {
      channel = ch as unknown as typeof channel;
      return Promise.resolve(4);
    });
    vi.mocked(commands.cancelJob).mockResolvedValue(true);
    render(<Hosts />);
    const host = await askFor("tiny:1b");
    const yes = within(await screen.findByRole("alertdialog", { name: "Pull tiny:1b" })).getByRole("button", { name: "Pull" });
    await act(async () => fireEvent.click(yes));
    expect(commands.pullModel).toHaveBeenCalledWith("h1", "tiny:1b", 3, expect.anything());
    // From the yes to the core's first frame, the pull is starting: nothing else can start one.
    expect(within(host).getByRole("status").textContent).toBe("Starting the pull of tiny:1b…");
    expect(within(host).getByRole("button", { name: "Pull a model…" })).toHaveProperty("disabled", true);
    const send = (f: JobFrame) => act(async () => channel.onmessage?.(f));
    await send({ kind: "started", job: 4, words: "Pulling tiny:1b, in MB", total: 3 });
    expect(within(host).queryByText("Starting the pull of tiny:1b…")).toBeNull();
    await send({ kind: "progress", done: 1, total: 3 });
    expect(host.textContent).toContain("Pulling tiny:1b, in MB: 1 of 3");
    expect(within(host).getByRole("button", { name: "Pull a model…" })).toHaveProperty("disabled", true);
    fireEvent.click(within(host).getByRole("button", { name: "Stop" }));
    expect(commands.cancelJob).toHaveBeenCalledWith(4);
    await send({ kind: "stopped", done: 1, total: 3, words: "Stopped with 1 of 3 MB on the host. What arrived is kept; pull again to go on." });
    expect(within(host).getByRole("status").textContent).toBe("Stopped with 1 of 3 MB on the host. What arrived is kept; pull again to go on.");
    const again = within(host).getByRole("button", { name: "Pull again" });
    await act(async () => fireEvent.click(again));
    expect(commands.pullModel).toHaveBeenCalledTimes(2);
    expect(commands.pullModel).toHaveBeenLastCalledWith("h1", "tiny:1b", 3, expect.anything());
    // The stopped pull's Pull again is gone until the new one starts, so it cannot start a second.
    expect(within(host).queryByRole("button", { name: "Pull again" })).toBeNull();
    expect(within(host).getByRole("button", { name: "Pull a model…" })).toHaveProperty("disabled", true);
    expect(within(host).getByRole("status").textContent).toBe("Starting the pull of tiny:1b…");
    const listed = vi.mocked(commands.listHosts).mock.calls.length;
    await send({ kind: "started", job: 5, words: "Pulling tiny:1b, in MB", total: 3 });
    await send({ kind: "finished", words: "tiny:1b is on http://studio.local:31434, measured with the host's other models.", notes: [] });
    expect(within(host).getByRole("status").textContent).toContain("tiny:1b is on http://studio.local:31434");
    expect(vi.mocked(commands.listHosts).mock.calls.length).toBe(listed + 1);
  });
});

describe("a host listed as not answering (S319)", () => {
  const down: HostView = {
    ...remote,
    server: "Ollama",
    reachable: false,
    problem: "The model host h1 is not answering at http://studio.local:31434 (no connection within 10 seconds).",
    models: [],
  };

  it("says why under its address, and lists the hosts again on Try again", async () => {
    vi.mocked(commands.listHosts).mockResolvedValueOnce({ status: "ok", data: [down] }).mockResolvedValue({ status: "ok", data: [remote] });
    render(<Hosts />);
    const host = (await screen.findByText("http://studio.local:31434")).closest("li") as HTMLElement;
    expect(within(host).getByText("Not answering")).toBeTruthy();
    expect(host.textContent).toContain("(no connection within 10 seconds)");
    await act(async () => {
      fireEvent.click(within(host).getByText("Try again"));
    });
    expect(commands.listHosts).toHaveBeenCalledTimes(2);
    const again = screen.getByText("http://studio.local:31434").closest("li") as HTMLElement;
    expect(within(again).getByText("Answering")).toBeTruthy();
    expect(within(again).queryByText("Try again")).toBeNull();
    expect(within(again).getByText("qwen3.8:27b")).toBeTruthy();
  });

  it("is listed again when the core says it answers now, and not on a poll that does not say so", async () => {
    vi.mocked(commands.listHosts).mockResolvedValueOnce({ status: "ok", data: [down] }).mockResolvedValue({ status: "ok", data: [remote] });
    vi.mocked(commands.hostStates)
      .mockResolvedValueOnce({ status: "ok", data: [{ id: "h1", answering: false, unread: false, words: "not answering", canStopAll: false }] })
      .mockResolvedValue({ status: "ok", data: [{ id: "h1", answering: true, unread: false, words: "answering; nothing loaded", canStopAll: false, relist: true }] });
    vi.useFakeTimers();
    try {
      render(<Hosts seen />);
      await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
      expect(commands.listHosts).toHaveBeenCalledTimes(1);
      expect(screen.getByText("Not answering")).toBeTruthy();
      await act(async () => void (await vi.advanceTimersByTimeAsync(10_000)));
      expect(commands.listHosts).toHaveBeenCalledTimes(2);
      expect(screen.getByText("Answering")).toBeTruthy();
      expect(screen.getByText("qwen3.8:27b")).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the saved hosts at once (S322)", () => {
  it("shows each saved host at once, being read, until the listing comes in", async () => {
    let listed: (v: { status: "ok"; data: HostView[] }) => void = () => undefined;
    vi.mocked(commands.savedHosts).mockResolvedValue({ status: "ok", data: [{ ...remote, server: "Ollama", models: [], reading: true }] });
    vi.mocked(commands.listHosts).mockReturnValue(new Promise((r) => (listed = r)));
    render(<Hosts />);
    const host = (await screen.findByText("http://studio.local:31434")).closest("li") as HTMLElement;
    expect(within(host).getByText("Reading…")).toBeTruthy();
    expect(within(host).queryByText("Not answering")).toBeNull();
    expect(within(host).queryByText("Try again")).toBeNull();
    expect(within(host).queryByText("No models found")).toBeNull();
    expect(within(host).getByText("Trust with Private projects")).toBeTruthy();
    await act(async () => listed({ status: "ok", data: [remote] }));
    const read = screen.getByText("http://studio.local:31434").closest("li") as HTMLElement;
    expect(within(read).getByText("Answering")).toBeTruthy();
    expect(within(read).getByText("qwen3.8:27b")).toBeTruthy();
  });
});

describe("a host added in one step (S423)", () => {
  const steps = () => vi.mocked(commands.addHost).mock.lastCall?.[1] as unknown as { onmessage: (s: unknown) => void };

  it("gives the core the address, the key's file by its number and the trust together, never the key", async () => {
    vi.mocked(commands.pickKeyFile).mockResolvedValue({ status: "ok", data: { id: 3, name: "box.key" } });
    vi.mocked(commands.addHost).mockResolvedValue({ status: "ok", data: { host: remote } });
    render(<Hosts />);
    const form = await addForm();
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "gpu-box:8888" } });
    fireEvent.change(within(form).getByLabelText(/^API key/), { target: { value: "half-typed" } });
    fireEvent.click(within(form).getByRole("button", { name: "Choose its file…" }));
    expect(await within(form).findByText("box.key")).toBeTruthy();
    expect(within(form).queryByLabelText(/^API key/)).toBeNull();
    fireEvent.click(within(form).getByRole("checkbox", { name: /Trust it with Private projects/ }));
    await act(async () => fireEvent.submit(form));
    expect(commands.addHost).toHaveBeenLastCalledWith(given({ url: "gpu-box:8888", keyFile: 3, trust: true }), expect.anything());
  });

  it("tells each measure as it starts, goes on while the page is closed, and lists the host when it is there", async () => {
    let settle: (r: { status: "ok"; data: { host: HostView } }) => void = () => undefined;
    vi.mocked(commands.addHost).mockReturnValue(new Promise((r) => (settle = r)));
    const first = render(<Hosts />);
    const form = await addForm();
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "gpu-box:8888" } });
    fireEvent.submit(form);
    const adding = screen.getByRole("group", { name: "Adding gpu-box:8888" });
    expect(within(adding).getByRole("status").textContent).toBe("Finding its models…");
    await act(async () => steps().onmessage({ words: "Measuring tiny: how it writes at length", done: 3, total: 6 }));
    expect(within(adding).getByRole("status").textContent).toBe("Measuring tiny: how it writes at length…");
    expect(within(adding).getByRole("progressbar", { name: "Measured so far" })).toHaveProperty("value", 3);
    first.unmount();
    render(<Hosts />);
    expect((await screen.findByRole("group", { name: "Adding gpu-box:8888" })).textContent).toContain("how it writes at length");
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    await act(async () => settle({ status: "ok", data: { host: remote } }));
    expect(await screen.findByText("http://studio.local:31434")).toBeTruthy();
    expect(screen.queryByRole("group", { name: /^Adding/ })).toBeNull();
  });

  it("lists the hosts again when an add fails late, since its host may be saved", async () => {
    vi.mocked(commands.addHost).mockResolvedValue({ status: "error", error: { problem: "models/timed-out", message: "It took too long.", nextStep: "Measure it again." } });
    render(<Hosts />);
    const form = await addForm();
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "studio.local:31434" } });
    await act(async () => fireEvent.submit(form));
    expect(await screen.findByText("http://studio.local:31434")).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toContain("It took too long.");
  });

  it("folds the form for another host under a button once there is one", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    render(<Hosts />);
    fireEvent.click(await screen.findByRole("button", { name: "Add another model host…" }));
    const form = screen.getByRole("form", { name: "Add a model host" });
    fireEvent.click(within(form).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("form", { name: "Add a model host" })).toBeNull();
  });

  it("shows the connection's warning on a host added to be trusted, and trusts it on the yes (S132)", async () => {
    vi.mocked(commands.addHost).mockResolvedValue({ status: "ok", data: { host: remote, trustAsks: "The connection is a preview." } });
    render(<Hosts />);
    const form = await addForm();
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [remote] });
    await act(async () => fireEvent.submit(form));
    const ask = await screen.findByRole("group", { name: /^Private projects through the app's own Tailscale connection/ });
    expect(ask.textContent).toContain("The connection is a preview.");
    vi.mocked(commands.setHostTrust).mockResolvedValue({ status: "ok", data: [{ ...remote, trustedForPrivate: true }] });
    await act(async () => fireEvent.click(within(ask).getByRole("button")));
    expect(commands.setHostTrust).toHaveBeenLastCalledWith("h1", true, true);
    expect(screen.queryByRole("group", { name: /^Private projects through/ })).toBeNull();
  });

  it("removes a host only after the yes", async () => {
    vi.mocked(commands.listHosts).mockResolvedValue({ status: "ok", data: [{ ...remote, name: "studio" }] });
    vi.mocked(commands.removeHost).mockResolvedValue({ status: "ok", data: [] });
    render(<Hosts />);
    fireEvent.click(await screen.findByText("Remove this host…"));
    expect(commands.removeHost).not.toHaveBeenCalled();
    const ask = screen.getByRole("group", { name: "Remove studio?", hidden: true });
    await act(async () => fireEvent.click(within(ask).getByText("Yes, remove it")));
    expect(commands.removeHost).toHaveBeenCalledWith("h1");
    expect(await addForm()).toBeTruthy();
  });
});
