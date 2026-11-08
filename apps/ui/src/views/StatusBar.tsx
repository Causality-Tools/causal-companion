import type { ReactNode } from "react";

/** The status bar: mapping and the other long jobs, each with Stop, and the project's level (S164). */
export function StatusBar({ jobs, level }: { jobs: ReactNode; level: string }) {
  return (
    <footer className="status-bar" aria-label="Status">
      <div className="status-jobs">{jobs}</div>
      <span className="status-level">{level}</span>
    </footer>
  );
}
