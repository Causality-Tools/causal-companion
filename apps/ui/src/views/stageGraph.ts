// What the 3D graph decides before it draws, as plain functions over the slice the core handed (S294, ADR 0115):
// how big a node is, which names show, what is lit when something is chosen, and how a kind or a relationship
// reads in words. Nothing here knows three.js or the page, so a test holds each rule.
import type { GraphEdgeView, GraphNodeView, GraphSlice } from "../bindings";
import { BASE_KINDS } from "../tokens";

/** What the person chose on the stage: a node, a link, or nothing. */
export type Chosen = { node: string } | { edge: string } | null;

/** Up to this many things, every one carries its name, and the stage places those there is room for: a budget tied
    to the count lost most names in one beat at 150 (round 2's look) (`assumption`). */
export const NAMES_FOR_ALL = 320;
/** Beyond it, this many of the best connected keep theirs (`assumption`). */
export const NAMES_FOR_BEST = 160;
/** A name longer than this is cut on the stage; the card has it whole. */
export const NAME_LENGTH = 34;
/** The library's own unit for a node's radius: radius = cbrt(weight) x this. */
export const NODE_UNIT = 4;
/** No hub grows past the weight of this many connections. */
const HEAVIEST = 63;

/** The links both of whose ends are in the slice: the only ones drawn. */
export function drawnEdges(slice: GraphSlice): GraphEdgeView[] {
  const ids = new Set(slice.nodes.map((n) => n.id));
  return slice.edges.filter((e) => ids.has(e.from) && ids.has(e.to));
}

/** How many drawn links touch each node. */
export function degrees(slice: GraphSlice): Record<string, number> {
  const out: Record<string, number> = Object.fromEntries(slice.nodes.map((n) => [n.id, 0]));
  for (const e of drawnEdges(slice)) {
    out[e.from] += 1;
    out[e.to] += 1;
  }
  return out;
}

/** A node's weight by its connections: its volume grows with them, so a hub reads as one without hiding the rest. */
export function nodeWeight(degree: number): number {
  return 1 + Math.min(Math.max(degree, 0), HEAVIEST);
}

/** A node's radius on the stage, by its connections. */
export function nodeRadius(degree: number): number {
  return Math.cbrt(nodeWeight(degree)) * NODE_UNIT;
}

/** A name as the stage draws it: whole when short, cut with an ellipsis when long. */
export function stageName(label: string): string {
  const name = label.trim();
  return name.length <= NAME_LENGTH ? name : `${name.slice(0, NAME_LENGTH - 1).trimEnd()}…`;
}

/** Whether a link says what led to what: drawn stronger than one that only says who, when or where (S428). */
export function isCause(kind: string): boolean {
  return ["caused", "contributed to"].includes(relationWords(kind));
}

/** What is lit when something is chosen: a node with its links and neighbours, or a link with its two ends. */
export function litBy(slice: GraphSlice, chosen: Chosen): { nodes: Set<string>; edges: Set<string> } {
  const nodes = new Set<string>();
  const edges = new Set<string>();
  if (!chosen) return { nodes, edges };
  for (const e of drawnEdges(slice)) {
    if ("node" in chosen ? e.from === chosen.node || e.to === chosen.node : e.id === chosen.edge) {
      edges.add(e.id);
      nodes.add(e.from);
      nodes.add(e.to);
    }
  }
  if ("node" in chosen && slice.nodes.some((n) => n.id === chosen.node)) nodes.add(chosen.node);
  return { nodes, edges };
}

/**
 * The nodes whose names show. Up to `NAMES_FOR_ALL` things, all of them; beyond it the best connected, the chosen
 * with its neighbours, and the one pointed at. Ties go by name, so the same slice always names the same things.
 */
export function namesShown(slice: GraphSlice, chosen: Chosen, pointed: string | null = null): Set<string> {
  if (slice.nodes.length <= NAMES_FOR_ALL) return new Set(slice.nodes.map((n) => n.id));
  const degree = degrees(slice);
  const best = [...slice.nodes]
    .sort((a, b) => degree[b.id] - degree[a.id] || a.label.localeCompare(b.label) || a.id.localeCompare(b.id))
    .slice(0, NAMES_FOR_BEST)
    .map((n) => n.id);
  const shown = new Set([...best, ...litBy(slice, chosen).nodes]);
  if (pointed !== null && slice.nodes.some((n) => n.id === pointed)) shown.add(pointed);
  return shown;
}

/** The links whose relationship is in words on the stage: the chosen link, or every link of the chosen node. */
export function wordsShown(slice: GraphSlice, chosen: Chosen): Set<string> {
  return litBy(slice, chosen).edges;
}

/** A relationship as the stage says it: `SIGNED_BY` reads "signed by". */
export function relationWords(kind: string): string {
  return kind.replace(/_/g, " ").trim().toLowerCase();
}

/** A kind as a panel says it: `ORGANISATION` reads "Organisation", a module's `module.TYPE` "Module: type". */
export function kindWords(kind: string): string {
  const words = kind.replace(/_/g, " ").trim().toLowerCase();
  const [first, ...rest] = words.split(".");
  const said = rest.length > 0 ? `${first}: ${rest.join(" ")}` : first;
  return said.charAt(0).toUpperCase() + said.slice(1);
}

/**
 * The kinds in the slice with how many things each has, in the palette's own order and then by name: a kind
 * keeps its row however the counts change, so the panel never shuffles while a map runs.
 */
export function kindCounts(nodes: GraphNodeView[]): { kind: string; count: number }[] {
  const counts = new Map<string, number>();
  for (const n of nodes) counts.set(n.kind, (counts.get(n.kind) ?? 0) + 1);
  const place = (kind: string) => {
    const at = (BASE_KINDS as readonly string[]).indexOf(kind.trim().toUpperCase());
    return at < 0 ? BASE_KINDS.length : at;
  };
  return [...counts].map(([kind, count]) => ({ kind, count })).sort((a, b) => place(a.kind) - place(b.kind) || a.kind.localeCompare(b.kind));
}

/** One connection of a chosen node: the link, and the thing at its other end. */
export type Connection = { edge: GraphEdgeView; other: GraphNodeView };

/** A node's connections, those going out of it and those coming in, in the order the core handed them. */
export function connectionsOf(slice: GraphSlice, node: string): { out: Connection[]; into: Connection[] } {
  const byId = new Map(slice.nodes.map((n) => [n.id, n]));
  const out: Connection[] = [];
  const into: Connection[] = [];
  for (const edge of drawnEdges(slice)) {
    const far = edge.from === node ? byId.get(edge.to) : edge.to === node ? byId.get(edge.from) : undefined;
    if (!far) continue;
    (edge.from === node ? out : into).push({ edge, other: far });
  }
  return { out, into };
}

/** How many things and links the stage draws, in words: "1 thing, no links". */
export function countWords(count: number, one: string, many: string): string {
  return `${count === 0 ? "No" : count.toLocaleString("en-GB")} ${count === 1 ? one : many}`;
}

/** A name as it would sit on the picture: its box in pixels, and how much it matters. */
export type NameBox = { id: string; x: number; y: number; w: number; h: number; rank: number };

/**
 * Which names are drawn when some would lie over others: the ones that matter most keep their place, and a
 * name that would touch one already kept is left out. A tie goes by id, so a still picture never flickers.
 */
export function uncluttered(boxes: NameBox[], gap = 2): Set<string> {
  const kept: NameBox[] = [];
  for (const box of [...boxes].sort((a, b) => b.rank - a.rank || a.id.localeCompare(b.id))) {
    const clear = kept.every((k) => box.x + box.w + gap <= k.x || k.x + k.w + gap <= box.x || box.y + box.h + gap <= k.y || k.y + k.h + gap <= box.y);
    if (clear) kept.push(box);
  }
  return new Set(kept.map((k) => k.id));
}

/** Where a name sits by its ball: beneath it when there is room, else beside or above it. */
export type Side = "below" | "right" | "left" | "above";
/** How far inside the picture's edge a name keeps, in pixels. */
const EDGE = 8;
export const SIDES: readonly Side[] = ["below", "right", "left", "above"];
/** A ball on the picture, in pixels; `solid` when it is not dimmed; `keep` when no other name may lie over it (the chosen). */
export type BallSpot = { id: string; x: number; y: number; r: number; solid: boolean; keep?: boolean };
/**
 * A name asking for a place by its ball: the ball's middle and how far from it the name begins, the name's
 * size, how much it matters, and the side it had, which it keeps when it can. `dim` names keep clear of every
 * ball, the rest of the solid ones; `over` may lie over a ball when no side is clear of them; `must` is shown
 * whatever it meets.
 */
export type NameAsk = { id: string; x: number; y: number; r: number; w: number; h: number; rank: number; side?: Side; dim?: boolean; over?: boolean; must?: boolean };

/** The box a name takes on a side of its ball. */
export function nameBox(ask: NameAsk, side: Side): NameBox {
  const at =
    side === "below"
      ? { x: ask.x - ask.w / 2, y: ask.y + ask.r }
      : side === "above"
        ? { x: ask.x - ask.w / 2, y: ask.y - ask.r - ask.h }
        : side === "right"
          ? { x: ask.x + ask.r, y: ask.y - ask.h / 2 }
          : { x: ask.x - ask.r - ask.w, y: ask.y - ask.h / 2 };
  return { id: ask.id, ...at, w: ask.w, h: ask.h, rank: ask.rank };
}

/**
 * Where each name is drawn so that none lies over another, over a ball, or off the picture's edge. Names and
 * links' words are taken in the order they matter (a tie goes by id, so a still picture never flickers); a
 * name tries the side it had, then beneath, right, left and above its ball, and takes the first that is clear
 * of every name and word already placed, of every other thing's ball, and of the edge. A name with no clear
 * side is left out until there is room, unless it may lie `over` a ball or `must` be shown. Gives each placed
 * name its side, and the words that kept their place.
 */
export function placeNames(asks: NameAsk[], balls: BallSpot[], words: NameBox[], room: { w: number; h: number }, gap = 5): { names: Map<string, Side>; words: Set<string> } {
  const kept: NameBox[] = [];
  const names = new Map<string, Side>();
  const said = new Set<string>();
  const apart = (a: NameBox, b: NameBox) => a.x + a.w + gap <= b.x || b.x + b.w + gap <= a.x || a.y + a.h + gap / 2 <= b.y || b.y + b.h + gap / 2 <= a.y;
  const offBall = (box: NameBox, own: string, dim: boolean) =>
    balls.every((b) => {
      if (b.id === own || (!b.solid && !dim)) return true;
      const dx = Math.max(box.x - b.x, 0, b.x - box.x - box.w);
      const dy = Math.max(box.y - b.y, 0, b.y - box.y - box.h);
      return Math.hypot(dx, dy) >= b.r + 1;
    });
  // A margin wide enough for a name's edge: at 2 px a name placed at the side was cut by the window's edge.
  const inside = (box: NameBox) => box.x >= EDGE && box.y >= EDGE && box.x + box.w <= room.w - EDGE && box.y + box.h <= room.h - EDGE;
  const offKept = (box: NameBox, own: string) =>
    balls.every((b) => !b.keep || b.id === own || Math.hypot(Math.max(box.x - b.x, 0, b.x - box.x - box.w), Math.max(box.y - b.y, 0, b.y - box.y - box.h)) >= b.r + 1);
  const all = [...asks.map((ask) => ({ ask, word: null as NameBox | null, rank: ask.rank, id: ask.id })), ...words.map((word) => ({ ask: null as NameAsk | null, word, rank: word.rank, id: word.id }))];
  for (const { ask, word } of all.sort((a, b) => b.rank - a.rank || a.id.localeCompare(b.id))) {
    if (word) {
      if (kept.every((k) => apart(word, k))) {
        kept.push(word);
        said.add(word.id);
      }
      continue;
    }
    if (!ask) continue;
    const sides = ask.side ? [ask.side, ...SIDES.filter((s) => s !== ask.side)] : SIDES;
    const boxes = sides.map((side) => ({ side, box: nameBox(ask, side) }));
    const free = boxes.filter(({ box }) => kept.every((k) => apart(box, k)));
    const found =
      free.find(({ box }) => inside(box) && offBall(box, ask.id, ask.dim === true)) ??
      (ask.over || ask.must
        ? (free.find(({ box }) => inside(box) && offKept(box, ask.id)) ??
          (ask.must ? (free.find(({ box }) => inside(box)) ?? boxes.find(({ box }) => inside(box)) ?? free[0] ?? boxes[0]) : undefined))
        : undefined);
    if (!found) continue;
    kept.push(found.box);
    names.set(ask.id, found.side);
  }
  return { names, words: said };
}

/** How tall a name is drawn, in pixels: as the scene has it, but never too small to read nor too large to bear. */
export function nameHeight(natural: number, least: number, most: number): number {
  return Math.min(Math.max(natural, least), most);
}

export type Triple = [number, number, number];
const dot = (a: Triple, b: Triple) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: Triple, b: Triple): Triple => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const unit = (a: Triple): Triple => {
  const long = Math.hypot(a[0], a[1], a[2]) || 1;
  return [a[0] / long, a[1] / long, a[2] / long];
};

/**
 * Where a camera stands to have every ball in its picture, looking the way it looks now: the point to look at,
 * and how far back from it. `towards` points from the graph to the camera, `up` is the camera's up, `angle` is
 * the picture's angle top to bottom in degrees, `shape` its width over its height, and `across` and `down` the
 * share of the picture's width and height the graph may fill.
 */
export function fitCamera(
  balls: { at: Triple; radius: number }[],
  towards: Triple,
  up: Triple,
  angle: number,
  shape: number,
  across: number,
  down: number,
): { centre: Triple; back: number } {
  if (balls.length === 0) return { centre: [0, 0, 0], back: 100 };
  const out = unit(towards);
  const right = unit(cross(up, out));
  const above = cross(out, right);
  const placed = balls.map((b) => ({ u: dot(b.at, right), v: dot(b.at, above), w: dot(b.at, out), r: b.radius }));
  const mid = (low: number[], high: number[]) => (Math.min(...low) + Math.max(...high)) / 2;
  const u = mid(placed.map((p) => p.u - p.r), placed.map((p) => p.u + p.r));
  const v = mid(placed.map((p) => p.v - p.r), placed.map((p) => p.v + p.r));
  const w = placed.reduce((sum, p) => sum + p.w, 0) / placed.length;
  const tall = Math.tan(((angle / 2) * Math.PI) / 180) * Math.max(down, 0.1);
  const wide = Math.tan(((angle / 2) * Math.PI) / 180) * shape * Math.max(across, 0.1);
  const back = Math.max(...placed.map((p) => p.w - w + Math.max((Math.abs(p.u - u) + p.r) / wide, (Math.abs(p.v - v) + p.r) / tall)));
  return { centre: [right[0] * u + above[0] * v + out[0] * w, right[1] * u + above[1] * v + out[1] * w, right[2] * u + above[2] * v + out[2] * w], back };
}

/** A box on the picture, in pixels from its top left. */
export type Box = { x: number; y: number; w: number; h: number };

/**
 * The room a fitted graph is drawn in, inside a picture `w` by `h` (S303): clear of the controls above it (their
 * foot is `top`) and of the kinds' panel at whichever side it stands, with `edge` pixels kept at the other sides.
 * Gives the share of the width and height the graph may fill and how far the room's middle lies from the
 * picture's, across and down. Round 2 kept the kinds' width off both sides, and at the centre, under the
 * document's chooser, the graph had half the stage's width and a quarter of its room.
 */
export function fitRoom(w: number, h: number, top: number, kinds: Box | null, edge: number): { across: number; down: number; dx: number; dy: number } {
  let [left, right] = [edge, w - edge];
  if (kinds && kinds.w > 0 && kinds.h > 0) {
    if (kinds.x + kinds.w / 2 >= w / 2) right = Math.min(right, kinds.x - edge / 2);
    else left = Math.max(left, kinds.x + kinds.w + edge / 2);
  }
  // Never less than half the picture each way: a panel that would leave less is drawn over instead.
  if (right - left < w / 2) [left, right] = [Math.min(left, w / 2), Math.min(left, w / 2) + w / 2];
  let [upper, lower] = [Math.max(top, edge), h - edge];
  if (lower - upper < h / 2) [upper, lower] = [h / 2 - edge, h - edge];
  return { across: (right - left) / w, down: (lower - upper) / h, dx: (left + right) / 2 - w / 2, dy: (upper + lower) / 2 - h / 2 };
}

/**
 * Where a camera stands and looks so that the thing at `at` is drawn off the picture's middle, `across` pixels
 * to the right of it and `down` pixels below: in the room a card leaves beside it. `towards` points from the
 * thing to the camera, `back` is how far away it stands, `angle` the picture's angle top to bottom in degrees
 * and `tall` its height in pixels.
 */
export function aimAside(at: Triple, towards: Triple, up: Triple, back: number, angle: number, tall: number, across: number, down: number): { looks: Triple; stands: Triple } {
  const out = unit(towards);
  const right = unit(cross(up, out));
  const above = cross(out, right);
  const per = (2 * back * Math.tan(((angle / 2) * Math.PI) / 180)) / Math.max(tall, 1);
  const looks = at.map((c, i) => c - right[i] * across * per + above[i] * down * per) as Triple;
  return { looks, stands: looks.map((c, i) => c + out[i] * back) as Triple };
}

/** What the layout's engine moves: a place and a speed on each axis. */
type Moving = { x?: number; y?: number; z?: number; vx?: number; vy?: number; vz?: number };

/** How many of the engine's ticks a new thing moves freely for, finding its place. */
export const LOOSE_TICKS = 160;

/**
 * Keeps what has found its place nearly still when the engine is heated again (S295): the engine starts from
 * full heat whenever a thing or a link arrives, which would throw the whole graph about. A thing is `loose` for
 * its first ticks and moves freely; after that its speed is cut to `share` of what the forces gave it, so it
 * drifts towards its new place and never jumps; and its speed is never more than `most` units a tick, so a link
 * that joins two things far apart draws them together slowly rather than jolting their neighbours (round 2's
 * look: a joining link moved settled things 24 to 113 units in a second). Added to the engine after every other
 * force, so it has the last word on each tick.
 */
export function calmForce(share: number, most = Number.POSITIVE_INFINITY): (() => void) & { initialize(nodes: (Moving & { loose?: number })[]): void } {
  let moving: (Moving & { loose?: number })[] = [];
  const force = () => {
    for (const n of moving) {
      if ((n.loose ?? 0) > 0) {
        n.loose = (n.loose ?? 0) - 1;
        continue;
      }
      n.vx = (n.vx ?? 0) * share;
      n.vy = (n.vy ?? 0) * share;
      n.vz = (n.vz ?? 0) * share;
      const speed = Math.hypot(n.vx, n.vy, n.vz);
      if (speed > most) {
        const cut = most / speed;
        n.vx *= cut;
        n.vy *= cut;
        n.vz *= cut;
      }
    }
  };
  return Object.assign(force, {
    initialize(nodes: (Moving & { loose?: number })[]) {
      moving = nodes;
    },
  });
}

/**
 * Whether a camera that follows the graph should move (S295): not for a small change, which would have it pump
 * in and out as each link lands. It moves when the graph has outgrown the picture (`back` beyond where it
 * stands by more than a twentieth), when the graph has drifted off its middle by more than a tenth of the
 * distance, or, only once the layout is `still`, when it stands so far back that the graph fills under
 * three quarters of the room it could.
 */
export function shouldFollow(stands: number, back: number, drift: number, still: boolean): boolean {
  if (back > stands * 1.05) return true;
  if (drift > stands * 0.1) return true;
  return still && back < stands * 0.75;
}

/**
 * A soft pull towards the middle for the layout's engine, so things with no link stay by the graph and do not
 * drift off the stage. The engine calls it each tick with how warm the layout still is.
 */
export function gatherForce(strength: number): ((warmth: number) => void) & { initialize(nodes: Moving[]): void } {
  let moving: Moving[] = [];
  const force = (warmth: number) => {
    for (const n of moving) {
      n.vx = (n.vx ?? 0) - (n.x ?? 0) * strength * warmth;
      n.vy = (n.vy ?? 0) - (n.y ?? 0) * strength * warmth;
      n.vz = (n.vz ?? 0) - (n.z ?? 0) * strength * warmth;
    }
  };
  return Object.assign(force, {
    initialize(nodes: Moving[]) {
      moving = nodes;
    },
  });
}
