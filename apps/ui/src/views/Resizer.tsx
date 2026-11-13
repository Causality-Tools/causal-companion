import { useRef } from "react";

/** The least a pane may be, in px: dragged under it, the pane folds (S258). */
export const PANE_LEAST = 200;

/**
 * A pane's edge (S258). Dragged, or moved with the arrow keys, it resizes the pane: the width is handed back as it
 * moves and once when the drag ends, so the core keeps it. Double-clicked, pressed with Enter, or dragged under the
 * pane's least width, it folds the pane. `side` says which way widens the pane.
 */
export function Resizer({
  label,
  width,
  side,
  onResize,
  onDone,
  onFold,
}: {
  label: string;
  width: number;
  side: "left" | "right";
  onResize: (w: number) => void;
  onDone: (w: number) => void;
  /** Folds the pane; after a drag, with the width it had before the drag, which is the width to keep. */
  onFold?: (kept?: number) => void;
}) {
  const from = useRef<{ x: number; w: number; kept: number } | null>(null);
  const last = useRef(width);
  const edge = useRef<HTMLDivElement | null>(null);
  // The pane's width as it is drawn: narrower than the width kept while the page's margins hold it in (S252), so a
  // drag starts from what the person sees. Where nothing is laid out, the width kept.
  const drawn = () => Math.round(edge.current?.parentElement?.getBoundingClientRect().width ?? 0) || null;
  const move = (e: PointerEvent) => {
    if (!from.current) return;
    const dx = e.clientX - from.current.x;
    last.current = Math.round(from.current.w + (side === "left" ? dx : -dx));
    onResize(last.current);
  };
  const up = () => {
    const began = from.current;
    from.current = null;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    if (!began) return;
    // Dragged under the pane's least width, it folds, and keeps the width it had.
    if (onFold && last.current < PANE_LEAST) {
      onFold(began.kept);
      return;
    }
    // What is kept is the width the pane came to, which the page's room may have held short of the drag: read
    // once the last move is drawn.
    const dragged = last.current;
    const keep = () => onDone(Math.min(dragged, drawn() ?? dragged));
    if (typeof requestAnimationFrame === "function") requestAnimationFrame(keep);
    else keep();
  };
  return (
    <div
      ref={edge}
      className={`resizer resizer-${side}`}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={width}
      tabIndex={0}
      title={onFold ? "Drag to resize; double-click to fold" : undefined}
      onPointerDown={(e) => {
        const w = drawn() ?? width;
        from.current = { x: e.clientX, w, kept: width };
        last.current = w;
        window.addEventListener("pointermove", move);
        window.addEventListener("pointerup", up);
      }}
      onDoubleClick={() => onFold?.()}
      onKeyDown={(e) => {
        if (e.key === "Enter" && onFold) return onFold();
        const step = e.key === "ArrowLeft" ? -16 : e.key === "ArrowRight" ? 16 : 0;
        if (!step) return;
        const w = (drawn() ?? width) + (side === "left" ? step : -step);
        onResize(w);
        onDone(w);
      }}
    />
  );
}

/**
 * A folded pane's edge, left at the window's side (S258): clicked, dragged or pressed with Enter, it unfolds the
 * pane at the width it had.
 */
export function FoldedEdge({ label, side, onUnfold }: { label: string; side: "left" | "right"; onUnfold: () => void }) {
  return (
    <div
      className={`folded-edge folded-edge-${side}`}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      tabIndex={0}
      title="Click or drag to unfold"
      onClick={onUnfold}
      onPointerMove={(e) => {
        if (e.buttons === 1) onUnfold();
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") onUnfold();
      }}
    />
  );
}
