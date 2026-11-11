import type { WorkEdgeView, WorkGraphView, WorkNodeView } from "../bindings";

/** What each kind of work node is, in a word (S061). */
export const WORK_KIND: Record<string, string> = {
  step: "step",
  action: "action",
  approval: "approval",
  decision: "decision",
  outcome: "outcome",
};

/** What each kind of work edge says, in words. */
const LINK: Record<string, string> = {
  LED_TO: "led to",
  USED: "used",
  CHANGED: "changed",
  APPROVED_BY: "ran under",
  DECIDED_BY: "came from",
};

/** A work edge in words: its node, what the edge says, and its far end as the core put it. */
export function workEdgeWords(e: WorkEdgeView, nodes: WorkNodeView[]): string {
  const from = nodes.find((n) => n.id === e.from)?.words ?? e.from;
  return `${from} ${LINK[e.link] ?? e.link} ${e.far}`;
}

/**
 * What a chosen piece of the work view means (S061): a node's words, kind and reason, every edge from and into it
 * with its reason, and for a step, the way to its place in its turn's step list; or one edge and its reason.
 */
export function WorkDetail({
  work,
  sel,
  onOpenStep,
}: {
  work: WorkGraphView | null;
  sel: { node: string } | { edge: string };
  onOpenStep?: (run: string, step: number) => void;
}) {
  const nodes = work?.nodes ?? [];
  const edges = work?.edges ?? [];
  if ("edge" in sel) {
    const e = edges.find((x) => x.id === sel.edge);
    if (!e) return null;
    return (
      <div className="graph-detail" aria-live="polite">
        <h3>{workEdgeWords(e, nodes)}</h3>
        <p className="reason">Why: {e.reason}</p>
      </div>
    );
  }
  const n = nodes.find((x) => x.id === sel.node);
  if (!n) return null;
  const touching = edges.filter((e) => e.from === n.id || e.to === n.id);
  const step = n.step;
  return (
    <div className="graph-detail" aria-live="polite">
      <h3>{n.words}</h3>
      <p className="muted">{`The agent's ${WORK_KIND[n.kind] ?? n.kind}`}</p>
      <p className="reason">Why: {n.reason}</p>
      {n.kind === "step" && step != null && onOpenStep ? (
        <button type="button" className="link" onClick={() => onOpenStep(n.run, step)}>
          Show in the step list
        </button>
      ) : null}
      <ul className="connections">
        {touching.map((e) => (
          <li key={e.id}>
            <span>{workEdgeWords(e, nodes)}</span>
            <span className="reason">Why: {e.reason}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
