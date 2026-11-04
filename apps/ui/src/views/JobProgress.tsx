import type { JobFrame } from "../bindings";
import { FailureNotice } from "./FailureNotice";

type Props = {
  /** What the job does, from its first frame. */
  words: string | null;
  /** The latest frame, or null before the job starts. */
  frame: JobFrame | null;
  onStart: () => void;
  onCancel: () => void;
};

// A long job's progress, drawn from the frames its channel sends. A failed job shows its catalogue entry
// in place of its progress.
export function JobProgress({ words, frame, onStart, onCancel }: Props) {
  if (frame === null) {
    return (
      <section className="job" aria-label="Job">
        <button type="button" onClick={onStart}>
          Run a test job
        </button>
      </section>
    );
  }
  switch (frame.kind) {
    case "started":
    case "progress": {
      const done = frame.kind === "progress" ? frame.done : 0;
      return (
        <section className="job" aria-label="Job">
          <p>
            {words}: {done} of {frame.total}
          </p>
          <progress value={done} max={frame.total} />
          <button type="button" onClick={onCancel}>
            Stop
          </button>
        </section>
      );
    }
    case "finished":
      return (
        <section className="job" aria-label="Job">
          <p role="status">{frame.words}</p>
          <button type="button" onClick={onStart}>
            Run it again
          </button>
        </section>
      );
    case "stopped":
      return (
        <section className="job" aria-label="Job">
          <p role="status">
            Stopped after {frame.done} of {frame.total} steps.
          </p>
          <button type="button" onClick={onStart}>
            Run it again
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
