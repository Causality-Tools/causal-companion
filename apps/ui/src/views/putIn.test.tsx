import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { AnswerView, CitationView } from "../bindings";
import { Answer } from "./Answer";
import { ClaimsMargin } from "./ClaimsMargin";

const minutes: CitationView = { doc: "d41c", start: 412, end: 530, snippet: "", title: "board/minutes.md", number: 1 };
const answer: AnswerView = {
  run: "ask-1",
  claims: [{ text: "Cover was not confirmed in time.", citations: [minutes], supported: true }],
  caveats: [],
  verification: { verified: true, supported: 1, unsupported: 0 },
};

describe("an answer goes into the document from the Companion pane (S166)", () => {
  it("offers Insert at the cursor, and Replace <section> when the cursor is in a headed section, saying what happened", async () => {
    const put = vi.fn(() => Promise.resolve("Put in at the cursor: 1 claim, each anchored to its sources. Save to keep it."));
    render(<Answer answer={answer} onOpenCitation={() => undefined} onAskAgainInFull={() => undefined} insert={{ section: "Hosting", put }} />);
    fireEvent.click(screen.getByRole("button", { name: "Insert at the cursor" }));
    expect(put).toHaveBeenCalledWith(answer, "cursor");
    expect((await screen.findByRole("status")).textContent).toContain("Put in at the cursor: 1 claim");
    fireEvent.click(screen.getByRole("button", { name: "Replace Hosting" }));
    expect(put).toHaveBeenLastCalledWith(answer, "section");
  });

  it("has no Replace outside a headed section, and no buttons without a Working Document", () => {
    const { rerender } = render(
      <Answer answer={answer} onOpenCitation={() => undefined} onAskAgainInFull={() => undefined} insert={{ section: null, put: vi.fn() }} />,
    );
    expect(screen.getByRole("button", { name: "Insert at the cursor" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Replace/ })).toBeNull();
    rerender(<Answer answer={answer} onOpenCitation={() => undefined} onAskAgainInFull={() => undefined} />);
    expect(screen.queryByRole("button", { name: "Insert at the cursor" })).toBeNull();
  });

  it("says Click in the document first when the core's answer is that", async () => {
    render(
      <Answer
        answer={answer}
        onOpenCitation={() => undefined}
        onAskAgainInFull={() => undefined}
        insert={{ section: null, put: () => Promise.resolve("Click in the document first.") }}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Insert at the cursor" }));
    expect((await screen.findByRole("status")).textContent).toContain("Click in the document first.");
  });
});

describe("the document's claims in its margin (S166)", () => {
  const engine = (found: string[]) => ({
    findMatches: vi.fn((q: string) => (found.includes(q) ? [{ blockId: "#1", start: 0, length: q.length }] : [])),
    setHighlights: vi.fn(),
    clearHighlights: vi.fn(),
    getHighlightsAt: vi.fn(() => []),
  });

  it("names a document cited at several passages once, its further passages numbered, each opening its own", () => {
    const later = { ...minutes, start: 400, end: 460 };
    const open = vi.fn();
    render(
      <ClaimsMargin
        engine={engine([])}
        page={document.body}
        tick={0}
        onOpenCitation={open}
        claims={[{ key: "_cc_1", text: "The opening moved to May.", state: "standing", sources: [minutes, later] }]}
      />,
    );
    expect(screen.getAllByText("board/minutes.md")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "board/minutes.md, passage 2" }));
    expect(open).toHaveBeenCalledWith(later);
  });

  it("shows each claim's state and its sources, which open over the Companion pane, and marks each one's text", async () => {
    const e = engine(["The opening moved to May."]);
    const open = vi.fn();
    render(
      <ClaimsMargin
        engine={e}
        page={document.body}
        tick={0}
        onOpenCitation={open}
        claims={[
          { key: "_cc_1", text: "The opening moved to May.", state: "standing", sources: [minutes] },
          { key: "_cc_2", text: null, state: "gone", sources: [] },
        ]}
      />,
    );
    const margin = screen.getByRole("complementary", { name: "Claims" });
    expect(margin.textContent).toContain("Stands on its sources");
    expect(margin.textContent).toContain("No longer tracked");
    fireEvent.click(screen.getByRole("button", { name: "board/minutes.md" }));
    expect(open).toHaveBeenCalledWith(minutes);
    await waitFor(() =>
      expect(e.setHighlights).toHaveBeenCalledWith(
        "cc-claims",
        [{ blockId: "#1", start: 0, length: 25, expectedText: "The opening moved to May." }],
        expect.objectContaining({ className: "cc-claim" }),
      ),
    );
  });

  it("shows a claim whose words the person changed as edited, before the save", async () => {
    render(
      <ClaimsMargin
        engine={engine([])}
        page={document.body}
        tick={1}
        claims={[{ key: "_cc_1", text: "The opening moved to May.", state: "standing", sources: [minutes] }]}
      />,
    );
    expect(await screen.findByText("Edited by you; check the source")).toBeTruthy();
  });

  it("scrolls the editor to a claim's words when it is chosen, wherever they are now; an edited or untracked claim has nowhere to go (S090)", async () => {
    const e = engine(["The opening moved to May."]);
    const scrollTo = vi.fn();
    render(
      <ClaimsMargin
        engine={e}
        page={document.body}
        tick={0}
        onScrollTo={scrollTo}
        claims={[
          { key: "_cc_1", text: "The opening moved to May.", state: "standing", sources: [minutes] },
          { key: "_cc_2", text: "Cover was confirmed.", state: "standing", sources: [] },
          { key: "_cc_3", text: null, state: "gone", sources: [] },
        ]}
      />,
    );
    // The second claim's words are not in the document: it shows as edited, and is no button.
    expect(await screen.findByText("Edited by you; check the source")).toBeTruthy();
    const shown = screen.getAllByTitle("Show in the document");
    expect(shown).toHaveLength(1);
    expect(shown[0]!.textContent).toContain("The opening moved to May.");
    fireEvent.click(shown[0]!);
    expect(scrollTo).toHaveBeenLastCalledWith("#1");
    // The words moved since the margin last looked: they are found again when the claim is chosen.
    e.findMatches.mockImplementation((q: string) => [{ blockId: "#9", start: 4, length: q.length }]);
    fireEvent.click(shown[0]!);
    expect(scrollTo).toHaveBeenLastCalledWith("#9");
    // A source still opens, and choosing it does not scroll.
    fireEvent.click(screen.getByRole("button", { name: "board/minutes.md" }));
    expect(scrollTo).toHaveBeenCalledTimes(2);
  });

  it("is not a button without an editor to scroll", () => {
    render(
      <ClaimsMargin
        engine={engine(["A."])}
        page={null}
        tick={0}
        claims={[{ key: "_cc_1", text: "A.", state: "standing", sources: [] }]}
      />,
    );
    expect(screen.queryByTitle("Show in the document")).toBeNull();
  });

  it("takes no column when no claim is anchored (S252), and a source not in the project cannot be opened", () => {
    const { container, rerender } = render(<ClaimsMargin engine={engine([])} page={null} tick={0} claims={[]} />);
    expect(container.querySelector(".word-claims")).toBeNull();
    expect(container.textContent).toBe("");
    rerender(
      <ClaimsMargin
        engine={engine([])}
        page={null}
        tick={0}
        claims={[{ key: "_cc_1", text: "A.", state: "standing", sources: [{ ...minutes, doc: "", title: "elsewhere.md" }] }]}
      />,
    );
    expect((screen.getByRole("button", { name: "elsewhere.md" }) as HTMLButtonElement).disabled).toBe(true);
  });
});
