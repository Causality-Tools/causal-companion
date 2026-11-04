import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("./bindings", () => ({
  commands: { appInfo: vi.fn() },
}));

import { commands } from "./bindings";
import { App } from "./App";

describe("the window", () => {
  it("opens on its three regions with no projects yet", async () => {
    vi.mocked(commands.appInfo).mockResolvedValue({ name: "Causal Companion", version: "0.1.0" });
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
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("The app could not describe itself: the core is not answering");
  });
});
