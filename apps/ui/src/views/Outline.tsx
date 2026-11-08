export type OutlineItem = { text: string; level: number; blockId: string };

/** The Working Document's outline; choosing a heading scrolls the editor to it (S164). */
export function Outline({ items, onChoose }: { items: OutlineItem[]; onChoose: (blockId: string) => void }) {
  return (
    <section className="pane-section" aria-label="Outline">
      <h3 className="pane-heading">Outline</h3>
      {items.length === 0 ? <p className="muted small">No headings yet.</p> : null}
      <ul className="outline">
        {items.map((h) => (
          <li key={h.blockId} style={{ paddingLeft: `${Math.max(0, h.level - 1) * 12}px` }}>
            <button type="button" className="outline-item" onClick={() => onChoose(h.blockId)}>
              {h.text}
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
