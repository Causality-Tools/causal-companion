import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./bindings", () => ({
  commands: { appInfo: vi.fn(), checkDataFolder: vi.fn(), listProjects: vi.fn(), startCount: vi.fn(), cancelJob: vi.fn() },
  Channel: class {},
}));

import { commands } from "./bindings";
import { App } from "./App";

describe("the window", () => {
  beforeEach(() => {
    vi.mocked(commands.listProjects).mockResolvedValue({ status: "ok", data: [] });
    vi.mocked(commands.checkDataFolder).mockResolvedValue({ status: "ok", data: { what: "The data folder can be written to: /data" } });
  });

  it("opens on its three regions with no projects yet", async () => {
    vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
    vi.mocked(commands.checkDataFolder).mockResolvedValue({ status: "ok", data: { what: "The data folder can be written to: /data" } });
    render(<App />);
    expect(screen.getByText("No projects yet")).toBeTruthy();
    expect(screen.getByRole("navigation", { name: "Projects and chats" })).toBeTruthy();
    expect(screen.getByRole("main", { name: "Chat" })).toBeTruthy();
    expect(screen.getByRole("complementary", { name: "Side panel" })).toBeTruthy();
    expect(await screen.findByText("Version 0.1.0")).toBeTruthy();
  });

  it("opens light and turns dark on the person's toggle", async () => {
    vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
    const { container } = render(<App />);
    const window = container.querySelector(".window");
    expect(window?.getAttribute("data-theme")).toBe("light");
    fireEvent.click(screen.getByRole("button", { name: "Dark theme" }));
    expect(window?.getAttribute("data-theme")).toBe("dark");
    expect(await screen.findByText("Version 0.1.0")).toBeTruthy();
  });

  it("says so when the core cannot describe the app", async () => {
    vi.mocked(commands.appInfo).mockRejectedValue("the core is not answering");
    vi.mocked(commands.checkDataFolder).mockResolvedValue({ status: "ok", data: { what: "The data folder can be written to: /data" } });
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("The app could not describe itself: the core is not answering");
  });

  it("shows calmly that the data folder was checked", async () => {
    vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
    vi.mocked(commands.checkDataFolder).mockResolvedValue({ status: "ok", data: { what: "The data folder can be written to: /data" } });
    render(<App />);
    const status = await screen.findByRole("status");
    expect(status.textContent).toBe("Checked. The data folder can be written to: /data");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows the data folder's failure where it happened, with what to do", async () => {
    vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
    vi.mocked(commands.checkDataFolder).mockResolvedValue({
      status: "error",
      error: {
        problem: "desktop/data-folder-not-writable",
        message: "The app can't write to its data folder, /data (permission denied).",
        nextStep: "Check the disk has space and that you can write to that folder, then restart the app.",
      },
    });
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("The app can't write to its data folder, /data (permission denied).");
    expect(alert.textContent).toContain("Check the disk has space and that you can write to that folder, then restart the app.");
    expect(alert.textContent).not.toContain("desktop/data-folder-not-writable");
  });

  it("runs the test job from the side panel's Jobs tab", async () => {
    vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
    render(<App />);
    fireEvent.click(screen.getByRole("tab", { name: "Jobs" }));
    expect(screen.getByRole("button", { name: "Run a test job" })).toBeTruthy();
    expect(await screen.findByText("Version 0.1.0")).toBeTruthy();
  });

  it("lists the core's projects in the rail", async () => {
    vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
    vi.mocked(commands.listProjects).mockResolvedValue({
      status: "ok",
      data: [{ id: "p1", name: "Demo", folder: "/samples/demo-folder", documents: 13, mapped: true, private: false }],
    });
    render(<App />);
    expect(await screen.findByText("Demo")).toBeTruthy();
    expect(screen.queryByText("No projects yet")).toBeNull();
  });

  it("says why the projects could not be listed, in the rail", async () => {
    vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
    vi.mocked(commands.listProjects).mockResolvedValue({
      status: "error",
      error: { problem: "keychain/missing", message: "This computer can't unlock your data: its key is missing from the keychain.", nextStep: "Use your recovery code." },
    });
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("This computer can't unlock your data");
    expect(alert.textContent).toContain("Use your recovery code.");
  });
});
