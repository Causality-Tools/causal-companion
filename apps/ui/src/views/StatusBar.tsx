import type { ReactNode } from "react";
import { SettingsCog } from "./SettingsPage";

/**
 * The status bar: the cog that opens Settings (S277), mapping and the other long jobs, each with Stop, a passing
 * notice, and the project's level (S164).
 */
export function StatusBar({ jobs, level, notice, onSettings }: { jobs: ReactNode; level: string; notice?: string | null; onSettings?: () => void }) {
  return (
    <footer className="status-bar" aria-label="Status">
      {onSettings ? <SettingsCog onOpen={onSettings} /> : null}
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
