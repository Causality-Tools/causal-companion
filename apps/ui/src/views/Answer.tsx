import { useState } from "react";
import type { AnswerView, CitationView } from "../bindings";
import { citeName, citeNumber, firstNumbers } from "./citations";
import { verdictWords } from "./StepList";

/** Putting an answer into the Working Document (S166): the section under the cursor, and the putting in. */
export type InsertInto = {
  section: string | null;
  put: (answer: AnswerView, mode: "cursor" | "section") => Promise<string>;
};

export type AnswerProps = {
  answer: AnswerView;
  onOpenCitation: (citation: CitationView) => void;
  onAskAgainInFull: () => void;
  /** Present when a Working Document is open in the editor. */
  insert?: InsertInto;
};

/** The delivery: each claim with its numbered sources, unbacked claims marked, caveats and the verdict. */
export function Answer({ answer, onOpenCitation, onAskAgainInFull, insert }: AnswerProps) {
  const first = firstNumbers(answer.claims);
  const { unsupported, verified } = answer.verification;
  const [said, setSaid] = useState<string | null>(null);
  const [putting, setPutting] = useState(false);
  const put = (mode: "cursor" | "section") => {
    if (!insert) return;
    setPutting(true);
    setSaid(null);
    void insert
      .put(answer, mode)
      .then(setSaid)
      .catch(() => setSaid("The answer could not be put in."))
      .finally(() => setPutting(false));
  };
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
      {insert ? (
        <div className="put-in">
          <button type="button" onClick={() => put("cursor")} disabled={putting}>
            Insert at the cursor
          </button>
          {insert.section ? (
            <button type="button" onClick={() => put("section")} disabled={putting}>
              Replace {insert.section}
            </button>
          ) : null}
          {said ? (
            <p role="status" className="put-in-said">
              {said}
            </p>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
