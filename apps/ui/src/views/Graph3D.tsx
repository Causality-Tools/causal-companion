import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import ForceGraph3D, { type ForceGraphMethods } from "react-force-graph-3d";
import { Color, Vector2, Vector3, type Object3D } from "three";
import { OutputPass } from "three/addons/postprocessing/OutputPass.js";
import { UnrealBloomPass } from "three/addons/postprocessing/UnrealBloomPass.js";
// The libraries' own style rules, which the content security policy lets them add to the page no longer (S291).
import "../graph3d.css";
import "../stage.css";
import "./graph.stage.css";
import { motionMs, prefersReducedMotion, watchTheme } from "../tokens";
import type { GraphViewProps } from "./GraphView";
import { layoutPositions } from "./graphLayouts";
import { StageCard, StageControls, StageCounts, StageKinds } from "./StagePanels";
import { fitCamera, gatherForce, kindCounts, kindWords, litBy, namesShown, NODE_UNIT, relationWords, wordsShown, type Chosen, type Triple } from "./stageGraph";
import {
  disposeStage,
  fitWords,
  LINK_BOW,
  lightNode,
  linkPoint,
  nameNode,
  Paints,
  readLook,
  stageOf,
  wordLink,
  WORDS_LAYER,
  WordsPass,
  type Look,
  type StageLink,
  type StageNode,
} from "./stageScene";

export type Graph3DProps = GraphViewProps & {
  /** Leaves 3D for the 2D view or the work view; the stage's controls offer it when given. */
  onMode?: (mode: "2d" | "work") => void;
};

type Methods = ForceGraphMethods<StageNode, StageLink>;
type Composer = {
  addPass(pass: object): void;
  removePass(pass: object): void;
  renderTarget1: { samples: number; dispose(): void };
  renderTarget2: { samples: number; dispose(): void };
};
type Point = { x: number; y: number; z: number };

/** The room the stage takes before the page has told it its own: a test's page never does. */
const ROOM = { w: 640, h: 480 };
/** How far inside the stage's edges a fitted graph stays, in pixels: clear of the panels above and below it. */
const FIT_SIDE = 30;
const FIT_TOP = 72;
/** A link's width once the layout has settled, plain and lit; while it moves a link is a hairline. */
const LINK_WIDTH = 0.7;
const LINK_WIDTH_LIT = 1.2;
const ARROW = 4.2;
/** The card sphere and the time line were sized for small dots: on the stage their places are this much wider. */
const LAYOUT_SPREAD = 2.2;

// The library builds a node's or a link's objects again whenever one of these changes, so each is one lasting
// function: what differs between nodes is on the node itself.
const nodeObject = (n: StageNode) => n.obj;
const nodeWeightOf = (n: StageNode) => n.weight;
const linkObject = (l: StageLink) => l.obj;
const noWords = () => "";
const placeWords = (obj: Object3D, ends: { start: Point; end: Point }, link: object) => {
  const at = linkPoint(ends.start, ends.end, (link as StageLink).along);
  obj.position.set(at.x, at.y, at.z);
  return false;
};
const radiusOf = (end: string | StageNode) => (typeof end === "string" ? NODE_UNIT : end.radius);

/**
 * The project's graph in 3D, in the look of the product owner's earlier graph (S294, ADR 0115): a ball for each
 * thing, sized by its connections and coloured by its kind, its name beneath; curved links with arrowheads and
 * their relationship in words when chosen; glass panels over a stage that follows the theme. Every word in the
 * scene is drawn on a canvas, never as HTML, and the library's tooltips stay off.
 */
export default function Graph3D({ slice, project, onSelectNode, onSelectEdge, onOpenEvidence, onOpenNodePage, layout = "gravity", onLayout, onMode }: Graph3DProps) {
  const box = useRef<HTMLElement>(null);
  const graph = useRef<Methods | undefined>(undefined);
  const [room, setRoom] = useState<{ w: number; h: number } | null>(null);
  const [look, setLook] = useState<Look | null>(null);
  const [fonts, setFonts] = useState(false);
  const [chosen, setChosen] = useState<Chosen>(null);
  const [pointed, setPointed] = useState<{ node: string | null; words: string } | null>(null);
  const [settledOn, setSettledOn] = useState<object | null>(null);
  const moved = useRef(false);
  const fitted = useRef<object | null>(null);
  const reduce = prefersReducedMotion();

  const paints = useMemo(() => new Paints(), []);
  const kinds = useMemo(() => kindCounts(slice.nodes), [slice]);
  // One lasting object for each node and link of the slice: the scene keeps what it drew for them.
  const stage = useMemo(() => stageOf(slice, paints), [slice, paints]);
  // A change of layout moves the same objects: a fresh wrapper has the engine lay them out again from where they are.
  const data = useMemo(() => {
    const fixed = layoutPositions(slice.nodes, layout);
    const spread = (at: number | undefined) => (at === undefined ? undefined : at * LAYOUT_SPREAD);
    for (const n of stage.nodes) {
      n.fx = spread(fixed[n.id]?.fx);
      n.fy = spread(fixed[n.id]?.fy);
      n.fz = spread(fixed[n.id]?.fz);
    }
    return { nodes: stage.nodes, links: stage.links };
  }, [stage, slice, layout]);
  const lit = useMemo(() => litBy(slice, chosen), [slice, chosen]);
  // What a frame and a fit read, as they are now.
  const picture = useRef({ stage, room });
  picture.current = { stage, room };
  const settled = settledOn === data;
  const drawn = look !== null && room !== null;
  const ms = (motion: "control" | "entrance") => (box.current ? motionMs(box.current, motion) : 0);

  // The stage fills its room, and follows it.
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => setRoom(el.clientWidth > 0 && el.clientHeight > 0 ? { w: el.clientWidth, h: el.clientHeight } : ROOM);
    measure();
    if (typeof ResizeObserver !== "function") return;
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, []);

  // WebGL cannot read a CSS variable, so the tokens are read from the page, and again when the theme changes.
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    return watchTheme(el, () => setLook(readLook(el, kinds.map((k) => k.kind))));
  }, [kinds]);

  // Names are canvas text in the bundled font: none is drawn until the font is there, or it would be drawn in another.
  useEffect(() => {
    if (!look) return;
    let live = true;
    const ready = () => live && setFonts(true);
    if (!document.fonts || !look.font) ready();
    else document.fonts.load(`500 16px ${look.font}`).then(ready, ready);
    return () => {
      live = false;
    };
  }, [look]);

  useEffect(() => () => disposeStage(stage), [stage]);
  useEffect(() => () => paints.dispose(), [paints]);

  // What is lit, what is named and what a link says, in the colours of the theme.
  useEffect(() => {
    if (!look) return;
    paints.repaint(look);
    const any = lit.nodes.size > 0;
    const named = fonts ? namesShown(slice, chosen, pointed?.node ?? null) : new Set<string>();
    const worded = fonts ? wordsShown(slice, chosen) : new Set<string>();
    const ringed = chosen && "node" in chosen ? chosen.node : null;
    for (const n of stage.nodes) {
      const on = !any || lit.nodes.has(n.id);
      lightNode(n, on, n.id === ringed, any && on, paints);
      // When names would overlap: the chosen first, then the one pointed at, then what is lit, then the hubs.
      const rank = (n.id === ringed ? 4000 : n.id === pointed?.node ? 3000 : any && on ? 2000 : on ? 1000 : 0) + n.weight;
      nameNode(n, named.has(n.id), on, rank, look);
    }
    stage.sorted = 0;
    // A chosen thing's links say their words nearer their far ends, where they have parted from one another.
    const end = (of: string | StageNode) => (typeof of === "string" ? of : of.id);
    for (const l of stage.links) wordLink(l, worded.has(l.id), ringed === null ? 0.5 : end(l.source) === ringed ? 0.62 : 0.38, look);
  }, [look, fonts, stage, slice, chosen, lit, pointed?.node, paints]);

  // Room between things by their size, so a hub does not sit on its neighbours.
  useEffect(() => {
    const g = graph.current;
    if (!drawn || !g) return;
    const link = g.d3Force("link") as unknown as { distance?: (of: (l: StageLink) => number) => void } | undefined;
    link?.distance?.((l) => 22 + radiusOf(l.source) + radiusOf(l.target));
    const charge = g.d3Force("charge") as unknown as { strength?: (s: number) => void } | undefined;
    charge?.strength?.(-70);
    g.d3Force("gather", gatherForce(0.12) as unknown as Parameters<Methods["d3Force"]>[1]);
    const controls = g.controls() as { addEventListener?: (on: string, then: () => void) => void; removeEventListener?: (on: string, then: () => void) => void };
    const byHand = () => {
      moved.current = true;
    };
    controls.addEventListener?.("start", byHand);
    return () => controls.removeEventListener?.("start", byHand);
  }, [drawn]);

  // Each frame, before the scene is drawn, its words are kept readable for where the camera is now.
  useEffect(() => {
    const g = graph.current;
    if (!drawn || !g) return;
    const scene = g.scene();
    const before = scene.onBeforeRender;
    scene.onBeforeRender = () => {
      const { stage: now, room: at } = picture.current;
      if (at) fitWords(now, { camera: g.camera(), w: at.w, h: at.h }, performance.now());
    };
    return () => {
      scene.onBeforeRender = before;
    };
  }, [drawn]);

  // The dark stage has a soft bloom, and the names are drawn after it; the light stage has none.
  const bloom = look ? `${look.bloom.strength} ${look.bloom.radius} ${look.bloom.threshold}` : "";
  useEffect(() => {
    const g = graph.current;
    if (!drawn || !g || !look) return;
    const camera = g.camera();
    if (!(look.bloom.strength > 0)) {
      camera.layers.enable(WORDS_LAYER);
      return;
    }
    const composer = g.postProcessingComposer() as unknown as Composer;
    const passes = [
      new UnrealBloomPass(new Vector2(ROOM.w, ROOM.h), look.bloom.strength, look.bloom.radius, look.bloom.threshold),
      new WordsPass(g.scene(), camera),
      new OutputPass(),
    ];
    camera.layers.set(0);
    for (const pass of passes) composer.addPass(pass);
    // Drawn into a buffer, the picture is cleared by the scene itself, which knows the buffer's colour space; the
    // renderer's own clear colour is the screen's, and would come out pale.
    const scene = g.scene();
    const ground = scene.background;
    if (look.ground) scene.background = new Color(look.ground);
    // The picture is now drawn into a buffer first: it is given the smoothing the canvas itself has.
    const smooth = (samples: number) => {
      for (const target of [composer.renderTarget1, composer.renderTarget2]) {
        target.samples = samples;
        target.dispose();
      }
    };
    smooth(4);
    return () => {
      for (const pass of passes) {
        composer.removePass(pass);
        pass.dispose();
      }
      smooth(0);
      scene.background = ground;
      camera.layers.enable(WORDS_LAYER);
    };
  }, [drawn, bloom, look?.ground]);

  // Fits the graph to the stage from where the camera looks now, every ball inside the picture.
  const fit = useCallback((time: number) => {
    const g = graph.current;
    const at = picture.current.room;
    if (!g || !at) return;
    const camera = g.camera();
    const target = (g.controls() as { target?: Point }).target ?? { x: 0, y: 0, z: 0 };
    const balls = picture.current.stage.nodes.filter((n) => n.x !== undefined).map((n) => ({ at: [n.x ?? 0, n.y ?? 0, n.z ?? 0] as Triple, radius: n.radius }));
    const towards: Triple = [camera.position.x - target.x, camera.position.y - target.y, camera.position.z - target.z];
    const share = (room: number, edge: number) => Math.max(room - 2 * edge, room / 2) / room;
    const { centre, back } = fitCamera(balls, towards, [camera.up.x, camera.up.y, camera.up.z], camera.fov ?? 50, at.w / at.h, share(at.w, FIT_SIDE), share(at.h, FIT_TOP));
    const long = Math.hypot(...towards) || 1;
    const to = centre.map((c, i) => c + (towards[i] / long) * back);
    g.cameraPosition({ x: to[0], y: to[1], z: to[2] }, { x: centre[0], y: centre[1], z: centre[2] }, time);
  }, []);

  // While the layout is moving the graph is kept in view, until the person moves the camera.
  useEffect(() => {
    if (!drawn || reduce) return;
    const early = setTimeout(() => {
      if (!moved.current && fitted.current !== data) fit(900);
    }, 700);
    return () => clearTimeout(early);
  }, [drawn, data, reduce, fit]);

  const flyTo = useCallback(
    (node: StageNode, near: Set<string>) => {
      const g = graph.current;
      if (!g || node.x === undefined) return;
      const at = new Vector3(node.x, node.y ?? 0, node.z ?? 0);
      // Far enough back that its neighbours are in the picture too.
      let reach = 0;
      for (const other of stage.nodes) {
        if (other !== node && near.has(other.id) && other.x !== undefined) {
          reach = Math.max(reach, at.distanceTo(new Vector3(other.x, other.y ?? 0, other.z ?? 0)));
        }
      }
      const back = Math.min(Math.max(reach * 2.1 + node.radius * 4, 130), 560);
      const from = new Vector3().copy(g.camera().position).sub(at);
      if (from.length() < 1) from.set(0, 0, 1);
      const to = from.normalize().multiplyScalar(back).add(at);
      moved.current = true;
      g.cameraPosition({ x: to.x, y: to.y, z: to.z }, { x: at.x, y: at.y, z: at.z }, ms("entrance") * 2);
    },
    [stage],
  );

  const chooseNode = useCallback(
    (id: string) => {
      const node = stage.nodes.find((n) => n.id === id);
      if (!node) return;
      setChosen({ node: id });
      onSelectNode(id);
      flyTo(node, litBy(slice, { node: id }).nodes);
    },
    [stage, slice, onSelectNode, flyTo],
  );
  const chooseLink = (id: string) => {
    setChosen({ edge: id });
    onSelectEdge(id);
  };
  const letGo = () => setChosen(null);

  const step = (share: number) => {
    const g = graph.current;
    if (!g) return;
    const target = (g.controls() as { target?: Point }).target ?? { x: 0, y: 0, z: 0 };
    const centre = new Vector3(target.x, target.y, target.z);
    const to = new Vector3().copy(g.camera().position).sub(centre).multiplyScalar(share).add(centre);
    moved.current = true;
    g.cameraPosition({ x: to.x, y: to.y, z: to.z }, undefined, ms("entrance"));
  };

  const linkColour = useCallback(
    (l: StageLink) => (!look ? "" : lit.edges.size === 0 ? look.link : lit.edges.has(l.id) ? look.linkLit : look.linkFaint),
    [look, lit],
  );
  const linkWidth = useCallback((l: StageLink) => (!settled ? 0 : lit.edges.has(l.id) ? LINK_WIDTH_LIT : LINK_WIDTH), [settled, lit]);

  const said = (l: StageLink) => `${typeof l.source === "string" ? "" : l.source.label} ${relationWords(l.kind)} ${typeof l.target === "string" ? "" : l.target.label}`.trim();

  return (
    <section ref={box} className="graph-stage stage" aria-label="Graph in 3D">
      <div className="graph-stage-canvas stage-canvas">
        {look && room ? (
          <ForceGraph3D<StageNode, StageLink>
            ref={graph}
            graphData={data}
            width={room.w}
            height={room.h}
            backgroundColor={look.ground || undefined}
            showNavInfo={false}
            enableNodeDrag={false}
            nodeLabel={noWords}
            linkLabel={noWords}
            nodeRelSize={NODE_UNIT}
            nodeVal={nodeWeightOf}
            nodeThreeObject={nodeObject}
            nodeThreeObjectExtend={false}
            linkThreeObject={linkObject}
            linkThreeObjectExtend={true}
            linkPositionUpdate={placeWords}
            linkColor={linkColour}
            linkOpacity={1}
            linkWidth={linkWidth}
            linkResolution={6}
            linkCurvature={LINK_BOW}
            linkDirectionalArrowLength={ARROW}
            linkDirectionalArrowRelPos={1}
            d3AlphaDecay={0.03}
            d3VelocityDecay={0.36}
            warmupTicks={reduce ? 300 : 0}
            cooldownTicks={reduce ? 0 : 260}
            cooldownTime={6000}
            onEngineStop={() => {
              setSettledOn(data);
              if (fitted.current === data) return;
              fitted.current = data;
              if (!moved.current) fit(ms("entrance"));
            }}
            onNodeHover={(n) => setPointed(n ? { node: n.id, words: `${n.label}, ${kindWords(n.kind).toLowerCase()}` } : null)}
            onLinkHover={(l) => setPointed(l ? { node: null, words: said(l) } : null)}
            onNodeClick={(n) => chooseNode(n.id)}
            onLinkClick={(l) => chooseLink(l.id)}
            onBackgroundClick={letGo}
          />
        ) : null}
      </div>
      <div className="graph-stage-row graph-stage-top">
        <StageControls
          layout={layout}
          onLayout={onLayout}
          onMode={onMode}
          work={Boolean(project)}
          onFit={() => {
            moved.current = true;
            fit(ms("entrance"));
          }}
          onNearer={() => step(0.7)}
          onFurther={() => step(1.4)}
        />
        <StageCounts things={slice.nodes.length} links={stage.links.length} />
      </div>
      <div className="graph-stage-row graph-stage-bottom">
        <div className="graph-stage-left">
          <p className="graph-stage-said stage-glass" aria-live="polite">
            {pointed?.words ?? (chosen ? "Click the empty stage to let go." : "Drag to turn the graph, scroll to come nearer, choose a thing to see its connections.")}
          </p>
          <StageCard slice={slice} chosen={chosen} onChoose={chooseNode} onLetGo={letGo} onOpenEvidence={onOpenEvidence} onOpenNodePage={onOpenNodePage} />
        </div>
        <StageKinds kinds={kinds} />
      </div>
    </section>
  );
}
