import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { SearchEnginesView_Serialize } from "../bindings";

vi.mock("../bindings", () => ({
  commands: { searchEngines: vi.fn(), setSearchEngine: vi.fn(), setSearxng: vi.fn(), setSearchKey: vi.fn() },
}));

import { commands } from "../bindings";
import { SearchEngines } from "./SearchEngines";

const scraped = "Off: a scraped engine, at your own risk. This app does not run it.";
const first: SearchEnginesView_Serialize = {
  engines: [
    { id: "brave", name: "Brave Search", on: true, runs: false, scraped: false, words: "Waiting for your Brave Search API key: it is used once you add one." },
    { id: "searxng", name: "SearXNG", on: false, runs: false, scraped: false, words: "Off until you give the address of an instance you run." },
    { id: "wikipedia", name: "Wikipedia", on: true, runs: true, scraped: false, words: "On: an open endpoint, with no key." },
    { id: "wikidata", name: "Wikidata", on: true, runs: true, scraped: false, words: "On: an open endpoint, with no key." },
    { id: "bing", name: "Bing", on: false, runs: false, scraped: true, words: scraped },
    { id: "duck-duck-go", name: "DuckDuckGo", on: false, runs: false, scraped: true, words: scraped },
    { id: "google-html", name: "Google", on: false, runs: false, scraped: true, words: scraped },
  ],
  hasBraveKey: false,
  searxng: null,
  keyNote: null,
};
const ok = (data: SearchEnginesView_Serialize) => ({ status: "ok" as const, data });

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(commands.searchEngines).mockResolvedValue(ok(first));
});

describe("Settings › Search engines (S079)", () => {
  it("lists every engine in the core's words, the scraped ones off and labelled with no switch", async () => {
    render(<SearchEngines />);
    const section = await screen.findByRole("region", { name: "Search engines" });
    expect(await within(section).findByLabelText("Wikipedia")).toBeTruthy();
    expect((within(section).getByLabelText("Brave Search") as HTMLInputElement).checked).toBe(true);
    expect(within(section).getByText("Waiting for your Brave Search API key: it is used once you add one.")).toBeTruthy();
    // Scraped engines: named, labelled "at your own risk", and nothing to switch them on with.
    expect(within(section).getAllByText(scraped).length).toBe(3);
    for (const name of ["Bing", "DuckDuckGo", "Google", "SearXNG"]) {
      expect(within(section).getByText(name)).toBeTruthy();
      expect(within(section).queryByLabelText(name)).toBeNull();
    }
    expect(within(section).getAllByRole("checkbox").length).toBe(3);
  });

  it("switches an engine through the core and shows what the core then lists", async () => {
    const off = { ...first, engines: first.engines.map((e) => (e.id === "wikidata" ? { ...e, on: false, runs: false, words: "Off." } : e)) };
    vi.mocked(commands.setSearchEngine).mockResolvedValue(ok(off));
    render(<SearchEngines />);
    fireEvent.click(await screen.findByLabelText("Wikidata"));
    await waitFor(() => expect(commands.setSearchEngine).toHaveBeenCalledWith("wikidata", false));
    await waitFor(() => expect((screen.getByLabelText("Wikidata") as HTMLInputElement).checked).toBe(false));
    expect(screen.getByText("Off.")).toBeTruthy();
  });

  it("hands Brave's key to the core, never shows it again, and can remove it", async () => {
    const keyed = { ...first, hasBraveKey: true };
    vi.mocked(commands.setSearchKey).mockResolvedValueOnce(ok(keyed)).mockResolvedValueOnce(ok(first));
    const { container } = render(<SearchEngines />);
    const form = await screen.findByRole("form", { name: "Brave Search API key" });
    const field = within(form).getByLabelText(/Brave Search API key/) as HTMLInputElement;
    expect(field.type).toBe("password");
    fireEvent.change(field, { target: { value: "BSA-invented-key" } });
    fireEvent.submit(form);
    await waitFor(() => expect(commands.setSearchKey).toHaveBeenCalledWith("BSA-invented-key"));
    expect(await within(form).findByText("(set, kept in the keychain)")).toBeTruthy();
    expect(field.value).toBe("");
    expect(container.textContent).not.toContain("BSA-invented-key");
    fireEvent.click(within(form).getByRole("button", { name: "Remove key" }));
    await waitFor(() => expect(commands.setSearchKey).toHaveBeenLastCalledWith(null));
    await waitFor(() => expect(within(form).queryByRole("button", { name: "Remove key" })).toBeNull());
  });

  it("gives the SearXNG address to the core, and shows a refusal in the core's words", async () => {
    const refused = {
      problem: "research/bad-address",
      message: "search.local is not an address a SearXNG instance can be reached at, so it was not kept.",
      nextStep: "Give its address as you open it in a browser, such as http://localhost:8080.",
    };
    const withIt = { ...first, searxng: "http://localhost:8080" };
    vi.mocked(commands.setSearxng).mockResolvedValueOnce({ status: "error", error: refused }).mockResolvedValueOnce(ok(withIt));
    render(<SearchEngines />);
    const form = await screen.findByRole("form", { name: "SearXNG instance" });
    const field = within(form).getByLabelText(/Address of a SearXNG instance you run/) as HTMLInputElement;
    fireEvent.change(field, { target: { value: "search.local" } });
    fireEvent.submit(form);
    expect(await screen.findByText(refused.message)).toBeTruthy();
    fireEvent.change(field, { target: { value: "http://localhost:8080/" } });
    fireEvent.submit(form);
    await waitFor(() => expect(commands.setSearxng).toHaveBeenLastCalledWith("http://localhost:8080/"));
    expect(await within(form).findByText("(http://localhost:8080)")).toBeTruthy();
    expect(within(form).getByRole("button", { name: "Stop using it" })).toBeTruthy();
  });
});
