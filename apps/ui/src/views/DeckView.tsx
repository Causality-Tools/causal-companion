import { useEffect, useRef, useState } from "react";
import type { CitationView, DeckSlides } from "../bindings";
import { citeName } from "./citations";
import { claimWords } from "./claimWords";

export type DeckViewProps = {
  title: string;
  /** The deck's slides as the core read them, or null while they are on their way. */
  deck: DeckSlides | null;
  /** The cited passage's words, when the deck was opened from a citation. */
  passage?: string | null;
  /** Where the cited passage is, as the core names it (`slide 2`). */
  place?: string;
  onClose: () => void;
  /** A claim's source, chosen under its slide, opens at its passage. */
  onOpenCitation?: (c: CitationView) => void;
};

/**
 * A deck's slides, read only (S090): each slide's title, text, pictures, speaker notes and sources, in the
 * deck's own order, the slide that holds a cited passage marked and scrolled to. The core reads the deck; a
 * picture is drawn from the bytes it hands over, and one it cannot hand over says why. PowerPoint is one click
 * away for anything else.
 */
export function DeckView({ title, deck, passage, place, onClose, onOpenCitation }: DeckViewProps) {
  const cited = useRef<HTMLLIElement>(null);
  // Each picture file as an address the window can draw, made once for the deck and let go with it.
  const [addresses, setAddresses] = useState<string[]>([]);
  useEffect(() => {
    if (!deck || typeof URL.createObjectURL !== "function") return setAddresses([]);
    const made = deck.media.map((m) => URL.createObjectURL(new Blob([new Uint8Array(m.bytes)], { type: m.mediaType })));
    setAddresses(made);
    return () => made.forEach((a) => URL.revokeObjectURL(a));
  }, [deck]);
  useEffect(() => {
    cited.current?.scrollIntoView?.({ block: "start" });
  }, [deck]);

  return (
    <section className="document deck" aria-label={`Deck: ${title}`}>
      <header className="document-head">
        <div>
          <h2 className="document-title">{title}</h2>
          <p className="document-span">
            {deck === null
              ? "Read only"
              : `${deck.slides.length === 1 ? "1 slide" : `${deck.slides.length} slides`}, read only${
                  deck.cited ? `; the cited passage is on ${place ?? `slide ${deck.cited}`}` : ""
                }`}
          </p>
        </div>
        <div className="document-actions">
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
      </header>
      {deck === null ? (
        <p className="empty">Opening the deck…</p>
      ) : deck.slides.length === 0 ? (
        <p className="empty">This deck has no slides.</p>
      ) : (
        <ol className="deck-slides">
          {deck.slides.map((s) => {
            const name = `Slide ${s.number}${s.title ? `: ${s.title}` : ""}`;
            const here = deck.cited === s.number;
            return (
              <li key={s.number} className={here ? "deck-slide cited" : "deck-slide"} aria-label={name} ref={here ? cited : undefined}>
                <h3 className="deck-slide-title">
                  {name}
                  {s.hidden ? <span className="deck-hidden"> (hidden from the show)</span> : null}
                </h3>
                {here ? (
                  <p className="deck-cited">
                    The cited passage: <mark>{passage ?? "on this slide"}</mark>
                  </p>
                ) : null}
                {s.lines.map((line, i) => (
                  <p key={i} className={line.startsWith("|") ? "deck-line deck-row" : "deck-line"}>
                    {line}
                  </p>
                ))}
                {s.pictures.map((p, i) => {
                  const address = p.media == null ? undefined : addresses[p.media];
                  return address ? (
                    <figure key={i} className="deck-picture">
                      <img src={address} alt={p.description ?? p.name} />
                      {p.description ? <figcaption>{p.description}</figcaption> : null}
                    </figure>
                  ) : (
                    <p key={i} className="deck-left-out">
                      {`A picture, ${p.description ?? p.name}, is not shown${p.leftOut ? `: ${p.leftOut}` : ""}.`}
                    </p>
                  );
                })}
                {s.notes.length > 0 ? (
                  <section className="deck-notes" aria-label={`Notes of slide ${s.number}`}>
                    <h4>Notes</h4>
                    {s.notes.map((n, i) => (
                      <p key={i}>{n}</p>
                    ))}
                  </section>
                ) : null}
                {s.claims.length > 0 ? (
                  <section className="deck-sources" aria-label={`Sources of slide ${s.number}`}>
                    <h4>Sources</h4>
                    <ul>
                      {s.claims.map((c) => (
                        <li key={c.id} className={`claim-${c.state}`}>
                          <span className="claim-state">{claimWords(c.state)}</span>
                          {c.text ? <span className="claim-text">{c.text}</span> : null}
                          <span className="claim-sources">
                            {(c.sources ?? []).map((src, j) => (
                              <button
                                key={j}
                                type="button"
                                className="cite"
                                disabled={!src.doc || !onOpenCitation}
                                title={src.doc ? undefined : "This source is not in this project's documents."}
                                onClick={() => onOpenCitation?.(src)}
                              >
                                {citeName(src)}
                              </button>
                            ))}
                          </span>
                        </li>
                      ))}
                    </ul>
                  </section>
                ) : null}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
