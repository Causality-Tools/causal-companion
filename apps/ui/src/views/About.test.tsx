import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { NoticeGroupView } from "../bindings";

const OFL_TEXT = "SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007\nPREAMBLE";
const MIT_TEXT = "The MIT License\n\nCopyright © 2010-2026 three.js authors\n\nPermission is hereby granted";

/** A list as the core hands it (S302): its words, its order. */
const LIST: NoticeGroupView[] = [
  {
    heading: "The Word editor's fonts, each under its own licence",
    notices: [{ name: "Carlito", licence: "SIL Open Font Licence 1.1", text: OFL_TEXT }],
  },
  {
    heading: "The window's fonts, under the SIL Open Font Licence 1.1",
    notices: [
      { name: "Inter", licence: "SIL Open Font Licence 1.1", copyright: "Copyright 2016 The Inter Project Authors (https://github.com/rsms/inter)", text: OFL_TEXT },
      { name: "IBM Plex Mono", licence: "SIL Open Font Licence 1.1", copyright: 'Copyright © 2017 IBM Corp. with Reserved Font Name "Plex"', text: OFL_TEXT },
    ],
  },
  {
    heading: "The 3D graph's libraries, each under its own licence",
    notices: [
      { name: "three", licence: "MIT Licence", copyright: "Copyright © 2010-2026 three.js authors", text: MIT_TEXT },
      { name: "three-spritetext", licence: "MIT Licence", copyright: "Copyright (c) 2018 Vasco Asturiano", text: MIT_TEXT },
    ],
  },
];

const notices = vi.fn(() => Promise.resolve(LIST));

vi.mock("../bindings", () => ({
  commands: {
    appInfo: vi.fn(() => Promise.resolve({ name: "Causal Companion", version: "0.1.0" })),
    notices: () => notices(),
    updates: vi.fn(() => Promise.resolve({ status: "ok", data: { setUp: false, automatic: false, running: "0.1.0", lastChecked: null, state: { kind: "notChecked" } } })),
    setUpdateChecks: vi.fn(),
    checkForUpdate: vi.fn(),
    downloadUpdate: vi.fn(),
  },
}));

import { About } from "./About";

const summaryOf = (about: HTMLElement, name: string) =>
  [...about.querySelectorAll("summary")].find((s) => s.textContent?.startsWith(`${name}:`));

describe("About (S302)", () => {
  it("names the window's fonts under the OFL 1.1 with their copyright lines, IBM Plex's Reserved Font Name, and opens the licence's text", async () => {
    render(<About />);
    const about = await screen.findByRole("region", { name: "About" });
    expect(await within(about).findByText("The window's fonts, under the SIL Open Font Licence 1.1:")).toBeTruthy();
    const inter = summaryOf(about, "Inter");
    expect(inter?.textContent).toContain("Inter: SIL Open Font Licence 1.1");
    expect(inter?.textContent).toContain("Copyright 2016 The Inter Project Authors");
    const plex = summaryOf(about, "IBM Plex Mono");
    expect(plex?.textContent).toContain('Copyright © 2017 IBM Corp. with Reserved Font Name "Plex"');
    const details = plex!.closest("details")!;
    expect(details.open).toBe(false);
    fireEvent.click(plex!);
    expect(details.open).toBe(true);
    expect(details.querySelector("pre")?.textContent).toBe(OFL_TEXT);
  });

  it("names three and three-spritetext under the licence the core gives, each with its text", async () => {
    render(<About />);
    const about = await screen.findByRole("region", { name: "About" });
    expect(await within(about).findByText("The 3D graph's libraries, each under its own licence:")).toBeTruthy();
    for (const name of ["three", "three-spritetext"]) {
      const summary = summaryOf(about, name);
      expect(summary?.textContent).toContain(`${name}: MIT Licence`);
      expect(summary!.closest("details")!.querySelector("pre")?.textContent).toBe(MIT_TEXT);
    }
  });

  it("adds no notice of its own: with an empty list from the core, About lists nothing", async () => {
    notices.mockImplementationOnce(() => Promise.resolve([]));
    render(<About />);
    const about = await screen.findByRole("region", { name: "About" });
    await screen.findByText("Causal Companion 0.1.0, Apache-2.0.");
    expect(about.querySelectorAll("summary")).toHaveLength(0);
    expect(about.querySelectorAll("li")).toHaveLength(0);
  });
});
