// What a graph view holds of the graph's feed (S295, ADR 0115): the things and links the core said are drawn,
// less what it said was taken back, applied as given and in the order given. Nothing here decides what is new
// or what is drawn: the core does, and hands only the things it draws (S301), with the count of those it does not.
import type { GraphEdgeView, GraphGrowth, GraphNodeView, GraphSlice } from "../bindings";

export type Feed = {
  nodes: Map<string, GraphNodeView>;
  edges: Map<string, GraphEdgeView>;
  /** The last change of the core's record this holds: what the next read asks from. */
  since: number;
  /** How many things the graph holds that the core does not draw, as its last read said. */
  hidden: number;
  /** Counts the times the core said to start again from nothing: a view is built afresh for each. */
  epoch: number;
  /** Something changed since the stored graph was last read for evidence and dates. */
  unsettled: boolean;
};

export function newFeed(): Feed {
  return { nodes: new Map(), edges: new Map(), since: 0, hidden: 0, epoch: 0, unsettled: true };
}

/**
 * Applies one read of the feed as the core gave it: start again if told to, then the links and things taken
 * back (or taken from view), then the things and links stored (or brought into view). Says whether anything
 * drawn could have changed. A thing already held and a link with an end that is not held are passed over, so a
 * read applied twice does no harm.
 */
export function applyGrowth(feed: Feed, growth: GraphGrowth): boolean {
  let changed = false;
  if (growth.restart) {
    changed = feed.nodes.size > 0 || feed.edges.size > 0;
    feed.nodes.clear();
    feed.edges.clear();
    feed.epoch += 1;
  }
  for (const id of growth.goneEdges) changed = feed.edges.delete(id) || changed;
  for (const id of growth.goneNodes) changed = feed.nodes.delete(id) || changed;
  for (const node of growth.nodes) {
    if (feed.nodes.has(node.id)) continue;
    feed.nodes.set(node.id, { ...node });
    changed = true;
  }
  for (const edge of growth.edges) {
    if (feed.edges.has(edge.id) || !feed.nodes.has(edge.from) || !feed.nodes.has(edge.to)) continue;
    feed.edges.set(edge.id, { ...edge });
    changed = true;
  }
  if (feed.hidden !== growth.hidden) {
    feed.hidden = growth.hidden;
    changed = true;
  }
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

/** What a view is handed: the things and links drawn, how many things are not, and which building it is. */
export type FeedView = { slice: GraphSlice; hidden: number; epoch: number };

/** The feed as a view draws it: fresh lists of the same things and links, in the order the core handed them. */
export function viewOf(feed: Feed): FeedView {
  return { slice: { nodes: [...feed.nodes.values()], edges: [...feed.edges.values()] }, hidden: feed.hidden, epoch: feed.epoch };
}
