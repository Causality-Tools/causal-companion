import type { JobFrame } from "../bindings";
import { FailureNotice } from "./FailureNotice";

type Props = {
  /** What the job does, from its first frame. */
  words: string | null;
  /** The latest frame, or null before the job starts. */
  frame: JobFrame | null;
  onStart: () => void;
  onCancel: () => void;
  /** Opens a view of the job at work: given, a running job offers Watch beside Stop (S297). */
  onWatch?: () => void;
  /** The start button's words, and the words to run it again once it has ended. */
  startWords?: string;
  againWords?: string;
};

// A long job's progress, drawn from the frames its channel sends. A failed job shows its catalogue entry
// in place of its progress.
export function JobProgress({ words, frame, onStart, onCancel, onWatch, startWords = "Run a test job", againWords = "Run it again" }: Props) {
  if (frame === null) {
    return (
      <section className="job" aria-label="Job">
        <button type="button" onClick={onStart}>
          {startWords}
        </button>
      </section>
    );
  }
  switch (frame.kind) {
    case "started":
    case "progress": {
      const done = frame.kind === "progress" ? frame.done : 0;
      // A step with nothing to count (total 0) says what it does, beside a bar that only moves.
      return (
        <section className="job" aria-label="Job">
          <p title={words ?? undefined}>{frame.total > 0 ? `${words}: ${done} of ${frame.total}` : words}</p>
          {frame.total > 0 ? <progress value={done} max={frame.total} /> : <progress />}
          {onWatch ? (
            <button type="button" onClick={onWatch}>
              Watch
            </button>
          ) : null}
          <button type="button" onClick={onCancel}>
            Stop
          </button>
        </section>
      );
    }
    case "finished":
      // A job whose account runs long ends with one short line (S254): the account and its notes are behind Details.
      if (frame.short)
        return (
          <section className="job" aria-label="Job">
            <p role="status" className="job-short">
              {frame.short}
            </p>
            <details className="job-details">
              <summary>Details</summary>
              <div className="job-details-body">
                <p>{frame.words}</p>
                {frame.notes && frame.notes.length > 0 ? (
                  <ul className="job-notes" aria-label="Notes">
                    {frame.notes.map((n, i) => (
                      <li key={i}>{n}</li>
                    ))}
                  </ul>
                ) : null}
              </div>
            </details>
            <button type="button" onClick={onStart}>
              {againWords}
            </button>
          </section>
        );
      return (
        <section className="job" aria-label="Job">
          <p role="status" title={frame.words}>
            {frame.words}
          </p>
          {frame.notes && frame.notes.length > 0 ? (
            <ul className="job-notes" aria-label="Notes">
              {frame.notes.map((n, i) => (
                <li key={i}>{n}</li>
              ))}
            </ul>
          ) : null}
          <button type="button" onClick={onStart}>
            {againWords}
          </button>
        </section>
      );
    case "stopped":
      return (
        <section className="job" aria-label="Job">
          <p role="status">
            {frame.words ?? `Stopped after ${frame.done} of ${frame.total} steps.`}
          </p>
          <button type="button" onClick={onStart}>
            {againWords}
          </button>
        </section>
      );
    case "failed":
      return (
        <section className="job" aria-label="Job">
          <FailureNotice failure={frame.failure} />
        </section>
      );
  }
}
