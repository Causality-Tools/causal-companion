import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { CitationView } from "../bindings";
import { citeName } from "./citations";
import { claimWords } from "./claimWords";

/** One claim of the document, as the margin shows it: its words, its state and its sources. */
export type MarginClaim = { key: string; text: string | null; state: string; sources: CitationView[] };

type Range = { blockId: string; start: number; length: number };
/** The editor's highlight calls the margin uses (spike S173): each claim's text marked and found again. */
export type Highlighter = {
  findMatches: (query: string, options?: { matchCase?: boolean }) => readonly Range[];
  setHighlights?: (
    name: string,
    ranges: readonly (Range & { expectedText?: string })[],
    options?: { className?: string; color?: string },
  ) => unknown;
  clearHighlights?: (name?: string) => void;
  getHighlightsAt?: (x: number, y: number) => readonly { name: string; index: number }[];
};

const SET = "cc-claims";
/** How tall a claim's card is taken to be until it is drawn and measured, and the gap kept between two. */
const CARD = 64;
const GAP = 6;

/**
 * The document's claims in its margin, beside their text (S166): each standing, "edited by you; check the
 * source" or no longer tracked, with its sources, which open over the Companion pane. Each claim's text
 * carries a highlight the editor paints, and moves with its text; a claim whose text the person changes
 * stops matching at once, and shows as edited before the save. Claims not painted on screen are listed
 * below the others. A claim whose words are in the document scrolls the editor to them when chosen (S090).
 */
export function ClaimsMargin({
  engine,
  claims,
  tick,
  page,
  onOpenCitation,
  onScrollTo,
}: {
  engine: Highlighter | null;
  claims: MarginClaim[];
  /** Rises with each change to the document, so the claims are found again. */
  tick: number;
  /** The element the pages are drawn in, whose painted marks place the cards. */
  page: HTMLElement | null;
  onOpenCitation?: (c: CitationView) => void;
  /** Scrolls the editor to a block of the document, where a chosen claim's words are. */
  onScrollTo?: (blockId: string) => void;
}) {
  const margin = useRef<HTMLElement>(null);
  const [edited, setEdited] = useState<Set<number>>(new Set());
  const [tops, setTops] = useState<Map<number, number>>(new Map());
  const owners = useRef<number[]>([]);
  // Each drawn card's own height, so a card with several sources pushes the next one down by what it takes.
  const cards = useRef(new Map<number, HTMLDivElement>());
  const [heights, setHeights] = useState<Map<number, number>>(new Map());
  useLayoutEffect(() => {
    const measured = new Map<number, number>();
    for (const [i, el] of cards.current) measured.set(i, el.offsetHeight);
    const same = measured.size === heights.size && [...measured].every(([i, h]) => heights.get(i) === h);
    if (!same) setHeights(measured);
  });

  // Mark each claim's text, and note those whose words the document no longer holds.
  useEffect(() => {
    if (!engine || typeof engine.findMatches !== "function") return;
    const ranges: (Range & { expectedText: string })[] = [];
    const owner: number[] = [];
    const missing = new Set<number>();
    claims.forEach((c, i) => {
      if (!c.text || c.state === "gone") return;
      const m = engine.findMatches(c.text, { matchCase: true })[0];
      if (!m) {
        missing.add(i);
        return;
      }
      ranges.push({ blockId: m.blockId, start: m.start, length: m.length, expectedText: c.text });
      owner.push(i);
    });
    owners.current = owner;
    setEdited(missing);
    try {
      engine.setHighlights?.(SET, ranges, { className: "cc-claim", color: "rgba(64, 120, 220, 0.12)" });
    } catch {
      // A highlight the editor refuses leaves the claims listed below, unplaced.
    }
  }, [engine, claims, tick]);
  useEffect(() => () => engine?.clearHighlights?.(SET), [engine]);

  // Place each card beside the first painted mark of its claim, again as the pages scroll.
  useEffect(() => {
    if (!engine || !page) return;
    let frame = 0;
    const place = () => {
      const box = margin.current?.getBoundingClientRect();
      if (!box) return;
      const found = new Map<number, number>();
      for (const mark of page.querySelectorAll(".cc-claim")) {
        const r = mark.getBoundingClientRect();
        const hit = engine.getHighlightsAt?.(r.x + r.width / 2, r.y + r.height / 2).find((h) => h.name === SET);
        const claim = hit ? owners.current[hit.index] : undefined;
        if (claim === undefined) continue;
        const top = r.top - box.top;
        if (!found.has(claim) || top < found.get(claim)!) found.set(claim, top);
      }
      setTops(found);
    };
    // A timer, not an animation frame: WebKit holds frames back while the window is covered.
    const soon = () => {
      window.clearTimeout(frame);
      frame = window.setTimeout(place, 50);
    };
    soon();
    page.addEventListener("scroll", soon, true);
    window.addEventListener("resize", soon);
    // The editor paints the marks after it lays out, and paints pages as they come into view.
    const painted = typeof MutationObserver === "undefined" ? null : new MutationObserver(soon);
    painted?.observe(page, { childList: true, subtree: true });
    return () => {
      window.clearTimeout(frame);
      painted?.disconnect();
      page.removeEventListener("scroll", soon, true);
      window.removeEventListener("resize", soon);
    };
  }, [engine, page, claims, tick]);

  const stateOf = (i: number) => (edited.has(i) && claims[i]!.state === "standing" ? "edited" : claims[i]!.state);
  const placed = [...tops.entries()].sort((a, b) => a[1] - b[1]);
  let floor = -Infinity;
  const at = new Map<number, number>();
  for (const [i, top] of placed) {
    const y = Math.max(top, floor);
    at.set(i, y);
    floor = y + (heights.get(i) || CARD) + GAP;
  }
  // The claims not on screen are listed under the last card, never beneath one.
  const restTop = placed.length > 0 ? Math.max(floor, 0) : 0;
  // Where a claim's words are now, found again when it is chosen: the document may have changed since.
  const show = (c: MarginClaim) => {
    if (!engine || !c.text || typeof engine.findMatches !== "function") return;
    const found = engine.findMatches(c.text, { matchCase: true })[0];
    if (found) onScrollTo?.(found.blockId);
  };
  // Beside its text a card needs only the claim's state and sources; listed below, its words too.
  const words = (c: MarginClaim, i: number, beside: boolean) => (
    <>
      <span className="claim-state">{claimWords(stateOf(i))}</span>
      {c.text && !beside ? <span className="claim-text">{c.text}</span> : null}
    </>
  );
  // A claim whose words the document holds is a button that scrolls to them, once the editor is there to
  // scroll; an edited or untracked one has nowhere to go.
  const card = (c: MarginClaim, i: number, beside: boolean) => (
    <>
      {engine && onScrollTo && c.text && c.state !== "gone" && !edited.has(i) ? (
        <button type="button" className="claim-show" title="Show in the document" onClick={() => show(c)}>
          {words(c, i, beside)}
        </button>
      ) : (
        words(c, i, beside)
      )}
      {c.sources.length > 0 ? (
        <span className="claim-sources">
          {c.sources.map((s, j) => {
            // A document cited at several passages is named once; its further passages are numbered.
            const name = citeName(s);
            const nth = c.sources.slice(0, j).filter((x) => citeName(x) === name).length;
            return (
              <button
                key={j}
                type="button"
                className="cite"
                disabled={!s.doc}
                aria-label={nth > 0 ? `${name}, passage ${nth + 1}` : undefined}
                title={!s.doc ? "This source is not in this project's documents." : nth > 0 ? `Another passage of ${name}` : undefined}
                onClick={() => onOpenCitation?.(s)}
              >
                {nth > 0 ? nth + 1 : name}
              </button>
            );
          })}
        </span>
      ) : null}
    </>
  );
  // With no claim of the app's anchored in the document, the margin takes no column from the page (S252).
  if (claims.length === 0) return null;
  return (
    <aside className="word-claims" aria-label="Claims" ref={margin}>
      {placed.map(([i]) => (
        <div
          key={claims[i]!.key}
          ref={(el) => {
            if (el) cards.current.set(i, el);
            else cards.current.delete(i);
          }}
          className={`margin-claim claim-${stateOf(i)}`}
          style={{ top: at.get(i) }}
          title={claims[i]!.text ?? undefined}
        >
          {card(claims[i]!, i, true)}
        </div>
      ))}
      {claims.some((_, i) => !tops.has(i)) ? (
        <ol className="margin-rest" aria-label="Claims not on screen" style={{ marginTop: restTop }}>
          {claims.map((c, i) =>
            tops.has(i) ? null : (
              <li key={c.key} className={`claim-${stateOf(i)}`}>
                {card(c, i, false)}
              </li>
            ),
          )}
        </ol>
      ) : null}
    </aside>
  );
}
