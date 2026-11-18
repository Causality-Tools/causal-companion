// S294: the rules the 3D graph draws by, held without a scene.
import { describe, expect, it } from "vitest";
import type { GraphSlice } from "../bindings";
import { slice } from "../fixtures/graph";
import {
  connectionsOf,
  countWords,
  degrees,
  drawnEdges,
  fitCamera,
  gatherForce,
  nameHeight,
  uncluttered,
  kindCounts,
  kindWords,
  litBy,
  NAME_LENGTH,
  NAMES_FOR_ALL,
  NAMES_FOR_BEST,
  namesShown,
  nodeRadius,
  relationWords,
  stageName,
  wordsShown,
} from "./stageGraph";

/** A hub with `n` things round it, and a far pair joined only to each other. */
function wheel(n: number): GraphSlice {
  const spokes = Array.from({ length: n }, (_, i) => ({ id: `s${i}`, label: `Spoke ${String(i).padStart(3, "0")}`, kind: "event" }));
  return {
    nodes: [{ id: "hub", label: "The hub", kind: "person" }, ...spokes, { id: "far1", label: "Yonder one", kind: "place" }, { id: "far2", label: "Yonder two", kind: "place" }],
    edges: [
      ...spokes.map((s, i) => ({ id: `e${i}`, from: "hub", to: s.id, kind: "LED_TO", reason: "it did" })),
      { id: "pair", from: "far1", to: "far2", kind: "NEAR", reason: "they are" },
      { id: "s0-s1", from: "s0", to: "s1", kind: "NEAR", reason: "they are" },
    ],
  };
}

describe("the 3D graph's rules (S294)", () => {
  it("sizes a node by its connections: more connections, a larger ball, and no hub without end", () => {
    const degree = degrees(slice);
    expect(degree).toEqual({ n1: 1, n2: 3, n3: 1, n4: 2, n5: 1 });
    expect(nodeRadius(degree.n2)).toBeGreaterThan(nodeRadius(degree.n4));
    expect(nodeRadius(degree.n4)).toBeGreaterThan(nodeRadius(degree.n1));
    expect(nodeRadius(0)).toBeGreaterThan(0);
    expect(nodeRadius(5000)).toBe(nodeRadius(63));
  });

  it("draws only the links both of whose ends it holds", () => {
    const cut: GraphSlice = { nodes: slice.nodes.slice(0, 2), edges: slice.edges };
    expect(drawnEdges(cut).map((e) => e.id)).toEqual(["e1"]);
    expect(degrees(cut)).toEqual({ n1: 1, n2: 1 });
  });

  it("names every thing up to the limit", () => {
    const all = wheel(NAMES_FOR_ALL - 3);
    expect(all.nodes.length).toBe(NAMES_FOR_ALL);
    expect(namesShown(all, null).size).toBe(NAMES_FOR_ALL);
  });

  it("beyond the limit names the best connected, the chosen and its neighbours, and the one pointed at", () => {
    const big = wheel(NAMES_FOR_ALL + 50);
    const plain = namesShown(big, null);
    expect(plain.size).toBe(NAMES_FOR_BEST);
    // The hub and the two spokes with a second link are the best connected; a tie goes by name, so the far pair is out.
    expect(plain.has("hub") && plain.has("s0") && plain.has("s1")).toBe(true);
    expect(plain.has("far1") || plain.has("far2") || plain.has("s150")).toBe(false);
    // Choosing a thing names it and its neighbours.
    const chosen = namesShown(big, { node: "far1" });
    expect(chosen.has("far1") && chosen.has("far2")).toBe(true);
    expect(chosen.size).toBe(NAMES_FOR_BEST + 2);
    // Choosing a link names its two ends; pointing names the one pointed at.
    expect(namesShown(big, { edge: "pair" }).has("far2")).toBe(true);
    expect(namesShown(big, null, "s150").has("s150")).toBe(true);
    // The same slice always names the same things.
    expect([...namesShown(big, null)]).toEqual([...plain]);
  });

  it("lights the chosen node with its links and neighbours, or the chosen link with its ends", () => {
    const node = litBy(slice, { node: "n4" });
    expect([...node.nodes].sort()).toEqual(["n2", "n4", "n5"]);
    expect([...node.edges].sort()).toEqual(["e3", "e4"]);
    const edge = litBy(slice, { edge: "e2" });
    expect([...edge.nodes].sort()).toEqual(["n2", "n3"]);
    expect([...edge.edges]).toEqual(["e2"]);
    expect(litBy(slice, null).nodes.size).toBe(0);
    // A thing no longer in the slice lights nothing.
    expect(litBy(slice, { node: "gone" }).nodes.size).toBe(0);
  });

  it("puts a link's relationship in words when it is chosen or its end is, and at no other time", () => {
    expect(wordsShown(slice, null).size).toBe(0);
    expect([...wordsShown(slice, { edge: "e1" })]).toEqual(["e1"]);
    expect([...wordsShown(slice, { node: "n2" })].sort()).toEqual(["e1", "e2", "e3"]);
  });

  it("says a relationship, a kind and a count in plain words", () => {
    expect(relationWords("SIGNED_BY")).toBe("signed by");
    expect(kindWords("ORGANISATION")).toBe("Organisation");
    expect(kindWords("person")).toBe("Person");
    expect(kindWords("supply.PURCHASE_ORDER")).toBe("Supply: purchase order");
    expect(countWords(0, "link", "links")).toBe("No links");
    expect(countWords(1, "thing", "things")).toBe("1 thing");
    expect(countWords(1200, "thing", "things")).toBe("1,200 things");
  });

  it("cuts a long name on the stage and keeps a short one whole", () => {
    expect(stageName("The Director")).toBe("The Director");
    const long = stageName("Minutes of the extraordinary meeting of the whole board, 14 March");
    expect(long.length).toBeLessThanOrEqual(NAME_LENGTH);
    expect(long.endsWith("…")).toBe(true);
  });

  it("counts the kinds, the most first", () => {
    expect(kindCounts(slice.nodes)).toEqual([
      { kind: "event", count: 3 },
      { kind: "document", count: 1 },
      { kind: "person", count: 1 },
    ]);
  });

  it("gives a node its connections out and in, each with the thing at the other end", () => {
    const { out, into } = connectionsOf(slice, "n4");
    expect(out.map((c) => [c.edge.id, c.other.label])).toEqual([["e3", "Opening postponed"]]);
    expect(into.map((c) => [c.edge.id, c.other.label])).toEqual([["e4", "Board minutes, 14 March.md"]]);
  });

  it("leaves out a name that would lie over one that matters more, and never flickers on a tie", () => {
    const box = (id: string, x: number, y: number, rank: number) => ({ id, x, y, w: 80, h: 12, rank });
    // The chosen thing's name keeps its place; a hub's name over it is left out; one clear of both is kept.
    const kept = uncluttered([box("hub", 10, 4, 1040), box("chosen", 0, 0, 4000), box("clear", 0, 40, 1001)]);
    expect([...kept].sort()).toEqual(["chosen", "clear"]);
    // Side by side with room between them, both are kept; touching, the first by id is.
    expect(uncluttered([box("a", 0, 0, 1), box("b", 90, 0, 1)]).size).toBe(2);
    expect([...uncluttered([box("b", 0, 0, 1), box("a", 79, 0, 1)])]).toEqual(["a"]);
  });

  it("draws a name no smaller than can be read and no larger than a heading", () => {
    expect(nameHeight(2, 10.5, 19)).toBe(10.5);
    expect(nameHeight(14, 10.5, 19)).toBe(14);
    expect(nameHeight(60, 10.5, 19)).toBe(19);
  });

  it("stands the camera back far enough to have every ball in the picture, looking the way it looks", () => {
    const balls = [
      { at: [-100, 0, 0] as [number, number, number], radius: 5 },
      { at: [100, 0, 0] as [number, number, number], radius: 5 },
      { at: [0, 40, 0] as [number, number, number], radius: 5 },
    ];
    const square = fitCamera(balls, [0, 0, 1], [0, 1, 0], 90, 1, 1, 1);
    // A right angle of view shows as far to each side as the camera stands back: 100 and a ball's radius.
    expect(square.centre.map((c) => Math.round(c))).toEqual([0, 20, 0]);
    expect(square.back).toBeCloseTo(105);
    // A picture half as wide, or one that may fill only half its width, needs twice the distance.
    expect(fitCamera(balls, [0, 0, 1], [0, 1, 0], 90, 0.5, 1, 1).back).toBeCloseTo(210);
    expect(fitCamera(balls, [0, 0, 1], [0, 1, 0], 90, 1, 0.5, 1).back).toBeCloseTo(210);
    // Looked at from the side the balls are in a line down the picture's depth: the camera stands clear of the
    // nearest, 100 in front of the middle, by its radius and more.
    expect(fitCamera(balls, [1, 0, 0], [0, 1, 0], 90, 1, 1, 1).back).toBeGreaterThan(105);
    expect(fitCamera([], [0, 0, 1], [0, 1, 0], 50, 1, 1, 1).back).toBeGreaterThan(0);
  });

  it("pulls every thing softly towards the middle, more while the layout is warm", () => {
    const things = [{ x: 100, y: -50, z: 0, vx: 0, vy: 0, vz: 0 }, { x: 0, y: 0, z: 0 }];
    const force = gatherForce(0.1);
    force.initialize(things);
    force(1);
    expect([things[0].vx, things[0].vy]).toEqual([-10, 5]);
    expect(Math.abs((things[1] as { vx?: number }).vx ?? 1)).toBe(0);
    force(0.1);
    expect(things[0].vx).toBeCloseTo(-11);
  });
});
