// The glass panels over the 3D graph's stage (S294, ADR 0115): the controls, the counts, the kinds with their
// colours, and the chosen thing's card. Plain React over the canvas, so every one is read and reached as words.
import { useState } from "react";
import type { CitationView, GraphEdgeView, GraphSlice } from "../bindings";
import { kindColour } from "../tokens";
import { citeName, spanWords } from "./citations";
import { LAYOUTS, type Layout } from "./graphLayouts";
import { connectionsOf, countWords, drawnEdges, kindWords, relationWords, type Chosen, type Connection } from "./stageGraph";

/** The view, the layout and the camera, in one bar. */
export function StageControls({
  layout,
  onLayout,
  onMode,
  work = false,
  onFit,
  onNearer,
  onFurther,
}: {
  layout: Layout;
  onLayout?: (layout: Layout) => void;
  /** Leaves 3D for another view; `work` says the work view is one of them. */
  onMode?: (mode: "2d" | "work") => void;
  work?: boolean;
  onFit: () => void;
  onNearer: () => void;
  onFurther: () => void;
}) {
  return (
    <div className="graph-stage-controls stage-glass">
      {onMode ? (
        <div className="graph-stage-group" role="group" aria-label="Graph view">
          <button type="button" className="stage-button" aria-pressed={false} onClick={() => onMode("2d")}>
            2D
          </button>
          <button type="button" className="stage-button" aria-pressed={true}>
            3D
          </button>
          {work ? (
            <button type="button" className="stage-button" aria-pressed={false} onClick={() => onMode("work")}>
              Work
            </button>
          ) : null}
        </div>
      ) : null}
      <div className="graph-stage-group" role="group" aria-label="Layout">
        {LAYOUTS.map((l) => (
          <button key={l.key} type="button" className="stage-button" aria-pressed={layout === l.key} onClick={() => onLayout?.(l.key)}>
            {l.words}
          </button>
        ))}
      </div>
      <div className="graph-stage-group" role="group" aria-label="Camera">
        <button type="button" className="stage-button" onClick={onFit}>
          Fit
        </button>
        <button type="button" className="stage-button" onClick={onNearer}>
          Nearer
        </button>
        <button type="button" className="stage-button" onClick={onFurther}>
          Further
        </button>
      </div>
    </div>
  );
}

/** How many things and links the stage draws, and how many things it does not when there are more than it draws. */
export function StageCounts({ things, links, hidden = 0 }: { things: number; links: number; hidden?: number }) {
  return (
    <div className="graph-stage-counts stage-glass" role="group" aria-label="Drawn">
      <p className="stage-eyebrow">Drawn</p>
      <p className="stage-mono stage-strong">{countWords(things, "thing", "things")}</p>
      <p className="stage-mono stage-strong">{countWords(links, "link", "links")}</p>
      {hidden > 0 ? <p className="stage-mono">{`${hidden.toLocaleString("en-GB")} more not shown`}</p> : null}
    </div>
  );
}

/**
 * The kinds on the stage, each with its colour and how many things it has. On a small stage (S304) the panel folds
 * to a button, so the graph keeps its room, and opens over the stage when asked.
 */
export function StageKinds({ kinds, causes = 0, folded = false }: { kinds: { kind: string; count: number }[]; causes?: number; folded?: boolean }) {
  const [open, setOpen] = useState(false);
  if (folded && !open)
    return (
      <button type="button" className="graph-stage-kinds-fold stage-glass stage-button" aria-expanded={false} onClick={() => setOpen(true)}>
        <span className="stage-dots" aria-hidden="true">
          {kinds.slice(0, 4).map((k) => (
            <span key={k.kind} className="stage-dot" style={{ background: kindColour(k.kind) }} />
          ))}
        </span>
        Kinds
      </button>
    );
  return (
    <div className="graph-stage-kinds stage-glass">
      {folded ? (
        <button type="button" className="stage-eyebrow graph-stage-kinds-close" aria-expanded={true} onClick={() => setOpen(false)}>
          Kinds
        </button>
      ) : (
        <p className="stage-eyebrow">Kinds</p>
      )}
      <ul aria-label="Kinds">
        {kinds.map((k) => (
          <li key={k.kind}>
            <span className="stage-dot" style={{ background: kindColour(k.kind) }} aria-hidden="true" />
            <span className="graph-stage-kind">{kindWords(k.kind)}</span>
            <span className="stage-mono stage-quiet">{k.count}</span>
          </li>
        ))}
        {causes > 0 ? (
          <li>
            <span className="stage-cause" aria-hidden="true" />
            <span className="graph-stage-kind">Cause</span>
            <span className="stage-mono stage-quiet">{causes}</span>
          </li>
        ) : null}
      </ul>
    </div>
  );
}

/**
 * The chosen thing's card: its connections out and in, each with its reason and the evidence that opens the
 * document; or the chosen link, said in words. Nothing while nothing is chosen.
 */
export function StageCard({
  slice,
  chosen,
  onChoose,
  onLetGo,
  onOpenEvidence,
  onOpenNodePage,
}: {
  slice: GraphSlice;
  chosen: Chosen;
  /** Chooses the thing at a connection's other end. */
  onChoose: (node: string) => void;
  onLetGo: () => void;
  onOpenEvidence: (citation: CitationView) => void;
  onOpenNodePage?: (node: string, label: string) => void;
}) {
  if (!chosen) return null;
  const letGo = (
    <button type="button" className="stage-button graph-stage-letgo" onClick={onLetGo}>
      Let go
    </button>
  );
  if ("edge" in chosen) {
    const edge = drawnEdges(slice).find((e) => e.id === chosen.edge);
    if (!edge) return null;
    const name = (id: string) => slice.nodes.find((n) => n.id === id)?.label ?? "";
    return (
      <article className="graph-stage-card stage-glass lit stage-enter" aria-live="polite" aria-label="The chosen link">
        <header>
          <div>
            <p className="stage-eyebrow">Link</p>
            <h3 className="stage-title">{`${name(edge.from)} ${relationWords(edge.kind)} ${name(edge.to)}`}</h3>
          </div>
          {letGo}
        </header>
        <p className="graph-stage-why">Why: {edge.reason}</p>
        <Evidence edge={edge} onOpen={onOpenEvidence} />
      </article>
    );
  }
  const node = slice.nodes.find((n) => n.id === chosen.node);
  if (!node) return null;
  const { out, into } = connectionsOf(slice, node.id);
  const list = (title: string, rows: Connection[], going: boolean) =>
    rows.length === 0 ? null : (
      <section aria-label={title}>
        <p className="stage-eyebrow">{`${title} (${rows.length})`}</p>
        <ul className="graph-stage-connections">
          {rows.map(({ edge, other }) => (
            <li key={edge.id}>
              <p className="graph-stage-relation">
                {going ? <span className="stage-mono">{relationWords(edge.kind)}</span> : null}
                <button type="button" className="graph-stage-other" onClick={() => onChoose(other.id)}>
                  <span className="stage-dot" style={{ background: kindColour(other.kind) }} aria-hidden="true" />
                  {other.label}
                </button>
                {going ? null : <span className="stage-mono">{relationWords(edge.kind)}</span>}
              </p>
              <p className="graph-stage-why">Why: {edge.reason}</p>
              <Evidence edge={edge} onOpen={onOpenEvidence} />
            </li>
          ))}
        </ul>
      </section>
    );
  return (
    <article className="graph-stage-card stage-glass lit stage-enter" aria-live="polite" aria-label="The chosen thing">
      <header>
        <div>
          <p className="stage-eyebrow">
            <span className="stage-dot" style={{ background: kindColour(node.kind) }} aria-hidden="true" />
            {kindWords(node.kind)}
          </p>
          <h3 className="stage-title">{node.label}</h3>
        </div>
        {letGo}
      </header>
      {onOpenNodePage ? (
        <button type="button" className="stage-button" onClick={() => onOpenNodePage(node.id, node.label)}>
          Its Wiki page
        </button>
      ) : null}
      {out.length + into.length === 0 ? <p className="stage-quiet">No connections in this view.</p> : null}
      {list("Out", out, true)}
      {list("In", into, false)}
    </article>
  );
}

/** A connection's evidence: each span opens its document. */
function Evidence({ edge, onOpen }: { edge: GraphEdgeView; onOpen: (c: CitationView) => void }) {
  const spans = edge.evidence ?? [];
  if (spans.length === 0) return <p className="stage-quiet">No evidence span: drawn from its reason only.</p>;
  return (
    <ul className="graph-stage-evidence" aria-label="Evidence">
      {spans.map((c, i) => (
        <li key={i}>
          <button type="button" className="graph-stage-cite stage-mono" onClick={() => onOpen(c)}>
            {citeName(c)}, {spanWords(c)}
          </button>
          <q>{c.snippet}</q>
        </li>
      ))}
    </ul>
  );
}
