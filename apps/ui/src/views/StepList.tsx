import type { Ending, TurnFrame, VerificationView } from "../bindings";

export type StepListProps = {
  frames: TurnFrame[];
  onApprove?: (effect: number) => void;
  onDeny?: (effect: number) => void;
};

type Row =
  | { kind: "step"; key: string; words: string; who: string; text: string }
  | { kind: "tool"; key: string; name: string; summary: string }
  | { kind: "approval"; key: string; effect: number; words: string }
  | { kind: "verified"; key: string; verification: VerificationView }
  | { kind: "outcome"; key: string; ending: Ending; words: string };

const ENDING: Record<Ending, string> = {
  delivered: "Done",
  overBudget: "Stopped at its budget",
  stopped: "Stopped",
  failed: "Failed",
  needsApproval: "Waiting for your approval",
};

/** Who runs a step, in words: its role, then its model and host when it calls one. */
function who(role?: string | null, model?: string | null, host?: string | null): string {
  const runs = model ? (host ? `${model} on ${host}` : model) : "";
  return [role ? `By the ${role}` : "", runs].filter((p) => p !== "").join(" · ");
}

/** Draws the frames as rows: tokens join the step they stream under, in the order they came. */
function rows(frames: TurnFrame[]): Row[] {
  const out: Row[] = [];
  frames.forEach((f, i) => {
    const key = String(i);
    const last = out[out.length - 1];
    if (f.kind === "stepStarted") out.push({ kind: "step", key, words: f.words, who: who(f.role, f.model, f.host), text: "" });
    else if (f.kind === "token" && last?.kind === "step") out[out.length - 1] = { ...last, text: last.text + f.text };
    else if (f.kind === "token") out.push({ kind: "step", key, words: "Writing", who: "", text: f.text });
    else if (f.kind === "toolCall") out.push({ kind: "tool", key, name: f.name, summary: f.summary });
    else if (f.kind === "approvalNeeded") out.push({ kind: "approval", key, effect: f.effect, words: f.words });
    else if (f.kind === "verified") out.push({ kind: "verified", key, verification: f.verification });
    else out.push({ kind: "outcome", key, ending: f.ending, words: f.words });
  });
  return out;
}

export function verdictWords(v: VerificationView): string {
  return `Sources checked: ${v.supported} of ${v.supported + v.unsupported} backed`;
}

/** A turn's step list, open while the turn runs and folded once it ends. */
export function StepList({ frames, onApprove, onDeny }: StepListProps) {
  const all = rows(frames);
  const outcome = all.find((r) => r.kind === "outcome");
  const steps = all.filter((r) => r.kind === "step");
  const current = steps[steps.length - 1];
  const summary = outcome
    ? `${steps.length === 1 ? "1 step" : `${steps.length} steps`} · ${ENDING[outcome.ending]}`
    : current
      ? `Working: ${current.words}`
      : "Starting";
  return (
    <details className="steps" open={!outcome}>
      <summary aria-busy={!outcome}>{summary}</summary>
      <ol className="step-rows">
        {all.map((r) => {
          if (r.kind === "step")
            return (
              <li key={r.key} className={!outcome && r === current ? "step current" : "step"}>
                <span className="step-words">{r.words}</span>
                {r.who ? (
                  <details className="more">
                    <summary>more</summary>
                    <span>{r.who}</span>
                  </details>
                ) : null}
                {r.text ? <p className="step-text">{r.text}</p> : null}
              </li>
            );
          if (r.kind === "tool")
            return (
              <li key={r.key} className="step tool">
                Used {r.name}: {r.summary}
              </li>
            );
          if (r.kind === "approval")
            return (
              <li key={r.key} className="step approval">
                <p>Waiting for you: {r.words}</p>
                <button type="button" onClick={() => onApprove?.(r.effect)}>
                  Allow
                </button>
                <button type="button" onClick={() => onDeny?.(r.effect)}>
                  Don't allow
                </button>
              </li>
            );
          if (r.kind === "verified")
            return (
              <li key={r.key} className={r.verification.verified ? "step verified" : "step verified failed"}>
                {verdictWords(r.verification)}
              </li>
            );
          return (
            <li key={r.key} className={r.ending === "delivered" ? "step outcome" : "step outcome failed"}>
              {ENDING[r.ending]}: {r.words}
            </li>
          );
        })}
      </ol>
    </details>
  );
}
