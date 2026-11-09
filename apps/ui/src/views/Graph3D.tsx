import { useEffect, useMemo, useRef, useState } from "react";
import ForceGraph3D from "react-force-graph-3d";
import { GraphDetail, reducedMotion, type GraphSelection, type GraphViewProps } from "./GraphView";
import { LAYOUTS, layoutPositions, remember, remembered, type Layout } from "./graphLayouts";

type Colours = { panel: string; accent: string; kinds: string[] };
const LIGHT: Colours = { panel: "#ffffff", accent: "#0c7a70", kinds: ["#2a78d6", "#4a3aa7", "#b25e00", "#0c7a70", "#a8327a", "#5b6474"] };

// The idea of causality-tools' 3D graph viewer on react-force-graph-3d, with its gravity, card-sphere and time
// layouts (S060). Its tooltips would insert label text as HTML, so they are off: hover and selection are drawn as
// text by React below.
export default function Graph3D({ slice, onSelectNode, onSelectEdge, onOpenEvidence, project }: GraphViewProps) {
  const layoutKey = `cc-graph3d-layout:${project ?? ""}`;
  const [layout, setLayoutNow] = useState<Layout>(() =>
    remembered(layoutKey, LAYOUTS.map((l) => l.key), "gravity"),
  );
  const setLayout = (l: Layout) => {
    setLayoutNow(l);
    if (project) remember(layoutKey, l);
  };
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(356);
  const [colours, setColours] = useState<Colours>(LIGHT);
  const [sel, setSel] = useState<GraphSelection>(null);
  const [hover, setHover] = useState<string | null>(null);
  const reduce = reducedMotion();

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    if (el.clientWidth > 0) setWidth(el.clientWidth);
    // WebGL cannot read CSS variables, so the theme's tokens are read once from the page.
    const css = getComputedStyle(el);
    const read = (name: string, or: string) => css.getPropertyValue(name).trim() || or;
    setColours({
      panel: read("--panel", LIGHT.panel),
      accent: read("--accent", LIGHT.accent),
      kinds: LIGHT.kinds.map((k, i) => read(`--k${i}`, k)),
    });
  }, []);

  const label = useMemo(() => Object.fromEntries(slice.nodes.map((n) => [n.id, n.label])), [slice]);
  const kindOf = useMemo(() => Object.fromEntries(slice.nodes.map((n) => [n.id, n.kind])), [slice]);
  const edgeOf = useMemo(() => Object.fromEntries(slice.edges.map((e) => [e.id, e])), [slice]);
  const kinds = useMemo(() => [...new Set(slice.nodes.map((n) => n.kind))].sort(), [slice]);
  // The engine moves these objects about, so they are made afresh for each slice, never shared with the props.
  const data = useMemo(
    () => ({
      nodes: slice.nodes.map((n) => ({ id: n.id, ...layoutPositions(slice.nodes, layout)[n.id] })),
      links: slice.edges.filter((e) => e.from in label && e.to in label).map((e) => ({ id: e.id, source: e.from, target: e.to })),
    }),
    [slice, label, layout],
  );
  const edgeWords = (id: string) => {
    const e = edgeOf[id];
    return e ? `${label[e.from]} ${e.kind} ${label[e.to]}: ${e.reason}` : "";
  };

  return (
    <section className="graph graph-3d" aria-label="Graph in 3D">
      <div className="graph-layouts" role="group" aria-label="Layout">
        {LAYOUTS.map((l) => (
          <button key={l.key} type="button" aria-pressed={layout === l.key} onClick={() => setLayout(l.key)}>
            {l.words}
          </button>
        ))}
      </div>
      <div ref={box} className="graph-3d-canvas">
        <ForceGraph3D
          graphData={data}
          width={width}
          height={360}
          backgroundColor={colours.panel}
          showNavInfo={false}
          enableNodeDrag={false}
          nodeLabel={() => ""}
          linkLabel={() => ""}
          nodeColor={(n) => colours.kinds[kinds.indexOf(kindOf[String(n.id)]) % colours.kinds.length]}
          linkColor={() => colours.accent}
          linkOpacity={0.4}
          linkDirectionalParticles={reduce ? 0 : 1}
          warmupTicks={reduce ? 300 : 0}
          cooldownTicks={reduce ? 0 : undefined}
          onNodeHover={(n) => setHover(n ? `${label[String(n.id)]}, ${kindOf[String(n.id)]}` : null)}
          onLinkHover={(l) => setHover(l ? edgeWords(String(l.id)) : null)}
          onNodeClick={(n) => {
            setSel({ node: String(n.id) });
            onSelectNode(String(n.id));
          }}
          onLinkClick={(l) => {
            setSel({ edge: String(l.id) });
            onSelectEdge(String(l.id));
          }}
        />
      </div>
      <p className="muted graph-hover" aria-live="polite">
        {hover ?? "Drag to turn the graph; point at a node or a connection to name it."}
      </p>
      <GraphDetail slice={slice} sel={sel} onOpenEvidence={onOpenEvidence} />
    </section>
  );
}
