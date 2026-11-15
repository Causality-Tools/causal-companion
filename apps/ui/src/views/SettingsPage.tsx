import { useEffect, type ReactNode } from "react";
import { SettingsSections } from "./SettingsWindow";

/**
 * Settings as a page that takes over the window (S277), opened from the cog at the bottom left and by ⌘,: the open
 * project's settings first, then the app's. Back, Escape and ⌘, again leave it; the project behind it stays as
 * it was, a run or a map going on.
 */
export function SettingsPage({ onClose, project }: { onClose: () => void; project?: { name: string; settings: ReactNode } | null }) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  return (
    <div className="settings-page" role="region" aria-label="Settings">
      <header className="settings-page-head">
        <button type="button" className="back" onClick={onClose}>
          ← Back
        </button>
        <h1>Settings</h1>
      </header>
      <div className="settings-page-scroll">
        <div className="settings-page-body sheet-body">
          {project ? (
            <section className="settings-part" aria-label={`${project.name}: settings`}>
              <h2>This project: {project.name}</h2>
              {project.settings}
            </section>
          ) : null}
          <section className="settings-part" aria-label="The app's settings">
            <h2>{project ? "The app, for every project" : "The app"}</h2>
            <SettingsSections />
          </section>
        </div>
      </div>
    </div>
  );
}

/** The cog that opens Settings, at the bottom left of the window (S277). */
export function SettingsCog({ onOpen }: { onOpen: () => void }) {
  return (
    <button type="button" className="settings-cog" aria-label="Settings" title="Settings (⌘,)" aria-keyshortcuts="Meta+Comma" onClick={onOpen}>
      <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
        <circle cx="12" cy="12" r="3" />
        <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.9 2.9l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.9-2.9l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.9-2.9l.1.1a1.7 1.7 0 0 0 1.8.3h.1a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.9 2.9l-.1.1a1.7 1.7 0 0 0-.3 1.8v.1a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" />
      </svg>
    </button>
  );
}
