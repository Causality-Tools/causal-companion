import type { ReactNode } from "react";

/** The status bar: mapping and the other long jobs, each with Stop, a passing notice, and the project's level (S164). */
export function StatusBar({ jobs, level, notice }: { jobs: ReactNode; level: string; notice?: string | null }) {
  return (
    <footer className="status-bar" aria-label="Status">
      <div className="status-jobs">{jobs}</div>
      {notice ? (
        <span className="status-notice" role="status">
          {notice}
        </span>
      ) : null}
      <span className="status-level">{level}</span>
    </footer>
  );
}
