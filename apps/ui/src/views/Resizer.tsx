import { useRef } from "react";

/**
 * A pane's edge, dragged to resize it; the width is handed back as it moves and once when the drag ends, so the
 * core keeps it. `side` says which way widens the pane.
 */
export function Resizer({
  label,
  width,
  side,
  onResize,
  onDone,
}: {
  label: string;
  width: number;
  side: "left" | "right";
  onResize: (w: number) => void;
  onDone: (w: number) => void;
}) {
  const from = useRef<{ x: number; w: number } | null>(null);
  const last = useRef(width);
  const move = (e: PointerEvent) => {
    if (!from.current) return;
    const dx = e.clientX - from.current.x;
    last.current = Math.round(from.current.w + (side === "left" ? dx : -dx));
    onResize(last.current);
  };
  const up = () => {
    from.current = null;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    onDone(last.current);
  };
  return (
    <div
      className={`resizer resizer-${side}`}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={width}
      tabIndex={0}
      onPointerDown={(e) => {
        from.current = { x: e.clientX, w: width };
        last.current = width;
        window.addEventListener("pointermove", move);
        window.addEventListener("pointerup", up);
      }}
      onKeyDown={(e) => {
        const step = e.key === "ArrowLeft" ? -16 : e.key === "ArrowRight" ? 16 : 0;
        if (!step) return;
        const w = width + (side === "left" ? step : -step);
        onResize(w);
        onDone(w);
      }}
    />
  );
}
