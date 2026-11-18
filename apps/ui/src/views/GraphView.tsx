import { forceCenter, forceCollide, forceLink, forceManyBody, forceSimulation, type SimulationNodeDatum } from "d3-force";
import { useEffect, useMemo, useRef, useState } from "react";
import type { CitationView, GraphEdgeView, GraphSlice, WorkEdgeView, WorkGraphView } from "../bindings";
import { kindColour } from "../tokens";
import { citeName, spanWords } from "./citations";
import type { Layout } from "./graphLayouts";
import { kindWords } from "./stageGraph";
import { WorkDetail, workEdgeWords, WORK_KIND } from "./WorkDetail";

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
  /**
   * The work view (S061): the agent's steps, actions, approvals, decisions and outcomes, drawn in their own style over
   * the map with their edges, `USED` landing on what they used. None draws the map alone.
   */
  work?: WorkGraphView | null;
  /** Opens a step's place in its turn's step list, by its run and its number there (S061). */
  onOpenStep?: (run: string, step: number) => void;
  /** Opens the Wiki page of a node's thing, by the node's id and its label (S062). */
  onOpenNodePage?: (node: string, label: string) => void;
  /** How many things the project holds that are not drawn, when it holds more than a view draws (S295). */
  hidden?: number;
  /** A map is storing things and links now: the view grows with it (S295). */
  growing?: boolean;
};

type SimNode = SimulationNodeDatum & { id: string };
type Placed = Record<string, { x: number; y: number }>;
export type GraphSelection = { node: string } | { edge: string } | { work: string } | { workEdge: string } | null;

// Ideas ported from causality-tools' Graph Bloom (2D d3-force): the layout freezes two seconds after the slice
// changes, settles without animation under reduced motion, scales positions (never marks or labels) to fit, and
// labels the hubs. Drawn in SVG so every node and connection is a control with words.
const SIZE = 340;
const LABELLED = 8;

export function reducedMotion(): boolean {
  return typeof window.matchMedia !== "function" || window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

function radius(degree: number): number {
  return 5 + Math.sqrt(degree) * 1.5;
}

/** The map with what the work view adds to it: the things and links the steps used, each once. */
function withUsed(slice: GraphSlice, work: WorkGraphView | null | undefined): GraphSlice {
  if (!work) return slice;
  const nodes = new Set(slice.nodes.map((n) => n.id));
  const edges = new Set(slice.edges.map((e) => e.id));
  return {
    nodes: [...slice.nodes, ...work.used.nodes.filter((n) => !nodes.has(n.id))],
    edges: [...slice.edges, ...work.used.edges.filter((e) => !edges.has(e.id))],
  };
}

/**
 * Where the layout starts each thing from: where it was, or for a thing just stored, beside a neighbour already
 * placed, or at the centre with none (S295). Under reduced motion a thing that has a place is held at it, so a
 * new one appears in place and nothing else moves.
 */
export function startPlaces(ids: string[], edges: { from: string; to: string }[], last: Placed, still: boolean): SimNode[] {
  const beside = (id: string) => {
    for (const e of edges) {
      const other = e.from === id ? e.to : e.to === id ? e.from : null;
      if (other !== null && last[other]) return last[other];
    }
    return Object.keys(last).length > 0 ? { x: 0, y: 0 } : null;
  };
  return ids.map((id, i) => {
    const was = last[id];
    if (was) return still ? { id, ...was, fx: was.x, fy: was.y } : { id, ...was };
    const near = beside(id);
    // A few pixels off, each its own way, so two things stored together do not start on one spot.
    return near ? { id, x: near.x + 6 * Math.cos(i * 2.4), y: near.y + 6 * Math.sin(i * 2.4) } : { id };
  });
}

/** The project's graph in 2D: nodes coloured by kind, each connection carrying its reason. Read-only. */
export function GraphView({ slice: map, onSelectNode, onSelectEdge, onOpenEvidence, work, onOpenStep, onOpenNodePage, hidden = 0 }: GraphViewProps) {
  const [placed, setPlaced] = useState<Placed>({});
  const [sel, setSel] = useState<GraphSelection>(null);
  const last = useRef<Placed>({});
  const slice = useMemo(() => withUsed(map, work), [map, work]);
  const steps = useMemo(() => work?.nodes ?? [], [work]);

  useEffect(() => {
    // Start from where nodes already were, and a new one beside a neighbour, so a growing graph grows rather
    // than jumps (S295).
    const nodes = startPlaces([...slice.nodes, ...steps].map((n) => n.id), slice.edges, last.current, reducedMotion());
    const ids = new Set(nodes.map((n) => n.id));
    const ends = Object.fromEntries(slice.edges.map((e) => [e.id, e.to]));
    // A work edge pulls on what it lands on; one landing on a link pulls on that link's far end.
    const pulls = (work?.edges ?? [])
      .map((e) => ({ source: e.from, target: e.to == null ? "" : ids.has(e.to) ? e.to : ends[e.to] ?? "" }))
      .filter((l) => ids.has(l.source) && ids.has(l.target));
    const links = [
      ...slice.edges.filter((e) => ids.has(e.from) && ids.has(e.to)).map((e) => ({ source: e.from, target: e.to })),
      ...pulls,
    ];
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
  }, [slice, steps, work]);

  if (slice.nodes.length === 0 && steps.length === 0) return <p className="empty graph-empty">No graph yet</p>;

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
    ...[...slice.nodes, ...steps].map(
      (n) => Math.max(Math.abs(placed[n.id]?.x ?? 0), Math.abs(placed[n.id]?.y ?? 0)) + radius(degree[n.id] ?? 0),
    ),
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
  // Where a work edge lands: a work node or a thing at its place, a link at its middle; none when it is drawn nowhere.
  const byId = Object.fromEntries(edges.map((e) => [e.id, e]));
  const stepIds = new Set(steps.map((n) => n.id));
  const landing = (e: WorkEdgeView): { x: number; y: number } | null => {
    if (e.to == null) return null;
    if (stepIds.has(e.to) || e.to in label) return at(e.to);
    const link = byId[e.to];
    if (!link) return null;
    const a = at(link.from);
    const b = at(link.to);
    return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
  };
  const workEdges = (work?.edges ?? []).filter((e) => stepIds.has(e.from));
  const selWork = sel && "work" in sel ? sel.work : null;
  const selWorkEdge = sel && "workEdge" in sel ? sel.workEdge : null;
  const workKinds = [...new Set(steps.map((n) => n.kind))];
  const chooseWork = (id: string) => setSel({ work: id });
  const chooseWorkEdge = (id: string) => setSel({ workEdge: id });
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
              <circle r={r} style={{ fill: kindColour(n.kind) }} />
              {hubs.has(n.id) || selNode === n.id || near.has(n.id) ? (
                <text x={r + 3} y={4}>
                  {n.label}
                </text>
              ) : null}
            </g>
          );
        })}
        {workEdges.map((e) => {
          const a = at(e.from);
          const b = landing(e);
          if (!b) return null;
          const lit = selWorkEdge === e.id || selWork === e.from || selWork === e.to;
          const said = workEdgeWords(e, steps);
          return (
            <g
              key={e.id}
              className={lit ? "work-edge lit" : "work-edge"}
              role="button"
              tabIndex={0}
              aria-label={said}
              onClick={() => chooseWorkEdge(e.id)}
              onKeyDown={onKey(() => chooseWorkEdge(e.id))}
            >
              <title>{`${said}: ${e.reason}`}</title>
              <line className="edge-hit" x1={a.x} y1={a.y} x2={b.x} y2={b.y} />
              <line className="work-edge-line" x1={a.x} y1={a.y} x2={b.x} y2={b.y} />
            </g>
          );
        })}
        {steps.map((n) => {
          const p = at(n.id);
          return (
            <g
              key={n.id}
              className={selWork === n.id ? `work-node work-${n.kind} selected` : `work-node work-${n.kind}`}
              transform={`translate(${p.x.toFixed(1)} ${p.y.toFixed(1)})`}
              role="button"
              tabIndex={0}
              aria-label={`${n.words}, ${WORK_KIND[n.kind] ?? n.kind}`}
              onClick={() => chooseWork(n.id)}
              onKeyDown={onKey(() => chooseWork(n.id))}
            >
              <title>{`${n.words}, ${WORK_KIND[n.kind] ?? n.kind}: ${n.reason}`}</title>
              <rect x={-5} y={-5} width={10} height={10} rx={2} />
              {selWork === n.id ? (
                <text x={8} y={4}>
                  {n.words}
                </text>
              ) : null}
            </g>
          );
        })}
      </svg>
      <ul className="legend" aria-label="Kinds">
        {kinds.map((k) => (
          <li key={k}>
            <span className="swatch" style={{ background: kindColour(k) }} aria-hidden="true" />
            {kindWords(k).toLowerCase()}
          </li>
        ))}
        {workKinds.map((k) => (
          <li key={`work ${k}`}>
            <span className={`swatch work-swatch work-${k}`} aria-hidden="true" />
            {WORK_KIND[k] ?? k}
          </li>
        ))}
      </ul>
      {hidden > 0 ? (
        <p className="muted small">{`${hidden.toLocaleString("en-GB")} more ${hidden === 1 ? "thing is" : "things are"} not shown: the best connected are.`}</p>
      ) : null}
      {work && work.runsLeftOut > 0 ? (
        <p className="muted small">
          {`The work of the newest runs is drawn; ${work.runsLeftOut} older ${work.runsLeftOut === 1 ? "run is" : "runs are"} not.`}
        </p>
      ) : null}
      {work && steps.length === 0 ? <p className="muted small">No work recorded yet: ask a question and its steps are drawn here.</p> : null}
      {selWork !== null || selWorkEdge !== null ? (
        <WorkDetail work={work ?? null} sel={selWork !== null ? { node: selWork } : { edge: selWorkEdge ?? "" }} onOpenStep={onOpenStep} />
      ) : (
        <GraphDetail slice={slice} sel={sel} onOpenEvidence={onOpenEvidence} onOpenNodePage={onOpenNodePage} />
      )}
    </section>
  );
}

/** What a selection means in words: a node's connections or one connection, each with its reason and evidence. */
export function GraphDetail({
  slice,
  sel,
  onOpenEvidence,
  onOpenNodePage,
}: {
  slice: GraphSlice;
  sel: GraphSelection;
  onOpenEvidence: (citation: CitationView) => void;
  onOpenNodePage?: (node: string, label: string) => void;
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
          {onOpenNodePage ? (
            <button type="button" className="link" onClick={() => onOpenNodePage(selNode, label[selNode])}>
              Its Wiki page
            </button>
          ) : null}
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
