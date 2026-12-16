import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

vi.mock("./SettingsWindow", () => ({
  SettingsSections: ({ group, seen }: { group: string; seen: boolean }) => (
    <label>
      {`The app's ${group} settings${seen ? "" : ", covered"}`}
      <input aria-label={`Typed in ${group}`} />
    </label>
  ),
}));

import { SettingsPage } from "./SettingsPage";

const names = () => screen.getAllByRole("tab").map((t) => t.textContent);

describe("Settings, a page with a rail of tabs (S286)", () => {
  it("lists the app's groups down the left and shows one at a time, General first", () => {
    render(<SettingsPage onClose={() => undefined} />);
    const rail = screen.getByRole("tablist", { name: "Settings" });
    expect(rail.getAttribute("aria-orientation")).toBe("vertical");
    expect(names()).toEqual(["General", "Models", "Network", "Harness", "Add-ons", "Security", "Help", "About"]);
    expect(screen.getByRole("tab", { name: "General" }).getAttribute("aria-selected")).toBe("true");
    expect(screen.getAllByRole("tabpanel")).toHaveLength(1);
    const general = screen.getByRole("tabpanel", { name: "General" });
    expect(within(general).getByRole("heading", { name: "General" })).toBeTruthy();
    expect(within(general).getByText("The app's general settings")).toBeTruthy();
    // Nothing of a tab is drawn, and so nothing of it is read, until it is opened.
    expect(screen.queryByText(/The app's network settings/)).toBeNull();

    fireEvent.click(screen.getByRole("tab", { name: "Network" }));
    expect(screen.getByRole("tab", { name: "Network" }).getAttribute("aria-selected")).toBe("true");
    expect(screen.getByRole("tab", { name: "General" }).getAttribute("aria-selected")).toBe("false");
    expect(screen.getAllByRole("tabpanel")).toHaveLength(1);
    expect(within(screen.getByRole("tabpanel", { name: "Network" })).getByText("The app's network settings")).toBeTruthy();
  });

  it("puts the open project's settings first, and keeps what was typed in a tab while another is looked at", () => {
    render(<SettingsPage onClose={() => undefined} project={{ name: "Demo", settings: <input aria-label="The project's name" /> }} />);
    expect(names()).toEqual(["This project", "General", "Models", "Network", "Harness", "Add-ons", "Security", "Help", "About"]);
    const project = screen.getByRole("tabpanel", { name: "This project" });
    expect(within(project).getByRole("heading", { name: "This project: Demo" })).toBeTruthy();
    fireEvent.change(within(project).getByLabelText("The project's name"), { target: { value: "Demo two" } });

    fireEvent.click(screen.getByRole("tab", { name: "Models" }));
    expect(screen.queryByRole("tabpanel", { name: "This project" })).toBeNull();
    expect(screen.getByText("The app's models settings")).toBeTruthy();

    // A tab left behind is covered, so it stops reading what it shows, and holds what was typed.
    fireEvent.click(screen.getByRole("tab", { name: "This project" }));
    expect(screen.getByText("The app's models settings, covered")).toBeTruthy();
    expect((screen.getByLabelText("The project's name") as HTMLInputElement).value).toBe("Demo two");
  });

  it("moves along the rail with the arrow keys, Home and End, round from the last tab to the first", () => {
    render(<SettingsPage onClose={() => undefined} />);
    const rail = screen.getByRole("tablist", { name: "Settings" });
    const selected = () => screen.getAllByRole("tab").find((t) => t.getAttribute("aria-selected") === "true");
    fireEvent.keyDown(rail, { key: "ArrowDown" });
    expect(selected()?.textContent).toBe("Models");
    expect(document.activeElement).toBe(selected());
    expect(selected()?.tabIndex).toBe(0);
    expect(screen.getByRole("tab", { name: "General" }).tabIndex).toBe(-1);
    fireEvent.keyDown(rail, { key: "End" });
    expect(selected()?.textContent).toBe("About");
    fireEvent.keyDown(rail, { key: "ArrowDown" });
    expect(selected()?.textContent).toBe("General");
    fireEvent.keyDown(rail, { key: "ArrowUp" });
    expect(selected()?.textContent).toBe("About");
    fireEvent.keyDown(rail, { key: "Home" });
    expect(selected()?.textContent).toBe("General");
    expect(screen.getByRole("tabpanel", { name: "General" })).toBeTruthy();
  });

  it("leaves on Back and on Escape", () => {
    const onClose = vi.fn();
    render(<SettingsPage onClose={onClose} />);
    fireEvent.click(screen.getByRole("button", { name: "← Back" }));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});
