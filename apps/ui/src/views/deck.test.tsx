import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../bindings", () => ({
  commands: {
    documentText: vi.fn(),
    deckSlides: vi.fn(),
  },
}));

import { commands, type CitationView, type DeckSlides } from "../bindings";
import { DeckView } from "./DeckView";
import { ProjectDocument } from "./ProjectDocument";

const c = commands as unknown as Record<string, ReturnType<typeof vi.fn>>;

const plan: CitationView = { doc: "d-plan", start: 12, end: 48, snippet: "", title: "01-exhibition-plan.md" };
const deck: DeckSlides = {
  name: "update.pptx",
  cited: 2,
  media: [{ mediaType: "image/png", bytes: [137, 80, 78, 71] }],
  slides: [
    { number: 1, hidden: false, title: "Opening update", lines: [], notes: [], pictures: [], claims: [] },
    {
      number: 2,
      hidden: false,
      title: "Where we are",
      lines: ["The opening moved to May.", "| Item | Cost |", "|---|---|", "| Cases | 920 |"],
      notes: ["Say who decided.", "Sources:", "The opening moved to May. (01-exhibition-plan.md, characters 12 to 48)"],
      pictures: [
        { name: "image1.png", description: "The delivery note, signed", media: 0, leftOut: null },
        { name: "image1.png", description: null, media: 0, leftOut: null },
        { name: "chart.emf", description: null, media: null, leftOut: "the app does not show this kind of picture (image/x-emf)" },
      ],
      claims: [
        { id: "c1", state: "standing", text: "The opening moved to May.", bookmark: "", sources: [plan] },
        { id: "c2", state: "edited", text: null, bookmark: "", sources: [{ ...plan, doc: "", title: "elsewhere.md" }] },
      ],
    },
    { number: 3, hidden: true, title: null, lines: ["An idea set aside."], notes: [], pictures: [], claims: [] },
  ],
};

// The picture addresses are stubbed for the whole file, never deleted between tests: jsdom's URL sits on
// Node's, whose own createObjectURL refuses jsdom's Blob, so an effect landing between tests would throw.
const made: Blob[] = [];
const revoked: string[] = [];
const real = { create: URL.createObjectURL, revoke: URL.revokeObjectURL };
beforeAll(() => {
  URL.createObjectURL = vi.fn((b: Blob) => `blob:picture-${made.push(b)}`) as never;
  URL.revokeObjectURL = vi.fn((a: string) => void revoked.push(a)) as never;
});
beforeEach(() => {
  vi.clearAllMocks();
  made.length = 0;
  revoked.length = 0;
});
afterAll(() => {
  URL.createObjectURL = real.create;
  URL.revokeObjectURL = real.revoke;
});

describe("a deck's slides (S090)", () => {
  it("shows each slide's text, notes and sources in the deck's order, a hidden slide saying so", () => {
    const open = vi.fn();
    render(<DeckView title="update.pptx" deck={deck} passage="The opening moved to May." place="slide 2" onClose={() => {}} onOpenCitation={open} />);
    expect(screen.getByRole("region", { name: "Deck: update.pptx" })).toBeTruthy();
    expect(screen.getByText("3 slides, read only; the cited passage is on slide 2")).toBeTruthy();
    const slides = screen.getAllByRole("listitem").filter((li) => li.className.startsWith("deck-slide"));
    expect(slides.map((li) => li.getAttribute("aria-label"))).toEqual(["Slide 1: Opening update", "Slide 2: Where we are", "Slide 3"]);
    expect(slides[2]!.textContent).toContain("(hidden from the show)");
    expect(slides[2]!.textContent).toContain("An idea set aside.");

    const second = within(slides[1]!);
    expect(second.getAllByText("The opening moved to May.").length).toBeGreaterThan(1);
    expect(second.getByText("| Cases | 920 |").className).toContain("deck-row");
    const notes = second.getByRole("region", { name: "Notes of slide 2" });
    expect(notes.textContent).toContain("Say who decided.");
    expect(notes.textContent).toContain("(01-exhibition-plan.md, characters 12 to 48)");

    // Its sources: each claim as it stands, a source of the project opening at its passage.
    const sources = second.getByRole("region", { name: "Sources of slide 2" });
    expect(sources.textContent).toContain("Stands on its sources");
    expect(sources.textContent).toContain("Edited by you; check the source");
    fireEvent.click(within(sources).getByRole("button", { name: "01-exhibition-plan.md" }));
    expect(open).toHaveBeenCalledWith(plan);
    expect((within(sources).getByRole("button", { name: "elsewhere.md" }) as HTMLButtonElement).disabled).toBe(true);
    // A slide with neither has no empty headings.
    expect(within(slides[0]!).queryByText("Notes")).toBeNull();
    expect(within(slides[0]!).queryByText("Sources")).toBeNull();
  });

  it("marks the slide that holds the cited passage, with its words, and scrolls to it", () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    render(<DeckView title="update.pptx" deck={deck} passage="The opening moved to May." onClose={() => {}} />);
    const cited = screen.getByRole("listitem", { name: "Slide 2: Where we are" });
    expect(cited.className).toContain("cited");
    expect(within(cited).getByText("The opening moved to May.", { selector: "mark" })).toBeTruthy();
    expect(scrolled).toHaveBeenCalledTimes(1);
    expect(scrolled.mock.instances[0]).toBe(cited);
    expect(screen.getByRole("listitem", { name: "Slide 1: Opening update" }).className).not.toContain("cited");
  });

  it("draws each picture from the bytes the core handed over, once for the deck, and says why one is not shown", () => {
    const { unmount } = render(<DeckView title="update.pptx" deck={deck} onClose={() => {}} />);
    expect(made).toHaveLength(1);
    expect(made[0]!.type).toBe("image/png");
    expect(made[0]!.size).toBe(4);
    const pictures = screen.getAllByRole("img") as HTMLImageElement[];
    expect(pictures.map((p) => [p.getAttribute("src"), p.alt])).toEqual([
      ["blob:picture-1", "The delivery note, signed"],
      ["blob:picture-1", "image1.png"],
    ]);
    expect(screen.getByText("A picture, chart.emf, is not shown: the app does not show this kind of picture (image/x-emf).")).toBeTruthy();
    unmount();
    expect(revoked).toEqual(["blob:picture-1"]);
  });

  it("says it is opening, and when a deck has no slides", () => {
    const { rerender } = render(<DeckView title="update.pptx" deck={null} onClose={() => {}} />);
    expect(screen.getByText("Opening the deck…")).toBeTruthy();
    rerender(<DeckView title="update.pptx" deck={{ name: "update.pptx", cited: null, media: [], slides: [] }} onClose={() => {}} />);
    expect(screen.getByText("This deck has no slides.")).toBeTruthy();
    expect(screen.getByText("0 slides, read only")).toBeTruthy();
  });
});

describe("a cited deck opens as its slides (S090)", () => {
  const text = "## Slide 1: Opening update\n\n## Slide 2: Where we are\nThe opening moved to May.";
  const at = text.indexOf("The opening");
  const cited = { doc: "d-deck", start: at, end: at + 25, snippet: "", title: "update.pptx", place: "slide 2" } as CitationView;

  it("asks the core for the deck's slides at the cited passage and shows them, a source opening in its turn", async () => {
    c.documentText.mockResolvedValue({ status: "ok", data: { title: "update.pptx", text, pages: [] } });
    c.deckSlides.mockResolvedValue({ status: "ok", data: deck });
    const open = vi.fn();
    render(<ProjectDocument project="p1" citation={cited} onClose={() => {}} onOpenCitation={open} />);
    const slide = await screen.findByRole("listitem", { name: "Slide 2: Where we are" });
    expect(c.deckSlides).toHaveBeenCalledWith("p1", "d-deck", at);
    expect(within(slide).getByText("The opening moved to May.", { selector: "mark" })).toBeTruthy();
    expect(screen.queryByText("Edit in the app")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "01-exhibition-plan.md" }));
    expect(open).toHaveBeenCalledWith(plan);
  });

  it("opens a deck with no span at no slide, and any other document as its text", async () => {
    c.documentText.mockResolvedValue({ status: "ok", data: { title: "update.pptx", text, pages: [] } });
    c.deckSlides.mockResolvedValue({ status: "ok", data: { ...deck, cited: null } });
    const { unmount } = render(<ProjectDocument project="p1" citation={{ ...cited, start: 0, end: 0 }} onClose={() => {}} />);
    await screen.findByRole("listitem", { name: "Slide 2: Where we are" });
    expect(c.deckSlides).toHaveBeenCalledWith("p1", "d-deck", null);
    expect(screen.getByText("3 slides, read only")).toBeTruthy();
    unmount();

    c.deckSlides.mockClear();
    c.documentText.mockResolvedValue({ status: "ok", data: { title: "notes/minutes.md", text: "Some words here.", pages: [] } });
    render(<ProjectDocument project="p1" citation={{ ...cited, title: "notes/minutes.md", start: 0, end: 4 }} onClose={() => {}} />);
    expect(await screen.findByText("Some", { selector: "mark" })).toBeTruthy();
    expect(c.deckSlides).not.toHaveBeenCalled();
  });

  it("shows the deck's text, saying why, when its slides cannot be read", async () => {
    c.documentText.mockResolvedValue({ status: "ok", data: { title: "update.pptx", text, pages: [] } });
    c.deckSlides.mockResolvedValue({
      status: "error",
      error: { code: "app/document-gone", problem: "app/document-gone", message: "update.pptx is not in its folder any more.", nextStep: "Map the project again." },
    });
    render(<ProjectDocument project="p1" citation={cited} onClose={() => {}} />);
    expect(await screen.findByText(/update\.pptx is not in its folder any more\./)).toBeTruthy();
    await waitFor(() => expect(screen.getByText("The opening moved to May.", { selector: "mark" })).toBeTruthy());
    expect(screen.queryByRole("region", { name: "Deck: update.pptx" })).toBeNull();
  });
});
