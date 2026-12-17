import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import ForceGraph3D, { type ForceGraphMethods } from "react-force-graph-3d";
import { Color, Group, Vector2, Vector3, type Object3D } from "three";
import { OutputPass } from "three/addons/postprocessing/OutputPass.js";
import { UnrealBloomPass } from "three/addons/postprocessing/UnrealBloomPass.js";
import "../stage.css";
import "./graph.stage.css";
import { motionMs, prefersReducedMotion, watchTheme } from "../tokens";
import type { GraphViewProps } from "./GraphView";
import { layoutPositions, timeMarks } from "./graphLayouts";
import { StageCard, StageControls, StageCounts, StageKinds } from "./StagePanels";
import { aimAside, calmForce, drawnEdges, fitCamera, fitRoom, gatherForce, isCause, kindCounts, kindWords, litBy, LOOSE_TICKS, namesShown, NODE_UNIT, relationWords, shouldFollow, wordsShown, type Chosen, type Triple } from "./stageGraph";
import { rememberedStage, rememberStage } from "./stageMemory";
import { stageRest } from "./stageRest";
import {
  clearMarks,
  disposeStage,
  easeStage,
  fitMarks,
  fitWords,
  growStage,
  LINK_BOW,
  lightNode,
  linkPoint,
  nameNode,
  newStage,
  Paints,
  readLook,
  wordLink,
  timeMarkWords,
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
/** A line of a name's height, kept clear above the topmost ball when the graph is fitted (S304). */
const NAME_LINE = 20;
/** A link's width once the layout has settled, plain and lit; while it moves a link is a hairline. */
const LINK_WIDTH = 0.7;
const LINK_WIDTH_CAUSE = 1;
const LINK_WIDTH_LIT = 1.2;
const ARROW = 4.2;
/** The card sphere and the time line were sized for small dots: on the stage their places are this much wider. */
const LAYOUT_SPREAD = 2.2;
/** While the graph grows the camera eases to keep it all in sight: this long a move, at most this often. */
const FOLLOW_TAKES = 800;
const FOLLOW_EVERY = 1200;
/** How far a new link's one pulse travels each frame, as a share of the link: about three quarters of a second. */
const PULSE_SPEED = 0.022;
/** When many links land as one, this many of them pulse: more would be a glare, not a pulse. */
const PULSES_MOST = 60;
/** Where the camera stands before a stage that holds nothing yet, so the first things arrive inside the picture. */
const EMPTY_BACK = 340;
/** The layout's engine cools faster and moves more gently while things are being added to it. */
const CALM = { alphaDecay: 0.05, velocityDecay: 0.52 };
const FREE = { alphaDecay: 0.03, velocityDecay: 0.36 };
const NOTHING_LIT = { nodes: new Set<string>(), edges: new Set<string>() };
/** How much of the speed the forces give it a thing keeps once it has found its place: it drifts, never jumps. */
const CALM_SHARE = 0.1;
/** The most a settled thing moves in one of the engine's ticks: about twelve units a second at most. */
const CALM_MOST = 0.2;
/** On the dark stage the light from above is this share of the library's own: at full strength the top of a lit
    ball passed white, and the bloom drew a hard edge across it. */
const DARK_TOP_LIGHT = 0.3;
/** A chosen thing is shown in the room beside its card when that room is at least this wide and tall, in pixels. */
const BESIDE_LEAST = 140;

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
export default function Graph3D({
  slice,
  project,
  onSelectNode,
  onSelectEdge,
  onOpenEvidence,
  onOpenNodePage,
  layout = "gravity",
  onLayout,
  onMode,
  hidden = 0,
  growing = false,
}: Graph3DProps) {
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
  // The next fit the view makes by itself is made whatever the camera shows: as the view opens, and after the
  // layout is changed. After it the camera only follows when the graph has outgrown or left the picture.
  const refit = useRef(true);
  // What the last stage to show this graph left: its places and its camera, taken up as this one opens.
  const memory = useMemo(() => rememberedStage(project ?? ""), [project]);
  const opened = useRef(false);
  const reduce = prefersReducedMotion();

  const paints = useMemo(() => new Paints(), []);
  const kinds = useMemo(() => kindCounts(slice.nodes), [slice]);
  const causes = useMemo(() => drawnEdges(slice).filter((e) => isCause(e.kind)).length, [slice]);
  // The kinds there are, whatever their order: the look is read again only when a kind arrives or goes.
  const kindsKey = useMemo(() => kinds.map((k) => k.kind).sort().join("\n"), [kinds]);
  // One lasting object for each node and link, for as long as the view is open (S295): the scene keeps what it
  // drew for them, and a slice that has grown adds to them.
  const stage = useMemo(() => newStage(), [paints]);
  const marks = useMemo(() => new Group(), []);
  const handed = useRef<{ wrapper: { nodes: StageNode[]; links: StageLink[] }; layout: string; grown: number } | null>(null);
  // The same objects in a fresh wrapper whenever a thing or link was added or taken away, or the layout changed:
  // the engine then lays them out again from where they are. A slice that only gained evidence hands nothing new.
  const data = useMemo(() => {
    // What the view opens with is drawn whole at once; only what a running map then adds eases in.
    const alive = growing && !reduce && handed.current !== null;
    const placed = new Set(stage.nodes.filter((n) => n.x !== undefined));
    const changed = growStage(stage, slice, paints, alive, performance.now(), memory?.layout === layout ? memory.places : undefined);
    const was = handed.current;
    if (was && !changed && was.layout === layout && layout === "gravity") return was.wrapper;
    const fixed = layoutPositions(slice.nodes, layout);
    const spread = (at: number | undefined) => (at === undefined ? undefined : at * LAYOUT_SPREAD);
    // Under reduced motion nothing that has a place moves when the graph grows: new things are laid out round it.
    const held = reduce && layout === "gravity" && was !== null && was.layout === layout;
    for (const n of stage.nodes) {
      const stay = held && placed.has(n);
      n.fx = stay ? n.x : spread(fixed[n.id]?.fx);
      n.fy = stay ? n.y : spread(fixed[n.id]?.fy);
      n.fz = stay ? n.z : spread(fixed[n.id]?.fz);
    }
    if (was && was.layout !== layout) {
      // Another layout: every thing travels to its new place, and the camera takes the whole of it in again.
      for (const n of stage.nodes) n.loose = LOOSE_TICKS;
      moved.current = false;
      refit.current = true;
    }
    handed.current = { wrapper: { nodes: stage.nodes, links: stage.links }, layout, grown: (was?.grown ?? -1) + 1 };
    return handed.current.wrapper;
  }, [stage, slice, layout, paints, growing, reduce, memory]);
  // What is lit changes only with what is chosen and its own links: a graph growing elsewhere leaves it as it is,
  // so the library is not handed new colours and widths for every link on every beat.
  const litNow = useRef(NOTHING_LIT);
  const lit = useMemo(() => {
    const next = chosen ? litBy(slice, chosen) : NOTHING_LIT;
    const same = (a: Set<string>, b: Set<string>) => a.size === b.size && [...a].every((id) => b.has(id));
    if (!same(next.nodes, litNow.current.nodes) || !same(next.edges, litNow.current.edges)) litNow.current = next;
    return litNow.current;
  }, [slice, chosen]);
  // What a frame and a fit read, as they are now.
  const picture = useRef({ stage, room, data, key: project ?? "", layout });
  picture.current = { stage, room, data, key: project ?? "", layout };
  // While a map is storing things the links stay hairlines: a tube would be built again on every frame.
  const settled = settledOn === data && !growing;
  const drawn = look !== null && room !== null;
  const ms = (motion: "control" | "entrance") => (box.current ? motionMs(box.current, motion) : 0);
  // Nothing is drawn while nothing moves (S437). A layout not yet settled, or a map still storing things, keeps it
  // drawing; everything else that changes the picture wakes it for as long as it takes.
  const busy = useRef(growing);
  busy.current = growing;
  const rest = useMemo(() => stageRest(() => graph.current, () => busy.current || fitted.current !== picture.current.data), []);
  const moveCamera = useCallback(
    (g: Methods, at: Partial<Point>, looks: Point | undefined, time: number) => {
      g.cameraPosition(at, looks, time);
      rest.wake(time);
    },
    [rest],
  );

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
    return watchTheme(el, () => setLook(readLook(el, kindsKey === "" ? [] : kindsKey.split("\n"))));
  }, [kindsKey]);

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
    // Last of the forces: what has found its place only drifts when the engine is heated again.
    g.d3Force("calm", calmForce(CALM_SHARE, CALM_MOST) as unknown as Parameters<Methods["d3Force"]>[1]);
    const controls = g.controls() as { addEventListener?: (on: string, then: () => void) => void; removeEventListener?: (on: string, then: () => void) => void };
    const byHand = () => {
      moved.current = true;
    };
    // The camera eases to a stop after the hand has let go: each step of that asks for the next.
    const turning = () => rest.wake();
    controls.addEventListener?.("start", byHand);
    controls.addEventListener?.("change", turning);
    return () => {
      controls.removeEventListener?.("start", byHand);
      controls.removeEventListener?.("change", turning);
    };
  }, [drawn, rest]);

  // Each frame, before the scene is drawn, its words are kept readable for where the camera is now.
  useEffect(() => {
    const g = graph.current;
    if (!drawn || !g) return;
    const scene = g.scene();
    const before = scene.onBeforeRender;
    // Where the glass panels lie over the stage, in the stage's own pixels.
    const panelsOver = () => {
      const el = box.current;
      if (!el) return [];
      const at = el.getBoundingClientRect();
      // In the build view a panel of the view's own (the Wiki's, while it is small) may lie over the stage too.
      return [...(el.closest(".build-view") ?? el).querySelectorAll<HTMLElement>(".stage-glass")]
        .map((p) => p.getBoundingClientRect())
        .filter((r) => r.width > 0 && r.height > 0 && r.right > at.left && r.left < at.right && r.bottom > at.top && r.top < at.bottom)
        .map((r) => ({ x: r.left - at.left, y: r.top - at.top, w: r.width, h: r.height }));
    };
    // What was taken back fades where it stood, in the scene itself and not among the library's own things.
    scene.add(stage.ghosts);
    scene.add(marks);
    scene.onBeforeRender = () => {
      const { stage: now, room: at } = picture.current;
      const time = performance.now();
      rest.drew();
      easeStage(now, time, box.current ? motionMs(box.current, "entrance") : 0);
      if (at) fitWords(now, { camera: g.camera(), w: at.w, h: at.h, panels: panelsOver }, time);
      if (at) fitMarks(marks, now, { camera: g.camera(), w: at.w, h: at.h });
    };
    const camera = g.camera();
    const looks = (g.controls() as { target?: Point }).target;
    return () => {
      scene.onBeforeRender = before;
      scene.remove(stage.ghosts);
      scene.remove(marks);
      // The picture as it is left, for the next stage to show this graph.
      const { key, layout: laid } = picture.current;
      rememberStage(key, stage.nodes, laid, camera.position, looks ?? { x: 0, y: 0, z: 0 });
    };
  }, [drawn, stage, marks, rest]);

  // The time layout says when (round 2's look): a mark for each month under the band, at the place the layout
  // gives its first day. Written again when the dates or the look change; none on another layout.
  const marksKey = useMemo(() => (layout === "time" ? timeMarks(slice.nodes).map((m) => `${m.fx} ${m.words}`).join("\n") : ""), [layout, slice]);
  useEffect(() => {
    clearMarks(marks);
    if (!look || !fonts || marksKey === "") return;
    const made = timeMarkWords(
      timeMarks(slice.nodes).map((m) => ({ ...m, fx: m.fx * LAYOUT_SPREAD })),
      look,
    );
    for (const holder of [...made.children]) marks.add(holder);
  }, [marks, marksKey, look, fonts]);
  useEffect(() => () => clearMarks(marks), [marks]);

  // Each new link sends one pulse along itself as it is drawn in; a burst of them sends only so many.
  useEffect(() => {
    const g = graph.current;
    if (!drawn || !g) return;
    let sent = 0;
    for (const l of stage.links) {
      if (l.pulsed) continue;
      l.pulsed = true;
      if (sent < PULSES_MOST) {
        g.emitParticle(l);
        sent += 1;
      }
    }
  }, [drawn, data, stage]);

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
    // The bloom is the dark stage's light: the lamp above is turned down, so no ball's top passes white.
    const lamps = (typeof g.lights === "function" ? g.lights() : []).filter((l) => l.isDirectionalLight);
    const full = lamps.map((l) => l.intensity);
    for (const l of lamps) l.intensity *= DARK_TOP_LIGHT;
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
      lamps.forEach((l, i) => (l.intensity = full[i]));
      scene.background = ground;
      camera.layers.enable(WORDS_LAYER);
    };
  }, [drawn, bloom, look?.ground]);

  // Fits the graph to the stage from where the camera looks now, every ball inside the picture.
  const fit = useCallback((time: number, following: "moving" | "still" | null = null) => {
    const g = graph.current;
    const at = picture.current.room;
    if (!g || !at) return;
    const camera = g.camera();
    const target = (g.controls() as { target?: Point }).target ?? { x: 0, y: 0, z: 0 };
    const balls = picture.current.stage.nodes.filter((n) => n.x !== undefined).map((n) => ({ at: [n.x ?? 0, n.y ?? 0, n.z ?? 0] as Triple, radius: n.radius }));
    // With nothing placed there is nothing to fit: the camera stays where it stands.
    if (balls.length === 0) return;
    const towards: Triple = [camera.position.x - target.x, camera.position.y - target.y, camera.position.z - target.z];
    // The graph is fitted in the room the panels leave: clear of the kinds at their side and the controls above,
    // and drawn in the middle of that room, not of the stage.
    const el = box.current;
    const stageBox = el?.getBoundingClientRect();
    const kinds = el?.querySelector(".graph-stage-kinds")?.getBoundingClientRect();
    const top = el?.querySelector(".graph-stage-top")?.getBoundingClientRect();
    // A name may sit above the topmost ball (S304): the room above keeps a line of it clear of the controls too.
    const above = Math.max(FIT_TOP, top && stageBox && top.height > 0 ? top.bottom - stageBox.top + 8 + NAME_LINE : 0);
    const kindsBox = kinds && stageBox && kinds.width > 0 ? { x: kinds.left - stageBox.left, y: kinds.top - stageBox.top, w: kinds.width, h: kinds.height } : null;
    const roomFor = fitRoom(at.w, at.h, above, kindsBox, FIT_SIDE);
    const up: Triple = [camera.up.x, camera.up.y, camera.up.z];
    const framed = fitCamera(balls, towards, up, camera.fov ?? 50, at.w / at.h, roomFor.across, roomFor.down);
    const back = framed.back;
    const centre = aimAside(framed.centre, towards, up, back, camera.fov ?? 50, at.h, roomFor.dx, roomFor.dy).looks;
    const long = Math.hypot(...towards) || 1;
    // A camera that follows leaves a picture that is near enough alone, or it would pump in and out.
    const drift = Math.hypot(centre[0] - target.x, centre[1] - target.y, centre[2] - target.z);
    if (following && !refit.current && !shouldFollow(long, back, drift, following === "still")) return;
    refit.current = false;
    const to = centre.map((c, i) => c + (towards[i] / long) * back);
    moveCamera(g, { x: to[0], y: to[1], z: to[2] }, { x: centre[0], y: centre[1], z: centre[2] }, time);
  }, [moveCamera]);

  // While the layout is moving the graph is kept in view by easing, until the person moves the camera: one move
  // at a time, begun again for as long as the layout has not come to rest, so a graph that grows on every beat is
  // followed and never chased.
  const follow = useRef<ReturnType<typeof setTimeout> | null>(null);
  const followOn = useCallback(
    (wait: number) => {
      if (follow.current !== null) return;
      follow.current = setTimeout(() => {
        follow.current = null;
        // At rest, the fit made as it came to rest was the last one needed.
        if (fitted.current === picture.current.data) return;
        if (!moved.current) fit(FOLLOW_TAKES, "moving");
        followOn(FOLLOW_EVERY);
      }, wait);
    },
    [fit],
  );
  useEffect(() => {
    if (drawn && !reduce) followOn(handed.current && handed.current.grown > 0 ? FOLLOW_EVERY : 700);
  }, [drawn, data, reduce, followOn]);
  // A stage with nothing on it yet has the camera stand back, where the first things will be in its picture
  // while they find their places: a fit made at once would close in on them before they had spread.
  // A stage that opens on a graph another stage left takes its camera too, and fits at once only if its own
  // room asks for it: the picture is as it was left, never laid out or zoomed afresh.
  useEffect(() => {
    const g = graph.current;
    if (!drawn || !g || opened.current) return;
    if (stage.nodes.length === 0) {
      moveCamera(g, { x: 0, y: 0, z: EMPTY_BACK }, { x: 0, y: 0, z: 0 }, 0);
      refit.current = false;
      return;
    }
    opened.current = true;
    if (!memory || memory.layout !== layout || !stage.nodes.some((n) => n.x !== undefined)) return;
    moveCamera(g, memory.camera.at, memory.camera.looks, 0);
    refit.current = false;
    fit(0, "still");
  }, [drawn, data, stage, memory, layout, fit, moveCamera]);
  useEffect(
    () => () => {
      if (follow.current !== null) clearTimeout(follow.current);
    },
    [],
  );

  // The room a chosen thing is shown in: beside its card, or above it, whichever is larger; the whole stage
  // when the card leaves no room worth the name, or has not been measured (a test's page measures nothing).
  const roomAside = () => {
    const el = box.current;
    const at = picture.current.room;
    const whole = { across: 0, down: 0, share: 1 };
    const card = el?.querySelector<HTMLElement>(".graph-stage-card");
    if (!el || !at || !card) return whole;
    const [stage0, held, top] = [el.getBoundingClientRect(), card.getBoundingClientRect(), el.querySelector(".graph-stage-top")?.getBoundingClientRect()];
    if (held.width <= 0 || held.height <= 0) return whole;
    const under = Math.max((top?.bottom ?? stage0.top + FIT_TOP) - stage0.top, 0) + 8;
    const rooms = [
      { x0: held.right - stage0.left + 16, x1: at.w - 16, y0: under, y1: at.h - 16 },
      { x0: 16, x1: at.w - 16, y0: under, y1: held.top - stage0.top - 16 },
    ]
      .map((r) => ({ ...r, w: r.x1 - r.x0, h: r.y1 - r.y0 }))
      .filter((r) => r.w >= BESIDE_LEAST && r.h >= BESIDE_LEAST)
      .sort((a, b) => b.w * b.h - a.w * a.h);
    const best = rooms[0];
    if (!best) return whole;
    return { across: (best.x0 + best.x1) / 2 - at.w / 2, down: (best.y0 + best.y1) / 2 - at.h / 2, share: Math.min(best.w, best.h) / at.h };
  };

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
      // In the room beside its card, which is smaller than the stage: further back, so the neighbours fit there.
      const aside = roomAside();
      // Never so near that the neighbours' names stack over the chosen one (round 2's look).
      const back = Math.min(Math.max(reach * 2.4 + node.radius * 6, 190) / Math.max(aside.share, 0.3), 900);
      const camera = g.camera();
      const from = new Vector3().copy(camera.position).sub(at);
      if (from.length() < 1) from.set(0, 0, 1);
      const { looks, stands } = aimAside([at.x, at.y, at.z], [from.x, from.y, from.z], [camera.up.x, camera.up.y, camera.up.z], back, camera.fov ?? 50, picture.current.room?.h ?? ROOM.h, aside.across, aside.down);
      moved.current = true;
      moveCamera(g, { x: stands[0], y: stands[1], z: stands[2] }, { x: looks[0], y: looks[1], z: looks[2] }, ms("entrance") * 2);
    },
    [stage, moveCamera],
  );

  const chooseNode = useCallback(
    (id: string) => {
      if (!stage.byId.has(id)) return;
      setChosen({ node: id });
      onSelectNode(id);
    },
    [stage, onSelectNode],
  );
  // The camera flies to a thing once its card is on the page, so it lands in the room the card leaves.
  const flown = useRef<string | null>(null);
  useEffect(() => {
    const id = chosen && "node" in chosen ? chosen.node : null;
    if (id === flown.current) return;
    flown.current = id;
    const node = id === null ? undefined : stage.byId.get(id);
    if (node) flyTo(node, lit.nodes);
  }, [chosen, lit, stage, flyTo]);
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
    moveCamera(g, { x: to.x, y: to.y, z: to.z }, undefined, ms("entrance"));
  };

  const linkColour = useCallback(
    (l: StageLink) => (!look ? "" : lit.edges.size === 0 ? (isCause(l.kind) ? look.linkCause : look.link) : lit.edges.has(l.id) ? look.linkLit : look.linkFaint),
    [look, lit],
  );
  const linkWidth = useCallback((l: StageLink) => (!settled ? 0 : lit.edges.has(l.id) ? LINK_WIDTH_LIT : isCause(l.kind) ? LINK_WIDTH_CAUSE : LINK_WIDTH), [settled, lit]);

  // Whatever the stage is drawn from wakes it, and so does a hand on it: what lies under the pointer is only found
  // as a frame is drawn. A window shown again draws once more, in case its picture was let go while it was hidden.
  useEffect(() => {
    if (drawn) rest.wake(ms("entrance"));
  }, [drawn, rest, data, slice, room, look, fonts, chosen, pointed, lit, settled, growing, marksKey, bloom]);
  useEffect(() => {
    const el = box.current;
    if (!drawn || !el) return;
    const hand = () => rest.wake();
    const hands = ["pointermove", "pointerdown", "pointerup", "wheel", "keydown"];
    for (const h of hands) el.addEventListener(h, hand, { passive: true });
    document.addEventListener("visibilitychange", hand);
    return () => {
      for (const h of hands) el.removeEventListener(h, hand);
      document.removeEventListener("visibilitychange", hand);
      rest.stop();
    };
  }, [drawn, rest]);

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
            linkDirectionalParticleThreeObject={paints.pulse}
            linkDirectionalParticleSpeed={PULSE_SPEED}
            d3AlphaDecay={(growing ? CALM : FREE).alphaDecay}
            d3VelocityDecay={(growing ? CALM : FREE).velocityDecay}
            // Laid out before it is shown under reduced motion: wholly as the view opens, and after that only as
            // far as new things need to find their places round the ones that stay.
            warmupTicks={reduce ? (handed.current && handed.current.grown > 0 ? 80 : 300) : 0}
            cooldownTicks={reduce ? 0 : 260}
            cooldownTime={6000}
            onEngineStop={() => {
              setSettledOn(data);
              if (fitted.current === data) return;
              fitted.current = data;
              if (!moved.current) fit(ms("entrance"), "still");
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
            // Fit takes the whole graph into the picture, and the view follows it again as it grows.
            moved.current = false;
            refit.current = true;
            fit(ms("entrance"));
          }}
          onNearer={() => step(0.7)}
          onFurther={() => step(1.4)}
        />
        <StageCounts things={slice.nodes.length} links={stage.links.length} hidden={hidden} />
      </div>
      <div className="graph-stage-row graph-stage-bottom">
        <div className="graph-stage-left">
          <p className="graph-stage-said stage-glass" aria-live="polite">
            {pointed?.words ?? (chosen ? "Click the empty stage to let go." : "Drag to turn the graph, scroll to come nearer, choose a thing to see its connections.")}
          </p>
          <StageCard slice={slice} chosen={chosen} onChoose={chooseNode} onLetGo={letGo} onOpenEvidence={onOpenEvidence} onOpenNodePage={onOpenNodePage} />
        </div>
        {/* A stage smaller than the build view, as under the Working Document chooser, folds its kinds (S304). */}
        <StageKinds kinds={kinds} causes={causes} folded={room !== null && (room.w < 760 || room.h < 520)} />
      </div>
    </section>
  );
}
