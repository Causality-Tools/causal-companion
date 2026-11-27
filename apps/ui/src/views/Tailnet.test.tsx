import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TailnetView_Serialize } from "../bindings";

vi.mock("../bindings", () => ({
  commands: { tailnetStatus: vi.fn(), joinTailnet: vi.fn(), leaveTailnet: vi.fn() },
}));

import { commands } from "../bindings";
import { Tailnet } from "./Tailnet";

const ok = (data: TailnetView_Serialize) => ({ status: "ok" as const, data });
const off: TailnetView_Serialize = {
  available: true,
  joined: false,
  state: "off",
  words: "Not joined. Hosts on a tailnet are reached through the Tailscale app on this computer, while it runs.",
};
const signingIn: TailnetView_Serialize = {
  available: true,
  joined: false,
  state: "signing-in",
  words: "Signing in: open the link, or scan the code, on a device already signed in to Tailscale. The app never asks for your password.",
  link: "https://login.tailnet.example/a/1a2b3c4d",
  code: ["#.#", ".#.", "##."],
};
const on: TailnetView_Serialize = {
  available: true,
  joined: true,
  state: "on",
  words: "On, as causal-companion at 100.64.0.1.",
  name: "causal-companion",
  address: "100.64.0.1",
};
const unreachable: TailnetView_Serialize = {
  available: true,
  joined: true,
  state: "unreachable",
  words: "The tailnet cannot be reached just now (no route to the control server). The app tries again when it is next needed.",
};
const signingInAgain: TailnetView_Serialize = {
  available: true,
  joined: true,
  state: "signing-in",
  words:
    "The tailnet asks for this computer to be signed in again: open the link, or scan the code, on a device already signed in to Tailscale. The app never asks for your password. Its keys are kept until you leave.",
  link: "https://login.tailnet.example/a/1a2b3c4d",
  code: ["#.#", ".#.", "##."],
};
const LEFT = "Left the tailnet: the app's own connection is stopped and its keys are deleted. This computer stays in your tailnet's list of machines until you remove it there.";

beforeEach(() => {
  vi.mocked(commands.tailnetStatus).mockReset().mockResolvedValue(ok(off));
  vi.mocked(commands.joinTailnet).mockReset();
  vi.mocked(commands.leaveTailnet).mockReset();
});

describe("the app's own tailnet connection in the Model hosts tab (S130)", () => {
  it("shows nothing in a build that cannot join a tailnet itself", async () => {
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok({ available: false, joined: false, state: "off", words: "This build of the app cannot join a tailnet itself." }));
    const { container } = render(<Tailnet looking />);
    await act(async () => undefined);
    expect(commands.tailnetStatus).toHaveBeenCalled();
    expect(container.textContent).toBe("");
  });

  it("says it is being read until the core answers, never nothing (S322)", async () => {
    let answer: (v: ReturnType<typeof ok>) => void = () => undefined;
    vi.mocked(commands.tailnetStatus).mockReturnValue(new Promise((r) => (answer = r)));
    render(<Tailnet looking />);
    const section = screen.getByRole("group", { name: "Tailscale in the app" });
    expect(section.textContent).toContain("Reading…");
    await act(async () => answer(ok(on)));
    expect(screen.getByRole("group", { name: "Tailscale in the app" }).textContent).not.toContain("Reading…");
    expect(screen.getByText(on.words)).toBeTruthy();
  });

  it("says each state in the core's words: off, signing in, on with its name and address, unreachable", async () => {
    for (const view of [off, signingIn, on, unreachable]) {
      vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(view));
      const { unmount } = render(<Tailnet looking />);
      const words = await screen.findByText(view.words);
      expect(words.className).toBe(view.state === "unreachable" ? "tailnet-state failed" : "tailnet-state");
      unmount();
    }
    expect(on.words).toContain("causal-companion at 100.64.0.1");
  });

  it("joins with a link and its QR code, and asks for no password", async () => {
    vi.mocked(commands.joinTailnet).mockResolvedValue(ok(signingIn));
    const { container } = render(<Tailnet looking />);
    const join = await screen.findByText("Join my tailnet");
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(signingIn));
    fireEvent.click(join);
    expect(commands.joinTailnet).toHaveBeenCalledWith(null);
    expect(await screen.findByText("https://login.tailnet.example/a/1a2b3c4d")).toBeTruthy();
    // The code as the core drew it: one square for each dark module, inside the clear margin a scanner needs.
    const code = screen.getByRole("img", { name: "The sign-in link as a QR code" });
    expect(code.getAttribute("viewBox")).toBe("0 0 11 11");
    expect(code.querySelector("path")?.getAttribute("d")).toBe("M4 4h1v1h-1zM6 4h1v1h-1zM5 5h1v1h-1zM4 6h1v1h-1zM5 6h1v1h-1z");
    expect(container.textContent).toContain("The app never asks for your password.");
    expect(container.querySelector("input")).toBeNull();
    // While it waits there is no second Join, and Cancel gives the sign-in up.
    expect(screen.queryByText("Join my tailnet")).toBeNull();
    vi.mocked(commands.leaveTailnet).mockResolvedValue(ok(off));
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(off));
    await act(async () => {
      fireEvent.click(screen.getByText("Cancel"));
    });
    expect(commands.leaveTailnet).toHaveBeenCalledTimes(1);
    expect(await screen.findByText("Join my tailnet")).toBeTruthy();
  });

  it("joins with a pasted auth key, which goes to the core and is not kept in the window", async () => {
    vi.mocked(commands.joinTailnet).mockResolvedValue(ok(on));
    const { container } = render(<Tailnet looking />);
    fireEvent.click(await screen.findByText("Use an auth key instead…"));
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(on));
    const field = screen.getByLabelText(/Auth key/) as HTMLInputElement;
    expect(field.type).toBe("password");
    fireEvent.change(field, { target: { value: "tskey-auth-invented-0001" } });
    await act(async () => {
      fireEvent.click(screen.getByText("Join with this key"));
    });
    expect(commands.joinTailnet).toHaveBeenCalledWith("tskey-auth-invented-0001");
    expect(await screen.findByText("On, as causal-companion at 100.64.0.1.")).toBeTruthy();
    expect(container.querySelector("input")).toBeNull();
    expect(container.textContent).not.toContain("tskey");
    // Joined, there is Leave and nothing to join with.
    expect(screen.queryByText("Join my tailnet")).toBeNull();
    expect(screen.queryByText("Use an auth key instead…")).toBeNull();
  });

  it("leaves only after asking, and says what leaving did", async () => {
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(on));
    vi.mocked(commands.leaveTailnet).mockResolvedValue(ok({ ...off, said: LEFT }));
    render(<Tailnet looking />);
    fireEvent.click(await screen.findByText("Leave"));
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(off));
    expect(commands.leaveTailnet).not.toHaveBeenCalled();
    expect(screen.getByRole("group", { name: "Leave the tailnet?" }).textContent).toContain("its keys are deleted");
    await act(async () => {
      fireEvent.click(screen.getByText("Yes, leave"));
    });
    expect(commands.leaveTailnet).toHaveBeenCalledTimes(1);
    expect(await screen.findByText(LEFT)).toBeTruthy();
    expect(screen.getByText("Join my tailnet")).toBeTruthy();
  });

  it("offers Leave to a joined connection that cannot be reached", async () => {
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(unreachable));
    render(<Tailnet looking />);
    expect(await screen.findByText("Leave")).toBeTruthy();
    expect(screen.queryByText("Join my tailnet")).toBeNull();
  });

  it("asks before leaving a joined connection that waits to be signed in again, and offers no Cancel", async () => {
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(signingInAgain));
    vi.mocked(commands.leaveTailnet).mockResolvedValue(ok({ ...off, said: LEFT }));
    render(<Tailnet looking />);
    // The link and its code to sign in again by, in the core's words.
    expect(await screen.findByText(signingInAgain.words)).toBeTruthy();
    expect(screen.getByText("https://login.tailnet.example/a/1a2b3c4d")).toBeTruthy();
    expect(screen.getByRole("img", { name: "The sign-in link as a QR code" })).toBeTruthy();
    // Its keys are kept, so nothing here deletes them without the ask.
    expect(screen.queryByText("Cancel")).toBeNull();
    expect(screen.queryByText("Join my tailnet")).toBeNull();
    fireEvent.click(screen.getByText("Leave"));
    expect(commands.leaveTailnet).not.toHaveBeenCalled();
    const ask = screen.getByRole("group", { name: "Leave the tailnet?" });
    expect(ask.textContent).toContain("its keys are deleted");
    // Saying no leaves it as it was.
    fireEvent.click(screen.getByText("Cancel"));
    expect(commands.leaveTailnet).not.toHaveBeenCalled();
    expect(screen.queryByRole("group", { name: "Leave the tailnet?" })).toBeNull();
    fireEvent.click(screen.getByText("Leave"));
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(off));
    await act(async () => {
      fireEvent.click(screen.getByText("Yes, leave"));
    });
    expect(commands.leaveTailnet).toHaveBeenCalledTimes(1);
    expect(await screen.findByText(LEFT)).toBeTruthy();
  });

  it("shows the core's refusal in its words", async () => {
    vi.mocked(commands.joinTailnet).mockResolvedValue({
      status: "error",
      error: {
        problem: "egress/tailnet-offline",
        message: "Blocked: the app's own Tailscale connection never starts while the app is set to Offline.",
        nextStep: "Switch to Standard or Web search on, then join again.",
      },
    });
    render(<Tailnet looking />);
    const join = await screen.findByText("Join my tailnet");
    await act(async () => {
      fireEvent.click(join);
    });
    expect(await screen.findByText(/never starts while the app is set to Offline/)).toBeTruthy();
    expect(screen.getByText("Join my tailnet")).toBeTruthy();
  });
});

describe("the connection's state, read while the tab is seen", () => {
  const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("reads when seen and every 10 s, and nothing while the tab is covered", async () => {
    const { rerender } = render(<Tailnet looking />);
    await wait(0);
    expect(commands.tailnetStatus).toHaveBeenCalledTimes(1);
    await wait(9_000);
    expect(commands.tailnetStatus).toHaveBeenCalledTimes(1);
    await wait(1_000);
    expect(commands.tailnetStatus).toHaveBeenCalledTimes(2);
    rerender(<Tailnet looking={false} />);
    await wait(60_000);
    expect(commands.tailnetStatus).toHaveBeenCalledTimes(2);
    rerender(<Tailnet looking />);
    await wait(0);
    expect(commands.tailnetStatus).toHaveBeenCalledTimes(3);
  });

  it("reads every 3 s while a sign-in is waited for, and shows the connection on once it is", async () => {
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(signingIn));
    render(<Tailnet looking />);
    await wait(0);
    const reads = vi.mocked(commands.tailnetStatus).mock.calls.length;
    await wait(3_000);
    expect(commands.tailnetStatus).toHaveBeenCalledTimes(reads + 1);
    vi.mocked(commands.tailnetStatus).mockResolvedValue(ok(on));
    await wait(3_000);
    expect(screen.getByText("On, as causal-companion at 100.64.0.1.")).toBeTruthy();
    expect(screen.queryByRole("img", { name: "The sign-in link as a QR code" })).toBeNull();
  });
});
