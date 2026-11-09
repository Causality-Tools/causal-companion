import type { GraphNodeView } from "../bindings";

/** The 3D view's layouts, as causality-tools' viewer has them (S060). */
export type Layout = "gravity" | "sphere" | "time";

export const LAYOUTS: { key: Layout; words: string }[] = [
  { key: "gravity", words: "Gravity" },
  { key: "sphere", words: "Card sphere" },
  { key: "time", words: "Time" },
];

/** Where a layout fixes each node, by id: the sphere fixes all three axes; time fixes x by date, undated nodes left
 *  to the forces; gravity fixes nothing. */
export function layoutPositions(nodes: GraphNodeView[], layout: Layout): Record<string, { fx?: number; fy?: number; fz?: number }> {
  const out: Record<string, { fx?: number; fy?: number; fz?: number }> = {};
  if (layout === "sphere") {
    // Spread evenly over a sphere (the Fibonacci lattice), its radius growing with the graph.
    const n = nodes.length;
    const radius = 40 + 6 * Math.sqrt(n);
    const golden = Math.PI * (3 - Math.sqrt(5));
    nodes.forEach((node, i) => {
      const y = n === 1 ? 0 : 1 - (2 * i) / (n - 1);
      const r = Math.sqrt(Math.max(0, 1 - y * y));
      const t = golden * i;
      out[node.id] = { fx: radius * Math.cos(t) * r, fy: radius * y, fz: radius * Math.sin(t) * r };
    });
  } else if (layout === "time") {
    // Earliest on the left, latest on the right, across a width that grows with the graph.
    const dated = nodes.filter((n) => n.date).map((n) => ({ id: n.id, at: Date.parse(n.date ?? "") })).filter((d) => !Number.isNaN(d.at));
    const first = Math.min(...dated.map((d) => d.at));
    const last = Math.max(...dated.map((d) => d.at));
    const half = 60 + 8 * Math.sqrt(nodes.length);
    for (const d of dated) out[d.id] = { fx: last === first ? 0 : -half + (2 * half * (d.at - first)) / (last - first) };
  }
  return out;
}

/** The view's choice for a project, kept in this window's storage; none, or storage refused, gives `fallback`. */
export function remembered<T extends string>(key: string, allowed: readonly T[], fallback: T): T {
  try {
    const v = window.localStorage.getItem(key);
    return v !== null && (allowed as readonly string[]).includes(v) ? (v as T) : fallback;
  } catch {
    return fallback;
  }
}

export function remember(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // A refused storage forgets the choice; the view still works.
  }
}
