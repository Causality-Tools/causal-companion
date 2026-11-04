import type { Failure } from "../bindings";

// A failure shown where it happened: what went wrong, then what to do. The problem type is kept on the
// element for support and never shown alone (ADR 0042).
export function FailureNotice({ failure }: { failure: Failure }) {
  return (
    <div role="alert" className="failure-notice" data-problem={failure.problem}>
      <p className="failure-message">{failure.message}</p>
      <p className="failure-next">{failure.nextStep}</p>
    </div>
  );
}
