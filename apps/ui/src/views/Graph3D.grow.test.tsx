// S295: the 3D graph growing, over a stand-in for the library that draws it. What is held here is that a slice
// which has grown is handed on as the same objects in a fresh wrapper, where each new thing starts, what pulses,
// what fades, what the camera does, and that nothing of it moves under reduced motion.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Vector3 } from "three";
import type { GraphSlice } from "../bindings";
import { startPlaces } from "./GraphView";
import { forgetStage } from "./stageMemory";
import type { StageLink, StageNode } from "./stageScene";

type Handed = {
  graphData: { nodes: StageNode[]; links: StageLink[] };
  linkWidth: (l: StageLink) => number;
  linkDirectionalParticleThreeObject: unknown;
  d3AlphaDecay: number;
  d3VelocityDecay: number;
  warmupTicks: number;
  onEngineStop: () => void;
};

const lib = vi.hoisted(() => ({ handed: null as unknown, methods: null as unknown }));
vi.mock("react-force-graph-3d", () => ({
  default: (props: { ref?: { current: unknown } }) => {
    lib.handed = props;
    if (props.ref) props.ref.current = lib.methods;
    return <canvas data-testid="scene" />;
  },
}));
vi.mock("three-spritetext", async () => {
  const { Object3D, Vector2 } = await import("three");
  class Words extends Object3D {
    material = { opacity: 1, depthWrite: true, depthTest: true, map: null, dispose: () => undefined };
    center = new Vector2(0.5, 0.5);
    constructor(
      public text: string,
      public textHeight: number,
      public color: string,
    ) {
      super();
    }
  }
  return { default: Words };
});
import Graph3D from "./Graph3D";

const handed = () => lib.handed as Handed;
// A frame sorts the names by where they fall in the picture: the stand-in camera looks straight on.
const straight = { elements: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1] };
const camera = {
  position: new Vector3(0, 0, 400),
  up: new Vector3(0, 1, 0),
  fov: 50,
  layers: { set: vi.fn(), enable: vi.fn(), disable: vi.fn() },
  matrixWorldInverse: straight,
  projectionMatrix: straight,
};
const scene = { background: null, onBeforeRender: () => undefined, add: vi.fn(), remove: vi.fn() };
const controls = { target: { x: 0, y: 0, z: 0 }, addEventListener: vi.fn(), removeEventListener: vi.fn() };
const methods = {
  camera: () => camera,
  scene: () => scene,
  controls: () => controls,
  postProcessingComposer: () => ({ addPass: vi.fn(), removePass: vi.fn(), renderTarget1: { samples: 0, dispose: vi.fn() }, renderTarget2: { samples: 0, dispose: vi.fn() } }),
  d3Force: vi.fn(() => ({ distance: vi.fn(), strength: vi.fn() })),
  cameraPosition: vi.fn(),
  emitParticle: vi.fn(),
};

const thing = (id: string, kind = "person") => ({ id, label: `Thing ${id}`, kind });
const link = (from: string, to: string) => ({ id: `${from}|KNOWS|${to}`, from, to, kind: "KNOWS", reason: `${from} wrote to ${to}` });
const small: GraphSlice = { nodes: [thing("a"), thing("b"), thing("c")], edges: [link("a", "b")] };
const grownBy = (slice: GraphSlice, nodes: GraphSlice["nodes"], edges: GraphSlice["edges"]): GraphSlice => ({ nodes: [...slice.nodes, ...nodes], edges: [...slice.edges, ...edges] }) as GraphSlice;

function stage(slice: GraphSlice, more: { growing?: boolean; hidden?: number } = {}) {
  const view = (now: GraphSlice, over = more) => (
    <div className="window" data-theme="light">
      <Graph3D slice={now} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} {...over} />
    </div>
  );
  const made = render(view(slice));
  const el = made.container.querySelector(".graph-stage") as HTMLElement;
  el.style.setProperty("--ds-motion-entrance", "320ms");
  el.style.setProperty("--ds-stage-link-lit", "#0b7a6f");
  const settle = () => act(async () => void (await Promise.resolve()));
  return { el, settle, hand: (now: GraphSlice, over = more) => act(async () => void made.rerender(view(now, over))) };
}
const place = () => handed().graphData.nodes.forEach((n, i) => Object.assign(n, { x: 100 + i * 40, y: i * 10, z: -20 }));
const node = (id: string) => handed().graphData.nodes.find((n) => n.id === id) as StageNode;
const far = (a: StageNode, b: { x?: number; y?: number; z?: number }) => Math.hypot((a.x ?? 0) - (b.x ?? 0), (a.y ?? 0) - (b.y ?? 0), (a.z ?? 0) - (b.z ?? 0));
const frame = (at: number) => {
  vi.spyOn(performance, "now").mockReturnValue(at);
  scene.onBeforeRender();
};

beforeEach(() => {
  forgetStage();
  lib.methods = methods;
  vi.clearAllMocks();
  scene.onBeforeRender = () => undefined;
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe("the 3D graph growing while a folder is mapped (S295)", () => {
  it("adds what is new to the same objects in a fresh wrapper: what is shown keeps its object and its place", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    const { settle, hand } = stage(small, { growing: true });
    await settle();
    const first = handed().graphData;
    const [a, b, c] = first.nodes;
    const ab = first.links[0];
    place();
    const were = first.nodes.map((n) => [n.x, n.y, n.z]);
    await hand(grownBy(small, [thing("d"), thing("e", "event")], [link("d", "b"), link("e", "d")]));
    const second = handed().graphData;
    expect(second).not.toBe(first);
    expect(second.nodes.slice(0, 3)).toEqual([a, b, c]);
    expect(second.nodes.slice(0, 3).every((n, i) => n === first.nodes[i])).toBe(true);
    expect(second.links[0]).toBe(ab);
    expect([a, b, c].map((n) => [n.x, n.y, n.z])).toEqual(were);
    expect([a, b, c].every((n) => n.fx === undefined)).toBe(true);
    expect(second.nodes.map((n) => n.id)).toEqual(["a", "b", "c", "d", "e"]);
    expect(second.links.map((l) => l.id)).toEqual(["a|KNOWS|b", "d|KNOWS|b", "e|KNOWS|d"]);
    // A new thing starts beside a neighbour already shown; one whose only neighbour is new, beside that one.
    const [d, e] = [node("d"), node("e")];
    expect(far(d, b)).toBeCloseTo(b.radius + d.radius + 5);
    expect(far(e, d)).toBeCloseTo(d.radius + e.radius + 5);
    // A thing that gained a connection grows; the library is told its new weight.
    expect(b.weight).toBe(3);
    // A slice that only gained evidence hands the library nothing new, so the layout is left at rest.
    await hand({ nodes: second.nodes.map((n) => thing(n.id)), edges: [...grownBy(small, [], [link("d", "b"), link("e", "d")]).edges.map((x) => ({ ...x, evidence: [] }))] } as GraphSlice);
    expect(handed().graphData).toBe(second);
  });

  it("starts a thing with no neighbour shown by the centre", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    const { settle, hand } = stage(small, { growing: true });
    await settle();
    place();
    await hand(grownBy(small, [thing("lone")], []));
    expect(far(node("lone"), { x: 0, y: 0, z: 0 })).toBeCloseTo(16);
  });

  it("eases a new thing to its size, sends one pulse along each new link, and keeps links as hairlines while the map runs", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    const { settle, hand } = stage(small, { growing: true });
    await settle();
    place();
    frame(1000);
    // What the view opened with is whole at once and pulses nothing: only what a running map adds does.
    expect(node("a").ball.scale.x).toBeCloseTo(node("a").radius);
    expect(methods.emitParticle).not.toHaveBeenCalled();
    vi.spyOn(performance, "now").mockReturnValue(1000);
    await hand(grownBy(small, [thing("d")], [link("d", "b")]));
    const d = node("d");
    expect(d.ball.scale.x).toBeLessThan(0.01);
    expect(methods.emitParticle).toHaveBeenCalledTimes(1);
    expect(methods.emitParticle).toHaveBeenCalledWith(handed().graphData.links[1]);
    expect(handed().linkDirectionalParticleThreeObject).toBeTruthy();
    frame(1100);
    const part = d.ball.scale.x;
    expect(part).toBeGreaterThan(d.radius * 0.5);
    expect(part).toBeLessThan(d.radius);
    frame(1900);
    expect(d.ball.scale.x).toBeCloseTo(d.radius);
    // The same data handed again pulses nothing more.
    await hand(grownBy(small, [thing("d")], [link("d", "b")]));
    expect(methods.emitParticle).toHaveBeenCalledTimes(1);
    // The layout is calmer while it grows, and a link is a hairline until the map has ended and the layout rests.
    expect(handed().d3VelocityDecay).toBeGreaterThan(0.5);
    expect(handed().warmupTicks).toBe(0);
    act(() => handed().onEngineStop());
    expect(handed().linkWidth(handed().graphData.links[0])).toBe(0);
    await hand(grownBy(small, [thing("d")], [link("d", "b")]), { growing: false });
    expect(handed().linkWidth(handed().graphData.links[0])).toBeGreaterThan(0);
    expect(handed().d3VelocityDecay).toBeLessThan(0.5);
  });

  it("fades a thing that is taken back where it stood, then lets it go", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    const { settle, hand } = stage(small, { growing: true });
    await settle();
    place();
    const c = node("c");
    const ghosts = scene.add.mock.calls[0][0] as { children: { position: Vector3; material: { opacity: number } }[] };
    vi.spyOn(performance, "now").mockReturnValue(2000);
    await hand({ nodes: [thing("a"), thing("b")], edges: [link("a", "b")] });
    expect(handed().graphData.nodes.map((n) => n.id)).toEqual(["a", "b"]);
    expect(ghosts.children).toHaveLength(1);
    expect([ghosts.children[0].position.x, ghosts.children[0].position.y, ghosts.children[0].position.z]).toEqual([c.x, c.y, c.z]);
    frame(2160);
    expect(ghosts.children[0].material.opacity).toBeGreaterThan(0);
    expect(ghosts.children[0].material.opacity).toBeLessThan(0.5);
    frame(2400);
    expect(ghosts.children).toHaveLength(0);
  });

  it("keeps the whole graph in sight by easing until the person moves it, and again once they press Fit", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    vi.useFakeTimers();
    const { settle, hand } = stage(small, { growing: true });
    await settle();
    place();
    act(() => void vi.advanceTimersByTime(800));
    expect(methods.cameraPosition).toHaveBeenCalledTimes(1);
    expect((methods.cameraPosition.mock.calls[0] as unknown[])[2]).toBe(800);
    // It goes on following for as long as the layout has not come to rest, one eased move at a time.
    await hand(grownBy(small, [thing("d")], [link("d", "b")]));
    act(() => void vi.advanceTimersByTime(1300));
    expect(methods.cameraPosition).toHaveBeenCalledTimes(2);
    // The person turns the graph: it stays where they put it, however much is added.
    const byHand = controls.addEventListener.mock.calls.find(([on]) => on === "start")?.[1] as () => void;
    byHand();
    await hand(grownBy(small, [thing("d"), thing("e")], [link("d", "b"), link("e", "a")]));
    act(() => void vi.advanceTimersByTime(4000));
    expect(methods.cameraPosition).toHaveBeenCalledTimes(2);
    // Fit takes it all in, and the view follows again.
    fireEvent.click(screen.getByRole("button", { name: "Fit" }));
    expect(methods.cameraPosition).toHaveBeenCalledTimes(3);
    await hand(grownBy(small, [thing("d"), thing("e"), thing("f")], [link("d", "b"), link("e", "a"), link("f", "a")]));
    act(() => void vi.advanceTimersByTime(1300));
    expect(methods.cameraPosition.mock.calls.length).toBeGreaterThan(3);
  });

  it("stands ready on an empty stage while a map runs, and takes the first things into the picture as they ease in", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    vi.useFakeTimers();
    const { settle, hand } = stage({ nodes: [], edges: [] }, { growing: true });
    await settle();
    expect(handed().graphData.nodes).toEqual([]);
    // The camera stands back from the empty stage, at once.
    expect(methods.cameraPosition).toHaveBeenCalledWith({ x: 0, y: 0, z: 340 }, { x: 0, y: 0, z: 0 }, 0);
    // With nothing to fit it stays there, however long the map takes to store its first thing.
    methods.cameraPosition.mockClear();
    act(() => handed().onEngineStop());
    act(() => void vi.advanceTimersByTime(5000));
    expect(methods.cameraPosition).not.toHaveBeenCalled();
    await hand(small);
    // The first things a running map stores ease up from nothing, and their links pulse.
    expect(node("a").ball.scale.x).toBeLessThan(0.01);
    expect(methods.emitParticle).toHaveBeenCalledTimes(1);
    place();
    // The camera waits for them to spread before it eases to fit them.
    act(() => void vi.advanceTimersByTime(300));
    expect(methods.cameraPosition).not.toHaveBeenCalled();
    act(() => void vi.advanceTimersByTime(1000));
    expect(methods.cameraPosition).toHaveBeenCalledTimes(1);
    expect((methods.cameraPosition.mock.calls[0] as unknown[])[2]).toBe(800);
  });

  it("under reduced motion puts new things in place and moves nothing: no easing, no pulse, no fade, what is shown held where it is", async () => {
    const { settle, hand } = stage(small, { growing: true });
    await settle();
    expect(handed().warmupTicks).toBe(300);
    place();
    const were = handed().graphData.nodes.map((n) => [n.x, n.y, n.z]);
    await hand(grownBy(small, [thing("d")], [link("d", "b")]));
    const [a, b, c, d] = handed().graphData.nodes;
    expect([a, b, c].map((n) => [n.fx, n.fy, n.fz])).toEqual(were);
    expect(d.fx).toBeUndefined();
    expect(d.ball.scale.x).toBeCloseTo(d.radius);
    expect(methods.emitParticle).not.toHaveBeenCalled();
    expect(methods.cameraPosition.mock.calls.every((call) => (call as unknown[])[2] === 0)).toBe(true);
    // Only as far as the new thing needs to find its place.
    expect(handed().warmupTicks).toBeLessThan(300);
    const ghosts = scene.add.mock.calls[0][0] as { children: unknown[] };
    await hand({ nodes: [thing("a"), thing("b")], edges: [link("a", "b")] });
    expect(ghosts.children).toHaveLength(0);
  });

  it("says how many things are not shown when there are more than it draws", async () => {
    const { settle } = stage(small, { hidden: 1250 });
    await settle();
    expect(screen.getByRole("group", { name: "Drawn" }).textContent).toContain("1,250 more not shown");
  });
});

describe("the 2D graph taking the same feed (S295)", () => {
  const placed = { a: { x: 10, y: 20 }, b: { x: -30, y: 5 } };
  const edges = [{ from: "c", to: "b" }];

  it("starts what is shown from where it was, a new thing beside its neighbour, and one with none at the centre", () => {
    const [a, b, c, d] = startPlaces(["a", "b", "c", "d"], edges, placed, false);
    expect([a.x, a.y, b.x, b.y]).toEqual([10, 20, -30, 5]);
    expect(a.fx).toBeUndefined();
    expect(Math.hypot((c.x ?? 0) + 30, (c.y ?? 0) - 5)).toBeCloseTo(6);
    expect(Math.hypot(d.x ?? 99, d.y ?? 99)).toBeCloseTo(6);
    // With nothing placed yet the layout places every thing itself.
    expect(startPlaces(["a"], [], {}, false)[0].x).toBeUndefined();
  });

  it("under reduced motion holds what is shown where it is, so a new thing appears and nothing moves", () => {
    const [a, b, c] = startPlaces(["a", "b", "c"], edges, placed, true);
    expect([a.fx, a.fy, b.fx, b.fy]).toEqual([10, 20, -30, 5]);
    expect(c.fx).toBeUndefined();
    expect(c.x).toBeDefined();
  });
});
