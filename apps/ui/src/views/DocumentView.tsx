import { useEffect, useRef } from "react";

export type DocumentViewProps = {
  title: string;
  /** The document's parsed text, or null while it is on its way. */
  text: string | null;
  /** The cited span, in characters (Unicode scalar values) of the parsed text, end exclusive. */
  start: number;
  end: number;
  /** Where the span is, as the core names it (`page 3`, `Costs!C14`); absent in a document of one page. */
  place?: string;
  onClose: () => void;
  /** Opens the document in the app's Word editor (S090), when it is a Word file. */
  onEdit?: () => void;
};

/** A document's text with the cited span marked and scrolled into view. */
export function DocumentView({ title, text, start, end, place, onClose, onEdit }: DocumentViewProps) {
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
          <p className="document-span">{place ? `${place} · characters ${start}–${end}` : `Characters ${start}–${end}`}</p>
        </div>
        <div className="document-actions">
          {onEdit ? (
            <button type="button" onClick={onEdit}>
              Edit in the app
            </button>
          ) : null}
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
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
