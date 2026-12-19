import type { AnswerView, CheckView, CitationView, TurnFrame } from "../bindings";
import { citeName, citeNumber, firstNumbers, spanWords } from "./citations";
import { StepList } from "./StepList";

export type HowMadeProps = {
  answer: AnswerView;
  frames: TurnFrame[];
  onOpenCitation: (citation: CitationView) => void;
  onAskAgainInFull: () => void;
};

/** "How this answer was made": the checks, the sources per claim, what was read, who answered, the steps. */
export function HowMade({ answer, frames, onOpenCitation, onAskAgainInFull }: HowMadeProps) {
  const v = answer.verification;
  const made = answer.made ?? null;
  const sources: CheckView = {
    name: "Sources",
    passed: v.verified,
    words: v.verified
      ? `All ${v.supported} statements are backed by what it read.`
      : `${v.supported} of ${v.supported + v.unsupported} statements are backed by what it read. ${v.unsupported} ${v.unsupported === 1 ? "isn't" : "aren't"}: see below.`,
  };
  // The core's checks include its own Sources check; the window's stands in only when the core sent none.
  const checks = made ? made.checks : [sources];
  const failed = checks.filter((c) => !c.passed).length;
  const first = firstNumbers(answer.claims);
  const reading = made?.reading;
  const ranWith = made?.ranWith ?? [];
  const coverage = made?.coverage ?? [];
  return (
    <details className="how-made">
      <summary>How this answer was made</summary>

      <h3>
        Checks {checks.length > 0 ? <span className="count">{`${checks.length - failed} passed, ${failed} failed`}</span> : null}
      </h3>
      {/* An unchecked kind's work ran no check of its sources (S250): said once, never as a failed check. */}
      {answer.written ? <p className="empty">{answer.written.label}: it is delivered as written, with no check against the project's sources.</p> : null}
      <ul className="checks">
        {checks.map((c) => (
          <li key={c.name} className={c.passed ? "check" : "check failed"}>
            <span className="check-name">{c.name}</span>
            <span className="check-result">{c.passed ? "Passed" : "Failed"}</span>
            <span className="check-words">{c.words}</span>
          </li>
        ))}
      </ul>

      {answer.written ? null : <h3>Sources</h3>}
      <ul className="sources">
        {answer.claims.map((claim, i) => (
          <li key={i} className={claim.supported ? "source" : "source failed"}>
            <span className="source-claim">{claim.text}</span>
            {claim.citations.length === 0 ? <span className="source-doc">No source given</span> : null}
            {claim.citations.map((c, j) => (
              <span key={j} className="source-doc">
                <button type="button" className="cite" onClick={() => onOpenCitation(c)}>
                  [{citeNumber(c, first[i] + j)}] {citeName(c)}, {spanWords(c)}
                </button>
                <q>{c.snippet}</q>
              </span>
            ))}
            <span className="source-result">{claim.supported ? "Checked" : "Failed: not backed by what it read"}</span>
          </li>
        ))}
      </ul>
      {v.unsupported > 0 ? (
        <button type="button" onClick={onAskAgainInFull}>
          Ask again with that read in full
        </button>
      ) : null}

      <h3>What it read</h3>
      {reading ? (
        <>
          <p>{reading.words}</p>
          <dl className="reading">
            {(
              [
                ["Read in full", reading.inFull],
                ["Read in parts", reading.inParts],
                ["Searched only", reading.searchedOnly],
                ["Not read", reading.notRead],
              ] as const
            )
              .filter(([, docs]) => docs.length > 0)
              .map(([label, docs]) => (
                <div key={label}>
                  <dt>{label}</dt>
                  <dd>{docs.join(", ")}</dd>
                </div>
              ))}
          </dl>
        </>
      ) : (
        <p className="empty">The app has not said what it read for this answer.</p>
      )}

      <h3>Who answered</h3>
      {made && made.answeredBy.length > 0 ? (
        <ul className="answered-by">
          {made.answeredBy.map((a) => (
            <li key={`${a.role} ${a.model} ${a.host}`}>
              {a.role} · {a.model} on {a.host}
            </li>
          ))}
          <li className="harness">Harness {made.harness}</li>
        </ul>
      ) : (
        <p className="empty">The app has not said who answered.</p>
      )}

      <h3>Settings it ran with</h3>
      {ranWith.length > 0 ? (
        <ul className="ran-with">
          {ranWith.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      ) : (
        <p className="empty">The app has not said what settings this answer ran with.</p>
      )}

      {/* How far the folder was read when this was answered (S446): the core's lines, shown as they are. */}
      <h3>How far the folder is read</h3>
      {coverage.length > 0 ? (
        <ul className="coverage">
          {coverage.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      ) : (
        <p className="empty">The app has not said how far the folder was read for this answer.</p>
      )}

      <h3>Steps</h3>
      {frames.length > 0 ? (
        <StepList frames={frames} headline={answer.headline} />
      ) : (
        <p className="empty">A turn's steps are listed as it runs, and not kept once the chat is reopened.</p>
      )}
    </details>
  );
}
