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
  placeNames,
  calmForce,
  shouldFollow,
  aimAside,
  fitRoom,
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
    expect(plain.has("far1") || plain.has("far2") || plain.has("s300")).toBe(false);
    // Choosing a thing names it and its neighbours.
    const chosen = namesShown(big, { node: "far1" });
    expect(chosen.has("far1") && chosen.has("far2")).toBe(true);
    expect(chosen.size).toBe(NAMES_FOR_BEST + 2);
    // Choosing a link names its two ends; pointing names the one pointed at.
    expect(namesShown(big, { edge: "pair" }).has("far2")).toBe(true);
    expect(namesShown(big, null, "s300").has("s300")).toBe(true);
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

  it("counts the kinds, each in the palette's own place, so a row never moves as the counts change", () => {
    expect(kindCounts(slice.nodes)).toEqual([
      { kind: "document", count: 1 },
      { kind: "person", count: 1 },
      { kind: "event", count: 3 },
    ]);
    const thing = (id: string, kind: string) => ({ ...slice.nodes[0], id, kind });
    const order = (kinds: string[]) => kindCounts(kinds.map((k, i) => thing(`t${i}`, k))).map((k) => k.kind);
    expect(order(["PLACE", "ISSUE", "ISSUE"])).toEqual(["ISSUE", "PLACE"]);
    expect(order(["PLACE", "PLACE", "PLACE", "ISSUE", "module.B", "module.A"])).toEqual(["ISSUE", "PLACE", "module.A", "module.B"]);
  });

  it("places a name beneath its ball, beside or above it when that is taken, and leaves it out when no side is clear", () => {
    const room = { w: 400, h: 300 };
    const ask = (id: string, x: number, y: number, rank: number, more = {}) => ({ id, x, y, r: 10, w: 80, h: 12, rank, ...more });
    const ball = (id: string, x: number, y: number, r = 8, solid = true) => ({ id, x, y, r, solid });
    // Alone, beneath; with another thing's ball beneath it, to the right.
    expect(placeNames([ask("a", 200, 100, 1001)], [ball("a", 200, 100)], [], room).names.get("a")).toBe("below");
    expect(placeNames([ask("a", 200, 100, 1001)], [ball("a", 200, 100), ball("b", 200, 118)], [], room).names.get("a")).toBe("right");
    // The side it had is kept while it is clear, so a still picture's names do not hop about.
    expect(placeNames([ask("a", 200, 100, 1001, { side: "left" })], [ball("a", 200, 100)], [], room).names.get("a")).toBe("left");
    // The name that matters more takes its place first; the other finds another side, and they never touch.
    const two = placeNames([ask("low", 200, 100, 1001), ask("high", 210, 100, 1040)], [], [], room);
    expect(two.names.get("high")).toBe("below");
    expect(two.names.get("low")).toBe("right");
    // Hemmed in on every side by balls, a plain name is left out; a lit one may lie over a ball; a dimmed
    // ball is in the way of a dimmed name only.
    const ring = [ball("n", 200, 126, 12), ball("e", 256, 100, 12), ball("w", 144, 100, 12), ball("s", 200, 74, 12)];
    expect(placeNames([ask("a", 200, 100, 1001)], ring, [], room).names.has("a")).toBe(false);
    expect(placeNames([ask("a", 200, 100, 2001, { over: true })], ring, [], room).names.get("a")).toBe("below");
    const faint = ring.map((b) => ({ ...b, solid: false }));
    expect(placeNames([ask("a", 200, 100, 1001)], faint, [], room).names.get("a")).toBe("below");
    expect(placeNames([ask("a", 200, 100, 1, { dim: true })], faint, [], room).names.has("a")).toBe(false);
    // Never off the picture's edge: by the left edge a name goes beneath or to the right, and at a corner with
    // no room it is left out unless it must be shown.
    expect(placeNames([ask("a", 30, 284, 1001)], [], [], room).names.get("a")).toBe("right");
    expect(placeNames([ask("a", 30, 150, 1001, { side: "left" })], [], [], room).names.get("a")).toBe("right");
    expect(placeNames([ask("a", 30, 150, 1001, { w: 500 })], [], [], room).names.has("a")).toBe(false);
    // A lit name may lie over a ball, but never over the chosen thing's: there it takes a clear side.
    const chosenBelow = ring.map((b) => (b.id === "n" ? { ...b, keep: true } : b));
    expect(placeNames([ask("a", 200, 100, 2001, { over: true })], chosenBelow, [], room).names.get("a")).toBe("right");
    expect(placeNames([ask("a", 30, 150, 4001, { w: 500, must: true })], [], [], room).names.get("a")).toBe("below");
    // A link's words keep their place over a plain name, and give way to a lit one.
    const word = { id: "link e1", x: 160, y: 108, w: 80, h: 12, rank: 1500 };
    const under = placeNames([ask("a", 200, 100, 1001)], [], [word], room);
    expect([under.names.get("a"), under.words.has("link e1")]).toEqual(["above", true]);
    expect(placeNames([ask("a", 200, 100, 2001)], [], [word], room).words.has("link e1")).toBe(false);
  });

  it("keeps what has found its place nearly still, and lets a new thing move freely for its first ticks", () => {
    const things = [
      { x: 0, y: 0, z: 0, vx: 10, vy: -10, vz: 5, loose: 0 },
      { x: 0, y: 0, z: 0, vx: 10, vy: -10, vz: 5, loose: 2 },
    ];
    const force = calmForce(0.1);
    force.initialize(things);
    force();
    expect([things[0].vx, things[0].vy, things[0].vz]).toEqual([1, -1, 0.5]);
    expect([things[1].vx, things[1].loose]).toEqual([10, 1]);
    force();
    force();
    // Its free ticks spent, it is calmed like the rest.
    expect(things[1].vx).toBe(1);
  });

  it("never lets a settled thing move faster than its most, however hard a new link pulls it", () => {
    const things = [{ x: 0, y: 0, z: 0, vx: 30, vy: 40, vz: 0, loose: 0 }];
    const force = calmForce(0.1, 0.2);
    force.initialize(things);
    force();
    expect(Math.hypot(things[0].vx, things[0].vy, things[0].vz)).toBeCloseTo(0.2);
    expect(things[0].vx / things[0].vy).toBeCloseTo(0.75);
  });

  it("moves a camera that follows only when the graph has outgrown or left the picture, and closes in only at rest", () => {
    // A wobble of a few per cent either way leaves the camera where it stands.
    for (const back of [566, 574, 583, 601]) expect(shouldFollow(580, back, 5, false)).toBe(false);
    expect(shouldFollow(580, 583, 5, true)).toBe(false);
    // Outgrown, or drifted off its middle: it moves, at rest or not.
    expect(shouldFollow(340, 400, 0, false)).toBe(true);
    expect(shouldFollow(340, 340, 60, false)).toBe(true);
    // Too far back: never while the layout moves (the first things are still bunched), only once it is still.
    expect(shouldFollow(340, 130, 0, false)).toBe(false);
    expect(shouldFollow(340, 130, 0, true)).toBe(true);
  });

  it("aims the camera so a chosen thing lands in the room beside its card", () => {
    // Looking down the z axis, 100 back, a right angle of view, a picture 200 px tall: a pixel is one unit.
    const { looks, stands } = aimAside([10, 20, 0], [0, 0, 1], [0, 1, 0], 100, 90, 200, 50, -30);
    // Fifty to the right and thirty above the middle: the camera looks fifty to its left and thirty below it.
    expect(looks.map((c) => Math.round(c))).toEqual([-40, -10, 0]);
    expect(stands.map((c) => Math.round(c))).toEqual([-40, -10, 100]);
    expect(aimAside([10, 20, 0], [0, 0, 1], [0, 1, 0], 100, 90, 200, 0, 0).looks).toEqual([10, 20, 0]);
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

describe("the room a fitted graph is drawn in (S303)", () => {
  it("keeps clear of the kinds at their own side only, and is centred in what they leave", () => {
    // The centre under the document's chooser: 590 by 391, the kinds down the right, the controls 60 px deep.
    const room = fitRoom(590, 391, 60, { x: 430, y: 70, w: 144, h: 300 }, 30);
    // Round 2 kept 174 px off both sides: half the width. Now only the right side gives the kinds their room.
    expect(room.across * 590).toBeCloseTo(430 - 15 - 30);
    expect(room.dx).toBeLessThan(0);
    expect(room.down * 391).toBeCloseTo(391 - 30 - 60);
    expect(room.dy).toBeGreaterThan(0);
    // Kinds at the left push the room right.
    expect(fitRoom(590, 391, 60, { x: 16, y: 70, w: 144, h: 300 }, 30).dx).toBeGreaterThan(0);
    // No kinds: the whole stage less its edges, centred across.
    expect(fitRoom(1000, 600, 30, null, 30)).toEqual({ across: 0.94, down: 0.9, dx: 0, dy: 0 });
  });
  it("never leaves the graph less than half the picture each way", () => {
    const room = fitRoom(400, 300, 260, { x: 100, y: 0, w: 280, h: 300 }, 30);
    expect(room.across).toBeGreaterThanOrEqual(0.5);
    expect(room.down).toBeGreaterThanOrEqual(0.5);
  });
});
