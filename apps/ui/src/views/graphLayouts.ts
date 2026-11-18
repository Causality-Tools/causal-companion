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

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/**
 * What says when on the time layout (round 2's look: a band with nothing saying when): a mark at the first day of
 * each month between the earliest and the latest date, at the place the layout gives that day, at most `most`
 * of them (every second or third month on a long span); with all the dates in one month, the first and the last
 * day. Each mark is its place across and its words: "Mar 2026", or "14 Mar 2026" for a day.
 */
export function timeMarks(nodes: GraphNodeView[], most = 8): { fx: number; words: string }[] {
  const ats = nodes.map((n) => Date.parse(n.date ?? "")).filter((at) => !Number.isNaN(at));
  if (ats.length === 0) return [];
  const first = Math.min(...ats);
  const last = Math.max(...ats);
  const half = 60 + 8 * Math.sqrt(nodes.length);
  const across = (at: number) => (last === first ? 0 : -half + (2 * half * (at - first)) / (last - first));
  const day = (at: number) => {
    const d = new Date(at);
    return `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}`;
  };
  const start = new Date(first);
  const months: number[] = [];
  for (let y = start.getUTCFullYear(), m = start.getUTCMonth() + 1; ; m += 1) {
    const at = Date.UTC(y + Math.floor(m / 12), m % 12, 1);
    if (at > last) break;
    months.push(at);
  }
  if (months.length === 0) return last === first ? [{ fx: 0, words: day(first) }] : [{ fx: across(first), words: day(first) }, { fx: across(last), words: day(last) }];
  const step = Math.ceil(months.length / most);
  return months
    .filter((_, i) => i % step === 0)
    .map((at) => {
      const d = new Date(at);
      return { fx: across(at), words: `${MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}` };
    });
}

