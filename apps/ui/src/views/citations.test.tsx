import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { AnswerView, CitationView, GraphSlice } from "../bindings";
import { Answer } from "./Answer";
import { GraphView } from "./GraphView";
import { HowMade } from "./HowMade";

// The core numbers each span once across the answer and names its document; the window shows both.
const minutes: CitationView = {
  doc: "d41c",
  start: 412,
  end: 530,
  snippet: "the insurer could not confirm cover",
  title: "board/minutes-14-march.md",
  number: 1,
};
const email: CitationView = { doc: "9e07", start: 88, end: 135, snippet: "I have decided", title: "mail/director.eml", number: 2 };
const answer: AnswerView = {
  claims: [
    { text: "Cover was not confirmed in time.", citations: [minutes], supported: true },
    { text: "So the Director moved the opening.", citations: [email, minutes], supported: true },
  ],
  caveats: [],
  verification: { verified: true, supported: 2, unsupported: 0 },
};

describe("citations as the core numbers and names them", () => {
  it("keeps one number per span across claims and shows the document's title", () => {
    render(<Answer answer={answer} onOpenCitation={vi.fn()} onAskAgainInFull={vi.fn()} />);
    const markers = screen.getAllByRole("button", { name: "Source 1: board/minutes-14-march.md" });
    expect(markers.map((m) => m.textContent)).toEqual(["[1]", "[1]"]);
    expect(screen.getByRole("button", { name: "Source 2: mail/director.eml" }).textContent).toBe("[2]");
    expect(screen.queryByText(/d41c/)).toBeNull();
  });

  it("names a workbook's cell and a PDF's page where the core gives a place", () => {
    const cell: CitationView = { doc: "x1", start: 140, end: 146, snippet: "1525.5", title: "costs.xlsx", number: 1, place: "'Cost model'!C5" };
    const page: CitationView = { doc: "p1", start: 120, end: 160, snippet: "The review closes", title: "terms.pdf", number: 2, place: "page 3" };
    const placed: AnswerView = { ...answer, claims: [{ text: "The total is 1525.5, due by the review.", citations: [cell, page], supported: true }] };
    render(<HowMade answer={placed} frames={[]} onOpenCitation={vi.fn()} onAskAgainInFull={vi.fn()} />);
    expect(screen.getByText("[1] costs.xlsx, 'Cost model'!C5")).toBeTruthy();
    expect(screen.getByText("[2] terms.pdf, page 3")).toBeTruthy();
  });

  it("titles the sources in How this answer was made", () => {
    render(<HowMade answer={answer} frames={[]} onOpenCitation={vi.fn()} onAskAgainInFull={vi.fn()} />);
    expect(screen.getAllByText("[1] board/minutes-14-march.md, characters 412 to 530")).toHaveLength(2);
    expect(screen.getByText("[2] mail/director.eml, characters 88 to 135")).toBeTruthy();
  });

  it("says which source the support check found, in the answer and in How this answer was made", () => {
    const found: CitationView = { ...email, number: 3, found: true };
    const checked: AnswerView = { ...answer, claims: [{ text: "So the Director moved the opening.", citations: [email, found], supported: true }] };
    render(<Answer answer={checked} onOpenCitation={vi.fn()} onAskAgainInFull={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Source 3: mail/director.eml, found by the support check" }).textContent).toBe("[3]");
    expect(screen.getByRole("button", { name: "Source 2: mail/director.eml" })).toBeTruthy();
    render(<HowMade answer={checked} frames={[]} onOpenCitation={vi.fn()} onAskAgainInFull={vi.fn()} />);
    expect(screen.getByText("[3] mail/director.eml, characters 88 to 135, found by the support check")).toBeTruthy();
  });

  it("falls back to its own numbering and the document id when the core sends neither", () => {
    const bare: AnswerView = { ...answer, claims: [{ text: "One.", citations: [{ doc: "d41c", start: 0, end: 3, snippet: "One" }], supported: true }] };
    render(<Answer answer={bare} onOpenCitation={vi.fn()} onAskAgainInFull={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Source 1: d41c" }).textContent).toBe("[1]");
  });

  it("titles a connection's evidence in the graph", () => {
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    const slice: GraphSlice = {
      nodes: [
        { id: "n1", label: "The Director", kind: "person" },
        { id: "n2", label: "Opening postponed", kind: "event" },
      ],
      edges: [{ id: "e1", from: "n1", to: "n2", kind: "decided", reason: "her email says so", evidence: [email] }],
    };
    render(<GraphView slice={slice} onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "The Director decided Opening postponed" }));
    const detail = screen.getByRole("list", { name: "Evidence" });
    expect(within(detail).getByRole("button", { name: "mail/director.eml, characters 88 to 135" })).toBeTruthy();
    vi.unstubAllGlobals();
  });
});
