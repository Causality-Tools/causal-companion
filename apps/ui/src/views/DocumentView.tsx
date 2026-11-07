import { useEffect, useRef } from "react";
import type { PageMark } from "../bindings";

export type DocumentViewProps = {
  title: string;
  /** The document's parsed text, or null while it is on its way. */
  text: string | null;
  /** The cited span, in characters (Unicode scalar values) of the parsed text, end exclusive. */
  start: number;
  end: number;
  /** Each page's place in the text; a document of one page names no page. */
  pages?: PageMark[];
  onClose: () => void;
};

/** "Page 3 of 12 · characters 17–48" for a span on a document's page; "Characters 17–48" for one page. */
export function spanWords(start: number, end: number, pages: PageMark[] = []): string {
  const page = pages.find((p) => start >= p.start && start < p.end) ?? pages.find((p) => start === p.end);
  return pages.length > 1 && page ? `Page ${page.number} of ${pages.length} · characters ${start}–${end}` : `Characters ${start}–${end}`;
}

/** A document's text with the cited span marked and scrolled into view. */
export function DocumentView({ title, text, start, end, pages, onClose }: DocumentViewProps) {
  const mark = useRef<HTMLElement>(null);
  // Offsets count Unicode scalar values, as the core's parser does; a JavaScript string counts UTF-16 units.
  const chars = text === null ? [] : Array.from(text);
  const fits = text !== null && start >= 0 && start <= end && end <= chars.length;

  useEffect(() => {
    mark.current?.scrollIntoView?.({ block: "center" });
  }, [text, start, end]);

  return (
    <section className="document" aria-label={`Document: ${title}`}>
      <header className="document-head">
        <div>
          <h2 className="document-title">{title}</h2>
          <p className="document-span">{spanWords(start, end, pages)}</p>
        </div>
        <button type="button" onClick={onClose}>
          Close
        </button>
      </header>
      {text === null ? (
        <p className="empty">Opening the document…</p>
      ) : !fits ? (
        <p role="alert" className="failure">
          {`This span is not inside the document's text (${chars.length} characters). The document may have changed since it was cited.`}
        </p>
      ) : (
        <p className="document-text">
          {chars.slice(0, start).join("")}
          <mark ref={mark}>{chars.slice(start, end).join("")}</mark>
          {chars.slice(end).join("")}
        </p>
      )}
    </section>
  );
}
