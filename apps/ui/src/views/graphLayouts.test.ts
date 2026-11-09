import { describe, expect, it } from "vitest";
import { layoutPositions } from "./graphLayouts";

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
