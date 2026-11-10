import type { CitationView, ImprovedView } from "../bindings";
import { Answer } from "./Answer";

export type ImprovedProps = {
  pass: ImprovedView;
  onOpenCitation: (citation: CitationView) => void;
};

/**
 * An improve pass that has ended, under the answer it started from (S101): what it came to, each editor's
 * lane, what was left out of the blind pool and why, the selector's reasons, its estimate from that answer's
 * own meter beside what it spent, and the chosen output when a candidate's was chosen. The chosen output is
 * drawn beside the first answer, never in its place. A pass still running is the thread's to draw, with its
 * Stop.
 */
export function Improved({ pass, onOpenCitation }: ImprovedProps) {
  return (
    <section className="improved" aria-label="Improve pass">
      <p role="status" className={`improved-ending ${pass.ending}`}>
        {pass.words}
      </p>
      <details>
        <summary>How the pass went</summary>
        <ul aria-label="Editors">
          {pass.lanes.map((l, i) => (
            <li key={i}>
              {l.editor}: {l.words}
            </li>
          ))}
        </ul>
        {pass.out.length > 0 ? (
          <ul aria-label="Left out of the choice">
            {pass.out.map((w, i) => (
              <li key={i}>{w}</li>
            ))}
          </ul>
        ) : null}
        {pass.reasons.length > 0 ? (
          <ul aria-label="Why it was chosen">
            {pass.reasons.map((w, i) => (
              <li key={i}>{w}</li>
            ))}
          </ul>
        ) : null}
        <p className="improved-spent">
          {pass.estimate} It spent {pass.spent}.
        </p>
      </details>
      {pass.chosen ? (
        <Answer
          label="Answer after improving"
          answer={pass.chosen}
          onOpenCitation={onOpenCitation}
          onAskAgainInFull={() => undefined}
        />
      ) : null}
    </section>
  );
}
