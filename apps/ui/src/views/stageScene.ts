// The 3D graph's own objects (S294, ADR 0115): a ball and a name for each node, a place for each link's words,
// the paint they share, and the pass that draws names over the bloom. Every colour comes from the page's tokens
// (tokens.css, read by `readLook`), never from here, and is read again when the theme changes.
import { BackSide, Color, Group, Mesh, MeshBasicMaterial, MeshLambertMaterial, SphereGeometry, Vector3 } from "three";
import type { Camera, Material, Scene, WebGLRenderer, WebGLRenderTarget } from "three";
import SpriteText from "three-spritetext";
import { Pass } from "three/addons/postprocessing/Pass.js";
import type { GraphSlice } from "../bindings";
import { kindToken, readNumber, readTokens, themeOf, type Theme } from "../tokens";
import { degrees, drawnEdges, nameHeight, nodeRadius, nodeWeight, relationWords, stageName, uncluttered, type NameBox } from "./stageGraph";

/** Names and links' words sit on a layer of their own, so the dark stage can draw them after the bloom. */
export const WORDS_LAYER = 1;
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
/** A ball's box is drawn in by this many pixels, so its own name, hung just beneath it, never meets it. */
const BALL_INSET = 3;
/** How many pixels tall a name is drawn before the stage scales it: sharp when flown to, light on memory. */
const NAME_PIXELS = 56;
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

/** Everything the stage draws with, as values WebGL and a canvas can take. */
export type Look = {
  theme: Theme;
  ground: string;
  link: string;
  linkFaint: string;
  linkLit: string;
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
};

/** The paint the nodes share: one ball shape, and one material per kind, lit and unlit. */
export class Paints {
  readonly shape = new SphereGeometry(1, 28, 18);
  private readonly balls = new Map<string, MeshLambertMaterial>();
  private readonly ring = new MeshBasicMaterial({ side: BackSide });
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
    for (const made of this.balls.values()) made.dispose();
    this.balls.clear();
  }
}

/** What is on the stage; `sorted` is when its names were last sorted into those that fit (`fitWords`). */
export type Stage = { nodes: StageNode[]; links: StageLink[]; sorted?: number };

/** The nodes and links of a slice as the engine and the scene hold them: one lasting object each. */
export function stageOf(slice: GraphSlice, paints: Paints): Stage {
  const degree = degrees(slice);
  const nodes = slice.nodes.map((n): StageNode => {
    const radius = nodeRadius(degree[n.id]);
    const ball = new Mesh(paints.shape, paints.ball(n.kind, true));
    ball.scale.setScalar(radius);
    const obj = new Group();
    obj.add(ball);
    return { id: n.id, kind: n.kind, label: n.label, weight: nodeWeight(degree[n.id]), radius, marked: false, obj, ball, name: null, holder: null, named: false, rank: 0, halo: null };
  });
  const links = drawnEdges(slice).map((e): StageLink => ({ id: e.id, source: e.from, target: e.to, kind: e.kind, obj: new Group(), words: null, worded: false, along: 0.5 }));
  return { nodes, links };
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
  sprite.strokeWidth = 0.8;
  sprite.padding = 0.35;
  sprite.layers.set(WORDS_LAYER);
  return sprite;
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
    node.holder = new Group();
    node.holder.position.set(0, -(node.radius + 1.2), 0);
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

type Point = { x: number; y: number; z: number };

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

/** What `fitWords` needs of the picture: the camera, and the stage's room in pixels of the page. */
export type Picture = { camera: Camera; w: number; h: number };
const spot = new Vector3();

/**
 * Keeps the words readable as the camera moves, once a frame: each name and each link's words is scaled so it
 * is drawn no smaller than can be read and no larger than a heading, and, a few times a second, the names are
 * sorted so that one which would lie over a name that matters more is left out until there is room.
 */
export function fitWords(stage: Stage, picture: Picture, now: number) {
  const { camera, w, h } = picture;
  // How many pixels one unit of the scene takes, one unit from the camera.
  const scale = h / (2 * Math.tan((((camera.fov ?? 50) / 2) * Math.PI) / 180));
  const sort = now - (stage.sorted ?? 0) >= SORT_EVERY;
  const boxes: NameBox[] = [];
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
      // A ball is kept clear of the names of things that matter less than it; its own hangs just beneath it,
      // and the name of a thing that matters more may lie over it.
      const r = n.radius * per - BALL_INSET;
      if (inView && r > 0) boxes.push({ id: `ball ${n.id}`, x: x - r, y: y - r, w: 2 * r, h: 2 * r, rank: n.rank + 0.5 });
      if (named && n.name && inView) {
        const wide = (tall * n.name.scale.x) / Math.max(n.name.scale.y, 0.001);
        boxes.push({ id: n.id, x: x - wide / 2, y: y + (n.radius + 1.2) * per, w: wide, h: tall, rank: n.rank });
      } else if (n.holder) n.holder.visible = false;
    }
    if (named) n.holder?.updateMatrixWorld(true);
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
        boxes.push({ id: `link ${l.id}`, x: ((spot.x + 1) / 2) * w - wide / 2, y: ((1 - spot.y) / 2) * h - high / 2, w: wide, h: high, rank: WORDS_RANK });
      } else l.words.visible = false;
    }
  }
  if (sort) {
    stage.sorted = now;
    const kept = uncluttered(boxes);
    const seen = new Set(boxes.map((b) => b.id));
    for (const n of stage.nodes) if (n.holder && seen.has(n.id)) n.holder.visible = kept.has(n.id);
    for (const l of stage.links) if (l.words && seen.has(`link ${l.id}`)) l.words.visible = kept.has(`link ${l.id}`);
  }
}

/** Frees what a stage's names hold on the graphics card. */
export function disposeStage(stage: Stage) {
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
