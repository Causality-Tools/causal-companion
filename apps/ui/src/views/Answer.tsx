import type { AnswerView, CitationView } from "../bindings";
import { citeName, citeNumber, firstNumbers } from "./citations";
import { verdictWords } from "./StepList";

export type AnswerProps = {
  answer: AnswerView;
  onOpenCitation: (citation: CitationView) => void;
  onAskAgainInFull: () => void;
};

/** The delivery: each claim with its numbered sources, unbacked claims marked, caveats and the verdict. */
export function Answer({ answer, onOpenCitation, onAskAgainInFull }: AnswerProps) {
  const first = firstNumbers(answer.claims);
  const { unsupported, verified } = answer.verification;
  return (
    <section className="answer" aria-label="Answer">
      <p className="claims">
        {answer.claims.map((claim, i) => (
          <span key={i} className={claim.supported ? "claim" : "claim unbacked"}>
            {claim.text}
            {claim.citations.map((c, j) => (
              <button
                key={j}
                type="button"
                className={c.found ? "cite found" : "cite"}
                aria-label={`Source ${citeNumber(c, first[i] + j)}: ${citeName(c)}${c.found ? ", found by the support check" : ""}`}
                title={c.found ? "Found by the support check in a document this claim cites; the answer was not written from it." : undefined}
                onClick={() => onOpenCitation(c)}
              >
                [{citeNumber(c, first[i] + j)}]
              </button>
            ))}
            {claim.supported ? null : <span className="tag">not backed</span>}{" "}
          </span>
        ))}
      </p>
      {unsupported > 0 || answer.caveats.length > 0 ? (
        <div className={unsupported > 0 ? "caveats failed" : "caveats"} role={unsupported > 0 ? "alert" : undefined}>
          <p className="caveats-head">
            {unsupported === 0
              ? "Caveats"
              : unsupported === 1
                ? "1 statement isn't backed by what it read. Don't rely on it."
                : `${unsupported} statements aren't backed by what it read. Don't rely on them.`}
          </p>
          {answer.caveats.length > 0 ? (
            <ul>
              {answer.caveats.map((c, i) => (
                <li key={i}>{c}</li>
              ))}
            </ul>
          ) : null}
          {unsupported > 0 ? (
            <button type="button" onClick={onAskAgainInFull}>
              Ask again with that read in full
            </button>
          ) : null}
        </div>
      ) : null}
      <p className={verified ? "verdict" : "verdict failed"}>
        <span aria-hidden="true">{verified ? "✓ " : "✗ "}</span>
        {verdictWords(answer.verification)}
      </p>
    </section>
  );
}
