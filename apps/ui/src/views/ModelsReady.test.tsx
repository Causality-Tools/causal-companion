import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CheckedModelsView, ReadinessView_Serialize as ReadinessView } from "../bindings";

vi.mock("../bindings", () => ({ commands: { readiness: vi.fn(), checkModels: vi.fn() } }));

import { commands } from "../bindings";
import { forgetReadiness, GetReady, useReadiness } from "./GetReady";
import { ModelsReady } from "./ModelsReady";

const line = (name: string, ready: boolean, optional = false) => ({ name, ready, optional, words: `${name}: ${ready ? "there" : "missing"}` });
const readiness = (deciding: boolean, writing: boolean, search: boolean): ReadinessView => ({
  ready: deciding && writing,
  lines: [line("Decides", deciding), line("Writes", writing), line("Search", search, true)],
});
const says = (r: ReadinessView) => vi.mocked(commands.readiness).mockResolvedValue({ status: "ok", data: r });

beforeEach(() => {
  forgetReadiness();
  vi.mocked(commands.readiness).mockReset();
  vi.mocked(commands.checkModels).mockReset();
});

describe("Get ready, on the Start screen (S422)", () => {
  it("names each thing the app needs, there or missing, with one button to set it up", () => {
    const onSetUp = vi.fn();
    render(<GetReady ready={readiness(true, false, false)} onSetUp={onSetUp} />);
    const rows = within(screen.getByRole("region", { name: "Get ready" })).getAllByRole("listitem");
    expect(rows.map((r) => [within(r).getByRole("img").getAttribute("aria-label"), r.className])).toEqual([
      ["Ready", "there"],
      ["Missing", "missing"],
      ["Missing", "optional"],
    ]);
    fireEvent.click(screen.getByRole("button", { name: "Set up models…" }));
    expect(onSetUp).toHaveBeenCalled();
  });

  it("offers only what is optional once the app can work, and nothing once all of it is there", () => {
    const { rerender, container } = render(<GetReady ready={readiness(true, true, false)} onSetUp={vi.fn()} />);
    expect(screen.getByRole("region").textContent).toBe("Search Search: missingGet it…");
    rerender(<GetReady ready={readiness(true, true, true)} onSetUp={vi.fn()} />);
    expect(container.textContent).toBe("");
    rerender(<GetReady ready={null} onSetUp={vi.fn()} />);
    expect(container.textContent).toBe("");
  });
});

describe("reading what is ready (S422)", () => {
  const Shown = ({ whole }: { whole?: boolean }) => <p>{useReadiness(null, whole)?.ready ? "ready" : "not yet"}</p>;
  const hide = (hidden: boolean) => {
    Object.defineProperty(document, "visibilityState", { value: hidden ? "hidden" : "visible", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
  };
  const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => {
    hide(false);
    vi.useRealTimers();
  });

  it("reads once though the window is covered, then again and again only while seen and something is missing", async () => {
    hide(true);
    says(readiness(false, false, false));
    render(<Shown />);
    await wait(60_000);
    expect(commands.readiness).toHaveBeenCalledTimes(1);
    await act(async () => hide(false));
    await wait(5_000);
    expect(commands.readiness).toHaveBeenCalledTimes(3);
    says(readiness(true, true, false));
    await wait(5_000);
    expect(screen.getByText("ready")).toBeTruthy();
    const read = vi.mocked(commands.readiness).mock.calls.length;
    await wait(60_000);
    expect(vi.mocked(commands.readiness).mock.calls.length, "the optional one is no reason to go on").toBeLessThanOrEqual(read + 1);
  });

  it("shows the last answer at once where it is asked for next, and takes an answer though something changed meanwhile", async () => {
    says(readiness(true, true, true));
    const first = render(<ModelsReady changed="a" canCheck={false} />);
    await wait(0);
    first.unmount();
    let settle: (r: { status: "ok"; data: ReadinessView }) => void = () => undefined;
    vi.mocked(commands.readiness)
      .mockReturnValueOnce(new Promise((r) => (settle = r)))
      .mockReturnValue(new Promise(() => undefined));
    const { rerender } = render(<ModelsReady changed="a" canCheck={false} />);
    expect(screen.getAllByRole("img", { name: "Ready" })).toHaveLength(3);
    rerender(<ModelsReady changed="b" canCheck={false} />);
    await act(async () => settle({ status: "ok", data: readiness(false, true, true) }));
    expect(screen.getAllByRole("img", { name: "Missing" })).toHaveLength(1);
  });

  it("goes on reading for the optional one where the page shows it being fetched", async () => {
    says(readiness(true, true, false));
    render(<Shown whole />);
    await wait(0);
    const read = vi.mocked(commands.readiness).mock.calls.length;
    await wait(10_000);
    expect(vi.mocked(commands.readiness).mock.calls.length).toBeGreaterThan(read);
  });
});

describe("Check models (S424)", () => {
  const found = (passed: boolean): CheckedModelsView => ({
    lines: [{ name: "Decisions", passed, words: passed ? "tiny on box answered." : "tiny on box: it did not answer." }],
    private: { name: "Private projects", passed, words: "The same models, on hosts you trust." },
  });

  it("asks only when told to, and says what answered in place of what the app has", async () => {
    says(readiness(true, true, true));
    vi.mocked(commands.checkModels).mockResolvedValue({ status: "ok", data: found(false) });
    render(<ModelsReady changed="a" canCheck />);
    expect(await screen.findByRole("list", { name: "What the app has" })).toBeTruthy();
    expect(commands.checkModels).not.toHaveBeenCalled();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Check models" })));
    const rows = within(screen.getByRole("list", { name: "What the check found" })).getAllByRole("listitem");
    expect(rows.map((r) => within(r).getByRole("img").getAttribute("aria-label"))).toEqual(["Failed", "Failed"]);
    expect(rows[0].textContent).toContain("it did not answer.");
    expect(screen.getByRole("status").textContent).toBe("Something needs putting right.");
  });

  it("keeps what it found while the hosts stay as they are, and drops it when they change", async () => {
    says(readiness(true, true, true));
    vi.mocked(commands.checkModels).mockResolvedValue({ status: "ok", data: found(true) });
    const { rerender } = render(<ModelsReady changed="a" canCheck />);
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Check models" })));
    rerender(<ModelsReady changed="a" canCheck />);
    expect(screen.getByRole("status").textContent).toBe("Every model the app needs answered.");
    await act(async () => rerender(<ModelsReady changed="b" canCheck />));
    expect(screen.queryByRole("list", { name: "What the check found" })).toBeNull();
  });

  it("offers no check with no host to ask, and shows a refusal in place", async () => {
    says(readiness(false, false, false));
    const { rerender } = render(<ModelsReady changed="a" canCheck={false} />);
    await screen.findByRole("list", { name: "What the app has" });
    expect(screen.queryByRole("button", { name: "Check models" })).toBeNull();
    vi.mocked(commands.checkModels).mockResolvedValue({ status: "error", error: { problem: "store/x", message: "It could not be read.", nextStep: "Try again." } });
    rerender(<ModelsReady changed="a" canCheck />);
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Check models" })));
    expect(screen.getByRole("alert").textContent).toContain("It could not be read.");
  });
});
