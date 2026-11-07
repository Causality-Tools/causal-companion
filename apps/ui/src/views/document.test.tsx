import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { verifiedAnswer } from "../fixtures/turns";
import { DocumentView, spanWords } from "./DocumentView";
import { HowMade } from "./HowMade";

// "𝄞" is one character (one Unicode scalar value) but two UTF-16 units, so slicing by units would be one off.
const text = "Le café 𝄞 ferma. Then the opening moved to June. After that, nothing.";

describe("a cited document", () => {
  it("shows its text with the span marked, counting characters as the core does", () => {
    render(<DocumentView title="Note, May.txt" text={text} start={17} end={48} onClose={vi.fn()} />);
    expect(screen.getByText("Note, May.txt")).toBeTruthy();
    expect(screen.getByText("Characters 17–48")).toBeTruthy();
    const mark = document.querySelector("mark");
    expect(mark?.textContent).toBe("Then the opening moved to June.");
    expect(screen.getByRole("region", { name: "Document: Note, May.txt" }).textContent).toContain("Le café 𝄞 ferma. ");
  });

  it("names the cited span's page in a document of pages", () => {
    const pages = [
      { number: 1, start: 0, end: 16 },
      { number: 2, start: 18, end: 48 },
      { number: 3, start: 50, end: 69 },
    ];
    render(<DocumentView title="Terms.pdf" text={text} start={26} end={48} pages={pages} onClose={vi.fn()} />);
    expect(screen.getByText("Page 2 of 3 · characters 26–48")).toBeTruthy();
    expect(spanWords(0, 5, pages)).toBe("Page 1 of 3 · characters 0–5");
    expect(spanWords(69, 69, pages)).toBe("Page 3 of 3 · characters 69–69");
    expect(spanWords(3, 9, [{ number: 1, start: 0, end: 69 }])).toBe("Characters 3–9");
    expect(spanWords(3, 9)).toBe("Characters 3–9");
  });

  it("closes on the person's word", () => {
    const onClose = vi.fn();
    render(<DocumentView title="Note, May.txt" text={text} start={0} end={2} onClose={onClose} />);
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("says it is opening while the text is on its way", () => {
    render(<DocumentView title="Note, May.txt" text={null} start={17} end={48} onClose={vi.fn()} />);
    expect(screen.getByText("Opening the document…")).toBeTruthy();
  });

  it("says so when the span is not inside the text, never marking the wrong words", () => {
    render(<DocumentView title="Note, May.txt" text="café" start={2} end={9} onClose={vi.fn()} />);
    expect(screen.getByRole("alert").textContent).toBe(
      "This span is not inside the document's text (4 characters). The document may have changed since it was cited.",
    );
    expect(document.querySelector("mark")).toBeNull();
  });

  it("opens from a source in How this answer was made", () => {
    const onOpen = vi.fn();
    render(<HowMade answer={verifiedAnswer} frames={[]} onOpenCitation={onOpen} onAskAgainInFull={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "[2] Email from the Director, 14 March.eml, characters 88 to 141" }));
    expect(onOpen).toHaveBeenCalledWith(verifiedAnswer.claims[1].citations[0]);
  });
});
