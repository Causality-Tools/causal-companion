// What a graph view holds of the graph's feed (S295, ADR 0115): the things and links the core said were stored,
// less what it said was taken back, applied as given and in the order given. Nothing here decides what is new:
// the core does. What is decided here is only what is drawn when there is more than a view can draw.
import type { GraphEdgeView, GraphGrowth, GraphNodeView, GraphSlice } from "../bindings";

/** Up to this many things are drawn (`assumption`: the story's 2,000); beyond it the best connected are kept. */
export const DRAWN_MOST = 2000;

export type Feed = {
  nodes: Map<string, GraphNodeView>;
  edges: Map<string, GraphEdgeView>;
  /** The last change of the core's record this holds: what the next read asks from. */
  since: number;
  /** The things drawn when there are more than can be: none while every thing is. */
  kept: Set<string> | null;
  /** Counts the times the core said to start again from nothing: a view is built afresh for each. */
  epoch: number;
  /** Something changed since the stored graph was last read for evidence and dates. */
  unsettled: boolean;
};

export function newFeed(): Feed {
  return { nodes: new Map(), edges: new Map(), since: 0, kept: null, epoch: 0, unsettled: true };
}

/**
 * Applies one read of the feed as the core gave it: start again if told to, then the links and things taken
 * back, then the things and links stored. Says whether anything drawn could have changed. A thing already held
 * and a link with an end that is not held are passed over, so a read applied twice does no harm.
 */
export function applyGrowth(feed: Feed, growth: GraphGrowth, most = DRAWN_MOST): boolean {
  let changed = false;
  if (growth.restart) {
    changed = feed.nodes.size > 0 || feed.edges.size > 0;
    feed.nodes.clear();
    feed.edges.clear();
    feed.kept = null;
    feed.epoch += 1;
  }
  for (const id of growth.goneEdges) changed = feed.edges.delete(id) || changed;
  for (const id of growth.goneNodes) {
    changed = feed.nodes.delete(id) || changed;
    feed.kept?.delete(id);
  }
  for (const node of growth.nodes) {
    if (feed.nodes.has(node.id)) continue;
    // The first thing past what can be drawn: what is drawn so far is kept, and stays.
    if (feed.kept === null && feed.nodes.size >= most) feed.kept = new Set(feed.nodes.keys());
    feed.nodes.set(node.id, { ...node });
    if (feed.kept !== null && feed.kept.size < most) feed.kept.add(node.id);
    changed = true;
  }
  for (const edge of growth.edges) {
    if (feed.edges.has(edge.id) || !feed.nodes.has(edge.from) || !feed.nodes.has(edge.to)) continue;
    feed.edges.set(edge.id, { ...edge });
    changed = true;
  }
  if (feed.kept !== null && feed.nodes.size <= most) feed.kept = null;
  feed.since = growth.newest;
  if (changed) feed.unsettled = true;
  return changed;
}

/**
 * Takes from a slice of the stored graph what the feed does not carry: each link's evidence, and a date found
 * for a thing after it was stored. Only what the feed already holds is touched; says whether anything changed.
 */
export function mergeSlice(feed: Feed, slice: GraphSlice): boolean {
  let changed = false;
  for (const node of slice.nodes) {
    const held = feed.nodes.get(node.id);
    if (!held || (held.date ?? null) === (node.date ?? null)) continue;
    feed.nodes.set(node.id, { ...held, date: node.date ?? undefined });
    changed = true;
  }
  for (const edge of slice.edges) {
    const held = feed.edges.get(edge.id);
    if (!held || held.evidence !== undefined) continue;
    feed.edges.set(edge.id, { ...held, evidence: edge.evidence ?? [] });
    changed = true;
  }
  return changed;
}

/** The thing to read the stored graph around for a chosen thing's or link's evidence; none when it is all held. */
export function evidenceAround(feed: Feed, chosen: string): string | null {
  const link = feed.edges.get(chosen);
  if (link) return link.evidence === undefined ? link.from : null;
  if (!feed.nodes.has(chosen)) return null;
  for (const edge of feed.edges.values()) {
    if ((edge.from === chosen || edge.to === chosen) && edge.evidence === undefined) return chosen;
  }
  return null;
}

/**
 * When there are more things than can be drawn, chooses afresh which are: the best connected, a tie going to
 * the thing stored first. Done as a view opens and as a map ends, never while one runs, so nothing drawn
 * leaves the picture while a person watches it grow.
 */
export function keepBestConnected(feed: Feed, most = DRAWN_MOST): boolean {
  if (feed.nodes.size <= most) {
    const changed = feed.kept !== null;
    feed.kept = null;
    return changed;
  }
  const degree = new Map<string, number>();
  for (const edge of feed.edges.values()) {
    degree.set(edge.from, (degree.get(edge.from) ?? 0) + 1);
    degree.set(edge.to, (degree.get(edge.to) ?? 0) + 1);
  }
  const order = [...feed.nodes.keys()];
  const place = new Map(order.map((id, i) => [id, i]));
  order.sort((a, b) => (degree.get(b) ?? 0) - (degree.get(a) ?? 0) || (place.get(a) ?? 0) - (place.get(b) ?? 0));
  const kept = new Set(order.slice(0, most));
  const before = feed.kept;
  feed.kept = kept;
  return before === null || before.size !== kept.size || [...kept].some((id) => !before.has(id));
}

/** What a view is handed: the things and links drawn, how many things are not, and which building it is. */
export type FeedView = { slice: GraphSlice; hidden: number; epoch: number };

/** The feed as a view draws it: fresh lists of the same things and links, in the order they were stored. */
export function viewOf(feed: Feed): FeedView {
  const kept = feed.kept;
  const nodes = kept === null ? [...feed.nodes.values()] : [...feed.nodes.values()].filter((n) => kept.has(n.id));
  const edges = kept === null ? [...feed.edges.values()] : [...feed.edges.values()].filter((e) => kept.has(e.from) && kept.has(e.to));
  return { slice: { nodes, edges }, hidden: feed.nodes.size - nodes.length, epoch: feed.epoch };
}
