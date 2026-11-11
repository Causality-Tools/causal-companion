import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: {
    updates: vi.fn(),
    setUpdateChecks: vi.fn(),
    checkForUpdate: vi.fn(),
    downloadUpdate: vi.fn(),
  },
}));

import { commands, type UpdatesView_Serialize as UpdatesView } from "../bindings";
import { Updates } from "./Updates";

const view = (over: Partial<UpdatesView> = {}): UpdatesView => ({
  setUp: true,
  automatic: false,
  running: "0.2.0",
  lastChecked: null,
  state: { kind: "notChecked" },
  ...over,
});
const ok = (data: UpdatesView) => Promise.resolve({ status: "ok" as const, data });

describe("Settings › About › Updates (S112)", () => {
  beforeEach(() => vi.clearAllMocks());

  it("says a build with no key isn't set up, and offers nothing to press", async () => {
    vi.mocked(commands.updates).mockReturnValueOnce(ok(view({ setUp: false })));
    render(<Updates />);
    expect(await screen.findByText("Updates aren't set up in this build.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Check now" })).toBeNull();
    expect(screen.queryByLabelText(/Check automatically/)).toBeNull();
  });

  it("is off until the person turns it on, and the choice goes to the core", async () => {
    vi.mocked(commands.updates).mockReturnValueOnce(ok(view()));
    vi.mocked(commands.setUpdateChecks).mockReturnValueOnce(ok(view({ automatic: true })));
    render(<Updates />);
    const box = (await screen.findByLabelText(/Check automatically/)) as HTMLInputElement;
    expect(box.checked).toBe(false);
    fireEvent.click(box);
    await waitFor(() => expect(commands.setUpdateChecks).toHaveBeenCalledWith(true));
    await waitFor(() => expect((screen.getByLabelText(/Check automatically/) as HTMLInputElement).checked).toBe(true));
    expect(commands.checkForUpdate).not.toHaveBeenCalled();
  });

  it("checks when asked, downloads only when asked, and shows what the core said", async () => {
    vi.mocked(commands.updates).mockReturnValueOnce(ok(view()));
    vi.mocked(commands.checkForUpdate).mockReturnValueOnce(
      ok(view({ lastChecked: "2026-11-11 14:02 UTC", state: { kind: "available", version: "0.3.0", notes: "Invented notes." } })),
    );
    vi.mocked(commands.downloadUpdate).mockReturnValueOnce(
      ok(view({ state: { kind: "ready", version: "0.3.0", words: "Version 0.3.0 is downloaded and its signature checked." } })),
    );
    render(<Updates />);
    fireEvent.click(await screen.findByRole("button", { name: "Check now" }));
    expect(await screen.findByText("Version 0.3.0 is available.")).toBeTruthy();
    expect(screen.getByText("Invented notes.")).toBeTruthy();
    expect(screen.getByText("Last checked 2026-11-11 14:02 UTC.")).toBeTruthy();
    expect(commands.downloadUpdate).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Download and check" }));
    expect((await screen.findByRole("status")).textContent).toBe("Version 0.3.0 is downloaded and its signature checked.");
  });

  it("tells the person when a download was refused", async () => {
    vi.mocked(commands.updates).mockReturnValueOnce(
      ok(
        view({
          state: {
            kind: "failed",
            failure: {
              problem: "desktop/update-bad-signature",
              message: "The downloaded update failed its signature check (the file is not what was signed), so it was deleted and not installed.",
              nextStep: "Nothing on this computer changed.",
            },
          },
        }),
      ),
    );
    render(<Updates />);
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-problem")).toBe("desktop/update-bad-signature");
    expect(alert.textContent).toMatch(/failed its signature check/);
  });
});
