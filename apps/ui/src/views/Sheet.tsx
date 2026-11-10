import { useEffect, type ReactNode } from "react";

/**
 * A sheet over the window, as a Mac app shows one: Escape closes it. A sheet given no `onClose` has no Close
 * button and Escape does nothing: it is put away only by a button of its own, as the recovery code's is.
 */
export function Sheet({ title, onClose, children }: { title: string; onClose?: () => void; children: ReactNode }) {
  useEffect(() => {
    if (!onClose) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  return (
    <div className="sheet-backdrop">
      <section className="sheet" role="dialog" aria-modal="true" aria-label={title}>
        <header className="sheet-head">
          <h2>{title}</h2>
          {onClose ? (
            <button type="button" className="sheet-close" onClick={onClose} aria-label={`Close ${title}`}>
              Close
            </button>
          ) : null}
        </header>
        <div className="sheet-body">{children}</div>
      </section>
    </div>
  );
}
