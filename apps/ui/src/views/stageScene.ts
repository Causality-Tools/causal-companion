// The 3D graph's own objects (S294, ADR 0115): a ball and a name for each node, a place for each link's words,
// the paint they share, and the pass that draws names over the bloom. Every colour comes from the page's tokens
// (tokens.css, read by `readLook`), never from here, and is read again when the theme changes.
import { BackSide, Color, Group, Mesh, MeshBasicMaterial, MeshLambertMaterial, SphereGeometry, Vector3 } from "three";
import type { Camera, Material, Scene, WebGLRenderer, WebGLRenderTarget } from "three";
import SpriteText from "three-spritetext";
import { Pass } from "three/addons/postprocessing/Pass.js";
import type { GraphSlice } from "../bindings";
import { kindToken, readNumber, readTokens, themeOf, type Theme } from "../tokens";
import { degrees, drawnEdges, LOOSE_TICKS, nameHeight, nodeRadius, nodeWeight, placeNames, relationWords, stageName, type BallSpot, type NameAsk, type NameBox, type Side } from "./stageGraph";

/** Names and links' words sit on a layer of their own, so the dark stage can draw them after the bloom. */
export const WORDS_LAYER = 1;
/**
 * The order the groups that hold words are drawn in: after the library's links. three.js sorts what it draws by
 * the order of the nearest group above an object before its own order, and the library gives each link's group 10
 * (S303): a name's own order of 20 inside a group of 0 was drawn before every link, so links struck through names.
 */
export const WORDS_ORDER = 30;
/** How tall a name is beside the smallest node, in the stage's own units, and how much a hub's name gains. */
const NAME_HEIGHT = 3.6;
const NAME_GAIN = 0.12;
const WORDS_HEIGHT = 2.6;
/** A name is never drawn smaller than it can be read, nor larger than a heading, in pixels of the page. */
const NAME_LEAST = 10.5;
const NAME_MOST = 19;
const WORDS_LEAST = 9.5;
const WORDS_MOST = 15;
/** How often, at most, the names are sorted into those that fit and those that would lie over another. */
const SORT_EVERY = 140;
/**
 * What keeps its place when words would overlap is ranked by the view: the chosen thing, the one pointed at and
 * what is lit (2,000 and up), then links' words, then every other thing by its connections. A thing's ball
 * ranks just above its name.
 */
const WORDS_RANK = 1500;
/** A ball counts as this many pixels smaller when names are kept off it: a name may come that near its edge. */
const BALL_INSET = 2;
/** How far from its ball's edge a name hangs, in the stage's own units. */
const NAME_OFF = 1.2;
/** From this rank a thing is not dimmed; from `LIT_RANK` it is lit by what is chosen; from `MUST_RANK` it is the
    chosen thing or the one pointed at (the view sets the ranks). */
const SOLID_RANK = 1000;
/** With nothing chosen, the names of this many of the best connected may lie over a ball when no side is clear,
    so the middle of a dense graph is never left with no names at all. */
const HUBS_OVER = 10;
const LIT_RANK = 2000;
const MUST_RANK = 3000;
/** The chosen thing's rank: no other name lies over its ball, whatever it may lie over elsewhere. */
const CHOSEN_RANK = 4000;
/** When many things arrive as one they ease in one after another, this far apart, the last no later than this. */
const ARRIVE_GAP = 45;
const ARRIVE_MOST = 1800;
/** How many pixels tall a name is drawn before the stage scales it: sharp when flown to, light on memory. */
const NAME_PIXELS = 56;
/** How tall the time layout's marks are drawn, in pixels. */
const MARK_PIXELS = 11;
/** How far a curved link bows from the straight line between its ends, as a share of its length. */
export const LINK_BOW = 0.22;

// ---- The look, read from the page ----

const STAGE = [
  "--ds-stage-ground",
  "--ds-stage-link",
  "--ds-stage-link-lit",
  "--ds-stage-label",
  "--ds-stage-label-on-link",
  "--ds-stage-label-ground",
  "--ds-stage-halo",
  "--ds-font-body",
] as const;

type Point = { x: number; y: number; z: number };

/** Everything the stage draws with, as values WebGL and a canvas can take. */
export type Look = {
  theme: Theme;
  ground: string;
  link: string;
  linkFaint: string;
  linkLit: string;
  /** A cause's link, at rest: the same line at its full strength. */
  linkCause: string;
  label: string;
  wordsOnLink: string;
  wordsGround: string;
  halo: string;
  font: string;
  /** How much of a mark that is not lit still shows while something is chosen. */
  dim: number;
  bloom: { strength: number; radius: number; threshold: number };
  kinds: Record<string, string>;
};

/** A colour with a share of its strength, as `#rrggbbaa`; nothing where the page gave no colour. */
function faded(colour: string, share: number): string {
  if (!colour) return "";
  const alpha = Math.round(Math.min(Math.max(share, 0), 1) * 255);
  return `#${new Color(colour).getHexString()}${alpha.toString(16).padStart(2, "0")}`;
}

/** Reads the stage's tokens where `el` sits, in the theme the window is in now. */
export function readLook(el: Element, kinds: readonly string[]): Look {
  const t = readTokens(el, STAGE);
  const opacity = readNumber(el, "--ds-stage-link-opacity", 0.5);
  const dim = readNumber(el, "--ds-stage-dim", 0.2);
  const paint = readTokens(el, kinds.map(kindToken));
  return {
    theme: themeOf(el),
    ground: t["--ds-stage-ground"],
    link: faded(t["--ds-stage-link"], opacity),
    linkFaint: faded(t["--ds-stage-link"], opacity * dim),
    linkLit: t["--ds-stage-link-lit"],
    linkCause: t["--ds-stage-link"],
    label: t["--ds-stage-label"],
    wordsOnLink: t["--ds-stage-label-on-link"],
    wordsGround: t["--ds-stage-label-ground"],
    halo: t["--ds-stage-halo"],
    font: t["--ds-font-body"],
    dim,
    bloom: {
      strength: readNumber(el, "--ds-stage-bloom-strength", 0),
      radius: readNumber(el, "--ds-stage-bloom-radius", 0),
      threshold: readNumber(el, "--ds-stage-bloom-threshold", 1),
    },
    kinds: Object.fromEntries(kinds.map((k) => [k, paint[kindToken(k)]])),
  };
}

// ---- What the engine moves ----

export type StageNode = {
  id: string;
  kind: string;
  label: string;
  weight: number;
  radius: number;
  /** Lit while something is chosen: the chosen thing itself, or a neighbour of it. */
  marked: boolean;
  obj: Group;
  ball: Mesh;
  name: SpriteText | null;
  /** Holds the name beneath the ball, and is scaled so the name can be read from any distance. */
  holder: Group | null;
  /** The name is one the view shows (the label policy), and how much it matters when names would overlap. */
  named: boolean;
  rank: number;
  halo: Mesh | null;
  /** The radius its ball is drawn at now: it eases to `radius` when the thing is new or gains a connection. */
  shown: number;
  /** When its ball begins to ease in: things that arrive together come one after another. */
  from: number;
  /** The side of its ball its name hangs on. */
  side: Side;
  /** The engine's ticks it still moves freely for; at none it has found its place and only drifts (`calmForce`). */
  loose: number;
  x?: number;
  y?: number;
  z?: number;
  fx?: number;
  fy?: number;
  fz?: number;
};
export type StageLink = {
  id: string;
  /** The engine swaps each end's id for its node once it has laid the graph out. */
  source: string | StageNode;
  target: string | StageNode;
  kind: string;
  obj: Group;
  words: SpriteText | null;
  /** Its relationship is one the view puts in words (when it or its end is chosen). */
  worded: boolean;
  /** How far along the link its words sit, 0 at its start and 1 at its end. */
  along: number;
  /** Its one pulse has been sent along it, or it is owed none (S295). */
  pulsed: boolean;
};

/** The paint the nodes share: one ball shape, and one material per kind, lit and unlit. */
export class Paints {
  readonly shape = new SphereGeometry(1, 28, 18);
  private readonly balls = new Map<string, MeshLambertMaterial>();
  private readonly ring = new MeshBasicMaterial({ side: BackSide });
  private readonly spark = new MeshBasicMaterial({});
  /** The one pulse every new link sends along itself: the library draws a copy of it, in the same paint. */
  readonly pulse = new Mesh(new SphereGeometry(1.5, 12, 8), this.spark);
  private look: Look | null = null;

  ball(kind: string, lit: boolean): MeshLambertMaterial {
    const key = `${lit ? "lit" : "dim"} ${kind}`;
    let made = this.balls.get(key);
    if (!made) {
      made = new MeshLambertMaterial({ transparent: true });
      this.balls.set(key, made);
      if (this.look) this.colour(made, kind, lit, this.look);
    }
    return made;
  }

  /** The ring round the chosen node: a shell a little larger than its ball, seen from inside. */
  halo(): Material {
    return this.ring;
  }

  /** Takes a look: every material made so far, and every one made later, is in its colours. */
  repaint(look: Look) {
    this.look = look;
    for (const [key, made] of this.balls) this.colour(made, key.slice(4), key.startsWith("lit"), look);
    if (look.halo) this.ring.color.set(look.halo);
    if (look.linkLit) this.spark.color.set(look.linkLit);
  }

  /** The paint of a thing taken back, which fades by itself: its kind's colour as it is now. */
  ghost(kind: string): MeshLambertMaterial {
    const made = new MeshLambertMaterial({ transparent: true, depthWrite: false });
    const colour = this.look?.kinds[kind];
    if (colour) made.color.set(colour);
    return made;
  }

  private colour(made: MeshLambertMaterial, kind: string, lit: boolean, look: Look) {
    const colour = look.kinds[kind];
    if (colour) made.color.set(colour);
    made.opacity = lit ? 0.96 : look.dim;
    // An unlit ball must not hide what is behind it, nor feed the bloom.
    made.depthWrite = lit;
    made.needsUpdate = true;
  }

  dispose() {
    this.shape.dispose();
    this.ring.dispose();
    this.spark.dispose();
    this.pulse.geometry.dispose();
    for (const made of this.balls.values()) made.dispose();
    this.balls.clear();
  }
}

/** A thing taken back, as it fades: its ball, in a paint of its own, and when it began to go. */
type Ghost = { ball: Mesh; paint: MeshLambertMaterial; radius: number; since: number };

/**
 * What is on the stage, kept for as long as the view is open (S295): one lasting object for each thing and link,
 * found by id. `sorted` is when its names were last sorted into those that fit (`fitWords`); `ghosts` holds what
 * was taken back while it fades, and `easing` the things whose balls are still coming to their size.
 */
export type Stage = {
  nodes: StageNode[];
  links: StageLink[];
  sorted?: number;
  byId: Map<string, StageNode>;
  linkById: Map<string, StageLink>;
  ghosts: Group;
  fading: Ghost[];
  easing: Set<StageNode>;
  /** When the last frame eased what was easing. */
  eased?: number;
};

export function newStage(): Stage {
  return { nodes: [], links: [], byId: new Map(), linkById: new Map(), ghosts: new Group(), fading: [], easing: new Set(), sorted: 0 };
}

/** How far from a neighbour a new thing starts, beyond their two balls, and how far from the centre with none. */
const SEED_GAP = 5;
const SEED_CENTRE = 16;

/** A point on a ball of the given radius round `at`, a different way each time. */
function beside(at: { x: number; y: number; z: number }, radius: number) {
  const turn = Math.random() * Math.PI * 2;
  const lift = Math.acos(2 * Math.random() - 1);
  return { x: at.x + radius * Math.sin(lift) * Math.cos(turn), y: at.y + radius * Math.sin(lift) * Math.sin(turn), z: at.z + radius * Math.cos(lift) };
}

function sized(node: StageNode, degree: number) {
  node.weight = nodeWeight(degree);
  node.radius = nodeRadius(degree);
  if (node.holder) node.holder.position.normalize().multiplyScalar(node.radius + NAME_OFF);
  if (node.halo) node.halo.scale.setScalar(node.radius * 1.07 + 0.35);
}

/**
 * Brings the stage to a slice without building it again (S295): a thing or link the slice no longer holds goes,
 * one it holds that the stage does not is made, and every other keeps its object, and so its place. A new thing
 * starts beside a neighbour that already has a place, or by the centre with none. With `alive` (a map is running
 * and motion is allowed) a new thing's ball eases up from nothing, its link is owed one pulse, and a thing taken
 * back fades where it stood; otherwise all of it is done at once. Says whether anything was added or taken away.
 */
export function growStage(stage: Stage, slice: GraphSlice, paints: Paints, alive = false, now = 0, places?: ReadonlyMap<string, Point>): boolean {
  const edges = drawnEdges(slice);
  const degree = degrees(slice);
  const ids = new Set(slice.nodes.map((n) => n.id));
  const edgeIds = new Set(edges.map((e) => e.id));
  let changed = false;

  if (stage.links.some((l) => !edgeIds.has(l.id))) {
    for (const l of stage.links) if (!edgeIds.has(l.id)) stage.linkById.delete(l.id);
    stage.links = stage.links.filter((l) => edgeIds.has(l.id));
    changed = true;
  }
  if (stage.nodes.some((n) => !ids.has(n.id))) {
    for (const n of stage.nodes) {
      if (ids.has(n.id)) continue;
      stage.byId.delete(n.id);
      stage.easing.delete(n);
      if (alive && n.x !== undefined) {
        // Its ball is lifted out of the thing the library is about to remove, and left where it stood to fade.
        const paint = paints.ghost(n.kind);
        n.obj.remove(n.ball);
        n.ball.material = paint;
        n.ball.position.set(n.x, n.y ?? 0, n.z ?? 0);
        stage.ghosts.add(n.ball);
        stage.fading.push({ ball: n.ball, paint, radius: n.shown, since: now });
      }
    }
    stage.nodes = stage.nodes.filter((n) => ids.has(n.id));
    changed = true;
  }

  const fresh: StageNode[] = [];
  for (const n of slice.nodes) {
    const held = stage.byId.get(n.id);
    if (held) {
      if (held.label !== n.label) held.label = n.label;
      if (nodeWeight(degree[n.id]) !== held.weight) {
        sized(held, degree[n.id]);
        if (alive) stage.easing.add(held);
        else held.ball.scale.setScalar((held.shown = held.radius));
      }
      continue;
    }
    const radius = nodeRadius(degree[n.id]);
    const ball = new Mesh(paints.shape, paints.ball(n.kind, true));
    const shown = alive ? 0 : radius;
    // A ball of no size at all cannot be drawn: it starts as a speck.
    ball.scale.setScalar(Math.max(shown, 0.001));
    const obj = new Group();
    obj.add(ball);
    const from = now + Math.min(fresh.length * ARRIVE_GAP, ARRIVE_MOST);
    const made: StageNode = { id: n.id, kind: n.kind, label: n.label, weight: nodeWeight(degree[n.id]), radius, marked: false, obj, ball, name: null, holder: null, named: false, rank: 0, halo: null, shown, from, side: "below", loose: LOOSE_TICKS };
    // A thing the view remembers the place of takes it, and stays by it: the graph is as it was left.
    const was = places?.get(n.id);
    if (was) {
      made.x = was.x;
      made.y = was.y;
      made.z = was.z;
      made.loose = 0;
    }
    stage.nodes.push(made);
    stage.byId.set(made.id, made);
    if (alive) stage.easing.add(made);
    fresh.push(made);
    changed = true;
  }
  for (const e of edges) {
    if (stage.linkById.has(e.id)) continue;
    const made: StageLink = { id: e.id, source: e.from, target: e.to, kind: e.kind, obj: wordsGroup(), words: null, worded: false, along: 0.5, pulsed: !alive };
    stage.links.push(made);
    stage.linkById.set(made.id, made);
    changed = true;
  }

  // Each new thing starts beside a neighbour that has a place: one already shown, or a new one just given its own.
  if (fresh.length > 0 && stage.nodes.some((n) => n.x !== undefined)) {
    const near = new Map<string, string[]>();
    for (const e of edges) {
      near.set(e.from, [...(near.get(e.from) ?? []), e.to]);
      near.set(e.to, [...(near.get(e.to) ?? []), e.from]);
    }
    for (const n of fresh) {
      if (n.x !== undefined) continue;
      const by = (near.get(n.id) ?? []).map((id) => stage.byId.get(id)).find((o) => o !== undefined && o.x !== undefined);
      const at = by ? beside({ x: by.x ?? 0, y: by.y ?? 0, z: by.z ?? 0 }, by.radius + n.radius + SEED_GAP) : beside({ x: 0, y: 0, z: 0 }, SEED_CENTRE);
      n.x = at.x;
      n.y = at.y;
      n.z = at.z;
    }
  }
  return changed;
}

/** The nodes and links of a slice as the engine and the scene hold them: one lasting object each. */
export function stageOf(slice: GraphSlice, paints: Paints): Stage {
  const stage = newStage();
  growStage(stage, slice, paints);
  return stage;
}

/**
 * Once a frame: a ball that is new, or whose thing gained a connection, comes a little nearer its size, quickly
 * at first and gently at the end, and a thing taken back fades and shrinks until it is gone. `ms` is how long
 * either takes; with none, both are done at once.
 */
export function easeStage(stage: Stage, now: number, ms: number) {
  if (stage.easing.size === 0 && stage.fading.length === 0) {
    stage.eased = now;
    return;
  }
  const passed = Math.max(now - (stage.eased ?? now), 0);
  stage.eased = now;
  const share = ms > 0 ? 1 - Math.exp((-4 * passed) / ms) : 1;
  for (const n of stage.easing) {
    if (n.from > now) continue;
    n.shown += (n.radius - n.shown) * share;
    if (Math.abs(n.radius - n.shown) < 0.03) {
      n.shown = n.radius;
      stage.easing.delete(n);
    }
    n.ball.scale.setScalar(Math.max(n.shown, 0.001));
  }
  if (stage.fading.length === 0) return;
  stage.fading = stage.fading.filter((g) => {
    const gone = ms > 0 ? (now - g.since) / ms : 1;
    if (gone >= 1) {
      stage.ghosts.remove(g.ball);
      g.paint.dispose();
      return false;
    }
    g.paint.opacity = 0.96 * (1 - gone) * (1 - gone);
    g.ball.scale.setScalar(Math.max(g.radius * (1 - 0.4 * gone), 0.001));
    return true;
  });
}

/** A group that holds words, drawn after the links (`WORDS_ORDER`). */
export function wordsGroup(): Group {
  const group = new Group();
  group.renderOrder = WORDS_ORDER;
  return group;
}

function words(text: string, height: number, colour: string, look: Look): SpriteText {
  const sprite = new SpriteText(text, height, colour || undefined);
  if (look.font) sprite.fontFace = look.font;
  sprite.fontWeight = "500";
  sprite.fontSize = NAME_PIXELS;
  // Words are read before anything else: drawn last, over the balls and links, each with an edge in the
  // ground's colour so it parts from what is behind it.
  sprite.material.depthWrite = false;
  sprite.material.depthTest = false;
  sprite.renderOrder = 20;
  if (look.ground) sprite.strokeColor = look.ground;
  // Wide enough that a name lying over a ball or a link reads cleanly against its own edge, never struck through.
  sprite.strokeWidth = 1.8;
  sprite.padding = 0.35;
  plate(sprite, look);
  sprite.layers.set(WORDS_LAYER);
  return sprite;
}

/**
 * On the light stage a name sits on a soft plate of the ground's colour: an edge alone let a 1 px link or a ball
 * show through between its letters (round 2's look). The dark stage keeps the edge alone, under its bloom.
 */
function plate(sprite: SpriteText, look: Look) {
  const want = look.theme === "light" && look.ground ? faded(look.ground, 0.9) : false;
  if (sprite.backgroundColor === want) return;
  sprite.backgroundColor = want;
  sprite.borderRadius = want ? 1.2 : 0;
}

/**
 * The time layout's marks (round 2's look): each a quiet word under the band at its place across, on the words'
 * layer, sized each frame like a name (`fitMarks`). `at` is the band's foot: the marks stand this far down.
 */
export function timeMarkWords(marks: { fx: number; words: string }[], look: Look): Group {
  const group = new Group();
  for (const m of marks) {
    const sprite = words(m.words, 1, look.label, look);
    sprite.center.set(0.5, 1);
    sprite.material.opacity = 0.62;
    const holder = wordsGroup();
    holder.position.set(m.fx, 0, 0);
    holder.add(sprite);
    group.add(holder);
  }
  return group;
}

/** Takes the marks off, freeing what their words hold on the graphics card. */
export function clearMarks(group: Group) {
  for (const holder of [...group.children]) {
    for (const sprite of holder.children as SpriteText[]) {
      sprite.material.map?.dispose();
      sprite.material.dispose();
    }
    group.remove(holder);
  }
}

/** Stands the marks under the lowest ball and sizes each to a caption's height in pixels, once a frame. */
export function fitMarks(group: Group, stage: Stage, picture: Picture) {
  if (group.children.length === 0) return;
  let low = Infinity;
  for (const n of stage.nodes) if (n.y !== undefined && n.y - n.radius < low) low = n.y - n.radius;
  if (!Number.isFinite(low)) return;
  const { camera, h } = picture;
  const scale = h / (2 * Math.tan((((camera.fov ?? 50) / 2) * Math.PI) / 180));
  for (const holder of group.children) {
    holder.position.y = low - 10;
    const per = scale / Math.max(camera.position.distanceTo(holder.position), 1);
    holder.scale.setScalar(MARK_PIXELS / per);
  }
}

/**
 * Gives a node its name beneath it, or marks the one it has as shown or not; a name is drawn once and kept.
 * `rank` says how much the name matters when it would lie over another (`fitWords`).
 */
export function nameNode(node: StageNode, shown: boolean, lit: boolean, rank: number, look: Look) {
  if (shown && !node.name) {
    node.name = words(stageName(node.label), NAME_HEIGHT + node.radius * NAME_GAIN, look.label, look);
    // Hung by the middle of its top edge, so it grows downwards, away from its ball.
    node.name.center.set(0.5, 1);
    node.holder = wordsGroup();
    node.holder.position.set(0, -(node.radius + NAME_OFF), 0);
    node.holder.add(node.name);
    node.obj.add(node.holder);
  }
  node.named = shown;
  node.rank = rank;
  if (!node.name || !node.holder) return;
  if (!shown) node.holder.visible = false;
  node.name.material.opacity = lit ? 1 : Math.max(look.dim, 0.3);
  if (look.label && node.name.color !== look.label) node.name.color = look.label;
  if (look.ground && node.name.strokeColor !== look.ground) node.name.strokeColor = look.ground;
  plate(node.name, look);
}

/**
 * Lights or dims a node's ball, and rings it when it is the chosen one. `marked` says something is chosen and
 * this node is lit by it.
 */
export function lightNode(node: StageNode, lit: boolean, chosen: boolean, marked: boolean, paints: Paints) {
  node.ball.material = paints.ball(node.kind, lit);
  node.marked = marked;
  if (chosen && !node.halo) {
    node.halo = new Mesh(paints.shape, paints.halo());
    node.halo.scale.setScalar(node.radius * 1.07 + 0.35);
    node.obj.add(node.halo);
  }
  if (node.halo) node.halo.visible = chosen;
}

/**
 * Puts a link's relationship in words on a small ground of its own, or takes them off. `along` says where on the
 * link: the middle for a chosen link; for a chosen thing's links, nearer the far end, where they part.
 */
export function wordLink(link: StageLink, shown: boolean, along: number, look: Look) {
  link.along = along;
  if (shown && !link.words) {
    link.words = words(relationWords(link.kind), WORDS_HEIGHT, look.wordsOnLink, look);
    link.words.strokeWidth = 0;
    link.words.padding = [1.1, 0.5];
    link.words.borderRadius = 1.4;
    link.words.renderOrder = 21;
    link.obj.add(link.words);
  }
  link.worded = shown;
  if (!link.words) return;
  if (!shown) link.words.visible = false;
  if (look.wordsOnLink && link.words.color !== look.wordsOnLink) link.words.color = look.wordsOnLink;
  if (look.wordsGround && link.words.backgroundColor !== look.wordsGround) link.words.backgroundColor = look.wordsGround;
}

/**
 * A point on a link's curve, `along` it from its start (0) to its end (1): where its words sit. The library bows
 * a link sideways by its length times `LINK_BOW`, across the z axis (or y, for a link that runs straight along
 * z), as a curve through its two ends with one point between them that pulls it aside.
 */
export function linkPoint(start: Point, end: Point, along = 0.5, bow = LINK_BOW): Point {
  const [dx, dy, dz] = [end.x - start.x, end.y - start.y, end.z - start.z];
  const [ox, oy, oz] = dx !== 0 || dy !== 0 ? [dy, -dx, 0] : [-dz, 0, 0];
  const pull = { x: (start.x + end.x) / 2 + ox * bow, y: (start.y + end.y) / 2 + oy * bow, z: (start.z + end.z) / 2 + oz * bow };
  const [a, b, c] = [(1 - along) * (1 - along), 2 * (1 - along) * along, along * along];
  return { x: a * start.x + b * pull.x + c * end.x, y: a * start.y + b * pull.y + c * end.y, z: a * start.z + b * pull.z + c * end.z };
}

/**
 * What `fitWords` needs of the picture: the camera, the stage's room in pixels of the page, and where the glass
 * panels lie over it, asked for only when the names are placed: no name is put under a panel.
 */
export type Picture = { camera: Camera; w: number; h: number; panels?: () => { x: number; y: number; w: number; h: number }[] };
const spot = new Vector3();

/** Which way a name hangs from its ball on each side: across and up the picture. */
const HANGS: Record<Side, [number, number]> = { below: [0, -1], above: [0, 1], right: [1, 0], left: [-1, 0] };
const LEVEL = [1, 0, 0, 0, 0, 1, 0, 0];

/**
 * Keeps the words readable as the camera moves, once a frame: each name and each link's words is scaled so it
 * is drawn no smaller than can be read and no larger than a heading, and, a few times a second, the names are
 * placed (`placeNames`): beneath their balls where there is room, else beside or above them, and one with no
 * side clear of the other names, the balls and the picture's edge is left out until there is room.
 */
export function fitWords(stage: Stage, picture: Picture, now: number) {
  const { camera, w, h } = picture;
  // How many pixels one unit of the scene takes, one unit from the camera.
  const scale = h / (2 * Math.tan((((camera.fov ?? 50) / 2) * Math.PI) / 180));
  const sort = now - (stage.sorted ?? 0) >= SORT_EVERY;
  const asks: NameAsk[] = [];
  const balls: BallSpot[] = [];
  const said: NameBox[] = [];
  for (const n of stage.nodes) {
    if (n.x === undefined) continue;
    const named = n.named && n.name !== null && n.holder !== null;
    if (!named && !sort) continue;
    const per = scale / Math.max(camera.position.distanceTo(spot.set(n.x, n.y ?? 0, n.z ?? 0)), 1);
    const natural = (n.name?.textHeight ?? 1) * per;
    const tall = nameHeight(natural, NAME_LEAST, NAME_MOST);
    if (named) n.holder?.scale.setScalar(tall / natural);
    if (sort) {
      spot.project(camera);
      const [x, y] = [((spot.x + 1) / 2) * w, ((1 - spot.y) / 2) * h];
      const inView = spot.z < 1 && Math.abs(spot.x) <= 1.1 && Math.abs(spot.y) <= 1.1;
      const r = n.radius * per;
      if (inView && r > BALL_INSET) balls.push({ id: n.id, x, y, r: r - BALL_INSET, solid: n.rank >= SOLID_RANK, keep: n.rank >= CHOSEN_RANK });
      // A name whose ball has not yet begun to ease in waits for it.
      if (named && n.name && inView && n.shown > 0) {
        // The name as it is drawn, its own margin and edge included: measured short, names ran into each other.
        const high = (tall * n.name.scale.y) / Math.max(n.name.textHeight, 0.001);
        const wide = (high * n.name.scale.x) / Math.max(n.name.scale.y, 0.001);
        asks.push({ id: n.id, x, y, r: (n.radius + NAME_OFF) * per, w: wide, h: high, rank: n.rank, side: n.side, dim: n.rank < SOLID_RANK, over: n.rank >= LIT_RANK, must: n.rank >= MUST_RANK });
      } else if (n.holder) n.holder.visible = false;
    }
    if (named && !sort) n.holder?.updateMatrixWorld(true);
  }
  for (const l of stage.links) {
    if (!l.worded || !l.words) continue;
    const per = scale / Math.max(camera.position.distanceTo(l.obj.position), 1);
    const natural = l.words.textHeight * per;
    const tall = nameHeight(natural, WORDS_LEAST, WORDS_MOST);
    l.obj.scale.setScalar(tall / natural);
    l.obj.updateMatrixWorld(true);
    if (sort) {
      spot.copy(l.obj.position).project(camera);
      const high = (tall * l.words.scale.y) / l.words.textHeight;
      const wide = (high * l.words.scale.x) / Math.max(l.words.scale.y, 0.001);
      if (spot.z < 1 && Math.abs(spot.x) <= 1.1 && Math.abs(spot.y) <= 1.1) {
        said.push({ id: `link ${l.id}`, x: ((spot.x + 1) / 2) * w - wide / 2, y: ((1 - spot.y) / 2) * h - high / 2, w: wide, h: high, rank: WORDS_RANK });
      } else l.words.visible = false;
    }
  }
  if (sort) {
    stage.sorted = now;
    // The best connected, while nothing is lit, may lie over a ball: each is drawn over it with an edge.
    const hubs = asks.filter((a) => a.rank >= SOLID_RANK && a.rank < LIT_RANK).sort((a, b) => b.rank - a.rank).slice(0, HUBS_OVER);
    for (const a of hubs) a.over = true;
    // The panels come first, as words that are always kept: no name lies under one.
    const panels = (picture.panels?.() ?? []).map((p, i) => ({ id: `panel ${i}`, ...p, rank: Number.MAX_SAFE_INTEGER }));
    const placed = placeNames(asks, balls, [...panels, ...said], { w, h });
    const asked = new Set(asks.map((a) => a.id));
    // The camera's own right and up, so that beneath a ball is beneath it on the picture however it is turned.
    const e = camera.matrixWorld?.elements ?? LEVEL;
    for (const n of stage.nodes) {
      if (!n.holder || !n.name || !asked.has(n.id)) continue;
      const side = placed.names.get(n.id);
      n.holder.visible = side !== undefined;
      if (side) {
        const [across, up] = HANGS[side];
        const off = n.radius + NAME_OFF;
        n.side = side;
        n.holder.position.set((e[0] * across + e[4] * up) * off, (e[1] * across + e[5] * up) * off, (e[2] * across + e[6] * up) * off);
        n.name.center.set(across === 0 ? 0.5 : across > 0 ? 0 : 1, up === 0 ? 0.5 : up > 0 ? 0 : 1);
      }
      n.holder.updateMatrixWorld(true);
    }
    for (const l of stage.links) if (l.words && l.worded) l.words.visible = placed.words.has(`link ${l.id}`);
  }
}

/** Frees what a stage's names hold on the graphics card. */
export function disposeStage(stage: Stage) {
  for (const g of stage.fading) g.paint.dispose();
  stage.fading = [];
  for (const sprite of [...stage.nodes.map((n) => n.name), ...stage.links.map((l) => l.words)]) {
    sprite?.material.map?.dispose();
    sprite?.material.dispose();
  }
}

/**
 * Draws the names over what the bloom left, so a soft bloom never washes them out: the scene once more, the
 * words' layer only, into the same picture and against the same depths. The camera is put back as it was found.
 */
export class WordsPass extends Pass {
  constructor(
    private readonly scene: Scene,
    private readonly camera: Camera,
  ) {
    super();
    this.needsSwap = false;
  }

  render(renderer: WebGLRenderer, _writeBuffer: WebGLRenderTarget, readBuffer: WebGLRenderTarget) {
    const cleared = renderer.autoClear;
    const ground = this.scene.background;
    renderer.autoClear = false;
    // A scene with a ground of its own clears the picture to it: not this time, the picture is kept.
    this.scene.background = null;
    this.camera.layers.set(WORDS_LAYER);
    renderer.setRenderTarget(this.renderToScreen ? null : readBuffer);
    renderer.render(this.scene, this.camera);
    this.camera.layers.set(0);
    this.scene.background = ground;
    renderer.autoClear = cleared;
  }
}
