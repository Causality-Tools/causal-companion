import { forceCenter, forceCollide, forceLink, forceManyBody, forceSimulation, type SimulationNodeDatum } from "d3-force";
import { useEffect, useRef, useState } from "react";
import type { CitationView, GraphEdgeView, GraphSlice } from "../bindings";
import { citeName, spanWords } from "./citations";
import type { Layout } from "./graphLayouts";

export type GraphViewProps = {
  slice: GraphSlice;
  onSelectNode: (id: string) => void;
  onSelectEdge: (id: string) => void;
  /** Opens one of a connection's evidence spans in the document view, as a citation does. */
  onOpenEvidence: (citation: CitationView) => void;
  /** The project, so the core keeps the view's choices for it (S060). */
  project?: string;
  /** The 3D view's layout, and the choice of another, when the panel holds it. */
  layout?: Layout;
  onLayout?: (layout: Layout) => void;
};

type SimNode = SimulationNodeDatum & { id: string };
type Placed = Record<string, { x: number; y: number }>;
export type GraphSelection = { node: string } | { edge: string } | null;

// Ideas ported from causality-tools' Graph Bloom (2D d3-force): the layout freezes two seconds after the slice
// changes, settles without animation under reduced motion, scales positions (never marks or labels) to fit, and
// labels the hubs. Drawn in SVG so every node and connection is a control with words.
const SIZE = 340;
const LABELLED = 8;
const KINDS = 6;

export function reducedMotion(): boolean {
  return typeof window.matchMedia !== "function" || window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

function radius(degree: number): number {
  return 5 + Math.sqrt(degree) * 1.5;
}

/** The project's graph in 2D: nodes coloured by kind, each connection carrying its reason. Read-only. */
export function GraphView({ slice, onSelectNode, onSelectEdge, onOpenEvidence }: GraphViewProps) {
  const [placed, setPlaced] = useState<Placed>({});
  const [sel, setSel] = useState<GraphSelection>(null);
  const last = useRef<Placed>({});

  useEffect(() => {
    // Start from where nodes already were, so a growing slice grows rather than jumps.
    const nodes: SimNode[] = slice.nodes.map((n) => ({ id: n.id, ...last.current[n.id] }));
    const ids = new Set(nodes.map((n) => n.id));
    const links = slice.edges.filter((e) => ids.has(e.from) && ids.has(e.to)).map((e) => ({ source: e.from, target: e.to }));
    const sim = forceSimulation(nodes)
      .force("charge", forceManyBody().strength(-140))
      .force("link", forceLink<SimNode, { source: string; target: string }>(links).id((n) => n.id).distance(56).strength(0.6))
      .force("center", forceCenter(0, 0))
      .force("collide", forceCollide(16))
      .stop();
    const snapshot = () => {
      last.current = Object.fromEntries(nodes.map((n) => [n.id, { x: n.x ?? 0, y: n.y ?? 0 }]));
      setPlaced(last.current);
    };
    if (reducedMotion()) {
      sim.tick(300);
      snapshot();
      return () => void sim.stop();
    }
    snapshot();
    sim.on("tick", snapshot).restart();
    const freeze = setTimeout(() => sim.stop(), 2000);
    return () => {
      clearTimeout(freeze);
      sim.stop();
    };
  }, [slice]);

  if (slice.nodes.length === 0) return <p className="empty graph-empty">No graph yet</p>;

  const label = Object.fromEntries(slice.nodes.map((n) => [n.id, n.label]));
  const kinds = [...new Set(slice.nodes.map((n) => n.kind))].sort();
  const edges = slice.edges.filter((e) => e.from in label && e.to in label);
  const degree: Record<string, number> = {};
  edges.forEach((e) => {
    degree[e.from] = (degree[e.from] ?? 0) + 1;
    degree[e.to] = (degree[e.to] ?? 0) + 1;
  });
  const reach = Math.max(
    1,
    ...slice.nodes.map((n) => Math.max(Math.abs(placed[n.id]?.x ?? 0), Math.abs(placed[n.id]?.y ?? 0)) + radius(degree[n.id] ?? 0)),
  );
  const fit = Math.min(1, (SIZE / 2 - 28) / reach);
  const at = (id: string) => ({ x: (placed[id]?.x ?? 0) * fit, y: (placed[id]?.y ?? 0) * fit });

  const selNode = sel && "node" in sel ? sel.node : null;
  const selEdge = sel && "edge" in sel ? edges.find((e) => e.id === sel.edge) ?? null : null;
  const touching = (e: GraphEdgeView) => selNode !== null && (e.from === selNode || e.to === selNode);
  const near = new Set(edges.filter(touching).flatMap((e) => [e.from, e.to]));
  const hubs = new Set(
    [...slice.nodes]
      .sort((a, b) => (degree[b.id] ?? 0) - (degree[a.id] ?? 0) || a.label.localeCompare(b.label))
      .slice(0, LABELLED)
      .map((n) => n.id),
  );
  const words = (e: GraphEdgeView) => `${label[e.from]} ${e.kind} ${label[e.to]}`;
  const chooseNode = (id: string) => {
    setSel({ node: id });
    onSelectNode(id);
  };
  const chooseEdge = (id: string) => {
    setSel({ edge: id });
    onSelectEdge(id);
  };
  const onKey = (go: () => void) => (e: { key: string; preventDefault: () => void }) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      go();
    }
  };

  return (
    <section className="graph" aria-label="Graph">
      <svg viewBox={`${-SIZE / 2} ${-SIZE / 2} ${SIZE} ${SIZE}`} role="group" aria-label="The project's graph">
        {edges.map((e) => {
          const a = at(e.from);
          const b = at(e.to);
          const lit = selEdge?.id === e.id || touching(e);
          return (
            <g
              key={e.id}
              className={lit ? "edge lit" : "edge"}
              role="button"
              tabIndex={0}
              aria-label={words(e)}
              onClick={() => chooseEdge(e.id)}
              onKeyDown={onKey(() => chooseEdge(e.id))}
            >
              <title>{`${words(e)}: ${e.reason}`}</title>
              <line className="edge-hit" x1={a.x} y1={a.y} x2={b.x} y2={b.y} />
              <line className="edge-line" x1={a.x} y1={a.y} x2={b.x} y2={b.y} />
            </g>
          );
        })}
        {slice.nodes.map((n) => {
          const p = at(n.id);
          const r = radius(degree[n.id] ?? 0);
          return (
            <g
              key={n.id}
              className={selNode === n.id ? "node selected" : "node"}
              transform={`translate(${p.x.toFixed(1)} ${p.y.toFixed(1)})`}
              role="button"
              tabIndex={0}
              aria-label={`${n.label}, ${n.kind}`}
              onClick={() => chooseNode(n.id)}
              onKeyDown={onKey(() => chooseNode(n.id))}
            >
              <title>{`${n.label}, ${n.kind}`}</title>
              <circle r={r} className={`kind-${kinds.indexOf(n.kind) % KINDS}`} />
              {hubs.has(n.id) || selNode === n.id || near.has(n.id) ? (
                <text x={r + 3} y={4}>
                  {n.label}
                </text>
              ) : null}
            </g>
          );
        })}
      </svg>
      <ul className="legend" aria-label="Kinds">
        {kinds.map((k, i) => (
          <li key={k}>
            <span className={`swatch kind-${i % KINDS}`} aria-hidden="true" />
            {k}
          </li>
        ))}
      </ul>
      <GraphDetail slice={slice} sel={sel} onOpenEvidence={onOpenEvidence} />
    </section>
  );
}

/** What a selection means in words: a node's connections or one connection, each with its reason and evidence. */
export function GraphDetail({
  slice,
  sel,
  onOpenEvidence,
}: {
  slice: GraphSlice;
  sel: GraphSelection;
  onOpenEvidence: (citation: CitationView) => void;
}) {
  const label = Object.fromEntries(slice.nodes.map((n) => [n.id, n.label]));
  const edges = slice.edges.filter((e) => e.from in label && e.to in label);
  const words = (e: GraphEdgeView) => `${label[e.from]} ${e.kind} ${label[e.to]}`;
  const selNode = sel && "node" in sel ? sel.node : null;
  const selEdge = sel && "edge" in sel ? edges.find((e) => e.id === sel.edge) ?? null : null;
  const touching = edges.filter((e) => selNode !== null && (e.from === selNode || e.to === selNode));
  return (
    <div className="graph-detail" aria-live="polite">
      {selNode !== null ? (
        <>
          <h3>{label[selNode]}</h3>
          <p className="muted">{slice.nodes.find((n) => n.id === selNode)?.kind}</p>
          {touching.length === 0 ? <p className="muted">No connections in this view.</p> : null}
          <ul className="connections">
            {touching.map((e) => (
              <li key={e.id}>
                <span>{words(e)}</span>
                <span className="reason">Why: {e.reason}</span>
                <Evidence edge={e} onOpen={onOpenEvidence} />
              </li>
            ))}
          </ul>
        </>
      ) : selEdge ? (
        <>
          <h3>{words(selEdge)}</h3>
          <p className="reason">Why: {selEdge.reason}</p>
          <Evidence edge={selEdge} onOpen={onOpenEvidence} />
        </>
      ) : (
        <p className="muted">Choose a node or a connection to see why it is there.</p>
      )}
    </div>
  );
}

/** A connection's evidence: each span opens its document. */
function Evidence({ edge, onOpen }: { edge: GraphEdgeView; onOpen: (c: CitationView) => void }) {
  const spans = edge.evidence ?? [];
  if (spans.length === 0) return <span className="muted">No evidence span: drawn from its reason only.</span>;
  return (
    <ul className="evidence" aria-label="Evidence">
      {spans.map((c, i) => (
        <li key={i}>
          <button type="button" className="cite" onClick={() => onOpen(c)}>
            {citeName(c)}, {spanWords(c)}
          </button>
          <q>{c.snippet}</q>
        </li>
      ))}
    </ul>
  );
}
