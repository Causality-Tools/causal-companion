import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { JobFrame, MapFrame } from "../bindings";

// Every channel the view made, in the order made: for each map the map's own channel, then the job's.
const channels: { onmessage: (f: unknown) => void }[] = [];

vi.mock("../bindings", () => ({
  commands: {
    mapProject: vi.fn(() => Promise.resolve(7)),
    mapNewFiles: vi.fn(() => Promise.resolve(8)),
    mapAgain: vi.fn(() => Promise.resolve(9)),
    mapDeep: vi.fn(() => Promise.resolve({ status: "ok", data: false })),
    setMapDeep: vi.fn((_: string, deep: boolean) => Promise.resolve({ status: "ok", data: deep })),
    cancelJob: vi.fn(() => Promise.resolve(true)),
  },
  Channel: class {
    onmessage: (f: unknown) => void = () => {};
    constructor() {
      channels.push(this);
    }
  },
}));

import { commands } from "../bindings";
import { MapJob } from "./MapJob";

const job = (f: JobFrame) => act(() => channels[channels.length - 1].onmessage(f));
const told = (f: MapFrame) => act(() => channels[channels.length - 2].onmessage(f));
const reading: MapFrame = {
  kind: "doing",
  step: "reading",
  words: "Reading the documents",
  reading: ["07-fire-safety-inspection.pdf", "08-display-cases-furnace-failure.eml"],
  things: 12,
  links: 7,
  counted: { done: 3, total: 13 },
};
const writing: MapFrame = { kind: "doing", step: "wiki", words: "Writing the Wiki", reading: [], things: 40, links: 1 };

beforeEach(() => {
  channels.length = 0;
  vi.clearAllMocks();
});
afterEach(cleanup);

describe("the map in the status bar (S296)", () => {
  it("hands the core a channel of the map's own beside the job's, and says the step the map is in", async () => {
    render(<MapJob project="p1" onFinished={() => undefined} startNow />);
    expect(commands.mapProject).toHaveBeenCalledWith("p1", channels[1], channels[0]);
    // Before the map says anything, the job's own words.
    await job({ kind: "started", job: 7, words: "mapping Demo", total: 13 });
    expect(screen.getByText("mapping Demo: 0 of 13")).toBeTruthy();

    await told(reading);
    expect(screen.getByText("Reading the documents: 3 of 13")).toBeTruthy();
    expect(screen.queryByText(/mapping Demo/)).toBeNull();
    const bar = screen.getByRole("progressbar") as HTMLProgressElement;
    expect([bar.value, bar.max]).toEqual([3, 13]);
    // The document begun last, the others counted, all of them in its title.
    const name = screen.getByText("08-display-cases-furnace-failure.eml and 1 more");
    expect(name.getAttribute("title")).toBe("07-fire-safety-inspection.pdf, 08-display-cases-furnace-failure.eml");
    expect(screen.getByText("12 things, 7 links")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(commands.cancelJob).toHaveBeenCalledWith(7);
  });

  it("says a step that cannot be counted in its words alone, beside a bar that only moves", async () => {
    render(<MapJob project="p1" onFinished={() => undefined} startNow />);
    await job({ kind: "started", job: 7, words: "mapping Demo", total: 13 });
    await told(writing);
    expect(screen.getByText("Writing the Wiki")).toBeTruthy();
    expect(screen.getByRole("progressbar").hasAttribute("value")).toBe(false);
    expect(screen.getByText("40 things, 1 link")).toBeTruthy();
    expect(screen.queryByText(/more$/)).toBeNull();
    // Nothing stored yet: no counts are drawn.
    await told({ kind: "doing", step: "files", words: "Reading the files", reading: [], things: 0, links: 0, counted: { done: 2, total: 13 } });
    expect(screen.getByText("Reading the files: 2 of 13")).toBeTruthy();
    expect(screen.queryByText(/things/)).toBeNull();
  });

  it("shows how the map ended in place of its step, and a map started again begins with nothing said", async () => {
    const onFinished = vi.fn();
    const onDoing = vi.fn();
    render(<MapJob project="p1" onFinished={onFinished} onDoing={onDoing} startNow />);
    await job({ kind: "started", job: 7, words: "mapping Demo", total: 13 });
    await told(writing);
    expect(onDoing).toHaveBeenLastCalledWith(writing);
    await job({ kind: "finished", words: "Mapped Demo: 13 files seen.", short: "Mapped Demo: 13 documents, 40 things, 1 link." });
    expect(screen.getByRole("status").textContent).toBe("Mapped Demo: 13 documents, 40 things, 1 link.");
    expect(screen.queryByText("Writing the Wiki")).toBeNull();
    expect(onFinished).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Update map" }));
    expect(onDoing).toHaveBeenLastCalledWith(null);
    await job({ kind: "started", job: 7, words: "mapping Demo", total: 13 });
    expect(screen.getByText("mapping Demo: 0 of 13")).toBeTruthy();
    expect(screen.queryByText("Writing the Wiki")).toBeNull();
  });

  it("hands the Wiki's plan and pages on as they come, and they never stand in place of the step (S298)", async () => {
    const onDoing = vi.fn();
    const onWiki = vi.fn();
    render(<MapJob project="p1" onFinished={() => undefined} onDoing={onDoing} onWiki={onWiki} startNow />);
    expect(onWiki).toHaveBeenLastCalledWith(null);
    await job({ kind: "started", job: 7, words: "mapping Demo", total: 13 });
    await told({ ...writing, counted: { done: 3, total: 32 } });
    const plan: MapFrame = {
      kind: "wikiPlan",
      folders: [{ name: "Pages", pages: [{ path: "overview.md", title: "What this project knows", number: 31, waits: true }] }],
      total: 32,
      growing: false,
    };
    const page: MapFrame = {
      kind: "wikiPage",
      path: "overview.md",
      title: "What this project knows",
      state: "notWritten",
      why: "Its overview was not written: the map was stopped first. The page keeps its facts.",
      number: 31,
      done: 31,
      written: 30,
      total: 32,
    };
    await told(plan);
    await told(page);
    expect(onWiki.mock.calls.map((c) => c[0])).toEqual([null, plan, page]);
    expect(onDoing).toHaveBeenCalledTimes(2);
    // The status bar still says the step, counted a page at a time.
    expect(screen.getByText("Writing the Wiki: 3 of 32")).toBeTruthy();
  });

  it("shows a failure or a stop as the job says it, whatever step was last told", async () => {
    render(<MapJob project="p1" onFinished={() => undefined} startNow />);
    await job({ kind: "started", job: 7, words: "mapping Demo", total: 13 });
    await told(reading);
    await job({ kind: "stopped", done: 3, total: 13, words: "Stopped after extracting 3 of 13 documents (3 parts). What was extracted is kept; update the map to go on." });
    expect(screen.getByRole("status").textContent).toContain("What was extracted is kept");
    expect(screen.queryByText(/Reading the documents/)).toBeNull();
  });

  it("hands the map up as it stands, for the build view, and offers Watch only while a map runs (S297)", async () => {
    const onRun = vi.fn();
    const onWatch = vi.fn();
    render(<MapJob project="p1" onFinished={() => undefined} onRun={onRun} onWatch={onWatch} startNow />);
    const last = () => onRun.mock.calls[onRun.mock.calls.length - 1][0];
    // Before the core has said anything there is no frame and no step, and nothing to watch.
    expect(last()).toMatchObject({ frame: null, doing: null });
    expect(screen.queryByRole("button", { name: "Watch" })).toBeNull();
    const first: JobFrame = { kind: "started", job: 7, words: "mapping Demo", total: 13 };
    await job(first);
    expect(last()).toMatchObject({ frame: first, doing: null });
    fireEvent.click(screen.getByRole("button", { name: "Watch" }));
    await told(reading);
    expect(last()).toMatchObject({ frame: first, doing: reading });
    fireEvent.click(screen.getByRole("button", { name: "Watch" }));
    expect(onWatch).toHaveBeenCalledTimes(2);
    // Its Stop is the status bar's: the same job.
    last().stop();
    expect(commands.cancelJob).toHaveBeenCalledWith(7);
    const end: JobFrame = { kind: "finished", words: "Mapped Demo: 13 files seen, 13 read." };
    await job(end);
    expect(last()).toMatchObject({ frame: end, doing: reading });
    expect(screen.queryByRole("button", { name: "Watch" })).toBeNull();
  });

  it("shows nothing of a map the app started by itself until the job's first frame comes", async () => {
    render(<MapJob project="p1" onFinished={() => undefined} />);
    expect(commands.mapNewFiles).toHaveBeenCalledWith("p1", channels[1], channels[0]);
    expect(commands.mapProject).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Map this folder" })).toBeTruthy();
    await job({ kind: "started", job: 8, words: "extracting the map: 1 documents to read", total: 14 });
    await told({ ...reading, reading: ["14-lighting-order.md"], counted: { done: 0, total: 14 } });
    expect(screen.getByText("Reading the documents: 0 of 14")).toBeTruthy();
    expect(screen.getByText("14-lighting-order.md")).toBeTruthy();
  });

  it("offers to map a project mapped before again, though this window has seen no map of it (round 2's look)", () => {
    render(<MapJob project="p1" onFinished={() => undefined} mapped />);
    expect(screen.getByRole("button", { name: "Update map" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Map this folder" })).toBeNull();
  });
});

describe("a map that had no model to read with (S422)", () => {
  it("offers Settings, Models in the status bar, and only then", async () => {
    const onSetUpModels = vi.fn();
    render(<MapJob project="p1" onFinished={() => undefined} startNow onSetUpModels={onSetUpModels} />);
    await job({ kind: "finished", words: "Mapped Demo: 13 files seen." });
    expect(screen.queryByRole("button", { name: "Set up models…" })).toBeNull();
    await job({ kind: "finished", words: "Mapped Demo: 13 files seen. No model is set up that may read it.", needsModels: true });
    fireEvent.click(screen.getByRole("button", { name: "Set up models…" }));
    expect(onSetUpModels).toHaveBeenCalled();
  });
});

describe("Fast or Deep, beside the map's button (S485)", () => {
  it("shows the project's way, keeps the person's change, and is hidden while a map runs", async () => {
    vi.mocked(commands.mapDeep).mockResolvedValueOnce({ status: "ok", data: false });
    render(<MapJob project="p1" onFinished={() => undefined} mapped />);
    const fast = await screen.findByRole("button", { name: "Fast", pressed: true });
    expect(commands.mapDeep).toHaveBeenCalledWith("p1");
    expect(screen.getByRole("button", { name: "Deep", pressed: false })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Deep" }));
    expect(commands.setMapDeep).toHaveBeenCalledWith("p1", true);
    expect(await screen.findByRole("button", { name: "Deep", pressed: true })).toBeTruthy();
    expect(fast.getAttribute("aria-pressed")).toBe("false");
    // A map runs as chosen: the choice is not offered while it does.
    fireEvent.click(screen.getByRole("button", { name: "Update map" }));
    await job({ kind: "started", job: 7, words: "mapping Demo", total: 13 });
    expect(screen.queryByRole("group", { name: "How the folder is mapped" })).toBeNull();
  });
});

describe("Update map and Map again (S487)", () => {
  it("offers both for a project mapped before, and Map again asks first, then maps from scratch", async () => {
    render(<MapJob project="p1" onFinished={() => undefined} mapped />);
    fireEvent.click(screen.getByRole("button", { name: "Map again…" }));
    const ask = screen.getByRole("group", { name: "Map again from scratch?" });
    expect(ask.textContent).toContain("Your own pages, answers and saved replies stay.");
    expect(screen.queryByRole("button", { name: "Update map" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(commands.mapAgain).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Update map" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Map again…" }));
    fireEvent.click(screen.getByRole("button", { name: "Yes, map again" }));
    expect(commands.mapAgain).toHaveBeenCalledWith("p1", channels[channels.length - 1], channels[channels.length - 2]);
    expect(commands.mapProject).not.toHaveBeenCalled();
    await job({ kind: "started", job: 9, words: "mapping Demo again from scratch", total: 13 });
    expect(screen.getByText("mapping Demo again from scratch: 0 of 13")).toBeTruthy();
    await job({ kind: "finished", words: "Mapped Demo: 13 files seen." });
    fireEvent.click(screen.getByRole("button", { name: "Update map" }));
    expect(commands.mapProject).toHaveBeenCalledTimes(1);
  });

  it("offers only Map this folder for a folder never mapped", () => {
    render(<MapJob project="p1" onFinished={() => undefined} />);
    expect(screen.getByRole("button", { name: "Map this folder" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Map again…" })).toBeNull();
  });
});
