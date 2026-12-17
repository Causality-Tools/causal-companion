// S294: the 3D graph over a stand-in for the library that draws it, which needs WebGL. What is held here is what
// the view hands the library and the scene objects it makes: sizes, names, what is lit, the bloom, the room.
import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PerspectiveCamera, Vector3 } from "three";
import { slice } from "../fixtures/graph";
import { forgetStage } from "./stageMemory";
import type { StageLink, StageNode } from "./stageScene";

type Handed = {
  graphData: { nodes: StageNode[]; links: StageLink[] };
  width: number;
  height: number;
  backgroundColor?: string;
  nodeLabel: () => string;
  linkLabel: () => string;
  nodeVal: (n: StageNode) => number;
  nodeThreeObject: (n: StageNode) => unknown;
  linkColor: (l: StageLink) => string;
  linkWidth: (l: StageLink) => number;
  linkCurvature: number;
  linkDirectionalArrowLength: number;
  warmupTicks: number;
  cooldownTicks: number;
  onEngineStop: () => void;
  onNodeClick: (n: StageNode) => void;
  onNodeHover: (n: StageNode | null) => void;
  onLinkClick: (l: StageLink) => void;
  onBackgroundClick: () => void;
};

const lib = vi.hoisted(() => ({ handed: null as unknown, methods: null as unknown }));
vi.mock("react-force-graph-3d", () => ({
  default: (props: { ref?: { current: unknown } }) => {
    lib.handed = props;
    if (props.ref) props.ref.current = lib.methods;
    return <canvas data-testid="scene" />;
  },
}));
// A name is canvas text, which jsdom cannot draw: the stand-in keeps what it was asked to say.
vi.mock("three-spritetext", async () => {
  const { Object3D, Vector2 } = await import("three");
  class Words extends Object3D {
    material = { opacity: 1, depthWrite: true, depthTest: true, map: null, dispose: () => undefined };
    center = new Vector2(0.5, 0.5);
    fontFace = "";
    fontWeight = "";
    fontSize = 0;
    strokeWidth = 0;
    strokeColor = "";
    padding: number | number[] = 0;
    borderRadius = 0;
    backgroundColor: string | false = false;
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
const camera = { position: new Vector3(0, 0, 400), up: new Vector3(0, 1, 0), fov: 50, layers: { set: vi.fn(), enable: vi.fn(), disable: vi.fn() } };
const composer = { addPass: vi.fn(), removePass: vi.fn(), renderTarget1: { samples: 0, dispose: vi.fn() }, renderTarget2: { samples: 0, dispose: vi.fn() } };
const methods = {
  camera: () => camera,
  scene: () => ({ background: null, onBeforeRender: () => undefined, add: vi.fn(), remove: vi.fn() }),
  controls: () => ({ target: { x: 0, y: 0, z: 0 }, addEventListener: vi.fn(), removeEventListener: vi.fn() }),
  postProcessingComposer: () => composer,
  d3Force: vi.fn(() => ({ distance: vi.fn(), strength: vi.fn() })),
  cameraPosition: vi.fn(),
};

/** The view inside a window, with the tokens a test's page has no stylesheet to give. */
function stage(tokens: Record<string, string> = {}, theme = "light") {
  const view = render(
    <div className="window" data-theme={theme}>
      <Graph3D slice={slice} project="p1" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} onMode={vi.fn()} />
    </div>,
  );
  const el = view.container.querySelector(".graph-stage") as HTMLElement;
  const retheme = async (to: string, more: Record<string, string> = {}) => {
    for (const [name, value] of Object.entries(more)) el.style.setProperty(name, value);
    await act(async () => {
      (view.container.firstChild as HTMLElement).setAttribute("data-theme", to);
      await Promise.resolve();
    });
  };
  return { view, el, retheme, start: () => retheme(theme, tokens) };
}
const place = () => handed().graphData.nodes.forEach((n, i) => Object.assign(n, { x: i * 40, y: i * 10, z: 0 }));
const byId = (id: string) => handed().graphData.nodes.find((n) => n.id === id) as StageNode;

beforeEach(() => {
  forgetStage();
  lib.methods = methods;
  vi.clearAllMocks();
  camera.position.set(0, 0, 400);
});
afterEach(() => vi.unstubAllGlobals());

describe("the 3D graph on its stage (S294)", () => {
  it("sizes each node by its connections and names it beneath, as canvas text and never as HTML", async () => {
    const { start } = stage();
    await start();
    const { nodes, links } = handed().graphData;
    expect(nodes.map((n) => n.id)).toEqual(["n1", "n2", "n3", "n4", "n5"]);
    expect(links.map((l) => l.id)).toEqual(["e1", "e2", "e3", "e4"]);
    // The hub is the largest; the library is told the same weight, so an arrowhead stops at the ball's edge.
    expect(byId("n2").radius).toBeGreaterThan(byId("n4").radius);
    expect(byId("n4").radius).toBeGreaterThan(byId("n1").radius);
    expect(handed().nodeVal(byId("n2"))).toBe(byId("n2").weight);
    expect((byId("n2").ball.scale as Vector3).x).toBeCloseTo(byId("n2").radius);
    // One lasting object for each node, with its name hung beneath its ball.
    expect(handed().nodeThreeObject(byId("n1"))).toBe(byId("n1").obj);
    for (const n of nodes) {
      expect(n.name?.text).toBe(n.label);
      expect(n.holder?.position.y).toBeLessThan(-n.radius);
      expect(n.named).toBe(true);
    }
    // The library's own tooltips insert HTML: they say nothing.
    expect(handed().nodeLabel()).toBe("");
    expect(handed().linkLabel()).toBe("");
    // Links are curved, with an arrowhead.
    expect(handed().linkCurvature).toBeGreaterThan(0);
    expect(handed().linkDirectionalArrowLength).toBeGreaterThan(0);
  });

  it("colours each kind from its token, and reads the tokens again when the theme changes", async () => {
    const { start, retheme } = stage({ "--ds-stage-ground": "#f4f6f9", "--ds-kind-person": "#8a2cf5", "--ds-kind-event": "#d91a80", "--ds-stage-label": "#1c232c" });
    await start();
    expect(handed().backgroundColor).toBe("#f4f6f9");
    const colour = (id: string) => (byId(id).ball.material as unknown as { color: { getHexString(): string } }).color.getHexString();
    expect(colour("n1")).toBe("8a2cf5");
    expect(colour("n2")).toBe("d91a80");
    // Two nodes of a kind share its paint.
    expect(byId("n2").ball.material).toBe(byId("n3").ball.material);
    expect(byId("n1").name?.color).toBe("#1c232c");
    await retheme("dark", { "--ds-stage-ground": "#0a0d12", "--ds-kind-person": "#b58cff", "--ds-stage-label": "#e3e8ee" });
    expect(handed().backgroundColor).toBe("#0a0d12");
    expect(colour("n1")).toBe("b58cff");
    expect(byId("n1").name?.color).toBe("#e3e8ee");
  });

  it("has a soft bloom in the dark theme, the names drawn after it, and none in the light theme", async () => {
    const { start, retheme } = stage({ "--ds-stage-bloom-strength": "0" });
    await start();
    expect(composer.addPass).not.toHaveBeenCalled();
    expect(camera.layers.enable).toHaveBeenCalledWith(1);
    await retheme("dark", { "--ds-stage-bloom-strength": "0.45", "--ds-stage-bloom-radius": "0.4", "--ds-stage-bloom-threshold": "0.3" });
    const passes = composer.addPass.mock.calls.map(([pass]) => (pass as object).constructor.name);
    expect(passes).toEqual(["UnrealBloomPass", "WordsPass", "OutputPass"]);
    expect((composer.addPass.mock.calls[0][0] as { strength: number }).strength).toBe(0.45);
    await retheme("light", { "--ds-stage-bloom-strength": "0" });
    expect(composer.removePass).toHaveBeenCalledTimes(3);
  });

  it("flies to a chosen node, lights it and its neighbours while the rest dim, puts its links in words, and lets go on an empty click", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    const { start, el } = stage({ "--ds-stage-dim": "0.22", "--ds-stage-link": "#7c8798", "--ds-stage-link-lit": "#0b7a6f", "--ds-stage-link-opacity": "0.5", "--ds-motion-entrance": "620ms" });
    await start();
    place();
    const opacity = (id: string) => byId(id).ball.material.opacity;
    expect(["n1", "n2", "n3", "n4", "n5"].map(opacity)).toEqual([0.96, 0.96, 0.96, 0.96, 0.96]);
    act(() => handed().onNodeClick(byId("n4")));
    // The camera flies to it, over time, looking at where it is.
    const [, lookAt, time] = methods.cameraPosition.mock.calls.at(-1) as [unknown, { x: number; y: number }, number];
    expect(lookAt).toEqual({ x: byId("n4").x, y: byId("n4").y, z: 0 });
    expect(time).toBe(1240);
    // It and its two neighbours are lit; the other two are dim.
    expect(["n4", "n2", "n5"].map(opacity)).toEqual([0.96, 0.96, 0.96]);
    expect(["n1", "n3"].map(opacity)).toEqual([0.22, 0.22]);
    expect(byId("n4").halo?.visible).toBe(true);
    // Its links are lit and say their relationship; the others are faint and say nothing.
    const { links } = handed().graphData;
    const link = (id: string) => links.find((l) => l.id === id) as StageLink;
    expect(handed().linkColor(link("e3"))).toBe("#0b7a6f");
    expect(handed().linkColor(link("e1"))).not.toBe(handed().linkColor(link("e3")));
    expect(links.filter((l) => l.worded).map((l) => [l.id, l.words?.text])).toEqual([
      ["e3", "agreed"],
      ["e4", "records"],
    ]);
    // The card is there, over the stage.
    expect(screen.getByRole("article", { name: "The chosen thing" })).toBeTruthy();
    expect(el.querySelector(".graph-stage-card h3")?.textContent).toBe("Board meeting, 14 March");
    // A click on the empty stage lets go.
    act(() => handed().onBackgroundClick());
    expect(["n1", "n2", "n3", "n4", "n5"].map(opacity)).toEqual([0.96, 0.96, 0.96, 0.96, 0.96]);
    expect(links.filter((l) => l.worded)).toEqual([]);
    expect(byId("n4").halo?.visible).toBe(false);
    expect(screen.queryByRole("article")).toBeNull();
  });

  it("puts a chosen link in words, with its ends lit", async () => {
    const { start } = stage({ "--ds-stage-dim": "0.22" });
    await start();
    const { links } = handed().graphData;
    act(() => handed().onLinkClick(links[1]));
    expect(links.filter((l) => l.worded).map((l) => l.words?.text)).toEqual(["caused"]);
    expect(["n2", "n3"].map((id) => byId(id).ball.material.opacity)).toEqual([0.96, 0.96]);
    expect(byId("n1").ball.material.opacity).toBe(0.22);
    expect(screen.getByRole("heading", { name: "Cover not confirmed caused Opening postponed" })).toBeTruthy();
  });

  it("under reduced motion settles the layout before it is shown, and nothing flies", async () => {
    // A test's page cannot be asked about motion, which counts as reduced.
    const { start } = stage({ "--ds-motion-entrance": "620ms" });
    await start();
    expect(handed().warmupTicks).toBe(300);
    expect(handed().cooldownTicks).toBe(0);
    place();
    act(() => handed().onNodeClick(byId("n2")));
    expect((methods.cameraPosition.mock.calls.at(-1) as unknown[])[2]).toBe(0);
  });

  it("with motion, shows the layout settling and keeps links hairlines until it has", async () => {
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    const { start } = stage();
    await start();
    expect(handed().warmupTicks).toBe(0);
    expect(handed().cooldownTicks).toBeGreaterThan(0);
    const { links } = handed().graphData;
    expect(handed().linkWidth(links[0])).toBe(0);
    place();
    act(() => handed().onEngineStop());
    expect(handed().linkWidth(links[0])).toBeGreaterThan(0);
    // A cause is drawn wider than a link that only says who, when or where (S428).
    const width = (kind: string) => handed().linkWidth({ ...links[0], kind });
    expect(width("CAUSED")).toBeGreaterThan(width("ON_DATE"));
    // The settled graph is fitted to the stage once; a later stop of the engine does not move the camera again.
    expect(methods.cameraPosition).toHaveBeenCalledTimes(1);
    act(() => handed().onEngineStop());
    expect(methods.cameraPosition).toHaveBeenCalledTimes(1);
  });

  it("fills its room and follows a resize", async () => {
    let resized: () => void = () => undefined;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(then: () => void) {
          resized = then;
        }
        observe() {}
        disconnect() {}
      },
    );
    const { start, el } = stage();
    await start();
    const room = (w: number, h: number) => {
      Object.defineProperty(el, "clientWidth", { value: w, configurable: true });
      Object.defineProperty(el, "clientHeight", { value: h, configurable: true });
      act(() => resized());
    };
    room(900, 620);
    expect([handed().width, handed().height]).toEqual([900, 620]);
    room(480, 700);
    expect([handed().width, handed().height]).toEqual([480, 700]);
  });

  it("keeps the same objects when the layout changes, so the scene is not built again", async () => {
    const { start, view } = stage();
    await start();
    const before = handed().graphData;
    view.rerender(
      <div className="window" data-theme="light">
        <Graph3D slice={slice} project="p1" layout="sphere" onSelectNode={vi.fn()} onSelectEdge={vi.fn()} onOpenEvidence={vi.fn()} onMode={vi.fn()} />
      </div>,
    );
    const after = handed().graphData;
    expect(after).not.toBe(before);
    expect(after.nodes).toBe(before.nodes);
    expect(after.nodes.every((n) => n.fx !== undefined && n.fz !== undefined)).toBe(true);
    expect(handed().nodeThreeObject(after.nodes[0])).toBe(before.nodes[0].obj);
  });

  it("names the thing pointed at in the line under the stage", async () => {
    const { start, el } = stage();
    await start();
    expect(el.querySelector(".graph-stage-said")?.textContent).toContain("Drag to turn the graph");
    act(() => handed().onNodeHover(byId("n1")));
    expect(el.querySelector(".graph-stage-said")?.textContent).toBe("The Director, person");
    act(() => handed().onNodeHover(null));
    expect(el.querySelector(".graph-stage-said")?.textContent).toContain("Drag to turn the graph");
  });
});

describe("names over links on the light stage (S303)", () => {
  it("draws every name and link's words after the library's links, which it orders 10 in their own group", async () => {
    const { start } = stage();
    await start();
    const { nodes, links } = handed().graphData;
    // three.js sorts by the nearest group's order first: a name's own order inside a group of 0 lost to the links.
    for (const n of nodes) expect(n.holder?.renderOrder).toBeGreaterThan(10);
    for (const l of links) expect(l.obj.renderOrder).toBeGreaterThan(10);
  });
});

describe("where a link's words sit (S294)", () => {
  it("is on the link's curve: at its ends, and bowed aside between them", async () => {
    const { linkPoint, LINK_BOW } = await import("./stageScene");
    const [start, end] = [{ x: 0, y: 0, z: 0 }, { x: 100, y: 0, z: 0 }];
    expect(linkPoint(start, end, 0)).toEqual(start);
    expect(linkPoint(start, end, 1)).toEqual(end);
    // Halfway along, a curve is halfway between the straight line and the point that pulls it aside.
    const middle = linkPoint(start, end, 0.5);
    expect(middle.x).toBeCloseTo(50);
    expect(middle.y).toBeCloseTo(-100 * LINK_BOW * 0.5);
    // A link straight along z is bowed across x.
    expect(linkPoint(start, { x: 0, y: 0, z: 100 }, 0.5).x).toBeCloseTo(-100 * LINK_BOW * 0.5);
  });
});

describe("the stage at rest (S437)", () => {
  it("stops drawing once the layout has settled, and draws again for a hand on the stage or a thing chosen", async () => {
    const scene = { background: null, onBeforeRender: () => undefined, add: vi.fn(), remove: vi.fn() };
    const loop = { pauseAnimation: vi.fn(), resumeAnimation: vi.fn() };
    lib.methods = { ...methods, ...loop, scene: () => scene, camera: () => new PerspectiveCamera(50, 1) };
    vi.useFakeTimers();
    try {
      const { el, start } = stage();
      await start();
      place();
      const drawn = () => {
        for (let i = 0; i < 5; i++) scene.onBeforeRender();
        act(() => void vi.advanceTimersByTime(10_000));
      };
      // Still settling: however long it takes, it goes on drawing.
      drawn();
      expect(loop.pauseAnimation).not.toHaveBeenCalled();
      act(() => handed().onEngineStop());
      drawn();
      expect(loop.pauseAnimation).toHaveBeenCalledTimes(1);

      loop.resumeAnimation.mockClear();
      el.dispatchEvent(new Event("pointermove", { bubbles: true }));
      expect(loop.resumeAnimation).toHaveBeenCalledTimes(1);
      drawn();
      expect(loop.pauseAnimation).toHaveBeenCalledTimes(2);

      act(() => handed().onNodeClick(byId("n2")));
      expect(loop.resumeAnimation).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
    }
  });
});
