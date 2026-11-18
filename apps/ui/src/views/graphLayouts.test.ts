import { describe, expect, it } from "vitest";
import type { GraphNodeView } from "../bindings";
import { layoutPositions, timeMarks } from "./graphLayouts";

const nodes = [
  { id: "a", label: "The supplier", kind: "ORGANISATION" },
  { id: "b", label: "The delivery", kind: "EVENT", date: "2026-03-01" },
  { id: "c", label: "The decision", kind: "EVENT", date: "2026-03-20" },
  { id: "d", label: "The opening", kind: "EVENT", date: "2026-05-14" },
];

describe("the 3D view's layouts (S060)", () => {
  it("fixes nothing under gravity", () => {
    expect(layoutPositions(nodes, "gravity")).toEqual({});
  });

  it("spreads every node over one sphere", () => {
    const at = layoutPositions(nodes, "sphere");
    const radii = nodes.map((n) => {
      const p = at[n.id];
      return Math.hypot(p.fx ?? 0, p.fy ?? 0, p.fz ?? 0);
    });
    for (const r of radii) expect(r).toBeCloseTo(radii[0], 6);
    expect(new Set(nodes.map((n) => JSON.stringify(at[n.id]))).size).toBe(4);
  });

  it("orders dated nodes by date along one axis and leaves the undated to the forces", () => {
    const at = layoutPositions(nodes, "time");
    expect(at.a).toBeUndefined();
    expect(at.b.fx).toBeLessThan(at.c.fx ?? 0);
    expect(at.c.fx).toBeLessThan(at.d.fx ?? 0);
    expect(at.b.fy).toBeUndefined();
  });
});

describe("the time layout's marks (round 2's look)", () => {
  const at = (id: string, date: string | null) => ({ id, label: id, kind: "event", date }) as unknown as GraphNodeView;
  it("marks each month between the first and last date, at the place the layout gives that day", () => {
    const nodes = [at("a", "2026-01-15"), at("b", "2026-04-07"), at("c", null)];
    const marks = timeMarks(nodes);
    expect(marks.map((m) => m.words)).toEqual(["Feb 2026", "Mar 2026", "Apr 2026"]);
    const places = layoutPositions(nodes, "time");
    expect(marks[0].fx).toBeGreaterThan(places.a.fx ?? 0);
    expect(marks[2].fx).toBeLessThan(places.b.fx ?? 0);
  });
  it("says the first and last day when every date is in one month, and nothing with no dates", () => {
    expect(timeMarks([at("a", "2026-03-02"), at("b", "2026-03-20")]).map((m) => m.words)).toEqual(["2 Mar 2026", "20 Mar 2026"]);
    expect(timeMarks([at("a", null)])).toEqual([]);
  });
  it("keeps to a few marks on a long span", () => {
    expect(timeMarks([at("a", "2020-01-01"), at("b", "2026-01-01")]).length).toBeLessThanOrEqual(8);
  });
});
