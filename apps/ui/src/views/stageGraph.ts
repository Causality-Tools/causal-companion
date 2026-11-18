// What the 3D graph decides before it draws, as plain functions over the slice the core handed (S294, ADR 0115):
// how big a node is, which names show, what is lit when something is chosen, and how a kind or a relationship
// reads in words. Nothing here knows three.js or the page, so a test holds each rule.
import type { GraphEdgeView, GraphNodeView, GraphSlice } from "../bindings";

/** What the person chose on the stage: a node, a link, or nothing. */
export type Chosen = { node: string } | { edge: string } | null;

/** Up to this many things, every one carries its name (`assumption`: the story's 150). */
export const NAMES_FOR_ALL = 150;
/** Beyond it, this many of the best connected keep theirs (`assumption`). */
export const NAMES_FOR_BEST = 40;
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

/** The kinds in the slice with how many things each has, the most first; a tie goes by name. */
export function kindCounts(nodes: GraphNodeView[]): { kind: string; count: number }[] {
  const counts = new Map<string, number>();
  for (const n of nodes) counts.set(n.kind, (counts.get(n.kind) ?? 0) + 1);
  return [...counts].map(([kind, count]) => ({ kind, count })).sort((a, b) => b.count - a.count || a.kind.localeCompare(b.kind));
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

/** What the layout's engine moves: a place and a speed on each axis. */
type Moving = { x?: number; y?: number; z?: number; vx?: number; vy?: number; vz?: number };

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
