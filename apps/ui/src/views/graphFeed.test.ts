// S295: what a graph view holds of the core's feed. Each read is applied as given; only what is drawn when there
// is more than a view draws is decided here.
import { describe, expect, it } from "vitest";
import type { GraphGrowth } from "../bindings";
import { applyGrowth, evidenceAround, keepBestConnected, mergeSlice, newFeed, viewOf } from "./graphFeed";

const thing = (id: string) => ({ id, label: `Thing ${id}`, kind: "person" });
const link = (from: string, to: string) => ({ id: `${from}|KNOWS|${to}`, from, to, kind: "KNOWS", reason: `${from} wrote to ${to}` });
const read = (over: Partial<GraphGrowth>): GraphGrowth => ({ nodes: [], edges: [], goneNodes: [], goneEdges: [], newest: 0, more: false, restart: false, ...over }) as GraphGrowth;

describe("the graph's feed as a view holds it (S295)", () => {
  it("adds what a read says was stored, in the order given, and keeps the things and links it already held", () => {
    const feed = newFeed();
    expect(applyGrowth(feed, read({ nodes: [thing("a"), thing("b")], edges: [link("a", "b")], newest: 3 }))).toBe(true);
    const first = viewOf(feed);
    expect(applyGrowth(feed, read({ nodes: [thing("c")], edges: [link("b", "c")], newest: 5 }))).toBe(true);
    const second = viewOf(feed);
    expect(second.slice.nodes.map((n) => n.id)).toEqual(["a", "b", "c"]);
    expect(second.slice.edges.map((e) => e.id)).toEqual(["a|KNOWS|b", "b|KNOWS|c"]);
    // A fresh list of the same things: what a view drew for one it keeps.
    expect(second.slice).not.toBe(first.slice);
    expect(second.slice.nodes[0]).toBe(first.slice.nodes[0]);
    expect(second.slice.edges[0]).toBe(first.slice.edges[0]);
    expect(feed.since).toBe(5);
    // A read with nothing in it changes nothing but the number to ask from.
    expect(applyGrowth(feed, read({ newest: 6 }))).toBe(false);
    expect(feed.since).toBe(6);
  });

  it("takes back what a read says is gone, links before things, before it adds", () => {
    const feed = newFeed();
    applyGrowth(feed, read({ nodes: [thing("a"), thing("b"), thing("c")], edges: [link("a", "b"), link("b", "c")], newest: 5 }));
    applyGrowth(feed, read({ goneEdges: ["a|KNOWS|b"], goneNodes: ["a"], nodes: [thing("d")], edges: [link("d", "c")], newest: 9 }));
    const { slice } = viewOf(feed);
    expect(slice.nodes.map((n) => n.id)).toEqual(["b", "c", "d"]);
    expect(slice.edges.map((e) => e.id)).toEqual(["b|KNOWS|c", "d|KNOWS|c"]);
  });

  it("starts again from nothing when told to, and says it is another building", () => {
    const feed = newFeed();
    applyGrowth(feed, read({ nodes: [thing("a"), thing("b")], edges: [link("a", "b")], newest: 40 }));
    expect(viewOf(feed).epoch).toBe(0);
    applyGrowth(feed, read({ restart: true, nodes: [thing("x")], newest: 1 }));
    const view = viewOf(feed);
    expect(view.epoch).toBe(1);
    expect(view.slice.nodes.map((n) => n.id)).toEqual(["x"]);
    expect(view.slice.edges).toEqual([]);
    expect(feed.since).toBe(1);
  });

  it("passes over a thing it holds and a link with an end it does not, so a read applied twice does no harm", () => {
    const feed = newFeed();
    const once = read({ nodes: [thing("a"), thing("b")], edges: [link("a", "b"), link("a", "z")], newest: 3 });
    applyGrowth(feed, once);
    expect(applyGrowth(feed, once)).toBe(false);
    expect(viewOf(feed).slice.nodes).toHaveLength(2);
    expect(viewOf(feed).slice.edges.map((e) => e.id)).toEqual(["a|KNOWS|b"]);
    expect(applyGrowth(feed, read({ goneNodes: ["never"], goneEdges: ["never|KNOWS|there"], newest: 4 }))).toBe(false);
  });

  it("draws no more than it can: what is drawn stays while a map runs, and the rest is counted as not shown", () => {
    const feed = newFeed();
    applyGrowth(feed, read({ nodes: [thing("a"), thing("b"), thing("c")], edges: [link("a", "b")], newest: 4 }), 3);
    expect(viewOf(feed).hidden).toBe(0);
    // Two more than can be drawn, each better connected than "c": nothing drawn leaves while the map runs.
    applyGrowth(feed, read({ nodes: [thing("d"), thing("e")], edges: [link("d", "e"), link("d", "a"), link("e", "b")], newest: 9 }), 3);
    let view = viewOf(feed);
    expect(view.slice.nodes.map((n) => n.id)).toEqual(["a", "b", "c"]);
    expect(view.slice.edges.map((e) => e.id)).toEqual(["a|KNOWS|b"]);
    expect(view.hidden).toBe(2);
    // As the map ends the best connected are kept: a tie goes to the thing stored first.
    expect(keepBestConnected(feed, 3)).toBe(true);
    view = viewOf(feed);
    expect(view.slice.nodes.map((n) => n.id)).toEqual(["a", "b", "d"]);
    expect(view.hidden).toBe(2);
    // A thing taken back makes room; with no more than can be drawn, every thing is.
    applyGrowth(feed, read({ goneEdges: ["d|KNOWS|e", "e|KNOWS|b"], goneNodes: ["e"], newest: 12 }), 3);
    applyGrowth(feed, read({ goneNodes: ["c"], newest: 13 }), 3);
    expect(viewOf(feed).hidden).toBe(0);
    expect(viewOf(feed).slice.nodes.map((n) => n.id)).toEqual(["a", "b", "d"]);
  });

  it("takes evidence and a later date from the stored graph, once, for the links and things it holds", () => {
    const feed = newFeed();
    applyGrowth(feed, read({ nodes: [thing("a"), thing("b"), thing("c")], edges: [link("a", "b"), link("b", "c")], newest: 5 }));
    expect(evidenceAround(feed, "a")).toBe("a");
    expect(evidenceAround(feed, "b|KNOWS|c")).toBe("b");
    const span = { doc: "doc-1", start: 0, end: 4, snippet: "Dear" };
    const stored = { nodes: [{ ...thing("a"), date: "2026-03-14" }, thing("zz")], edges: [{ ...link("a", "b"), evidence: [span] }, link("zz", "a")] };
    expect(mergeSlice(feed, stored)).toBe(true);
    const { slice } = viewOf(feed);
    expect(slice.nodes.map((n) => n.id)).toEqual(["a", "b", "c"]);
    expect(slice.nodes[0].date).toBe("2026-03-14");
    expect(slice.edges[0].evidence).toEqual([span]);
    expect(slice.edges[1].evidence).toBeUndefined();
    // What was read is not asked for again; a link the stored graph gave no span for is known to have none.
    expect(evidenceAround(feed, "a")).toBeNull();
    expect(evidenceAround(feed, "c")).toBe("c");
    expect(mergeSlice(feed, stored)).toBe(false);
    mergeSlice(feed, { nodes: [], edges: [link("b", "c")] });
    expect(viewOf(feed).slice.edges[1].evidence).toEqual([]);
    expect(evidenceAround(feed, "c")).toBeNull();
    expect(evidenceAround(feed, "nothing")).toBeNull();
  });
});
